//! 规则集 / 词表校验：统一错误结构与校验码。

use std::fmt;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_yaml::Value as Yaml;

use crate::lexicon::{EntryType, Lexicon, Label};
use crate::ruleset::RuleSet;
use crate::span::{CategoryId, PlaceholderType};

/// 单条校验问题。错误码：
/// `invalid_regex` / `empty_content` / `duplicate_entry` / `unknown_label` / `unknown_type` /
/// `duplicate_rule_id` / `unknown_category` / `unknown_placeholder_type` / `placeholder_mismatch` /
/// `missing_pattern` / `unknown_profile` / `empty_version` / `empty_rule_id`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub index: Option<usize>,
    pub field: String,
    pub code: String,
    pub message: String,
}

fn issue(kind: &str, index: Option<usize>, field: &str, code: &str, detail: &str) -> ValidationIssue {
    let message = match index {
        Some(i) => format!("第 {} 条{}：{}", i + 1, kind, detail),
        None => format!("{}：{}", kind, detail),
    };
    ValidationIssue {
        index,
        field: field.to_string(),
        code: code.to_string(),
        message,
    }
}

/// 规则集 / 词表加载、校验、保存的统一错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// YAML 本身无法解析或结构不符合预期。
    Parse(String),
    /// 校验失败（逐条问题）。
    Invalid(Vec<ValidationIssue>),
    /// 本地文件读写失败。
    Io(String),
}

impl ConfigError {
    pub fn issues(&self) -> Option<&[ValidationIssue]> {
        match self {
            ConfigError::Invalid(list) => Some(list),
            _ => None,
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Parse(msg) => write!(f, "{}", msg),
            ConfigError::Invalid(list) => {
                let msgs: Vec<&str> = list.iter().map(|i| i.message.as_str()).collect();
                write!(f, "{}", msgs.join("；"))
            }
            ConfigError::Io(msg) => write!(f, "读写失败：{}", msg),
        }
    }
}

impl std::error::Error for ConfigError {}

fn allowed_placeholders(category: CategoryId) -> &'static [PlaceholderType] {
    match category {
        CategoryId::Pii => &[
            PlaceholderType::Phone,
            PlaceholderType::Email,
            PlaceholderType::Id,
            PlaceholderType::Bank,
        ],
        CategoryId::Credential => &[PlaceholderType::Secret],
        CategoryId::PathIdentity => &[PlaceholderType::UserHome],
        CategoryId::Network => &[PlaceholderType::Ip, PlaceholderType::None],
        CategoryId::Business => &[
            PlaceholderType::Client,
            PlaceholderType::Emp,
            PlaceholderType::Biz,
        ],
        CategoryId::Custom => &[PlaceholderType::Custom],
    }
}

/// 规则集校验：重复 id、非法正则、缺少 pattern、占位符与类别不匹配、类别未声明。
pub fn validate_ruleset(ruleset: &RuleSet) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    if ruleset.ruleset_version.trim().is_empty() {
        issues.push(issue(
            "规则集",
            None,
            "ruleset_version",
            "empty_version",
            "ruleset_version 不能为空",
        ));
    }
    let declared: Vec<CategoryId> = ruleset.categories.iter().map(|c| c.id).collect();
    for (i, rule) in ruleset.rules.iter().enumerate() {
        let kind = "规则";
        if rule.id.trim().is_empty() {
            issues.push(issue(kind, Some(i), "id", "empty_rule_id", "规则 id 不能为空"));
        }
        if let Some(first) = ruleset.rules[..i].iter().position(|r| r.id == rule.id) {
            if !rule.id.trim().is_empty() {
                issues.push(issue(
                    kind,
                    Some(i),
                    "id",
                    "duplicate_rule_id",
                    &format!("规则 id 重复：{}（首次出现在第 {} 条）", rule.id, first + 1),
                ));
            }
        }
        if !declared.contains(&rule.category) {
            issues.push(issue(
                kind,
                Some(i),
                "category",
                "unknown_category",
                &format!(
                    "规则 {} 的类别 {} 未在 categories 中声明",
                    rule.id,
                    rule.category.as_str()
                ),
            ));
        }
        if rule.profiles.is_empty() {
            issues.push(issue(
                kind,
                Some(i),
                "profiles",
                "unknown_profile",
                &format!("规则 {} 的 profiles 不能为空", rule.id),
            ));
        }
        match &rule.pattern {
            Some(pattern) => {
                if let Err(err) = Regex::new(pattern) {
                    issues.push(issue(
                        kind,
                        Some(i),
                        "pattern",
                        "invalid_regex",
                        &format!("规则 {} 的 pattern 不是合法正则：{}", rule.id, err),
                    ));
                }
            }
            None => {
                if !matches!(rule.category, CategoryId::Business) {
                    issues.push(issue(
                        kind,
                        Some(i),
                        "pattern",
                        "missing_pattern",
                        &format!("规则 {} 缺少 pattern", rule.id),
                    ));
                }
            }
        }
        if !allowed_placeholders(rule.category).contains(&rule.placeholder_type) {
            issues.push(issue(
                kind,
                Some(i),
                "placeholder_type",
                "placeholder_mismatch",
                &format!(
                    "规则 {} 的 placeholder_type {} 与类别 {} 不匹配",
                    rule.id,
                    rule.placeholder_type.token(),
                    rule.category.as_str()
                ),
            ));
        }
    }
    issues
}

/// 词表校验：空内容、非法正则、重复 `(type, content)`。
pub fn validate_lexicon(lexicon: &Lexicon) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let kind = "词表条目";
    for (i, entry) in lexicon.entries.iter().enumerate() {
        if entry.content.trim().is_empty() {
            issues.push(issue(
                kind,
                Some(i),
                "content",
                "empty_content",
                "内容不能为空",
            ));
        }
        if entry.entry_type == EntryType::Regex && !entry.content.trim().is_empty() {
            if let Err(err) = Regex::new(&entry.content) {
                issues.push(issue(
                    kind,
                    Some(i),
                    "content",
                    "invalid_regex",
                    &format!("正则无法编译（不支持 lookaround / 反向引用）：{}", err),
                ));
            }
        }
        if let Some(first) = lexicon.entries[..i]
            .iter()
            .position(|e| e.entry_type == entry.entry_type && e.content == entry.content)
        {
            issues.push(issue(
                kind,
                Some(i),
                "content",
                "duplicate_entry",
                &format!(
                    "与第 {} 条重复（type={}，content={}）",
                    first + 1,
                    entry.entry_type.as_str(),
                    entry.content
                ),
            ));
        }
    }
    issues
}

/// 反序列化前检查规则集 YAML 中的枚举字符串，未知值定位到条目 index。
pub fn precheck_ruleset_value(value: &Yaml) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let kind = "规则";
    if let Some(categories) = value.get("categories").and_then(|v| v.as_sequence()) {
        for (i, cat) in categories.iter().enumerate() {
            match cat.get("id").and_then(|v| v.as_str()) {
                Some(s) if CategoryId::from_id(s).is_some() => {}
                Some(s) => issues.push(issue(
                    "规则类别",
                    Some(i),
                    "id",
                    "unknown_category",
                    &format!("未知类别 {}", s),
                )),
                None => issues.push(issue(
                    "规则类别",
                    Some(i),
                    "id",
                    "unknown_category",
                    "缺少字符串类型的 id",
                )),
            }
        }
    }
    if let Some(rules) = value.get("rules").and_then(|v| v.as_sequence()) {
        for (i, rule) in rules.iter().enumerate() {
            let rule_id = rule
                .get("id")
                .and_then(|v| v.as_str())
                .map(|s| format!("（{}）", s))
                .unwrap_or_default();
            match rule.get("category").and_then(|v| v.as_str()) {
                Some(s) if CategoryId::from_id(s).is_some() => {}
                Some(s) => issues.push(issue(
                    kind,
                    Some(i),
                    "category",
                    "unknown_category",
                    &format!("规则{} 的类别 {} 未知", rule_id, s),
                )),
                None => issues.push(issue(
                    kind,
                    Some(i),
                    "category",
                    "unknown_category",
                    &format!("规则{} 缺少字符串类型的 category", rule_id),
                )),
            }
            match rule.get("placeholder_type").and_then(|v| v.as_str()) {
                Some(s) if PlaceholderType::from_token(s).is_some() => {}
                Some(s) => issues.push(issue(
                    kind,
                    Some(i),
                    "placeholder_type",
                    "unknown_placeholder_type",
                    &format!("规则{} 的 placeholder_type {} 未知", rule_id, s),
                )),
                None => issues.push(issue(
                    kind,
                    Some(i),
                    "placeholder_type",
                    "unknown_placeholder_type",
                    &format!("规则{} 缺少字符串类型的 placeholder_type", rule_id),
                )),
            }
            if let Some(profiles) = rule.get("profiles").and_then(|v| v.as_sequence()) {
                for p in profiles {
                    if !matches!(p.as_str(), Some("annotation") | Some("internal")) {
                        issues.push(issue(
                            kind,
                            Some(i),
                            "profiles",
                            "unknown_profile",
                            &format!("规则{} 的 profiles 含未知档位", rule_id),
                        ));
                        break;
                    }
                }
            }
        }
    }
    issues
}

/// 反序列化前检查词表 YAML 中的 label / type 字符串。
pub fn precheck_lexicon_value(value: &Yaml) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let kind = "词表条目";
    if let Some(entries) = value.get("entries").and_then(|v| v.as_sequence()) {
        for (i, entry) in entries.iter().enumerate() {
            match entry.get("type").and_then(|v| v.as_str()) {
                Some(s) if EntryType::from_str_opt(s).is_some() => {}
                Some(s) => issues.push(issue(
                    kind,
                    Some(i),
                    "type",
                    "unknown_type",
                    &format!("未知类型 {}（仅支持 exact / regex）", s),
                )),
                None => issues.push(issue(
                    kind,
                    Some(i),
                    "type",
                    "unknown_type",
                    "缺少字符串类型的 type",
                )),
            }
            match entry.get("label").and_then(|v| v.as_str()) {
                Some(s) if Label::from_str_opt(s).is_some() => {}
                Some(s) => issues.push(issue(
                    kind,
                    Some(i),
                    "label",
                    "unknown_label",
                    &format!("未知标签 {}（仅支持 CLIENT / PROJECT / EMP_ID / INTERNAL）", s),
                )),
                None => issues.push(issue(
                    kind,
                    Some(i),
                    "label",
                    "unknown_label",
                    "缺少字符串类型的 label",
                )),
            }
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::{Lexicon, LexiconEntry};

    #[test]
    fn empty_and_duplicate_and_invalid_regex_lexicon_issue_codes() {
        let lx = Lexicon {
            entries: vec![
                LexiconEntry {
                    entry_type: EntryType::Exact,
                    content: "星海银行".into(),
                    label: Label::Client,
                    enabled: true,
                },
                LexiconEntry {
                    entry_type: EntryType::Exact,
                    content: "星海银行".into(),
                    label: Label::Project,
                    enabled: true,
                },
                LexiconEntry {
                    entry_type: EntryType::Regex,
                    content: "(?<=a)b".into(),
                    label: Label::Project,
                    enabled: true,
                },
                LexiconEntry {
                    entry_type: EntryType::Exact,
                    content: "   ".into(),
                    label: Label::Internal,
                    enabled: true,
                },
            ],
        };
        let issues = validate_lexicon(&lx);
        let find = |code: &str| issues.iter().find(|i| i.code == code).cloned();
        let dup = find("duplicate_entry").expect("应报重复条目");
        assert_eq!(dup.index, Some(1));
        assert!(dup.message.contains("第 2 条"));
        let bad_regex = find("invalid_regex").expect("应报非法正则");
        assert_eq!(bad_regex.index, Some(2));
        assert!(bad_regex.message.contains("第 3 条"));
        let empty = find("empty_content").expect("应报空内容");
        assert_eq!(empty.index, Some(3));
    }

    #[test]
    fn ruleset_duplicate_id_and_bad_pattern_locate_index() {
        let mut rs = crate::ruleset::RuleSet::builtin().unwrap();
        rs.rules.push(crate::ruleset::Rule {
            id: "pii.phone_cn".into(),
            category: CategoryId::Pii,
            enabled: true,
            profiles: vec![tl_ir::Profile::Annotation],
            pattern: Some("[".into()),
            placeholder_type: PlaceholderType::Phone,
            description: "bad".into(),
        });
        let issues = validate_ruleset(&rs);
        let bad = issues
            .iter()
            .find(|i| i.code == "invalid_regex")
            .expect("应报非法正则");
        assert_eq!(bad.index, Some(rs.rules.len() - 1));
        let dup = issues
            .iter()
            .find(|i| i.code == "duplicate_rule_id")
            .expect("应报重复 id");
        assert_eq!(dup.index, Some(rs.rules.len() - 1));
        assert_eq!(dup.field, "id");
    }
}
