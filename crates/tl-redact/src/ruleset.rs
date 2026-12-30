//! 规则集模型与内置规则集加载（`ruleset.default.yaml` 编译期编入）。

use serde::{Deserialize, Serialize};

use tl_ir::Profile;

use crate::span::{CategoryId, PlaceholderType};
use crate::validate::{precheck_ruleset_value, validate_ruleset, ConfigError};

/// 内置规则集（`include_str!`）。
pub const DEFAULT_RULESET_YAML: &str = include_str!("../rules/ruleset.default.yaml");

/// 档位策略矩阵（来自 YAML `profiles` 字段，不硬编码）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilesConfig {
    pub annotation: ProfileToggles,
    pub internal: ProfileToggles,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileToggles {
    pub business: bool,
    pub custom: bool,
}

impl ProfilesConfig {
    pub fn for_profile(&self, profile: Profile) -> &ProfileToggles {
        match profile {
            Profile::Annotation => &self.annotation,
            Profile::Internal => &self.internal,
        }
    }
}

/// 类别只读说明（供界面展示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub description: String,
    pub examples: Vec<String>,
}

/// 单条规则定义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub id: String,
    pub category: CategoryId,
    pub enabled: bool,
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    pub placeholder_type: PlaceholderType,
    pub description: String,
}

/// 版本化规则集。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSet {
    pub ruleset_version: String,
    pub profiles: ProfilesConfig,
    pub categories: Vec<Category>,
    pub rules: Vec<Rule>,
}

impl RuleSet {
    /// 加载内置规则集并立即校验；失败返回明确错误。
    pub fn builtin() -> Result<RuleSet, ConfigError> {
        Self::from_yaml(DEFAULT_RULESET_YAML)
    }

    /// 从 YAML 文本加载：枚举字符串预检 → 反序列化 → 校验。
    pub fn from_yaml(yaml: &str) -> Result<RuleSet, ConfigError> {
        let value: serde_yaml::Value = serde_yaml::from_str(yaml)
            .map_err(|e| ConfigError::Parse(format!("规则集 YAML 解析失败：{}", e)))?;
        let pre = precheck_ruleset_value(&value);
        if !pre.is_empty() {
            return Err(ConfigError::Invalid(pre));
        }
        let ruleset: RuleSet = serde_yaml::from_value(value)
            .map_err(|e| ConfigError::Parse(format!("规则集结构不合法：{}", e)))?;
        let issues = validate_ruleset(&ruleset);
        if !issues.is_empty() {
            return Err(ConfigError::Invalid(issues));
        }
        Ok(ruleset)
    }

    pub fn rule(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ruleset_is_valid_with_expected_ids_and_profile_matrix() {
        let ruleset = RuleSet::builtin().expect("默认规则集应加载并校验通过");
        assert_eq!(ruleset.ruleset_version, "1.3.0");

        let ids: Vec<&str> = ruleset.rules.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "pii.phone_cn",
                "pii.email",
                "pii.id_card_cn",
                "pii.bank_card",
                "cred.sk_key",
                "cred.aws_akia",
                "cred.bearer",
                "cred.pem_private_key",
                "cred.env_assignment",
                "path.home_dir",
                "net.public_ipv4",
                "net.private_ipv4",
                "net.url_sensitive_parts",
            ],
            "默认规则集 id 集合应与 T1-01 约定一致"
        );

        // 六个类别齐全且 business / custom 无内置规则
        let categories: Vec<CategoryId> = ruleset.categories.iter().map(|c| c.id).collect();
        assert_eq!(categories, CategoryId::ALL.to_vec());
        assert!(ruleset.rules.iter().all(|r| !matches!(
            r.category,
            CategoryId::Business | CategoryId::Custom
        )));

        // 占位符映射
        let placeholder = |id: &str| ruleset.rule(id).map(|r| r.placeholder_type);
        assert_eq!(placeholder("pii.phone_cn"), Some(PlaceholderType::Phone));
        assert_eq!(placeholder("pii.email"), Some(PlaceholderType::Email));
        assert_eq!(placeholder("pii.id_card_cn"), Some(PlaceholderType::Id));
        assert_eq!(placeholder("pii.bank_card"), Some(PlaceholderType::Bank));
        assert_eq!(placeholder("cred.sk_key"), Some(PlaceholderType::Secret));
        assert_eq!(placeholder("cred.aws_akia"), Some(PlaceholderType::Secret));
        assert_eq!(placeholder("cred.bearer"), Some(PlaceholderType::Secret));
        assert_eq!(
            placeholder("cred.pem_private_key"),
            Some(PlaceholderType::Secret)
        );
        assert_eq!(
            placeholder("cred.env_assignment"),
            Some(PlaceholderType::Secret)
        );
        assert_eq!(placeholder("path.home_dir"), Some(PlaceholderType::UserHome));
        assert_eq!(placeholder("net.public_ipv4"), Some(PlaceholderType::Ip));
        assert_eq!(placeholder("net.private_ipv4"), Some(PlaceholderType::Ip));
        assert_eq!(
            placeholder("net.url_sensitive_parts"),
            Some(PlaceholderType::None)
        );

        // 档位矩阵来自 YAML 的 profiles 字段
        assert!(ruleset.profiles.annotation.business);
        assert!(ruleset.profiles.annotation.custom);
        assert!(!ruleset.profiles.internal.business);
        assert!(!ruleset.profiles.internal.custom);
        assert_eq!(
            ruleset.rule("net.private_ipv4").unwrap().profiles,
            vec![Profile::Annotation],
            "私网 IPv4 仅 annotation 启用"
        );
        assert_eq!(
            ruleset.rule("net.public_ipv4").unwrap().profiles,
            vec![Profile::Annotation, Profile::Internal],
            "公网 IPv4 两档均启用"
        );
        assert_eq!(
            ruleset.rule("net.url_sensitive_parts").unwrap().profiles,
            vec![Profile::Annotation, Profile::Internal],
            "URL 剥离两档均启用"
        );
    }
}
