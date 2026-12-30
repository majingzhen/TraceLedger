//! 端到端：WorkBuddy 合成夹具 → 扫描索引 → 归档详情/预检 → 归档与结构化导出 → 复扫与历史。
//!
//! 全部使用 `fixtures/workbuddy/root` 的合成数据（拷贝到临时目录后操作），不触碰任何真实数据根。

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use tl_app::{
    load_history, load_index, run_export, run_preflight, scan, session_run, AppSettings, ExportRequest,
    AdapterRegistry, ExportJobStatus,
};
use tl_ir::Profile;
use tl_pack::{Manifest, PackageAction, PackageParseStatus};
use tl_redact::{RedactReport, RescanStatus};

const ARCHIVE_ID: &str =
    "workbuddy:projects/C-Users-alex-DemoProject/archive-demo";
const BAD_JSON_ID: &str =
    "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000002.jsonl";
const PARSED_ID: &str =
    "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000001.jsonl";
const FAKE_PHONE: &str = "13800138000";
const FAKE_SECRET: &str = "synthetic-secret-value";
const FAKE_AWS_KEY: &str = "AKIAIOSFODNN7EXAMPLE";

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/workbuddy/root")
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

/// 让文件在测试中不可读：Windows 用独占字节锁（同进程其他句柄读取失败），Unix 用 chmod 000。
struct LockGuard {
    #[cfg(windows)]
    _file: File,
    #[cfg(unix)]
    path: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o644));
        }
    }
}

#[cfg(windows)]
fn lock_for_unreadable(path: &Path) -> LockGuard {
    let file = File::open(path).unwrap();
    file.lock().unwrap();
    LockGuard { _file: file }
}

#[cfg(unix)]
fn lock_for_unreadable(path: &Path) -> LockGuard {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    LockGuard {
        path: path.to_path_buf(),
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
    registry: AdapterRegistry,
    settings: AppSettings,
    _lock: LockGuard,
}

fn setup() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let root = tmp.path().join("root");
    copy_dir(&fixture_root(), &root);
    let restricted = root
        .join("projects/C-Users-alex-DemoProject/archive-demo/restricted.log");
    let lock = lock_for_unreadable(&restricted);
    let mut registry = AdapterRegistry::new();
    registry.register(std::sync::Arc::new(tl_adapter_workbuddy::WorkBuddyAdapter::new()));
    let settings = AppSettings {
        workbuddy_root: Some(root.to_string_lossy().into_owned()),
        dsh_root: Some(tmp.path().join("no-dsh").to_string_lossy().into_owned()),
        out_dir: Some(tmp.path().join("exports").to_string_lossy().into_owned()),
        ..Default::default()
    };
    Env {
        _tmp: tmp,
        home,
        root,
        registry,
        settings,
        _lock: lock,
    }
}

fn scan_all(env: &Env) {
    let summary = scan(&env.home, &env.settings, &env.registry, &mut |_| {}, &|| false);
    assert!(!summary.cancelled);
    assert_eq!(summary.failed, 0, "WorkBuddy 坏文件应降级为归档而不是失败");
}

fn walk_all_text(dir: &Path) -> String {
    fn walk(dir: &Path, out: &mut Vec<u8>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.extend_from_slice(&fs::read(&p).unwrap());
                out.push(b'\n');
            }
        }
    }
    let mut buf = Vec::new();
    walk(dir, &mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn workbuddy_scan_index_marks_archived_without_timeline() {
    let env = setup();
    scan_all(&env);
    let index = load_index(&env.home).unwrap();
    let ids: Vec<&str> = index.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 4, "ids={:?}", ids);
    for id in &ids {
        assert!(id.starts_with("workbuddy:"), "id 前缀：{}", id);
        assert!(!id.contains('\\'), "id 只允许 /：{}", id);
    }

    let archived = index.find(ARCHIVE_ID).unwrap();
    assert_eq!(archived.status, "archived");
    assert_eq!(archived.summary, "原始归档，未识别到结构化步骤");
    assert!(archived.step_count.is_none());
    assert!(archived.tool_call_count.is_none());
    assert!(archived.error.is_none(), "归档会话 error 保持为空");
    assert!(archived.archived_reason.as_deref().unwrap().contains("未识别到受支持的结构化消息格式"));
    assert_eq!(archived.archived_file_count, Some(5));
    assert_eq!(archived.title, "archive-demo");

    // 坏 JSON 文件降级为归档（不标 failed）
    let bad = index.find(BAD_JSON_ID).unwrap();
    assert_eq!(bad.status, "archived");
    assert!(bad.error.is_none());
    assert!(bad.archived_reason.as_deref().unwrap().contains("第 2 行"));
    assert_eq!(bad.archived_file_count, Some(2));

    // 可解析会话走 parsed
    let parsed = index.find(PARSED_ID).unwrap();
    assert_eq!(parsed.status, "parsed");
    assert_eq!(parsed.step_count, Some(5));

    // 详情：归档会话不返回 RunIR（无时间线），返回归档文件清单
    let dto = session_run(&env.home, &env.registry, ARCHIVE_ID).unwrap();
    assert!(dto.run.is_none(), "归档会话不得返回 RunIR");
    assert_eq!(dto.session.status, "archived");
    let rels: Vec<&str> = dto
        .collected_files
        .iter()
        .map(|f| f.rel_path.as_deref().unwrap())
        .collect();
    assert_eq!(rels, vec![".env", "chat.json", "logo.png", "notes.md", "restricted.log"]);
    let restricted = dto
        .collected_files
        .iter()
        .find(|f| f.rel_path.as_deref() == Some("restricted.log"))
        .unwrap();
    assert!(restricted.exists);
    assert!(restricted.sha256.is_none(), "不可读文件 sha256=None");
    let read_err = restricted.read_error.as_deref().unwrap();
    assert!(
        read_err.contains("无法打开文件") || read_err.contains("读取失败"),
        "read_error={}",
        read_err
    );
    let notes = dto
        .collected_files
        .iter()
        .find(|f| f.rel_path.as_deref() == Some("notes.md"))
        .unwrap();
    assert_eq!(notes.sha256.as_ref().unwrap().len(), 64);
    assert_eq!(notes.size, Some(72));
    assert!(notes.read_error.is_none());
}

#[test]
fn workbuddy_archived_preflight_counts_secret_files_and_lists_artifacts() {
    let env = setup();
    scan_all(&env);
    let req = ExportRequest {
        session_ids: vec![ARCHIVE_ID.to_string()],
        profile: Profile::Annotation,
        out_dir: env.settings.out_dir.clone(),
        retry_of: None,
    };
    let pf = run_preflight(&env.home, &env.registry, &env.settings, &req).unwrap();
    assert!(pf.blocking_errors.is_empty(), "blocking={:?}", pf.blocking_errors);
    assert_eq!(pf.secret_file_hits, 1, "归档内 .env 计 1 次密钥文件命中");
    assert!(
        pf.will_write.iter().all(|w| !w.label.contains("trajectory")),
        "归档会话 will_write 不得包含 trajectory：{:?}",
        pf.will_write
    );
    // chat.json + notes.md 全文脱敏写入，.env 作为标记文件写入 → 3 个写入 artifacts 的文件
    assert!(
        pf.will_write.iter().any(|w| w.label.starts_with("artifacts/ · 3 个脱敏后文件")),
        "will_write={:?}",
        pf.will_write
    );
    assert!(pf
        .will_write
        .iter()
        .any(|w| w.label == "manifest · redact_report · RULESET_VERSION"));
    let skip = |name: &str| pf.will_skip.iter().find(|s| s.name == name).cloned();
    assert_eq!(skip(".env").unwrap().reason_kind, "secret_file");
    assert_eq!(skip("logo.png").unwrap().reason_kind, "binary");
    assert_eq!(skip("logo.png").unwrap().policy_label, "仅元数据 + sha256");
    assert_eq!(skip("restricted.log").unwrap().reason_kind, "unreadable");
    assert!(skip("notes.md").is_none());
    assert!(skip("chat.json").is_none());
    assert!(pf.sessions.iter().any(|s| s.id == ARCHIVE_ID && s.status == "archived"));
}

#[test]
fn workbuddy_archived_export_is_file_level_redacted_rescanned_and_recorded() {
    let env = setup();
    scan_all(&env);
    let out = env.settings.out_dir.clone().unwrap();
    let req = ExportRequest {
        session_ids: vec![ARCHIVE_ID.to_string()],
        profile: Profile::Annotation,
        out_dir: Some(out.clone()),
        retry_of: None,
    };
    let job_ids = vec![uuid::Uuid::new_v4().to_string()];
    let batch = run_export(
        &env.home,
        &env.registry,
        &env.settings,
        &req,
        "batch-archive",
        &job_ids,
        &mut |_| {},
        &|| false,
    );
    assert_eq!(batch.jobs.len(), 1);
    let job = &batch.jobs[0];
    assert_eq!(job.status, ExportJobStatus::Succeeded, "err={:?}", job.error);
    let job_dir = PathBuf::from(job.job_dir.as_ref().unwrap());
    assert!(job_dir.exists());

    // 无 trajectory/
    assert!(!job_dir.join("trajectory").exists(), "归档包不得包含 trajectory/");
    assert!(job_dir.join("manifest.json").exists());
    assert!(job_dir.join("redact_report.json").exists());
    assert!(job_dir.join("RULESET_VERSION").exists());

    // manifest：parse_status=archived、archived_reason 非空、harness=workbuddy
    let manifest: Manifest =
        serde_json::from_str(&fs::read_to_string(job_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.parse_status, PackageParseStatus::Archived);
    assert!(manifest.archived_reason.as_deref().unwrap().contains("未识别到受支持的结构化消息格式"));
    assert_eq!(manifest.harness, "workbuddy");
    assert_eq!(manifest.run_id, ARCHIVE_ID);
    assert_eq!(manifest.adapter_id, "workbuddy");
    let find_file = |name: &str| manifest.files.iter().find(|f| f.path.ends_with(name)).cloned();

    // notes.md：手机号脱敏为 [PHONE_n]
    let notes_entry = find_file("notes.md").unwrap();
    assert_eq!(notes_entry.action, PackageAction::Written);
    let notes_path = job_dir.join(&notes_entry.path);
    let notes_text = fs::read_to_string(&notes_path).unwrap();
    assert!(notes_text.contains("[PHONE_"), "notes.md 未脱敏手机号：{}", notes_text);
    assert!(!notes_text.contains(FAKE_PHONE));
    assert!(!notes_text.contains("client@example.com"), "邮箱也应被脱敏");

    // .env：整文件替换为标记文件
    let env_entry = find_file(".env").unwrap();
    assert_eq!(env_entry.action, PackageAction::Marker);
    let env_text = fs::read_to_string(job_dir.join(&env_entry.path)).unwrap();
    assert_eq!(env_text, "[REDACTED_SECRET_FILE]\n");
    assert!(!env_text.contains(FAKE_SECRET));

    // logo.png：不进 artifacts，但在 manifest files[] 且 action=metadata_only
    let logo_entry = find_file("logo.png").unwrap();
    assert_eq!(logo_entry.action, PackageAction::MetadataOnly);
    assert_eq!(logo_entry.path, "artifacts/logo.png");
    assert!(!job_dir.join("artifacts/logo.png").exists(), "metadata_only 文件不得落盘");
    assert!(!job_dir.join("artifacts").join("logo.png").exists());

    // 不可读与缺失文件不进入 manifest
    assert!(find_file("restricted.log").is_none(), "不可读文件不应进入产物");
    assert!(manifest.files.iter().all(|f| f.action != PackageAction::MetadataOnly || f.path.contains("logo.png")));

    // 整包复扫 PASS
    let report: RedactReport =
        serde_json::from_str(&fs::read_to_string(job_dir.join("redact_report.json")).unwrap()).unwrap();
    assert_eq!(report.rescan.status, RescanStatus::Pass);
    assert_eq!(report.rescan.hits, Default::default());

    // 全包检索：假手机号 / 假密钥 / 假 AWS key 原文 0 命中
    let all_text = walk_all_text(&job_dir);
    assert!(!all_text.contains(FAKE_PHONE), "包内出现原始手机号");
    assert!(!all_text.contains(FAKE_SECRET), "包内出现原始密钥");
    assert!(!all_text.contains(FAKE_AWS_KEY), "包内出现原始 AWS key");

    // 无 staging 残留
    let leftovers: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".staging_"))
        .collect();
    assert!(leftovers.is_empty());

    // export_history.json 产生记录，报告可回看
    let hist = load_history(&env.home);
    let entry = hist
        .entries
        .iter()
        .find(|e| e.session_id == ARCHIVE_ID && e.status == "succeeded")
        .expect("归档导出应写入历史");
    assert_eq!(entry.job_id, job.job_id);
    assert_eq!(entry.job_dir.as_deref(), Some(job_dir.to_string_lossy().as_ref()));
    assert_eq!(entry.report.rescan.status, RescanStatus::Pass);
    assert!(tl_app::latest_report(&env.home, ARCHIVE_ID).is_some());
}

#[test]
fn workbuddy_archived_export_survives_file_removed_after_scan() {
    let env = setup();
    scan_all(&env);
    // 扫描后删除 notes.md：重新枚举归档清单时该文件已不存在，导出不阻断、不再包含它
    fs::remove_file(
        env.root
            .join("projects/C-Users-alex-DemoProject/archive-demo/notes.md"),
    )
    .unwrap();
    let req = ExportRequest {
        session_ids: vec![ARCHIVE_ID.to_string()],
        profile: Profile::Annotation,
        out_dir: env.settings.out_dir.clone(),
        retry_of: None,
    };
    let pf = run_preflight(&env.home, &env.registry, &env.settings, &req).unwrap();
    assert!(pf.blocking_errors.is_empty(), "blocking={:?}", pf.blocking_errors);
    assert!(pf.will_skip.iter().all(|s| s.name != "notes.md"));
    assert_eq!(pf.secret_file_hits, 1);
    assert!(pf
        .will_write
        .iter()
        .any(|w| w.label.starts_with("artifacts/ · 2 个脱敏后文件")));

    let job_ids = vec![uuid::Uuid::new_v4().to_string()];
    let batch = run_export(
        &env.home,
        &env.registry,
        &env.settings,
        &req,
        "batch-archive-missing",
        &job_ids,
        &mut |_| {},
        &|| false,
    );
    let job = &batch.jobs[0];
    assert_eq!(job.status, ExportJobStatus::Succeeded, "err={:?}", job.error);
    let job_dir = PathBuf::from(job.job_dir.as_ref().unwrap());
    let manifest: Manifest =
        serde_json::from_str(&fs::read_to_string(job_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.parse_status, PackageParseStatus::Archived);
    assert!(manifest.files.iter().all(|f| !f.path.ends_with("notes.md")));
    assert!(manifest.files.iter().any(|f| f.path.ends_with(".env")));
    let all_text = walk_all_text(&job_dir);
    assert!(!all_text.contains(FAKE_PHONE));
    assert!(!all_text.contains(FAKE_SECRET));
}

#[test]
fn workbuddy_parsed_export_uses_parsed_path_and_passes_rescan() {
    let env = setup();
    scan_all(&env);
    let req = ExportRequest {
        session_ids: vec![PARSED_ID.to_string()],
        profile: Profile::Annotation,
        out_dir: env.settings.out_dir.clone(),
        retry_of: None,
    };
    let pf = run_preflight(&env.home, &env.registry, &env.settings, &req).unwrap();
    assert!(pf.blocking_errors.is_empty(), "blocking={:?}", pf.blocking_errors);
    assert!(pf.will_write.iter().any(|w| w.label == "trajectory/run.redacted.jsonl"));
    let job_ids = vec![uuid::Uuid::new_v4().to_string()];
    let batch = run_export(
        &env.home,
        &env.registry,
        &env.settings,
        &req,
        "batch-parsed",
        &job_ids,
        &mut |_| {},
        &|| false,
    );
    let job = &batch.jobs[0];
    assert_eq!(job.status, ExportJobStatus::Succeeded, "err={:?}", job.error);
    let job_dir = PathBuf::from(job.job_dir.as_ref().unwrap());
    assert!(job_dir.join("trajectory/run.redacted.jsonl").exists());
    let manifest: Manifest =
        serde_json::from_str(&fs::read_to_string(job_dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.parse_status, PackageParseStatus::Parsed);
    assert!(manifest.archived_reason.is_none());
    let report: RedactReport =
        serde_json::from_str(&fs::read_to_string(job_dir.join("redact_report.json")).unwrap()).unwrap();
    assert_eq!(report.rescan.status, RescanStatus::Pass);
    let all_text = walk_all_text(&job_dir);
    assert!(!all_text.contains(FAKE_PHONE), "包内出现原始手机号");
    assert!(!all_text.contains(FAKE_AWS_KEY), "包内出现原始 AWS key");
    // parsed 会话的产物无 archived 标记
    assert!(!job_dir.join("raw").exists());
}
