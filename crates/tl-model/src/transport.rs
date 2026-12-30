//! 唯一模型 HTTP 边界。固定目标、单次提交，不跟随重定向、不带系统代理。
use crate::{destination, ollama, openai_compatible, Protocol, SendError, Sender};
use reqwest::{
    blocking::{Client, RequestBuilder},
    header::CONTENT_TYPE,
    redirect, retry,
};
use serde_json::Value;
use std::{io::Read, time::Duration};

const MAX_BYTES: u64 = 1024 * 1024;

pub struct HttpSender {
    timeout: Duration,
}
impl Default for HttpSender {
    fn default() -> Self {
        Self::new(Duration::from_secs(90))
    }
}
impl HttpSender {
    // 延迟创建 blocking client，避免在桌面应用的异步运行时中初始化。
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
    /// Harbor 在无网络运行器内生成完整对话。只向本次获准的 Chat 端点转送一次。
    pub fn evaluation_chat(
        &self,
        url: &str,
        model: &str,
        body: &str,
        key: &str,
    ) -> Result<Value, SendError> {
        let endpoint = destination(url, Protocol::Openai)
            .filter(|u| u.as_str() == url)
            .ok_or(SendError::Unavailable)?;
        let request: Value = serde_json::from_str(body).map_err(|_| SendError::Rejected)?;
        if body.len() > MAX_BYTES as usize
            || request["model"] != model
            || !request["messages"].is_array()
            || request["stream"] == true
            || body.contains(key)
        {
            return Err(SendError::Rejected);
        }
        let response = execute(
            self.client()?
                .post(endpoint)
                .bearer_auth(key)
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_owned()),
        )?;
        if response["model"] != model || response.to_string().contains(key) {
            return Err(SendError::InvalidResponse);
        }
        openai_compatible::content(&response)?;
        Ok(response)
    }
    fn client(&self) -> Result<Client, SendError> {
        Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .connect_timeout(Duration::from_secs(8))
            .timeout(self.timeout)
            .build()
            .map_err(|_| SendError::Unavailable)
    }
}
fn execute(request: RequestBuilder) -> Result<Value, SendError> {
    let response = request.send().map_err(|error| {
        if error.is_connect() || error.is_builder() {
            SendError::Unavailable
        } else {
            SendError::Unknown
        }
    })?;
    if !response.status().is_success() {
        return Err(SendError::Rejected);
    }
    if response.content_length().is_some_and(|n| n > MAX_BYTES) {
        return Err(SendError::InvalidResponse);
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SendError::Unknown)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(SendError::InvalidResponse);
    }
    serde_json::from_slice(&bytes).map_err(|_| SendError::InvalidResponse)
}
impl Sender for HttpSender {
    fn send(
        &self,
        protocol: Protocol,
        url: &str,
        body: &str,
        key: Option<&str>,
    ) -> Result<String, SendError> {
        let endpoint = destination(url, protocol)
            .filter(|u| u.as_str() == url)
            .ok_or(SendError::Unavailable)?;
        let mut request = self
            .client()?
            .post(endpoint)
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_owned());
        if let Some(key) = key {
            request = request.bearer_auth(key)
        }
        let reply = execute(request)?;
        match protocol {
            Protocol::Openai => openai_compatible::content(&reply),
            Protocol::Ollama => ollama::content(&reply),
        }
    }
    fn verify_local(&self, url: &str, model: &str) -> Result<(), SendError> {
        let [status, tags] = ollama::local_checks(url)?;
        let client = self.client()?;
        let get = |url: String| {
            execute(
                client
                    .get(url)
                    .timeout(self.timeout.min(Duration::from_secs(5))),
            )
        };
        if get(status)?["cloud"]["disabled"] != true || !ollama::local_model(&get(tags)?, model) {
            return Err(SendError::LocalUnverified);
        }
        Ok(())
    }
}
