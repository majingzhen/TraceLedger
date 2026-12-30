// T4-01 端到端验收（独立测试进程）：模拟「本机无 git 可执行文件」时导出仍成功且不生成 git/。
//
// 注意：本文件只有一个测试，进程启动后先完成全部 git 夹具准备，再清空 PATH，
// 因此清空 PATH 不会影响 cargo 自身或并行测试（独立测试二进制）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tl_app::{
    preflight, run_export, scan, session_git, session_run, AdapterRegistry, AppSettings, ExportJobStatus,
    ExportRequest,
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
    assert!(out.status.success(), "git {:?} 失败：{}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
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

#[test]
fn export_succeeds_without_git_binary_and_writes_no_git_section() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let home = base.join("home");
    let root = base.join("root-copy");
    let wb_root = base.join("wb-empty");
    let out_root = base.join("exports");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&wb_root).unwrap();
    copy_dir(&fixture_root(), &root);

    // 真实 git 仓库（此时 PATH 仍正常），窗口内有 1 条会命中关联文件的提交
    let ws = base.join("ws");
    fs::create_dir_all(ws.join("src")).unwrap();
    git(&ws, &["init", "-q"], None);
    git(&ws, &["config", "core.autocrlf", "false"], None);
    git(&ws, &["config", "commit.gpgsign", "false"], None);
    git(&ws, &["config", "user.name", "Test"], None);
    git(&ws, &["config", "user.email", "test@example.com"], None);
    fs::write(ws.join("src/login.ts"), "const a = 1;\n").unwrap();
    git(&ws, &["add", "-A"], Some("2026-12-24T08:02:00Z"));
    git(&ws, &["commit", "-q", "-m", "init"], Some("2026-12-24T08:02:00Z"));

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
        ..Default::default()
    };
    let mut registry = AdapterRegistry::new();
    registry.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
    scan(&home, &settings, &registry, &mut |_| {}, &|| false);
    let target_id = "dsh:ws-alpha/auth-refactor/session.jsonl";

    // 清空 PATH：此后任何 `git` 调用都会因找不到可执行文件而失败
    std::env::set_var("PATH", "");

    // 详情不依赖 git；Git 对齐返回 git_unavailable
    assert!(session_run(&home, &registry, target_id).expect("详情仍应可读取").run.is_some());
    let dto = session_git(&home, &registry, target_id).unwrap();
    assert!(dto.git.is_none());
    assert_eq!(
        dto.reason.as_deref(),
        Some("git_unavailable"),
        "无 git 时应记录 git_unavailable 原因"
    );

    // 预检：不出现 git/ 行，且不阻断
    let req = ExportRequest {
        session_ids: vec![target_id.to_string()],
        profile: Profile::Annotation,
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        retry_of: None,
    };
    let pf = preflight(&home, &registry, &settings, &req).expect("无 git 时预检仍应成功");
    assert!(pf.blocking_errors.is_empty(), "无 git 不应阻断导出: {:?}", pf.blocking_errors);
    assert!(pf.will_write.iter().all(|i| !i.label.starts_with("git/")));

    // 导出：成功、无 git/、轨迹记录原因、复扫 PASS
    let batch = run_export(
        &home,
        &registry,
        &settings,
        &req,
        "batch-nogit-bin",
        &["job-nogit-bin".into()],
        &mut |_| {},
        &|| false,
    );
    let job = &batch.jobs[0];
    assert_eq!(
        job.status,
        ExportJobStatus::Succeeded,
        "无 git 时导出仍应成功: error={:?} report={:?}",
        job.error,
        job.report_summary
    );
    let job_dir = PathBuf::from(job.job_dir.as_ref().unwrap());
    let files = list_files(&job_dir);
    assert!(
        !files.iter().any(|f| f.starts_with("git/")),
        "无 git 时不应生成 git/ 目录: {:?}",
        files
    );
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir.join("redact_report.json")).unwrap()).unwrap();
    assert_eq!(report["rescan"]["status"], "PASS");
    let trajectory = fs::read_to_string(job_dir.join("trajectory/run.redacted.jsonl")).unwrap();
    let traj: serde_json::Value = serde_json::from_str(trajectory.trim()).unwrap();
    assert_eq!(traj["extensions"]["git_reason"], serde_json::json!("git_unavailable"));
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest["files"].as_array().unwrap().iter().all(|f| !f["path"].as_str().unwrap().starts_with("git/")));
}
