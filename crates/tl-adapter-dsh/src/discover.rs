//! DSH 会话发现：只读扫描 `sessions/<workspace>/<session>/session[.vN].jsonl[.zstd]`。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use tl_ir::{AdapterError, SessionRef};

/// 判断文件名是否匹配 `^session(\.v\d+)?\.jsonl(\.zstd)?$`。
pub fn is_session_file_name(name: &str) -> bool {
    let base = name.strip_suffix(".zstd").unwrap_or(name);
    let stem = match base.strip_suffix(".jsonl") {
        Some(s) => s,
        None => return false,
    };
    if stem == "session" {
        return true;
    }
    match stem.strip_prefix("session.v") {
        Some(rest) => !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn mtime_utc(path: &Path) -> Option<DateTime<Utc>> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(DateTime::<Utc>::from(modified))
}

fn unreadable(path: &Path, err: &std::io::Error) -> AdapterError {
    AdapterError::Unreadable {
        path: path.to_string_lossy().into_owned(),
        reason: err.to_string(),
    }
}

/// 扫描一个 DSH 根目录。根不存在 → `NotFound`；根不是目录或不可读 → `Unreadable`；
/// `sessions` 不存在 → 空列表。发现过程只调用 `read_dir` / `metadata`，绝不写入。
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
    let sessions_dir = root.join("sessions");
    let s_meta = match fs::metadata(&sessions_dir) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(&sessions_dir, &e)),
    };
    if !s_meta.is_dir() {
        return Ok(Vec::new());
    }

    let mut found = Vec::new();
    let workspaces = match fs::read_dir(&sessions_dir) {
        Ok(rd) => rd,
        Err(e) => return Err(unreadable(&sessions_dir, &e)),
    };
    for ws_entry in workspaces.flatten() {
        let ws_path = ws_entry.path();
        if !ws_path.is_dir() {
            continue;
        }
        let ws_name = ws_entry.file_name().to_string_lossy().into_owned();
        let sess_dirs = match fs::read_dir(&ws_path) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for sess_entry in sess_dirs.flatten() {
            let sess_dir = sess_entry.path();
            if !sess_dir.is_dir() {
                continue;
            }
            let sess_name = sess_entry.file_name().to_string_lossy().into_owned();
            let files = match fs::read_dir(&sess_dir) {
                Ok(rd) => rd,
                Err(_) => continue,
            };
            for file_entry in files.flatten() {
                let file_path = file_entry.path();
                let file_type = match file_entry.file_type() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                if !file_type.is_file() {
                    continue;
                }
                let file_name = file_entry.file_name().to_string_lossy().into_owned();
                if !is_session_file_name(&file_name) {
                    continue;
                }
                let id = format!("dsh:{}/{}/{}", ws_name, sess_name, file_name);
                let mtime = mtime_utc(&file_path);
                found.push(SessionRef {
                    id,
                    harness: "dsh".to_string(),
                    source_path: absolute(&file_path).to_string_lossy().into_owned(),
                    started_at: mtime,
                    ended_at: mtime,
                    title: None,
                });
            }
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<SystemTime>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::Write;

    fn fixture_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/root")
    }

    fn file_fingerprint(root: &Path) -> BTreeMap<String, (u64, Vec<u8>)> {
        let mut map = BTreeMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    let meta = fs::metadata(&p).unwrap();
                    let mtime_s = meta
                        .modified()
                        .unwrap()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    map.insert(rel, (mtime_s, fs::read(&p).unwrap()));
                }
            }
        }
        map
    }

    #[test]
    fn fixture_root_discovers_three_sessions_with_exact_ids() {
        let root = fixture_root();
        let found = discover_root(&root).unwrap();
        let ids: Vec<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "dsh:ws-alpha/auth-refactor/session.jsonl",
                "dsh:ws-alpha/auth-refactor/session.jsonl.zstd",
                "dsh:ws-alpha/auth-refactor/session.v2.jsonl",
            ]
        );
        for s in &found {
            assert_eq!(s.harness, "dsh");
            assert!(s.title.is_none());
            assert!(s.started_at.is_some());
            assert_eq!(s.started_at, s.ended_at);
            assert!(Path::new(&s.source_path).is_absolute());
            assert!(Path::new(&s.source_path).exists());
        }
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
    fn missing_root_is_not_found_file_is_unreadable_and_empty_dir_is_ok() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("nope");
        assert_eq!(discover_root(&missing).unwrap_err(), AdapterError::NotFound);

        let file = tmp.path().join("plain.txt");
        let mut f = fs::File::create(&file).unwrap();
        f.write_all(b"x").unwrap();
        match discover_root(&file).unwrap_err() {
            AdapterError::Unreadable { reason, .. } => assert!(reason.contains("不是目录"), "{}", reason),
            other => panic!("期望 Unreadable，实际 {:?}", other),
        }

        assert!(discover_root(tmp.path()).unwrap().is_empty(), "空目录返回空列表");
    }

    #[test]
    fn filename_pattern() {
        for ok in [
            "session.jsonl",
            "session.v2.jsonl",
            "session.jsonl.zstd",
            "session.v12.jsonl.zstd",
        ] {
            assert!(is_session_file_name(ok), "{} 应匹配", ok);
        }
        for bad in [
            "session.jsonl.gz",
            "session.v.jsonl",
            "session.x.jsonl",
            "notes.txt",
            "session.jsonl.bak",
            "mysession.jsonl",
        ] {
            assert!(!is_session_file_name(bad), "{} 不应匹配", bad);
        }
    }
}
