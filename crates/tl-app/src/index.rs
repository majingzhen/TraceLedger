//! 本地索引与会话缓存（只写 `<home>/cache/`）。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tl_ir::RunIR;

use crate::paths::atomic_write;

/// 索引结构或适配器能力有不兼容变化时递增：旧索引视为未扫描，首页会自动重新扫描。
pub const INDEX_SCHEMA_VERSION: u32 = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceEntry {
    pub harness: String,
    pub root: String,
    /// `found` | `empty` | `not_found` | `unreadable`
    pub status: String,
    pub session_count: usize,
    pub archived_count: usize,
    pub failed_count: usize,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEntry {
    pub id: String,
    pub harness: String,
    pub source_path: String,
    /// 会话的工作目录。列表按项目分组时无需逐条读取 Run 缓存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub title: String,
    pub summary: String,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<u64>,
    pub step_count: Option<usize>,
    pub tool_call_count: Option<usize>,
    /// `parsed` | `archived` | `failed`
    pub status: String,
    pub error: Option<String>,
    pub cache_key: String,
    /// 归档原因（仅 `archived` 状态有值；`error` 对归档保持为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_reason: Option<String>,
    /// 归档清单摘要：归档文件数（仅 `archived` 状态有值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_file_count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionIndex {
    pub schema_version: u32,
    pub scanned_at: DateTime<Utc>,
    pub sources: Vec<SourceEntry>,
    pub sessions: Vec<SessionEntry>,
}

impl SessionIndex {
    pub fn empty(now: DateTime<Utc>) -> Self {
        Self {
            schema_version: INDEX_SCHEMA_VERSION,
            scanned_at: now,
            sources: Vec::new(),
            sessions: Vec::new(),
        }
    }

    pub fn find(&self, id: &str) -> Option<&SessionEntry> {
        self.sessions.iter().find(|s| s.id == id)
    }
}

pub fn cache_dir(home: &Path) -> PathBuf {
    home.join("cache")
}

pub fn index_path(home: &Path) -> PathBuf {
    cache_dir(home).join("session_index.json")
}

pub fn runs_dir(home: &Path) -> PathBuf {
    cache_dir(home).join("runs")
}

pub fn run_cache_path(home: &Path, cache_key: &str) -> PathBuf {
    runs_dir(home).join(format!("{}.json", cache_key))
}

/// `sha256(source_path + "\0" + mtime_ms + "\0" + size + "\0" + adapter_version)` 前 32 hex。
pub fn compute_cache_key(source_path: &str, mtime_ms: i64, size: u64, adapter_version: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source_path.as_bytes());
    hasher.update(b"\0");
    hasher.update(mtime_ms.to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(size.to_string().as_bytes());
    hasher.update(b"\0");
    hasher.update(adapter_version.as_bytes());
    let digest = hasher.finalize();
    let mut s = String::with_capacity(32);
    for b in digest.iter().take(16) {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

/// 读取索引；不存在、损坏或版本不符返回 None。
pub fn load_index(home: &Path) -> Option<SessionIndex> {
    let text = fs::read_to_string(index_path(home)).ok()?;
    serde_json::from_str::<SessionIndex>(&text)
        .ok()
        .filter(|idx| idx.schema_version == INDEX_SCHEMA_VERSION)
}

pub fn save_index(home: &Path, index: &SessionIndex) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(index).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    atomic_write(&index_path(home), text.as_bytes())
}

/// 读取命中的 Run 缓存；损坏或不存在返回 None。
pub fn load_run_cache(home: &Path, cache_key: &str) -> Option<RunIR> {
    let text = fs::read_to_string(run_cache_path(home, cache_key)).ok()?;
    serde_json::from_str::<RunIR>(&text).ok()
}

pub fn write_run_cache(home: &Path, cache_key: &str, run: &RunIR) -> std::io::Result<()> {
    let text = serde_json::to_string(run).unwrap_or_else(|_| "{}".to_string());
    atomic_write(&run_cache_path(home, cache_key), text.as_bytes())
}
