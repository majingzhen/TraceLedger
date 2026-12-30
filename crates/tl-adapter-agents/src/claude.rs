use crate::transcript::{output, string, text, timestamp, Time, Transcript};
use serde_json::Value;
use tl_ir::StepKind;

fn message(t: &mut Transcript, ts: Time, role: &str, msg: &Value) {
    let kind = match role {
        "user" | "human" => StepKind::User,
        "assistant" => StepKind::Assistant,
        _ => return,
    };
    let content = &msg["content"];
    let Some(blocks) = content.as_array().filter(|a| !a.is_empty()) else {
        t.message(
            kind,
            ts,
            string(content)
                .or_else(|| string(&msg["text"]))
                .unwrap_or_default(),
        );
        return;
    };
    for block in blocks {
        match string(&block["type"]).unwrap_or_default() {
            "thinking" => t.message(StepKind::Reasoning, ts, &text(block)),
            "tool_use" | "server_tool_use" => t.call(
                ts,
                string(&block["id"]),
                string(&block["name"]).unwrap_or("tool"),
                block["input"].clone(),
            ),
            "tool_result" | "web_search_tool_result" | "code_execution_tool_result" => t.result(
                ts,
                string(&block["tool_use_id"]),
                output(&block["content"]),
                block["is_error"].as_bool(),
            ),
            "text" | "image" | "" => t.message(kind, ts, &text(block)),
            _ => {}
        }
    }
}

pub fn parse_row(
    t: &mut Transcript,
    row: &Value,
    desktop: bool,
    seen: &mut std::collections::HashSet<String>,
) {
    let event = [&row["event"], &row["payload"], &row["data"]]
        .into_iter()
        .find(|p| p["message"].is_object())
        .unwrap_or(row);
    if event["isMeta"] == true
        || event["isSidechain"] == true
        || string(&event["uuid"]).is_some_and(|uuid| !seen.insert(uuid.to_owned()))
    {
        return;
    }
    let msg = event
        .get("message")
        .filter(|v| v.is_object())
        .unwrap_or(event);
    t.metadata(row);
    t.metadata(event);
    t.metadata(msg);
    let source = string(&event["entrypoint"])
        .or_else(|| string(&event["client"]))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if desktop || source.contains("desktop") || source == "claude-ai" {
        t.client("桌面端");
    } else if !t.run.extensions.contains_key("client") {
        t.client(if source.contains("vscode") {
            "VS Code"
        } else {
            "CLI"
        });
    }
    let ts = timestamp(&event["timestamp"])
        .or_else(|| timestamp(&row["timestamp"]))
        .or_else(|| timestamp(&row["_audit_timestamp"]));
    if let Some(role) = string(&msg["role"]).or_else(|| string(&event["type"])) {
        message(t, ts, role, msg);
    }
}

pub fn parse_export(t: &mut Transcript, chat: &Value) {
    t.client("Claude 导出");
    t.run.started_at = timestamp(&chat["created_at"]);
    t.run.ended_at = timestamp(&chat["updated_at"]);
    for msg in chat["chat_messages"].as_array().into_iter().flatten() {
        t.metadata(msg);
        if let Some(role) = string(&msg["sender"]) {
            message(t, timestamp(&msg["created_at"]), role, msg);
        }
    }
}
