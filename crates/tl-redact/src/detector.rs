//! 检测器契约与检测上下文。

use tl_ir::Profile;

use crate::lexicon::Lexicon;
use crate::ruleset::{Rule, RuleSet};
use crate::span::{CategoryId, RawSpan};

/// 检测上下文：规则集、词表与档位（均按引用传入，词表切换后立即生效）。
pub struct DetectCtx<'a> {
    pub ruleset: &'a RuleSet,
    pub lexicon: &'a Lexicon,
    pub profile: Profile,
    // 仅在同一份只读词表的检查期间复用，CSV 多字段共用一次编译。
    pub(crate) business_patterns: std::sync::OnceLock<Vec<Option<regex::Regex>>>,
}

impl<'a> DetectCtx<'a> {
    pub fn new(ruleset: &'a RuleSet, lexicon: &'a Lexicon, profile: Profile) -> Self {
        Self {
            ruleset,
            lexicon,
            profile,
            business_patterns: std::sync::OnceLock::new(),
        }
    }

    /// 规则存在、已启用且 `profiles` 包含当前档位时返回该规则。
    pub fn rule_enabled(&self, rule_id: &str) -> Option<&'a Rule> {
        let rule = self.ruleset.rule(rule_id)?;
        if rule.enabled && rule.profiles.contains(&self.profile) {
            Some(rule)
        } else {
            None
        }
    }

    /// 类别级开关：business / custom 由规则集 `profiles` 矩阵控制；其余类别由规则级开关控制。
    pub fn category_enabled(&self, category: CategoryId) -> bool {
        let toggles = self.ruleset.profiles.for_profile(self.profile);
        match category {
            CategoryId::Business => toggles.business,
            CategoryId::Custom => toggles.custom,
            _ => true,
        }
    }
}

/// 文本检测器：输出原始命中区间（字节下标，位于 UTF-8 边界）。
pub trait Detector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan>;
}

pub(crate) fn prev_char(text: &str, idx: usize) -> Option<char> {
    text[..idx].chars().next_back()
}

pub(crate) fn next_char(text: &str, idx: usize) -> Option<char> {
    text[idx..].chars().next()
}
