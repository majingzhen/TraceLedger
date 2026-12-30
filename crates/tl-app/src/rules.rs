//! 规则集 / 词表只读服务与词表编辑保存（供 IPC 与预检共用）。

use std::fs;
use std::path::Path;

/// 交付的最终版本检查与发布共用读锁，避免词表保存穿插在两步之间。
pub(crate) static LEXICON_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());

use chrono::{DateTime, Local, Utc};
use tl_redact::{lexicon_path, validate_lexicon, Lexicon, LexiconEntry, RuleSet};

use crate::dto::{
    ApiError, CategoryDto, LexiconDto, ParseLexiconResult, RulesetSummaryDto, ValidationIssueDto,
};

/// 展示版本号：规则集 YAML 中为 `1.3.0`，界面与 manifest 统一为 `v1.3.0`。
pub fn display_ruleset_version(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('v') || t.starts_with('V') {
        t.to_string()
    } else {
        format!("v{}", t)
    }
}

pub struct LoadedLexicon {
    pub lexicon: Lexicon,
    pub exists: bool,
    pub mtime: Option<DateTime<Utc>>,
}

/// 读取生效词表：文件存在则严格校验（损坏/非法即报错）；不存在时使用内置词表且**不写盘**。
pub fn load_active_lexicon(home: &Path) -> Result<LoadedLexicon, String> {
    let path = lexicon_path(home);
    if path.exists() {
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("读取词表文件失败：{}", e))?;
        let lexicon = Lexicon::from_yaml(&text).map_err(|e| format!("词表校验失败：{}", e))?;
        let mtime = fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|t| DateTime::<Utc>::from(t));
        Ok(LoadedLexicon {
            lexicon,
            exists: true,
            mtime,
        })
    } else {
        let lexicon = Lexicon::builtin().map_err(|e| format!("内置词表加载失败：{}", e))?;
        Ok(LoadedLexicon {
            lexicon,
            exists: false,
            mtime: None,
        })
    }
}

pub fn format_local_minute(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string()
}

fn mtime_of(path: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(|t| DateTime::<Utc>::from(t))
}

pub fn lexicon_dto(home: &Path) -> LexiconDto {
    let path = lexicon_path(home);
    let path_str = path.to_string_lossy().into_owned();
    if path.exists() {
        let mtime = mtime_of(&path).map(format_local_minute);
        match fs::read_to_string(&path).map_err(|e| format!("读取词表文件失败：{}", e)).and_then(|text| {
            Lexicon::from_yaml(&text).map_err(|e| format!("词表校验失败：{}", e))
        }) {
            Ok(lx) => LexiconDto {
                path: path_str,
                exists: true,
                valid: true,
                error: None,
                hash: lx.hash(),
                hash_short: lx.hash_short(),
                total: lx.entries.len(),
                enabled: lx.enabled_count(),
                entries: lx.entries,
                mtime,
            },
            Err(err) => LexiconDto {
                path: path_str,
                exists: true,
                valid: false,
                error: Some(err),
                hash: String::new(),
                hash_short: "—".to_string(),
                entries: Vec::new(),
                total: 0,
                enabled: 0,
                mtime,
            },
        }
    } else {
        match Lexicon::builtin() {
            Ok(lx) => LexiconDto {
                path: path_str,
                exists: false,
                valid: true,
                error: None,
                hash: lx.hash(),
                hash_short: lx.hash_short(),
                total: lx.entries.len(),
                enabled: lx.enabled_count(),
                entries: lx.entries,
                mtime: None,
            },
            Err(e) => LexiconDto {
                path: path_str,
                exists: false,
                valid: false,
                error: Some(format!("内置词表加载失败：{}", e)),
                hash: String::new(),
                hash_short: "—".to_string(),
                entries: Vec::new(),
                total: 0,
                enabled: 0,
                mtime: None,
            },
        }
    }
}

pub fn ruleset_summary(home: &Path) -> Result<RulesetSummaryDto, ApiError> {
    let ruleset = RuleSet::builtin()
        .map_err(|e| ApiError::new("RULESET_INVALID", format!("内置规则集加载失败：{}", e)))?;
    let lex = lexicon_dto(home);
    Ok(RulesetSummaryDto {
        ruleset_version: display_ruleset_version(&ruleset.ruleset_version),
        ruleset_raw_version: ruleset.ruleset_version.clone(),
        categories: ruleset
            .categories
            .iter()
            .map(|c| CategoryDto {
                id: c.id.as_str().to_string(),
                name: c.name.clone(),
                description: c.description.clone(),
                examples: c.examples.clone(),
            })
            .collect(),
        rules_count: ruleset.rules.len(),
        lexicon_hash: lex.hash.clone(),
        lexicon_hash_short: lex.hash_short.clone(),
        lexicon_entries: lex.total,
        lexicon_enabled: lex.enabled,
        lexicon_valid: lex.valid,
        lexicon_error: lex.error.clone(),
        lexicon_mtime: lex.mtime.clone(),
    })
}

pub fn save_lexicon_entries(home: &Path, entries: Vec<LexiconEntry>) -> Result<LexiconDto, ApiError> {
    let lexicon = Lexicon { entries };
    let issues = validate_lexicon(&lexicon);
    if !issues.is_empty() {
        let msg: Vec<String> = issues.iter().map(|i| i.message.clone()).collect();
        return Err(ApiError::new("LEXICON_INVALID", format!("词表校验失败：{}", msg.join("；")))
            .with_detail(msg.join("\n"))
            .with_issues(issues.iter().map(ValidationIssueDto::from).collect()));
    }
    let _guard = LEXICON_LOCK.write().map_err(|_| ApiError::new("LEXICON_SAVE_FAILED", "词表暂时不可写"))?;
    tl_redact::save_lexicon(home, &lexicon)
        .map_err(|e| ApiError::new("LEXICON_SAVE_FAILED", format!("保存词表失败：{}", e)))?;
    Ok(lexicon_dto(home))
}

pub fn parse_lexicon_yaml_text(yaml: &str) -> ParseLexiconResult {
    match Lexicon::from_yaml(yaml) {
        Ok(lx) => ParseLexiconResult {
            valid: true,
            hash: Some(lx.hash()),
            entries: lx.entries,
            error: None,
            issues: Vec::new(),
        },
        Err(e) => {
            let issues: Vec<ValidationIssueDto> = e
                .issues()
                .map(|list| list.iter().map(ValidationIssueDto::from).collect())
                .unwrap_or_default();
            ParseLexiconResult {
                valid: false,
                entries: Vec::new(),
                error: Some(e.to_string()),
                hash: None,
                issues,
            }
        }
    }
}

/// 允许导入/导出的词表文件扩展名。
fn is_yaml_path(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => {
            let lower = ext.to_ascii_lowercase();
            lower == "yaml" || lower == "yml"
        }
        None => false,
    }
}

/// 读取用户选择的词表 YAML 文件（只读；仅接受 `.yaml` / `.yml`，≤ 2MB，UTF-8）。
pub fn read_lexicon_file(path: &str) -> Result<String, ApiError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new("INVALID_ARGUMENT", "未选择词表文件"));
    }
    let p = Path::new(trimmed);
    if !is_yaml_path(p) {
        return Err(ApiError::new("LEXICON_READ_FAILED", "仅支持导入 .yaml 或 .yml 文件"));
    }
    let meta = fs::metadata(p).map_err(|e| {
        ApiError::new("LEXICON_READ_FAILED", format!("读取词表文件失败：{}", e))
    })?;
    if !meta.is_file() {
        return Err(ApiError::new("LEXICON_READ_FAILED", "所选路径不是文件"));
    }
    if meta.len() > 2 * 1024 * 1024 {
        return Err(ApiError::new("LEXICON_READ_FAILED", "词表文件过大（超过 2 MB）"));
    }
    fs::read_to_string(p).map_err(|e| {
        ApiError::new("LEXICON_READ_FAILED", format!("读取词表文件失败：{}", e))
    })
}

/// 把当前生效词表的规范化 YAML 写入用户选择的目标文件（仅接受 `.yaml` / `.yml`），返回实际写入路径。
pub fn write_lexicon_file(home: &Path, path: &str) -> Result<String, ApiError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(ApiError::new("INVALID_ARGUMENT", "未选择保存路径"));
    }
    let p = Path::new(trimmed);
    if !is_yaml_path(p) {
        return Err(ApiError::new(
            "LEXICON_WRITE_FAILED",
            "导出文件名需以 .yaml 或 .yml 结尾",
        ));
    }
    let text = export_lexicon_yaml_text(home)?;
    if let Some(parent) = p.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            return Err(ApiError::new("LEXICON_WRITE_FAILED", "目标目录不存在"));
        }
    }
    let _guard = LEXICON_LOCK.write().map_err(|_| ApiError::new("LEXICON_WRITE_FAILED", "词表暂时不可写"))?;
    fs::write(p, text.as_bytes()).map_err(|e| {
        ApiError::new("LEXICON_WRITE_FAILED", format!("写入词表文件失败：{}", e))
    })?;
    Ok(trimmed.to_string())
}

pub fn export_lexicon_yaml_text(home: &Path) -> Result<String, ApiError> {
    let loaded = load_active_lexicon(home).map_err(|e| ApiError::new("LEXICON_INVALID", e))?;
    loaded
        .lexicon
        .to_canonical_yaml()
        .map_err(|e| ApiError::new("LEXICON_EXPORT_FAILED", format!("导出词表 YAML 失败：{}", e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tl_redact::{EntryType, Label};

    #[test]
    fn missing_file_uses_builtin_without_writing_and_summary_matches() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let dto = lexicon_dto(&home);
        assert!(!dto.exists);
        assert!(dto.valid);
        assert!(!lexicon_path(&home).exists(), "只读查询不得创建词表文件");
        let builtin = Lexicon::builtin().unwrap();
        assert_eq!(dto.hash, builtin.hash());
        assert_eq!(dto.total, builtin.entries.len());
        assert_eq!(dto.enabled, builtin.enabled_count());
        let sum = ruleset_summary(&home).unwrap();
        assert_eq!(sum.ruleset_version, "v1.3.0");
        assert_eq!(sum.lexicon_hash, builtin.hash());
        assert_eq!(sum.categories.len(), 6);
        assert!(sum.lexicon_valid);
    }

    #[test]
    fn invalid_lexicon_file_is_reported_and_blocks_preflight() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_path_buf();
        fs::write(lexicon_path(&home), "entries:\n  - type: exact\n    content: X\n    label: CLIENT\n").unwrap();
        // YAML 缺少 entries 顶层？此内容实际合法；用非法正则构造
        fs::write(
            lexicon_path(&home),
            "entries:\n  - type: regex\n    content: \"([\"\n    label: PROJECT\n    enabled: true\n",
        )
        .unwrap();
        let dto = lexicon_dto(&home);
        assert!(!dto.valid);
        assert!(dto.error.as_deref().unwrap().contains("词表校验失败"));
        let err = load_active_lexicon(&home).err().unwrap();
        assert!(err.contains("词表校验失败"));
        let sum = ruleset_summary(&home).unwrap();
        assert!(!sum.lexicon_valid);
        assert!(sum.lexicon_error.is_some());
    }

    #[test]
    fn save_validate_roundtrip_and_yaml_parse() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_path_buf();
        let mut entries = Lexicon::builtin().unwrap().entries;
        entries.push(LexiconEntry {
            entry_type: EntryType::Exact,
            content: "新月银行".to_string(),
            label: Label::Client,
            enabled: true,
        });
        let before = lexicon_dto(&home).hash;
        let saved = save_lexicon_entries(&home, entries).unwrap();
        assert!(saved.exists && saved.valid);
        assert_ne!(saved.hash, before);
        assert!(saved.hash.len() == 64);
        let yaml = export_lexicon_yaml_text(&home).unwrap();
        assert!(yaml.contains("新月银行"));
        let parsed = parse_lexicon_yaml_text(&yaml);
        assert!(parsed.valid);
        assert_eq!(parsed.hash.as_deref(), Some(saved.hash.as_str()));
        let bad = parse_lexicon_yaml_text("entries:\n  - type: weird\n    content: x\n    label: CLIENT\n");
        assert!(!bad.valid);
        let err = save_lexicon_entries(
            &home,
            vec![LexiconEntry {
                entry_type: EntryType::Regex,
                content: "([".into(),
                label: Label::Project,
                enabled: true,
            }],
        )
        .err()
        .unwrap();
        assert_eq!(err.code, "LEXICON_INVALID");
    }

    #[test]
    fn invalid_entries_expose_structured_issues_for_save_and_import() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_path_buf();
        let entries = vec![
            LexiconEntry {
                entry_type: EntryType::Exact,
                content: "新月银行".into(),
                label: Label::Client,
                enabled: true,
            },
            LexiconEntry {
                entry_type: EntryType::Regex,
                content: "([".into(),
                label: Label::Project,
                enabled: true,
            },
        ];
        let err = save_lexicon_entries(&home, entries).err().unwrap();
        assert_eq!(err.code, "LEXICON_INVALID");
        let issues = err.issues.as_ref().expect("应携带结构化 issues");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].index, Some(1));
        assert_eq!(issues[0].field, "content");
        assert_eq!(issues[0].code, "invalid_regex");
        assert!(issues[0].message.contains("第 2 条"), "message={}", issues[0].message);
        assert!(issues[0].message.contains("正则"), "message={}", issues[0].message);
        // 校验失败不得写盘
        assert!(!lexicon_path(&home).exists());

        // 导入解析失败同样携带结构化 issues
        let yaml = "entries:\n  - type: regex\n    content: \"([\"\n    label: CLIENT\n    enabled: true\n";
        let parsed = parse_lexicon_yaml_text(yaml);
        assert!(!parsed.valid);
        assert_eq!(parsed.issues.len(), 1);
        assert_eq!(parsed.issues[0].index, Some(0));
        assert_eq!(parsed.issues[0].field, "content");
        assert!(parsed.error.as_deref().unwrap().contains("正则"));
    }

    #[test]
    fn lexicon_file_read_write_roundtrip_and_rejections() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let mut entries = Lexicon::builtin().unwrap().entries;
        entries.push(LexiconEntry {
            entry_type: EntryType::Exact,
            content: "新月银行".into(),
            label: Label::Client,
            enabled: true,
        });
        save_lexicon_entries(&home, entries).unwrap();

        let target = d.path().join("business_lexicon.yaml");
        let written = write_lexicon_file(&home, &target.to_string_lossy()).unwrap();
        assert_eq!(written, target.to_string_lossy());
        let text = read_lexicon_file(&target.to_string_lossy()).unwrap();
        assert!(text.contains("新月银行"));
        let reparsed = parse_lexicon_yaml_text(&text);
        assert!(reparsed.valid);
        assert_eq!(reparsed.hash.as_deref(), Some(lexicon_dto(&home).hash.as_str()));
        // 原样导入后哈希一致
        let saved = save_lexicon_entries(&home, reparsed.entries).unwrap();
        assert_eq!(saved.hash, reparsed.hash.unwrap());

        // 非法扩展名 / 不存在 / 目录
        let txt = d.path().join("lexicon.txt");
        fs::write(&txt, "entries: []").unwrap();
        assert_eq!(read_lexicon_file(&txt.to_string_lossy()).unwrap_err().code, "LEXICON_READ_FAILED");
        assert_eq!(
            write_lexicon_file(&home, &txt.to_string_lossy()).unwrap_err().code,
            "LEXICON_WRITE_FAILED"
        );
        assert_eq!(
            read_lexicon_file(&d.path().join("missing.yaml").to_string_lossy()).unwrap_err().code,
            "LEXICON_READ_FAILED"
        );
        assert_eq!(read_lexicon_file("   ").unwrap_err().code, "INVALID_ARGUMENT");
    }
}
