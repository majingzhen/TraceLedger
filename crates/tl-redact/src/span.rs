//! Span 模型：类别、占位符类型与原始命中区间。

use serde::{Deserialize, Serialize};

/// 六类脱敏类别。声明顺序即报告排序顺序：pii→credential→path_identity→network→business→custom。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CategoryId {
    Pii,
    Credential,
    PathIdentity,
    Network,
    Business,
    Custom,
}

impl CategoryId {
    pub const ALL: [CategoryId; 6] = [
        CategoryId::Pii,
        CategoryId::Credential,
        CategoryId::PathIdentity,
        CategoryId::Network,
        CategoryId::Business,
        CategoryId::Custom,
    ];

    /// 报告 / 展示排序顺序（pii→credential→path_identity→network→business→custom）。
    pub fn sort_order(self) -> u8 {
        self as u8
    }

    /// 重叠优先级：数字小者优先。
    pub fn priority(self) -> u8 {
        match self {
            CategoryId::Credential => 0,
            CategoryId::PathIdentity => 1,
            CategoryId::Pii => 2,
            CategoryId::Network => 3,
            CategoryId::Business => 4,
            CategoryId::Custom => 5,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CategoryId::Pii => "pii",
            CategoryId::Credential => "credential",
            CategoryId::PathIdentity => "path_identity",
            CategoryId::Network => "network",
            CategoryId::Business => "business",
            CategoryId::Custom => "custom",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == s)
    }
}

/// 占位符类型。序列化值即规则 YAML 中的 `placeholder_type` 取值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PlaceholderType {
    Phone,
    Email,
    Id,
    Bank,
    Secret,
    Ip,
    #[serde(rename = "USER_HOME")]
    UserHome,
    Client,
    Emp,
    Biz,
    Custom,
    None,
}

impl PlaceholderType {
    pub const VALID: [PlaceholderType; 12] = [
        PlaceholderType::Phone,
        PlaceholderType::Email,
        PlaceholderType::Id,
        PlaceholderType::Bank,
        PlaceholderType::Secret,
        PlaceholderType::Ip,
        PlaceholderType::UserHome,
        PlaceholderType::Client,
        PlaceholderType::Emp,
        PlaceholderType::Biz,
        PlaceholderType::Custom,
        PlaceholderType::None,
    ];

    /// 占位符前缀（不含 `[`）。
    pub fn token(self) -> &'static str {
        match self {
            PlaceholderType::Phone => "PHONE",
            PlaceholderType::Email => "EMAIL",
            PlaceholderType::Id => "ID",
            PlaceholderType::Bank => "BANK",
            PlaceholderType::Secret => "SECRET",
            PlaceholderType::Ip => "IP",
            PlaceholderType::UserHome => "USER_HOME",
            PlaceholderType::Client => "CLIENT",
            PlaceholderType::Emp => "EMP",
            PlaceholderType::Biz => "BIZ",
            PlaceholderType::Custom => "CUSTOM",
            PlaceholderType::None => "NONE",
        }
    }

    pub fn from_token(s: &str) -> Option<Self> {
        Self::VALID.iter().copied().find(|p| p.token() == s)
    }

    /// `[USER_HOME]` 与纯剥离（NONE）不带序号。
    pub fn numbered(self) -> bool {
        !matches!(self, PlaceholderType::None | PlaceholderType::UserHome)
    }
}

impl std::fmt::Display for PlaceholderType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.token())
    }
}

/// 检测器输出的原始命中区间（字节下标，UTF-8 边界）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSpan {
    pub start: usize,
    pub end: usize,
    pub category: CategoryId,
    pub rule_id: String,
    pub placeholder_type: PlaceholderType,
    /// 固定等于 `category.priority()`。
    pub priority: u8,
}

impl RawSpan {
    pub fn new(
        start: usize,
        end: usize,
        category: CategoryId,
        rule_id: impl Into<String>,
        placeholder_type: PlaceholderType,
    ) -> Self {
        Self {
            start,
            end,
            category,
            rule_id: rule_id.into(),
            placeholder_type,
            priority: category.priority(),
        }
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}
