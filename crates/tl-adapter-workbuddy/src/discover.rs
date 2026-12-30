//! WorkBuddy 会话发现：只读扫描 `<root>/projects/<project>/` 下的会话文件与目录会话。
//!
//! 真机结构（见 `docs/ADAPTER_NOTES.md`）：
//! - `<root>/projects/<project>/<uuid>.jsonl`：单文件会话（主记录）；
//! - 与 `<uuid>.jsonl` 同名的 `<uuid>/` 目录、`<uuid>.acp-session.json`、`<uuid>.file-rollback.ndjson` 为侧车，不单独成会话；
//! - 不与任何 `.jsonl` 配对的目录（如归档目录 / 空目录）作为目录会话；
//! - 其余文件忽略。发现过程只调用 `read_dir` / `metadata`，不读取正文、不写入。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use tl_ir::{AdapterError, SessionRef};

use crate::ADAPTER_ID;

/// 会话主文件命名：`<name>.jsonl`（`name` 非空；侧车 `.acp-session.json` / `.file-rollback.ndjson` 不匹配）。
pub fn is_session_jsonl_name(name: &str) -> bool {
    name.len() > ".jsonl".len() && name.ends_with(".jsonl")
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn mtime_of(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn unreadable(path: &Path, err: &std::io::Error) -> AdapterError {
    AdapterError::Unreadable {
        path: path.to_string_lossy().into_owned(),
        reason: err.to_string(),
    }
}

/// 目录内最新 mtime（递归普通文件，不跟随符号链接；空目录取目录自身 mtime）。
fn latest_mtime(dir: &Path) -> Option<DateTime<Utc>> {
    fn walk(dir: &Path, best: &mut Option<SystemTime>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let p = e.path();
            if ft.is_dir() {
                walk(&p, best);
            } else if ft.is_file() {
                if let Some(m) = mtime_of(&p) {
                    if best.map(|b| m > b).unwrap_or(true) {
                        *best = Some(m);
                    }
                }
            }
        }
    }
    let mut best = mtime_of(dir);
    walk(dir, &mut best);
    best.map(DateTime::<Utc>::from)
}

/// 扫描一个 WorkBuddy 根目录。
/// 根不存在 → `NotFound`；根不是目录或不可读 → `Unreadable`；`projects/` 不存在 → 空列表。
pub fn discover_root(root: &Path) -> Result<Vec<SessionRef>, AdapterError> {
    let meta = match fs::metadata(root) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(AdapterError::NotFound),
        Err(e) => return Err(unreadable(root, &e)),
    };
    if !meta.is_dir() {
        return Err(AdapterError::Unreadable {
            path: root.to_string_lossy().into_owned(),
            reason: "不是目录".to_string(),
        });
    }
    let projects_dir = root.join("projects");
    let p_meta = match fs::metadata(&projects_dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(&projects_dir, &e)),
    };
    if !p_meta.is_dir() {
        return Ok(Vec::new());
    }
    let project_entries = fs::read_dir(&projects_dir).map_err(|e| unreadable(&projects_dir, &e))?;

    let mut found: Vec<SessionRef> = Vec::new();
    for proj_entry in project_entries.flatten() {
        let Ok(ft) = proj_entry.file_type() else { continue };
        if !ft.is_dir() {
            // 普通文件 / 符号链接均不作为会话
            continue;
        }
        let proj_name = proj_entry.file_name().to_string_lossy().into_owned();
        let proj_path = proj_entry.path();
        let Ok(entries) = fs::read_dir(&proj_path) else {
            // 单个项目目录不可读：跳过，不阻断其他会话
            continue;
        };
        let mut children: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for e in entries.flatten() {
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            children.push((e.file_name().to_string_lossy().into_owned(), e.path(), t));
        }
        let jsonl_names: Vec<String> = children
            .iter()
            .filter(|(n, _, t)| t.is_file() && is_session_jsonl_name(n))
            .map(|(n, _, _)| n.clone())
            .collect();

        for (name, path, t) in &children {
            if t.is_file() {
                if !is_session_jsonl_name(name) {
                    continue;
                }
                let mtime = mtime_of(path).map(DateTime::<Utc>::from);
                let stem = name.strip_suffix(".jsonl").unwrap_or(name).to_string();
                found.push(SessionRef {
                    id: format!("workbuddy:projects/{}/{}", proj_name, name),
                    harness: ADAPTER_ID.to_string(),
                    source_path: absolute(path).to_string_lossy().into_owned(),
                    started_at: mtime,
                    ended_at: mtime,
                    title: Some(stem),
                });
            } else if t.is_dir() {
                // 与同名 `.jsonl` 配对的目录是会话侧车目录（如 `<uuid>/tool-results/`），不单独成会话
                if jsonl_names.iter().any(|f| f == &format!("{}.jsonl", name)) {
                    continue;
                }
                let mtime = latest_mtime(path);
                found.push(SessionRef {
                    id: format!("workbuddy:projects/{}/{}", proj_name, name),
                    harness: ADAPTER_ID.to_string(),
                    source_path: absolute(path).to_string_lossy().into_owned(),
                    started_at: mtime,
                    ended_at: mtime,
                    title: Some(name.clone()),
                });
            }
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{copy_dir, file_fingerprint, fixture_root};
    use std::io::Write;

    const SESSION_IDS: [&str; 4] = [
        "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000001.jsonl",
        "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000002.jsonl",
        "workbuddy:projects/C-Users-alex-DemoProject/archive-demo",
        "workbuddy:projects/C-Users-alex-DemoProject/empty-session",
    ];

    #[test]
    fn fixture_discovers_expected_sessions_with_stable_slash_only_ids() {
        let root = fixture_root();
        let found = discover_root(&root).unwrap();
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, SESSION_IDS.to_vec());
        for s in &found {
            assert_eq!(s.harness, "workbuddy");
            assert!(s.id.starts_with("workbuddy:"));
            assert!(!s.id.contains('\\'), "id 只允许 `/` 分隔：{}", s.id);
            assert!(Path::new(&s.source_path).is_absolute());
            assert!(s.started_at.is_some(), "应能从 mtime 推导粗值时间");
            assert_eq!(s.started_at, s.ended_at);
            assert!(s.title.is_some());
        }
        // 侧车目录 `<uuid>/` 不得单独成为会话（避免与 `<uuid>.jsonl` 重复）
        assert!(!ids.iter().any(|id| id.ends_with(".jsonl/")));
        assert!(!ids.iter().any(|id| id.ends_with("/0f6c2a10-0000-4000-8000-000000000001")));
        // 稳定：再次发现结果相同
        let again = discover_root(&root).unwrap();
        assert_eq!(found, again);
    }

    #[test]
    fn discover_is_read_only() {
        let root = fixture_root();
        let before = file_fingerprint(&root);
        let _ = discover_root(&root).unwrap();
        let after = file_fingerprint(&root);
        assert_eq!(before, after, "发现过程不得修改夹具文件 mtime 或内容");
    }

    #[test]
    fn missing_root_not_found_file_root_unreadable_empty_dirs_ok() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(discover_root(&tmp.path().join("nope")).unwrap_err(), AdapterError::NotFound);

        let file = tmp.path().join("plain.txt");
        let mut f = fs::File::create(&file).unwrap();
        f.write_all(b"x").unwrap();
        match discover_root(&file).unwrap_err() {
            AdapterError::Unreadable { reason, .. } => assert!(reason.contains("不是目录"), "{}", reason),
            other => panic!("期望 Unreadable，实际 {:?}", other),
        }
        // 空目录（无 projects/）→ 空列表
        assert!(discover_root(tmp.path()).unwrap().is_empty());
        // 只有空 projects/ → 空列表
        fs::create_dir_all(tmp.path().join("projects")).unwrap();
        assert!(discover_root(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn empty_dir_and_corrupt_file_do_not_panic_and_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        copy_dir(&fixture_root(), &root);
        let found = discover_root(&root).unwrap();
        assert_eq!(found.len(), 4, "空目录与损坏文件都应被列出而不 panic");
        // 不能读取内容：损坏文件仍只是一个 0 字节？不，损坏文件非空，但发现阶段不解析内容
        let corrupt = found.iter().find(|s| s.id.ends_with("000002.jsonl")).unwrap();
        assert!(Path::new(&corrupt.source_path).is_file());
        let empty_dir = found.iter().find(|s| s.id.ends_with("empty-session")).unwrap();
        assert!(Path::new(&empty_dir.source_path).is_dir());
    }

    #[test]
    fn sibling_sidecar_dir_without_jsonl_is_treated_as_directory_session() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects/C-Users-alex-DemoProject");
        fs::create_dir_all(proj.join("abc-acp")).unwrap();
        fs::write(proj.join("abc.jsonl"), "{}\n").unwrap();
        let found = discover_root(tmp.path()).unwrap();
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "workbuddy:projects/C-Users-alex-DemoProject/abc-acp",
                "workbuddy:projects/C-Users-alex-DemoProject/abc.jsonl",
            ]
        );
    }
}
