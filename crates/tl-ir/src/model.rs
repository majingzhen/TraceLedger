//! RunIR 领域模型与公共枚举。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 导出档位：annotation = 对外交付（最严），internal = 本人复盘。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Annotation,
    Internal,
}

impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Annotation => "annotation",
            Profile::Internal => "internal",
        }
    }
}

impl std::fmt::Display for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 会话解析状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParseStatus {
    Parsed,
    Archived,
    Failed,
}

/// 文件在会话中的角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    Input,
    Output,
    Attachment,
    Workspace,
}

/// 步骤类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    User,
    Assistant,
    Reasoning,
    ToolCall,
    ToolResult,
    System,
    Unknown,
}

/// 会话引用（发现阶段的最小元信息）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRef {
    pub id: String,
    pub harness: String,
    pub source_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// 统一轨迹步骤。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub index: u32,
    pub kind: StepKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_type: Option<String>,
    /// 始终输出 `{}`。
    #[serde(default)]
    pub extensions: Map<String, Value>,
}

/// 会话涉及的文件引用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRef {
    pub path: String,
    pub role: FileRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitCommit {
    pub sha: String,
    pub short_sha: String,
    pub time: Option<DateTime<Utc>>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitDiffRef {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    pub head_sha: String,
    #[serde(default)]
    pub commits: Vec<GitCommit>,
    #[serde(default)]
    pub diff_refs: Vec<GitDiffRef>,
}

/// 解析来源元信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceMeta {
    pub path: String,
    pub adapter_version: String,
    pub status: ParseStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 统一轨迹中间表示。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunIR {
    pub schema_version: u32,
    pub id: String,
    pub harness: String,
    pub adapter_id: String,
    pub adapter_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub source: SourceMeta,
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub files: Vec<FileRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitInfo>,
    /// 始终输出 `{}`。
    #[serde(default)]
    pub extensions: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_json() -> &'static str {
        include_str!("../../../fixtures/runir/sample_run.json")
    }

    #[test]
    fn sample_round_trip_is_stable() {
        let run: RunIR = serde_json::from_str(sample_json()).expect("sample_run.json 应可反序列化");
        assert_eq!(run.schema_version, 1);
        assert_eq!(run.steps.len(), 6);
        let first = serde_json::to_string(&run).unwrap();
        let again: RunIR = serde_json::from_str(&first).unwrap();
        assert_eq!(run, again);
        let second = serde_json::to_string(&again).unwrap();
        assert_eq!(first, second, "序列化结果应稳定");
    }

    #[test]
    fn missing_optional_fields_can_load() {
        let minimal = r#"{
            "schema_version": 1,
            "id": "s1",
            "harness": "dsh",
            "adapter_id": "dsh",
            "adapter_version": "0.1.0",
            "source": {"path": "/tmp/s1.jsonl", "adapter_version": "0.1.0", "status": "parsed"}
        }"#;
        let run: RunIR = serde_json::from_str(minimal).unwrap();
        assert!(run.model.is_none());
        assert!(run.steps.is_empty());
        assert!(run.files.is_empty());
        assert!(run.extensions.is_empty());
        let v = serde_json::to_value(&run).unwrap();
        assert_eq!(v["extensions"], serde_json::json!({}));
        assert!(v.get("model").is_none());
    }

    #[test]
    fn unknown_kind_keeps_raw_type() {
        let run: RunIR = serde_json::from_str(sample_json()).unwrap();
        let unknown = run.steps.iter().find(|s| s.kind == StepKind::Unknown).unwrap();
        assert_eq!(unknown.raw_type.as_deref(), Some("weird_payload"));
        let v = serde_json::to_value(unknown).unwrap();
        assert_eq!(v["kind"], "unknown");
        assert_eq!(v["raw_type"], "weird_payload");
        assert_eq!(v["extensions"], serde_json::json!({}));
    }

    #[test]
    fn enum_values_serialize_exactly() {
        let cases: Vec<(String, &str)> = vec![
            (serde_json::to_string(&Profile::Annotation).unwrap(), "\"annotation\""),
            (serde_json::to_string(&Profile::Internal).unwrap(), "\"internal\""),
            (serde_json::to_string(&ParseStatus::Parsed).unwrap(), "\"parsed\""),
            (serde_json::to_string(&ParseStatus::Archived).unwrap(), "\"archived\""),
            (serde_json::to_string(&ParseStatus::Failed).unwrap(), "\"failed\""),
            (serde_json::to_string(&FileRole::Input).unwrap(), "\"input\""),
            (serde_json::to_string(&FileRole::Output).unwrap(), "\"output\""),
            (serde_json::to_string(&FileRole::Attachment).unwrap(), "\"attachment\""),
            (serde_json::to_string(&FileRole::Workspace).unwrap(), "\"workspace\""),
            (serde_json::to_string(&StepKind::User).unwrap(), "\"user\""),
            (serde_json::to_string(&StepKind::Assistant).unwrap(), "\"assistant\""),
            (serde_json::to_string(&StepKind::Reasoning).unwrap(), "\"reasoning\""),
            (serde_json::to_string(&StepKind::ToolCall).unwrap(), "\"tool_call\""),
            (serde_json::to_string(&StepKind::ToolResult).unwrap(), "\"tool_result\""),
            (serde_json::to_string(&StepKind::System).unwrap(), "\"system\""),
            (serde_json::to_string(&StepKind::Unknown).unwrap(), "\"unknown\""),
        ];
        for (actual, expected) in cases {
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn time_round_trips_as_rfc3339_utc() {
        let ts = Utc.with_ymd_and_hms(2026, 12, 24, 14, 2, 0).unwrap();
        let step = Step {
            index: 0,
            kind: StepKind::User,
            ts: Some(ts),
            text: None,
            tool_call_id: None,
            tool_name: None,
            args: None,
            result: None,
            is_error: None,
            duration_ms: None,
            raw_type: None,
            extensions: Map::new(),
        };
        let v = serde_json::to_value(&step).unwrap();
        assert_eq!(v["ts"], "2026-12-24T14:02:00Z");
        let back: Step = serde_json::from_value(v).unwrap();
        assert_eq!(back.ts, Some(ts));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let raw = r#"{
            "schema_version": 1,
            "id": "s2",
            "harness": "dsh",
            "adapter_id": "dsh",
            "adapter_version": "0.1.0",
            "source": {"path": "/tmp/s2.jsonl", "adapter_version": "0.1.0", "status": "parsed"},
            "future_field": {"a": 1}
        }"#;
        let run: RunIR = serde_json::from_str(raw).unwrap();
        assert_eq!(run.id, "s2");
    }
}
