//! IPC DTO 与统一错误类型（字段 snake_case，与 `docs/IPC-CONTRACT.md` 对齐）。

use serde::{Deserialize, Serialize};
use tl_ir::Profile;

use crate::collector::CollectedFile;
use crate::index::{SessionEntry, SourceEntry};
use crate::registry::RootProbe;
use crate::scan::{ScanProgress, ScanSummary};

pub use crate::materials::{MaterialRole, MaterialUse, MaterialVersion};
pub use crate::delivery::{DeliveryFormat, DeliveryPreview, DeliveryResult, DeliveryStatus};
pub use crate::material_review::{MaterialReview, ReviewAction};
pub use crate::tasks::{Task, TaskEdit};
pub use crate::model_settings::{CredentialEdit, ModelPolicy, ModelSettings, Purpose, ServiceEdit};
pub use crate::model_jobs::{ModelPreview, ModelResult, ModelScope, ModelSelection};
pub use crate::task_sources::{LinkEdit, SourceSession};
pub use crate::task_analysis::DraftAction;
pub use crate::agent_launch::AgentCapability;
pub use crate::harbor_task::{HarborBuild, HarborTask};
pub use crate::harbor_runner::{HarborEvaluation, HarborProbe, HarborRun};
pub use crate::capture::{CaptureAction, CaptureRequest, CaptureSource, CaptureStatus, CaptureTemplate};

/// 词表校验问题（结构化定位：`index` 为条目下标，`field` 为字段名，`code` 为稳定错误码）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssueDto {
    pub index: Option<usize>,
    pub field: String,
    pub code: String,
    pub message: String,
}

impl From<&tl_redact::ValidationIssue> for ValidationIssueDto {
    fn from(i: &tl_redact::ValidationIssue) -> Self {
        Self {
            index: i.index,
            field: i.field.clone(),
            code: i.code.clone(),
            message: i.message.clone(),
        }
    }
}

/// 统一 API 错误：`{ code, message, detail?, issues? }`，`message` 为中文可读文案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 词表校验失败时的结构化问题列表（逐条定位 index / field）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<ValidationIssueDto>>,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            detail: None,
            issues: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_issues(mut self, issues: Vec<ValidationIssueDto>) -> Self {
        self.issues = Some(issues);
        self
    }

    pub fn not_implemented(what: &str) -> Self {
        Self::new("NOT_IMPLEMENTED", format!("功能尚未实现：{}", what))
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ApiError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutDto {
    pub app_version: String,
    pub product_name: String,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    pub lexicon_hash_short: String,
    pub lexicon_entries: usize,
    pub lexicon_enabled: usize,
    pub offline_note: String,
}

/// 数据源探测结果（首页数据源卡）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceProbeDto {
    pub harness: String,
    pub root: String,
    pub roots: Vec<String>,
    /// `settings` | `env` | `default`
    pub root_source: String,
    /// `found` | `empty` | `not_found` | `unreadable`
    pub status: String,
    pub session_count: usize,
    pub archived_count: usize,
    pub failed_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 计数是否来自已保存索引
    pub from_index: bool,
}

impl SourceProbeDto {
    pub fn from_probe(probe: &RootProbe) -> Self {
        let (status, session_count, reason) = match &probe.status {
            crate::registry::RootProbeStatus::Found { session_count } => {
                ("found".to_string(), *session_count, None)
            }
            crate::registry::RootProbeStatus::Empty => ("empty".to_string(), 0, None),
            crate::registry::RootProbeStatus::NotFound => ("not_found".to_string(), 0, None),
            crate::registry::RootProbeStatus::Unreadable { reason } => {
                ("unreadable".to_string(), 0, Some(reason.clone()))
            }
        };
        Self {
            harness: probe.harness.clone(),
            root: probe.root.clone(),
            roots: vec![probe.root.clone()],
            root_source: "default".to_string(),
            status,
            session_count,
            archived_count: 0,
            failed_count: 0,
            reason,
            from_index: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCounts {
    pub all: usize,
    pub parsed: usize,
    pub archived: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionListDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanned_at: Option<chrono::DateTime<chrono::Utc>>,
    pub total: usize,
    pub counts: StatusCounts,
    pub sessions: Vec<SessionEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRunDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_digest: Option<String>,
    pub session: SessionEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<tl_ir::RunIR>,
    #[serde(default)]
    pub collected_files: Vec<CollectedFile>,
    #[serde(default)]
    pub unresolved: Vec<String>,
}

/// 会话 Git 对齐结果：`git` 为空时 `reason` 为原因码。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionGitDto {
    pub git: Option<tl_ir::GitInfo>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSourceInfo {
    pub session_id: String,
    pub source_path: String,
    pub source_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub exists: bool,
    pub harness: String,
    /// 源目录是否可作为「打开位置」目标（归档会话用源文件所在目录）
    pub open_dir: String,
}

/// 导出请求（预检与执行共用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRequest {
    pub session_ids: Vec<String>,
    pub profile: Profile,
    #[serde(default)]
    pub out_dir: Option<String>,
    #[serde(default)]
    pub retry_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WillWriteItem {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WillSkipItem {
    pub name: String,
    /// `binary` | `oversize` | `secret_file` | `missing` | `unreadable` | `unresolved`
    pub reason_kind: String,
    pub policy_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskItem {
    pub kind: String,
    pub message: String,
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PreflightDto {
    pub profile: String,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    pub lexicon_hash_short: String,
    pub lexicon_entries: usize,
    pub lexicon_enabled: usize,
    pub out_dir: String,
    pub job_names: Vec<String>,
    pub estimated_files: usize,
    pub estimated_bytes: u64,
    pub will_write: Vec<WillWriteItem>,
    pub will_skip: Vec<WillSkipItem>,
    pub risks: Vec<RiskItem>,
    pub secret_file_hits: usize,
    pub blocking_errors: Vec<String>,
    #[serde(default)]
    pub notices: Vec<String>,
    #[serde(default)]
    pub sessions: Vec<PreflightSession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightSession {
    pub id: String,
    pub title: String,
    /// `parsed` | `archived` | `failed` | `missing`
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportJobStatus {
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportJobError {
    /// `align` | `redact` | `pack` | `rescan` | `validate`
    pub stage: String,
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportJobStats {
    pub files_written: usize,
    pub total_hits: usize,
    pub package_bytes: u64,
    pub elapsed_ms: u64,
}

impl Default for ExportJobStats {
    fn default() -> Self {
        Self {
            files_written: 0,
            total_hits: 0,
            package_bytes: 0,
            elapsed_ms: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportJobResult {
    pub job_id: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_name: Option<String>,
    pub status: ExportJobStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ExportJobError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_summary: Option<tl_redact::RedactReport>,
    pub stats: ExportJobStats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportBatchResult {
    pub batch_id: String,
    pub profile: Profile,
    pub out_dir: String,
    pub jobs: Vec<ExportJobResult>,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportStage {
    Align,
    Redact,
    Pack,
    Rescan,
}

impl ExportStage {
    pub fn as_str(self) -> &'static str {
        match self {
            ExportStage::Align => "align",
            ExportStage::Redact => "redact",
            ExportStage::Pack => "pack",
            ExportStage::Rescan => "rescan",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
    Pending,
    Running,
    Done,
    Failed,
}

impl StageState {
    pub fn as_str(self) -> &'static str {
        match self {
            StageState::Pending => "pending",
            StageState::Running => "running",
            StageState::Done => "done",
            StageState::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportProgress {
    pub job_id: String,
    pub session_id: String,
    pub session_index: usize,
    pub session_total: usize,
    pub stage: String,
    pub stage_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_detail: Option<String>,
    pub job_state: String,
    pub percent: u8,
}

pub type ScanProgressEvent = ScanProgress;
pub type ScanDoneEvent = ScanSummary;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartScanResponse {
    pub job_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanDonePayload {
    pub job_id: String,
    pub summary: ScanSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartExportResponse {
    pub batch_id: String,
    pub job_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexiconDto {
    pub path: String,
    pub exists: bool,
    pub valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub hash: String,
    pub hash_short: String,
    pub entries: Vec<tl_redact::LexiconEntry>,
    pub total: usize,
    pub enabled: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryDto {
    pub id: String,
    pub name: String,
    pub description: String,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesetSummaryDto {
    pub ruleset_version: String,
    pub ruleset_raw_version: String,
    pub categories: Vec<CategoryDto>,
    pub rules_count: usize,
    pub lexicon_hash: String,
    pub lexicon_hash_short: String,
    pub lexicon_entries: usize,
    pub lexicon_enabled: usize,
    pub lexicon_valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lexicon_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lexicon_mtime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseLexiconResult {
    pub valid: bool,
    pub entries: Vec<tl_redact::LexiconEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// 导入解析失败时的结构化问题列表（条目下标 + 字段 + 原因）。
    #[serde(default)]
    pub issues: Vec<ValidationIssueDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestSourceResult {
    pub probe: RootProbe,
    pub session_count: usize,
}

/// 导出历史列表项（设置页历史卡展示；不包含报告原文，产物目录存在性由后端顺带探测）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportHistoryItemDto {
    /// ISO 8601 UTC 时间（秒精度）
    pub time: String,
    pub session_id: String,
    pub session_title: String,
    pub job_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_dir: Option<String>,
    pub profile: Profile,
    /// `succeeded` | `failed`
    pub status: String,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    /// 产物目录当前是否存在（不读取内容）
    pub dir_exists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 导出历史分页结果（按时间倒序，最新在前）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportHistoryPageDto {
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub entries: Vec<ExportHistoryItemDto>,
}

/// `get_home_summary` 之类聚合响应的占位未使用。
pub type SourceListDto = Vec<SourceEntry>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_serializes_to_code_and_message_without_debug_noise() {
        let err = ApiError::new("EMPTY_SELECTION", "请至少选择 1 个会话");
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["code"], "EMPTY_SELECTION");
        assert_eq!(v["message"], "请至少选择 1 个会话");
        assert!(v.get("detail").is_none());
        let detail = ApiError::new("IO", "读取失败").with_detail("path");
        let v2 = serde_json::to_value(&detail).unwrap();
        assert_eq!(v2["detail"], "path");
        let not_impl = ApiError::not_implemented("get_lexicon");
        assert_eq!(not_impl.code, "NOT_IMPLEMENTED");
        assert!(not_impl.message.contains("get_lexicon"));
        let round: ApiError = serde_json::from_value(v).unwrap();
        assert_eq!(round, err);
    }

    #[test]
    fn dto_round_trip_preflight_and_export() {
        let pf = PreflightDto {
            profile: "annotation".into(),
            ruleset_version: "v1.3.0".into(),
            lexicon_hash: "a".repeat(64),
            lexicon_hash_short: "aaaa…aaaa".into(),
            lexicon_entries: 6,
            lexicon_enabled: 5,
            out_dir: "D:/out".into(),
            job_names: vec!["job_12345678".into()],
            estimated_files: 3,
            estimated_bytes: 100,
            will_write: vec![WillWriteItem {
                label: "manifest · redact_report · RULESET_VERSION".into(),
                detail: None,
                size_bytes: Some(2048),
            }],
            will_skip: vec![WillSkipItem {
                name: ".env".into(),
                reason_kind: "secret_file".into(),
                policy_label: "整文件替换为标记".into(),
            }],
            risks: vec![RiskItem {
                kind: "long_base64".into(),
                message: "检测到超长 base64 片段".into(),
                location: "steps[1].text".into(),
                length: Some(128),
            }],
            secret_file_hits: 1,
            blocking_errors: vec![],
            notices: vec![],
            sessions: vec![PreflightSession {
                id: "dsh:a".into(),
                title: "t".into(),
                status: "parsed".into(),
            }],
        };
        let s = serde_json::to_string(&pf).unwrap();
        let back: PreflightDto = serde_json::from_str(&s).unwrap();
        assert_eq!(back, pf);

        let req = ExportRequest {
            session_ids: vec!["dsh:a".into()],
            profile: Profile::Annotation,
            out_dir: None,
            retry_of: None,
        };
        let back_req: ExportRequest = serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
        assert_eq!(back_req, req);
        let from_short: ExportRequest = serde_json::from_str(r#"{"session_ids":[],"profile":"internal"}"#).unwrap();
        assert_eq!(from_short.profile, Profile::Internal);
        assert!(from_short.out_dir.is_none());
    }
}
