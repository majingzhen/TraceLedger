//! 路径解析：`tl-home`、默认导出目录与原子写工具。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// `TRACELEDGER_HOME` 环境变量优先；否则系统 app data（Windows `%APPDATA%/TraceLedger`）。
pub fn tl_home_from_env() -> PathBuf {
    if let Some(v) = std::env::var_os("TRACELEDGER_HOME") {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    default_tl_home()
}

pub fn default_tl_home() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            if !appdata.is_empty() {
                return PathBuf::from(appdata).join("TraceLedger");
            }
        }
    }
    user_home()
        .map(|h| h.join(".config").join("traceledger"))
        .unwrap_or_else(|| PathBuf::from(".traceledger"))
}

/// 当前用户家目录。
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 启动时确保 `home/`、`home/cache/` 存在（不创建任何源目录）。
pub fn ensure_home_dirs(home: &Path) -> std::io::Result<()> {
    fs::create_dir_all(home.join("cache"))?;
    Ok(())
}

/// 默认导出目录：`~/Documents/TraceLedger/exports`。
pub fn default_out_dir(user_home: &Path) -> PathBuf {
    user_home.join("Documents").join("TraceLedger").join("exports")
}

pub fn resolve_out_dir(settings_out_dir: Option<&str>, user_home: &Path) -> PathBuf {
    match settings_out_dir.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => default_out_dir(user_home),
    }
}

/// 原子写：写临时文件 → flush/sync → rename 覆盖。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp = parent.join(format!(".{}.tmp", name));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}
