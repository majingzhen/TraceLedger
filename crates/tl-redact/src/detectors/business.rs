//! 业务词表检测器：exact（字面子串，ASCII 大小写不敏感）与 regex（按用户写法编译）。

use regex::Regex;

use crate::detector::{DetectCtx, Detector};
use crate::lexicon::EntryType;
use crate::span::{CategoryId, RawSpan};

/// exact 条目的规则 id；regex 条目为 `business.regex`。
pub const RULE_BUSINESS_EXACT: &str = "business.exact";
pub const RULE_BUSINESS_REGEX: &str = "business.regex";

pub struct BusinessDetector;

impl Detector for BusinessDetector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
        let mut out = Vec::new();
        if !ctx.category_enabled(CategoryId::Business) {
            return out;
        }
        let patterns = ctx.business_patterns.get_or_init(|| {
            ctx.lexicon
                .entries
                .iter()
                .map(|entry| {
                    if !entry.enabled || entry.content.trim().is_empty() {
                        return None;
                    }
                    match entry.entry_type {
                        EntryType::Exact => {
                            Regex::new(&format!("(?i){}", regex::escape(&entry.content)))
                        }
                        EntryType::Regex => Regex::new(&entry.content),
                    }
                    .ok()
                })
                .collect()
        });
        for (entry, compiled) in ctx.lexicon.entries.iter().zip(patterns) {
            let Some(re) = compiled else { continue };
            let rule_id = match entry.entry_type {
                EntryType::Exact => RULE_BUSINESS_EXACT,
                EntryType::Regex => RULE_BUSINESS_REGEX,
            };
            let pt = entry.label.placeholder_type();
            for m in re.find_iter(text) {
                if m.start() == m.end() {
                    continue;
                }
                out.push(RawSpan::new(
                    m.start(),
                    m.end(),
                    CategoryId::Business,
                    rule_id,
                    pt,
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detectors::default_detectors;
    use crate::engine::redact_text;
    use crate::lexicon::{EntryType, Label, Lexicon, LexiconEntry};
    use crate::ruleset::RuleSet;
    use crate::session_map::SessionMap;
    use tl_ir::Profile;

    fn run_with(text: &str, lx: &Lexicon, profile: Profile) -> String {
        let rs = RuleSet::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, lx, profile);
        redact_text(text, &ctx, &mut SessionMap::new()).text
    }

    fn run(text: &str) -> String {
        run_with(text, &Lexicon::builtin().unwrap(), Profile::Annotation)
    }

    #[test]
    fn exact_and_regex_entries_hit() {
        assert_eq!(run("星海银行APP"), "[CLIENT_1]APP");
        assert_eq!(run("project aurora"), "[BIZ_1]");
        assert_eq!(run("PROJECT AURORA"), "[BIZ_1]");
        assert_eq!(run("灵图内部"), "[BIZ_1]");
        assert_eq!(run("员工 EMP-12345 入职"), "员工 [EMP_1] 入职");
        assert_eq!(run("计划 青禾计划 启动"), "计划 [BIZ_1] 启动");
        // 禁用条目默认不命中
        assert_eq!(run("workmind-internal 文档"), "workmind-internal 文档");
    }

    #[test]
    fn disabled_entry_hits_after_enabled() {
        let mut lx = Lexicon::builtin().unwrap();
        lx.entries[4].enabled = true;
        assert_eq!(
            run_with("see WorkMind-Internal docs", &lx, Profile::Annotation),
            "see [BIZ_1] docs"
        );
    }

    #[test]
    fn longer_entry_wins_single_placeholder() {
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
                    content: "星海银行上海分行".into(),
                    label: Label::Client,
                    enabled: true,
                },
            ],
        };
        assert_eq!(
            run_with("开户行：星海银行上海分行营业部", &lx, Profile::Annotation),
            "开户行：[CLIENT_1]营业部"
        );
        // 只有短词时部分命中
        let short_only = Lexicon {
            entries: vec![lx.entries[0].clone()],
        };
        assert_eq!(
            run_with("开户行：星海银行上海分行", &short_only, Profile::Annotation),
            "开户行：[CLIENT_1]上海分行"
        );
    }

    #[test]
    fn placeholder_numbering_by_label_and_shared_biz_counter() {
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
                    content: "青禾计划".into(),
                    label: Label::Client,
                    enabled: true,
                },
                LexiconEntry {
                    entry_type: EntryType::Exact,
                    content: "Project Aurora".into(),
                    label: Label::Project,
                    enabled: true,
                },
                LexiconEntry {
                    entry_type: EntryType::Exact,
                    content: "灵图内部".into(),
                    label: Label::Internal,
                    enabled: true,
                },
                LexiconEntry {
                    entry_type: EntryType::Regex,
                    content: r"EMP-[0-9]{5}".into(),
                    label: Label::EmpId,
                    enabled: true,
                },
            ],
        };
        let text = "星海银行 青禾计划 星海银行 Project Aurora 灵图内部 EMP-12345 EMP-67890";
        assert_eq!(
            run_with(text, &lx, Profile::Annotation),
            "[CLIENT_1] [CLIENT_2] [CLIENT_1] [BIZ_1] [BIZ_2] [EMP_1] [EMP_2]"
        );
    }

    #[test]
    fn internal_profile_disables_business() {
        let text = "星海银行 Project Aurora EMP-12345";
        assert_eq!(
            run_with(text, &Lexicon::builtin().unwrap(), Profile::Internal),
            text
        );
    }

    #[test]
    fn lexicon_switch_takes_effect_without_restart() {
        let rs = RuleSet::builtin().unwrap();
        let mut lx = Lexicon::builtin().unwrap();
        let mut map = SessionMap::new();
        // 先不命中
        {
            let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
            let dets = default_detectors();
            assert!(dets.iter().all(|d| d.detect("新客户登场", &ctx).is_empty()));
        }
        // 保存新词表后直接换 ctx，无需重启
        lx.entries.push(LexiconEntry {
            entry_type: EntryType::Exact,
            content: "新客户".into(),
            label: Label::Client,
            enabled: true,
        });
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = redact_text("新客户登场", &ctx, &mut map);
        assert_eq!(out.text, "[CLIENT_1]登场");
    }
}
