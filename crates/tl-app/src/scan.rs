//! 扫描服务：逐源发现 → 缓存/解析 → 原子写索引与缓存；可取消。

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tl_ir::{HarnessAdapter, ParseOutput, RunIR, SessionRef, StepKind};

use crate::index::{
    compute_cache_key, load_index, load_run_cache, save_index, write_run_cache, SessionEntry,
    SessionIndex, SourceEntry,
};
use crate::registry::{source_group, AdapterRegistry};
use crate::settings::AppSettings;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanSummary {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub failed: usize,
    pub total: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanProgress {
    pub harness: String,
    pub root: String,
    pub done: usize,
    pub total: usize,
    pub current_label: String,
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn first_line(text: &str) -> &str {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

fn file_name_of(id: &str) -> String {
    id.rsplit('/').next().unwrap_or(id).to_string()
}

fn session_dir_or_file(id: &str) -> String {
    let tail = id.rsplit_once(':').map(|(_, t)| t).unwrap_or(id);
    let parts: Vec<&str> = tail.split('/').collect();
    if parts.len() >= 2 {
        parts[parts.len() - 2].to_string()
    } else {
        parts.last().copied().unwrap_or(id).to_string()
    }
}

fn parsed_entry(session: &SessionRef, harness: &str, run: &RunIR, cache_key: String) -> SessionEntry {
    let title = session.title.as_deref()
        .filter(|_| matches!(harness, "chatgpt" | "claude_desktop"))
        .or_else(|| run.steps.iter()
            .filter(|step| step.kind == StepKind::User)
            .filter_map(|step| step.text.as_deref())
            .find(|text| !text.trim().is_empty()))
        .map(|s| truncate_chars(first_line(s), 60))
        .unwrap_or_else(|| file_name_of(&session.id));
    let summary = run
        .steps
        .iter()
        .find(|s| s.kind == StepKind::Assistant && s.text.as_deref().map(|t| !t.trim().is_empty()).unwrap_or(false))
        .map(|s| truncate_chars(first_line(s.text.as_deref().unwrap_or("")), 80))
        .unwrap_or_default();
    let tool_calls = run.steps.iter().filter(|s| s.kind == StepKind::ToolCall).count();
    let duration = match (run.started_at, run.ended_at) {
        (Some(s), Some(e)) => Some((e - s).num_milliseconds().max(0) as u64),
        _ => None,
    };
    let mut entry = make_entry(
        session,
        harness,
        "parsed",
        None,
        title,
        summary,
        Some((run.steps.len(), tool_calls)),
        duration,
        run.started_at.or(session.started_at),
        run.ended_at.or(session.ended_at),
        cache_key,
    );
    entry.cwd = run.cwd.clone();
    entry
}

fn roots_for(adapter: &dyn HarnessAdapter, settings: &AppSettings) -> Vec<PathBuf> {
    match settings.root_override(adapter.id()) {
        Some(v) => vec![PathBuf::from(v)],
        None => adapter.default_roots(),
    }
}

fn mtime_and_size(path: &str) -> (i64, u64) {
    match fs::metadata(path) {
        Ok(m) => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            (mtime, m.len())
        }
        Err(_) => (0, 0),
    }
}

fn make_entry(
    session: &SessionRef,
    harness: &str,
    status: &str,
    error: Option<String>,
    title: String,
    summary: String,
    run_stats: Option<(usize, usize)>,
    duration_ms: Option<u64>,
    started_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    cache_key: String,
) -> SessionEntry {
    let (step_count, tool_call_count) = run_stats.unzip();
    SessionEntry {
        id: session.id.clone(),
        harness: harness.to_string(),
        source_path: session.source_path.clone(),
        cwd: None,
        title,
        summary,
        started_at,
        ended_at,
        duration_ms,
        step_count,
        tool_call_count,
        status: status.to_string(),
        error,
        cache_key,
        archived_reason: None,
        archived_file_count: None,
    }
}

/// 归档会话的标题：优先发现阶段推导的标题（目录名 / 文件名 stem），否则取 id 倒数第二段。
fn archived_title(session: &SessionRef) -> String {
    session
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| session_dir_or_file(&session.id))
}

/// 扫描所有已注册数据源。`cancelled()` 返回 true 时不写索引并保留旧索引。
pub fn scan(
    home: &std::path::Path,
    settings: &AppSettings,
    registry: &AdapterRegistry,
    progress: &mut dyn FnMut(ScanProgress),
    cancelled: &dyn Fn() -> bool,
) -> ScanSummary {
    scan_index(home, settings, registry, progress, cancelled, false).0
}

/// 仅刷新支持持续监测的日志。无变化时保留原扫描时间，返回发生变化的会话供详情页按需刷新。
pub fn refresh_traces(
    home: &std::path::Path,
    settings: &AppSettings,
    registry: &AdapterRegistry,
) -> Option<Vec<String>> {
    scan_index(home, settings, registry, &mut |_| {}, &|| false, true).1
}

fn scan_index(
    home: &std::path::Path,
    settings: &AppSettings,
    registry: &AdapterRegistry,
    progress: &mut dyn FnMut(ScanProgress),
    cancelled: &dyn Fn() -> bool,
    monitoring: bool,
) -> (ScanSummary, Option<Vec<String>>) {
    let old = load_index(home);
    if monitoring && old.is_none() {
        return (ScanSummary::default(), None);
    }
    let old_map: HashMap<_, _> = old.iter().flat_map(|idx| &idx.sessions)
        .map(|s| (s.id.as_str(), s)).collect();

    let mut summary = ScanSummary::default();
    let mut sources: Vec<SourceEntry> = Vec::new();
    let mut sessions: Vec<SessionEntry> = Vec::new();

    let mut adapters = registry.list();
    if let Some(reader) = &registry.legacy_export {
        if settings.root_override(reader.id()).is_some() {
            adapters.push(reader.clone());
        } else if let Some(index) = &old {
            // 旧版默认目录下已导入的记录仍可回看，后续扫描只访问当前数据源。
            sessions.extend(index.sessions.iter().filter(|s| s.harness == reader.id()).cloned());
            summary.unchanged = sessions.len();
            summary.total = sessions.len();
            summary.failed = sessions.iter().filter(|s| s.status == "failed").count();
        }
    }
    for adapter in adapters {
        let harness = adapter.id().to_string();
        if monitoring && !adapter.monitor_changes() {
            if let Some(index) = &old {
                sessions.extend(index.sessions.iter().filter(|s| s.harness == harness).cloned());
                sources.extend(index.sources.iter().filter(|s| s.harness == harness).cloned());
            }
            continue;
        }
        let roots = roots_for(adapter.as_ref(), settings);
        for root in roots {
            if cancelled() {
                summary.cancelled = true;
                return (summary, None);
            }
            let root_str = root.to_string_lossy().into_owned();
            let discovered = match adapter.discover(&root) {
                Ok(list) => list,
                Err(err) => {
                    // A replacement export may be temporarily unreadable during a write.
                    if monitoring && !matches!(err, tl_ir::AdapterError::NotFound) {
                        if let Some(index) = &old {
                            sessions.extend(index.sessions.iter().filter(|s| s.harness == harness).cloned());
                            sources.extend(index.sources.iter().filter(|s| s.harness == harness).cloned());
                        }
                        continue;
                    }
                    let (status, reason) = match &err {
                        tl_ir::AdapterError::NotFound => ("not_found", None),
                        tl_ir::AdapterError::Unreadable { reason, .. } => {
                            ("unreadable", Some(reason.clone()))
                        }
                        other => ("unreadable", Some(other.to_string())),
                    };
                    sources.push(SourceEntry {
                        harness: harness.clone(),
                        root: root_str,
                        status: status.to_string(),
                        session_count: 0,
                        archived_count: 0,
                        failed_count: 0,
                        reason,
                    });
                    continue;
                }
            };
            let total = discovered.len();
            if total == 0 {
                sources.push(SourceEntry {
                    harness: harness.clone(),
                    root: root_str,
                    status: "empty".to_string(),
                    session_count: 0,
                    archived_count: 0,
                    failed_count: 0,
                    reason: None,
                });
                continue;
            }
            let mut done = 0usize;
            let mut archived_count = 0usize;
            let mut failed_count = 0usize;
            // 没有对话的会话（空文件 / 解析后无步骤）不进入索引
            let mut hidden_count = 0usize;
            for session in &discovered {
                if cancelled() {
                    summary.cancelled = true;
                    return (summary, None);
                }
                let (mtime, size) = mtime_and_size(&session.source_path);
                if size == 0 && std::path::Path::new(&session.source_path).is_file() {
                    hidden_count += 1;
                    done += 1;
                    continue;
                }
                // 监测目录可重叠，多个会话也可共享一个导出文件。会话 ID 包含工具名。
                let identity = if adapter.monitor_changes() {
                    format!("{}\0{}", session.source_path, session.id)
                } else {
                    session.source_path.clone()
                };
                let cache_key = compute_cache_key(&identity, mtime, size, adapter.version());
                let prev = old_map.get(session.id.as_str()).copied();
                let entry = if let Some(entry) = prev.filter(|p| monitoring && p.cache_key == cache_key) {
                    entry.clone()
                } else if let Some(cached) = load_run_cache(home, &cache_key) {
                    // 缓存命中：不调用 parse
                    parsed_entry(session, &harness, &cached, cache_key)
                } else if let Some(prev) = prev.filter(|p| {
                    p.cache_key == cache_key
                        && (p.status == "failed"
                            || (p.status == "archived"
                                && p.archived_reason.is_some()
                                && p.archived_file_count.is_some()))
                }) {
                    // 归档/失败会话未变：沿用上次结论，避免重复解析
                    prev.clone()
                } else {
                    match adapter.parse(session) {
                        Ok(ParseOutput::Parsed(run)) => {
                            let _ = write_run_cache(home, &cache_key, &run);
                            parsed_entry(session, &harness, &run, cache_key)
                        }
                        Ok(ParseOutput::Archived(arch)) => {
                            let mut entry = make_entry(
                                session,
                                &harness,
                                "archived",
                                None,
                                archived_title(session),
                                "原始归档，未识别到结构化步骤".to_string(),
                                None,
                                None,
                                session.started_at,
                                session.ended_at,
                                cache_key.clone(),
                            );
                            entry.archived_reason = Some(arch.reason.clone());
                            entry.archived_file_count = Some(arch.files.len());
                            entry
                        }
                        Ok(ParseOutput::Unsupported { reason }) => {
                            let mut entry = make_entry(
                                session,
                                &harness,
                                "archived",
                                None,
                                archived_title(session),
                                "原始归档，未识别到结构化步骤".to_string(),
                                None,
                                None,
                                session.started_at,
                                session.ended_at,
                                cache_key.clone(),
                            );
                            entry.archived_reason = Some(reason);
                            entry.archived_file_count = Some(0);
                            entry
                        }
                        Err(err) => {
                            let message = err.to_string();
                            make_entry(
                                session,
                                &harness,
                                "failed",
                                Some(message.clone()),
                                session_dir_or_file(&session.id),
                                truncate_chars(&message, 120),
                                None,
                                None,
                                session.started_at,
                                session.ended_at,
                                cache_key.clone(),
                            )
                        }
                    }
                };

                if entry.status == "parsed" && entry.step_count == Some(0) {
                    hidden_count += 1;
                    done += 1;
                    continue;
                }

                match prev {
                    None => summary.added += 1,
                    Some(p) if p.cache_key == entry.cache_key && p.status == entry.status => {
                        summary.unchanged += 1
                    }
                    Some(_) => summary.updated += 1,
                }
                done += 1;
                summary.total += 1;
                if entry.status == "archived" { archived_count += 1; }
                if entry.status == "failed" {
                    failed_count += 1;
                    summary.failed += 1;
                }
                let layer = format!("{} / {}", file_name_of(&session.id), done);
                progress(ScanProgress {
                    harness: source_group(&harness).to_string(),
                    root: root_str.clone(),
                    done,
                    total,
                    current_label: layer,
                });
                sessions.push(entry);
            }
            sources.push(SourceEntry {
                harness: harness.clone(),
                root: root_str,
                status: "found".to_string(),
                session_count: total - hidden_count,
                archived_count,
                failed_count,
                reason: None,
            });
        }
    }

    // 解析过程中可能被取消
    if cancelled() {
        summary.cancelled = true;
        return (summary, None);
    }

    let index = SessionIndex {
        schema_version: crate::index::INDEX_SCHEMA_VERSION,
        scanned_at: Utc::now(),
        sources,
        sessions,
    };
    if monitoring && old.as_ref().is_some_and(|prev| prev.sessions == index.sessions && prev.sources == index.sources) {
        return (summary, None);
    }
    if save_index(home, &index).is_err() {
        return (summary, None);
    }
    let mut changed = Vec::new();
    if monitoring {
        for entry in &index.sessions {
            let prior = old_map.get(entry.id.as_str()).copied();
            if prior != Some(entry) {
                changed.push(entry.id.clone());
                // An active recording can change every poll. Retire its superseded cache only after publishing the index.
                if let Some(prior) = prior.filter(|p| {
                    p.cache_key != entry.cache_key
                        && p.cache_key.len() == 32
                        && p.cache_key.bytes().all(|c| c.is_ascii_hexdigit())
                }) {
                    let _ = fs::remove_file(crate::index::run_cache_path(home, &prior.cache_key));
                }
            }
        }
    }
    (summary, Some(changed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_without_conversation_are_hidden() {
        let d = tempfile::tempdir().unwrap();
        let ws = d.path().join("root/sessions/ws");
        let write = |name: &str, body: &str| {
            fs::create_dir_all(ws.join(name)).unwrap();
            fs::write(ws.join(name).join("session.v4.jsonl"), body).unwrap();
        };
        let config = "{\"type\":\"permission/preset\",\"data\":{\"preset\":\"x\"}}\n";
        let user = "{\"type\":\"user/message\",\"data\":{\"content\":\"你好\",\"source\":{\"kind\":\"user\"}}}\n";
        write("config-only", config);
        write("empty", "");
        let meta = r#"{"type":"session","cwd":"D:/workspace/demo"}"#;
        write("chat", &format!("{meta}\n{config}{user}"));
        let settings = AppSettings {
            dsh_root: Some(d.path().join("root").to_string_lossy().into_owned()),
            workbuddy_root: Some(d.path().join("none").to_string_lossy().into_owned()),
            ..Default::default()
        };
        let home = d.path().join("home");
        // 重复扫描（含缓存命中）结果一致
        for _ in 0..2 {
            let summary = scan(&home, &settings, &registry_for(d.path()), &mut |_| {}, &|| false);
            assert_eq!((summary.total, summary.failed), (1, 0));
            let index = load_index(&home).unwrap();
            assert_eq!(index.sessions.len(), 1);
            assert_eq!(index.sessions[0].title, "你好");
            assert_eq!(index.sessions[0].cwd.as_deref(), Some("D:/workspace/demo"));
            assert_eq!(index.sources[0].session_count, 1);
        }
    }
    use crate::index::index_path;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tl_ir::{AdapterError, FileRef, SessionRef};

    fn fixture_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/root")
    }

    fn copy_dir(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for e in fs::read_dir(src).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                copy_dir(&p, &dst.join(e.file_name()));
            } else {
                fs::copy(&p, dst.join(e.file_name())).unwrap();
            }
        }
    }

    fn test_home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn registry_for(root: &Path) -> AdapterRegistry {
        let mut reg = AdapterRegistry::new();
        reg.register(Arc::new(tl_adapter_dsh::DshAdapter::new()));
        let _ = root;
        reg
    }

    fn settings_for(root: &Path) -> AppSettings {
        AppSettings {
            dsh_root: Some(root.to_string_lossy().into_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn scan_fixture_root_counts_and_failed_session() {
        let home = test_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        copy_dir(&fixture_root(), &root);
        // 注入一个解析失败会话（坏 JSON 行）
        let broken = root.join("sessions/ws-beta/broken");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("session.jsonl"), "{\"type\":\"message\"}\n{bad json\n").unwrap();

        let reg = registry_for(&root);
        let settings = settings_for(&root);
        let mut events = Vec::new();
        let summary = scan(&home.path().to_path_buf(), &settings, &reg, &mut |p| events.push(p), &|| false);
        assert_eq!(summary.total, 4);
        assert_eq!(summary.added, 4);
        assert_eq!(summary.failed, 1);
        assert!(!summary.cancelled);
        assert!(events.len() == 4);
        assert_eq!(events.last().unwrap().done, 4);

        let idx = load_index(&home.path().to_path_buf()).unwrap();
        assert_eq!(idx.sessions.len(), 4);
        assert_eq!(idx.sources.len(), 1);
        let src = &idx.sources[0];
        assert_eq!(src.status, "found");
        assert_eq!(src.session_count, 4);
        assert_eq!(src.failed_count, 1);
        let bad = idx.find("dsh:ws-beta/broken/session.jsonl").unwrap();
        assert_eq!(bad.status, "failed");
        assert!(bad.error.as_deref().unwrap().contains("第 2 行"));
        assert!(bad.step_count.is_none());
        assert_eq!(bad.title, "broken");
        let parsed = idx.find("dsh:ws-alpha/auth-refactor/session.jsonl").unwrap();
        assert_eq!(parsed.status, "parsed");
        assert_eq!(parsed.title, "登录页加埋点");
        assert_eq!(parsed.step_count, Some(3));
        assert_eq!(parsed.tool_call_count, Some(1));
        assert!(parsed.duration_ms.is_some());
        assert!(load_run_cache(&home.path().to_path_buf(), &parsed.cache_key).is_some());
    }

    struct CountingAdapter {
        calls: Arc<AtomicUsize>,
        sessions: Vec<SessionRef>,
        cancel_after: Option<usize>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
    }

    impl HarnessAdapter for CountingAdapter {
        fn id(&self) -> &str {
            "mock"
        }
        fn version(&self) -> &str {
            "0.1.0"
        }
        fn default_roots(&self) -> Vec<PathBuf> {
            vec![PathBuf::from("mock-root")]
        }
        fn discover(&self, _root: &Path) -> Result<Vec<SessionRef>, AdapterError> {
            Ok(self.sessions.clone())
        }
        fn parse(&self, session: &SessionRef) -> Result<ParseOutput, AdapterError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(limit) = self.cancel_after {
                if n >= limit {
                    self.cancelled.store(true, Ordering::SeqCst);
                }
            }
            Ok(ParseOutput::Parsed(RunIR {
                schema_version: 1,
                id: session.id.clone(),
                harness: "mock".into(),
                adapter_id: "mock".into(),
                adapter_version: "0.1.0".into(),
                model: None,
                started_at: None,
                ended_at: None,
                cwd: None,
                source: tl_ir::SourceMeta {
                    path: session.source_path.clone(),
                    adapter_version: "0.1.0".into(),
                    status: tl_ir::ParseStatus::Parsed,
                    error: None,
                },
                steps: vec![serde_json::from_str(r#"{"index":0,"kind":"user","text":"你好"}"#).unwrap()],
                files: Vec::<FileRef>::new(),
                git: None,
                extensions: Default::default(),
            }))
        }
    }

    fn mock_sessions(tmp: &Path, n: usize) -> Vec<SessionRef> {
        (0..n)
            .map(|i| {
                let p = tmp.join(format!("s{}.jsonl", i));
                fs::write(&p, format!("{}\n", i)).unwrap();
                SessionRef {
                    id: format!("mock:s{}", i),
                    harness: "mock".into(),
                    source_path: p.to_string_lossy().into_owned(),
                    started_at: None,
                    ended_at: None,
                    title: None,
                }
            })
            .collect()
    }

    #[test]
    fn second_scan_uses_cache_and_zero_parse_calls_then_updates_only_changed() {
        let home = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let mut reg = AdapterRegistry::new();
        reg.register(Arc::new(CountingAdapter {
            calls: calls.clone(),
            sessions: mock_sessions(tmp.path(), 2),
            cancel_after: None,
            cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }));
        let settings = AppSettings::default();
        let h = home.path().to_path_buf();
        let first = scan(&h, &settings, &reg, &mut |_| {}, &|| false);
        assert_eq!((first.added, first.updated, first.unchanged), (2, 0, 0));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let second = scan(&h, &settings, &reg, &mut |_| {}, &|| false);
        assert_eq!((second.added, second.updated, second.unchanged), (0, 0, 2));
        assert_eq!(calls.load(Ordering::SeqCst), 2, "缓存命中不得再调用 parse");

        // 修改一个文件内容（size 变化）后再扫：仅该会话重解析
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(tmp.path().join("s1.jsonl"), "changed content larger\n").unwrap();
        let third = scan(&h, &settings, &reg, &mut |_| {}, &|| false);
        assert_eq!(third.added, 0);
        assert_eq!(third.updated, 1);
        assert_eq!(third.unchanged, 1);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn corrupt_run_cache_reparses_successfully() {
        let home = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let mut reg = AdapterRegistry::new();
        reg.register(Arc::new(CountingAdapter {
            calls: calls.clone(),
            sessions: mock_sessions(tmp.path(), 1),
            cancel_after: None,
            cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }));
        let h = home.path().to_path_buf();
        let settings = AppSettings::default();
        scan(&h, &settings, &reg, &mut |_| {}, &|| false);
        let idx = load_index(&h).unwrap();
        fs::write(crate::index::run_cache_path(&h, &idx.sessions[0].cache_key), b"{broken").unwrap();
        let again = scan(&h, &settings, &reg, &mut |_| {}, &|| false);
        assert_eq!(again.added, 0);
        assert_eq!(again.updated, 0);
        assert_eq!(again.unchanged, 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2, "缓存损坏按未命中重解析");
        let idx2 = load_index(&h).unwrap();
        assert!(load_run_cache(&h, &idx2.sessions[0].cache_key).is_some());
    }

    #[test]
    fn cancel_preserves_old_index_and_leaves_no_tmp() {
        let home = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let h = home.path().to_path_buf();
        let settings = AppSettings::default();
        // 先用正常扫描建立旧索引
        let old_calls = Arc::new(AtomicUsize::new(0));
        let mut old_reg = AdapterRegistry::new();
        old_reg.register(Arc::new(CountingAdapter {
            calls: old_calls.clone(),
            sessions: mock_sessions(tmp.path(), 2),
            cancel_after: None,
            cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }));
        let s1 = scan(&h, &settings, &old_reg, &mut |_| {}, &|| false);
        assert!(!s1.cancelled);
        let index_before = fs::read(index_path(&h)).unwrap();

        // 改动文件触发重解析；并在解析 2 个后触发取消
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(tmp.path().join("s0.jsonl"), "v2 content\n").unwrap();
        fs::write(tmp.path().join("s1.jsonl"), "v2 content 2\n").unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut reg = AdapterRegistry::new();
        reg.register(Arc::new(CountingAdapter {
            calls: calls.clone(),
            sessions: mock_sessions(tmp.path(), 3),
            cancel_after: Some(2),
            cancelled: cancelled.clone(),
        }));
        let out = scan(&h, &settings, &reg, &mut |_| {}, &|| cancelled.load(Ordering::SeqCst));
        assert!(out.cancelled);
        assert_eq!(fs::read(index_path(&h)).unwrap(), index_before, "取消不得改写索引");
        let leftovers: Vec<_> = fs::read_dir(crate::index::cache_dir(&h))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn scan_writes_only_under_home_cache_and_source_untouched() {
        let home = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        copy_dir(&fixture_root(), &root);
        let before: Vec<(PathBuf, Vec<u8>)> = walk(&root);
        let reg = registry_for(&root);
        let settings = settings_for(&root);
        let h = home.path().to_path_buf();
        let summary = scan(&h, &settings, &reg, &mut |_| {}, &|| false);
        assert_eq!(summary.total, 3);
        assert_eq!(walk(&root), before, "源目录内容不得变化");
        // home 下只有 cache 目录
        let names: Vec<String> = fs::read_dir(&h)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["cache"]);
    }

    fn walk(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push((p.strip_prefix(root).unwrap().to_path_buf(), fs::read(&p).unwrap()));
                }
            }
        }
        out.sort();
        out
    }
}

/// 读取会话的 RunIR：优先缓存，缺失/损坏时通过注册表重新解析（只读源文件）。
pub fn load_run_for_entry(
    home: &std::path::Path,
    registry: &AdapterRegistry,
    entry: &SessionEntry,
) -> Result<RunIR, String> {
    if let Some(run) = load_run_cache(home, &entry.cache_key) {
        return Ok(run);
    }
    let adapter = registry
        .session_reader(&entry.harness)
        .ok_or_else(|| format!("未注册适配器：{}", entry.harness))?;
    let session = SessionRef {
        id: entry.id.clone(),
        harness: entry.harness.clone(),
        source_path: entry.source_path.clone(),
        started_at: entry.started_at,
        ended_at: entry.ended_at,
        title: Some(entry.title.clone()),
    };
    match adapter.parse(&session).map_err(|e| e.to_string())? {
        ParseOutput::Parsed(run) => {
            let _ = write_run_cache(home, &entry.cache_key, &run);
            Ok(run)
        }
        ParseOutput::Archived(arch) => Err(arch.reason),
        ParseOutput::Unsupported { reason } => Err(reason),
    }
}
