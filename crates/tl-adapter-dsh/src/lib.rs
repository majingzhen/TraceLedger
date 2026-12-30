//! DSH（DeepSeek Harness）adapter：会话发现与 `.jsonl[.zstd]` 解析。
//!
//! 只依赖 `tl-ir` 与解析所需基础库，不感知脱敏与打包（T2-01 约束）。

pub mod decompress;
pub mod discover;
pub mod parse;
mod parse_v4;

use std::path::{Path, PathBuf};

pub use discover::{discover_root, is_session_file_name};
pub use parse::{parse_session, parse_timestamp};

use tl_ir::{AdapterError, HarnessAdapter, ParseOutput, SessionRef};

pub const ADAPTER_ID: &str = "dsh";
pub const ADAPTER_VERSION: &str = "1.1.0";

/// 当前用户家目录（`USERPROFILE` / `HOME`）。
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 默认候选根：`DSH_HOME` 非空时优先，否则 `~/.dsh`。
pub fn default_roots() -> Vec<PathBuf> {
    if let Some(v) = std::env::var_os("DSH_HOME") {
        if !v.is_empty() {
            return vec![PathBuf::from(v)];
        }
    }
    home_dir()
        .map(|home| vec![home.join(".dsh")])
        .unwrap_or_default()
}

/// 根解析：显式覆盖（调用方传入，来自设置）优先于 `DSH_HOME`，再退回 `~/.dsh`。
pub fn resolve_roots(override_root: Option<&Path>) -> Vec<PathBuf> {
    match override_root {
        Some(root) if !root.as_os_str().is_empty() => vec![root.to_path_buf()],
        _ => default_roots(),
    }
}

/// DSH 适配器。
#[derive(Debug, Default, Clone, Copy)]
pub struct DshAdapter;

impl DshAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl HarnessAdapter for DshAdapter {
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
        Ok(ParseOutput::Parsed(parse_session(session)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_metadata_and_delegation() {
        let adapter = DshAdapter::new();
        assert_eq!(adapter.id(), "dsh");
        assert_eq!(adapter.version(), "1.1.0");
        let roots = adapter.default_roots();
        assert!(!roots.is_empty() || std::env::var_os("USERPROFILE").is_none());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/root");
        let sessions = adapter.discover(&root).unwrap();
        assert_eq!(sessions.len(), 3);
        let out = adapter.parse(&sessions[1]).unwrap();
        match out {
            ParseOutput::Parsed(run) => assert_eq!(run.id, sessions[1].id),
            other => panic!("期望 Parsed，得到 {:?}", other),
        }
    }

    #[test]
    fn explicit_override_root_wins_over_env() {
        let roots = resolve_roots(Some(Path::new("D:/custom-dsh")));
        assert_eq!(roots, vec![PathBuf::from("D:/custom-dsh")]);
    }
}
