//! Adapter 契约：发现、解析、归档与错误分类。

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{RunIR, SessionRef};

/// 归档会话：无法结构化解析时，仅保留文件清单并说明原因。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchivedSession {
    pub reason: String,
    pub files: Vec<ArchiveFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchiveFile {
    /// 相对会话根的路径（统一 `/` 分隔）。
    pub rel_path: String,
    pub size: u64,
    /// 读文件流式计算；不可读时为 `None`，原因见 `reason`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// 不可读原因（如权限不足）；可读时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 单个会话的解析产物。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParseOutput {
    Parsed(RunIR),
    Archived(ArchivedSession),
    Unsupported { reason: String },
}

/// Adapter 错误分类（Display 输出可读中文）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterError {
    NotFound,
    Unreadable { path: String, reason: String },
    Parse { message: String },
    Unsupported { reason: String },
}

impl fmt::Display for AdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdapterError::NotFound => write!(f, "未找到对应的会话或数据源目录"),
            AdapterError::Unreadable { path, reason } => {
                write!(f, "无法读取 {}：{}", path, reason)
            }
            AdapterError::Parse { message } => write!(f, "解析会话失败：{}", message),
            AdapterError::Unsupported { reason } => write!(f, "暂不支持该会话格式：{}", reason),
        }
    }
}

impl std::error::Error for AdapterError {}

/// 各 harness 的适配器契约。Adapter 不感知脱敏与打包。
pub trait HarnessAdapter: Send + Sync {
    /// 适配器唯一标识（如 `dsh`、`workbuddy`）。
    fn id(&self) -> &str;
    /// 适配器版本号。
    fn version(&self) -> &str;
    /// 默认候选数据根（只读探测用）。
    fn default_roots(&self) -> Vec<PathBuf>;
    /// 发现阶段只需读取目录或轻量索引，可定期检查本地日志更新。
    fn monitor_changes(&self) -> bool {
        false
    }
    /// 在指定根目录下发现会话。
    fn discover(&self, root: &Path) -> Result<Vec<SessionRef>, AdapterError>;
    /// 解析单个会话。
    fn parse(&self, session: &SessionRef) -> Result<ParseOutput, AdapterError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_are_readable_chinese() {
        assert!(AdapterError::NotFound.to_string().contains("未找到"));
        let unreadable = AdapterError::Unreadable {
            path: "C:/x".into(),
            reason: "权限不足".into(),
        };
        assert!(unreadable.to_string().contains("C:/x"));
        assert!(AdapterError::Parse { message: "第 3 行".into() }
            .to_string()
            .contains("第 3 行"));
        assert!(AdapterError::Unsupported { reason: "未知格式".into() }
            .to_string()
            .contains("未知格式"));
    }
}
