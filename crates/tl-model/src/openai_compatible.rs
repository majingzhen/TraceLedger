use crate::SendError;
use serde_json::Value;

pub(crate) fn content(reply: &Value) -> Result<String, SendError> {
    let choice = &reply["choices"][0];
    if !choice["finish_reason"].is_null() && choice["finish_reason"] != "stop" {
        return Err(SendError::InvalidResponse);
    }
    choice["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or(SendError::InvalidResponse)
}
