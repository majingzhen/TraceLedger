//! 网络检测器：公网 / 私网 IPv4 分档、URL 敏感参数剥离。

use std::net::Ipv4Addr;
use std::sync::OnceLock;

use regex::Regex;

use crate::detector::{next_char, prev_char, DetectCtx, Detector};
use crate::detectors::cached_regex;
use crate::span::{CategoryId, PlaceholderType, RawSpan};

pub struct NetworkDetector;

impl Detector for NetworkDetector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
        let mut out = Vec::new();
        let public_on = ctx.rule_enabled("net.public_ipv4").is_some();
        let private_on = ctx.rule_enabled("net.private_ipv4").is_some();
        if public_on || private_on {
            static IPV4: OnceLock<Regex> = OnceLock::new();
            let re = cached_regex(&IPV4, r"(?:[0-9]{1,3}\.){3}[0-9]{1,3}");
            for m in re.find_iter(text) {
                if let Some(c) = prev_char(text, m.start()) {
                    if c.is_ascii_digit() || c == '.' || c.is_ascii_alphabetic() {
                        continue;
                    }
                }
                if let Some(c) = next_char(text, m.end()) {
                    if c.is_ascii_digit() || c == '.' || c.is_ascii_alphabetic() {
                        continue;
                    }
                }
                let Some(addr) = parse_ipv4(m.as_str()) else {
                    continue;
                };
                let (rule_id, enabled) = classify_ipv4(addr);
                let Some(rule_id) = rule_id else { continue };
                if !enabled {
                    continue;
                }
                let active = if rule_id == "net.public_ipv4" {
                    public_on
                } else {
                    private_on
                };
                if !active {
                    continue;
                }
                out.push(RawSpan::new(
                    m.start(),
                    m.end(),
                    CategoryId::Network,
                    rule_id,
                    PlaceholderType::Ip,
                ));
            }
        }
        if ctx.rule_enabled("net.url_sensitive_parts").is_some() {
            static URL: OnceLock<Regex> = OnceLock::new();
            let re = cached_regex(&URL, r#"https?://[^\s"'<>]+"#);
            for m in re.find_iter(text) {
                let url = m.as_str();
                if strip_url(url) != url {
                    out.push(RawSpan::new(
                        m.start(),
                        m.end(),
                        CategoryId::Network,
                        "net.url_sensitive_parts",
                        PlaceholderType::None,
                    ));
                }
            }
        }
        out
    }
}

fn parse_ipv4(s: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: u16 = p.parse().ok()?;
        if v > 255 {
            return None;
        }
        octets[i] = v as u8;
    }
    Some(Ipv4Addr::from(octets))
}

/// 返回 (规则 id, 是否存在对应规则)。回环 127/8 与 0.0.0.0 两档均保留（None）。
fn classify_ipv4(addr: Ipv4Addr) -> (Option<&'static str>, bool) {
    let o = addr.octets();
    if o == [0, 0, 0, 0] || o[0] == 127 {
        return (None, false);
    }
    let private = o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 169 && o[1] == 254);
    if private {
        (Some("net.private_ipv4"), true)
    } else {
        (Some("net.public_ipv4"), true)
    }
}

/// 剥离 URL 中的 userinfo、query 与 fragment，保留 scheme / host / port / path。
pub fn strip_url(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let scheme = &url[..scheme_end];
    let rest = &url[scheme_end + 3..];
    let auth_end = rest
        .find(|c| c == '/' || c == '?' || c == '#')
        .unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let after = &rest[auth_end..];
    let host_port = match authority.rfind('@') {
        Some(i) => &authority[i + 1..],
        None => authority,
    };
    let path_end = after.find(|c| c == '?' || c == '#').unwrap_or(after.len());
    let path = &after[..path_end];
    format!("{}://{}{}", scheme, host_port, path)
}

/// 单次 URL 剥离记录（偏移相对剥离后的新文本）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlStrip {
    pub orig_start: usize,
    pub orig_end: usize,
    pub stripped: String,
    pub new_start: usize,
    pub new_end: usize,
}

/// 对整段文本执行 URL 剥离，返回新文本与每个被改写 URL 在新文本中的区间。
pub fn strip_urls(text: &str) -> (String, Vec<UrlStrip>) {
    static URL: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&URL, r#"https?://[^\s"'<>]+"#);
    let mut out = String::with_capacity(text.len());
    let mut strips = Vec::new();
    let mut last = 0usize;
    for m in re.find_iter(text) {
        let url = m.as_str();
        let stripped = strip_url(url);
        if stripped == url {
            continue;
        }
        out.push_str(&text[last..m.start()]);
        let new_start = out.len();
        out.push_str(&stripped);
        let new_end = out.len();
        strips.push(UrlStrip {
            orig_start: m.start(),
            orig_end: m.end(),
            stripped,
            new_start,
            new_end,
        });
        last = m.end();
    }
    out.push_str(&text[last..]);
    (out, strips)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::redact_text;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use crate::session_map::SessionMap;
    use tl_ir::Profile;

    fn run_profile(text: &str, profile: Profile) -> String {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, profile);
        redact_text(text, &ctx, &mut SessionMap::new()).text
    }

    fn run(text: &str) -> String {
        run_profile(text, Profile::Annotation)
    }

    #[test]
    fn public_ip_both_profiles_and_private_only_annotation() {
        assert_eq!(run("dns 8.8.8.8 结束"), "dns [IP_1] 结束");
        assert_eq!(
            run_profile("dns 8.8.8.8 结束", Profile::Internal),
            "dns [IP_1] 结束"
        );
        assert_eq!(
            run("server 203.0.113.5:8080 ok"),
            "server [IP_1]:8080 ok"
        );
        assert_eq!(run("内网 192.168.1.10:8080"), "内网 [IP_1]:8080");
        assert_eq!(run("内网 10.0.0.5 与 172.16.3.4 与 169.254.1.2"), "内网 [IP_1] 与 [IP_2] 与 [IP_3]");
        // internal：私网 / 链路本地保留
        assert_eq!(
            run_profile("内网 192.168.1.10:8080", Profile::Internal),
            "内网 192.168.1.10:8080"
        );
        assert_eq!(run_profile("10.0.0.5 172.16.3.4 169.254.1.2", Profile::Internal), "10.0.0.5 172.16.3.4 169.254.1.2");
        // 回环与 0.0.0.0 两档均保留
        for profile in [Profile::Annotation, Profile::Internal] {
            assert_eq!(run_profile("127.0.0.1 和 0.0.0.0", profile), "127.0.0.1 和 0.0.0.0");
            assert_eq!(run_profile("127.8.9.1", profile), "127.8.9.1");
        }
    }

    #[test]
    fn version_like_and_invalid_ip_are_not_matched() {
        assert_eq!(run("v1.2.3.4"), "v1.2.3.4");
        assert_eq!(run("1.2.3"), "1.2.3");
        assert_eq!(run("999.1.1.1"), "999.1.1.1");
        assert_eq!(run("256.1.1.1"), "256.1.1.1");
        assert_eq!(run("1.2.3.4.5"), "1.2.3.4.5");
        // 紧邻字母 / 数字不命中
        assert_eq!(run("ip8.8.8.8"), "ip8.8.8.8");
        assert_eq!(run("8.8.8.8x"), "8.8.8.8x");
    }

    #[test]
    fn ip_numbering_follows_appearance_order() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = redact_text("8.8.8.8 then 1.1.1.1 then 8.8.8.8", &ctx, &mut SessionMap::new());
        assert_eq!(out.text, "[IP_1] then [IP_2] then [IP_1]");
    }

    #[test]
    fn url_sensitive_parts_are_stripped() {
        assert_eq!(
            run("https://u:p@api.example.com/v1?token=abc&x=1#frag"),
            "https://api.example.com/v1"
        );
        assert_eq!(run("http://localhost:5173/?a=1"), "http://localhost:5173/");
        assert_eq!(
            run("see https://api.example.com/a/b then"),
            "see https://api.example.com/a/b then"
        );
        assert_eq!(run("https://api.example.com/v1#frag"), "https://api.example.com/v1");
        assert_eq!(run("https://api.example.com?x=1"), "https://api.example.com");
        assert_eq!(run("http://user@host:8080/p/q?x=1#y"), "http://host:8080/p/q");
        // 已剥离 URL 再次脱敏幂等且无新命中
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let once = redact_text("x https://u:p@api.example.com/v1?token=abc#f", &ctx, &mut SessionMap::new());
        assert_eq!(once.text, "x https://api.example.com/v1");
        let two = redact_text(&once.text, &ctx, &mut SessionMap::new());
        assert_eq!(two.text, once.text);
        assert!(two.hits.is_empty());
    }

    #[test]
    fn url_hits_counted_without_placeholder() {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = redact_text(
            "a https://api.example.com/v1?token=abc b https://u:p@api.example.com/x#y",
            &ctx,
            &mut SessionMap::new(),
        );
        assert_eq!(out.hits.len(), 1);
        let h = &out.hits[0];
        assert_eq!(h.category, CategoryId::Network);
        assert_eq!(h.rule_id, "net.url_sensitive_parts");
        assert_eq!(h.placeholder, "");
        assert_eq!(h.count, 2);
        assert!(h.excerpt.contains("https://api.exa"));
        assert!(h.excerpt.chars().count() <= 40);
        assert!(!h.excerpt.contains("token=abc"));
        assert!(!h.excerpt.contains("u:p"));
    }
}
