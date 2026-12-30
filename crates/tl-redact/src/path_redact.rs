//! 路径字符串脱敏：保留盘符 / 分隔符 / 相对结构，逐段应用 path_identity + business + custom。

use crate::detector::DetectCtx;
use crate::engine::redact_path_like;
use crate::session_map::SessionMap;

/// 脱敏路径字符串（占位符不含 `/` 或 `\`）。
///
/// 示例：`src/星海银行/adapter.ts` → `src/[CLIENT_1]/adapter.ts`。
pub fn redact_path_str(path: &str, ctx: &DetectCtx, map: &mut SessionMap) -> String {
    redact_path_like(path, ctx, map).text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use tl_ir::Profile;

    fn redact(path: &str, profile: Profile) -> String {
        let rs = RuleSet::builtin().unwrap();
        let lx = Lexicon::builtin().unwrap();
        let ctx = DetectCtx::new(&rs, &lx, profile);
        let mut map = SessionMap::new();
        redact_path_str(path, &ctx, &mut map)
    }

    #[test]
    fn relative_and_separators_preserved() {
        assert_eq!(
            redact("src/星海银行/adapter.ts", Profile::Annotation),
            "src/[CLIENT_1]/adapter.ts"
        );
        assert_eq!(
            redact("src\\星海银行\\adapter.ts", Profile::Annotation),
            "src\\[CLIENT_1]\\adapter.ts"
        );
        let placeholder = redact("src/星海银行/adapter.ts", Profile::Annotation);
        let client = placeholder
            .split('/')
            .find(|seg| seg.starts_with("[CLIENT"))
            .unwrap();
        assert!(!client.contains('/') && !client.contains('\\'));
    }

    #[test]
    fn windows_drive_unc_and_chinese_spaces() {
        assert_eq!(
            redact(r"C:\Users\Alex\proj\星海银行\a.java", Profile::Annotation),
            r"C:\Users\[USER_HOME]\proj\[CLIENT_1]\a.java"
        );
        assert_eq!(
            redact(r"\\server\share\Project Aurora\报告 2026.md", Profile::Annotation),
            r"\\server\share\[BIZ_1]\报告 2026.md"
        );
        assert_eq!(
            redact("docs/青禾计划/设计 稿.docx", Profile::Annotation),
            "docs/[BIZ_1]/设计 稿.docx"
        );
        assert_eq!(
            redact("/home/alex/项目/星海银行/文件.txt", Profile::Annotation),
            "/home/[USER_HOME]/项目/[CLIENT_1]/文件.txt"
        );
    }

    #[test]
    fn internal_keeps_business_but_removes_home_user() {
        assert_eq!(
            redact(r"C:\Users\Alex\proj\星海银行\a.java", Profile::Internal),
            r"C:\Users\[USER_HOME]\proj\星海银行\a.java"
        );
    }

    #[test]
    fn idempotent() {
        let once = redact(r"C:\Users\Alex\proj\星海银行\a.java", Profile::Annotation);
        assert_eq!(redact(&once, Profile::Annotation), once);
    }
}
