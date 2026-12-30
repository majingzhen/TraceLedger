//! DSH v4 会话事件映射：`{"type":"<域>/<事件>","seq":N,"time":<毫秒>,"data":{...}}`。
//!
//! 运行时簿记事件不生成步骤；未登记的事件返回 `false`，由调用方按未知事件保留。

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use tl_ir::model::{Step, StepKind};

use crate::parse::{extract_text, parse_arguments, parse_timestamp, text_step, Meta};

/// 簿记事件：权限/沙箱配置、步骤边界、请求元信息、投递回执等，
/// 或内容已由其它事件表达（如 `agent/inbox/spliced` 与 `user/message` 重复）。
const BOOKKEEPING: [&str; 25] = [
    "agent-preset/selected",
    "agent/inbox/spliced",
    "approval/asked",
    "approval/decided",
    "approval/policy",
    "assistant/attempt",
    "deliverables/presented",
    "job/registered",
    "job/settled",
    "model/selection",
    "permission/preset",
    "request/context",
    "request/header",
    "sandbox/mode",
    "session-log-deepseek/delivery-accepted",
    "session/end-seed",
    "session/title",
    "session/title-llm-request",
    "step/end",
    "step/start",
    "subagent/catalog",
    "subagent/descriptor",
    "tool/ptc-dispatch-start",
    "turn/start",
    "workspace/changes",
];

fn str_of(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(|v| v.as_str()).map(str::to_string)
}

fn is_error(obj: &Map<String, Value>) -> bool {
    obj.get("isError").and_then(|v| v.as_bool()) == Some(true)
}

/// 工具输出文本：图片块以 `[图片]` 占位；含其它类型的块时保留原始内容。
fn tool_output(content: Option<&Value>) -> Option<Value> {
    let content = content?;
    let Some(items) = content.as_array() else {
        return Some(content.clone());
    };
    let mut parts: Vec<String> = Vec::new();
    for item in items {
        match item.get("type").and_then(|v| v.as_str()) {
            Some("text") => parts.extend(extract_text(item)),
            Some("image") => parts.push("[图片]".to_string()),
            _ => return Some(content.clone()),
        }
    }
    Some(Value::String(parts.join("\n")))
}

fn tool_call(ts: Option<DateTime<Utc>>, id: Option<String>, name: Option<String>, args: Option<&Value>) -> Step {
    Step {
        tool_call_id: id,
        tool_name: name,
        args: parse_arguments(args),
        ..text_step(ts, StepKind::ToolCall, None)
    }
}

fn tool_result(
    ts: Option<DateTime<Utc>>,
    id: Option<String>,
    name: Option<String>,
    content: Option<&Value>,
    is_error: bool,
) -> Step {
    Step {
        tool_call_id: id,
        tool_name: name,
        result: tool_output(content),
        is_error: Some(is_error),
        ..text_step(ts, StepKind::ToolResult, None)
    }
}

/// 映射单个 v4 事件；返回是否已处理。
pub(crate) fn absorb_event(
    raw_type: &str,
    obj: &Map<String, Value>,
    ts: Option<DateTime<Utc>>,
    meta: &mut Meta,
    steps: &mut Vec<Step>,
) -> bool {
    if raw_type == "session" {
        meta.cwd = str_of(obj, "cwd");
        meta.started_at = obj.get("createdAt").and_then(parse_timestamp);
        return true;
    }
    if BOOKKEEPING.contains(&raw_type) {
        return true;
    }
    let Some(data) = obj.get("data").and_then(|v| v.as_object()) else {
        return false;
    };
    let message = data.get("message").and_then(|v| v.as_object());

    match (raw_type, message) {
        ("user/message", _) => {
            // 仅 source.kind=user 是用户输入，其余为运行时注入的上下文
            let source = data.get("source").and_then(|s| s.get("kind")).and_then(|v| v.as_str());
            let kind = if matches!(source, None | Some("user")) {
                StepKind::User
            } else {
                StepKind::System
            };
            steps.push(text_step(ts, kind, data.get("content").and_then(extract_text)));
        }
        ("system/message", Some(msg)) => {
            steps.push(text_step(ts, StepKind::System, msg.get("content").and_then(extract_text)));
        }
        ("assistant/message", Some(msg)) => {
            if let Some(model) = msg.get("source").and_then(|s| s.get("model")).and_then(|v| v.as_str()) {
                meta.model = Some(model.to_string());
            }
            // tool-call 块由随后的 `tool/call` 事件表达，不重复生成
            for block in msg.get("content").and_then(|v| v.as_array()).into_iter().flatten() {
                let kind = match block.get("type").and_then(|v| v.as_str()) {
                    Some("reasoning") => StepKind::Reasoning,
                    Some("text") => StepKind::Assistant,
                    _ => continue,
                };
                let text = block.get("text").and_then(extract_text).filter(|t| !t.trim().is_empty());
                if text.is_some() {
                    steps.push(text_step(ts, kind, text));
                }
            }
        }
        ("tool/call", _) => {
            steps.push(tool_call(ts, str_of(data, "callId"), str_of(data, "name"), data.get("arguments")));
        }
        ("tool/result", Some(msg)) => {
            let id = str_of(msg, "toolCallId");
            let name = steps
                .iter()
                .rev()
                .find(|s| s.kind == StepKind::ToolCall && s.tool_call_id == id)
                .and_then(|s| s.tool_name.clone());
            steps.push(tool_result(ts, id, name, msg.get("content"), is_error(msg)));
        }
        ("tool/ptc-dispatch", _) => {
            // 脚本内的子工具调用：参数与结果在同一事件中
            let id = str_of(data, "subCallId");
            let name = str_of(data, "name");
            steps.push(tool_call(ts, id.clone(), name.clone(), data.get("arguments")));
            steps.push(tool_result(ts, id, name, data.get("content"), is_error(data)));
        }
        ("turn/end", _) => {
            let reason = data.get("reason");
            let text = match reason.and_then(|r| r.get("kind")).and_then(|v| v.as_str()) {
                Some("error") => {
                    let detail = reason
                        .and_then(|r| r.pointer("/error/message"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("未提供原因");
                    format!("本轮出错：{}", detail)
                }
                Some("aborted") => "本轮已中止".to_string(),
                _ => return true,
            };
            steps.push(text_step(ts, StepKind::System, Some(text)));
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tl_ir::model::{SessionRef, StepKind};

    use crate::parse::parse_session;

    #[test]
    fn v4_fixture_maps_steps_and_skips_bookkeeping() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/parse/sample.v4.jsonl");
        let run = parse_session(&SessionRef {
            id: "dsh:ws/s/session.v4.jsonl".to_string(),
            harness: "dsh".to_string(),
            source_path: path.to_string_lossy().into_owned(),
            started_at: None,
            ended_at: None,
            title: None,
        })
        .unwrap();

        let kinds: Vec<StepKind> = run.steps.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                StepKind::System,
                StepKind::User,
                StepKind::System,
                StepKind::Reasoning,
                StepKind::Assistant,
                StepKind::ToolCall,
                StepKind::ToolResult,
                StepKind::ToolCall,
                StepKind::ToolResult,
                StepKind::System,
                StepKind::Unknown,
            ]
        );
        assert_eq!(run.cwd.as_deref(), Some("C:\\Users\\alex\\DemoProject"));
        assert_eq!(run.model.as_deref(), Some("demo-model"));
        assert_eq!(run.started_at.unwrap().timestamp_millis(), 1797753600000);
        assert_eq!(run.steps[1].text.as_deref(), Some("读取 notes.md"));

        let (call, result) = (&run.steps[5], &run.steps[6]);
        assert_eq!(call.args.as_ref().unwrap()["file_path"], "notes.md");
        assert_eq!(call.tool_call_id, result.tool_call_id);
        assert_eq!(result.tool_name.as_deref(), Some("read"));
        assert_eq!(result.result.as_ref().unwrap(), "文件不存在");
        assert_eq!(result.is_error, Some(true));

        assert_eq!(run.steps[8].result.as_ref().unwrap(), "已截图\n[图片]");
        assert_eq!(run.steps[8].is_error, Some(false));
        assert_eq!(run.steps[9].text.as_deref(), Some("本轮出错：合成错误"));
        // 未登记事件仍保留原文
        assert_eq!(run.steps[10].raw_type.as_deref(), Some("future/event"));
        assert_eq!(run.steps[10].extensions["raw"]["data"]["foo"], 1);
    }
}
