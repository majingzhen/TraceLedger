//! DSH `.jsonl` / `.jsonl.zstd` 解析为 `RunIR`（不做任何脱敏）。

use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use tl_ir::model::{
    FileRef, RunIR, SessionRef, SourceMeta, Step, StepKind,
};

use crate::{parse_v4, ADAPTER_ID, ADAPTER_VERSION};

fn parse_error(message: impl Into<String>) -> tl_ir::AdapterError {
    tl_ir::AdapterError::Parse {
        message: message.into(),
    }
}

/// 解析时间戳：RFC3339 字符串，或 epoch 秒/毫秒（数字字符串亦可）。
pub fn parse_timestamp(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return from_epoch(i);
            }
            n.as_f64().and_then(|f| from_epoch(f as i64))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
                return Some(dt.with_timezone(&Utc));
            }
            trimmed.parse::<i64>().ok().and_then(from_epoch)
        }
        _ => None,
    }
}

fn from_epoch(value: i64) -> Option<DateTime<Utc>> {
    // >= 1e12 视为毫秒
    if value.abs() >= 1_000_000_000_000 {
        DateTime::<Utc>::from_timestamp_millis(value)
    } else {
        DateTime::<Utc>::from_timestamp(value, 0)
    }
}

/// 提取文本：字符串、内容块数组（文本块以 `\n` 连接）或带 `text`/`content` 的对象。
pub fn extract_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s.clone()),
                    Value::Object(obj) => {
                        let kind = obj.get("type").and_then(|v| v.as_str());
                        let text_like = matches!(
                            kind,
                            None | Some("text") | Some("input_text") | Some("output_text")
                        );
                        if !text_like {
                            return None;
                        }
                        obj.get("text").and_then(|v| v.as_str()).map(|s| s.to_string())
                    }
                    _ => None,
                })
                .collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
        Value::Object(obj) => obj
            .get("text")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| obj.get("content").and_then(extract_text)),
        _ => None,
    }
}

fn step_ts(obj: &Map<String, Value>) -> Option<DateTime<Utc>> {
    for key in ["ts", "timestamp", "time"] {
        if let Some(v) = obj.get(key) {
            if let Some(dt) = parse_timestamp(v) {
                return Some(dt);
            }
        }
    }
    None
}

fn str_field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(|v| v.as_str()))
}

pub(crate) fn parse_arguments(value: Option<&Value>) -> Option<Value> {
    match value {
        None => None,
        Some(Value::String(s)) => Some(match serde_json::from_str::<Value>(s) {
            Ok(v) => v,
            Err(_) => Value::String(s.clone()),
        }),
        Some(other) => Some(other.clone()),
    }
}

fn error_flag(obj: &Map<String, Value>) -> bool {
    if obj.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false) {
        return true;
    }
    match obj.get("error") {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => true,
    }
}

pub(crate) struct Meta {
    pub(crate) cwd: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) started_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
}

impl Meta {
    fn empty() -> Self {
        Self {
            cwd: None,
            model: None,
            started_at: None,
            ended_at: None,
        }
    }

    fn absorb(&mut self, obj: &Map<String, Value>) {
        if let Some(v) = obj.get("cwd").and_then(|v| v.as_str()) {
            self.cwd = Some(v.to_string());
        }
        if let Some(v) = obj.get("model").and_then(|v| v.as_str()) {
            self.model = Some(v.to_string());
        }
        if let Some(v) = obj.get("started_at").and_then(parse_timestamp) {
            self.started_at = Some(v);
        }
        if let Some(v) = obj.get("ended_at").and_then(parse_timestamp) {
            self.ended_at = Some(v);
        }
    }
}

/// 解析单个 DSH 会话文件。
pub fn parse_session(session: &SessionRef) -> Result<RunIR, tl_ir::AdapterError> {
    let path = Path::new(&session.source_path);
    let bytes = fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            tl_ir::AdapterError::NotFound
        } else {
            tl_ir::AdapterError::Unreadable {
                path: session.source_path.clone(),
                reason: e.to_string(),
            }
        }
    })?;
    let is_zstd = session
        .source_path
        .to_ascii_lowercase()
        .ends_with(".zstd");
    let raw_bytes = if is_zstd {
        crate::decompress::decode_zstd_frames(&bytes).map_err(parse_error)?
    } else {
        bytes
    };
    let text = String::from_utf8(raw_bytes)
        .map_err(|_| parse_error("会话文件不是合法 UTF-8 文本"))?;
    if text.trim().is_empty() {
        return Err(parse_error("空会话文件"));
    }

    let mut meta = Meta::empty();
    let mut steps: Vec<Step> = Vec::new();

    for (line_idx, line) in text.lines().enumerate() {
        let line_no = line_idx + 1;
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|e| parse_error(format!("第 {} 行 JSON 解析失败: {}", line_no, e)))?;
        let obj = value.as_object().ok_or_else(|| {
            parse_error(format!("第 {} 行 JSON 解析失败: 不是 JSON 对象", line_no))
        })?;
        let raw_type = obj
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let ts = step_ts(obj);

        if parse_v4::absorb_event(&raw_type, obj, ts, &mut meta, &mut steps) {
            continue;
        }

        let step = match raw_type.as_str() {
            "session_meta" | "meta" => {
                meta.absorb(obj);
                continue;
            }
            "message" => {
                let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("");
                let content = obj.get("content").or_else(|| obj.get("text"));
                let text = content.and_then(extract_text);
                let kind = match role {
                    "user" => StepKind::User,
                    "assistant" => StepKind::Assistant,
                    "system" => StepKind::System,
                    _ => StepKind::Unknown,
                };
                if kind == StepKind::Unknown {
                    Step {
                        index: 0,
                        kind,
                        ts,
                        text,
                        tool_call_id: None,
                        tool_name: None,
                        args: None,
                        result: None,
                        is_error: None,
                        duration_ms: None,
                        raw_type: Some(raw_type.clone()),
                        extensions: raw_extensions(obj),
                    }
                } else {
                    text_step(ts, kind, text)
                }
            }
            "reasoning" | "thinking" => {
                let text = obj
                    .get("text")
                    .and_then(extract_text)
                    .or_else(|| obj.get("content").and_then(extract_text));
                text_step(ts, StepKind::Reasoning, text)
            }
            "tool_call" => {
                let args_src = obj.get("arguments").or_else(|| obj.get("args"));
                Step {
                    index: 0,
                    kind: StepKind::ToolCall,
                    ts,
                    text: None,
                    tool_call_id: str_field(obj, &["tool_call_id", "id"]).map(str::to_string),
                    tool_name: str_field(obj, &["tool_name", "name"]).map(str::to_string),
                    args: parse_arguments(args_src),
                    result: None,
                    is_error: None,
                    duration_ms: None,
                    raw_type: None,
                    extensions: Map::new(),
                }
            }
            "tool_result" => {
                let result_src = obj
                    .get("result")
                    .or_else(|| obj.get("content"))
                    .or_else(|| obj.get("output"));
                let duration_ms = obj.get("duration_ms").and_then(|v| v.as_u64());
                Step {
                    index: 0,
                    kind: StepKind::ToolResult,
                    ts,
                    text: None,
                    tool_call_id: str_field(obj, &["tool_call_id", "call_id"]).map(str::to_string),
                    tool_name: str_field(obj, &["tool_name", "name"]).map(str::to_string),
                    args: None,
                    result: result_src.cloned(),
                    is_error: Some(error_flag(obj)),
                    duration_ms,
                    raw_type: None,
                    extensions: Map::new(),
                }
            }
            "system" => {
                let text = obj
                    .get("text")
                    .and_then(extract_text)
                    .or_else(|| obj.get("content").and_then(extract_text));
                text_step(ts, StepKind::System, text)
            }
            _ => Step {
                index: 0,
                kind: StepKind::Unknown,
                ts,
                text: obj.get("text").and_then(extract_text),
                tool_call_id: None,
                tool_name: None,
                args: None,
                result: None,
                is_error: None,
                duration_ms: None,
                raw_type: Some(raw_type.clone()),
                extensions: raw_extensions(obj),
            },
        };
        steps.push(step);
    }

    for (i, step) in steps.iter_mut().enumerate() {
        step.index = i as u32;
    }

    let mtime = fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(DateTime::<Utc>::from);
    let first_ts = steps.iter().find_map(|s| s.ts);
    let last_ts = steps.iter().rev().find_map(|s| s.ts);
    let started_at = meta.started_at.or(first_ts).or(mtime);
    let ended_at = meta.ended_at.or(last_ts).or(mtime);

    Ok(RunIR {
        schema_version: 1,
        id: session.id.clone(),
        harness: ADAPTER_ID.to_string(),
        adapter_id: ADAPTER_ID.to_string(),
        adapter_version: ADAPTER_VERSION.to_string(),
        model: meta.model,
        started_at,
        ended_at,
        cwd: meta.cwd,
        source: SourceMeta {
            path: session.source_path.clone(),
            adapter_version: ADAPTER_VERSION.to_string(),
            status: tl_ir::ParseStatus::Parsed,
            error: None,
        },
        steps,
        files: Vec::<FileRef>::new(),
        git: None,
        extensions: Map::new(),
    })
}

pub(crate) fn text_step(ts: Option<DateTime<Utc>>, kind: StepKind, text: Option<String>) -> Step {
    Step {
        index: 0,
        kind,
        ts,
        text,
        tool_call_id: None,
        tool_name: None,
        args: None,
        result: None,
        is_error: None,
        duration_ms: None,
        raw_type: None,
        extensions: Map::new(),
    }
}

fn raw_extensions(obj: &Map<String, Value>) -> Map<String, Value> {
    let mut ext = Map::new();
    ext.insert("raw".to_string(), Value::Object(obj.clone()));
    ext
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn manifest_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn parse_dir() -> PathBuf {
        manifest_dir().join("../../fixtures/dsh/parse")
    }

    fn session_for(path: &Path) -> SessionRef {
        SessionRef {
            id: "dsh:ws-parse/sess-001/plain.jsonl".to_string(),
            harness: "dsh".to_string(),
            source_path: path.to_string_lossy().into_owned(),
            started_at: None,
            ended_at: None,
            title: None,
        }
    }

    #[test]
    fn plain_fixture_matches_expected_run() {
        let path = parse_dir().join("plain.jsonl");
        let run = parse_session(&session_for(&path)).unwrap();
        let expected_raw = fs::read_to_string(parse_dir().join("expected_run.json")).unwrap();
        let expected_raw = expected_raw.replace(
            "__SOURCE_PATH__",
            &path.to_string_lossy().replace('\\', "\\\\"),
        );
        let expected: RunIR = serde_json::from_str(&expected_raw).expect("expected_run.json 合法");
        assert_eq!(run, expected);
    }

    #[test]
    fn double_frame_zstd_equals_plain() {
        let plain_path = parse_dir().join("plain.jsonl");
        let zstd_path = parse_dir().join("double_frame.jsonl.zstd");
        let plain = parse_session(&session_for(&plain_path)).unwrap();
        let mut zst = parse_session(&session_for(&zstd_path)).unwrap();
        zst.source.path = plain.source.path.clone();
        assert_eq!(zst, plain, "双帧 zstd 与等价明文解析结果应完全相同");
    }

    #[test]
    fn v2_zstd_parses() {
        let path = parse_dir().join("sample.v2.jsonl.zstd");
        let run = parse_session(&session_for(&path)).unwrap();
        assert_eq!(run.adapter_id, "dsh");
        assert_eq!(run.adapter_version, "1.1.0");
        assert_eq!(run.steps.len(), 1);
        assert_eq!(run.steps[0].kind, StepKind::Assistant);
        assert_eq!(run.steps[0].text.as_deref(), Some("已收到"));
    }

    #[test]
    fn unknown_event_keeps_raw_type_and_raw_object() {
        let run = parse_session(&session_for(&parse_dir().join("plain.jsonl"))).unwrap();
        let unknown = run
            .steps
            .iter()
            .find(|s| s.kind == StepKind::Unknown)
            .expect("应有未知事件");
        assert_eq!(unknown.raw_type.as_deref(), Some("telemetry"));
        let raw = unknown.extensions.get("raw").unwrap();
        assert_eq!(raw["foo"], 1);
        assert_eq!(raw["type"], "telemetry");
    }

    #[test]
    fn bad_line_reports_line_number_without_content() {
        let path = parse_dir().join("bad_line.jsonl");
        let err = parse_session(&session_for(&path)).unwrap_err().to_string();
        assert!(err.contains("第 3 行"), "{}", err);
        assert!(!err.contains("SECRET_LEAK_MARKER"), "错误信息不得包含行内容：{}", err);
    }

    #[test]
    fn empty_file_is_readable_error() {
        let path = parse_dir().join("empty.jsonl");
        let err = parse_session(&session_for(&path)).unwrap_err().to_string();
        assert!(err.contains("空会话文件"), "{}", err);
    }
}
