//! 服务层聚合：把注册表 / 索引 / 规则词表 / 历史 / 导出管理器编排成 IPC 可直接返回的 DTO。

use std::fs;
use std::path::Path;

use chrono::Utc;
use serde_json::Value;

use crate::archive::{archive_collected_files, list_archive};
use crate::collector::collect_artifacts;
use crate::dto::{
    AboutDto, ApiError, SessionGitDto, SessionListDto, SessionRunDto, SessionSourceInfo, SourceProbeDto,
    StatusCounts, TestSourceResult,
};
use crate::export_job::ExportManager;
use crate::history::{find_by_job_id, latest_for_session, HistoryEntry};
use crate::index::{load_index, SessionEntry};
use crate::query::{query_sessions, IndexQuery};
use crate::registry::{source_group, AdapterRegistry, RootProbe, RootProbeStatus};
use crate::rules::ruleset_summary;
use crate::scan::load_run_for_entry;
use crate::settings::{AppSettings, SettingsStore};

fn env_root_source(harness: &str) -> &'static str {
    let key = match harness {
        "dsh" => "DSH_HOME",
        "codex" => "CODEX_HOME",
        "claude_code" => "CLAUDE_CONFIG_DIR",
        "workbuddy" => "WORKBUDDY_HOME",
        _ => return "default",
    };
    match std::env::var_os(key) {
        Some(v) if !v.is_empty() => "env",
        _ => "default",
    }
}

/// 探测所有已注册数据源（只读），并尽量合并已保存索引中的计数。
pub fn probe_sources(
    home: &Path,
    registry: &AdapterRegistry,
    settings: &AppSettings,
) -> Vec<SourceProbeDto> {
    let index = load_index(home);
    let mut out: Vec<SourceProbeDto> = Vec::new();
    for adapter in registry.list() {
        let harness = adapter.id().to_string();
        let (roots, root_source): (Vec<std::path::PathBuf>, &str) =
            match settings.root_override(&harness) {
                Some(v) => (vec![std::path::PathBuf::from(v)], "settings"),
                None => (adapter.default_roots(), env_root_source(&harness)),
            };
        let mut probes: Vec<RootProbe> = roots
            .iter()
            .map(|r| registry.probe_root(&harness, r))
            .collect();
        let chosen = if probes.is_empty() {
            RootProbe {
                harness: harness.clone(),
                root: String::new(),
                status: RootProbeStatus::NotFound,
            }
        } else if let Some(pos) = probes
            .iter()
            .position(|p| matches!(p.status, RootProbeStatus::Found { .. }))
        {
            probes.remove(pos)
        } else if let Some(pos) = probes
            .iter()
            .position(|p| matches!(p.status, RootProbeStatus::Empty))
        {
            probes.remove(pos)
        } else {
            probes.remove(0)
        };
        let mut dto = SourceProbeDto::from_probe(&chosen);
        dto.roots = roots.iter().map(|r| r.to_string_lossy().into_owned()).collect();
        dto.root_source = root_source.to_string();
        if let Some(idx) = &index {
            if let Some(src) = idx
                .sources
                .iter()
                // 状态以实时探测为准；索引与其不一致说明已过期，不采用
                .find(|s| s.harness == harness && s.root == dto.root && s.status == dto.status)
            {
                dto.session_count = src.session_count;
                dto.archived_count = src.archived_count;
                dto.failed_count = src.failed_count;
                dto.reason = src.reason.clone();
                dto.from_index = true;
            }
            if let Some(reader) = registry.legacy_export.as_ref().filter(|r| source_group(r.id()) == harness) {
                for imported in idx.sessions.iter().filter(|s| s.harness == reader.id()) {
                    dto.session_count += 1;
                    dto.failed_count += usize::from(imported.status == "failed");
                    dto.archived_count += usize::from(imported.status == "archived");
                    dto.from_index = true;
                }
                if dto.session_count > 0 && matches!(dto.status.as_str(), "empty" | "not_found") {
                    dto.status = "found".into();
                }
            }
        }
        out.push(dto);
    }
    out
}

pub fn list_sessions(home: &Path, query: &IndexQuery) -> SessionListDto {
    let Some(index) = load_index(home) else {
        return SessionListDto {
            scanned_at: None,
            total: 0,
            counts: StatusCounts::default(),
            sessions: Vec::new(),
        };
    };
    let mut counts = StatusCounts::default();
    for s in &index.sessions {
        counts.all += 1;
        match s.status.as_str() {
            "parsed" => counts.parsed += 1,
            "archived" => counts.archived += 1,
            _ => counts.failed += 1,
        }
    }
    let sessions = query_sessions(&index, query, Utc::now());
    SessionListDto {
        scanned_at: Some(index.scanned_at),
        total: index.sessions.len(),
        counts,
        sessions,
    }
}

fn find_entry(home: &Path, session_id: &str) -> Result<SessionEntry, ApiError> {
    let index = load_index(home).ok_or_else(|| ApiError::new("INDEX_NOT_FOUND", "尚未扫描，请先在首页重新扫描"))?;
    index
        .find(session_id)
        .cloned()
        .ok_or_else(|| ApiError::new("SESSION_NOT_FOUND", format!("会话不存在：{}", session_id)))
}

pub fn session_run(
    home: &Path,
    registry: &AdapterRegistry,
    session_id: &str,
) -> Result<SessionRunDto, ApiError> {
    let mut entry = find_entry(home, session_id)?;
    if entry.status != "parsed" {
        // 归档会话：返回归档文件清单（供详情归档面板），不构造时间线
        let collected_files = if entry.status == "archived" {
            list_archive(registry, &entry)
                .map(|listing| archive_collected_files(&entry, &listing.files))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        entry.harness = source_group(&entry.harness).into();
        return Ok(SessionRunDto {
            source_digest: None,
            session: entry,
            run: None,
            collected_files,
            unresolved: Vec::new(),
        });
    }
    let mut run = load_run_for_entry(home, registry, &entry)
        .map_err(|e| ApiError::new("LOAD_RUN_FAILED", format!("读取会话失败：{}", e)))?;
    let collected = collect_artifacts(&run);
    // 引用摘要基于原始记录，界面分组只应用于返回值。
    let source_digest = crate::task_sources::source_digest(&entry, &run);
    let group = source_group(&entry.harness);
    if entry.harness != group {
        entry.harness = group.into();
        run.harness = entry.harness.clone();
        run.extensions.insert("client".into(), "历史导入".into());
    }
    Ok(SessionRunDto {
        source_digest: Some(source_digest),
        session: entry,
        run: Some(run),
        collected_files: collected.files,
        unresolved: collected.unresolved,
    })
}

/// 会话 Git 对齐（未脱敏）：需启动 git 子进程，与 [`session_run`] 分开，供详情页后台加载。
pub fn session_git(
    home: &Path,
    registry: &AdapterRegistry,
    session_id: &str,
) -> Result<SessionGitDto, ApiError> {
    let entry = find_entry(home, session_id)?;
    if entry.status != "parsed" {
        return Ok(SessionGitDto { git: None, reason: None });
    }
    let mut run = load_run_for_entry(home, registry, &entry)
        .map_err(|e| ApiError::new("LOAD_RUN_FAILED", format!("读取会话失败：{}", e)))?;
    let collected = collect_artifacts(&run);
    let padding = SettingsStore::open_at(home).settings().git_padding_minutes;
    crate::git_align::align_and_attach(&mut run, &collected.files, padding, Utc::now());
    let reason = run.extensions.get("git_reason").and_then(|v| v.as_str()).map(str::to_string);
    Ok(SessionGitDto { git: run.git, reason })
}

fn parent_dir(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

pub fn session_source_info(home: &Path, session_id: &str) -> Result<SessionSourceInfo, ApiError> {
    let entry = find_entry(home, session_id)?;
    let source_dir = parent_dir(&entry.source_path);
    let exists = Path::new(&entry.source_path).exists();
    let (cwd, open_dir) = if entry.status == "parsed" {
        let cwd = load_run_for_entry(home, &AdapterRegistry::builtin(), &entry)
            .ok()
            .and_then(|r| r.cwd)
            .filter(|c| !c.trim().is_empty());
        let open = match &cwd {
            Some(c) if Path::new(c).is_dir() => c.clone(),
            _ => source_dir.clone(),
        };
        (cwd, open)
    } else {
        (None, source_dir.clone())
    };
    Ok(SessionSourceInfo {
        session_id: entry.id,
        source_path: entry.source_path,
        source_dir,
        cwd,
        exists,
        harness: source_group(&entry.harness).into(),
        open_dir,
    })
}

pub fn about(home: &Path) -> Result<AboutDto, ApiError> {
    let sum = ruleset_summary(home)?;
    Ok(AboutDto {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        product_name: "轨迹账本".to_string(),
        ruleset_version: sum.ruleset_version,
        lexicon_hash: sum.lexicon_hash,
        lexicon_hash_short: sum.lexicon_hash_short,
        lexicon_entries: sum.lexicon_entries,
        lexicon_enabled: sum.lexicon_enabled,
        offline_note: "无账号 · 无云同步 · 无遥测 · 默认本地处理，使用外部模型前按次确认。".to_string(),
    })
}

/// 设置补丁：只覆盖 patch 中出现的键，保存前夹取与校验。
pub fn update_settings_patch(home: &Path, patch: &Value) -> Result<AppSettings, ApiError> {
    let obj = patch
        .as_object()
        .ok_or_else(|| ApiError::new("INVALID_ARGUMENT", "设置补丁必须是 JSON 对象"))?;
    let mut store = SettingsStore::open_at(home);
    let mut current = serde_json::to_value(store.settings())
        .map_err(|e| ApiError::new("INTERNAL", format!("读取当前设置失败：{}", e)))?;
    let cur_obj = current
        .as_object_mut()
        .ok_or_else(|| ApiError::new("INTERNAL", "当前设置结构异常"))?;
    for (k, v) in obj {
        if k == "schema_version" {
            continue;
        }
        cur_obj.insert(k.clone(), v.clone());
    }
    let next: AppSettings = serde_json::from_value(current)
        .map_err(|e| ApiError::new("INVALID_SETTINGS", format!("设置值不合法：{}", e)))?;
    store
        .save(next)
        .map_err(|e| ApiError::new("INVALID_SETTINGS", e))
}

pub fn test_source(registry: &AdapterRegistry, harness: &str, path: &str) -> TestSourceResult {
    let probe = registry.probe_root(harness, Path::new(path));
    let session_count = match &probe.status {
        RootProbeStatus::Found { session_count } => *session_count,
        _ => 0,
    };
    TestSourceResult { probe, session_count }
}

pub fn latest_report(home: &Path, session_id: &str) -> Option<HistoryEntry> {
    latest_for_session(home, session_id)
}

/// 读取某个 Job 的 `redact_report.json` 原件：优先活动管理器，其次历史记录中的 job_dir。
pub fn read_report_json(
    home: &Path,
    manager: Option<&ExportManager>,
    job_id: &str,
) -> Result<String, ApiError> {
    let job_dir = manager
        .and_then(|m| m.job_dir(job_id))
        .or_else(|| find_by_job_id(home, job_id).and_then(|e| e.job_dir));
    let Some(dir) = job_dir else {
        return Err(ApiError::new(
            "REPORT_NOT_FOUND",
            "产物目录已不存在，仅显示历史摘要",
        ));
    };
    let path = Path::new(&dir).join("redact_report.json");
    let text = fs::read_to_string(&path).map_err(|_| {
        ApiError::new("REPORT_NOT_FOUND", "产物目录已不存在，仅显示历史摘要")
    })?;
    serde_json::from_str::<Value>(&text)
        .map_err(|_| ApiError::new("REPORT_INVALID", "报告文件损坏，无法显示 JSON 原件"))?;
    Ok(text)
}

/// 供命令层调用的预检包装（显式 index 已加载时无副作用）。
pub fn preflight(
    home: &Path,
    registry: &AdapterRegistry,
    settings: &AppSettings,
    req: &crate::dto::ExportRequest,
) -> Result<crate::dto::PreflightDto, ApiError> {
    crate::preflight::run_preflight(home, registry, settings, req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{save_index, SessionEntry, SessionIndex, SourceEntry};
    use std::path::PathBuf;
    use tl_ir::Profile;

    fn entry(id: &str, harness: &str, status: &str) -> SessionEntry {
        SessionEntry {
            id: id.to_string(),
            harness: harness.to_string(),
            source_path: format!("/tmp/{}", id),
            cwd: None,
            title: format!("标题 {}", id),
            summary: "摘要".to_string(),
            started_at: None,
            ended_at: None,
            duration_ms: None,
            step_count: Some(1),
            tool_call_count: Some(0),
            status: status.to_string(),
            error: if status == "failed" { Some("坏行".into()) } else { None },
            cache_key: "k".into(),
            archived_reason: if status == "archived" { Some("原始归档".into()) } else { None },
            archived_file_count: if status == "archived" { Some(0) } else { None },
        }
    }

    #[test]
    fn list_sessions_counts_and_filters() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let empty = list_sessions(home, &IndexQuery::default());
        assert_eq!(empty.total, 0);
        assert!(empty.scanned_at.is_none());
        let idx = SessionIndex {
            schema_version: crate::index::INDEX_SCHEMA_VERSION,
            scanned_at: Utc::now(),
            sources: vec![],
            sessions: vec![
                entry("dsh:1", "dsh", "parsed"),
                entry("dsh:2", "dsh", "archived"),
                entry("wb:1", "workbuddy", "failed"),
            ],
        };
        save_index(home, &idx).unwrap();
        let all = list_sessions(home, &IndexQuery::default());
        assert_eq!(all.total, 3);
        assert_eq!(all.counts.all, 3);
        assert_eq!(all.counts.parsed, 1);
        assert_eq!(all.counts.archived, 1);
        assert_eq!(all.counts.failed, 1);
        let q = IndexQuery {
            status: Some("parsed".into()),
            ..Default::default()
        };
        let parsed = list_sessions(home, &q);
        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].id, "dsh:1");
    }

    #[test]
    fn source_info_and_missing_session_errors() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let idx = SessionIndex {
            schema_version: crate::index::INDEX_SCHEMA_VERSION,
            scanned_at: Utc::now(),
            sources: vec![SourceEntry {
                harness: "dsh".into(),
                root: d.path().to_string_lossy().into_owned(),
                status: "found".into(),
                session_count: 1,
                archived_count: 0,
                failed_count: 0,
                reason: None,
            }],
            sessions: vec![entry("dsh:1", "dsh", "archived")],
        };
        save_index(home, &idx).unwrap();
        let info = session_source_info(home, "dsh:1").unwrap();
        assert_eq!(info.open_dir, info.source_dir);
        assert!(info.cwd.is_none());
        let err = session_source_info(home, "nope").err().unwrap();
        assert_eq!(err.code, "SESSION_NOT_FOUND");
        let err = session_run(home, &AdapterRegistry::builtin(), "nope").err().unwrap();
        assert_eq!(err.code, "SESSION_NOT_FOUND");
    }

    #[test]
    fn settings_patch_rejects_bad_values_and_unknown_patch_shape() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let err = update_settings_patch(home, &Value::String("x".into())).err().unwrap();
        assert_eq!(err.code, "INVALID_ARGUMENT");
        let err = update_settings_patch(home, &serde_json::json!({"theme": "neon"})).err().unwrap();
        assert_eq!(err.code, "INVALID_SETTINGS");
        let updated = update_settings_patch(home, &serde_json::json!({"theme": "dark", "git_padding_minutes": 99})).unwrap();
        assert_eq!(updated.git_padding_minutes, 30);
        assert_eq!(updated.theme, crate::settings::Theme::Dark);
        // 其他字段保持默认
        assert_eq!(updated.default_profile, Profile::Annotation);
    }

    #[test]
    fn stale_empty_index_does_not_hide_live_sessions() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/workbuddy/root")
            .to_string_lossy()
            .into_owned();
        let mut settings = AppSettings::default();
        settings.dsh_root = Some(d.path().join("no-dsh").to_string_lossy().into_owned());
        settings.workbuddy_root = Some(root.clone());
        let mut index = SessionIndex::empty(Utc::now());
        index.sources.push(SourceEntry {
            harness: "workbuddy".into(),
            root,
            status: "empty".into(),
            session_count: 0,
            archived_count: 0,
            failed_count: 0,
            reason: None,
        });
        save_index(home, &index).unwrap();

        let mut reg = AdapterRegistry::new();
        reg.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
        reg.register(std::sync::Arc::new(tl_adapter_workbuddy::WorkBuddyAdapter::new()));
        let list = probe_sources(home, &reg, &settings);
        let wb = list.iter().find(|s| s.harness == "workbuddy").unwrap();
        assert_eq!(wb.status, "found");
        assert_eq!(wb.session_count, 4);
        assert!(!wb.from_index);

        // 旧版本索引视为未扫描
        index.schema_version = 1;
        save_index(home, &index).unwrap();
        assert!(load_index(home).is_none());
    }

    #[test]
    fn probe_sources_without_roots_reports_not_found() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let mut settings = AppSettings::default();
        settings.dsh_root = Some(d.path().join("nope").to_string_lossy().into_owned());
        settings.workbuddy_root = Some(d.path().join("nope2").to_string_lossy().into_owned());
        let mut reg = AdapterRegistry::new();
        reg.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
        reg.register(std::sync::Arc::new(tl_adapter_workbuddy::WorkBuddyAdapter::new()));
        let list = probe_sources(home, &reg, &settings);
        assert_eq!(list.len(), 2);
        let dsh = list.iter().find(|s| s.harness == "dsh").unwrap();
        assert_eq!(dsh.status, "not_found");
        assert_eq!(dsh.root_source, "settings");
        assert!(!dsh.from_index);
        assert_eq!(dsh.session_count, 0);
        let unknown = test_source(&AdapterRegistry::builtin(), "mystery", "x");
        match unknown.probe.status {
            RootProbeStatus::Unreadable { .. } => {}
            other => panic!("未知适配器应为 unreadable：{:?}", other),
        }
    }

    fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
            let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let p = e.path();
                let m = e.metadata().unwrap();
                if m.is_dir() {
                    walk(base, &p, out);
                } else {
                    out.push((
                        p.strip_prefix(base).unwrap().to_path_buf(),
                        m.len(),
                        m.modified().unwrap(),
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out
    }

    #[test]
    fn test_source_reports_counts_for_fixture_roots_without_modification() {
        let reg = AdapterRegistry::builtin();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dsh_root = manifest.join("../../fixtures/dsh/root");
        let wb_root = manifest.join("../../fixtures/workbuddy/root");

        let before_dsh = snapshot(&dsh_root);
        let dsh = test_source(&reg, "dsh", &dsh_root.to_string_lossy());
        assert_eq!(dsh.session_count, 3, "DSH 夹具应发现 3 个会话");
        match &dsh.probe.status {
            RootProbeStatus::Found { session_count } => assert_eq!(*session_count, 3),
            other => panic!("DSH 夹具根应为可读 Found：{:?}", other),
        }

        let before_wb = snapshot(&wb_root);
        let wb = test_source(&reg, "workbuddy", &wb_root.to_string_lossy());
        assert!(wb.session_count >= 1, "WorkBuddy 夹具应发现会话（实际 {}）", wb.session_count);
        match &wb.probe.status {
            RootProbeStatus::Found { session_count } => assert_eq!(*session_count, wb.session_count),
            other => panic!("WorkBuddy 夹具根应为可读 Found：{:?}", other),
        }

        // 只读：文件清单、大小、mtime 前后完全一致
        assert_eq!(before_dsh, snapshot(&dsh_root), "test_source 不得修改 DSH 根");
        assert_eq!(before_wb, snapshot(&wb_root), "test_source 不得修改 WorkBuddy 根");
    }

    #[test]
    fn test_source_classifies_missing_file_and_unreadable_roots() {
        let reg = AdapterRegistry::builtin();
        let tmp = tempfile::tempdir().unwrap();

        // 不存在的路径 → not_found（readable=false）
        let missing = tmp.path().join("no-such-root");
        let r = test_source(&reg, "dsh", &missing.to_string_lossy());
        assert!(matches!(r.probe.status, RootProbeStatus::NotFound));
        assert_eq!(r.session_count, 0);

        // 普通文件 → unreadable + 原因
        let file = tmp.path().join("plain-file.txt");
        fs::write(&file, b"not a dir").unwrap();
        let r = test_source(&reg, "dsh", &file.to_string_lossy());
        match &r.probe.status {
            RootProbeStatus::Unreadable { reason } => assert!(!reason.is_empty(), "应附不可读原因"),
            other => panic!("普通文件应为 Unreadable：{:?}", other),
        }
        assert_eq!(r.session_count, 0);

        // 空目录 → empty（可读但 0 个会话）
        let empty = tmp.path().join("empty-root");
        fs::create_dir_all(&empty).unwrap();
        let r = test_source(&reg, "dsh", &empty.to_string_lossy());
        assert!(matches!(r.probe.status, RootProbeStatus::Empty));
        assert_eq!(r.session_count, 0);

        // 无权限（仅类 Unix 可稳定模拟）→ unreadable + 原因
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = tmp.path().join("locked-root");
            fs::create_dir_all(&locked).unwrap();
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
            let r = test_source(&reg, "dsh", &locked.to_string_lossy());
            // root 用户仍可读，此时允许 Empty/Found；非 root 必须 Unreadable
            if std::env::var("USER").as_deref() == Ok("root") {
                assert!(matches!(r.probe.status, RootProbeStatus::Empty | RootProbeStatus::Found { .. }));
            } else {
                match &r.probe.status {
                    RootProbeStatus::Unreadable { reason } => assert!(!reason.is_empty()),
                    other => panic!("无权限目录应为 Unreadable：{:?}", other),
                }
            }
            let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
        }
    }

    #[test]
    fn about_reports_package_version_and_ruleset() {
        let d = tempfile::tempdir().unwrap();
        let a = about(d.path()).unwrap();
        assert_eq!(a.app_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(a.ruleset_version, "v1.3.0");
        assert!(a.offline_note.contains("无账号"));
        assert!(!a.offline_note.is_empty());
    }
}
