//! WorkBuddy `.jsonl` 解析为 `RunIR`（不做任何脱敏）；无法识别的结构降级为归档。
//!
//! 真机事件结构（见 `docs/ADAPTER_NOTES.md`）：
//! - `session-meta` / `ai-title` 与 `file-history-snapshot` 等簿记事件：不生成步骤；
//! - `message`（`role=user|assistant|system`）→ `user` / `assistant` / `system`；
//!   其中 `role=user` 的 `<user_query>` 为用户提问，其余注入内容拆为 `system`；
//! - `reasoning` → `reasoning`（优先 `rawContent`，其次 `content`）；
//! - `function_call` → `tool_call`（`callId`、`name`、`arguments`）；
//! - `function_call_result` → `tool_result`（`callId`、`name`、`status`、`output`）；
//! - 其余 `type` 一律 `unknown`，保留 `raw_type` 与 `extensions.raw`。

use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use tl_ir::model::{RunIR, SessionRef, SourceMeta, Step, StepKind};
use tl_ir::{AdapterError, ParseOutput};

use crate::archive::{self, ARCHIVED_REASON_UNSUPPORTED};
use crate::{ADAPTER_ID, ADAPTER_VERSION};

/// 空会话文件的归档原因。
pub const ARCHIVED_REASON_EMPTY: &str = "空会话文件，未识别到受支持的结构化消息格式";
/// 非 UTF-8 文本的归档原因。
pub const ARCHIVED_REASON_NOT_TEXT: &str = "会话文件不是合法 UTF-8 文本，按归档处理";

fn not_found_or_unreadable(path: &Path, err: &std::io::Error) -> AdapterError {
    if err.kind() == std::io::ErrorKind::NotFound {
        AdapterError::NotFound
    } else {
        AdapterError::Unreadable {
            path: path.to_string_lossy().into_owned(),
            reason: err.to_string(),
        }
    }
}

/// 解析时间戳：epoch 秒 / 毫秒（数字或数字字符串）或 RFC3339 字符串。
fn parse_timestamp(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .and_then(from_epoch),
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
    if value.abs() >= 1_000_000_000_000 {
        DateTime::<Utc>::from_timestamp_millis(value)
    } else {
        DateTime::<Utc>::from_timestamp(value, 0)
    }
}

fn step_ts(obj: &Map<String, Value>) -> Option<DateTime<Utc>> {
    ["timestamp", "ts", "time"]
        .iter()
        .find_map(|key| obj.get(*key).and_then(parse_timestamp))
}

/// 提取文本：字符串、内容块数组（文本块以 `\n` 连接）或带 `text` 字段的对象。
/// 仅提取 `type` 为 `text` / `input_text` / `output_text` / `reasoning_text` 或缺省的块；
/// 图片引用块（`image_blob_ref` 等）不产生文本，也不伪造步骤。
fn extract_text(value: &Value) -> Option<String> {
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
                            None | Some("text" | "input_text" | "output_text" | "reasoning_text")
                        );
                        if !text_like {
                            return None;
                        }
                        obj.get("text").and_then(|v| v.as_str()).map(str::to_string)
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
            .map(str::to_string)
            .or_else(|| obj.get("content").and_then(extract_text)),
        _ => None,
    }
}

/// 整条由运行时生成的 `role=user` 消息（压缩摘要、后台任务通知等）的起始标签。
const INJECTED_TAGS: [&str; 4] = [
    "<system-reminder",
    "<cb_summary",
    "<conversation_history_summary",
    "<task-notification",
];

/// 拆分 `role=user` 消息为（用户提问，注入上下文）：
/// 真机格式为若干 `<system-reminder>` 块后接 `<user_query>`；没有标签的消息整条视为用户提问。
fn split_user_message(text: &str) -> (Option<String>, Option<String>) {
    const OPEN: &str = "<user_query>";
    const CLOSE: &str = "</user_query>";
    const REMINDER_END: &str = "</system-reminder>";
    let trimmed = text.trim();
    let injected = INJECTED_TAGS.iter().any(|t| trimmed.starts_with(t));
    if !injected || trimmed.starts_with(INJECTED_TAGS[0]) {
        // 提示词正文也可能提到 <user_query>，优先取最后一个提醒块之后的
        let after = trimmed.rfind(REMINDER_END).map_or(0, |i| i + REMINDER_END.len());
        let start = trimmed[after..].find(OPEN).map(|i| i + after).or_else(|| trimmed.find(OPEN));
        if let Some(start) = start {
            let body = start + OPEN.len();
            let end = trimmed[body..].rfind(CLOSE).map_or(trimmed.len(), |i| i + body);
            let rest = trimmed.get(end + CLOSE.len()..).unwrap_or("");
            let context = [trimmed[..start].trim(), rest.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            return (
                Some(trimmed[body..end].trim().to_string()),
                Some(context).filter(|s| !s.is_empty()),
            );
        }
    }
    if injected {
        (None, Some(trimmed.to_string()))
    } else {
        (Some(text.to_string()), None)
    }
}

fn str_field<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(|v| v.as_str()))
        .filter(|s| !s.trim().is_empty())
}

fn parse_arguments(value: Option<&Value>) -> Option<Value> {
    match value {
        None => None,
        Some(Value::String(s)) => Some(match serde_json::from_str::<Value>(s) {
            Ok(v) => v,
            Err(_) => Value::String(s.clone()),
        }),
        Some(other) => Some(other.clone()),
    }
}

/// 工具结果成败信号：`status` 非 `completed` 视为失败；显式 `is_error=true` 或非空 `error` 亦为失败。
fn error_flag(obj: &Map<String, Value>) -> bool {
    if obj.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false) {
        return true;
    }
    match obj.get("error") {
        Some(Value::String(s)) if !s.trim().is_empty() => return true,
        Some(Value::Null) | Some(Value::String(_)) | None => {}
        Some(_) => return true,
    }
    match obj.get("status").and_then(|v| v.as_str()) {
        Some("completed") => false,
        Some(_) => true,
        None => false,
    }
}

fn text_step(ts: Option<DateTime<Utc>>, kind: StepKind, text: Option<String>) -> Step {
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

fn unknown_step(raw_type: &str, ts: Option<DateTime<Utc>>, obj: &Map<String, Value>) -> Step {
    Step {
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
        raw_type: Some(raw_type.to_string()),
        extensions: raw_extensions(obj),
    }
}

struct Meta {
    cwd: Option<String>,
    model: Option<String>,
    started_at: Option<DateTime<Utc>>,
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

    fn absorb_ts(&mut self, ts: Option<DateTime<Utc>>) {
        let Some(ts) = ts else { return };
        if self.started_at.map(|s| ts < s).unwrap_or(true) {
            self.started_at = Some(ts);
        }
        if self.ended_at.map(|e| ts > e).unwrap_or(true) {
            self.ended_at = Some(ts);
        }
    }

    fn absorb(&mut self, obj: &Map<String, Value>) {
        if self.cwd.is_none() {
            if let Some(cwd) = obj.get("cwd").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                self.cwd = Some(cwd.to_string());
            }
        }
        if self.model.is_none() {
            let model = obj
                .get("providerData")
                .and_then(|pd| pd.get("model").or_else(|| pd.get("requestModelName")))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            if let Some(m) = model {
                self.model = Some(m.to_string());
            }
        }
    }
}

/// 解析 WorkBuddy 会话：文件会话尽力解析为 `RunIR`，不可识别 / 损坏 / 空文件降级为 `Archived`；
/// 目录会话恒为 `Archived`（枚举归档文件）。只有文件完全不可读才返回 `Unreadable`。
pub fn parse_session(session: &SessionRef) -> Result<ParseOutput, AdapterError> {
    let path = Path::new(&session.source_path);
    let meta = fs::metadata(path).map_err(|e| not_found_or_unreadable(path, &e))?;
    if meta.is_dir() {
        return archive::archive_session(session, ARCHIVED_REASON_UNSUPPORTED);
    }
    let bytes = fs::read(path).map_err(|e| not_found_or_unreadable(path, &e))?;
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(_) => return archive::archive_session(session, ARCHIVED_REASON_NOT_TEXT),
    };
    if text.trim().is_empty() {
        return archive::archive_session(session, ARCHIVED_REASON_EMPTY);
    }

    let mut meta = Meta::empty();
    let mut steps: Vec<Step> = Vec::new();
    let mut recognized_steps: usize = 0;

    for (line_idx, line) in text.lines().enumerate() {
        let line_no = line_idx + 1;
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                return archive::archive_session(
                    session,
                    format!("会话文件格式无法识别：第 {} 行不是合法 JSON，按归档处理", line_no),
                );
            }
        };
        let Some(obj) = value.as_object() else {
            return archive::archive_session(
                session,
                format!("会话文件格式无法识别：第 {} 行不是 JSON 对象，按归档处理", line_no),
            );
        };
        let ts = step_ts(obj);
        meta.absorb_ts(ts);
        meta.absorb(obj);
        let raw_type = obj
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();

        let step = match raw_type.as_str() {
            // 元信息与运行时簿记事件不生成步骤
            "session-meta" | "ai-title" | "file-history-snapshot" | "acp-terminal-state"
            | "context-usage" | "model-usage" | "resend-fork-notice" => continue,
            "message" => {
                let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("");
                let text = obj
                    .get("content")
                    .or_else(|| obj.get("text"))
                    .and_then(extract_text);
                match role {
                    "user" => {
                        let (query, context) = match text.as_deref().map(split_user_message) {
                            Some(parts) => parts,
                            None => (None, None),
                        };
                        recognized_steps += 1;
                        // 仅含图片等无文本的消息也保留一条用户步骤
                        if query.is_some() || context.is_none() {
                            steps.push(text_step(ts, StepKind::User, query));
                        }
                        if context.is_some() {
                            steps.push(text_step(ts, StepKind::System, context));
                        }
                        continue;
                    }
                    "assistant" => text_step(ts, StepKind::Assistant, text),
                    "system" => text_step(ts, StepKind::System, text),
                    _ => unknown_step(&raw_type, ts, obj),
                }
            }
            "reasoning" | "thinking" => {
                let text = ["rawContent", "content"].into_iter().find_map(|field| {
                    obj.get(field).and_then(extract_text).filter(|s| !s.trim().is_empty())
                });
                text_step(ts, StepKind::Reasoning, text)
            }
            "function_call" => Step {
                index: 0,
                kind: StepKind::ToolCall,
                ts,
                text: None,
                tool_call_id: str_field(obj, &["callId", "call_id", "tool_call_id", "id"]).map(str::to_string),
                tool_name: str_field(obj, &["name", "tool_name"]).map(str::to_string),
                args: parse_arguments(obj.get("arguments").or_else(|| obj.get("args"))),
                result: None,
                is_error: None,
                duration_ms: None,
                raw_type: None,
                extensions: Map::new(),
            },
            "function_call_result" => Step {
                index: 0,
                kind: StepKind::ToolResult,
                ts,
                text: None,
                tool_call_id: str_field(obj, &["callId", "call_id", "tool_call_id"]).map(str::to_string),
                tool_name: str_field(obj, &["name", "tool_name"]).map(str::to_string),
                args: None,
                result: obj
                    .get("output")
                    .or_else(|| obj.get("result"))
                    .or_else(|| obj.get("content"))
                    .and_then(extract_text)
                    .map(Value::String),
                is_error: Some(error_flag(obj)),
                duration_ms: obj.get("duration_ms").and_then(|v| v.as_u64()),
                raw_type: None,
                extensions: Map::new(),
            },
            "system" => {
                let text = obj
                    .get("text")
                    .or_else(|| obj.get("content"))
                    .and_then(extract_text);
                text_step(ts, StepKind::System, text)
            }
            _ => unknown_step(&raw_type, ts, obj),
        };
        if step.kind != StepKind::Unknown {
            recognized_steps += 1;
        }
        steps.push(step);
    }

    // 完全没有任何可识别事件（只剩未知类型）说明不是受支持的会话格式，按归档处理。
    if steps.is_empty() || recognized_steps == 0 {
        return archive::archive_session(session, ARCHIVED_REASON_UNSUPPORTED);
    }
    for (i, step) in steps.iter_mut().enumerate() {
        step.index = i as u32;
    }

    let mtime = fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(DateTime::<Utc>::from);
    let started_at = meta.started_at.or(mtime).or(session.started_at);
    let ended_at = meta.ended_at.or(mtime).or(session.ended_at);

    Ok(ParseOutput::Parsed(RunIR {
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
        files: Vec::new(),
        git: None,
        extensions: Map::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture_root;
    use std::path::PathBuf;

    fn parse_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/workbuddy/parse")
    }

    const SAMPLE_ID: &str =
        "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-0000000000a1.jsonl";

    fn session_for(path: &Path, id: &str) -> SessionRef {
        SessionRef {
            id: id.to_string(),
            harness: "workbuddy".to_string(),
            source_path: path.to_string_lossy().into_owned(),
            started_at: None,
            ended_at: None,
            title: None,
        }
    }

    #[test]
    fn sample_fixture_matches_expected_run() {
        let path = parse_dir().join("sample_session.jsonl");
        let out = parse_session(&session_for(&path, SAMPLE_ID)).unwrap();
        let ParseOutput::Parsed(run) = out else {
            panic!("样例应解析为 Parsed，实际 {:?}", out);
        };
        let expected_raw = fs::read_to_string(parse_dir().join("expected_run.json")).unwrap();
        let expected_raw = expected_raw.replace(
            "__SOURCE_PATH__",
            &path.to_string_lossy().replace('\\', "\\\\"),
        );
        let expected: RunIR = serde_json::from_str(&expected_raw).expect("expected_run.json 合法");
        assert_eq!(run, expected);
        assert_eq!(run.adapter_id, "workbuddy");
        assert_eq!(run.adapter_version, ADAPTER_VERSION);
        assert_eq!(run.steps.len(), 10);
        // 覆盖全部出现的 kind
        let kinds: Vec<StepKind> = run.steps.iter().map(|s| s.kind).collect();
        for k in [
            StepKind::User,
            StepKind::Assistant,
            StepKind::Reasoning,
            StepKind::ToolCall,
            StepKind::ToolResult,
            StepKind::System,
            StepKind::Unknown,
        ] {
            assert!(kinds.contains(&k), "缺少 kind {:?}", k);
        }
        // 工具调用配对（callId）
        let call_ids: Vec<(Option<&str>, Option<&str>)> = run
            .steps
            .iter()
            .filter(|s| matches!(s.kind, StepKind::ToolCall | StepKind::ToolResult))
            .map(|s| (s.tool_call_id.as_deref(), s.tool_name.as_deref()))
            .collect();
        assert_eq!(
            call_ids,
            vec![
                (Some("call_read_1"), Some("Read")),
                (Some("call_read_1"), Some("Read")),
                (Some("call_bash_1"), Some("Bash")),
                (Some("call_bash_1"), Some("Bash")),
            ]
        );
        // 成功/失败信号
        let results: Vec<Option<bool>> = run
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::ToolResult)
            .map(|s| s.is_error)
            .collect();
        assert_eq!(results, vec![Some(false), Some(true)]);
        // 字符串 JSON 参数被解析为对象；非 JSON 参数保留字符串
        assert_eq!(run.steps[2].args, Some(serde_json::json!({"file_path": "notes.md"})));
        assert_eq!(run.steps[5].args, Some(Value::String("echo synthetic-raw-arguments".into())));
        // 未知事件保留 raw_type 与 extensions.raw
        let unknown = run.steps.last().unwrap();
        assert_eq!(unknown.raw_type.as_deref(), Some("telemetry"));
        assert_eq!(unknown.extensions.get("raw").unwrap()["type"], "telemetry");
        assert_eq!(unknown.extensions["raw"]["foo"], 1);
    }

    #[test]
    fn user_message_splits_query_from_injected_context() {
        let some = |s: &str| Some(s.to_string());
        assert_eq!(split_user_message("普通提问"), (some("普通提问"), None));
        assert_eq!(
            split_user_message(
                "<system-reminder>提到 <user_query>假</user_query></system-reminder>\n<user_query>真</user_query>\n<image_local_path>a.png</image_local_path>"
            ),
            (
                some("真"),
                some("<system-reminder>提到 <user_query>假</user_query></system-reminder>\n<image_local_path>a.png</image_local_path>")
            )
        );
        // 摘要里引用的历史提问不是本轮提问
        let summary = "<cb_summary><user_query>旧</user_query></cb_summary>";
        assert_eq!(split_user_message(summary), (None, some(summary)));
        // 用户自己粘贴了结束标签
        assert_eq!(split_user_message("<user_query>贴 </user_query> 标签</user_query>").0, some("贴 </user_query> 标签"));
        assert_eq!(split_user_message("<user_query>未闭合").0, some("未闭合"));
    }

    #[test]
    fn bad_json_file_degrades_to_archived_not_error() {
        let path = parse_dir().join("bad_json.jsonl");
        let out = parse_session(&session_for(&path, "workbuddy:projects/p/bad.jsonl")).unwrap();
        match out {
            ParseOutput::Archived(a) => {
                assert!(a.reason.contains("第 2 行"), "reason={}", a.reason);
                assert!(!a.reason.contains("合成损坏会话"), "reason 不得包含行内容");
                let rels: Vec<&str> = a.files.iter().map(|f| f.rel_path.as_str()).collect();
                assert_eq!(rels, vec!["bad_json.jsonl"], "单文件会话归档应枚举自身 bundle");
                assert!(a.files[0].sha256.is_some());
            }
            other => panic!("期望 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn empty_file_degrades_to_archived_with_reason() {
        let path = parse_dir().join("empty.jsonl");
        let out = parse_session(&session_for(&path, "workbuddy:projects/p/empty.jsonl")).unwrap();
        match out {
            ParseOutput::Archived(a) => {
                assert_eq!(a.reason, ARCHIVED_REASON_EMPTY);
                assert_eq!(a.files.len(), 1);
                assert_eq!(a.files[0].rel_path, "empty.jsonl");
                assert_eq!(a.files[0].size, 0);
            }
            other => panic!("期望 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn unknown_only_file_has_no_steps_and_is_archived() {
        let path = parse_dir().join("unknown_only.jsonl");
        let out = parse_session(&session_for(&path, "workbuddy:projects/p/u.jsonl")).unwrap();
        match out {
            ParseOutput::Archived(a) => assert_eq!(a.reason, ARCHIVED_REASON_UNSUPPORTED),
            other => panic!("期望 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn directory_session_is_always_archived_and_enumerates_files() {
        let root = fixture_root();
        let dir = root.join("projects/C-Users-alex-DemoProject/archive-demo");
        let session = session_for(&dir, "workbuddy:projects/C-Users-alex-DemoProject/archive-demo");
        match parse_session(&session).unwrap() {
            ParseOutput::Archived(a) => {
                assert_eq!(a.reason, ARCHIVED_REASON_UNSUPPORTED);
                let rels: Vec<&str> = a.files.iter().map(|f| f.rel_path.as_str()).collect();
                assert_eq!(rels, vec![".env", "chat.json", "logo.png", "notes.md", "restricted.log"]);
            }
            other => panic!("目录会话应为 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn corrupt_root_fixture_file_is_archived_with_bundle() {
        let root = fixture_root();
        let file = root.join("projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000002.jsonl");
        let session = session_for(
            &file,
            "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000002.jsonl",
        );
        match parse_session(&session).unwrap() {
            ParseOutput::Archived(a) => {
                assert!(a.reason.contains("第 2 行"), "reason={}", a.reason);
                let rels: Vec<&str> = a.files.iter().map(|f| f.rel_path.as_str()).collect();
                assert_eq!(
                    rels,
                    vec![
                        "0f6c2a10-0000-4000-8000-000000000002.acp-session.json",
                        "0f6c2a10-0000-4000-8000-000000000002.jsonl",
                    ]
                );
            }
            other => panic!("损坏文件应为 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn readable_root_fixture_parses_to_run() {
        let root = fixture_root();
        let file = root.join("projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000001.jsonl");
        let id = "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000001.jsonl";
        match parse_session(&session_for(&file, id)).unwrap() {
            ParseOutput::Parsed(run) => {
                assert_eq!(run.id, id);
                assert_eq!(run.model.as_deref(), Some("synthetic-model-v1"));
                assert!(run.cwd.is_some());
                assert_eq!(run.steps[0].kind, StepKind::User);
                assert_eq!(run.steps[1].text.as_deref(), Some("合成思考：先读取 notes.md。"));
                assert_eq!(run.steps.len(), 5);
            }
            other => panic!("可读会话应为 Parsed，得到 {:?}", other),
        }
    }
}
