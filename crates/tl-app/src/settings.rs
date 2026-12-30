//! 应用设置（`<home>/config.json`）：默认值、损坏恢复、校验与原子保存。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tl_ir::Profile;
use tl_redact::{BigFileThreshold, BinaryPolicy};

use crate::paths::atomic_write;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_schema")]
    pub schema_version: u32,
    #[serde(default = "default_theme")]
    pub theme: Theme,
    #[serde(default)]
    pub dsh_root: Option<String>,
    #[serde(default)]
    pub workbuddy_root: Option<String>,
    #[serde(default)]
    pub codex_root: Option<String>,
    /// 仅兼容旧版本手动指定的导出目录，不能用它覆盖 Codex 日志根目录。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chatgpt_root: Option<String>,
    #[serde(default)]
    pub claude_code_root: Option<String>,
    #[serde(default)]
    pub claude_desktop_root: Option<String>,
    #[serde(default = "default_threshold")]
    pub big_file_threshold: BigFileThreshold,
    #[serde(default = "default_binary_policy")]
    pub binary_policy: BinaryPolicy,
    #[serde(default = "default_git_padding")]
    pub git_padding_minutes: u8,
    #[serde(default = "default_profile")]
    pub default_profile: Profile,
    #[serde(default)]
    pub out_dir: Option<String>,
}

fn default_schema() -> u32 {
    1
}
fn default_theme() -> Theme {
    Theme::System
}
fn default_threshold() -> BigFileThreshold {
    BigFileThreshold::Mb10
}
fn default_binary_policy() -> BinaryPolicy {
    BinaryPolicy::MetadataOnly
}
fn default_git_padding() -> u8 {
    10
}
fn default_profile() -> Profile {
    Profile::Annotation
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            theme: Theme::System,
            dsh_root: None,
            workbuddy_root: None,
            codex_root: None,
            chatgpt_root: None,
            claude_code_root: None,
            claude_desktop_root: None,
            big_file_threshold: BigFileThreshold::Mb10,
            binary_policy: BinaryPolicy::MetadataOnly,
            git_padding_minutes: 10,
            default_profile: Profile::Annotation,
            out_dir: None,
        }
    }
}

impl AppSettings {
    pub fn root_override(&self, harness: &str) -> Option<&str> {
        match harness {
            "dsh" => self.dsh_root.as_deref(),
            "workbuddy" => self.workbuddy_root.as_deref(),
            "codex" => self.codex_root.as_deref(),
            "chatgpt" => self.chatgpt_root.as_deref(),
            "claude_code" => self.claude_code_root.as_deref(),
            "claude_desktop" => self.claude_desktop_root.as_deref(),
            _ => None,
        }
        .map(str::trim)
        .filter(|s| !s.is_empty())
    }

    /// 夹取越界值：`git_padding_minutes` 夹到 0..=30；非法 `schema_version` 归 1。
    pub fn normalized(mut self) -> Self {
        self.git_padding_minutes = self.git_padding_minutes.min(30);
        self.schema_version = 1;
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.git_padding_minutes > 30 {
            return Err("git_padding_minutes 必须在 0–30 之间".to_string());
        }
        Ok(())
    }
}

pub struct SettingsStore {
    home: PathBuf,
    settings: AppSettings,
    recovered: bool,
}

pub fn settings_path(home: &Path) -> PathBuf {
    home.join("config.json")
}

impl SettingsStore {
    /// 打开（或初始化）`<home>/config.json`。损坏 JSON → 重命名为 `config.corrupt.<ts>.json` 并回退默认。
    pub fn open_at(home: &Path) -> Self {
        let _ = fs::create_dir_all(home);
        let path = settings_path(home);
        if !path.exists() {
            let settings = AppSettings::default();
            let _ = fs::write(&path, pretty_settings(&settings));
            return Self {
                home: home.to_path_buf(),
                settings,
                recovered: false,
            };
        }
        match fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<AppSettings>(&text).ok())
        {
            Some(settings) => Self {
                home: home.to_path_buf(),
                settings: settings.normalized(),
                recovered: false,
            },
            None => {
                let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S%.3f");
                let backup = home.join(format!("config.corrupt.{}.json", stamp));
                let _ = fs::rename(&path, &backup);
                let settings = AppSettings::default();
                let _ = fs::write(&path, pretty_settings(&settings));
                Self {
                    home: home.to_path_buf(),
                    settings,
                    recovered: true,
                }
            }
        }
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn recovered(&self) -> bool {
        self.recovered
    }

    /// 保存设置：越界值夹取后写入；仅写 `<home>/config.json`。
    pub fn save(&mut self, next: AppSettings) -> Result<AppSettings, String> {
        let normalized = next.normalized();
        normalized.validate()?;
        atomic_write(&settings_path(&self.home), pretty_settings(&normalized).as_bytes())
            .map_err(|e| format!("保存设置失败：{}", e))?;
        self.settings = normalized.clone();
        Ok(normalized)
    }

    pub fn reload(&mut self) -> AppSettings {
        *self = Self::open_at(&self.home);
        self.settings.clone()
    }
}

fn pretty_settings(settings: &AppSettings) -> String {
    let mut text = serde_json::to_string_pretty(settings).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_open_writes_defaults_and_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let mut store = SettingsStore::open_at(&home);
        assert!(!store.recovered());
        assert!(home.join("config.json").exists());
        let mut s = store.settings().clone();
        assert_eq!(s.big_file_threshold, BigFileThreshold::Mb10);
        assert_eq!(s.binary_policy, BinaryPolicy::MetadataOnly);
        assert_eq!(s.default_profile, Profile::Annotation);
        assert_eq!(s.git_padding_minutes, 10);
        s.git_padding_minutes = 20;
        s.theme = Theme::Dark;
        store.save(s.clone()).unwrap();

        let reopened = SettingsStore::open_at(&home);
        assert_eq!(reopened.settings().clone(), s);
        // 无残留临时文件
        let leftovers: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn corrupt_file_is_preserved_and_recovers_defaults() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("config.json"), b"{not json").unwrap();
        let store = SettingsStore::open_at(&home);
        assert!(store.recovered());
        assert_eq!(store.settings().clone(), AppSettings::default());
        let backups: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("config.corrupt."))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(backups[0].path()).unwrap(), b"{not json");
        assert!(SettingsStore::open_at(&home).settings().clone() == AppSettings::default());
    }

    #[test]
    fn out_of_range_padding_is_clamped_on_open_and_save() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("config.json"), br#"{"git_padding_minutes": 99}"#).unwrap();
        let store = SettingsStore::open_at(&home);
        assert_eq!(store.settings().git_padding_minutes, 30);

        let mut store2 = SettingsStore::open_at(&home);
        let mut s = store2.settings().clone();
        s.git_padding_minutes = 99;
        let saved = store2.save(s).unwrap();
        assert_eq!(saved.git_padding_minutes, 30);
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(home.join("config.json")).unwrap()).unwrap();
        assert_eq!(v["git_padding_minutes"], 30);
    }
}
