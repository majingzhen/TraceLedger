//! Diff 脱敏：保持 `+ / - / 空格 / hunk` 结构与行数、行尾风格不变；文件头路径走路径脱敏。

use std::sync::OnceLock;

use regex::Regex;

use crate::detector::DetectCtx;
use crate::engine::{redact_path_like, redact_text, Hit, RedactedText};
use crate::session_map::SessionMap;

static HUNK_RE: OnceLock<Regex> = OnceLock::new();

fn hunk_re() -> &'static Regex {
    HUNK_RE.get_or_init(|| {
        Regex::new(r"^@@ -[0-9]+(?:,[0-9]+)? \+[0-9]+(?:,[0-9]+)? @@").expect("hunk 正则合法")
    })
}

fn merge_hits(acc: &mut Vec<Hit>, incoming: Vec<Hit>) {
    for hit in incoming {
        if let Some(existing) = acc
            .iter_mut()
            .find(|h| h.rule_id == hit.rule_id && h.placeholder == hit.placeholder)
        {
            existing.count += hit.count;
        } else {
            acc.push(hit);
        }
    }
}

fn redact_path_part(part: &str, ctx: &DetectCtx, map: &mut SessionMap) -> RedactedText {
    redact_path_like(part, ctx, map)
}

fn process_line(line: &str, ctx: &DetectCtx, map: &mut SessionMap, in_hunk: bool) -> RedactedText {
    // 1. hunk 头：保留 `@@ -a,b +c,d @@` 段，尾部 context 走 redact_text
    if line.starts_with("@@") {
        if let Some(m) = hunk_re().find(line) {
            let prefix = &line[..m.end()];
            let rest = &line[m.end()..];
            if rest.is_empty() {
                return RedactedText {
                    text: prefix.to_string(),
                    hits: Vec::new(),
                };
            }
            let redacted = redact_text(rest, ctx, map);
            return RedactedText {
                text: format!("{}{}", prefix, redacted.text),
                hits: redacted.hits,
            };
        }
    }

    if !in_hunk {
        // 2. diff --git 文件头：两个路径分别走路径脱敏
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let tokens: Vec<&str> = rest.split(' ').collect();
            let mut out = String::from("diff --git ");
            let mut hits = Vec::new();
            for (i, token) in tokens.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                let red = redact_path_part(token, ctx, map);
                out.push_str(&red.text);
                merge_hits(&mut hits, red.hits);
            }
            return RedactedText { text: out, hits };
        }
        // 3. --- / +++ 文件头：路径部分走路径脱敏，制表符后的时间戳保持原样
        for prefix in ["--- ", "+++ "] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let (path_part, tail) = match rest.split_once('\t') {
                    Some((p, t)) => (p, Some(t)),
                    None => (rest, None),
                };
                let red = redact_path_part(path_part, ctx, map);
                let mut text = format!("{}{}", prefix, red.text);
                if let Some(tail) = tail {
                    text.push('\t');
                    text.push_str(tail);
                }
                return RedactedText {
                    text,
                    hits: red.hits,
                };
            }
        }
        // 4. rename / copy 文件头
        for prefix in ["rename from ", "rename to ", "copy from ", "copy to "] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let red = redact_path_part(rest, ctx, map);
                return RedactedText {
                    text: format!("{}{}", prefix, red.text),
                    hits: red.hits,
                };
            }
        }
    }

    // 5. hunk 内容行：保留首字符，其余走 redact_text
    let mut chars = line.chars();
    if let Some(first) = chars.next() {
        if matches!(first, '+' | '-' | ' ') {
            let rest = &line[first.len_utf8()..];
            let redacted = redact_text(rest, ctx, map);
            return RedactedText {
                text: format!("{}{}", first, redacted.text),
                hits: redacted.hits,
            };
        }
    }

    // 6. index / new file mode / Binary files / \ No newline 等：保持结构，套文本规则
    redact_text(line, ctx, map)
}

/// 脱敏统一 diff 文本：行数不变，保留 `\n` / `\r\n` 与末尾是否换行。
pub fn redact_diff(diff_text: &str, ctx: &DetectCtx, map: &mut SessionMap) -> RedactedText {
    let mut out = String::with_capacity(diff_text.len() + 16);
    let mut hits: Vec<Hit> = Vec::new();
    let mut in_hunk = false;
    let mut pos = 0usize;
    while pos < diff_text.len() {
        let rest = &diff_text[pos..];
        let (content, ending, consumed) = match rest.find('\n') {
            Some(i) => {
                let core_end = if i > 0 && rest.as_bytes()[i - 1] == b'\r' {
                    i - 1
                } else {
                    i
                };
                (&rest[..core_end], &rest[core_end..i + 1], i + 1)
            }
            None => (rest, "", rest.len()),
        };
        if content.starts_with("@@") && hunk_re().is_match(content) {
            in_hunk = true;
        }
        if content.starts_with("diff --git ") {
            in_hunk = false;
        }
        let processed = process_line(content, ctx, map, in_hunk);
        out.push_str(&processed.text);
        out.push_str(ending);
        merge_hits(&mut hits, processed.hits);
        pos += consumed;
    }
    RedactedText { text: out, hits }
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

    const SAMPLE: &str = concat!(
        "diff --git a/src/星海银行/adapter.ts b/src/星海银行/adapter.ts\n",
        "index 1a2b3c4..5d6e7f8 100644\n",
        "--- a/src/星海银行/adapter.ts\n",
        "+++ b/src/星海银行/adapter.ts\n",
        "@@ -1,4 +1,4 @@ fn 星海银行登录()\n",
        " context line 正常文本\n",
        "-  phone 13812345678 old\n",
        "+  phone 13900001111 new\n",
        "+  file /Users/alex/x/y\n",
    );

    #[test]
    fn structure_lines_and_crlf_preserved() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let out = redact_diff(SAMPLE, &ctx, &mut map);
        let in_lines: Vec<&str> = SAMPLE.split('\n').collect();
        let out_lines: Vec<&str> = out.text.split('\n').collect();
        assert_eq!(in_lines.len(), out_lines.len(), "行数不变");
        // 文件头路径段脱敏
        assert_eq!(
            out_lines[0],
            "diff --git a/src/[CLIENT_1]/adapter.ts b/src/[CLIENT_1]/adapter.ts"
        );
        assert_eq!(out_lines[1], "index 1a2b3c4..5d6e7f8 100644");
        assert_eq!(out_lines[2], "--- a/src/[CLIENT_1]/adapter.ts");
        assert_eq!(out_lines[3], "+++ b/src/[CLIENT_1]/adapter.ts");
        // hunk 头保留 @@ 段，尾部 context 脱敏
        assert_eq!(
            out_lines[4],
            "@@ -1,4 +1,4 @@ fn [CLIENT_1]登录()"
        );
        assert_eq!(out_lines[5], " context line 正常文本");
        // 首字符 + / - 保留，手机与用户段替换
        assert!(out_lines[6].starts_with("-  phone [PHONE_1] old"));
        assert!(out_lines[7].starts_with("+  phone [PHONE_2] new"));
        assert_eq!(out_lines[8], "+  file /Users/[USER_HOME]/x/y");
        // 统计不变：增 2 行、删 1 行
        let added = out.text.lines().filter(|l| l.starts_with('+') && !l.starts_with("+++")).count();
        let removed = out.text.lines().filter(|l| l.starts_with('-') && !l.starts_with("---")).count();
        assert_eq!((added, removed), (2, 1));

        // 二次脱敏完全一致且 0 命中
        let again = redact_diff(&out.text, &ctx, &mut map);
        assert_eq!(again.text, out.text);
        assert!(again.hits.is_empty());
    }

    #[test]
    fn crlf_and_no_trailing_newline_preserved() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let diff = "diff --git a/x b/x\r\n--- a/x\r\n+++ b/x\r\n@@ -1 +1 @@\r\n-old 13812345678\r\n+new /home/alex/p";
        let out = redact_diff(diff, &ctx, &mut map);
        assert!(out.text.contains("\r\n"), "CRLF 保留：{:?}", out.text);
        assert_eq!(out.text.matches("\r\n").count(), 5);
        assert!(out.text.ends_with("+new /home/[USER_HOME]/p"));
        assert_eq!(out.text.matches('\n').count(), diff.matches('\n').count());
        let again = redact_diff(&out.text, &ctx, &mut SessionMap::new());
        assert_eq!(again.text, out.text);
    }

    #[test]
    fn header_variants_are_redacted() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let diff = "diff --git a/old.txt b/new.txt\n\
old mode 100644\n\
new mode 100755\n\
similarity index 90%\n\
rename from docs/青禾计划/旧.md\n\
rename to docs/青禾计划/新.md\n\
copy from src/a.java\n\
copy to src/星海银行/a.java\n\
Binary files a/星海银行/x.png and b/星海银行/x.png differ\n\
--- a/星海银行/x.bin\t2026-12-24 10:00:00\n\
+++ b/星海银行/x.bin\t2026-12-24 10:01:00\n";
        let out = redact_diff(diff, &ctx, &mut map).text;
        assert_eq!(
            out,
            "diff --git a/old.txt b/new.txt\n\
old mode 100644\n\
new mode 100755\n\
similarity index 90%\n\
rename from docs/[BIZ_1]/旧.md\n\
rename to docs/[BIZ_1]/新.md\n\
copy from src/a.java\n\
copy to src/[CLIENT_1]/a.java\n\
Binary files a/[CLIENT_1]/x.png and b/[CLIENT_1]/x.png differ\n\
--- a/[CLIENT_1]/x.bin\t2026-12-24 10:00:00\n\
+++ b/[CLIENT_1]/x.bin\t2026-12-24 10:01:00\n"
        );
        // 再次脱敏幂等
        let again = redact_diff(&out, &ctx, &mut SessionMap::new());
        assert_eq!(again.text, out);
        assert!(again.hits.is_empty());
    }

    #[test]
    fn internal_profile_keeps_business_in_diff() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Internal);
        let mut map = SessionMap::new();
        let diff = "diff --git a/src/星海银行/a.ts b/src/星海银行/a.ts\n\
--- a/src/星海银行/a.ts\n\
+++ b/src/星海银行/a.ts\n\
@@ -1 +1 @@\n\
-x 13812345678\n\
+x /Users/alex/星海银行\n";
        let out = redact_diff(diff, &ctx, &mut map).text;
        assert!(out.contains("a/src/星海银行/a.ts"));
        assert!(out.contains("-x [PHONE_1]"));
        assert!(out.contains("+x /Users/[USER_HOME]/星海银行"));
    }

    #[test]
    fn empty_and_plain_text_fallback() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let mut map = SessionMap::new();
        let empty = redact_diff("", &ctx, &mut map);
        assert_eq!(empty.text, "");
        assert!(empty.hits.is_empty());
        let odd = redact_diff("unexpected 13812345678 line", &ctx, &mut map);
        assert_eq!(odd.text, "unexpected [PHONE_1] line");
    }
}
