//! 归档会话（仅归档）的清单枚举与 `CollectedFile` 适配：供详情、预检、导出共用。
//!
//! 清单不落缓存，始终通过适配器 `parse` 重新枚举（只读）；文件在枚举后消失按缺失处理。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use tl_ir::{ArchiveFile, FileRole, ParseOutput, SessionRef};

use crate::collector::CollectedFile;
use crate::index::SessionEntry;
use crate::registry::AdapterRegistry;

/// 归档清单：原因 + 文件列表。
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveListing {
    pub reason: String,
    pub files: Vec<ArchiveFile>,
}

/// 通过适配器重新枚举归档会话（只读）。已可结构化解析的会话返回错误，由调用方提示重新扫描。
pub fn list_archive(registry: &AdapterRegistry, entry: &SessionEntry) -> Result<ArchiveListing, String> {
    let adapter = registry
        .get(&entry.harness)
        .ok_or_else(|| format!("未注册适配器：{}", entry.harness))?;
    let session = SessionRef {
        id: entry.id.clone(),
        harness: entry.harness.clone(),
        source_path: entry.source_path.clone(),
        started_at: entry.started_at,
        ended_at: entry.ended_at,
        title: Some(entry.title.clone()),
    };
    match adapter.parse(&session).map_err(|e| e.to_string())? {
        ParseOutput::Archived(a) => Ok(ArchiveListing {
            reason: a.reason,
            files: a.files,
        }),
        ParseOutput::Unsupported { reason } => Ok(ArchiveListing {
            reason,
            files: Vec::new(),
        }),
        ParseOutput::Parsed(_) => Err("会话已可结构化解析，请重新扫描后再操作".to_string()),
    }
}

/// 归档文件的绝对路径基准目录：目录会话取目录本身，单文件会话取所在目录。
pub fn archive_base_dir(source_path: &str) -> PathBuf {
    let p = Path::new(source_path);
    if fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false) {
        p.to_path_buf()
    } else {
        p.parent().map(|x| x.to_path_buf()).unwrap_or_else(|| p.to_path_buf())
    }
}

/// 由会话源路径与归档相对路径拼出绝对路径。
pub fn archive_abs_path(source_path: &str, rel_path: &str) -> PathBuf {
    let mut out = archive_base_dir(source_path);
    for seg in rel_path.split('/').filter(|s| !s.is_empty()) {
        out.push(seg);
    }
    out
}

/// 把归档清单转为 `CollectedFile`（相对路径、大小、sha256、不可读原因、存在状态）。
pub fn archive_collected_files(entry: &SessionEntry, files: &[ArchiveFile]) -> Vec<CollectedFile> {
    files
        .iter()
        .map(|f| {
            let abs = archive_abs_path(&entry.source_path, &f.rel_path);
            let meta = fs::metadata(&abs).ok().filter(|m| m.is_file());
            let exists = meta.is_some();
            let mtime_ms = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .map(|t| DateTime::<Utc>::from(t).timestamp_millis());
            let read_error = if f.sha256.is_none() {
                Some(f.reason.clone().unwrap_or_else(|| "文件不可读".to_string()))
            } else {
                None
            };
            CollectedFile {
                path: abs.to_string_lossy().into_owned(),
                rel_path: Some(f.rel_path.clone()),
                role: FileRole::Attachment,
                exists,
                size: Some(f.size),
                mtime_ms,
                sha256: f.sha256.clone(),
                mime: None,
                read_error,
            }
        })
        .collect()
}
