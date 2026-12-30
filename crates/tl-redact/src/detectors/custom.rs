//! Custom 检测器：执行规则集中 `category: custom` 的正则规则（默认规则集无此类规则）。

use regex::Regex;

use crate::detector::{DetectCtx, Detector};
use crate::span::{CategoryId, RawSpan};

pub struct CustomDetector;

impl Detector for CustomDetector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
        let mut out = Vec::new();
        if !ctx.category_enabled(CategoryId::Custom) {
            return out;
        }
        for rule in &ctx.ruleset.rules {
            if rule.category != CategoryId::Custom {
                continue;
            }
            if ctx.rule_enabled(&rule.id).is_none() {
                continue;
            }
            let Some(pattern) = &rule.pattern else { continue };
            let Ok(re) = Regex::new(pattern) else { continue };
            for m in re.find_iter(text) {
                if m.start() == m.end() {
                    continue;
                }
                out.push(RawSpan::new(
                    m.start(),
                    m.end(),
                    CategoryId::Custom,
                    rule.id.clone(),
                    rule.placeholder_type,
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::redact_text;
    use crate::lexicon::Lexicon;
    use crate::ruleset::{Rule, RuleSet};
    use crate::session_map::SessionMap;
    use crate::span::PlaceholderType;
    use crate::validate::{validate_ruleset, ConfigError};
    use tl_ir::Profile;

    fn ruleset_with_custom(profiles: Vec<Profile>) -> RuleSet {
        let mut rs = RuleSet::builtin().unwrap();
        rs.rules.push(Rule {
            id: "custom.internal_code".into(),
            category: CategoryId::Custom,
            enabled: true,
            profiles,
            pattern: Some(r"CUST-[0-9]{4}".into()),
            placeholder_type: PlaceholderType::Custom,
            description: "自定义内部编号".into(),
        });
        assert!(validate_ruleset(&rs).is_empty());
        rs
    }

    #[test]
    fn default_ruleset_has_zero_custom_hits() {
        let rs = RuleSet::builtin().unwrap();
        assert!(rs.rules.iter().all(|r| r.category != CategoryId::Custom));
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = redact_text("编号 CUST-7788 与 CUST-0001", &ctx, &mut SessionMap::new());
        assert_eq!(out.text, "编号 CUST-7788 与 CUST-0001");
        assert!(out.hits.is_empty());
    }

    #[test]
    fn custom_rule_hits_in_annotation_only() {
        let rs = ruleset_with_custom(vec![Profile::Annotation]);
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = redact_text("编号 CUST-7788 与 CUST-7788", &ctx, &mut SessionMap::new());
        assert_eq!(out.text, "编号 [CUSTOM_1] 与 [CUSTOM_1]");
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].count, 2);
        assert_eq!(out.hits[0].rule_id, "custom.internal_code");
        assert_eq!(out.hits[0].category, CategoryId::Custom);

        let ctx_internal = DetectCtx::new(&rs, &lx, Profile::Internal);
        let out_internal = redact_text("编号 CUST-7788", &ctx_internal, &mut SessionMap::new());
        assert_eq!(out_internal.text, "编号 CUST-7788");
        assert!(out_internal.hits.is_empty());
    }

    #[test]
    fn custom_ruleset_yaml_validates() {
        let yaml = r#"
ruleset_version: "1.3.0-test"
profiles:
  annotation: { business: true, custom: true }
  internal: { business: false, custom: false }
categories:
  - id: custom
    name: 自定义
    description: 测试
    examples: []
rules:
  - id: custom.bad
    category: custom
    enabled: true
    profiles: [annotation]
    pattern: "(?<=a)b"
    placeholder_type: CUSTOM
    description: 非法正则
"#;
        let err = RuleSet::from_yaml(yaml).unwrap_err();
        let ConfigError::Invalid(issues) = err else { panic!("应返回校验错误") };
        let hit = issues.iter().find(|i| i.code == "invalid_regex").unwrap();
        assert_eq!(hit.index, Some(0));
        assert_eq!(hit.field, "pattern");
    }
}
