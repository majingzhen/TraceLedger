//! 启发项扫描：只记录 kind / location / length，绝不写原文或片段。
//!
//! - `long_base64`：连续 `[A-Za-z0-9+/=]` 长度 ≥120 且未命中任何规则；
//! - `suspected_secret`：`password|secret|token|api[_-]?key` 后接 `=` / `:` 且值长度 ≥8，
//!   但该值位置未被 credential 规则覆盖。

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::detector::DetectCtx;
use crate::engine::coverage_spans;
use crate::span::{CategoryId, RawSpan};
use crate::util::is_placeholder;

pub const KIND_LONG_BASE64: &str = "long_base64";
pub const KIND_SUSPECTED_SECRET: &str = "suspected_secret";

/// 报告中的启发项：仅位置与长度。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HeuristicItem {
    pub kind: String,
    pub location: String,
    pub length: usize,
}

/// 启发项扫描输入：位置标签（如 `steps[12].result`、`file:docs/a.md`）+ 原始文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeuristicInput {
    pub location: String,
    pub text: String,
}

impl HeuristicInput {
    pub fn new(location: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            location: location.into(),
            text: text.into(),
        }
    }
}

fn long_base64_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z0-9+/=]{120,}").expect("base64 正则合法"))
}

fn suspected_secret_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:^|[^A-Za-z0-9_])(?:password|secret|token|api[_-]?key)\s*[=:]\s*["']?([A-Za-z0-9._~+/=@!\-\$\(\)]{8,})"#,
        )
        .expect("疑似密钥正则合法")
    })
}

fn overlaps(spans: &[RawSpan], start: usize, end: usize) -> bool {
    spans.iter().any(|s| s.start < end && start < s.end)
}

fn overlaps_credential(spans: &[RawSpan], start: usize, end: usize) -> bool {
    spans
        .iter()
        .any(|s| s.category == CategoryId::Credential && s.start < end && start < s.end)
}

/// 扫描全部启发项输入，去重并按 (location, kind, length) 排序。
pub fn scan_heuristics(inputs: &[HeuristicInput], ctx: &DetectCtx) -> Vec<HeuristicItem> {
    let mut found: BTreeSet<(String, String, usize)> = BTreeSet::new();
    for input in inputs {
        let spans = coverage_spans(&input.text, ctx);

        for m in long_base64_re().find_iter(&input.text) {
            if overlaps(&spans, m.start(), m.end()) {
                continue;
            }
            found.insert((
                input.location.clone(),
                KIND_LONG_BASE64.to_string(),
                m.end() - m.start(),
            ));
        }

        for caps in suspected_secret_re().captures_iter(&input.text) {
            let Some(value) = caps.get(1) else { continue };
            if is_placeholder(value.as_str()) {
                continue;
            }
            if overlaps_credential(&spans, value.start(), value.end()) {
                continue;
            }
            found.insert((
                input.location.clone(),
                KIND_SUSPECTED_SECRET.to_string(),
                value.end() - value.start(),
            ));
        }
    }
    found
        .into_iter()
        .map(|(location, kind, length)| HeuristicItem {
            kind,
            location,
            length,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use tl_ir::Profile;

    fn builtin() -> (RuleSet, Lexicon) {
        (RuleSet::builtin().unwrap(), Lexicon::builtin().unwrap())
    }

    #[test]
    fn long_base64_detected_with_location_and_length() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let run = "A".repeat(130);
        let inputs = vec![HeuristicInput::new(
            "steps[12].result",
            format!("payload {} end", run),
        )];
        let items = scan_heuristics(&inputs, &ctx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "long_base64");
        assert_eq!(items[0].location, "steps[12].result");
        assert_eq!(items[0].length, 130);

        // 119 不触发，120 触发
        let short = "B".repeat(119);
        assert!(scan_heuristics(&[HeuristicInput::new("l", short)], &ctx).is_empty());
        let exact = "C".repeat(120);
        let items = scan_heuristics(&[HeuristicInput::new("l", exact)], &ctx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].length, 120);

        // 已被其它规则覆盖的 base64 长串（sk- 密钥）不报 long_base64
        let key = format!("sk-{}", "A1b2c3D4e5".repeat(13));
        let items = scan_heuristics(&[HeuristicInput::new("l", format!("k {}", key))], &ctx);
        assert!(items.iter().all(|i| i.kind != "long_base64"));
    }

    #[test]
    fn suspected_secret_requires_length_and_uncovered_value() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);

        // 值短于 8：不报
        let items = scan_heuristics(&[HeuristicInput::new("l", "配置 password=abc 结束")], &ctx);
        assert!(items.is_empty());
        // 值长度 13：命中（且不在行首，env_assignment 不覆盖）
        let items = scan_heuristics(
            &[HeuristicInput::new("steps[2].text", "配置 password=longenough123 结束")],
            &ctx,
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "suspected_secret");
        assert_eq!(items[0].location, "steps[2].text");
        assert_eq!(items[0].length, 13);

        // 冒号形式：api_key: 值
        let items = scan_heuristics(&[HeuristicInput::new("l", "api_key: abcdefgh123")], &ctx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].length, 11);

        // 已命中 sk-：不报 suspected_secret
        let long_key = format!("配置 password=sk-{} 结束", "a".repeat(20));
        let items = scan_heuristics(&[HeuristicInput::new("l", long_key)], &ctx);
        assert!(items.iter().all(|i| i.kind != "suspected_secret"));
        // 整串被 cred.sk_key 覆盖，也不报 long_base64
        assert!(items.is_empty(), "{:?}", items);

        // 行首 password=longenough123 被 env_assignment 覆盖 → 不报
        let items = scan_heuristics(&[HeuristicInput::new("l", "password=longenough123")], &ctx);
        assert!(items.is_empty(), "被 credential 规则覆盖时不应报：{:?}", items);
    }

    #[test]
    fn dedupe_and_deterministic_order() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let b64 = "Q".repeat(121);
        let inputs = vec![
            HeuristicInput::new("steps[3].result", format!("{} 与 password=longenough123", b64)),
            HeuristicInput::new("steps[1].args", format!("{}", b64)),
            HeuristicInput::new("steps[3].result", format!("{} 与 password=longenough123", b64)),
        ];
        let items = scan_heuristics(&inputs, &ctx);
        let keys: Vec<(&str, &str, usize)> = items
            .iter()
            .map(|i| (i.location.as_str(), i.kind.as_str(), i.length))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("steps[1].args", "long_base64", 121),
                ("steps[3].result", "long_base64", 121),
                ("steps[3].result", "suspected_secret", 13),
            ]
        );
        // 再跑一次顺序一致
        assert_eq!(scan_heuristics(&inputs, &ctx), items);
    }

    #[test]
    fn internal_profile_disables_business_coverage_but_keeps_heuristics() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Internal);
        let b64 = "Z".repeat(125);
        let items = scan_heuristics(&[HeuristicInput::new("l", b64)], &ctx);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "long_base64");
    }
}
