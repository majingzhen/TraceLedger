//! 路径身份检测器：仅替换家目录的用户名段（保留前缀与分隔符方向）。

use std::sync::OnceLock;

use regex::Regex;

use crate::detector::{DetectCtx, Detector};
use crate::detectors::cached_regex;
use crate::span::{CategoryId, PlaceholderType, RawSpan};

const USER_HOME_PLACEHOLDER: &str = "[USER_HOME]";

pub struct PathIdentityDetector;

/// 普通工作交付需要移除本机绝对路径。独立于轨迹导出的用户名处理规则。
pub fn local_paths(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    static LOCAL: OnceLock<Regex> = OnceLock::new();
    let pattern = cached_regex(
        &LOCAL,
        r#"(?i)(?:^|[^a-z0-9/])((?:file:///|[a-z]:[\\/]|\\\\[^\\\s]+\\|/(?:users|home|var|tmp|private|mnt|volumes|opt|etc)/)[^\r\n\t,，。；;"“”'<>|]+)"#,
    );
    pattern
        .captures_iter(text)
        .map(|captures| {
            let path = captures.get(1).unwrap();
            path.start()..path.start() + path.as_str().trim_end().len()
        })
}

impl Detector for PathIdentityDetector {
    fn detect(&self, text: &str, ctx: &DetectCtx) -> Vec<RawSpan> {
        let mut out = Vec::new();
        if ctx.rule_enabled("path.home_dir").is_none() {
            return out;
        }
        // Windows 盘符形式：C:\Users\<name> / C:/Users/<name>（Users 不区分大小写）
        static DRIVE: OnceLock<Regex> = OnceLock::new();
        let drive = cached_regex(&DRIVE, r#"(?i)[A-Za-z]:[\\/]Users[\\/]([^\\/:"<>|\s]+)"#);
        // macOS / Linux 形式
        static UNIX: OnceLock<Regex> = OnceLock::new();
        let unix = cached_regex(&UNIX, r#"(?i)/(?:Users|home)/([^\\/:"<>|\s]+)"#);

        for caps in drive.captures_iter(text) {
            if let Some(name) = caps.get(1) {
                if name.as_str() == USER_HOME_PLACEHOLDER {
                    continue;
                }
                out.push(RawSpan::new(
                    name.start(),
                    name.end(),
                    CategoryId::PathIdentity,
                    "path.home_dir",
                    PlaceholderType::UserHome,
                ));
            }
        }
        for caps in unix.captures_iter(text) {
            if let Some(name) = caps.get(1) {
                if name.as_str() == USER_HOME_PLACEHOLDER {
                    continue;
                }
                out.push(RawSpan::new(
                    name.start(),
                    name.end(),
                    CategoryId::PathIdentity,
                    "path.home_dir",
                    PlaceholderType::UserHome,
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
    fn three_home_dir_forms() {
        assert_eq!(
            run("/Users/alex/proj/x"),
            "/Users/[USER_HOME]/proj/x"
        );
        assert_eq!(run("/home/alex/proj/x"), "/home/[USER_HOME]/proj/x");
        assert_eq!(
            run(r"C:\Users\Alex\proj\x"),
            r"C:\Users\[USER_HOME]\proj\x"
        );
        assert_eq!(run("C:/Users/Alex/proj"), "C:/Users/[USER_HOME]/proj");
        assert_eq!(
            run(r"C:\users\ALEX\proj"),
            r"C:\users\[USER_HOME]\proj"
        );
    }

    #[test]
    fn trailing_separator_optional_and_rest_preserved() {
        assert_eq!(run(r"C:\Users\Alex"), r"C:\Users\[USER_HOME]");
        assert_eq!(run("/Users/alex"), "/Users/[USER_HOME]");
        // 其余段保持原样
        assert_eq!(
            run("/Users/alex/work/2026/报告.md"),
            "/Users/[USER_HOME]/work/2026/报告.md"
        );
        // 前导空格与中文路径
        assert_eq!(
            run("  路径： /home/张三/项目/资料/文件.txt"),
            "  路径： /home/[USER_HOME]/项目/资料/文件.txt"
        );
        // 同名替换后幂等
        let once = run("/Users/alex/proj");
        assert_eq!(run(&once), once);
        assert_eq!(
            run(r"C:\Users\[USER_HOME]\proj"),
            r"C:\Users\[USER_HOME]\proj"
        );
    }

    #[test]
    fn tilde_and_non_home_paths_are_untouched() {
        assert_eq!(run("~/proj/x"), "~/proj/x");
        assert_eq!(run("~"), "~");
        assert_eq!(run("/srv/app/data"), "/srv/app/data");
        // URL 中的 /Users/<name> 由路径规则处理（用户名段替换），query 由 URL 规则剥离
        assert_eq!(
            run("https://example.com/Users/alex/repo?token=1"),
            "https://example.com/Users/[USER_HOME]/repo"
        );
    }
}
