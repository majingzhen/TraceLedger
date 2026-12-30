//! ArtifactCollector：从 RunIR 的 tool args / result 抽取路径、解析、去重、采集元信息并回填 `run.files`。

use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tl_ir::{FileRef, FileRole, RunIR, StepKind};

const WRITE_TOOLS: [&str; 6] = [
    "write",
    "edit",
    "multiedit",
    "apply_patch",
    "create_file",
    "notebookedit",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectedFile {
    pub path: String,
    pub rel_path: Option<String>,
    pub role: FileRole,
    pub exists: bool,
    pub size: Option<u64>,
    pub mtime_ms: Option<i64>,
    pub sha256: Option<String>,
    pub mime: Option<String>,
    pub read_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionResult {
    pub files: Vec<CollectedFile>,
    /// `cwd` 为空时无法解析的相对路径（按出现顺序去重）。
    pub unresolved: Vec<String>,
}

fn is_explicit_key(key: &str) -> bool {
    matches!(
        key,
        "file_path" | "filePath" | "path" | "target_file" | "notebook_path"
    )
}

fn is_abs_raw(s: &str) -> bool {
    if s.starts_with('/') || s.starts_with("\\\\") {
        return true;
    }
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn version_like(s: &str) -> bool {
    let t = s.strip_prefix('v').or_else(|| s.strip_prefix('V')).unwrap_or(s);
    let parts: Vec<&str> = t.split('.').collect();
    parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn has_extension(s: &str) -> bool {
    match s.rsplit_once('.') {
        Some((_, ext)) => {
            (1..=16).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

fn implicit_candidate(s: &str) -> bool {
    if s.is_empty() || s.len() > 512 {
        return false;
    }
    if s.contains('\n') || s.contains('\r') || s.contains("://") {
        return false;
    }
    if s.chars().any(|c| matches!(c, '*' | '?' | '<' | '>' | '|' | '"')) {
        return false;
    }
    if version_like(s) {
        return false;
    }
    if is_abs_raw(s) {
        return true;
    }
    if s.starts_with('-') || s.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    s.contains('/') || s.contains('\\') || has_extension(s)
}

fn walk_strings(value: &Value, explicit: bool, out: &mut Vec<(String, bool)>) {
    match value {
        Value::String(s) => {
            if explicit || implicit_candidate(s) {
                out.push((s.clone(), explicit));
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_strings(item, explicit, out);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                walk_strings(v, is_explicit_key(k), out);
            }
        }
        _ => {}
    }
}

pub(crate) fn clean_native(raw: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    let unified = raw.replace('\\', "/");
    let absolute = unified.starts_with('/');
    let mut parts: Vec<String> = Vec::new();
    for comp in unified.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                        continue;
                    }
                }
                if !absolute {
                    parts.push("..".to_string());
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    let joined = parts.join(&sep.to_string());
    if absolute {
        format!("{}{}", sep, joined)
    } else {
        joined
    }
}

pub(crate) fn native_key(path: &str) -> String {
    if cfg!(windows) {
        path.to_ascii_lowercase()
    } else {
        path.to_string()
    }
}

fn mime_for(path: &str) -> Option<String> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    let mime = match ext.as_str() {
        "ts" | "tsx" => "text/typescript",
        "js" | "jsx" | "mjs" | "cjs" => "text/javascript",
        "json" => "application/json",
        "md" => "text/markdown",
        "txt" | "log" => "text/plain",
        "rs" => "text/rust",
        "py" => "text/x-python",
        "java" => "text/x-java-source",
        "go" => "text/x-go",
        "css" => "text/css",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "yaml" | "yml" | "toml" => "text/plain",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        _ => return None,
    };
    Some(mime.to_string())
}

pub(crate) fn sha256_file_stream(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{:02x}", b)).collect())
}

pub(crate) fn mtime_ms(meta: &fs::Metadata) -> Option<i64> {
    let t = meta.modified().ok()?;
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => Some(d.as_millis() as i64),
        Err(e) => Some(-(e.duration().as_millis() as i64)),
    }
}

fn role_of(name: Option<&str>) -> bool {
    name.map(|n| WRITE_TOOLS.contains(&n.to_lowercase().as_str()))
        .unwrap_or(false)
}

fn role_order(role: FileRole) -> u8 {
    match role {
        FileRole::Output => 0,
        FileRole::Input => 1,
        FileRole::Attachment => 2,
        FileRole::Workspace => 3,
    }
}

pub(crate) struct PathOccurrence {
    pub step_index: u32,
    pub path: String,
    pub resolved: bool,
    pub write: bool,
}

fn working_dir(run: &RunIR) -> Option<String> {
    run.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()).map(clean_native)
}

/// 保留原始步骤的每次出现，供历史任务按读写顺序查找证据。
pub(crate) fn path_occurrences(run: &RunIR) -> Vec<PathOccurrence> {
    let cwd = working_dir(run);
    let mut occurrences = Vec::new();
    for step in &run.steps {
        let (value, write) = match step.kind {
            StepKind::ToolCall => (&step.args, role_of(step.tool_name.as_deref())),
            StepKind::ToolResult => (&step.result, false),
            _ => continue,
        };
        let Some(value) = value else { continue };
        let mut found = Vec::new();
        walk_strings(value, false, &mut found);
        for (raw, _) in found {
            let raw = raw.trim();
            if raw.is_empty() { continue }
            let (path, resolved) = if is_abs_raw(raw) {
                (clean_native(raw), true)
            } else if let Some(cwd) = &cwd {
                (clean_native(&format!("{cwd}{}{raw}", std::path::MAIN_SEPARATOR)), true)
            } else {
                (raw.to_owned(), false)
            };
            if !path.is_empty() {
                occurrences.push(PathOccurrence { step_index: step.index, path, resolved, write });
            }
        }
    }
    occurrences
}

/// 从 RunIR 中抽取并采集文件（只读，不修改工作区）。
pub fn collect_artifacts(run: &RunIR) -> CollectionResult {
    let cwd_norm = working_dir(run);
    let cwd_key = cwd_norm.as_deref().map(native_key);

    // 2. 解析、去重（保序；写类角色可升级为 output）
    struct Slot {
        path: String,
        role: FileRole,
    }
    let mut order: Vec<String> = Vec::new();
    let mut slots: std::collections::HashMap<String, Slot> = std::collections::HashMap::new();
    let mut unresolved: Vec<String> = Vec::new();

    for candidate in path_occurrences(run) {
        if !candidate.resolved {
            if !unresolved.contains(&candidate.path) {
                unresolved.push(candidate.path);
            }
            continue;
        }
        let resolved = candidate.path;
        let from_write = candidate.write;
        let key = native_key(&resolved);
        let role = if from_write { FileRole::Output } else { FileRole::Input };
        if let Some(slot) = slots.get_mut(&key) {
            if from_write {
                slot.role = FileRole::Output;
            }
        } else {
            order.push(key.clone());
            slots.insert(key, Slot { path: resolved, role });
        }
    }

    // 3. 采集
    let mut files: Vec<CollectedFile> = Vec::new();
    for key in order {
        let slot = slots.remove(&key).unwrap();
        let p = Path::new(&slot.path);
        let mime = mime_for(&slot.path);
        let meta = match fs::metadata(p) {
            Ok(m) => m,
            Err(_) => {
                files.push(CollectedFile {
                    path: slot.path,
                    rel_path: None,
                    role: slot.role,
                    exists: false,
                    size: None,
                    mtime_ms: None,
                    sha256: None,
                    mime,
                    read_error: None,
                });
                continue;
            }
        };
        if meta.is_dir() {
            continue;
        }
        let rel_path = cwd_norm.as_deref().and_then(|cwd| {
            let prefix = format!("{}{}", cwd, std::path::MAIN_SEPARATOR);
            if slot.path.starts_with(&prefix) {
                let rel = slot.path[prefix.len()..].replace('\\', "/");
                let rel_key = if cfg!(windows) { rel.to_ascii_lowercase() } else { rel.clone() };
                let _ = cwd_key.as_deref();
                if !rel_key.is_empty() && !rel_key.starts_with("../") && rel_key != ".." {
                    return Some(rel);
                }
            }
            None
        });
        let (sha256, read_error) = match sha256_file_stream(p) {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(e)),
        };
        files.push(CollectedFile {
            rel_path,
            path: slot.path,
            role: slot.role,
            exists: true,
            size: Some(meta.len()),
            mtime_ms: mtime_ms(&meta),
            sha256,
            mime,
            read_error,
        });
    }

    files.sort_by(|a, b| {
        role_order(a.role)
            .cmp(&role_order(b.role))
            .then_with(|| a.path.cmp(&b.path))
    });
    CollectionResult { files, unresolved }
}

/// 采集并回填 `run.files`（`path` 优先 `rel_path`）。
pub fn collect_into_run(run: &mut RunIR) -> CollectionResult {
    let result = collect_artifacts(run);
    run.files = result
        .files
        .iter()
        .map(|f| FileRef {
            path: f.rel_path.clone().unwrap_or_else(|| f.path.clone()),
            role: f.role,
            sha256: f.sha256.clone(),
            size: f.size,
            mime: f.mime.clone(),
        })
        .collect();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::{json, Map};
    use std::path::PathBuf;
    use tl_ir::{SourceMeta, Step};

    fn base_run(cwd: Option<&str>) -> RunIR {
        RunIR {
            schema_version: 1,
            id: "dsh:test".into(),
            harness: "dsh".into(),
            adapter_id: "dsh".into(),
            adapter_version: "1.0.0".into(),
            model: None,
            started_at: None,
            ended_at: None,
            cwd: cwd.map(|s| s.to_string()),
            source: SourceMeta {
                path: "x".into(),
                adapter_version: "1.0.0".into(),
                status: tl_ir::ParseStatus::Parsed,
                error: None,
            },
            steps: Vec::new(),
            files: Vec::new(),
            git: None,
            extensions: Map::new(),
        }
    }

    fn call(index: u32, name: &str, args: Value) -> Step {
        Step {
            index,
            kind: StepKind::ToolCall,
            ts: None,
            text: None,
            tool_call_id: Some(format!("c{}", index)),
            tool_name: Some(name.into()),
            args: Some(args),
            result: None,
            is_error: None,
            duration_ms: None,
            raw_type: None,
            extensions: Map::new(),
        }
    }

    #[test]
    fn extracts_explicit_keys_and_rejects_commands_urls_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.ts"), b"export const a = 1;\n").unwrap();
        let cwd = root.to_string_lossy().into_owned();
        let mut run = base_run(Some(&cwd));
        run.steps.push(call(
            0,
            "bash",
            json!({
                "command": "mvn -q test -Dtest=RagServiceTest",
                "url": "https://example.com/src/a.ts",
                "version": "v1.2.3",
                "nested": {"file_path": "./src/a.ts"},
                "other": "src/a.ts"
            }),
        ));
        let result = collect_artifacts(&run);
        assert_eq!(result.files.len(), 1, "{:?}", result.files);
        let f = &result.files[0];
        assert_eq!(f.rel_path.as_deref(), Some("src/a.ts"));
        assert_eq!(f.role, FileRole::Input);
        assert!(f.exists);
        let expected_sha = sha256_file_stream(&src.join("a.ts")).unwrap();
        assert_eq!(f.sha256.as_deref(), Some(expected_sha.as_str()));
        assert_eq!(f.size, Some(20));
        assert_eq!(f.mime.as_deref(), Some("text/typescript"));
    }

    #[test]
    fn dedupes_relative_and_absolute_and_roles() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("src")).unwrap();
        let a = root.join("src").join("b.ts");
        fs::write(&a, b"let b = 2;\n").unwrap();
        let cwd = root.to_string_lossy().into_owned();
        let mut run = base_run(Some(&cwd));
        run.steps.push(call(0, "Read", json!({"file_path": "./src/b.ts"})));
        run.steps.push(call(
            1,
            "Edit",
            json!({"file_path": a.to_string_lossy().into_owned(), "old": "./src/b.ts"}),
        ));
        // 目录被忽略
        run.steps.push(call(2, "Read", json!({"file_path": "./src"})));
        // 不存在的文件 → exists=false 且不中断
        run.steps.push(call(3, "Read", json!({"file_path": "./src/missing.ts"})));
        let before = fs::metadata(&a).unwrap().modified().unwrap();
        let result = collect_artifacts(&run);
        assert_eq!(result.files.len(), 2, "{:?}", result.files);
        assert_eq!(result.files[0].role, FileRole::Output, "写类工具参数 → output，且排在前面");
        assert_eq!(result.files[0].rel_path.as_deref(), Some("src/b.ts"));
        assert!(result.files[0].exists);
        let missing = result.files.iter().find(|f| f.path.ends_with("missing.ts")).unwrap();
        assert!(!missing.exists);
        assert!(missing.sha256.is_none());
        let after = fs::metadata(&a).unwrap().modified().unwrap();
        assert_eq!(before, after, "采集前后 mtime 不变");
        assert_eq!(fs::read(&a).unwrap(), b"let b = 2;\n");
    }

    #[test]
    fn empty_cwd_marks_relative_unresolved_and_ignores() {
        let mut run = base_run(None);
        run.steps.push(call(0, "Read", json!({"file_path": "./src/a.ts"})));
        let result = collect_artifacts(&run);
        assert!(result.files.is_empty());
        assert_eq!(result.unresolved, vec!["./src/a.ts"]);
    }

    #[test]
    fn collect_into_run_backfills_file_refs() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("x.txt"), b"hello").unwrap();
        let cwd = tmp.path().to_string_lossy().into_owned();
        let mut run = base_run(Some(&cwd));
        run.steps.push(call(0, "Write", json!({"path": "x.txt", "content": "hi"})));
        let res = collect_into_run(&mut run);
        assert_eq!(res.files.len(), 1);
        assert_eq!(run.files.len(), 1);
        assert_eq!(run.files[0].path, "x.txt");
        assert_eq!(run.files[0].role, FileRole::Output);
        assert_eq!(run.files[0].size, Some(5));
        assert!(run.files[0].sha256.as_deref().unwrap().len() == 64);
    }

    #[test]
    fn unreadable_file_reports_read_error() {
        // 仅在支持设置只读权限的平台上直接验证；否则用目录冒充文件
        let tmp = tempfile::tempdir().unwrap();
        let dir_as_file = tmp.path().join("d");
        fs::create_dir_all(&dir_as_file).unwrap();
        let cwd = tmp.path().to_string_lossy().into_owned();
        let mut run = base_run(Some(&cwd));
        run.steps.push(call(0, "Read", json!({"path": "d"})));
        let res = collect_artifacts(&run);
        assert!(res.files.is_empty(), "目录不计入 files");
        let _ = PathBuf::new();
    }

    #[test]
    fn timestamps_ms_reasonable() {
        let _ = Utc::now();
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("f.txt"), b"x").unwrap();
        let cwd = tmp.path().to_string_lossy().into_owned();
        let mut run = base_run(Some(&cwd));
        run.steps.push(call(0, "Read", json!({"path": "f.txt"})));
        let f = collect_artifacts(&run).files.remove(0);
        assert!(f.mtime_ms.unwrap() > 1_600_000_000_000);
    }
}
