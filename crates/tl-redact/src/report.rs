//! `redact_report` 生成：固定字段顺序、固定 samples 排序、绝不出现原始敏感串。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use tl_ir::Profile;

use crate::engine::Hit;
use crate::heuristics::HeuristicItem;
use crate::lexicon::Lexicon;
use crate::ruleset::RuleSet;
use crate::span::CategoryId;

/// 报告 schema 版本。
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// 各类别命中次数（字段顺序即 JSON 键顺序）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryCounts {
    pub pii: usize,
    pub credential: usize,
    pub path_identity: usize,
    pub network: usize,
    pub business: usize,
    pub custom: usize,
}

impl CategoryCounts {
    pub fn get(&self, category: CategoryId) -> usize {
        match category {
            CategoryId::Pii => self.pii,
            CategoryId::Credential => self.credential,
            CategoryId::PathIdentity => self.path_identity,
            CategoryId::Network => self.network,
            CategoryId::Business => self.business,
            CategoryId::Custom => self.custom,
        }
    }

    pub fn get_mut(&mut self, category: CategoryId) -> &mut usize {
        match category {
            CategoryId::Pii => &mut self.pii,
            CategoryId::Credential => &mut self.credential,
            CategoryId::PathIdentity => &mut self.path_identity,
            CategoryId::Network => &mut self.network,
            CategoryId::Business => &mut self.business,
            CategoryId::Custom => &mut self.custom,
        }
    }

    /// 仅包含非零计数的类别映射（BTreeMap 按类别声明顺序输出）。
    pub fn non_zero_map(&self) -> BTreeMap<CategoryId, usize> {
        let mut map = BTreeMap::new();
        for cat in CategoryId::ALL {
            let n = self.get(cat);
            if n > 0 {
                map.insert(cat, n);
            }
        }
        map
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSummary {
    pub total_hits: usize,
    pub categories: CategoryCounts,
}

/// 样例条目：`excerpt` 仅取自脱敏后文本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSample {
    pub category: CategoryId,
    pub rule_id: String,
    pub placeholder: String,
    pub count: usize,
    pub excerpt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RescanStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "FAIL")]
    Fail,
}

impl RescanStatus {
    pub fn is_pass(self) -> bool {
        self == RescanStatus::Pass
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RescanInfo {
    pub status: RescanStatus,
    pub hits: BTreeMap<CategoryId, usize>,
}

/// `redact_report.json` 结构（字段顺序固定）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactReport {
    pub schema_version: u32,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    pub profile: Profile,
    pub generated_at: DateTime<Utc>,
    pub summary: ReportSummary,
    pub samples: Vec<ReportSample>,
    pub heuristics: Vec<HeuristicItem>,
    pub rescan: RescanInfo,
}

/// 回填最终复扫结果。
pub fn set_rescan(report: &mut RedactReport, status: RescanStatus, hits: BTreeMap<CategoryId, usize>) {
    report.rescan = RescanInfo { status, hits };
}

/// 报告聚合器：`add_hits` → `add_samples` → `add_heuristics` → `finish(clock)`。
#[derive(Debug, Clone)]
pub struct ReportBuilder {
    ruleset_version: String,
    lexicon_hash: String,
    profile: Profile,
    total_hits: usize,
    categories: CategoryCounts,
    samples: BTreeMap<(u8, String, String), ReportSample>,
    heuristics: BTreeMap<(String, String, usize), HeuristicItem>,
}

impl ReportBuilder {
    pub fn new(ruleset: &RuleSet, lexicon: &Lexicon, profile: Profile) -> Self {
        Self {
            ruleset_version: ruleset.ruleset_version.clone(),
            lexicon_hash: lexicon.hash(),
            profile,
            total_hits: 0,
            categories: CategoryCounts::default(),
            samples: BTreeMap::new(),
            heuristics: BTreeMap::new(),
        }
    }

    /// 累计命中次数（summary.total_hits 与各类别计数）。
    pub fn add_hits(&mut self, hits: &[Hit]) {
        for hit in hits {
            self.total_hits += hit.count;
            *self.categories.get_mut(hit.category) += hit.count;
        }
    }

    /// 归并样例（键 = `(category, rule_id, placeholder)`）；`excerpt` 保留首次出现的非空值。
    pub fn add_samples(&mut self, hits: &[Hit]) {
        for hit in hits {
            let key = (
                hit.category.sort_order(),
                hit.rule_id.clone(),
                hit.placeholder.clone(),
            );
            match self.samples.get_mut(&key) {
                Some(existing) => {
                    existing.count += hit.count;
                    if existing.excerpt.is_empty() && !hit.excerpt.is_empty() {
                        existing.excerpt = hit.excerpt.clone();
                    }
                }
                None => {
                    self.samples.insert(
                        key,
                        ReportSample {
                            category: hit.category,
                            rule_id: hit.rule_id.clone(),
                            placeholder: hit.placeholder.clone(),
                            count: hit.count,
                            excerpt: hit.excerpt.clone(),
                        },
                    );
                }
            }
        }
    }

    /// 加入启发项（去重，排序由 finish 固定）。
    pub fn add_heuristics(&mut self, items: impl IntoIterator<Item = HeuristicItem>) {
        for item in items {
            let key = (item.location.clone(), item.kind.clone(), item.length);
            self.heuristics.entry(key).or_insert(item);
        }
    }

    pub fn total_hits(&self) -> usize {
        self.total_hits
    }

    pub fn finish(self, generated_at: DateTime<Utc>) -> RedactReport {
        RedactReport {
            schema_version: REPORT_SCHEMA_VERSION,
            ruleset_version: self.ruleset_version,
            lexicon_hash: self.lexicon_hash,
            profile: self.profile,
            generated_at,
            summary: ReportSummary {
                total_hits: self.total_hits,
                categories: self.categories,
            },
            samples: self.samples.into_values().collect(),
            heuristics: self.heuristics.into_values().collect(),
            rescan: RescanInfo {
                status: RescanStatus::Pending,
                hits: BTreeMap::new(),
            },
        }
    }
}

/// 固定测试时钟：2026-12-25T10:00:00Z。
pub fn fixed_clock() -> DateTime<Utc> {
    chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 12, 25, 10, 0, 0).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::DetectCtx;
    use crate::engine::redact_text;
    use crate::heuristics::HeuristicInput;
    use crate::session_map::SessionMap;
    use serde_json::Value;

    #[test]
    fn fixed_clock_serialization_matches_expected_json_bytes() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let mut builder = ReportBuilder::new(&rs, &lx, Profile::Annotation);
        let hits = vec![Hit {
            category: CategoryId::Pii,
            rule_id: "pii.phone_cn".into(),
            placeholder: "[PHONE_1]".into(),
            count: 2,
            excerpt: "…[PHONE_1]…".into(),
        }];
        builder.add_hits(&hits);
        builder.add_samples(&hits);
        let report = builder.finish(fixed_clock());
        let json = serde_json::to_string(&report).unwrap();
        let expected = format!(
            r#"{{"schema_version":1,"ruleset_version":"1.3.0","lexicon_hash":"{}","profile":"annotation","generated_at":"2026-12-25T10:00:00Z","summary":{{"total_hits":2,"categories":{{"pii":2,"credential":0,"path_identity":0,"network":0,"business":0,"custom":0}}}},"samples":[{{"category":"pii","rule_id":"pii.phone_cn","placeholder":"[PHONE_1]","count":2,"excerpt":"…[PHONE_1]…"}}],"heuristics":[],"rescan":{{"status":"pending","hits":{{}}}}}}"#,
            lx.hash()
        );
        assert_eq!(json, expected);
        // 反序列化往返一致
        let back: RedactReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, report);
    }

    #[test]
    fn empty_report_shape() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let report = ReportBuilder::new(&rs, &lx, Profile::Internal).finish(fixed_clock());
        assert_eq!(report.summary.total_hits, 0);
        assert!(report.samples.is_empty());
        assert!(report.heuristics.is_empty());
        assert_eq!(report.rescan.status, RescanStatus::Pending);
        assert!(report.rescan.hits.is_empty());
        let v = serde_json::to_value(&report).unwrap();
        let cat_keys: Vec<&String> = v["summary"]["categories"].as_object().unwrap().keys().collect();
        assert_eq!(
            cat_keys,
            vec!["pii", "credential", "path_identity", "network", "business", "custom"]
        );
        let top_keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(
            top_keys,
            vec![
                "schema_version",
                "ruleset_version",
                "lexicon_hash",
                "profile",
                "generated_at",
                "summary",
                "samples",
                "heuristics",
                "rescan"
            ]
        );
    }

    #[test]
    fn samples_sorted_and_counts_aggregated() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let mut builder = ReportBuilder::new(&rs, &lx, Profile::Annotation);
        let hits = vec![
            Hit {
                category: CategoryId::Business,
                rule_id: "business.exact".into(),
                placeholder: "[BIZ_2]".into(),
                count: 1,
                excerpt: "b2".into(),
            },
            Hit {
                category: CategoryId::Pii,
                rule_id: "pii.phone_cn".into(),
                placeholder: "[PHONE_2]".into(),
                count: 1,
                excerpt: "p2".into(),
            },
            Hit {
                category: CategoryId::Pii,
                rule_id: "pii.phone_cn".into(),
                placeholder: "[PHONE_1]".into(),
                count: 3,
                excerpt: "p1".into(),
            },
            Hit {
                category: CategoryId::Credential,
                rule_id: "cred.sk_key".into(),
                placeholder: "[SECRET_1]".into(),
                count: 1,
                excerpt: "s1".into(),
            },
            Hit {
                category: CategoryId::Business,
                rule_id: "business.exact".into(),
                placeholder: "[BIZ_1]".into(),
                count: 3,
                excerpt: "b1".into(),
            },
        ];
        builder.add_hits(&hits);
        builder.add_samples(&hits);
        // 再次加入同样的命中 → count 累加
        builder.add_hits(&hits[2..3]);
        builder.add_samples(&hits[2..3]);
        let report = builder.finish(fixed_clock());
        assert_eq!(report.summary.total_hits, 1 + 1 + 3 + 1 + 3 + 3);
        assert_eq!(report.summary.categories.pii, 7);
        assert_eq!(report.summary.categories.credential, 1);
        assert_eq!(report.summary.categories.business, 4);
        let order: Vec<(&str, &str)> = report
            .samples
            .iter()
            .map(|s| (s.category.as_str(), s.placeholder.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("pii", "[PHONE_1]"),
                ("pii", "[PHONE_2]"),
                ("credential", "[SECRET_1]"),
                ("business", "[BIZ_1]"),
                ("business", "[BIZ_2]"),
            ]
        );
        assert_eq!(report.samples[0].count, 6);
        assert_eq!(report.samples[0].excerpt, "p1");
    }

    #[test]
    fn report_never_contains_raw_sensitive_strings() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let text = "手机13812345678 邮箱alice@example.com 密钥sk-aaaaaaaaaaaaaaaaaaaa \
                    身份证11010519491231002X 客户星海银行 卡4111111111111111";
        let out = redact_text(text, &ctx, &mut map);
        let mut builder = ReportBuilder::new(&rs, &lx, Profile::Annotation);
        builder.add_hits(&out.hits);
        builder.add_samples(&out.hits);
        let report = builder.finish(fixed_clock());
        let json = serde_json::to_string_pretty(&report).unwrap();
        for raw in [
            "13812345678",
            "alice@example.com",
            "sk-aaaaaaaaaaaaaaaaaaaa",
            "11010519491231002X",
            "4111111111111111",
            "星海银行",
        ] {
            assert!(!json.contains(raw), "报告不应包含原文：{}", raw);
        }
        for sample in &report.samples {
            assert!(sample.excerpt.chars().count() <= 40);
            assert!(sample.placeholder.starts_with('['));
        }
        assert_eq!(report.summary.total_hits, 6);
        assert_eq!(report.summary.categories.pii, 4);
        assert_eq!(report.summary.categories.credential, 1);
        assert_eq!(report.summary.categories.business, 1);
    }

    #[test]
    fn heuristics_serialized_with_kind_location_length_only() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let items = crate::heuristics::scan_heuristics(
            &[
                HeuristicInput::new("steps[1].result", "A".repeat(150)),
                HeuristicInput::new("steps[2].text", "配置 password=longenough123 结束"),
            ],
            &ctx,
        );
        let mut builder = ReportBuilder::new(&rs, &lx, Profile::Annotation);
        builder.add_heuristics(items.clone());
        builder.add_heuristics(items);
        let report = builder.finish(fixed_clock());
        assert_eq!(report.heuristics.len(), 2);
        let v = serde_json::to_value(&report).unwrap();
        for item in v["heuristics"].as_array().unwrap() {
            let keys: Vec<&String> = item.as_object().unwrap().keys().collect();
            assert_eq!(keys, vec!["kind", "location", "length"]);
        }
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("长 base64"));
        assert!(!json.contains("longenough123"));
        // kind 取值只出现在 kind 字段里，且不含任何原文片段
        let v: Value = serde_json::from_str(&json).unwrap();
        for item in v["heuristics"].as_array().unwrap() {
            let kind = item["kind"].as_str().unwrap();
            assert!(kind == "long_base64" || kind == "suspected_secret");
            let location = item["location"].as_str().unwrap();
            assert!(location.starts_with("steps["));
        }
    }

    #[test]
    fn set_rescan_backfills_status_and_hits() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let mut report = ReportBuilder::new(&rs, &lx, Profile::Annotation).finish(fixed_clock());
        let mut hits = BTreeMap::new();
        hits.insert(CategoryId::Pii, 2usize);
        set_rescan(&mut report, RescanStatus::Fail, hits);
        let v = serde_json::to_value(&report).unwrap();
        assert_eq!(v["rescan"]["status"], "FAIL");
        assert_eq!(v["rescan"]["hits"], serde_json::json!({"pii": 2}));
        set_rescan(&mut report, RescanStatus::Pass, BTreeMap::new());
        let v: Value = serde_json::to_value(&report).unwrap();
        assert_eq!(v["rescan"]["status"], "PASS");
        assert_eq!(v["rescan"]["hits"], serde_json::json!({}));
    }
}
