//! 模型协议及单次授权。模型服务 URL 先规范化再展示和使用。
use serde::{Deserialize, Serialize};
use url::{Host, Url};
pub mod consent;
pub mod ollama;
mod openai_compatible;
pub mod transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    Unavailable,
    Unknown,
    Rejected,
    InvalidResponse,
    LocalUnverified,
}

pub trait Sender: Send + Sync {
    fn send(
        &self,
        protocol: Protocol,
        destination: &str,
        body: &str,
        key: Option<&str>,
    ) -> Result<String, SendError>;
    fn verify_local(&self, _destination: &str, _model: &str) -> Result<(), SendError> {
        Err(SendError::LocalUnverified)
    }
}

pub fn chat_body(model: &str, prompt: &str, segment_id: &str, text: &str) -> String {
    chat_message(
        model,
        prompt,
        serde_json::json!({"segment_id":segment_id,"text":text}),
    )
}

pub fn chat_message(model: &str, prompt: &str, data: serde_json::Value) -> String {
    let content = data.to_string();
    serde_json::json!({"model":model,"stream":false,"messages":[
        {"role":"system","content":prompt}, {"role":"user","content":content}
    ]})
    .to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Openai,
    Ollama,
}

pub fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    }
}

/// 仅允许明确的回环地址使用 HTTP。localhost 统一固定到 IPv4 回环，预览展示实际接收方。
pub fn destination(base: &str, protocol: Protocol) -> Option<Url> {
    if base.contains(['\\', '@', '?', '#']) || base.chars().any(char::is_whitespace) {
        return None;
    }
    let mut url = Url::parse(base).ok()?;
    if url.host_str() == Some("localhost") {
        url.set_host(Some("127.0.0.1")).ok()?;
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || !(url.scheme() == "https" || url.scheme() == "http" && loopback(&url))
    {
        return None;
    }
    let path = url.path().trim_end_matches('/');
    let suffix = match protocol {
        Protocol::Openai => "/chat/completions",
        Protocol::Ollama => "/api/chat",
    };
    let path = if path.ends_with(suffix) {
        path.to_owned()
    } else if protocol == Protocol::Ollama && path.ends_with("/api") {
        format!("{path}/chat")
    } else {
        format!("{path}{suffix}")
    };
    url.set_path(&path);
    Some(url)
}
