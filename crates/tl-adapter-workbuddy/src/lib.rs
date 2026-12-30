//! WorkBuddy adapter：发现（`projects/<project>/<uuid>.jsonl` 与目录会话）、
//! 归档枚举与 JSONL 结构化解析（尽力）。
//!
//! 只依赖 `tl-ir` 与解析所需基础库，不感知脱敏与打包；对数据根严格只读。

pub mod archive;
pub mod discover;
pub mod parse;

pub use discover::discover_root;
pub use parse::parse_session;

use std::path::{Path, PathBuf};

use tl_ir::{AdapterError, HarnessAdapter, ParseOutput, SessionRef};

pub const ADAPTER_ID: &str = "workbuddy";
pub const ADAPTER_VERSION: &str = "1.2.1";

/// 当前用户家目录（`USERPROFILE` / `HOME`）。
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 默认候选根（去重、保序）：`~/.workbuddy` → `%USERPROFILE%\.workbuddy` → `~/WorkBuddy`。
/// 设置覆盖（`workbuddy_root`）由调用方优先传入，不在此列。
pub fn default_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !roots.contains(&p) {
            roots.push(p);
        }
    };
    if let Some(home) = home_dir() {
        push(home.join(".workbuddy"));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        push(PathBuf::from(profile).join(".workbuddy"));
    }
    if let Some(home) = home_dir() {
        push(home.join("WorkBuddy"));
    }
    roots
}

/// WorkBuddy 适配器。
#[derive(Debug, Default, Clone, Copy)]
pub struct WorkBuddyAdapter;

impl WorkBuddyAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl HarnessAdapter for WorkBuddyAdapter {
    fn id(&self) -> &str {
        ADAPTER_ID
    }

    fn version(&self) -> &str {
        ADAPTER_VERSION
    }

    fn default_roots(&self) -> Vec<PathBuf> {
        default_roots()
    }

    fn discover(&self, root: &Path) -> Result<Vec<SessionRef>, AdapterError> {
        discover_root(root)
    }

    fn parse(&self, session: &SessionRef) -> Result<ParseOutput, AdapterError> {
        parse_session(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::SystemTime;

    pub(crate) fn fixture_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/workbuddy/root")
    }

    pub(crate) fn copy_dir(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for e in fs::read_dir(src).unwrap().flatten() {
            let p = e.path();
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                copy_dir(&p, &dst.join(e.file_name()));
            } else if ft.is_file() {
                fs::copy(&p, dst.join(e.file_name())).unwrap();
            }
        }
    }

    pub(crate) fn file_fingerprint(root: &Path) -> BTreeMap<String, (u64, Vec<u8>)> {
        let mut map = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let p = entry.path();
                let ft = entry.file_type().unwrap();
                if ft.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    let meta = fs::metadata(&p).unwrap();
                    let mtime_ms = meta
                        .modified()
                        .unwrap()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    map.insert(rel, (mtime_ms, fs::read(&p).unwrap()));
                }
            }
        }
        map
    }

    #[test]
    fn adapter_metadata_and_delegation() {
        let adapter = WorkBuddyAdapter::new();
        assert_eq!(adapter.id(), "workbuddy");
        assert_eq!(adapter.version(), "1.2.1");
        let root = fixture_root();
        let sessions = adapter.discover(&root).unwrap();
        assert_eq!(sessions.len(), 4);
        let first = sessions
            .iter()
            .find(|s| s.id.ends_with(".jsonl"))
            .expect("应有文件会话");
        match adapter.parse(first).unwrap() {
            ParseOutput::Parsed(run) => assert_eq!(run.id, first.id),
            other => panic!("期望 Parsed，得到 {:?}", other),
        }
        let archive = sessions
            .iter()
            .find(|s| s.id.ends_with("archive-demo"))
            .expect("应有目录会话");
        match adapter.parse(archive).unwrap() {
            ParseOutput::Archived(arch) => assert!(!arch.reason.is_empty()),
            other => panic!("期望 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn default_roots_are_deduped_and_ordered() {
        let adapter = WorkBuddyAdapter::new();
        let roots = adapter.default_roots();
        // 每个候选只出现一次
        let unique: std::collections::BTreeSet<&PathBuf> = roots.iter().collect();
        assert_eq!(unique.len(), roots.len(), "候选根必须去重");
        // 只可能来自 3 个候选：~/.workbuddy、%USERPROFILE%\.workbuddy、~/WorkBuddy
        for r in &roots {
            let name = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            assert!(name == ".workbuddy" || name == "WorkBuddy", "意外候选根：{:?}", r);
        }
        // 规格顺序：~/.workbuddy → %USERPROFILE%\.workbuddy → ~/WorkBuddy
        if let Some(home) = home_dir() {
            let expected_first = home.join(".workbuddy");
            assert_eq!(roots.first(), Some(&expected_first));
            let workbuddy = home.join("WorkBuddy");
            if roots.contains(&workbuddy) {
                assert_eq!(roots.last(), Some(&workbuddy), "~/WorkBuddy 应在最后");
            }
        }
    }
}
