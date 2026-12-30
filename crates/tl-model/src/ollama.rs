use crate::{destination, loopback, Protocol, SendError};
use serde_json::Value;

pub fn local_checks(url: &str) -> Result<[String; 2], SendError> {
    let endpoint = destination(url, Protocol::Ollama)
        .filter(|u| loopback(u) && u.path() == "/api/chat" && u.as_str() == url)
        .ok_or(SendError::LocalUnverified)?;
    let root = endpoint.origin().ascii_serialization();
    Ok([format!("{root}/api/status"), format!("{root}/api/tags")])
}

pub(crate) fn local_model(tags: &Value, model: &str) -> bool {
    let normalized = model.strip_suffix(":latest").unwrap_or(model);
    let lower = normalized.to_ascii_lowercase();
    if lower.ends_with(":cloud") || lower.ends_with("-cloud") || lower.contains("ollama.com/") {
        return false;
    }
    let Some(models) = tags["models"].as_array() else {
        return false;
    };
    let mut matching = models.iter().filter(|item| {
        ["model", "name"].iter().any(|k| {
            item[*k]
                .as_str()
                .is_some_and(|v| v.strip_suffix(":latest").unwrap_or(v) == normalized)
        })
    });
    let Some(item) = matching.next() else {
        return false;
    };
    matching.next().is_none()
        && item["digest"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && item["size"].as_u64().is_some_and(|n| n > 0)
        && ["remote_model", "remote_host"]
            .iter()
            .all(|k| item[*k].is_null() || item[*k] == "")
}

pub(crate) fn content(reply: &Value) -> Result<String, SendError> {
    if reply["done"] != true || reply["done_reason"] == "length" {
        return Err(SendError::InvalidResponse);
    }
    reply["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or(SendError::InvalidResponse)
}
