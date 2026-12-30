//! WorkBuddy 归档枚举：递归列出会话内所有普通文件（`rel_path` 相对会话根、`/` 分隔），
//! 流式计算 `sha256`，不可读文件记 `sha256=None` 与原因；不跟随符号链接、不写入源目录。
//!
//! 会话根：
//! - 目录会话：会话目录本身；
//! - 单文件会话（`<uuid>.jsonl`）：所属 `projects/<project>/` 目录，枚举同前缀的会话 bundle
//!   （`<uuid>.jsonl`、`<uuid>.acp-session.json`、`<uuid>.file-rollback.ndjson`、`<uuid>/**`）。

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};
use tl_ir::{AdapterError, ArchiveFile, ArchivedSession, ParseOutput, SessionRef};

/// 目录会话或无法识别结构时的固定归档原因。
pub const ARCHIVED_REASON_UNSUPPORTED: &str = "未识别到受支持的结构化消息格式";

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

/// 流式 sha256；读取失败返回可读中文原因（不含文件内容）。
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("无法打开文件：{}", e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("读取失败：{}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn archive_file(abs: &Path, rel: &str) -> ArchiveFile {
    let size = fs::metadata(abs).map(|m| m.len()).unwrap_or(0);
    match sha256_file(abs) {
        Ok(sha) => ArchiveFile {
            rel_path: rel.to_string(),
            size,
            sha256: Some(sha),
            reason: None,
        },
        Err(reason) => ArchiveFile {
            rel_path: rel.to_string(),
            size,
            sha256: None,
            reason: Some(reason),
        },
    }
}

/// 递归收集普通文件（不跟随符号链接；不可读子目录跳过其内容）。
fn walk_regular_files(dir: &Path, prefix: &str, out: &mut Vec<(String, std::path::PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut items: Vec<(String, std::path::PathBuf, fs::FileType)> = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        items.push((e.file_name().to_string_lossy().into_owned(), e.path(), ft));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, ft) in items {
        if ft.is_symlink() {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{}/{}", prefix, name)
        };
        if ft.is_dir() {
            walk_regular_files(&path, &rel, out);
        } else if ft.is_file() {
            out.push((rel, path));
        }
    }
}

/// 列出会话内的归档文件（按 `rel_path` 排序）。
pub fn enumerate_archive(session: &SessionRef) -> Result<Vec<ArchiveFile>, AdapterError> {
    let src = Path::new(&session.source_path);
    let meta = fs::metadata(src).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            AdapterError::NotFound
        } else {
            AdapterError::Unreadable {
                path: session.source_path.clone(),
                reason: e.to_string(),
            }
        }
    })?;
    let mut items: Vec<(String, std::path::PathBuf)> = Vec::new();
    if meta.is_dir() {
        walk_regular_files(src, "", &mut items);
    } else {
        let parent = src.parent().ok_or_else(|| AdapterError::Unreadable {
            path: session.source_path.clone(),
            reason: "无法定位会话所属目录".to_string(),
        })?;
        let file_name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = file_name.strip_suffix(".jsonl").unwrap_or(&file_name).to_string();
        let acp = format!("{}.acp-session.json", stem);
        let rollback = format!("{}.file-rollback.ndjson", stem);
        let rd = fs::read_dir(parent).map_err(|e| AdapterError::Unreadable {
            path: parent.to_string_lossy().into_owned(),
            reason: e.to_string(),
        })?;
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name == file_name || name == acp || name == rollback {
                if ft.is_file() {
                    items.push((name, e.path()));
                }
            } else if ft.is_dir() && name == stem {
                walk_regular_files(&e.path(), &stem, &mut items);
            }
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(items.into_iter().map(|(rel, abs)| archive_file(&abs, &rel)).collect())
}

/// 构造 `ParseOutput::Archived`（枚举失败时向上冒泡 `Unreadable` / `NotFound`）。
pub fn archive_session(session: &SessionRef, reason: impl Into<String>) -> Result<ParseOutput, AdapterError> {
    let files = enumerate_archive(session)?;
    Ok(ParseOutput::Archived(ArchivedSession {
        reason: reason.into(),
        files,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{copy_dir, file_fingerprint, fixture_root};
    use chrono::Utc;
    use std::path::PathBuf;

    fn dir_session(root: &Path, name: &str) -> SessionRef {
        let p: PathBuf = root.join("projects/C-Users-alex-DemoProject").join(name);
        SessionRef {
            id: format!("workbuddy:projects/C-Users-alex-DemoProject/{}", name),
            harness: "workbuddy".into(),
            source_path: p.to_string_lossy().into_owned(),
            started_at: Some(Utc::now()),
            ended_at: Some(Utc::now()),
            title: Some(name.to_string()),
        }
    }

    #[test]
    fn archive_dir_enumerates_rel_paths_and_sha256() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        copy_dir(&fixture_root(), &root);
        let session = dir_session(&root, "archive-demo");
        let files = enumerate_archive(&session).unwrap();
        let rels: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(rels, vec![".env", "chat.json", "logo.png", "notes.md", "restricted.log"]);
        for f in &files {
            let abs = Path::new(&session.source_path).join(&f.rel_path);
            let bytes = fs::read(&abs).unwrap();
            assert_eq!(f.size, bytes.len() as u64);
            assert_eq!(f.sha256.as_deref(), Some(sha256_file(&abs).unwrap().as_str()));
            assert_eq!(f.sha256.as_deref(), Some(hex(&Sha256::digest(&bytes)).as_str()));
            assert!(f.reason.is_none());
            assert!(!f.rel_path.contains('\\'), "rel_path 只允许 `/`：{}", f.rel_path);
        }
        let png = files.iter().find(|f| f.rel_path == "logo.png").unwrap();
        assert!(fs::read(Path::new(&session.source_path).join("logo.png")).unwrap().contains(&0u8));
        assert_eq!(png.size, 52);
    }

    #[test]
    fn empty_directory_returns_empty_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        copy_dir(&fixture_root(), &root);
        // `.gitkeep` 仅用于让 git 记录空目录；测试时移除得到真正的空目录
        let empty_dir = root.join("projects/C-Users-alex-DemoProject/empty-session");
        fs::remove_file(empty_dir.join(".gitkeep")).unwrap();
        let session = dir_session(&root, "empty-session");
        let files = enumerate_archive(&session).unwrap();
        assert!(files.is_empty());
        let out = archive_session(&session, ARCHIVED_REASON_UNSUPPORTED).unwrap();
        match out {
            ParseOutput::Archived(a) => {
                assert_eq!(a.reason, ARCHIVED_REASON_UNSUPPORTED);
                assert!(a.files.is_empty());
            }
            other => panic!("期望 Archived，得到 {:?}", other),
        }
    }

    #[test]
    fn file_session_archive_enumerates_bundle_only() {
        let root = fixture_root();
        let src = root.join("projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000002.jsonl");
        let session = SessionRef {
            id: "workbuddy:projects/C-Users-alex-DemoProject/0f6c2a10-0000-4000-8000-000000000002.jsonl".into(),
            harness: "workbuddy".into(),
            source_path: src.to_string_lossy().into_owned(),
            started_at: None,
            ended_at: None,
            title: None,
        };
        let files = enumerate_archive(&session).unwrap();
        let rels: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(
            rels,
            vec![
                "0f6c2a10-0000-4000-8000-000000000002.acp-session.json",
                "0f6c2a10-0000-4000-8000-000000000002.jsonl",
            ],
            "单文件会话只枚举自己的 bundle，不得混入同项目其他会话"
        );
    }

    #[test]
    fn unreadable_file_has_no_sha_and_reason_while_others_succeed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        copy_dir(&fixture_root(), &root);
        let restricted = root
            .join("projects/C-Users-alex-DemoProject/archive-demo/restricted.log");
        let _guard = lock_for_unreadable(&restricted);
        let session = dir_session(&root, "archive-demo");
        let files = enumerate_archive(&session).unwrap();
        assert_eq!(files.len(), 5, "不可读文件仍应出现在清单里");
        let locked = files.iter().find(|f| f.rel_path == "restricted.log").unwrap();
        assert!(locked.sha256.is_none(), "不可读文件 sha256 应为 None");
        assert!(locked.reason.as_deref().unwrap().contains("读取失败"), "reason={:?}", locked.reason);
        assert!(locked.size > 0);
        for name in ["notes.md", ".env", "chat.json", "logo.png"] {
            let f = files.iter().find(|f| f.rel_path == name).unwrap();
            assert!(f.sha256.is_some(), "{} 应可读并算出 sha256", name);
        }
    }

    /// 让文件在测试中不可读：Windows 用独占字节锁（同进程其他句柄读取失败），Unix 用 chmod 000。
    struct LockGuard {
        #[cfg(windows)]
        _file: File,
        #[cfg(unix)]
        path: std::path::PathBuf,
    }

    impl Drop for LockGuard {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o644));
            }
        }
    }

    #[cfg(windows)]
    fn lock_for_unreadable(path: &Path) -> LockGuard {
        let file = File::open(path).unwrap();
        file.lock().unwrap();
        LockGuard { _file: file }
    }

    #[cfg(unix)]
    fn lock_for_unreadable(path: &Path) -> LockGuard {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        LockGuard {
            path: path.to_path_buf(),
        }
    }

    #[test]
    fn enumeration_never_touches_source() {
        let root = fixture_root();
        let before = file_fingerprint(&root);
        let session = dir_session(&root, "archive-demo");
        let _ = enumerate_archive(&session).unwrap();
        assert_eq!(before, file_fingerprint(&root), "归档枚举不得修改源目录");
    }
}
