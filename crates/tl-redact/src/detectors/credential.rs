//! Credential 检测器：sk- 密钥、AKIA 云密钥、Bearer token、PEM 私钥块、环境变量赋值。

use std::sync::OnceLock;

use regex::Regex;

use crate::detector::{next_char, prev_char, DetectCtx, Detector};
use crate::detectors::cached_regex;
use crate::span::{CategoryId, PlaceholderType, RawSpan};
use crate::util::is_placeholder;

const ENV_KEYWORDS: [&str; 9] = [
    "SECRET",
    "TOKEN",
    "PASSWORD",
    "PASSWD",
    "API_KEY",
    "APIKEY",
    "ACCESS_KEY",
    "PRIVATE_KEY",
    "SECRET_KEY",
];

pub struct CredentialDetector;

impl Detector for CredentialDetector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
        let mut out = Vec::new();
        if ctx.rule_enabled("cred.sk_key").is_some() {
            detect_sk_keys(text, &mut out);
        }
        if ctx.rule_enabled("cred.aws_akia").is_some() {
            detect_akia(text, &mut out);
        }
        if ctx.rule_enabled("cred.bearer").is_some() {
            detect_bearer(text, &mut out);
        }
        if ctx.rule_enabled("cred.pem_private_key").is_some() {
            detect_pem(text, &mut out);
        }
        if ctx.rule_enabled("cred.env_assignment").is_some() {
            detect_env_assignments(text, &mut out);
        }
        out
    }
}

fn push(out: &mut Vec<RawSpan>, start: usize, end: usize, rule_id: &str) {
    out.push(RawSpan::new(
        start,
        end,
        CategoryId::Credential,
        rule_id,
        PlaceholderType::Secret,
    ));
}

fn detect_sk_keys(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"sk-[A-Za-z0-9_-]{16,}");
    for m in re.find_iter(text) {
        if let Some(c) = prev_char(text, m.start()) {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                continue;
            }
        }
        push(out, m.start(), m.end(), "cred.sk_key");
    }
}

fn detect_akia(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"AKIA[0-9A-Z]{16}");
    for m in re.find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        if next_char(text, m.end()).is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        push(out, m.start(), m.end(), "cred.aws_akia");
    }
}

fn detect_bearer(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"(?i)bearer\s+([A-Za-z0-9._~+/=-]{8,})");
    for caps in re.captures_iter(text) {
        let Some(token) = caps.get(1) else { continue };
        if is_placeholder(token.as_str()) {
            continue;
        }
        push(out, token.start(), token.end(), "cred.bearer");
    }
}

fn detect_pem(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(
        &RE,
        r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
    );
    for m in re.find_iter(text) {
        push(out, m.start(), m.end(), "cred.pem_private_key");
    }
}

fn detect_env_assignments(text: &str, out: &mut Vec<RawSpan>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = cached_regex(&RE, r"^[ \t]*([A-Za-z_][A-Za-z0-9_]*)[ \t]*=[ \t]*");
    let mut line_start = 0usize;
    for raw_line in text.split_inclusive('\n') {
        let mut line = raw_line;
        if let Some(stripped) = line.strip_suffix('\n') {
            line = stripped;
        }
        if let Some(stripped) = line.strip_suffix('\r') {
            line = stripped;
        }
        if let Some(caps) = re.captures(line) {
            let key = &caps[1];
            let upper = key.to_ascii_uppercase();
            if ENV_KEYWORDS.iter().any(|kw| upper.ends_with(kw)) {
                let value_start = caps.get(0).map(|m| m.end()).unwrap_or(line.len());
                let mut value_end = line.len();
                let bytes = line.as_bytes();
                while value_end > value_start && matches!(bytes[value_end - 1], b' ' | b'\t') {
                    value_end -= 1;
                }
                if value_end > value_start {
                    let value = &line[value_start..value_end];
                    if !is_placeholder(value) {
                        push(
                            out,
                            line_start + value_start,
                            line_start + value_end,
                            "cred.env_assignment",
                        );
                    }
                }
            }
        }
        line_start += raw_line.len();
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
        redact_text(text, &ctx, &mut SessionMap::new()).text
    }

    #[test]
    fn sk_key_min_length_and_placeholder() {
        // 总长 20（sk- + 17）命中；总长 19（sk- + 16 形态但字符不足）不命中
        let ok = format!("KEY=sk-{}", "a".repeat(17));
        assert_eq!(run(&ok), "KEY=[SECRET_1]");
        let short = format!("sk-{}", "a".repeat(15));
        assert_eq!(run(&short), short);
        // 前缀紧邻字母时不命中（避免截断单词内片段）
        let embedded = format!("task-sk-{}", "a".repeat(17));
        assert_eq!(run(&embedded), embedded);
        let key = format!("token: sk-{}", "A1b2_-".repeat(4));
        assert!(run(&key).contains("[SECRET_1]"));
        assert!(!run(&key).contains("A1b2_-"));
    }

    #[test]
    fn akia_key() {
        assert_eq!(run("aws=AKIAIOSFODNN7EXAMPLE;"), "aws=[SECRET_1];");
        assert_eq!(run("AKIAIOSFODNN7EXAMPL"), "AKIAIOSFODNN7EXAMPL");
        assert_eq!(run("XAKIAIOSFODNN7EXAMPLE"), "XAKIAIOSFODNN7EXAMPLE");
    }

    #[test]
    fn bearer_token_keeps_prefix() {
        let out = run("Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig");
        assert_eq!(out, "Authorization: Bearer [SECRET_1]");
        // 小写 bearer 前缀保留原样
        let lower = run("bearer abcdefgh12345");
        assert_eq!(lower, "bearer [SECRET_1]");
        // 不足 8 位不命中
        assert_eq!(run("Bearer short"), "Bearer short");
        // 幂等
        assert_eq!(run(&out), out);
    }

    #[test]
    fn pem_block_is_single_placeholder() {
        let pem = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA\nabc123==\n-----END RSA PRIVATE KEY-----\nafter";
        let out = run(pem);
        assert_eq!(out, "before\n[SECRET_1]\nafter");
        assert!(!out.contains("-----BEGIN"));
        assert!(!out.contains("MIIEpAIBAAKCAQEA"));
        assert_eq!(run(&out), out);

        let ec = "-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----";
        assert_eq!(run(ec), "[SECRET_1]");
        let plain = "-----BEGIN PRIVATE KEY-----\nBBBB\n-----END PRIVATE KEY-----";
        assert_eq!(run(plain), "[SECRET_1]");
    }

    #[test]
    fn env_assignment_only_replaces_value() {
        assert_eq!(run("DB_PASSWORD=s3cret"), "DB_PASSWORD=[SECRET_1]");
        assert_eq!(run("APP_NAME=demo"), "APP_NAME=demo");
        assert_eq!(run("password = \"x\""), "password = [SECRET_1]");
        assert_eq!(run("  export_key: no"), "  export_key: no");
        assert_eq!(
            run("  API_KEY = abcdef123456  \nNEXT=1"),
            "  API_KEY = [SECRET_1]  \nNEXT=1"
        );
        // 仅行首键名生效；普通文本中的 password= 不按赋值规则处理
        assert_eq!(run("说明 password=abc"), "说明 password=abc");
        // 空值不替换
        assert_eq!(run("PASSWORD="), "PASSWORD=");
        // 幂等
        assert_eq!(run("DB_PASSWORD=[SECRET_1]"), "DB_PASSWORD=[SECRET_1]");
        // TOKEN / SECRET / ACCESS_KEY 等关键字
        assert_eq!(run("JWT_TOKEN=tok123"), "JWT_TOKEN=[SECRET_1]");
        assert_eq!(run("MY_SECRET=v"), "MY_SECRET=[SECRET_1]");
        assert_eq!(run("ACCESS_KEY = a"), "ACCESS_KEY = [SECRET_1]");
        assert_eq!(run("OPENAI_APIKEY=zzz"), "OPENAI_APIKEY=[SECRET_1]");
        assert_eq!(run("TOKENIZER=x"), "TOKENIZER=x");
        // CRLF 行尾保留
        assert_eq!(run("DB_PASSWORD=s3cret\r\nX=1"), "DB_PASSWORD=[SECRET_1]\r\nX=1");
    }
}
