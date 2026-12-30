//! 会话索引查询：条件 AND、默认开始时间倒序、注入 `now`。

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::index::{SessionEntry, SessionIndex};
use crate::registry::source_group;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeRange {
    All,
    D7,
    D30,
    D90,
}

impl TimeRange {
    pub fn days(self) -> Option<i64> {
        match self {
            TimeRange::All => None,
            TimeRange::D7 => Some(7),
            TimeRange::D30 => Some(30),
            TimeRange::D90 => Some(90),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexQuery {
    /// `parsed` | `archived` | `failed`
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub time_range: Option<TimeRange>,
    #[serde(default)]
    pub keyword: Option<String>,
}

/// 查询会话：所有条件 AND；keyword 对 title+summary 大小写不敏感子串；
/// 默认 `started_at` 降序（缺失排最后），同时间按 `id` 升序。
pub fn query_sessions(index: &SessionIndex, query: &IndexQuery, now: DateTime<Utc>) -> Vec<SessionEntry> {
    let keyword = query
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| k.to_lowercase());
    let status = query.status.as_deref().filter(|s| !s.is_empty() && *s != "all");
    let harness = query.harness.as_deref().filter(|s| !s.is_empty() && *s != "all");
    let range = query.time_range.unwrap_or(TimeRange::All);
    let cutoff = range.days().map(|d| now - Duration::days(d));

    let mut out: Vec<SessionEntry> = index
        .sessions
        .iter()
        .filter(|s| match status {
            Some(st) => s.status == st,
            None => true,
        })
        .filter(|s| match harness {
            Some(h) => s.harness == h || source_group(&s.harness) == h,
            None => true,
        })
        .filter(|s| match cutoff {
            Some(c) => matches!(s.started_at, Some(ts) if ts >= c),
            None => true,
        })
        .filter(|s| match &keyword {
            Some(k) => {
                s.title.to_lowercase().contains(k) || s.summary.to_lowercase().contains(k)
            }
            None => true,
        })
        .map(|s| {
            let mut entry = s.clone();
            if entry.harness != source_group(&s.harness) {
                entry.harness = source_group(&s.harness).into();
            }
            entry
        })
        .collect();

    out.sort_by(|a, b| match (&b.started_at, &a.started_at) {
        (Some(bt), Some(at)) => bt.cmp(at).then_with(|| a.id.cmp(&b.id)),
        (Some(_), None) => std::cmp::Ordering::Greater, // a 无时间 → 排后
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.id.cmp(&b.id),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn entry(id: &str, harness: &str, status: &str, started: Option<DateTime<Utc>>, title: &str, summary: &str) -> SessionEntry {
        SessionEntry {
            id: id.into(),
            harness: harness.into(),
            source_path: format!("/src/{}", id),
            cwd: None,
            title: title.into(),
            summary: summary.into(),
            started_at: started,
            ended_at: started,
            duration_ms: Some(1000),
            step_count: Some(1),
            tool_call_count: Some(0),
            status: status.into(),
            error: None,
            cache_key: "k".into(),
            archived_reason: None,
            archived_file_count: None,
        }
    }

    fn fixture() -> (SessionIndex, DateTime<Utc>) {
        let now = Utc.with_ymd_and_hms(2026, 12, 25, 12, 0, 0).unwrap();
        let day = |d: u32| Utc.with_ymd_and_hms(2026, 12, d, 12, 0, 0).unwrap();
        let sessions = vec![
            entry("s1", "dsh", "parsed", Some(day(24)), "Qwen 调优会话", "整理登录页"),
            entry("s2", "workbuddy", "archived", Some(day(10)), "归档会话", "原始归档"),
            entry("s3", "dsh", "failed", Some(day(20)), "失败会话", "解析失败"),
            entry("s4", "dsh", "parsed", Some(day(1)), "旧会话", "很旧"),
            entry("s5", "workbuddy", "parsed", None, "无时间", "QWen 摘要"),
            entry("s6", "dsh", "parsed", Some(day(24)), "同日 B", "同日"),
        ];
        (
            SessionIndex {
                schema_version: 1,
                scanned_at: now,
                sources: vec![],
                sessions,
            },
            now,
        )
    }

    #[test]
    fn default_sort_and_filters() {
        let (idx, now) = fixture();
        let all = query_sessions(&idx, &IndexQuery::default(), now);
        let ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["s1", "s6", "s3", "s2", "s4", "s5"], "倒序，无时间排最后，同时间按 id");

        let q = IndexQuery {
            status: Some("parsed".into()),
            harness: Some("dsh".into()),
            time_range: Some(TimeRange::All),
            keyword: None,
        };
        let ids: Vec<String> = query_sessions(&idx, &q, now).iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, vec!["s1", "s6", "s4"]);

        let kw = IndexQuery {
            keyword: Some("qwen".into()),
            ..Default::default()
        };
        let ids: Vec<String> = query_sessions(&idx, &kw, now).iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, vec!["s1", "s5"], "关键词大小写不敏感匹配 title+summary");
    }

    #[test]
    fn time_range_uses_injected_now_with_boundaries() {
        let (idx, now) = fixture();
        // D7: cutoff = 12-18 12:00 → s1(24), s6(24), s3(20) in; s2(10) out; s5 无时间 out
        let d7 = IndexQuery {
            time_range: Some(TimeRange::D7),
            ..Default::default()
        };
        let ids: Vec<String> = query_sessions(&idx, &d7, now).iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, vec!["s1", "s6", "s3"]);

        let d30 = IndexQuery {
            time_range: Some(TimeRange::D30),
            ..Default::default()
        };
        let ids: Vec<String> = query_sessions(&idx, &d30, now).iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, vec!["s1", "s6", "s3", "s2", "s4"]);

        // 边界：恰好 == cutoff 保留；早 1 秒排除
        let boundary = now - Duration::days(7);
        let mut idx2 = idx.clone();
        idx2.sessions = vec![
            entry("at", "dsh", "parsed", Some(boundary), "边界", ""),
            entry("before", "dsh", "parsed", Some(boundary - Duration::seconds(1)), "早一秒", ""),
        ];
        let ids: Vec<String> = query_sessions(&idx2, &d7, now).iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, vec!["at"]);

        let combined = IndexQuery {
            status: Some("parsed".into()),
            harness: Some("dsh".into()),
            time_range: Some(TimeRange::D30),
            keyword: Some("同日".into()),
        };
        let ids: Vec<String> = query_sessions(&idx, &combined, now).iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, vec!["s6"]);
    }
}
