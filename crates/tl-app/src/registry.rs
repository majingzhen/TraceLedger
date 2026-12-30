//! Adapter 注册表与根探测。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tl_adapter_agents::{AgentAdapter, Source};
use tl_ir::{AdapterError, HarnessAdapter};

/// 旧版导出的会话保留原始 ID 和解析器，以便复核已关联的任务步骤。
pub(crate) fn source_group(harness: &str) -> &str {
    match harness {
        "chatgpt" => "codex",
        _ => harness,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "status")]
pub enum RootProbeStatus {
    Found { session_count: usize },
    Empty,
    NotFound,
    Unreadable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootProbe {
    pub harness: String,
    pub root: String,
    pub status: RootProbeStatus,
}

/// 适配器注册表。
#[derive(Default, Clone)]
pub struct AdapterRegistry {
    adapters: Vec<Arc<dyn HarnessAdapter>>,
    pub(crate) legacy_export: Option<Arc<dyn HarnessAdapter>>,
}

impl AdapterRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn builtin() -> Self {
        let mut r = Self::new();
        r.register(Arc::new(tl_adapter_dsh::DshAdapter::new()));
        r.register(Arc::new(tl_adapter_workbuddy::WorkBuddyAdapter::new()));
        for source in [Source::Codex, Source::ClaudeCode, Source::ClaudeDesktop] {
            r.register(Arc::new(AgentAdapter::new(source)));
        }
        r.legacy_export = Some(Arc::new(AgentAdapter::new(Source::ChatGpt)));
        r
    }

    pub fn register(&mut self, adapter: Arc<dyn HarnessAdapter>) {
        if let Some(pos) = self.adapters.iter().position(|a| a.id() == adapter.id()) {
            self.adapters[pos] = adapter;
        } else {
            self.adapters.push(adapter);
        }
    }

    pub fn list(&self) -> Vec<Arc<dyn HarnessAdapter>> {
        self.adapters.clone()
    }

    pub fn ids(&self) -> Vec<String> {
        self.adapters.iter().map(|a| a.id().to_string()).collect()
    }

    pub fn get(&self, harness: &str) -> Option<Arc<dyn HarnessAdapter>> {
        self.adapters.iter().find(|a| a.id() == harness).cloned()
    }

    pub(crate) fn session_reader(&self, harness: &str) -> Option<Arc<dyn HarnessAdapter>> {
        self.get(harness)
            .or_else(|| self.legacy_export.as_ref().filter(|a| a.id() == harness).cloned())
    }

    /// 所有适配器的默认候选根：`(harness, roots)`。
    pub fn default_roots_all(&self) -> Vec<(String, Vec<PathBuf>)> {
        self.adapters
            .iter()
            .map(|a| (a.id().to_string(), a.default_roots()))
            .collect()
    }

    /// 探测单个根：任何失败都收口为状态，不抛到顶层。
    pub fn probe_root(&self, harness: &str, root: &Path) -> RootProbe {
        let root_str = root.to_string_lossy().into_owned();
        let Some(adapter) = self.get(harness) else {
            return RootProbe {
                harness: harness.to_string(),
                root: root_str,
                status: RootProbeStatus::Unreadable {
                    reason: "未注册的适配器".to_string(),
                },
            };
        };
        let status = match adapter.discover(root) {
            Ok(list) if list.is_empty() => RootProbeStatus::Empty,
            Ok(list) => RootProbeStatus::Found {
                session_count: list.len(),
            },
            Err(AdapterError::NotFound) => RootProbeStatus::NotFound,
            Err(AdapterError::Unreadable { reason, .. }) => RootProbeStatus::Unreadable { reason },
            Err(other) => RootProbeStatus::Unreadable {
                reason: other.to_string(),
            },
        };
        RootProbe {
            harness: harness.to_string(),
            root: root_str,
            status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tl_ir::{HarnessAdapter, ParseOutput};

    /// 测试桩：证明新增第三个适配器只需实现 trait 并注册，无需改动 tl-redact / tl-pack。
    struct MockAdapter {
        parse_calls: Arc<AtomicUsize>,
    }

    impl HarnessAdapter for MockAdapter {
        fn id(&self) -> &str {
            "mock"
        }
        fn version(&self) -> &str {
            "0.1.0"
        }
        fn default_roots(&self) -> Vec<PathBuf> {
            vec![PathBuf::from("mock-root")]
        }
        fn discover(&self, _root: &Path) -> Result<Vec<tl_ir::SessionRef>, AdapterError> {
            Ok(vec![
                tl_ir::SessionRef {
                    id: "mock:1".into(),
                    harness: "mock".into(),
                    source_path: "mock/1".into(),
                    started_at: None,
                    ended_at: None,
                    title: Some("一".into()),
                },
                tl_ir::SessionRef {
                    id: "mock:2".into(),
                    harness: "mock".into(),
                    source_path: "mock/2".into(),
                    started_at: None,
                    ended_at: None,
                    title: Some("二".into()),
                },
            ])
        }
        fn parse(&self, _session: &tl_ir::SessionRef) -> Result<ParseOutput, AdapterError> {
            self.parse_calls.fetch_add(1, Ordering::SeqCst);
            Err(AdapterError::Unsupported {
                reason: "桩".into(),
            })
        }
    }

    #[test]
    fn register_extra_adapter_and_retrieve_by_id() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut reg = AdapterRegistry::builtin();
        reg.register(Arc::new(MockAdapter {
            parse_calls: calls.clone(),
        }));
        let ids = reg.ids();
        assert_eq!(ids, vec!["dsh", "workbuddy", "codex", "claude_code", "claude_desktop", "mock"]);
        assert_eq!(reg.list().len(), ids.len());
        assert!(reg.get("dsh").is_some());
        assert!(reg.get("workbuddy").is_some());
        let mock = reg.get("mock").unwrap();
        let found = mock.discover(Path::new("x")).unwrap();
        assert_eq!(found.len(), 2);
        assert!(reg.get("nope").is_none());
        assert!(calls.load(Ordering::SeqCst) == 0);
    }

    #[test]
    fn probe_root_classifies_without_panicking() {
        let reg = AdapterRegistry::builtin();
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing");
        assert_eq!(
            reg.probe_root("dsh", &missing).status,
            RootProbeStatus::NotFound
        );
        let file = tmp.path().join("afile");
        std::fs::write(&file, b"x").unwrap();
        match reg.probe_root("dsh", &file).status {
            RootProbeStatus::Unreadable { .. } => {}
            other => panic!("普通文件应为 Unreadable：{:?}", other),
        }
        assert_eq!(reg.probe_root("dsh", tmp.path()).status, RootProbeStatus::Empty);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/root");
        assert_eq!(
            reg.probe_root("dsh", &fixture).status,
            RootProbeStatus::Found { session_count: 3 }
        );
    }
}
