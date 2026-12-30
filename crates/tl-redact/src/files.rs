//! 文件策略管线：按固定顺序判定每个文件的去向（written / truncated / marker / metadata_only / skipped）。

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use tl_ir::FileRole;

use crate::detector::DetectCtx;
use crate::engine::{redact_text, Hit};
use crate::session_map::SessionMap;
use crate::span::CategoryId;
use crate::util::{sha256_file, sha256_hex};

/// 标记文件（密钥类）写入包内的固定内容。
pub const SECRET_FILE_MARKER: &str = "[REDACTED_SECRET_FILE]\n";

/// 单次读取头 / 尾的字节数。
const EDGE_BYTES: usize = 4096;
/// 二进制探测窗口：首 8KB。
const PROBE_BYTES: usize = 8 * 1024;
/// `unlimited` 档的安全上限：100MB。
const HARD_LIMIT: u64 = 100 * 1024 * 1024;

/// 大文件阈值（与设置页选项一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BigFileThreshold {
    #[serde(rename = "2MB")]
    Mb2,
    #[serde(rename = "10MB")]
    Mb10,
    #[serde(rename = "unlimited")]
    Unlimited,
}

impl BigFileThreshold {
    /// 阈值字节数；`Unlimited` 无阈值（仅受 100MB 安全上限约束）。
    pub fn bytes(self) -> Option<u64> {
        match self {
            BigFileThreshold::Mb2 => Some(2 * 1024 * 1024),
            BigFileThreshold::Mb10 => Some(10 * 1024 * 1024),
            BigFileThreshold::Unlimited => None,
        }
    }
}

/// 二进制文件策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryPolicy {
    MetadataOnly,
    TruncateHash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilePolicy {
    pub big_file_threshold: BigFileThreshold,
    pub binary_policy: BinaryPolicy,
}

impl Default for FilePolicy {
    fn default() -> Self {
        Self {
            big_file_threshold: BigFileThreshold::Mb10,
            binary_policy: BinaryPolicy::MetadataOnly,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInput {
    pub path: String,
    pub role: FileRole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileAction {
    Written,
    Truncated,
    Marker,
    MetadataOnly,
    Skipped,
}

/// `content` 的 JSON 表示：合法 UTF-8 时序列化为字符串（便于人工复核快照），
/// 否则退化为字节数组；反序列化两者皆可。
mod content_serde {
    use std::fmt;

    use serde::de::{self, SeqAccess, Visitor};
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            None => s.serialize_none(),
            Some(bytes) => match std::str::from_utf8(bytes) {
                Ok(text) => s.serialize_some(text),
                Err(_) => s.serialize_some(bytes),
            },
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        struct ContentVisitor;
        impl<'de> Visitor<'de> for ContentVisitor {
            type Value = Option<Vec<u8>>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("null、字符串或字节数组")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                d.deserialize_any(self)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Some(v.as_bytes().to_vec()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(Some(v.into_bytes()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(byte) = seq.next_element::<u8>()? {
                    out.push(byte);
                }
                Ok(Some(out))
            }
        }
        d.deserialize_any(ContentVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOutcome {
    pub source_path: String,
    pub role: FileRole,
    pub action: FileAction,
    pub artifact_rel_path: Option<String>,
    #[serde(with = "content_serde", default)]
    pub content: Option<Vec<u8>>,
    pub written_size: Option<u64>,
    /// 写入包内内容的 sha256；`metadata_only` 时为源文件 sha256。
    pub sha256: Option<String>,
    /// 源文件 sha256（`skipped` 为 None）。
    pub source_sha256: Option<String>,
    pub hits_count: usize,
    pub reason: Option<String>,
    /// 本文件命中明细（按出现顺序聚合）。
    #[serde(default)]
    pub hits: Vec<Hit>,
}

impl FileOutcome {
    fn skipped(input: &FileInput, reason: impl Into<String>) -> Self {
        Self {
            source_path: input.path.clone(),
            role: input.role,
            action: FileAction::Skipped,
            artifact_rel_path: None,
            content: None,
            written_size: None,
            sha256: None,
            source_sha256: None,
            hits_count: 0,
            reason: Some(reason.into()),
            hits: Vec::new(),
        }
    }
}

fn hits_total(hits: &[Hit]) -> usize {
    hits.iter().map(|h| h.count).sum()
}

/// 判断是否为密钥类文件（只看文件名，大小写不敏感）。
pub fn is_secret_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name == ".env" || name.starts_with(".env.") {
        return true;
    }
    if let Some((_, ext)) = name.rsplit_once('.') {
        if matches!(
            ext,
            "pem" | "key" | "p12" | "pfx" | "jks" | "keystore" | "kdbx"
        ) {
            return true;
        }
    }
    matches!(name.as_str(), "id_rsa" | "id_ed25519" | "id_dsa" | "id_ecdsa")
}

fn is_binary_ext(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "mp4"
            | "mov"
            | "mp3"
            | "wav"
            | "zip"
            | "gz"
            | "zst"
            | "pdf"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "woff"
            | "woff2"
            | "ttf"
            | "jar"
            | "class"
            | "bin"
    )
}

/// 预检分类结果（只读判定，不脱敏、不写文件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewAction {
    WriteText,
    TruncateText,
    TruncateBinary,
    MetadataOnly,
    Marker,
    Missing,
    Unreadable,
    OverHardLimit,
}

/// 与 `decide_files` 同顺序的只读分类（供预检预演；不调用 `redact_text`）。
pub fn preview_file_action(path: &Path, policy: &FilePolicy) -> PreviewAction {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return PreviewAction::Missing,
        Err(_) => return PreviewAction::Unreadable,
    };
    if !meta.is_file() {
        return PreviewAction::Unreadable;
    }
    let size = meta.len();
    if policy.big_file_threshold == BigFileThreshold::Unlimited && size > HARD_LIMIT {
        return PreviewAction::OverHardLimit;
    }
    if is_secret_file(path) {
        return PreviewAction::Marker;
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(_) => return PreviewAction::Unreadable,
    };
    let probe = &bytes[..bytes.len().min(PROBE_BYTES)];
    let is_binary = is_binary_ext(path) || probe.contains(&0) || std::str::from_utf8(&bytes).is_err();
    if is_binary {
        return if policy.binary_policy == BinaryPolicy::MetadataOnly {
            PreviewAction::MetadataOnly
        } else {
            PreviewAction::TruncateBinary
        };
    }
    let over = matches!(policy.big_file_threshold.bytes(), Some(limit) if size > limit);
    if over {
        PreviewAction::TruncateText
    } else {
        PreviewAction::WriteText
    }
}

/// 安全文件名基线：保留相对路径结构；绝对路径 / 越界（含 `..`）用 `external/<sha8>_<basename>`。
/// 真正的路径脱敏在打包前由 T2-13 调用 `redact_path_str` 完成。
fn artifact_rel_path(source_path: &str, source_sha: &str) -> String {
    let norm = source_path.replace('\\', "/");
    let basename_raw = norm.rsplit('/').next().unwrap_or("");
    let basename = if basename_raw.is_empty() || basename_raw == "." || basename_raw == ".." {
        "file"
    } else {
        basename_raw
    };
    let prefix: String = source_sha.chars().take(8).collect();
    let external = || format!("external/{}_{}", prefix, basename);
    let is_abs = norm.starts_with('/')
        || (norm.len() >= 2 && norm.as_bytes()[0].is_ascii_alphabetic() && norm.as_bytes()[1] == b':');
    if is_abs {
        return external();
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in norm.split('/') {
        match comp {
            "" | "." => {}
            ".." => return external(),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return external();
    }
    parts.join("/")
}

fn valid_utf8_prefix(bytes: &[u8], max: usize) -> &[u8] {
    let n = bytes.len().min(max);
    match std::str::from_utf8(&bytes[..n]) {
        Ok(_) => &bytes[..n],
        Err(e) => &bytes[..e.valid_up_to()],
    }
}

fn valid_utf8_suffix_start(bytes: &[u8], max: usize) -> usize {
    let mut start = bytes.len().saturating_sub(max);
    // 跳过续字节（0b10xx_xxxx），保证从字符起始字节开始
    while start < bytes.len() && (bytes[start] & 0xC0) == 0x80 {
        start += 1;
    }
    start
}

fn decide_readable(
    input: &FileInput,
    path: &Path,
    bytes: &[u8],
    size: u64,
    ctx: &DetectCtx,
    policy: &FilePolicy,
    map: &mut SessionMap,
) -> Result<FileOutcome, FileOutcome> {
    let source_sha = sha256_hex(bytes);

    // 2. 密钥文件：读取原件仅用于计算 source_sha256 与大小，不保留原文
    if is_secret_file(path) {
        let content = SECRET_FILE_MARKER.as_bytes().to_vec();
        let hits = vec![Hit {
            category: CategoryId::Credential,
            rule_id: "file.secret_file".to_string(),
            placeholder: "[REDACTED_SECRET_FILE]".to_string(),
            count: 1,
            excerpt: "[REDACTED_SECRET_FILE]".to_string(),
        }];
        return Ok(FileOutcome {
            source_path: input.path.clone(),
            role: input.role,
            action: FileAction::Marker,
            artifact_rel_path: Some(artifact_rel_path(&input.path, &source_sha)),
            sha256: Some(sha256_hex(&content)),
            written_size: Some(content.len() as u64),
            content: Some(content),
            source_sha256: Some(source_sha),
            hits_count: 1,
            reason: None,
            hits,
        });
    }

    // 3. 二进制判定：扩展名白名单 / 首 8KB 含 NUL / 非合法 UTF-8 文本
    let probe = &bytes[..bytes.len().min(PROBE_BYTES)];
    let is_binary = is_binary_ext(path) || probe.contains(&0) || std::str::from_utf8(bytes).is_err();
    if is_binary {
        if policy.binary_policy == BinaryPolicy::MetadataOnly {
            return Ok(FileOutcome {
                source_path: input.path.clone(),
                role: input.role,
                action: FileAction::MetadataOnly,
                artifact_rel_path: None,
                content: None,
                written_size: None,
                sha256: Some(source_sha.clone()),
                source_sha256: Some(source_sha),
                hits_count: 0,
                reason: None,
                hits: Vec::new(),
            });
        }
        // truncate_hash：头尾各 4KB 按 UTF-8 lossy 转文本 → 分别脱敏 → 中插标记
        // lossy 转文本并去掉 NUL（否则产物会被判为二进制，无法通过复扫门禁）
        let head_text = String::from_utf8_lossy(&bytes[..bytes.len().min(EDGE_BYTES)])
            .replace('\0', "\u{FFFD}");
        let tail_start = bytes.len().saturating_sub(EDGE_BYTES);
        let tail_text = String::from_utf8_lossy(&bytes[tail_start..]).replace('\0', "\u{FFFD}");
        let head_red = redact_text(&head_text, ctx, map);
        let tail_red = redact_text(&tail_text, ctx, map);
        let mut hits = head_red.hits;
        append_hits(&mut hits, tail_red.hits);
        let out = format!(
            "{}\n[BINARY_TRUNCATED total_bytes={}]\n{}",
            head_red.text, size, tail_red.text
        );
        let content = out.into_bytes();
        let hits_count = hits_total(&hits);
        return Ok(FileOutcome {
            source_path: input.path.clone(),
            role: input.role,
            action: FileAction::Truncated,
            artifact_rel_path: Some(artifact_rel_path(&input.path, &source_sha)),
            sha256: Some(sha256_hex(&content)),
            written_size: Some(content.len() as u64),
            content: Some(content),
            source_sha256: Some(source_sha),
            hits_count,
            reason: None,
            hits,
        });
    }

    // 4. 文本：阈值内全文脱敏 → written；超阈值截断头尾 → truncated
    let text = std::str::from_utf8(bytes).expect("已判定为合法 UTF-8");
    let limit = policy.big_file_threshold.bytes();
    let over_threshold = matches!(limit, Some(limit) if size > limit);
    if !over_threshold {
        let red = redact_text(text, ctx, map);
        let content = red.text.into_bytes();
        let hits_count = hits_total(&red.hits);
        return Ok(FileOutcome {
            source_path: input.path.clone(),
            role: input.role,
            action: FileAction::Written,
            artifact_rel_path: Some(artifact_rel_path(&input.path, &source_sha)),
            sha256: Some(sha256_hex(&content)),
            written_size: Some(content.len() as u64),
            content: Some(content),
            source_sha256: Some(source_sha),
            hits_count,
            reason: None,
            hits: red.hits,
        });
    }

    let head = std::str::from_utf8(valid_utf8_prefix(bytes, EDGE_BYTES)).expect("前缀已按字符边界截断");
    let tail_start = valid_utf8_suffix_start(bytes, EDGE_BYTES);
    let tail = std::str::from_utf8(&bytes[tail_start..]).expect("后缀已按字符边界截断");
    let head_red = redact_text(head, ctx, map);
    let tail_red = redact_text(tail, ctx, map);
    let mut hits = head_red.hits;
    append_hits(&mut hits, tail_red.hits);
    let out = format!(
        "{}\n[TRUNCATED total_bytes={} sha256={}]\n{}",
        head_red.text, size, source_sha, tail_red.text
    );
    let content = out.into_bytes();
    let hits_count = hits_total(&hits);
    Ok(FileOutcome {
        source_path: input.path.clone(),
        role: input.role,
        action: FileAction::Truncated,
        artifact_rel_path: Some(artifact_rel_path(&input.path, &source_sha)),
        sha256: Some(sha256_hex(&content)),
        written_size: Some(content.len() as u64),
        content: Some(content),
        source_sha256: Some(source_sha),
        hits_count,
        reason: None,
        hits,
    })
}

fn decide_one(
    input: &FileInput,
    ctx: &DetectCtx,
    policy: &FilePolicy,
    map: &mut SessionMap,
) -> FileOutcome {
    let path = Path::new(&input.path);
    // 1. 存在性 / 可读性
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return FileOutcome::skipped(input, "missing");
        }
        Err(e) => return FileOutcome::skipped(input, format!("unreadable: {}", e)),
    };
    if !meta.is_file() {
        return FileOutcome::skipped(input, "unreadable: 不是普通文件");
    }
    let size = meta.len();
    if policy.big_file_threshold == BigFileThreshold::Unlimited && size > HARD_LIMIT {
        return FileOutcome::skipped(input, "over_hard_limit");
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => return FileOutcome::skipped(input, format!("unreadable: {}", e)),
    };
    match decide_readable(input, path, &bytes, size, ctx, policy, map) {
        Ok(outcome) => outcome,
        Err(skipped) => skipped,
    }
}

fn append_hits(acc: &mut Vec<Hit>, incoming: Vec<Hit>) {
    for hit in incoming {
        if let Some(existing) = acc
            .iter_mut()
            .find(|h| h.rule_id == hit.rule_id && h.placeholder == hit.placeholder)
        {
            existing.count += hit.count;
        } else {
            acc.push(hit);
        }
    }
}

/// 按给定顺序处理文件列表，返回与输入一一对应的结果；单个文件失败不中断其他文件。
/// 所有文件共享同一个 `map`（同一原始串跨文件得到同一占位符）。
pub fn decide_files(
    inputs: &[FileInput],
    ctx: &DetectCtx,
    policy: &FilePolicy,
    map: &mut SessionMap,
) -> Vec<FileOutcome> {
    inputs
        .iter()
        .map(|input| decide_one(input, ctx, policy, map))
        .collect()
}

/// 仅计算源文件哈希（供调用方预检/校验；不读取正文留在内存）。
pub fn source_hash(path: &Path) -> io::Result<(String, u64)> {
    sha256_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::Lexicon;
    use crate::ruleset::RuleSet;
    use std::fs;
    use std::path::PathBuf;
    use tl_ir::Profile;

    fn builtin() -> (RuleSet, Lexicon) {
        (RuleSet::builtin().unwrap(), Lexicon::builtin().unwrap())
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static SEQ: AtomicU32 = AtomicU32::new(0);
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "tl_redact_files_{}_{}_{}",
                tag,
                std::process::id(),
                n
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn write(&self, rel: &str, bytes: &[u8]) -> String {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&full, bytes).unwrap();
            full.to_string_lossy().into_owned()
        }

        fn write_text(&self, rel: &str, text: &str) -> String {
            self.write(rel, text.as_bytes())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn input(path: &str) -> FileInput {
        FileInput {
            path: path.to_string(),
            role: FileRole::Output,
        }
    }

    #[test]
    fn text_written_with_hash_and_placeholder() {
        let dir = TempDir::new("written");
        let p = dir.write_text("a.txt", "联系 13812345678 谢谢");
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new());
        let o = &out[0];
        assert_eq!(o.action, FileAction::Written);
        assert_eq!(o.content.as_deref(), Some("联系 [PHONE_1] 谢谢".as_bytes()));
        assert_eq!(o.source_sha256.as_deref(), Some(sha256_hex("联系 13812345678 谢谢".as_bytes()).as_str()));
        assert_eq!(o.sha256.as_deref(), Some(sha256_hex(o.content.as_ref().unwrap()).as_str()));
        assert_ne!(o.sha256, o.source_sha256);
        assert_eq!(o.written_size, Some(o.content.as_ref().unwrap().len() as u64));
        assert_eq!(o.hits_count, 1);
        assert_eq!(o.hits.len(), 1);
        assert!(o.artifact_rel_path.is_some());
        assert!(o.reason.is_none());
    }

    #[test]
    fn env_secret_file_is_marker_and_never_leaks() {
        let dir = TempDir::new("env");
        let secret_body = "SECRET=super-secret-value-xyz\nDB_PASSWORD=s3cret\n";
        let p = dir.write_text(".env", secret_body);
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new());
        let o = &out[0];
        assert_eq!(o.action, FileAction::Marker);
        assert_eq!(o.content.as_deref(), Some(SECRET_FILE_MARKER.as_bytes()));
        assert_eq!(o.hits_count, 1);
        assert_eq!(o.hits[0].rule_id, "file.secret_file");
        assert_eq!(o.hits[0].category, CategoryId::Credential);
        assert_eq!(o.source_sha256.as_deref(), Some(sha256_hex(secret_body.as_bytes()).as_str()));
        assert_eq!(o.sha256.as_deref(), Some(sha256_hex(SECRET_FILE_MARKER.as_bytes()).as_str()));
        let json = serde_json::to_string(o).unwrap();
        assert!(!json.contains("super-secret-value-xyz"));
        assert!(!json.contains("s3cret"));
        assert!(!json.contains("DB_PASSWORD"));

        // 其他密钥命名
        for name in ["id_rsa", "server.pem", ".env.local", "a.pfx", "store.jks", "cert.key"] {
            let p = dir.write_text(name, "raw-secret");
            let o = &decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new())[0];
            assert_eq!(o.action, FileAction::Marker, "{} 应为密钥文件", name);
        }
        // id_rsa.pub 不是密钥文件
        let p = dir.write_text("id_rsa.pub", "ssh-rsa public material");
        let o = &decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new())[0];
        assert_ne!(o.action, FileAction::Marker);
    }

    #[test]
    fn binary_png_is_metadata_only_and_truncate_hash_variant() {
        let dir = TempDir::new("bin");
        let mut png = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        png.extend_from_slice(b"text tail 13812345678");
        let p = dir.write("x.png", &png);
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);

        let out = decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new());
        let o = &out[0];
        assert_eq!(o.action, FileAction::MetadataOnly);
        assert!(o.content.is_none());
        assert!(o.written_size.is_none());
        assert!(o.artifact_rel_path.is_none());
        assert_eq!(o.sha256.as_deref(), Some(sha256_hex(&png).as_str()));
        assert_eq!(o.source_sha256.as_deref(), Some(sha256_hex(&png).as_str()));

        // truncate_hash：输出为合法 UTF-8 文本，含标记且脱敏头尾
        let policy = FilePolicy {
            big_file_threshold: BigFileThreshold::Mb10,
            binary_policy: BinaryPolicy::TruncateHash,
        };
        let out = decide_files(&[input(&p)], &ctx, &policy, &mut SessionMap::new());
        let o = &out[0];
        assert_eq!(o.action, FileAction::Truncated);
        let content = o.content.as_ref().unwrap();
        let text = std::str::from_utf8(content).expect("截断输出应为合法 UTF-8");
        assert!(text.contains(&format!("[BINARY_TRUNCATED total_bytes={}]", png.len())));
        assert!(!text.contains("13812345678"));
        assert!(!content.contains(&0));

        // 仅含 NUL 的未知扩展名也按二进制处理
        let p2 = dir.write("data.dat", b"abc\0def 13812345678");
        let o2 = &decide_files(&[input(&p2)], &ctx, &FilePolicy::default(), &mut SessionMap::new())[0];
        assert_eq!(o2.action, FileAction::MetadataOnly);
        // 非法 UTF-8 文本也按二进制处理
        let p3 = dir.write("bad.txt", &[0xFF, 0xFE, 0x41, 0x42]);
        let o3 = &decide_files(&[input(&p3)], &ctx, &FilePolicy::default(), &mut SessionMap::new())[0];
        assert_eq!(o3.action, FileAction::MetadataOnly);
    }

    #[test]
    fn large_text_11mb_is_truncated_with_edges_redacted() {
        let dir = TempDir::new("large");
        let mut body = String::with_capacity(11 * 1024 * 1024);
        body.push_str("HEAD 13812345678 ");
        let fill = "a".repeat(11 * 1024 * 1024);
        body.push_str(&fill);
        body.push_str(" TAIL 13900001111");
        let p = dir.write("big.txt", body.as_bytes());
        assert!(body.len() > 10 * 1024 * 1024);
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new());
        let o = &out[0];
        assert_eq!(o.action, FileAction::Truncated);
        let text = String::from_utf8(o.content.clone().unwrap()).unwrap();
        let marker = format!("[TRUNCATED total_bytes={} sha256=", body.len());
        assert!(text.contains(&marker), "应包含截断标记");
        assert!(text.contains("HEAD [PHONE_1]"), "头部应脱敏");
        assert!(text.contains("TAIL [PHONE_2]"), "尾部应脱敏");
        assert!(!text.contains("13812345678"));
        assert!(!text.contains("13900001111"));
        assert_eq!(o.sha256.as_deref(), Some(sha256_hex(o.content.as_ref().unwrap()).as_str()));
        assert_eq!(o.source_sha256.as_deref(), Some(sha256_hex(body.as_bytes()).as_str()));
        assert!(o.written_size.unwrap() < 1024 * 1024, "截断后应远小于原文");
    }

    #[test]
    fn threshold_2mb_triggers_and_unlimited_does_not() {
        let dir = TempDir::new("thr");
        let mut body = String::with_capacity(3 * 1024 * 1024 + 32);
        body.push_str("START 13812345678 ");
        body.push_str(&"b".repeat(3 * 1024 * 1024));
        body.push_str(" END 13900001111");
        let p = dir.write("three.txt", body.as_bytes());
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);

        let policy2 = FilePolicy {
            big_file_threshold: BigFileThreshold::Mb2,
            binary_policy: BinaryPolicy::MetadataOnly,
        };
        let o = &decide_files(&[input(&p)], &ctx, &policy2, &mut SessionMap::new())[0];
        assert_eq!(o.action, FileAction::Truncated);
        let text = String::from_utf8(o.content.clone().unwrap()).unwrap();
        assert!(text.contains("[TRUNCATED total_bytes="));

        let policy_unlimited = FilePolicy {
            big_file_threshold: BigFileThreshold::Unlimited,
            binary_policy: BinaryPolicy::MetadataOnly,
        };
        let o = &decide_files(&[input(&p)], &ctx, &policy_unlimited, &mut SessionMap::new())[0];
        assert_eq!(o.action, FileAction::Written);
        let text = String::from_utf8(o.content.clone().unwrap()).unwrap();
        assert!(text.starts_with("START [PHONE_1] "));
        assert!(text.ends_with(" END [PHONE_2]"));
        assert!(!text.contains("[TRUNCATED"));
    }

    #[test]
    fn missing_file_skipped_and_others_continue() {
        let dir = TempDir::new("missing");
        let ok = dir.write_text("ok.txt", "手机 13812345678");
        let missing = dir.path.join("nope.txt").to_string_lossy().into_owned();
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let inputs = vec![input(&missing), input(&ok)];
        let out = decide_files(&inputs, &ctx, &FilePolicy::default(), &mut SessionMap::new());
        assert_eq!(out[0].action, FileAction::Skipped);
        assert_eq!(out[0].reason.as_deref(), Some("missing"));
        assert!(out[0].content.is_none());
        assert_eq!(out[1].action, FileAction::Written);
        assert_eq!(out[1].content.as_deref(), Some("手机 [PHONE_1]".as_bytes()));
        assert_eq!(out[0].source_path, missing);
        assert_eq!(out[1].source_path, ok);
    }

    #[test]
    fn shared_map_across_files_and_profile_business_difference() {
        let dir = TempDir::new("shared");
        let a = dir.write_text("a.txt", "第一处 13812345678 星海银行");
        let b = dir.write_text("b.txt", "第二处 13812345678 星海银行");
        let (rs, lx) = builtin();

        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let inputs = vec![input(&a), input(&b)];
        let out = decide_files(&inputs, &ctx, &FilePolicy::default(), &mut SessionMap::new());
        let ta = String::from_utf8(out[0].content.clone().unwrap()).unwrap();
        let tb = String::from_utf8(out[1].content.clone().unwrap()).unwrap();
        assert_eq!(ta, "第一处 [PHONE_1] [CLIENT_1]");
        assert_eq!(tb, "第二处 [PHONE_1] [CLIENT_1]");
        assert_eq!(out[0].hits_count, 2);

        let ctx_i = DetectCtx::new(&rs, &lx, Profile::Internal);
        let out_i = decide_files(&inputs, &ctx_i, &FilePolicy::default(), &mut SessionMap::new());
        let ta = String::from_utf8(out_i[0].content.clone().unwrap()).unwrap();
        let tb = String::from_utf8(out_i[1].content.clone().unwrap()).unwrap();
        assert_eq!(ta, "第一处 [PHONE_1] 星海银行");
        assert_eq!(tb, "第二处 [PHONE_1] 星海银行");
    }

    #[test]
    fn artifact_rel_path_baseline() {
        let dir = TempDir::new("relpath");
        let p = dir.write_text("sub/星海银行/a.java", "class A {}");
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Internal);
        let o = &decide_files(&[input(&p)], &ctx, &FilePolicy::default(), &mut SessionMap::new())[0];
        let rel = o.artifact_rel_path.clone().unwrap();
        let expected_prefix = format!("external/{}_{}", &o.source_sha256.clone().unwrap()[..8], "a.java");
        assert_eq!(rel, expected_prefix, "绝对路径归入 external");

        // 以临时目录为 cwd 的相对路径保留相对结构
        let orig = std::env::current_dir().unwrap();
        std::env::set_current_dir(&dir.path).unwrap();
        let out = decide_files(&[input("sub/星海银行/a.java")], &ctx, &FilePolicy::default(), &mut SessionMap::new());
        std::env::set_current_dir(orig).unwrap();
        assert_eq!(out[0].artifact_rel_path.as_deref(), Some("sub/星海银行/a.java"));
        // 越界相对路径 → external
        let rel_escape = artifact_rel_path("../secret/x.txt", "0123456789abcdef");
        assert_eq!(rel_escape, "external/01234567_x.txt");
        assert_eq!(artifact_rel_path("./a/b.txt", "0123456789abcdef"), "a/b.txt");
        assert_eq!(artifact_rel_path(r"C:\Users\alex\y.txt", "0123456789abcdef"), "external/01234567_y.txt");
    }

    #[test]
    fn directory_input_is_skipped_unreadable() {
        let dir = TempDir::new("dirin");
        let sub = dir.path.join("folder");
        fs::create_dir_all(&sub).unwrap();
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out = decide_files(
            &[input(&sub.to_string_lossy())],
            &ctx,
            &FilePolicy::default(),
            &mut SessionMap::new(),
        );
        assert_eq!(out[0].action, FileAction::Skipped);
        assert!(out[0].reason.as_deref().unwrap().starts_with("unreadable:"));
    }
}
