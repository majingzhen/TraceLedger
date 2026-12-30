//! 导出历史存储（`<home>/export_history.json`）：仅记录成功 / 失败，保留最近 100 条，原子写。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tl_ir::Profile;
use tl_redact::RedactReport;

use crate::dto::{ExportHistoryItemDto, ExportHistoryPageDto};
use crate::paths::atomic_write;

pub const HISTORY_SCHEMA_VERSION: u32 = 1;
pub const HISTORY_MAX_ENTRIES: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub time: DateTime<Utc>,
    pub session_id: String,
    pub session_title: String,
    pub job_id: String,
    #[serde(default)]
    pub job_dir: Option<String>,
    pub profile: Profile,
    /// `succeeded` | `failed`
    pub status: String,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    pub report: RedactReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportHistory {
    pub schema_version: u32,
    pub entries: Vec<HistoryEntry>,
}

impl Default for ExportHistory {
    fn default() -> Self {
        Self {
            schema_version: HISTORY_SCHEMA_VERSION,
            entries: Vec::new(),
        }
    }
}

pub fn history_path(home: &Path) -> PathBuf {
    home.join("export_history.json")
}

/// 读取历史；文件不存在或损坏 → 空历史（不抛错、不覆盖）。
pub fn load_history(home: &Path) -> ExportHistory {
    let Ok(text) = fs::read_to_string(history_path(home)) else {
        return ExportHistory::default();
    };
    match serde_json::from_str::<ExportHistory>(&text) {
        Ok(mut h) => {
            h.schema_version = HISTORY_SCHEMA_VERSION;
            h
        }
        Err(_) => ExportHistory::default(),
    }
}

pub fn save_history(home: &Path, history: &ExportHistory) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(history).map_err(|e| format!("历史序列化失败：{}", e))?;
    text.push('\n');
    fs::create_dir_all(home).map_err(|e| format!("创建目录失败：{}", e))?;
    atomic_write(&history_path(home), text.as_bytes()).map_err(|e| format!("保存导出历史失败：{}", e))
}

/// 追加一条记录；超过 100 条时丢弃最旧记录。
pub fn append_history(home: &Path, entry: HistoryEntry) -> Result<(), String> {
    let mut history = load_history(home);
    history.entries.push(entry);
    if history.entries.len() > HISTORY_MAX_ENTRIES {
        let overflow = history.entries.len() - HISTORY_MAX_ENTRIES;
        history.entries.drain(0..overflow);
    }
    save_history(home, &history)
}

/// 返回该会话最新一条记录（按追加顺序最后一条，不论成败）。
pub fn latest_for_session(home: &Path, session_id: &str) -> Option<HistoryEntry> {
    let history = load_history(home);
    history
        .entries
        .iter()
        .rev()
        .find(|e| e.session_id == session_id)
        .cloned()
}

pub fn find_by_job_id(home: &Path, job_id: &str) -> Option<HistoryEntry> {
    let history = load_history(home);
    history
        .entries
        .iter()
        .rev()
        .find(|e| e.job_id == job_id)
        .cloned()
}

/// 导出历史分页列表（时间倒序，最新在前）；目录存在性通过只读 `is_dir` 探测，不读取内容。
pub fn list_history(home: &Path, limit: usize, offset: usize) -> ExportHistoryPageDto {
    let mut all = load_history(home).entries;
    // 先反转追加顺序，再按时间稳定排序：同一时间保持较晚追加的在前
    all.reverse();
    all.sort_by(|a, b| b.time.cmp(&a.time));
    let total = all.len();
    let limit = limit.clamp(1, HISTORY_MAX_ENTRIES);
    let offset = offset.min(total);
    let entries = all
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|e| {
            let dir_exists = e
                .job_dir
                .as_deref()
                .map(|d| !d.trim().is_empty() && Path::new(d).is_dir())
                .unwrap_or(false);
            ExportHistoryItemDto {
                time: e.time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                session_id: e.session_id,
                session_title: e.session_title,
                job_id: e.job_id,
                job_dir: e.job_dir,
                profile: e.profile,
                status: e.status,
                ruleset_version: e.ruleset_version,
                lexicon_hash: e.lexicon_hash,
                dir_exists,
                error: e.error,
            }
        })
        .collect();
    ExportHistoryPageDto {
        total,
        limit,
        offset,
        entries,
    }
}

/// 清空导出历史（只重写 `export_history.json`，不删除任何产物目录）。
pub fn clear_history(home: &Path) -> Result<(), String> {
    save_history(home, &ExportHistory::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::collections::BTreeMap;
    use tl_redact::report::{ReportSummary, REPORT_SCHEMA_VERSION};
    use tl_redact::{CategoryCounts, RescanInfo, RescanStatus};

    fn report(profile: Profile) -> RedactReport {
        RedactReport {
            schema_version: REPORT_SCHEMA_VERSION,
            ruleset_version: "1.3.0".into(),
            lexicon_hash: "b".repeat(64),
            profile,
            generated_at: Utc.with_ymd_and_hms(2026, 12, 25, 10, 0, 0).unwrap(),
            summary: ReportSummary {
                total_hits: 1,
                categories: CategoryCounts {
                    pii: 1,
                    ..Default::default()
                },
            },
            samples: Vec::new(),
            heuristics: Vec::new(),
            rescan: RescanInfo {
                status: RescanStatus::Pass,
                hits: BTreeMap::new(),
            },
        }
    }

    fn entry(n: usize, session_id: &str, status: &str) -> HistoryEntry {
        HistoryEntry {
            time: Utc.with_ymd_and_hms(2026, 12, 25, 10, 0, 0).unwrap() + chrono::Duration::seconds(n as i64),
            session_id: session_id.to_string(),
            session_title: format!("会话 {}", n),
            job_id: format!("job-{}", n),
            job_dir: Some(format!("D:/out/job_{}", n)),
            profile: Profile::Annotation,
            status: status.to_string(),
            ruleset_version: "v1.3.0".into(),
            lexicon_hash: "b".repeat(64),
            report: report(Profile::Annotation),
            error: if status == "failed" {
                Some("整包复扫未通过，产物已清理".into())
            } else {
                None
            },
        }
    }

    #[test]
    fn append_success_failure_and_latest_returns_newest() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        assert!(latest_for_session(home, "s1").is_none());
        append_history(home, entry(1, "s1", "succeeded")).unwrap();
        append_history(home, entry(2, "s1", "failed")).unwrap();
        append_history(home, entry(3, "s2", "succeeded")).unwrap();
        let h = load_history(home);
        assert_eq!(h.entries.len(), 3);
        assert_eq!(h.schema_version, 1);
        let latest = latest_for_session(home, "s1").unwrap();
        assert_eq!(latest.job_id, "job-2");
        assert_eq!(latest.status, "failed");
        assert!(latest.error.is_some());
        assert_eq!(find_by_job_id(home, "job-3").unwrap().session_id, "s2");
        // 无临时文件残留
        let names: Vec<String> = fs::read_dir(home)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".tmp")), "残留临时文件：{:?}", names);
    }

    #[test]
    fn list_history_is_newest_first_paginated_and_reports_dir_exists() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let existing = d.path().join("job_1");
        fs::create_dir_all(&existing).unwrap();
        let mut e1 = entry(1, "s1", "succeeded");
        e1.job_dir = Some(existing.to_string_lossy().into_owned());
        append_history(home, e1).unwrap();
        let mut e2 = entry(2, "s1", "failed");
        e2.job_dir = None;
        append_history(home, e2).unwrap();
        let e3 = entry(3, "s2", "succeeded");
        append_history(home, e3).unwrap(); // job_dir 不存在

        let page = list_history(home, 2, 0);
        assert_eq!(page.total, 3);
        assert_eq!(page.limit, 2);
        assert_eq!(page.offset, 0);
        assert_eq!(page.entries.len(), 2);
        // 时间倒序：job-3 在 job-2 前，同一时间以后再追加优先
        assert_eq!(page.entries[0].job_id, "job-3");
        assert!(!page.entries[0].dir_exists);
        assert_eq!(page.entries[1].job_id, "job-2");
        assert!(!page.entries[1].dir_exists);
        assert_eq!(page.entries[1].error.as_deref(), Some("整包复扫未通过，产物已清理"));

        let page2 = list_history(home, 2, 2);
        assert_eq!(page2.entries.len(), 1);
        assert_eq!(page2.entries[0].job_id, "job-1");
        assert!(page2.entries[0].dir_exists);
        assert!(page2.entries[0].time.ends_with('Z'));
        // 越界 offset 返回空页
        assert!(list_history(home, 20, 99).entries.is_empty());

        // 清除历史不删除产物目录
        clear_history(home).unwrap();
        assert_eq!(list_history(home, 20, 0).total, 0);
        assert!(existing.is_dir());
    }

    #[test]
    fn trims_to_last_100_and_corrupt_falls_back_to_empty() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        for i in 0..105 {
            append_history(home, entry(i, &format!("s{}", i), "succeeded")).unwrap();
        }
        let h = load_history(home);
        assert_eq!(h.entries.len(), 100);
        assert_eq!(h.entries.first().unwrap().job_id, "job-5");
        assert_eq!(h.entries.last().unwrap().job_id, "job-104");
        // 损坏文件回退空并可继续写
        fs::write(history_path(home), "{not json").unwrap();
        assert!(load_history(home).entries.is_empty());
        append_history(home, entry(999, "sX", "failed")).unwrap();
        assert_eq!(load_history(home).entries.len(), 1);
    }
}
