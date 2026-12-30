//! 检测引擎核心：区间合并、占位符替换、命中聚合（excerpt 仅取自脱敏后文本）。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::detector::{DetectCtx, Detector};
use crate::detectors::business::BusinessDetector;
use crate::detectors::custom::CustomDetector;
use crate::detectors::network::{strip_urls, UrlStrip};
use crate::detectors::path_identity::PathIdentityDetector;
use crate::detectors::default_detectors;
use crate::session_map::SessionMap;
use crate::span::{CategoryId, PlaceholderType, RawSpan};

/// 命中记录：`excerpt` 取自替换后的文本（占位符前后上下文），绝不含匹配原文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub category: CategoryId,
    pub rule_id: String,
    pub placeholder: String,
    pub count: usize,
    pub excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedText {
    pub text: String,
    pub hits: Vec<Hit>,
}

/// 规则是否在当前 ctx 下生效（规则级开关 + 类别级开关）。
pub(crate) fn span_active(ctx: &DetectCtx, span: &RawSpan) -> bool {
    match span.category {
        CategoryId::Business | CategoryId::Custom => ctx.category_enabled(span.category),
        _ => ctx.rule_enabled(&span.rule_id).is_some(),
    }
}

/// 合并算法：过滤空 / 越界 / 非 UTF-8 边界 → 按 start 升序、同 start 优先级升序、同优先级长度降序
/// （稳定排序，保持检测器定义顺序）→ 依次选择与已选区间不重叠的 span。
pub fn merge_spans(mut spans: Vec<RawSpan>, text: &str) -> Vec<RawSpan> {
    let len = text.len();
    spans.retain(|s| {
        s.start < s.end
            && s.end <= len
            && text.is_char_boundary(s.start)
            && text.is_char_boundary(s.end)
    });
    spans.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(a.priority.cmp(&b.priority))
            .then(b.len().cmp(&a.len()))
    });
    let mut selected: Vec<RawSpan> = Vec::with_capacity(spans.len());
    let mut last_end: Option<usize> = None;
    for span in spans {
        match last_end {
            None => {
                last_end = Some(span.end);
                selected.push(span);
            }
            Some(end) if span.start >= end => {
                last_end = Some(span.end);
                selected.push(span);
            }
            Some(_) => {}
        }
    }
    selected
}

struct HitEvent {
    final_start: usize,
    final_end: usize,
    category: CategoryId,
    rule_id: String,
    placeholder: String,
}

/// 单次替换在原始 UTF-8 文本中的范围，仅供本地交互复核。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedChange {
    pub start: usize,
    pub end: usize,
    pub replacement: String,
    pub rule_id: String,
}

/// 对 URL 的缩短和 URL 内嵌的命中合并为一次可撤销操作。
/// 先在中间文本上合并相交区间，再将左右边界分别映射回原文与最终文本。
fn locate_changes(
    spans: &[RawSpan],
    strips: &[UrlStrip],
    applied: &[(usize, usize, usize)],
    out: &str,
) -> Vec<LocatedChange> {
    let mut ranges: Vec<_> = spans.iter().map(|s| (s.start, s.end, s.rule_id.as_str())).collect();
    ranges.extend(strips.iter().map(|s| (s.new_start, s.new_end, "net.url_sensitive_parts")));
    ranges.sort_by_key(|range| range.0);
    let mut merged: Vec<(usize, usize, &str)> = Vec::new();
    for (start, end, rule) in ranges {
        if let Some(previous) = merged.last_mut() {
            if start < previous.1 {
                previous.1 = previous.1.max(end);
                previous.2 = "net.url_sensitive_parts";
                continue;
            }
        }
        merged.push((start, end, rule));
    }
    let mut urls = strips.iter().peekable();
    let mut edits = applied.iter().peekable();
    let mut removed = 0;
    let mut delta = 0isize;
    let mut changes = Vec::new();
    for (start, end, rule_id) in merged {
        let original_start = start + removed;
        let final_start = start.checked_add_signed(delta).unwrap();
        while urls.peek().is_some_and(|s| s.new_end <= end) {
            let strip = urls.next().unwrap();
            removed = strip.orig_end - strip.new_end;
        }
        while edits.peek().is_some_and(|s| s.1 <= end) {
            let &(a, b, length) = edits.next().unwrap();
            delta += length as isize - (b - a) as isize;
        }
        let final_end = end.checked_add_signed(delta).unwrap();
        changes.push(LocatedChange {
            start: original_start,
            end: end + removed,
            replacement: out[final_start..final_end].to_owned(),
            rule_id: rule_id.to_owned(),
        });
    }
    changes
}

/// 把 `work` 偏移映射到最终输出偏移。
fn map_offset(pos: usize, applied: &[(usize, usize, usize)]) -> usize {
    let mut delta: isize = 0;
    for &(s, e, rlen) in applied {
        if e <= pos {
            delta += rlen as isize - (e - s) as isize;
        } else if s < pos {
            return (s as isize + delta + rlen as isize) as usize;
        } else {
            break;
        }
    }
    (pos as isize + delta) as usize
}

/// 生成 ≤40 字符的摘录：占位符前最多 12 字符 + 占位符 / 替换片段（最多 16 字符） + 后最多 12 字符。
///
/// 左右边界不得把 `[PLACEHOLDER]` 截成半截（如 `/Users/[USE`），否则摘录落入 `redact_report.json`
/// 后会被整包复扫误判为未脱敏原文（家目录检测器只认完整 `[USER_HOME]`）。
fn make_excerpt(text: &str, start: usize, end: usize) -> String {
    let start = start.min(text.len());
    let end = end.clamp(start, text.len());
    let mut left_start = start;
    for _ in 0..12 {
        match text[..left_start].chars().next_back() {
            Some(c) => left_start -= c.len_utf8(),
            None => break,
        }
    }
    let mut left = &text[left_start..start];
    // 左边界落在占位符中间（只剩 `...]` 残片）→ 丢弃残片
    while let Some(close) = left.find(']') {
        if left[..close].contains('[') {
            break;
        }
        left = &left[close + 1..];
    }
    let mid: String = text[start..end].chars().take(16).collect();
    let mut right: String = text[end..].chars().take(12).collect();
    // 右边界截断了占位符（末尾有未闭合的 `[`）→ 从该 `[` 起整体丢弃
    if let Some(open) = right.rfind('[') {
        if !right[open + 1..].contains(']') {
            right.truncate(open);
        }
    }
    format!("{}{}{}", left, mid, right)
}

fn redact_core(
    text: &str,
    ctx: &DetectCtx,
    map: &mut SessionMap,
    detectors: &[Box<dyn Detector>],
    strip_urls_enabled: bool,
    located: Option<&mut Vec<LocatedChange>>,
) -> RedactedText {
    // 1. URL 剥离预扫描（剥离 userinfo/query/fragment 后再跑其余检测器）
    let (work, url_strips): (String, Vec<UrlStrip>) =
        if strip_urls_enabled && ctx.rule_enabled("net.url_sensitive_parts").is_some() {
            strip_urls(text)
        } else {
            (text.to_string(), Vec::new())
        };

    // 2. 检测 → 过滤（profile / 类别开关）→ 合并
    let mut raw: Vec<RawSpan> = Vec::new();
    for detector in detectors {
        raw.extend(detector.detect(&work, ctx));
    }
    raw.retain(|s| span_active(ctx, s) && s.placeholder_type != PlaceholderType::None);
    let spans = merge_spans(raw, &work);

    // 3. 构建输出串（按序拼接，避免偏移错乱）
    let mut out = String::with_capacity(work.len());
    let mut applied: Vec<(usize, usize, usize)> = Vec::with_capacity(spans.len());
    let mut events: Vec<HitEvent> = Vec::new();
    let mut cursor = 0usize;
    for span in &spans {
        let raw_seg = &work[span.start..span.end];
        let replacement = map.placeholder(span.placeholder_type, raw_seg);
        // 幂等兜底：替换结果与原文相同则不计命中
        if replacement == raw_seg {
            continue;
        }
        out.push_str(&work[cursor..span.start]);
        let final_start = out.len();
        out.push_str(&replacement);
        let final_end = out.len();
        applied.push((span.start, span.end, replacement.len()));
        events.push(HitEvent {
            final_start,
            final_end,
            category: span.category,
            rule_id: span.rule_id.clone(),
            placeholder: replacement,
        });
        cursor = span.end;
    }
    out.push_str(&work[cursor..]);

    if let Some(changes) = located {
        *changes = locate_changes(&spans, &url_strips, &applied, &out);
        changes.retain(|c| text[c.start..c.end] != c.replacement);
    }

    // 4. URL 剥离命中（不分配占位符）
    for strip in &url_strips {
        let final_start = map_offset(strip.new_start, &applied);
        let final_end = map_offset(strip.new_end, &applied);
        events.push(HitEvent {
            final_start,
            final_end,
            category: CategoryId::Network,
            rule_id: "net.url_sensitive_parts".to_string(),
            placeholder: String::new(),
        });
    }

    // 5. 按最终文本出现顺序聚合 Hit
    events.sort_by_key(|e| e.final_start);
    let mut hits: Vec<Hit> = Vec::new();
    let mut index: HashMap<(String, String), usize> = HashMap::new();
    for ev in events {
        let key = (ev.rule_id.clone(), ev.placeholder.clone());
        if let Some(&i) = index.get(&key) {
            hits[i].count += 1;
        } else {
            let excerpt = make_excerpt(&out, ev.final_start, ev.final_end);
            index.insert(key, hits.len());
            hits.push(Hit {
                category: ev.category,
                rule_id: ev.rule_id,
                placeholder: ev.placeholder,
                count: 1,
                excerpt,
            });
        }
    }
    RedactedText { text: out, hits }
}

/// 对普通文本执行全量规则脱敏。
pub fn redact_text(text: &str, ctx: &DetectCtx, map: &mut SessionMap) -> RedactedText {
    let detectors = default_detectors();
    redact_core(text, ctx, map, &detectors, true, None)
}

/// 使用与 redact_text 同一条检测管线，给交互复核提供聚合前的逐次定位。
pub fn located_changes(text: &str, ctx: &DetectCtx, map: &mut SessionMap) -> Vec<LocatedChange> {
    let mut changes = Vec::new();
    redact_core(text, ctx, map, &default_detectors(), true, Some(&mut changes));
    changes
}

/// 使用自定义检测器集合（测试桩 / 扩展用），其余流程与 `redact_text` 相同。
pub fn redact_text_with_detectors(
    text: &str,
    ctx: &DetectCtx,
    map: &mut SessionMap,
    detectors: &[Box<dyn Detector>],
) -> RedactedText {
    redact_core(text, ctx, map, detectors, true, None)
}

/// 路径模式脱敏：仅 `path_identity` + `business` + `custom`（用于 JSON 路径键与 `redact_path_str`）。
pub fn redact_path_like(text: &str, ctx: &DetectCtx, map: &mut SessionMap) -> RedactedText {
    let detectors: Vec<Box<dyn Detector>> = vec![
        Box::new(PathIdentityDetector),
        Box::new(BusinessDetector),
        Box::new(CustomDetector),
    ];
    redact_core(text, ctx, map, &detectors, false, None)
}

/// 启发项覆盖判定用：原始文本上全部生效规则的区间（含 URL 整体区间），已合并。
pub(crate) fn coverage_spans(text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
    let detectors = default_detectors();
    let mut raw: Vec<RawSpan> = Vec::new();
    for detector in &detectors {
        raw.extend(detector.detect(text, ctx));
    }
    raw.retain(|s| span_active(ctx, s));
    merge_spans(raw, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use crate::span::CategoryId;
    use tl_ir::Profile;

    const USER_HOME_PLACEHOLDER: &str = "[USER_HOME]";

    fn span(
        start: usize,
        end: usize,
        category: CategoryId,
        rule_id: &str,
        placeholder_type: PlaceholderType,
    ) -> RawSpan {
        RawSpan::new(start, end, category, rule_id, placeholder_type)
    }

    #[test]
    fn overlap_higher_priority_wins_at_same_start() {
        let text = "abcdefghij";
        let pii = span(0, 10, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let cred = span(0, 6, CategoryId::Credential, "cred.sk_key", PlaceholderType::Secret);
        let merged = merge_spans(vec![pii, cred], text);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].category, CategoryId::Credential);
        assert_eq!((merged[0].start, merged[0].end), (0, 6));
    }

    #[test]
    fn same_priority_longer_wins_and_ties_keep_definition_order() {
        let text = "0123456789abcdef";
        let short = span(0, 4, CategoryId::Business, "business.exact", PlaceholderType::Client);
        let long = span(0, 8, CategoryId::Business, "business.exact", PlaceholderType::Client);
        let merged = merge_spans(vec![short.clone(), long.clone()], text);
        assert_eq!(merged.len(), 1);
        assert_eq!((merged[0].start, merged[0].end), (0, 8));

        // 同起点同优先级同长度：先定义者胜（靠稳定排序保持）
        let a = span(0, 4, CategoryId::Business, "business.first", PlaceholderType::Client);
        let b = span(0, 4, CategoryId::Business, "business.second", PlaceholderType::Biz);
        let merged = merge_spans(vec![a, b], text);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].rule_id, "business.first");

        // 同起点、优先级不同：高优先级（数字小）胜
        let pii = span(2, 6, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let path = span(2, 5, CategoryId::PathIdentity, "path.home_dir", PlaceholderType::UserHome);
        let merged = merge_spans(vec![pii, path], text);
        assert_eq!(merged[0].category, CategoryId::PathIdentity);
    }

    #[test]
    fn adjacent_spans_are_both_kept_and_invalid_dropped() {
        let text = "abcdef";
        let a = span(0, 3, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let b = span(3, 6, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let empty = span(2, 2, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let out_of_range = span(4, 99, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let inverted = span(5, 2, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        let merged = merge_spans(vec![a, b, empty, out_of_range, inverted], text);
        assert_eq!(merged.len(), 2);
        assert_eq!((merged[0].start, merged[0].end), (0, 3));
        assert_eq!((merged[1].start, merged[1].end), (3, 6));

        // 非 UTF-8 字符边界丢弃
        let zh = "中文abc";
        let bad = span(1, 4, CategoryId::Pii, "pii.phone_cn", PlaceholderType::Phone);
        assert!(merge_spans(vec![bad], zh).is_empty());
    }

    fn builtin() -> (RuleSet, Lexicon) {
        (RuleSet::builtin().unwrap(), Lexicon::builtin().unwrap())
    }

    #[test]
    fn profile_filtering_drops_spans() {
        let (rs, lx) = builtin();
        let text = "内网 192.168.1.10 公网 8.8.8.8";
        let ctx_a = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out_a = redact_text(text, &ctx_a, &mut SessionMap::new());
        assert_eq!(out_a.text, "内网 [IP_1] 公网 [IP_2]");

        let ctx_i = DetectCtx::new(&rs, &lx, Profile::Internal);
        let out_i = redact_text(text, &ctx_i, &mut SessionMap::new());
        assert_eq!(out_i.text, "内网 192.168.1.10 公网 [IP_1]");
        assert_eq!(out_i.hits.len(), 1);
        assert_eq!(out_i.hits[0].rule_id, "net.public_ipv4");
    }

    #[test]
    fn same_phone_three_times_single_placeholder() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let text = "13812345678 / 13812345678 / 13812345678";
        let out = redact_text(text, &ctx, &mut SessionMap::new());
        assert_eq!(out.text, "[PHONE_1] / [PHONE_1] / [PHONE_1]");
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].count, 3);
        assert_eq!(out.hits[0].placeholder, "[PHONE_1]");
    }

    #[test]
    fn two_phones_numbered_and_old_map_reused_new_map_resets() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let first = redact_text("A 13812345678 B", &ctx, &mut map);
        assert_eq!(first.text, "A [PHONE_1] B");
        let second = redact_text("C 13900001111 D 13812345678", &ctx, &mut map);
        assert_eq!(second.text, "C [PHONE_2] D [PHONE_1]");
        // 新 map 从 1 开始
        let fresh = redact_text("C 13900001111", &ctx, &mut SessionMap::new());
        assert_eq!(fresh.text, "C [PHONE_1]");
    }

    #[test]
    fn chinese_and_emoji_adjacent_are_safe() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let text = "😀手机13812345678号🎉邮箱alice@example.com。";
        let out = redact_text(text, &ctx, &mut SessionMap::new());
        assert_eq!(out.text, "😀手机[PHONE_1]号🎉邮箱[EMAIL_1]。");
        for hit in &out.hits {
            assert!(hit.excerpt.chars().count() <= 40);
            assert!(!hit.excerpt.contains("13812345678"));
            assert!(!hit.excerpt.contains("alice@example.com"));
        }
        // 紧邻中文的密钥
        let out2 = redact_text("密钥sk-aaaaaaaaaaaaaaaaaaaa结束", &ctx, &mut SessionMap::new());
        assert_eq!(out2.text, "密钥[SECRET_1]结束");
    }

    #[test]
    fn second_pass_is_idempotent_with_zero_new_hits() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let text = "手机13812345678 邮箱alice@example.com 身份11010519491231002X 卡4111111111111111 \
                    sk-aaaaaaaaaaaaaaaaaaaa AKIAIOSFODNN7EXAMPLE Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig \
                    路径 /Users/alex/x 与 C:\\Users\\Alex\\y 私网 192.168.1.10 公网 8.8.8.8 \
                    星海银行 Project Aurora EMP-12345 https://u:p@api.example.com/v1?token=abc#frag \
                    DB_PASSWORD=s3cret";
        let mut map = SessionMap::new();
        let first = redact_text(text, &ctx, &mut map);
        assert!(!first.hits.is_empty());
        let again_same_map = redact_text(&first.text, &ctx, &mut map);
        assert_eq!(again_same_map.text, first.text);
        assert!(again_same_map.hits.is_empty(), "同一 map 二次脱敏应 0 命中：{:?}", again_same_map.hits);
        let again_new_map = redact_text(&first.text, &ctx, &mut SessionMap::new());
        assert_eq!(again_new_map.text, first.text);
        assert!(again_new_map.hits.is_empty(), "新 map 二次脱敏应 0 命中：{:?}", again_new_map.hits);
    }

    #[test]
    fn excerpt_is_bounded_and_contains_no_raw() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let long = format!("{}13812345678{}", "前".repeat(50), "后".repeat(50));
        let out = redact_text(&long, &ctx, &mut SessionMap::new());
        assert_eq!(out.hits.len(), 1);
        let excerpt = &out.hits[0].excerpt;
        assert!(excerpt.chars().count() <= 40, "len={}", excerpt.chars().count());
        assert!(excerpt.contains("[PHONE_1]"));
        assert!(!excerpt.contains("13812345678"));
        assert_eq!(excerpt.chars().filter(|c| *c == '前').count(), 12);
        assert_eq!(excerpt.chars().filter(|c| *c == '后').count(), 12);
    }

    #[test]
    fn excerpt_never_splits_placeholders_so_report_rescan_stays_clean() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        // 业务词命中后紧跟家目录路径：右上下文 12 字符会切到 [USER_HOME] 中间，必须丢弃半截占位符
        let text = "feat: 联系 13800001234 星海银行 /Users/alex/work/private";
        let out = redact_text(text, &ctx, &mut SessionMap::new());
        let business = out
            .hits
            .iter()
            .find(|h| h.rule_id == "business.exact")
            .expect("应命中业务词");
        assert!(!business.excerpt.contains("[USE"), "摘录不得含半截占位符: {}", business.excerpt);
        // 摘录中不得出现可被复扫再次识别的家目录「用户名」残片
        for hit in &out.hits {
            if let Some(pos) = hit.excerpt.find("/Users/") {
                let rest = &hit.excerpt[pos + "/Users/".len()..];
                let name: String = rest
                    .chars()
                    .take_while(|c| !matches!(c, '/' | '\\' | ':' | '"' | '<' | '>' | '|' | ' '))
                    .collect();
                assert!(
                    name.is_empty() || name == USER_HOME_PLACEHOLDER || name.starts_with(USER_HOME_PLACEHOLDER),
                    "摘录含会被复扫误判的家目录残片: {:?} → {:?}",
                    hit.rule_id,
                    hit.excerpt
                );
            }
        }
        // 整份摘录再次脱敏应 0 命中
        for hit in &out.hits {
            let again = redact_text(&hit.excerpt, &ctx, &mut SessionMap::new());
            assert!(again.hits.is_empty(), "摘录二次脱敏不应命中: {:?} → {:?}", hit.rule_id, again.hits);
        }
        // 左边界被切开的占位符残片也应丢弃
        let long = format!("{} /Users/[USER_HOME]/x 星海银行", "前".repeat(20));
        let out2 = redact_text(&long, &ctx, &mut SessionMap::new());
        for hit in &out2.hits {
            if hit.rule_id == "business.exact" {
                assert!(!hit.excerpt.contains("_HOME]"), "左侧半截占位符应丢弃: {}", hit.excerpt);
            }
        }
    }
}
