//! `manifest.json` 结构（字段顺序固定）。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const PACKAGE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageParseStatus {
    Parsed,
    Archived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageAction {
    Written,
    Truncated,
    Marker,
    MetadataOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestMeta {
    pub harness: String,
    pub adapter_id: String,
    pub adapter_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    pub path: String,
    pub role: String,
    pub action: PackageAction,
    pub size: u64,
    pub sha256: String,
    pub source_sha256: Option<String>,
    pub reason: Option<String>,
}

/// `manifest.json`：字段顺序即序列化顺序。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema_version: u32,
    pub traceledger_version: String,
    pub run_id: String,
    pub job_name: String,
    pub harness: String,
    pub parse_status: PackageParseStatus,
    pub profile: String,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    pub created_at: DateTime<Utc>,
    pub adapter_id: String,
    pub adapter_version: String,
    pub source_session_id: String,
    pub archived_reason: Option<String>,
    pub files: Vec<ManifestFile>,
    pub warnings: Vec<String>,
}
