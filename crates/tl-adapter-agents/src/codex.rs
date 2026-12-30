use crate::transcript::{output, string, text, timestamp, Time, Transcript};
use serde_json::{json, Value};
use tl_ir::StepKind;

fn user_text(body: &str) -> &str {
    let mut body = body.trim();
    for (tag, end) in [
        ("# AGENTS.md instructions", "</INSTRUCTIONS>"),
        ("<environment_context>", "</environment_context>"),
        ("<turn_aborted>", "</turn_aborted>"),
    ] {
        if body.starts_with(tag) {
            body = body.split_once(end).map_or("", |(_, rest)| rest.trim());
        }
    }
    if body.starts_with("# Files mentioned by the user") {
        if let Some((_, request)) = body.split_once("## My request:") {
            return request.trim();
        }
    }
    body
}

fn client(p: &Value) -> &'static str {
    let origin = string(&p["originator"]).unwrap_or_default().to_lowercase();
    match string(&p["source"]).unwrap_or_default() {
        "desktop" | "app" => "桌面端",
        _ if origin.contains("desktop") => "桌面端",
        "vscode" => "VS Code",
        "exec" | "cli" => "CLI",
        _ if origin.contains("cli") || origin == "codex_exec" => "CLI",
        _ => "Codex",
    }
}

#[derive(Default)]
pub struct Events {
    // Older logs only have event_msg. Newer recorders mirror response_item in these events.
    fallback: Vec<(Time, Value)>,
    has_user: bool,
    has_assistant: bool,
    has_summary: bool,
}

fn arguments(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| value.clone())
}

impl Events {
    pub fn push(&mut self, t: &mut Transcript, row: &Value) {
        let p = &row["payload"];
        let ts = timestamp(&row["timestamp"]);
        match string(&row["type"]).unwrap_or_default() {
            "session_meta" => {
                t.metadata(p);
                t.client(client(p));
                t.run.started_at = timestamp(&p["timestamp"]).or(ts);
            }
            "turn_context" => t.metadata(p),
            "response_item" => self.response(t, ts, p),
            "event_msg" => {
                let item = if p["type"] == "item_completed" {
                    &p["item"]
                } else {
                    p
                };
                match string(&item["type"]).unwrap_or_default() {
                    "user_message" | "UserMessage" if !self.has_user => {
                        self.fallback.push((ts, item.clone()))
                    }
                    "agent_message" | "AgentMessage" if !self.has_assistant => {
                        self.fallback.push((ts, item.clone()))
                    }
                    "agent_reasoning" | "Reasoning" if !self.has_summary => {
                        self.fallback.push((ts, item.clone()))
                    }
                    "exec_command_end" | "CommandExecution" | "McpToolCall" | "FileChange"
                    | "ImageView" => {
                        completed_tool(t, ts, item);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn response(&mut self, t: &mut Transcript, ts: Time, p: &Value) {
        let id = string(&p["call_id"]).or_else(|| string(&p["id"]));
        let kind = string(&p["type"]).unwrap_or_default();
        match kind {
            "message" => {
                let body = text(&p["content"]);
                match string(&p["role"]) {
                    Some("user") => {
                        let request = user_text(&body);
                        self.has_user |= !request.is_empty();
                        t.message(StepKind::User, ts, request);
                    }
                    Some("assistant") => {
                        self.has_assistant |= !body.is_empty();
                        t.message(StepKind::Assistant, ts, &body);
                    }
                    _ => {}
                }
            }
            "reasoning" => {
                let summary = text(&p["summary"]);
                let body = if summary.is_empty() {
                    text(&p["content"])
                } else {
                    summary
                };
                self.has_summary |= !body.is_empty();
                t.message(StepKind::Reasoning, ts, &body);
            }
            "function_call" | "custom_tool_call" | "local_shell_call" | "web_search_call" => {
                let name = string(&p["name"]).unwrap_or(kind);
                let name = match string(&p["namespace"]) {
                    Some(ns) => format!("{}.{}", ns.trim_end_matches('.'), name),
                    None => name.to_owned(),
                };
                let args = p
                    .get("arguments")
                    .map(arguments)
                    .unwrap_or_else(|| p.get("input").unwrap_or(&p["action"]).clone());
                t.call(ts, id, &name, args);
                if kind == "web_search_call" && p["status"] == "completed" {
                    t.result(ts, id, json!({"status":"completed"}), Some(false));
                }
            }
            "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
                let result = output(&p["output"]);
                let failed = p["is_error"].as_bool().or_else(|| {
                    let line = result.as_str()?.lines().find(|l| {
                        l.starts_with("Exit code: ") || l.starts_with("Process exited with code ")
                    })?;
                    Some(line.split_whitespace().last()?.parse::<i32>().ok()? != 0)
                });
                t.result(ts, id, result, failed);
            }
            _ => {}
        }
    }

    pub fn finish(self, t: &mut Transcript) {
        let original_count = t.run.steps.len();
        let mut variants = std::collections::HashMap::new();
        for (ts, item) in self.fallback {
            let kind = string(&item["type"]).unwrap_or_default();
            let role = match kind {
                "user_message" | "UserMessage" if !self.has_user => StepKind::User,
                "agent_message" | "AgentMessage" if !self.has_assistant => StepKind::Assistant,
                "agent_reasoning" | "Reasoning" if !self.has_summary => StepKind::Reasoning,
                _ => continue,
            };
            // Some versions mirror the same turn in both legacy and item_completed events.
            if variants.entry(role).or_insert_with(|| kind.to_owned()) != kind {
                continue;
            }
            let body = text(
                item.get("content")
                    .or_else(|| item.get("message"))
                    .or_else(|| item.get("text"))
                    .unwrap_or(&item["summary_text"]),
            );
            let visible = if role == StepKind::User {
                user_text(&body)
            } else {
                &body
            };
            t.message(role, ts, visible);
        }
        if t.run.steps.len() != original_count {
            t.run.steps.sort_by_key(|s| s.ts);
            for (index, step) in t.run.steps.iter_mut().enumerate() {
                step.index = index as u32;
            }
        }
    }
}

// Desktop can wrap several commands in one function call. Keep each nested execution,
// but skip the completion event when it mirrors a response_item with the same call id.
fn completed_tool(t: &mut Transcript, ts: Time, item: &Value) {
    let id = string(&item["call_id"]).or_else(|| string(&item["id"]));
    if id.is_some_and(|key| t.has_call(key)) {
        return;
    }
    let (name, args, result) = match string(&item["type"]) {
        Some("McpToolCall") => (
            string(&item["tool"]).unwrap_or("mcp"),
            arguments(&item["arguments"]),
            output(&item["result"]),
        ),
        Some("FileChange") => (
            "apply_patch",
            item["changes"].clone(),
            json!({"stdout":item["stdout"], "stderr":item["stderr"]}),
        ),
        Some("ImageView") => ("view_image", json!({"path":item["path"]}), json!("[图片]")),
        _ => (
            "exec_command",
            json!({"command":item["command"], "cwd":item["cwd"]}),
            output(&item["aggregated_output"]),
        ),
    };
    let failed =
        item["status"] == "failed" || item["exit_code"].as_i64().is_some_and(|code| code != 0);
    let duration = &item["duration"];
    let start = duration["secs"].as_i64().and_then(|secs| {
        let nanos = duration["nanos"]
            .as_u64()
            .unwrap_or_default()
            .try_into()
            .ok()?;
        ts?.checked_sub_signed(chrono::TimeDelta::new(secs, nanos)?)
    });
    t.call(start.or(ts), id, name, args);
    t.result(ts, id, result, Some(failed));
}
