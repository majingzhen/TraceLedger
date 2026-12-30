//! PII 检测器：手机号、邮箱、18 位身份证、银行卡。

use std::sync::OnceLock;

use regex::Regex;

use crate::detector::{next_char, prev_char, DetectCtx, Detector};
use crate::detectors::cached_regex;
use crate::span::{CategoryId, PlaceholderType, RawSpan};

pub struct PiiDetector;

impl Detector for PiiDetector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
        let mut out = Vec::new();
        if ctx.rule_enabled("pii.phone_cn").is_some() {
            detect_phones(text, &mut out);
        }
        if ctx.rule_enabled("pii.email").is_some() {
            detect_emails(text, &mut out);
        }
        if ctx.rule_enabled("pii.id_card_cn").is_some() {
            detect_id_cards(text, &mut out);
        }
        if ctx.rule_enabled("pii.bank_card").is_some() {
            detect_bank_cards(text, &mut out);
        }
        out
    }
}

fn push(out: &mut Vec<RawSpan>, start: usize, end: usize, rule_id: &str, pt: PlaceholderType) {
    out.push(RawSpan::new(start, end, CategoryId::Pii, rule_id, pt));
}

fn detect_phones(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"1[3-9][0-9]{9}");
    for m in re.find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        if next_char(text, m.end()).is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        push(out, m.start(), m.end(), "pii.phone_cn", PlaceholderType::Phone);
    }
}

fn detect_emails(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}");
    for m in re.find_iter(text) {
        if let Some(c) = prev_char(text, m.start()) {
            // 前后不得紧邻邮箱允许字符（前侧含点号、@ 与本地部分字符）
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-' | '@') {
                continue;
            }
        }
        if let Some(c) = next_char(text, m.end()) {
            // 后侧允许句末点号与连字符，但不允许紧邻字母数字 / @ / _ / % / +
            if c.is_ascii_alphanumeric() || matches!(c, '@' | '_' | '%' | '+') {
                continue;
            }
        }
        push(out, m.start(), m.end(), "pii.email", PlaceholderType::Email);
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// GB 11643 校验：加权模 11 映射 `10X98765432`，同时校验出生日期合法性（1900–2099）。
pub(crate) fn id_card_valid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 18 {
        return false;
    }
    if !bytes[..17].iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let year: i32 = match s[6..10].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let month: u32 = match s[10..12].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let day: u32 = match s[12..14].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    if !(1900..=2099).contains(&year) || !(1..=12).contains(&month) {
        return false;
    }
    if day == 0 || day > days_in_month(year, month) {
        return false;
    }
    const WEIGHTS: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    let sum: u32 = (0..17).map(|i| (bytes[i] - b'0') as u32 * WEIGHTS[i]).sum();
    let expected = b"10X98765432"[(sum % 11) as usize] as char;
    (bytes[17] as char).to_ascii_uppercase() == expected
}

fn detect_id_cards(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(
        &RE,
        r"[1-9][0-9]{5}(?:19|20)[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}[0-9Xx]",
    );
    for m in re.find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        if next_char(text, m.end()).is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        if !id_card_valid(m.as_str()) {
            continue;
        }
        push(out, m.start(), m.end(), "pii.id_card_cn", PlaceholderType::Id);
    }
}

/// Luhn 校验（从右向左，偶数位（0-based）翻倍）。
pub(crate) fn luhn_ok(digits: &str) -> bool {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for b in digits.bytes().rev() {
        let mut d = (b - b'0') as u32;
        if double {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        double = !double;
    }
    sum % 10 == 0
}

fn detect_bank_cards(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"[0-9]{16,19}");
    for m in re.find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        if next_char(text, m.end()).is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        if !luhn_ok(m.as_str()) {
            continue;
        }
        push(out, m.start(), m.end(), "pii.bank_card", PlaceholderType::Bank);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::redact_text;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use crate::session_map::SessionMap;
    use tl_ir::Profile;

    fn run(text: &str) -> String {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        redact_text(text, &ctx, &mut map).text
    }

    #[test]
    fn phone_boundaries() {
        assert_eq!(run("联系 13812345678 谢谢"), "联系 [PHONE_1] 谢谢");
        assert_eq!(run("1381234567"), "1381234567");
        assert_eq!(run("113812345678"), "113812345678");
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = redact_text("a 13812345678 b 13900001111 c 13812345678", &ctx, &mut SessionMap::new());
        assert_eq!(out.text, "a [PHONE_1] b [PHONE_2] c [PHONE_1]");
        assert_eq!(out.hits.len(), 2);
        assert_eq!(out.hits[0].count, 2);
        let hits: Vec<&str> = out.hits.iter().map(|h| h.rule_id.as_str()).collect();
        assert_eq!(hits, vec!["pii.phone_cn", "pii.phone_cn"]);
    }

    #[test]
    fn email_boundaries() {
        assert_eq!(run("邮箱 alice@example.com，谢谢"), "邮箱 [EMAIL_1]，谢谢");
        assert_eq!(run("a@b"), "a@b");
        assert_eq!(run("联系 alice@example.com."), "联系 [EMAIL_1].");
        assert_eq!(run("(alice@example.com)"), "([EMAIL_1])");
    }

    #[test]
    fn id_card_checksum_and_date() {
        assert_eq!(run("身份证 11010519491231002X 结束"), "身份证 [ID_1] 结束");
        assert_eq!(run("11010519491231002x"), "[ID_1]");
        // 改末位 → 校验位失败
        assert_eq!(run("110105194912310021"), "110105194912310021");
        // 非法日期
        assert_eq!(run("11010519491332002X"), "11010519491332002X");
        // 非法日期 2 月 30 日
        assert_eq!(run("11010519490230002X"), "11010519490230002X");
        assert!(id_card_valid("11010519491231002X"));
        assert!(!id_card_valid("11010519491231002"));
    }

    #[test]
    fn bank_card_luhn() {
        assert_eq!(run("卡号 4111111111111111 结束"), "卡号 [BANK_1] 结束");
        assert_eq!(run("4111111111111112"), "4111111111111112");
        // 19 位 Luhn 合法号码
        let nineteen = "4111111111111111110";
        assert!(luhn_ok(nineteen));
        assert_eq!(run(&format!("19 位 {}", nineteen)), "19 位 [BANK_1]");
        // 20 位数字不命中（超长）
        let twenty = "41111111111111111100";
        assert_eq!(run(twenty), twenty);
        // 15 位不命中
        assert_eq!(run("411111111111111"), "411111111111111");
    }
}
