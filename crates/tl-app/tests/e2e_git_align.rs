// T4-01 端到端验收：真实临时 git 仓库（4+ 提交）→ GitAlign → 预检 → 导出 → 包内 git 段脱敏与复扫 PASS。
// 仅使用临时目录与合成数据，不接触任何真实会话或仓库。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use tl_app::{
    list_sessions, preflight, run_export, scan, session_git, AdapterRegistry, AppSettings,
    ExportJobStatus, ExportRequest, IndexQuery,
};
use tl_ir::Profile;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/root")
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &dst.join(e.file_name()));
        } else {
            fs::copy(&p, dst.join(e.file_name())).unwrap();
        }
    }
}

fn walk_text(dir: &Path) -> String {
    fn walk(dir: &Path, out: &mut String) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push_str(&String::from_utf8_lossy(&fs::read(&p).unwrap()));
                out.push('\n');
            }
        }
    }
    let mut out = String::new();
    walk(dir, &mut out);
    out
}

fn list_files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

const SENSITIVE: &[&str] = &["13800001234", "alex@example.com", "星海银行", "/Users/alex", "/home/bob"];

fn assert_no_sensitive(text: &str, where_: &str) {
    for s in SENSITIVE {
        assert!(!text.contains(s), "{where_} 泄漏敏感原文: {s}");
    }
}

fn git(repo: &Path, args: &[&str], date: Option<&str>) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(args);
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com");
    if let Some(d) = date {
        cmd.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {:?} 失败：{}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn commit(repo: &Path, date: &str, msg: &str) -> String {
    git(repo, &["add", "-A"], Some(date));
    git(repo, &["commit", "-q", "-m", msg], Some(date));
    git(repo, &["rev-parse", "HEAD"], None)
}

fn mtime(p: &Path) -> SystemTime {
    fs::metadata(p).unwrap().modified().unwrap()
}

#[test]
fn e2e_git_align_export_redacts_git_section_and_passes_rescan() {
    // ---------- 准备：临时 home、DSH 根副本、临时 git 工作区 ----------
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let home = base.join("home");
    let root = base.join("root-copy");
    let wb_root = base.join("wb-empty");
    let out_root = base.join("exports");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&wb_root).unwrap();
    copy_dir(&fixture_root(), &root);

    let ws = base.join("ws");
    fs::create_dir_all(ws.join("src")).unwrap();
    git(&ws, &["init", "-q"], None);
    git(&ws, &["config", "core.autocrlf", "false"], None);
    git(&ws, &["config", "commit.gpgsign", "false"], None);
    git(&ws, &["config", "user.name", "Test"], None);
    git(&ws, &["config", "user.email", "test@example.com"], None);

    // 提交 1（会话前）：初始化关联文件
    write(&ws.join("src/login.ts"), "export function login() {\n  return true;\n}\n");
    write(&ws.join("src/unrelated.ts"), "export const other = 1;\n");
    let c_before = commit(&ws, "2026-12-24T07:00:00Z", "init workspace");

    // 提交 2（窗口内，改关联文件）：提交信息与 diff 均含假手机号 / 业务词 / 家目录用户名
    write(
        &ws.join("src/login.ts"),
        "export function login() {\n  // 联系 13800001234 alex@example.com 星海银行\n  // 作者家目录 /Users/alex/work/private\n  // 测试账号 /home/bob\n  return true;\n}\n",
    );
    let c_inside = commit(
        &ws,
        "2026-12-24T08:02:00Z",
        "feat: 联系 13800001234 星海银行 /Users/alex",
    );

    // 提交 3（窗口内，改无关文件）：不应入选
    write(&ws.join("src/unrelated.ts"), "export const other = 2;\n");
    commit(&ws, "2026-12-24T08:04:00Z", "chore: unrelated change");

    // 提交 4（窗口后，改关联文件）：padding=10 下仍应排除
    write(
        &ws.join("src/login.ts"),
        "export function login() {\n  // 联系 13800001234 alex@example.com 星海银行\n  // 作者家目录 /Users/alex/work/private\n  // 测试账号 /home/bob\n  return true;\n}\n// tail\n",
    );
    commit(&ws, "2026-12-24T09:30:00Z", "feat: after window");

    // 改写会话：cwd → 临时 git 工作区；Edit 目标 → 工作区 src/login.ts
    let session_file = root.join("sessions/ws-alpha/auth-refactor/session.jsonl");
    let raw = fs::read_to_string(&session_file).unwrap();
    let mut lines: Vec<serde_json::Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let ws_str = ws.to_string_lossy().replace('\\', "/");
    for v in &mut lines {
        if v.get("type").and_then(|t| t.as_str()) == Some("meta") {
            v["cwd"] = serde_json::Value::String(ws_str.clone());
        }
        if v.get("type").and_then(|t| t.as_str()) == Some("tool_call") {
            if let Some(args) = v.get_mut("arguments") {
                args["file_path"] = serde_json::Value::String(format!("{ws_str}/src/login.ts"));
            }
        }
    }
    let rewritten: String = lines.iter().map(|v| v.to_string() + "\n").collect();
    fs::write(&session_file, rewritten).unwrap();

    let settings = AppSettings {
        dsh_root: Some(root.to_string_lossy().into_owned()),
        workbuddy_root: Some(wb_root.to_string_lossy().into_owned()),
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        default_profile: Profile::Annotation,
        git_padding_minutes: 10,
        ..Default::default()
    };
    let mut registry = AdapterRegistry::new();
    registry.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
    let summary = scan(&home, &settings, &registry, &mut |_| {}, &|| false);
    assert!(summary.total >= 1);
    let target_id = "dsh:ws-alpha/auth-refactor/session.jsonl";

    // ---------- 详情：返回原始 run.git（未脱敏）+ 仅 1 条窗口内相关提交 ----------
    let dto = session_git(&home, &registry, target_id).expect("读取会话 Git");
    let git_info = dto.git.as_ref().expect("会话详情应带对齐后的 git 段");
    assert_eq!(git_info.commits.len(), 1, "只应选中窗口内改关联文件的提交: {:?}", git_info.commits);
    assert_eq!(git_info.commits[0].sha, c_inside);
    assert_eq!(git_info.commits[0].message, "feat: 联系 13800001234 星海银行 /Users/alex");
    assert_eq!(git_info.base_sha.as_deref(), Some(c_before.as_str()));
    assert_eq!(git_info.head_sha, c_inside);
    assert_eq!(git_info.diff_refs.len(), 1);
    assert_eq!(git_info.diff_refs[0].path, "src/login.ts");
    assert_eq!(git_info.diff_refs[0].additions, 3, "仅新增 3 行注释");
    assert!(
        git_info.diff_refs[0].patch.as_deref().unwrap().contains("13800001234"),
        "详情 DTO 应返回原始未脱敏 patch"
    );
    assert!(dto.reason.is_none(), "对齐成功不应写 git_reason");

    // 列表查询仍正常
    let listed = list_sessions(&home, &IndexQuery::default());
    assert!(listed.sessions.iter().any(|s| s.id == target_id));

    // ---------- 预检：显示 git/diffs/ 行 ----------
    let req = ExportRequest {
        session_ids: vec![target_id.to_string()],
        profile: Profile::Annotation,
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        retry_of: None,
    };
    let pf = preflight(&home, &registry, &settings, &req).expect("预检成功");
    assert!(pf.blocking_errors.is_empty(), "预检阻断：{:?}", pf.blocking_errors);
    assert!(
        pf.will_write.iter().any(|i| i.label == "git/diffs/ · 1 个 diff"),
        "预检应显示 git/diffs/ 行: {:?}",
        pf.will_write.iter().map(|i| &i.label).collect::<Vec<_>>()
    );
    assert!(!out_root.exists(), "预检零副作用");

    // ---------- 导出前：记录仓库状态与工作区 mtime ----------
    let status_before = git(&ws, &["status", "--porcelain"], None);
    let mtime_login_before = mtime(&ws.join("src/login.ts"));
    let mtime_unrelated_before = mtime(&ws.join("src/unrelated.ts"));
    let untracked_before = fs::read_to_string(ws.join(".git/HEAD")).unwrap();

    // ---------- 导出 ----------
    let job_ids = vec!["job-git-1".to_string()];
    let batch = run_export(&home, &registry, &settings, &req, "batch-git-1", &job_ids, &mut |_| {}, &|| false);
    let job = &batch.jobs[0];
    assert_eq!(job.status, ExportJobStatus::Succeeded, "导出失败: {:?}", job.error);
    let job_dir = PathBuf::from(job.job_dir.as_ref().expect("成功任务应有产物目录"));
    let files = list_files(&job_dir);

    // 包内 git 段
    assert!(files.iter().any(|f| f == "git/commits.json"), "缺少 git/commits.json: {:?}", files);
    let diff_files: Vec<&String> = files.iter().filter(|f| f.starts_with("git/diffs/")).collect();
    assert_eq!(diff_files.len(), 1, "应只有 1 个 diff 文件: {:?}", diff_files);
    assert!(diff_files[0].ends_with("-login.ts.diff"), "diff 文件名: {}", diff_files[0]);

    let commits_doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir.join("git/commits.json")).unwrap()).unwrap();
    assert_eq!(commits_doc["base_sha"], serde_json::json!(c_before));
    assert_eq!(commits_doc["head_sha"], serde_json::json!(c_inside));
    let commits_arr = commits_doc["commits"].as_array().unwrap();
    assert_eq!(commits_arr.len(), 1);
    assert_eq!(commits_arr[0]["sha"], serde_json::json!(c_inside));
    let redacted_msg = commits_arr[0]["message"].as_str().unwrap();
    assert!(!redacted_msg.contains("13800001234"));
    assert!(!redacted_msg.contains("星海银行"));
    assert!(redacted_msg.contains("feat:"), "脱敏后应保留非敏感文本: {}", redacted_msg);

    let diff_text = fs::read_to_string(job_dir.join(diff_files[0].as_str())).unwrap();
    for s in SENSITIVE {
        assert!(!diff_text.contains(s), "git/diffs 泄漏原文: {s}\n{}", diff_text);
    }
    assert!(diff_text.contains("+") && diff_text.contains("@@"), "diff 应保留补丁结构");

    // manifest files[] 含 git 段，role = git
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir.join("manifest.json")).unwrap()).unwrap();
    let mf_files = manifest["files"].as_array().unwrap();
    let mf_paths: Vec<&str> = mf_files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert!(mf_paths.contains(&"git/commits.json"));
    assert!(mf_paths.iter().any(|p| *p == diff_files[0].as_str()));
    for f in mf_files {
        let p = f["path"].as_str().unwrap();
        if p.starts_with("git/") {
            assert_eq!(f["role"], "git", "{} 的 role 应为 git", p);
            assert_eq!(f["action"], "written");
        }
    }

    // 全包 0 命中 + 复扫 PASS
    let package_text = walk_text(&job_dir);
    assert_no_sensitive(&package_text, "含 git 段的导出包");
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir.join("redact_report.json")).unwrap()).unwrap();
    assert_eq!(report["rescan"]["status"], "PASS");
    // 轨迹 JSON 中也记录了 git 对齐结果（已脱敏）
    let trajectory = fs::read_to_string(job_dir.join("trajectory/run.redacted.jsonl")).unwrap();
    assert_no_sensitive(&trajectory, "trajectory");
    let traj: serde_json::Value = serde_json::from_str(trajectory.trim()).unwrap();
    assert_eq!(traj["git"]["head_sha"], serde_json::json!(c_inside));
    assert_eq!(traj["git"]["commits"].as_array().unwrap().len(), 1);

    // ---------- 仓库只读：status / 工作区 mtime / .git 目录 mtime 前后一致 ----------
    let status_after = git(&ws, &["status", "--porcelain"], None);
    assert_eq!(status_before, status_after, "导出不得改变 git status");
    assert_eq!(mtime_login_before, mtime(&ws.join("src/login.ts")), "不得修改工作区文件 mtime");
    assert_eq!(mtime_unrelated_before, mtime(&ws.join("src/unrelated.ts")));
    assert_eq!(untracked_before, fs::read_to_string(ws.join(".git/HEAD")).unwrap(), "不得写入 .git");
    // 工作区源文件内容仍保留原始敏感串（导出只读）
    assert!(fs::read_to_string(ws.join("src/login.ts")).unwrap().contains("13800001234"));
    // 无 staging 残留
    let leftovers: Vec<String> = fs::read_dir(&out_root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".staging_"))
        .collect();
    assert!(leftovers.is_empty(), "残留 staging: {:?}", leftovers);
}

#[test]
fn preflight_omits_git_line_when_no_git_alignment() {
    // 未改写工作区为 git 仓库的夹具副本：align 失败（not_a_git_repo）→ 预检省略 git 行，且不阻断。
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let home = base.join("home");
    let root = base.join("root-copy");
    let wb_root = base.join("wb-empty");
    let out_root = base.join("exports");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&wb_root).unwrap();
    copy_dir(&fixture_root(), &root);

    let settings = AppSettings {
        dsh_root: Some(root.to_string_lossy().into_owned()),
        workbuddy_root: Some(wb_root.to_string_lossy().into_owned()),
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        default_profile: Profile::Annotation,
        ..Default::default()
    };
    let mut registry = AdapterRegistry::new();
    registry.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
    scan(&home, &settings, &registry, &mut |_| {}, &|| false);
    let target_id = "dsh:ws-alpha/auth-refactor/session.jsonl";
    let dto = session_git(&home, &registry, target_id).unwrap();
    assert!(dto.git.is_none(), "非 git 工作区不应有 git 段");
    let reason = dto.reason.as_deref();
    assert!(
        matches!(reason, Some("not_a_git_repo") | Some("missing_cwd") | Some("no_commits_matched") | Some("git_unavailable")),
        "应记录对齐失败原因: {:?}",
        reason
    );

    let req = ExportRequest {
        session_ids: vec![target_id.to_string()],
        profile: Profile::Annotation,
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        retry_of: None,
    };
    let pf = preflight(&home, &registry, &settings, &req).unwrap();
    assert!(pf.blocking_errors.is_empty());
    assert!(
        pf.will_write.iter().all(|i| !i.label.starts_with("git/")),
        "对齐失败时预检不应出现 git/ 行: {:?}",
        pf.will_write.iter().map(|i| &i.label).collect::<Vec<_>>()
    );
    let batch = run_export(&home, &registry, &settings, &req, "batch-nogit", &["job-nogit".into()], &mut |_| {}, &|| false);
    assert_eq!(batch.jobs[0].status, ExportJobStatus::Succeeded, "{:?}", batch.jobs[0].error);
    let job_dir = PathBuf::from(batch.jobs[0].job_dir.as_ref().unwrap());
    let files = list_files(&job_dir);
    assert!(!files.iter().any(|f| f.starts_with("git/")), "无 git 时不应生成 git/ 目录: {:?}", files);
}
