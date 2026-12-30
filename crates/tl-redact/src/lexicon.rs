//! 业务词表模型、默认词表、规范化 YAML 与可复现哈希。
//!
//! 哈希对「规范化内容」计算：按文件顺序保留条目、字段固定顺序、UTF-8、LF、无注释、无多余空白。
//! 因此纯空白 / 注释 / 引号风格变化不改变哈希，而条目增删改、启停切换、类型 / 标签变化都会改变哈希。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::span::PlaceholderType;
use crate::util::{atomic_write, sha256_hex};
use crate::validate::{precheck_lexicon_value, validate_lexicon, ConfigError};

/// 内置默认词表（6 条合成示例）。
pub const DEFAULT_LEXICON_YAML: &str = include_str!("../rules/business_lexicon.default.yaml");

/// 词表文件名（位于 `<app_home>/business_lexicon.yaml`）。
pub const LEXICON_FILENAME: &str = "business_lexicon.yaml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    Exact,
    Regex,
}

impl EntryType {
    pub fn as_str(self) -> &'static str {
        match self {
            EntryType::Exact => "exact",
            EntryType::Regex => "regex",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "exact" => Some(EntryType::Exact),
            "regex" => Some(EntryType::Regex),
            _ => None,
        }
    }
}

/// 业务标签。占位符映射：CLIENT→`[CLIENT_n]`、EMP_ID→`[EMP_n]`、PROJECT/INTERNAL→`[BIZ_n]`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Label {
    #[serde(rename = "CLIENT")]
    Client,
    #[serde(rename = "PROJECT")]
    Project,
    #[serde(rename = "EMP_ID")]
    EmpId,
    #[serde(rename = "INTERNAL")]
    Internal,
}

impl Label {
    pub fn as_str(self) -> &'static str {
        match self {
            Label::Client => "CLIENT",
            Label::Project => "PROJECT",
            Label::EmpId => "EMP_ID",
            Label::Internal => "INTERNAL",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "CLIENT" => Some(Label::Client),
            "PROJECT" => Some(Label::Project),
            "EMP_ID" => Some(Label::EmpId),
            "INTERNAL" => Some(Label::Internal),
            _ => None,
        }
    }

    /// 标签到占位符类型：PROJECT 与 INTERNAL 共用 BIZ。
    pub fn placeholder_type(self) -> PlaceholderType {
        match self {
            Label::Client => PlaceholderType::Client,
            Label::Project | Label::Internal => PlaceholderType::Biz,
            Label::EmpId => PlaceholderType::Emp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexiconEntry {
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    pub content: String,
    pub label: Label,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Lexicon {
    #[serde(default)]
    pub entries: Vec<LexiconEntry>,
}

impl Lexicon {
    /// 内置默认词表（已校验）。
    pub fn builtin() -> Result<Lexicon, ConfigError> {
        Self::from_yaml(DEFAULT_LEXICON_YAML)
    }

    /// 从 YAML 文本加载：枚举字符串预检 → 反序列化 → 校验。
    pub fn from_yaml(yaml: &str) -> Result<Lexicon, ConfigError> {
        let value: serde_yaml::Value = serde_yaml::from_str(yaml)
            .map_err(|e| ConfigError::Parse(format!("词表 YAML 解析失败：{}", e)))?;
        let pre = precheck_lexicon_value(&value);
        if !pre.is_empty() {
            return Err(ConfigError::Invalid(pre));
        }
        let lexicon: Lexicon = serde_yaml::from_value(value)
            .map_err(|e| ConfigError::Parse(format!("词表结构不合法：{}", e)))?;
        let issues = validate_lexicon(&lexicon);
        if !issues.is_empty() {
            return Err(ConfigError::Invalid(issues));
        }
        Ok(lexicon)
    }

    /// 规范化 YAML（字段顺序固定：type / content / label / enabled；无注释、无多余空白）。
    pub fn to_canonical_yaml(&self) -> Result<String, ConfigError> {
        serde_yaml::to_string(self).map_err(|e| ConfigError::Parse(format!("词表序列化失败：{}", e)))
    }

    /// 规范化内容字节：每条目固定字段顺序，content 以 JSON 字符串转义，LF 换行。
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut buf = String::new();
        for entry in &self.entries {
            buf.push_str("type=");
            buf.push_str(entry.entry_type.as_str());
            buf.push_str("\tlabel=");
            buf.push_str(entry.label.as_str());
            buf.push_str("\tenabled=");
            buf.push_str(if entry.enabled { "true" } else { "false" });
            buf.push_str("\tcontent=");
            // JSON 字符串转义是确定性的，并避免换行 / 制表符造成歧义。
            let escaped = serde_json::to_string(&entry.content).unwrap_or_default();
            buf.push_str(&escaped);
            buf.push('\n');
        }
        buf.into_bytes()
    }

    /// 词表哈希：64 位小写十六进制 sha256。
    pub fn hash(&self) -> String {
        sha256_hex(&self.canonical_bytes())
    }

    /// 展示用短哈希：前 4 + `…` + 后 4。
    pub fn hash_short(&self) -> String {
        let full = self.hash();
        format!("{}…{}", &full[..4], &full[full.len() - 4..])
    }

    pub fn enabled_count(&self) -> usize {
        self.entries.iter().filter(|e| e.enabled).count()
    }
}

/// `<home>/business_lexicon.yaml`。
pub fn lexicon_path(home: &Path) -> PathBuf {
    home.join(LEXICON_FILENAME)
}

/// 读取词表文件（必须已通过校验）。
pub fn load_lexicon(path: &Path) -> Result<Lexicon, ConfigError> {
    let text = fs::read_to_string(path)
        .map_err(|e| ConfigError::Io(format!("读取词表 {} 失败：{}", path.display(), e)))?;
    Lexicon::from_yaml(&text)
}

/// 从 `home/business_lexicon.yaml` 读取；不存在时写入默认词表并返回。
pub fn load_or_init_lexicon(home: &Path) -> Result<Lexicon, ConfigError> {
    let path = lexicon_path(home);
    if path.exists() {
        load_lexicon(&path)
    } else {
        let lexicon = Lexicon::builtin()?;
        save_lexicon_to(&path, &lexicon)?;
        Ok(lexicon)
    }
}

/// 保存词表（仅全部校验通过时执行规范化格式原子写）；返回最新哈希。
pub fn save_lexicon(home: &Path, lexicon: &Lexicon) -> Result<String, ConfigError> {
    save_lexicon_to(&lexicon_path(home), lexicon)
}

/// 保存词表到指定路径；校验失败返回错误列表且不触碰磁盘。
pub fn save_lexicon_to(path: &Path, lexicon: &Lexicon) -> Result<String, ConfigError> {
    let issues = validate_lexicon(lexicon);
    if !issues.is_empty() {
        return Err(ConfigError::Invalid(issues));
    }
    let yaml = lexicon.to_canonical_yaml()?;
    atomic_write(path, yaml.as_bytes())
        .map_err(|e| ConfigError::Io(format!("写入词表 {} 失败：{}", path.display(), e)))?;
    Ok(lexicon.hash())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::ValidationIssue;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_home(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "tl_redact_lex_{}_{}_{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_lexicon_is_valid_with_six_entries() {
        let lx = Lexicon::builtin().unwrap();
        assert_eq!(lx.entries.len(), 6);
        assert_eq!(lx.enabled_count(), 5);
        let contents: Vec<&str> = lx.entries.iter().map(|e| e.content.as_str()).collect();
        assert_eq!(
            contents,
            vec![
                "星海银行",
                "Project Aurora",
                "灵图内部",
                "EMP-[0-9]{5}",
                "(?i)workmind-internal",
                "青禾计划"
            ]
        );
        assert_eq!(lx.entries[0].label, Label::Client);
        assert_eq!(lx.entries[1].label, Label::Project);
        assert_eq!(lx.entries[2].label, Label::Internal);
        assert_eq!(lx.entries[3].label, Label::EmpId);
        assert_eq!(lx.entries[3].entry_type, EntryType::Regex);
        assert!(!lx.entries[4].enabled);
        assert!(Lexicon::from_yaml(DEFAULT_LEXICON_YAML).is_ok());
    }

    #[test]
    fn unknown_label_is_reported_with_index() {
        let yaml = r#"
entries:
  - type: exact
    content: 星海银行
    label: CLIENT
    enabled: true
  - type: exact
    content: 某客户
    label: VENDOR
    enabled: true
"#;
        let err = Lexicon::from_yaml(yaml).unwrap_err();
        let issues: &[ValidationIssue] = err.issues().expect("应返回校验错误列表");
        let hit = issues.iter().find(|i| i.code == "unknown_label").unwrap();
        assert_eq!(hit.index, Some(1));
        assert_eq!(hit.field, "label");
        assert!(hit.message.contains("第 2 条"));
    }

    #[test]
    fn invalid_regex_and_unknown_type_codes() {
        let bad_regex_yaml = r#"
entries:
  - type: regex
    content: "(?<=a)b"
    label: PROJECT
    enabled: true
"#;
        let err = Lexicon::from_yaml(bad_regex_yaml).unwrap_err();
        let issues = err.issues().unwrap();
        let bad = issues.iter().find(|i| i.code == "invalid_regex").unwrap();
        assert_eq!(bad.index, Some(0));
        assert_eq!(bad.field, "content");

        let unknown_type_yaml = r#"
entries:
  - type: exact
    content: ok
    label: CLIENT
    enabled: true
  - type: fuzzy
    content: abc
    label: PROJECT
    enabled: true
"#;
        let err = Lexicon::from_yaml(unknown_type_yaml).unwrap_err();
        let issues = err.issues().unwrap();
        let unknown = issues.iter().find(|i| i.code == "unknown_type").unwrap();
        assert_eq!(unknown.index, Some(1));
        assert_eq!(unknown.field, "type");
    }

    #[test]
    fn hash_changes_on_every_field_edit() {
        let base = Lexicon::builtin().unwrap();
        let h0 = base.hash();
        assert_eq!(h0.len(), 64);
        assert!(h0.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(base.hash_short(), format!("{}…{}", &h0[..4], &h0[h0.len() - 4..]));
        // 两次加载同文件哈希一致
        assert_eq!(Lexicon::builtin().unwrap().hash(), h0);

        // 启用状态切换
        let mut toggled = base.clone();
        toggled.entries[4].enabled = true;
        assert_ne!(toggled.hash(), h0);
        // 修改内容
        let mut edited = base.clone();
        edited.entries[0].content = "星海银行上海分行".into();
        assert_ne!(edited.hash(), h0);
        // 标签变化
        let mut relabeled = base.clone();
        relabeled.entries[0].label = Label::Project;
        assert_ne!(relabeled.hash(), h0);
        // 类型变化（exact → regex）
        let mut retyped = base.clone();
        retyped.entries[0].entry_type = EntryType::Regex;
        assert_ne!(retyped.hash(), h0);
        // 新增
        let mut added = base.clone();
        added.entries.push(LexiconEntry {
            entry_type: EntryType::Exact,
            content: "示例客户".into(),
            label: Label::Client,
            enabled: true,
        });
        assert_ne!(added.hash(), h0);
        // 删除
        let mut removed = base.clone();
        removed.entries.pop();
        assert_ne!(removed.hash(), h0);
    }

    #[test]
    fn hash_ignores_comments_blank_lines_and_quote_style() {
        let base = Lexicon::builtin().unwrap();
        let same_yaml = r#"
# 顶部注释
entries:

  - type: "exact"
    content: '星海银行'
    label: "CLIENT"
    enabled: true

  # 条目间注释
  - type: exact
    content: "Project Aurora"
    label: 'PROJECT'
    enabled: true

  - type: exact
    content: "灵图内部"
    label: INTERNAL
    enabled: true
  - type: regex
    content: "EMP-[0-9]{5}"
    label: EMP_ID
    enabled: true
  - type: regex
    content: "(?i)workmind-internal"
    label: PROJECT
    enabled: false
  - type: exact
    content: 青禾计划
    label: PROJECT
    enabled: true
"#;
        let reparsed = Lexicon::from_yaml(same_yaml).unwrap();
        assert_eq!(reparsed.hash(), base.hash());
    }

    #[test]
    fn load_or_init_writes_default_and_reloads_identical() {
        let home = temp_home("init");
        let lx = load_or_init_lexicon(&home).unwrap();
        let path = lexicon_path(&home);
        assert!(path.exists());
        assert_eq!(lx.hash(), Lexicon::builtin().unwrap().hash());
        let again = load_or_init_lexicon(&home).unwrap();
        assert_eq!(lx, again);
        assert_eq!(again.hash(), lx.hash());
        // 规范化写出的文件无注释、字段顺序固定
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains('#'));
        let first = text.find("type:").unwrap();
        let content = text.find("content:").unwrap();
        let label = text.find("label:").unwrap();
        let enabled = text.find("enabled:").unwrap();
        assert!(first < content && content < label && label < enabled);
        // 保存后无残留临时文件
        let leftovers: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn save_invalid_lexicon_does_not_touch_disk() {
        let home = temp_home("invalid");
        let lx = load_or_init_lexicon(&home).unwrap();
        let path = lexicon_path(&home);
        let before = fs::read(&path).unwrap();

        let mut bad = lx.clone();
        bad.entries.push(LexiconEntry {
            entry_type: EntryType::Regex,
            content: "(?<=a)b".into(),
            label: Label::Project,
            enabled: true,
        });
        let err = save_lexicon(&home, &bad).unwrap_err();
        let issues = err.issues().expect("应返回校验错误");
        assert!(issues.iter().any(|i| i.code == "invalid_regex"));
        assert_eq!(fs::read(&path).unwrap(), before, "校验失败不得改动磁盘文件");

        // 空内容同样被拦截且不落盘
        let mut empty = lx.clone();
        empty.entries.push(LexiconEntry {
            entry_type: EntryType::Exact,
            content: "".into(),
            label: Label::Client,
            enabled: true,
        });
        assert!(save_lexicon(&home, &empty).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);

        // 校验通过才写入并返回新哈希
        let mut good = lx.clone();
        good.entries.push(LexiconEntry {
            entry_type: EntryType::Exact,
            content: "新客户".into(),
            label: Label::Client,
            enabled: true,
        });
        let new_hash = save_lexicon(&home, &good).unwrap();
        assert_eq!(new_hash, good.hash());
        assert_ne!(new_hash, lx.hash());
        assert_eq!(load_lexicon(&path).unwrap().hash(), new_hash);
        let _ = fs::remove_dir_all(&home);
    }
}
