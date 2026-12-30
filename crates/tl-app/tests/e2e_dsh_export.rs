// T2-15 P2 端到端验收（门禁）：合成 DSH 根副本 → 扫描 → 查询 → 详情 → 预检 → 导出 → 产物校验。
// 仅使用仓库内合成夹具与临时目录；不接触任何真实会话数据。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use tl_app::{
    list_sessions, load_index, preflight, run_export, scan, session_run, AdapterRegistry,
    AppSettings, ExportJobStatus, ExportRequest, IndexQuery,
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

/// 记录目录下全部文件的 (mtime_nanos, 内容字节)，用于验证源目录只读。
fn snapshot_tree(dir: &Path) -> BTreeMap<PathBuf, (u128, Vec<u8>)> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u128, Vec<u8>)>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let meta = e.metadata().unwrap();
            if meta.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_path_buf();
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                out.insert(rel, (mtime, fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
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
                out.push(
                    p.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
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

#[test]
fn e2e_dsh_scan_query_detail_preflight_export_and_verify() {
    // ---------- 准备：临时 home、DSH 根副本、合成工作区与敏感内容 ----------
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path();
    let home = base.join("home");
    let root = base.join("root-copy");
    let wb_root = base.join("wb-empty");
    let out_root = base.join("exports");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&wb_root).unwrap();
    copy_dir(&fixture_root(), &root);

    // 在副本中把会话的工作目录与 Edit 目标指向临时工作区，并创建一个真实文件用于验证 artifacts 落盘与脱敏。
    let workspace = base.join("ws");
    fs::create_dir_all(workspace.join("src")).unwrap();
    let workspace_file = workspace.join("src/login.ts");
    fs::write(
        &workspace_file,
        "// 客户联系：13800001234 alex@example.com 星海银行\n// 作者家目录 /Users/alex/work/private\n// 测试账号 /home/bob\n",
    )
    .unwrap();
    let session_file = root.join("sessions/ws-alpha/auth-refactor/session.jsonl");
    let raw = fs::read_to_string(&session_file).unwrap();
    let mut lines: Vec<serde_json::Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let ws_str = workspace.to_string_lossy().replace('\\', "/");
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

    // 合成一个坏行会话，验证解析失败会话入库且不阻断其他会话。
    let broken = root.join("sessions/ws-beta/broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(
        broken.join("session.jsonl"),
        "{\"type\":\"message\",\"role\":\"user\",\"content\":\"坏行\"}\n{bad json\n",
    )
    .unwrap();

    let settings = AppSettings {
        dsh_root: Some(root.to_string_lossy().into_owned()),
        workbuddy_root: Some(wb_root.to_string_lossy().into_owned()),
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        default_profile: Profile::Annotation,
        ..Default::default()
    };
    let mut registry = AdapterRegistry::new();
    registry.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
    let before = snapshot_tree(&root);

    // ---------- 扫描 ----------
    let mut progress_count = 0usize;
    let summary = scan(&home, &settings, &registry, &mut |_| progress_count += 1, &|| false);
    assert!(!summary.cancelled);
    assert!(progress_count > 0, "扫描应产生进度事件");
    // 夹具 root 下匹配 3 个会话文件（session.jsonl / session.v2.jsonl / session.jsonl.zstd；deeper 层级不匹配）+ 1 个坏行会话
    assert_eq!(summary.total, 4);
    assert_eq!(summary.added, 4);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.updated, 0);

    let index = load_index(&home).expect("扫描后应写入索引");
    let parsed_count = index.sessions.iter().filter(|s| s.status == "parsed").count();
    let failed_count = index.sessions.iter().filter(|s| s.status == "failed").count();
    let archived_count = index.sessions.iter().filter(|s| s.status == "archived").count();
    // P2 内置适配器中 DSH 只会产出 parsed/failed；archived 仅来自 WorkBuddy（P3 接入）或 Unsupported，
    // 其扫描分支由 scan.rs 单测覆盖（MockAdapter），此处断言当前夹具的预期分布。
    assert_eq!(parsed_count, 3);
    assert_eq!(failed_count, 1);
    assert_eq!(archived_count, 0);
    let bad = index
        .sessions
        .iter()
        .find(|s| s.id == "dsh:ws-beta/broken/session.jsonl")
        .expect("坏行会话应入库");
    assert_eq!(bad.status, "failed");
    assert!(bad.error.as_deref().map(|e| !e.is_empty()).unwrap_or(false));
    let dsh_source = index.sources.iter().find(|s| s.harness == "dsh").unwrap();
    assert_eq!(dsh_source.failed_count, 1);

    // ---------- 查询列表 ----------
    let all = list_sessions(&home, &IndexQuery::default());
    assert_eq!(all.total, 4);
    assert_eq!(all.counts.parsed, 3);
    assert_eq!(all.counts.failed, 1);
    // 默认按 started_at 降序：有开始时间的降序排列，缺失时间排最后
    let times: Vec<Option<String>> = all
        .sessions
        .iter()
        .map(|s| s.started_at.map(|t| t.to_rfc3339()))
        .collect();
    let present: Vec<String> = times.iter().flatten().cloned().collect();
    let mut sorted = present.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(present, sorted, "有开始时间的会话应按降序排列");
    let first_none = times.iter().position(|t| t.is_none());
    if let Some(pos) = first_none {
        assert!(times[pos..].iter().all(|t| t.is_none()), "缺失时间应排在最后");
    }

    let only_parsed = list_sessions(
        &home,
        &IndexQuery {
            status: Some("parsed".into()),
            ..Default::default()
        },
    );
    assert_eq!(only_parsed.sessions.len(), 3);
    let only_failed = list_sessions(
        &home,
        &IndexQuery {
            status: Some("failed".into()),
            ..Default::default()
        },
    );
    assert_eq!(only_failed.sessions.len(), 1);
    let by_keyword = list_sessions(
        &home,
        &IndexQuery {
            keyword: Some("登录页".into()),
            harness: Some("dsh".into()),
            ..Default::default()
        },
    );
    // session.jsonl 与等价的 .zstd 解压后标题相同，均命中关键词
    assert_eq!(by_keyword.sessions.len(), 2);
    let target_id = "dsh:ws-alpha/auth-refactor/session.jsonl";
    assert!(by_keyword.sessions.iter().any(|s| s.id == target_id));
    assert!(by_keyword.sessions.iter().all(|s| s.title.contains("登录页")));

    // ---------- 详情 RunIR ----------
    let dto = session_run(&home, &registry, target_id).expect("读取会话详情");
    assert_eq!(dto.session.status, "parsed");
    let run = dto.run.as_ref().expect("解析态应返回 RunIR");
    assert_eq!(run.id, target_id);
    assert_eq!(run.steps.len(), 3, "夹具会话为 user + tool_call + tool_result 三步");
    assert_eq!(run.cwd.as_deref(), Some(ws_str.as_str()));
    let collected = dto
        .collected_files
        .iter()
        .find(|f| f.rel_path.as_deref() == Some("src/login.ts"))
        .expect("应采集到工作区内文件");
    assert!(collected.exists);
    assert_eq!(serde_json::to_string(&collected.role).unwrap(), "\"output\"");
    assert!(collected.sha256.as_deref().map(|s| s.len() == 64).unwrap_or(false));
    assert!(dto.unresolved.is_empty());

    // 预检前记录输出目录状态（应不存在，预检零副作用）
    assert!(!out_root.exists());
    let req = ExportRequest {
        session_ids: vec![target_id.to_string()],
        profile: Profile::Annotation,
        out_dir: Some(out_root.to_string_lossy().into_owned()),
        retry_of: None,
    };
    let pf = preflight(&home, &registry, &settings, &req).expect("预检应成功");
    assert!(pf.blocking_errors.is_empty(), "预检不应有阻断：{:?}", pf.blocking_errors);
    assert_eq!(pf.profile, "annotation");
    assert_eq!(pf.ruleset_version, "v1.3.0");
    assert_eq!(pf.lexicon_hash.len(), 64);
    assert!(!pf.lexicon_hash_short.is_empty());
    assert!(pf.lexicon_entries > 0);
    assert_eq!(pf.job_names.len(), 1);
    assert!(pf.job_names[0].starts_with("job_"));
    assert!(pf.estimated_files > 0);
    assert!(pf.estimated_bytes > 0);
    assert!(pf.will_write.iter().any(|i| i.label == "trajectory/run.redacted.jsonl"));
    assert!(pf.will_write.iter().any(|i| i.label.starts_with("artifacts/")));
    assert!(pf.will_write.iter().any(|i| i.label.contains("manifest")));
    assert!(!out_root.exists(), "预检不得创建输出目录");
    let pf_text = serde_json::to_string(&pf).unwrap();
    assert_no_sensitive(&pf_text, "预检 DTO");

    // ---------- 导出（第一次） ----------
    let mut events = Vec::new();
    let job_ids = vec!["job-e2e-1".to_string()];
    let batch1 = run_export(
        &home,
        &registry,
        &settings,
        &req,
        "batch-e2e-1",
        &job_ids,
        &mut |p| events.push(p),
        &|| false,
    );
    assert_eq!(batch1.jobs.len(), 1);
    let job1 = &batch1.jobs[0];
    assert_eq!(job1.status, ExportJobStatus::Succeeded, "导出失败: {:?}", job1.error);
    let job_dir1 = PathBuf::from(job1.job_dir.as_ref().expect("成功任务应有产物目录"));
    assert!(job_dir1.is_dir());

    // 事件：四阶段 done + 终态 succeeded + session_index/session_total
    for stage in ["align", "redact", "pack", "rescan"] {
        assert!(
            events.iter().any(|e| e.stage == stage && e.stage_state == "done"),
            "缺少阶段 done 事件: {stage}"
        );
    }
    assert!(events.iter().any(|e| e.job_state == "succeeded"));
    assert!(events.iter().all(|e| e.session_index == 0 && e.session_total == 1));

    // 目录结构
    let files1 = list_files(&job_dir1);
    for required in [
        "manifest.json",
        "trajectory/run.redacted.jsonl",
        "artifacts/src/login.ts",
        "redact_report.json",
        "RULESET_VERSION",
    ] {
        assert!(files1.iter().any(|f| f == required), "缺少产物文件 {required}: {files1:?}");
    }
    assert!(!files1.iter().any(|f| f.starts_with("raw/")), "annotation 不得含 raw/");
    assert_eq!(
        fs::read_to_string(job_dir1.join("RULESET_VERSION")).unwrap(),
        "v1.3.0\n"
    );
    // staging 无残留
    let leftovers: Vec<_> = fs::read_dir(&out_root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".staging_"))
        .collect();
    assert!(leftovers.is_empty(), "输出目录残留 staging: {leftovers:?}");

    // manifest 必填字段
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir1.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert_eq!(manifest["run_id"], target_id);
    assert_eq!(manifest["harness"], "dsh");
    assert_eq!(manifest["parse_status"], "parsed");
    assert_eq!(manifest["profile"], "annotation");
    assert_eq!(manifest["ruleset_version"], "v1.3.0");
    assert_eq!(manifest["lexicon_hash"].as_str().unwrap().len(), 64);
    assert_eq!(manifest["adapter_id"], "dsh");
    assert_eq!(manifest["adapter_version"], "1.1.0");
    assert_eq!(manifest["source_session_id"].as_str().unwrap().len(), 16);
    assert!(manifest["archived_reason"].is_null());
    assert!(manifest["job_name"].as_str().unwrap().starts_with("job_"));
    assert!(manifest["created_at"].as_str().map(|s| !s.is_empty()).unwrap_or(false));
    let mf_files = manifest["files"].as_array().unwrap();
    let mf_paths: Vec<&str> = mf_files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    for p in ["trajectory/run.redacted.jsonl", "artifacts/src/login.ts", "redact_report.json", "RULESET_VERSION"] {
        assert!(mf_paths.contains(&p), "manifest.files 缺少 {p}: {mf_paths:?}");
    }
    assert!(!mf_paths.contains(&"manifest.json"), "manifest 自身不列入 files");
    let manifest_text = fs::read_to_string(job_dir1.join("manifest.json")).unwrap();
    assert_no_sensitive(&manifest_text, "manifest");
    assert!(
        !manifest_text.contains(&root.to_string_lossy().to_string())
            && !manifest_text.contains(&workspace.to_string_lossy().to_string()),
        "manifest 不应包含原始绝对路径"
    );

    // 报告
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir1.join("redact_report.json")).unwrap()).unwrap();
    assert_eq!(report["rescan"]["status"], "PASS");
    assert_eq!(report["profile"], "annotation");
    assert_eq!(report["ruleset_version"], "1.3.0");
    assert!(report["summary"]["total_hits"].as_u64().unwrap() > 0, "应产生脱敏命中");

    // 整包文本：无原始敏感串；统计与磁盘一致
    let package_text = walk_text(&job_dir1);
    assert_no_sensitive(&package_text, "导出包");
    assert_eq!(job1.stats.files_written as usize, files1.len());
    assert!(job1.stats.total_hits > 0);
    assert!(job1.stats.package_bytes > 0);
    assert!(job1.report_summary.is_some());

    // ---------- 确定性：同输入再导出 ----------
    let job_ids2 = vec!["job-e2e-2".to_string()];
    let batch2 = run_export(&home, &registry, &settings, &req, "batch-e2e-2", &job_ids2, &mut |_| {}, &|| false);
    let job2 = &batch2.jobs[0];
    assert_eq!(job2.status, ExportJobStatus::Succeeded, "二次导出失败: {:?}", job2.error);
    let job_dir2 = PathBuf::from(job2.job_dir.as_ref().unwrap());
    assert_ne!(job_dir1, job_dir2, "同名 job 应自动追加冲突后缀");
    assert_eq!(
        fs::read(job_dir1.join("trajectory/run.redacted.jsonl")).unwrap(),
        fs::read(job_dir2.join("trajectory/run.redacted.jsonl")).unwrap(),
        "trajectory 应字节级确定"
    );
    let report2: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir2.join("redact_report.json")).unwrap()).unwrap();
    for key in ["summary", "samples", "heuristics", "rescan", "profile", "ruleset_version", "lexicon_hash"] {
        assert_eq!(report[key], report2[key], "report 核心字段 {key} 应确定一致");
    }
    let manifest2: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(job_dir2.join("manifest.json")).unwrap()).unwrap();
    for key in [
        "schema_version",
        "traceledger_version",
        "run_id",
        "harness",
        "parse_status",
        "profile",
        "ruleset_version",
        "lexicon_hash",
        "adapter_id",
        "adapter_version",
        "source_session_id",
        "archived_reason",
        "warnings",
    ] {
        assert_eq!(manifest[key], manifest2[key], "manifest 字段 {key} 应确定一致");
    }
    // files[] 中除 redact_report.json（含 generated_at 时间戳）外应确定一致
    let files_without_report = |m: &serde_json::Value| -> Vec<serde_json::Value> {
        m["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["path"] != "redact_report.json")
            .cloned()
            .collect()
    };
    assert_eq!(
        files_without_report(&manifest),
        files_without_report(&manifest2),
        "manifest.files（除报告外）应确定一致"
    );

    // ---------- 源夹具只读：内容与 mtime 均未变化 ----------
    let after = snapshot_tree(&root);
    assert_eq!(before.len(), after.len(), "源目录文件数不应变化");
    for (rel, (mtime_before, bytes_before)) in &before {
        let (mtime_after, bytes_after) = after.get(rel).unwrap_or_else(|| panic!("源文件丢失: {rel:?}"));
        assert_eq!(mtime_before, mtime_after, "源文件 mtime 被修改: {rel:?}");
        assert_eq!(bytes_before, bytes_after, "源文件内容被修改: {rel:?}");
    }
    // 工作区源文件也未被修改
    let ws_after = fs::read_to_string(&workspace_file).unwrap();
    assert!(ws_after.contains("13800001234"), "采集/导出不得修改工作区文件");
}
