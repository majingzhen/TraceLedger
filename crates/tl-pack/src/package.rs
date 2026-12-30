//! Job 包组装：staging 目录、job 命名、manifest 与文件落盘。
//!
//! Packager 只消费调用方已脱敏的数据，不读取任何原始会话/原始文件，不执行脱敏与复扫。

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tl_ir::{GitCommit, Profile};
use tl_redact::RedactReport;

use crate::manifest::{
    Manifest, ManifestFile, ManifestMeta, PackageAction, PackageParseStatus, PACKAGE_SCHEMA_VERSION,
};

/// 打包错误（Display 为可读中文）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackError {
    UnsafePath(String),
    Io(String),
    InvalidInput(String),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::UnsafePath(p) => write!(f, "不安全的包内路径：{}", p),
            PackError::Io(msg) => write!(f, "包写入失败：{}", msg),
            PackError::InvalidInput(msg) => write!(f, "打包输入不合法：{}", msg),
        }
    }
}

impl std::error::Error for PackError {}

/// 待写入的产物文件（`rel_path` 为相对包根的路径，如 `artifacts/src/a.ts`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageFile {
    pub rel_path: String,
    pub role: String,
    pub action: PackageAction,
    pub content: Option<Vec<u8>>,
    /// 仅在 `metadata_only` 时采用（源文件大小）；其余动作由 Packager 实测覆盖。
    pub size: u64,
    /// 仅在 `metadata_only` 时采用（源文件哈希）；其余动作由 Packager 实测覆盖。
    pub sha256: String,
    pub source_sha256: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedDiff {
    pub path: String,
    pub patch: String,
}

/// 已脱敏的 Git 段（`git/commits.json` 含 base/head 与脱敏后的 commits 数组，`git/diffs/*.diff` 为脱敏后的 patch）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RedactedGitPackage {
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    pub commits: Vec<GitCommit>,
    pub diffs: Vec<RedactedDiff>,
}

#[derive(Debug, Clone)]
pub struct PackageInput {
    pub out_root: PathBuf,
    /// 用于 job 命名的来源标识（通常为 RunIR.id）。
    pub run_id_source: String,
    /// 写入 manifest 的 run_id（RunIR.id）。
    pub run_id: String,
    pub profile: Profile,
    pub parse_status: PackageParseStatus,
    pub archived_reason: Option<String>,
    pub manifest_meta: ManifestMeta,
    pub ruleset_version: String,
    pub lexicon_hash: String,
    /// 调用方已脱敏的单行紧凑 RunIR JSON；`parse_status=archived` 时不写入。
    pub redacted_run_json: Option<String>,
    pub redacted_report: RedactReport,
    pub files: Vec<PackageFile>,
    pub git: Option<RedactedGitPackage>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedPackage {
    pub staging_dir: PathBuf,
    pub final_dir: PathBuf,
    pub job_name: String,
    pub manifest_path: PathBuf,
    pub report_path: PathBuf,
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn unique_suffix() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}{:x}", nanos, std::process::id(), n)
}

/// 校验相对路径：必须相对、无 `..`、无盘符、无前导 `/`、无空段。
pub fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') {
        return false;
    }
    if rel.contains('\0') || rel.contains('\\') {
        // 统一要求 `/` 分隔，避免平台差异
        return false;
    }
    let bytes = rel.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        if part.contains(':') {
            return false;
        }
    }
    true
}

fn check_rel(rel: &str) -> Result<(), PackError> {
    if is_safe_rel_path(rel) {
        Ok(())
    } else {
        Err(PackError::UnsafePath(rel.to_string()))
    }
}

fn io_err(path: &Path, err: std::io::Error) -> PackError {
    PackError::Io(format!("{}：{}", path.display(), err))
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), PackError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    fs::write(path, bytes).map_err(|e| io_err(path, e))
}

/// 将任意路径 / 名称转为安全文件名片段（仅 `[A-Za-z0-9._-]`，非空）。
pub fn safe_file_stem(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or("");
    let mut out = String::new();
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('.').to_string();
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed
    }
}

fn pick_job_name(out_root: &Path, hash8: &str) -> String {
    let base = format!("job_{}", hash8);
    if !out_root.join(&base).exists() {
        return base;
    }
    let mut n = 2;
    loop {
        let candidate = format!("{}-{}", base, n);
        if !out_root.join(&candidate).exists() {
            return candidate;
        }
        n += 1;
    }
}

/// 在 `out_root/.staging_<unique>/` 中组装 job 包，但不重命名到最终目录（由调用方复扫 PASS 后执行）。
pub fn create_package(input: &PackageInput) -> Result<StagedPackage, PackError> {
    // 1. 输入与路径校验（先整体校验，避免留下半成品 staging）
    for file in &input.files {
        check_rel(&file.rel_path)?;
        match file.action {
            PackageAction::MetadataOnly => {
                if file.content.is_some() {
                    return Err(PackError::InvalidInput(format!(
                        "metadata_only 文件不应携带正文：{}",
                        file.rel_path
                    )));
                }
            }
            _ => {
                if file.content.is_none() {
                    return Err(PackError::InvalidInput(format!(
                        "待写入文件缺少正文：{}",
                        file.rel_path
                    )));
                }
            }
        }
    }
    let redacted_run_json = match input.parse_status {
        PackageParseStatus::Parsed => {
            let raw = input.redacted_run_json.as_deref().ok_or_else(|| {
                PackError::InvalidInput("parsed 会话缺少 redacted_run_json".to_string())
            })?;
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.contains('\n') {
                return Err(PackError::InvalidInput(
                    "redacted_run_json 必须是单行非空 JSON".to_string(),
                ));
            }
            Some(format!("{}\n", trimmed))
        }
        PackageParseStatus::Archived => None,
    };

    fs::create_dir_all(&input.out_root).map_err(|e| io_err(&input.out_root, e))?;
    let hash8: String = sha256_hex(input.run_id_source.as_bytes()).chars().take(8).collect();
    let job_name = pick_job_name(&input.out_root, &hash8);
    let staging_dir = input.out_root.join(format!(".staging_{}", unique_suffix()));
    let final_dir = input.out_root.join(&job_name);
    fs::create_dir_all(&staging_dir).map_err(|e| io_err(&staging_dir, e))?;

    let mut manifest_files: Vec<ManifestFile> = Vec::new();

    // 2. trajectory
    if let Some(run_json) = &redacted_run_json {
        let rel = "trajectory/run.redacted.jsonl".to_string();
        let bytes = run_json.as_bytes();
        write_bytes(&staging_dir.join(&rel), bytes)?;
        manifest_files.push(ManifestFile {
            path: rel,
            role: "trajectory".to_string(),
            action: PackageAction::Written,
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            source_sha256: None,
            reason: None,
        });
    }

    // 3. artifacts
    for file in &input.files {
        if file.action == PackageAction::MetadataOnly {
            manifest_files.push(ManifestFile {
                path: file.rel_path.clone(),
                role: file.role.clone(),
                action: PackageAction::MetadataOnly,
                size: file.size,
                sha256: file.sha256.clone(),
                source_sha256: Some(
                    file.source_sha256
                        .clone()
                        .unwrap_or_else(|| file.sha256.clone()),
                ),
                reason: file.reason.clone(),
            });
            continue;
        }
        let bytes = file.content.as_deref().unwrap_or(&[]);
        write_bytes(&staging_dir.join(&file.rel_path), bytes)?;
        manifest_files.push(ManifestFile {
            path: file.rel_path.clone(),
            role: file.role.clone(),
            action: file.action,
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
            source_sha256: file.source_sha256.clone(),
            reason: file.reason.clone(),
        });
    }

    // 4. git
    if let Some(git) = &input.git {
        let commits_rel = "git/commits.json".to_string();
        #[derive(Serialize)]
        struct GitCommitsFile<'a> {
            base_sha: Option<&'a str>,
            head_sha: Option<&'a str>,
            commits: &'a [GitCommit],
        }
        let commits_doc = GitCommitsFile {
            base_sha: git.base_sha.as_deref(),
            head_sha: git.head_sha.as_deref(),
            commits: &git.commits,
        };
        let mut commits_text = serde_json::to_string_pretty(&commits_doc)
            .map_err(|e| PackError::InvalidInput(format!("commits 序列化失败：{}", e)))?;
        commits_text.push('\n');
        write_bytes(&staging_dir.join(&commits_rel), commits_text.as_bytes())?;
        manifest_files.push(ManifestFile {
            path: commits_rel,
            role: "git".to_string(),
            action: PackageAction::Written,
            size: commits_text.len() as u64,
            sha256: sha256_hex(commits_text.as_bytes()),
            source_sha256: None,
            reason: None,
        });
        for (i, diff) in git.diffs.iter().enumerate() {
            let rel = format!("git/diffs/{:02}-{}.diff", i + 1, safe_file_stem(&diff.path));
            let bytes = diff.patch.as_bytes();
            write_bytes(&staging_dir.join(&rel), bytes)?;
            manifest_files.push(ManifestFile {
                path: rel,
                role: "git".to_string(),
                action: PackageAction::Written,
                size: bytes.len() as u64,
                sha256: sha256_hex(bytes),
                source_sha256: None,
                reason: None,
            });
        }
    }

    // 5. redact_report.json（2 空格缩进 + 结尾换行）
    let mut report_text = serde_json::to_string_pretty(&input.redacted_report)
        .map_err(|e| PackError::InvalidInput(format!("报告序列化失败：{}", e)))?;
    report_text.push('\n');
    write_bytes(&staging_dir.join("redact_report.json"), report_text.as_bytes())?;
    manifest_files.push(ManifestFile {
        path: "redact_report.json".to_string(),
        role: "report".to_string(),
        action: PackageAction::Written,
        size: report_text.len() as u64,
        sha256: sha256_hex(report_text.as_bytes()),
        source_sha256: None,
        reason: None,
    });

    // 6. RULESET_VERSION
    let version_text = format!("{}\n", input.ruleset_version);
    write_bytes(&staging_dir.join("RULESET_VERSION"), version_text.as_bytes())?;
    manifest_files.push(ManifestFile {
        path: "RULESET_VERSION".to_string(),
        role: "meta".to_string(),
        action: PackageAction::Written,
        size: version_text.len() as u64,
        sha256: sha256_hex(version_text.as_bytes()),
        source_sha256: None,
        reason: None,
    });

    // 7. manifest.json（最后写入，不列入 files[]）
    manifest_files.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = Manifest {
        schema_version: PACKAGE_SCHEMA_VERSION,
        traceledger_version: env!("CARGO_PKG_VERSION").to_string(),
        run_id: input.run_id.clone(),
        job_name: job_name.clone(),
        harness: input.manifest_meta.harness.clone(),
        parse_status: input.parse_status,
        profile: input.profile.as_str().to_string(),
        ruleset_version: input.ruleset_version.clone(),
        lexicon_hash: input.lexicon_hash.clone(),
        created_at: input.created_at,
        adapter_id: input.manifest_meta.adapter_id.clone(),
        adapter_version: input.manifest_meta.adapter_version.clone(),
        source_session_id: sha256_hex(input.run_id.as_bytes())
            .chars()
            .take(16)
            .collect(),
        archived_reason: input.archived_reason.clone(),
        files: manifest_files,
        warnings: Vec::new(),
    };
    let mut manifest_text = serde_json::to_string_pretty(&manifest)
        .map_err(|e| PackError::InvalidInput(format!("manifest 序列化失败：{}", e)))?;
    manifest_text.push('\n');
    write_bytes(&staging_dir.join("manifest.json"), manifest_text.as_bytes())?;

    Ok(StagedPackage {
        manifest_path: staging_dir.join("manifest.json"),
        report_path: staging_dir.join("redact_report.json"),
        staging_dir,
        final_dir,
        job_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::collections::BTreeMap;
    use tl_redact::{
        report::{ReportSummary, REPORT_SCHEMA_VERSION}, CategoryCounts, RedactReport, RescanInfo,
        RescanStatus,
    };

    fn clock() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 25, 10, 0, 0).unwrap()
    }

    fn report() -> RedactReport {
        RedactReport {
            schema_version: REPORT_SCHEMA_VERSION,
            ruleset_version: "1.3.0".into(),
            lexicon_hash: "a".repeat(64),
            profile: Profile::Annotation,
            generated_at: clock(),
            summary: ReportSummary {
                total_hits: 2,
                categories: CategoryCounts {
                    pii: 2,
                    ..Default::default()
                },
            },
            samples: Vec::new(),
            heuristics: Vec::new(),
            rescan: RescanInfo {
                status: RescanStatus::Pending,
                hits: BTreeMap::new(),
            },
        }
    }

    fn input(out_root: &Path, profile: Profile, status: PackageParseStatus) -> PackageInput {
        let files = vec![
            PackageFile {
                rel_path: "artifacts/src/[CLIENT_1]/a.ts".into(),
                role: "output".into(),
                action: PackageAction::Written,
                content: Some(b"export const x = \"[PHONE_1]\";\n".to_vec()),
                size: 0,
                sha256: String::new(),
                source_sha256: Some("b".repeat(64)),
                reason: None,
            },
            PackageFile {
                rel_path: "artifacts/assets/logo.png".into(),
                role: "input".into(),
                action: PackageAction::MetadataOnly,
                content: None,
                size: 39,
                sha256: "c".repeat(64),
                source_sha256: Some("c".repeat(64)),
                reason: None,
            },
        ];
        PackageInput {
            out_root: out_root.to_path_buf(),
            run_id_source: "run_synthetic_001".into(),
            run_id: "run_synthetic_001".into(),
            profile,
            parse_status: status,
            archived_reason: if status == PackageParseStatus::Archived {
                Some("仅归档".into())
            } else {
                None
            },
            manifest_meta: ManifestMeta {
                harness: "dsh".into(),
                adapter_id: "dsh".into(),
                adapter_version: "1.0.0".into(),
            },
            ruleset_version: "1.3.0".into(),
            lexicon_hash: "d".repeat(64),
            redacted_run_json: if status == PackageParseStatus::Parsed {
                Some("{\"id\":\"run_synthetic_001\",\"extensions\":{}}".into())
            } else {
                None
            },
            redacted_report: report(),
            files,
            git: Some(RedactedGitPackage {
                base_sha: Some("1".repeat(40)),
                head_sha: Some("2".repeat(40)),
                commits: vec![GitCommit {
                    sha: "2".repeat(40),
                    short_sha: "2222222".into(),
                    time: Some(clock()),
                    message: "fix: [CLIENT_1]".into(),
                }],
                diffs: vec![RedactedDiff {
                    path: "src/[CLIENT_1]/a.ts".into(),
                    patch: "diff --git a/src/[CLIENT_1]/a.ts b/src/[CLIENT_1]/a.ts\n".into(),
                }],
            }),
            created_at: clock(),
        }
    }

    #[test]
    fn staging_tree_manifest_and_hashes_are_exact() {
        let tmp = tempfile::tempdir().unwrap();
        let staged = create_package(&input(tmp.path(), Profile::Annotation, PackageParseStatus::Parsed)).unwrap();
        let dir = &staged.staging_dir;
        assert!(dir.file_name().unwrap().to_string_lossy().starts_with(".staging_"));
        assert_eq!(staged.job_name, format!("job_{}", &sha256_hex(b"run_synthetic_001")[..8]));
        assert!(!staged.final_dir.exists(), "Packager 不自行重命名到最终目录");

        for rel in [
            "manifest.json",
            "trajectory/run.redacted.jsonl",
            "artifacts/src/[CLIENT_1]/a.ts",
            "git/commits.json",
            "git/diffs/01-a.ts.diff",
            "redact_report.json",
            "RULESET_VERSION",
        ] {
            assert!(dir.join(rel).exists(), "缺少 {}", rel);
        }
        assert!(!dir.join("artifacts/assets/logo.png").exists(), "metadata_only 不落文件");
        assert!(!dir.join("raw").exists());

        let m: Manifest = serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m.schema_version, 1);
        assert_eq!(m.run_id, "run_synthetic_001");
        assert_eq!(m.parse_status, PackageParseStatus::Parsed);
        assert_eq!(m.profile, "annotation");
        assert_eq!(m.ruleset_version, "1.3.0");
        assert_eq!(m.source_session_id, sha256_hex(b"run_synthetic_001")[..16].to_string());
        assert!(m.archived_reason.is_none());
        assert!(m.warnings.is_empty());

        // files[] 覆盖除 manifest 外的全部文件，按路径排序
        let paths: Vec<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
        let mut expected_paths = vec![
            "RULESET_VERSION",
            "artifacts/assets/logo.png",
            "artifacts/src/[CLIENT_1]/a.ts",
            "git/commits.json",
            "git/diffs/01-a.ts.diff",
            "redact_report.json",
            "trajectory/run.redacted.jsonl",
        ];
        expected_paths.sort();
        assert_eq!(paths, expected_paths);
        // 磁盘实际文件的 size / sha256 独立一致
        for f in &m.files {
            if f.action == PackageAction::MetadataOnly {
                assert_eq!(f.size, 39);
                assert_eq!(f.sha256, "c".repeat(64));
                assert_eq!(f.source_sha256, Some("c".repeat(64)));
                continue;
            }
            let bytes = fs::read(dir.join(&f.path)).unwrap();
            assert_eq!(f.size, bytes.len() as u64, "{}", f.path);
            assert_eq!(f.sha256, sha256_hex(&bytes), "{}", f.path);
        }
        let report_text = fs::read_to_string(dir.join("redact_report.json")).unwrap();
        assert!(report_text.contains("\n  \"schema_version\": 1"));
        assert!(report_text.ends_with("}\n"));
        assert_eq!(fs::read_to_string(dir.join("RULESET_VERSION")).unwrap(), "1.3.0\n");
        // git/commits.json：脱敏后的 commits 数组 + base/head
        let commits_doc: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("git/commits.json")).unwrap()).unwrap();
        assert_eq!(commits_doc["base_sha"], serde_json::json!("1".repeat(40)));
        assert_eq!(commits_doc["head_sha"], serde_json::json!("2".repeat(40)));
        assert_eq!(commits_doc["commits"].as_array().unwrap().len(), 1);
        assert_eq!(commits_doc["commits"][0]["message"], "fix: [CLIENT_1]");
        assert_eq!(
            fs::read_to_string(dir.join("trajectory/run.redacted.jsonl")).unwrap(),
            "{\"id\":\"run_synthetic_001\",\"extensions\":{}}\n"
        );
    }

    #[test]
    fn same_input_twice_is_byte_identical_and_conflict_gets_suffix() {
        let tmp = tempfile::tempdir().unwrap();
        let first = create_package(&input(tmp.path(), Profile::Annotation, PackageParseStatus::Parsed)).unwrap();
        fs::rename(&first.staging_dir, &first.final_dir).unwrap();
        let second = create_package(&input(tmp.path(), Profile::Annotation, PackageParseStatus::Parsed)).unwrap();
        assert_eq!(second.job_name, format!("{}-2", first.job_name));

        let files = |dir: &Path| -> BTreeMap<String, Vec<u8>> {
            let mut out = BTreeMap::new();
            let mut stack = vec![dir.to_path_buf()];
            while let Some(d) = stack.pop() {
                for e in fs::read_dir(&d).unwrap().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else {
                        let rel = p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                        out.insert(rel, fs::read(&p).unwrap());
                    }
                }
            }
            out
        };
        let a = files(&first.final_dir);
        let b = files(&second.staging_dir);
        let mut a_manifest: serde_json::Value = serde_json::from_slice(&a["manifest.json"]).unwrap();
        let mut b_manifest: serde_json::Value = serde_json::from_slice(&b["manifest.json"]).unwrap();
        a_manifest["job_name"] = serde_json::Value::Null;
        b_manifest["job_name"] = serde_json::Value::Null;
        assert_eq!(a_manifest, b_manifest);
        for (k, v) in &a {
            if k == "manifest.json" {
                continue;
            }
            assert_eq!(b.get(k), Some(v), "{} 内容应一致", k);
        }
    }

    #[test]
    fn unsafe_paths_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        for bad in ["../evil", "C:\\x", "/abs", "a/../../b", "a\\b", ""] {
            let mut inp = input(tmp.path(), Profile::Annotation, PackageParseStatus::Parsed);
            inp.files[0].rel_path = bad.to_string();
            match create_package(&inp).unwrap_err() {
                PackError::UnsafePath(_) => {}
                other => panic!("{} 应返回 UnsafePath，实际 {:?}", bad, other),
            }
        }
        // 校验失败不应留下 staging
        let leftovers: Vec<_> = fs::read_dir(tmp.path()).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "非法输入不应创建 staging：{:?}", leftovers);
    }

    #[test]
    fn archived_has_no_trajectory_and_keeps_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let staged = create_package(&input(tmp.path(), Profile::Internal, PackageParseStatus::Archived)).unwrap();
        assert!(!staged.staging_dir.join("trajectory").exists());
        let m: Manifest = serde_json::from_str(&fs::read_to_string(&staged.manifest_path).unwrap()).unwrap();
        assert_eq!(m.parse_status, PackageParseStatus::Archived);
        assert_eq!(m.archived_reason.as_deref(), Some("仅归档"));
        assert_eq!(m.profile, "internal");
        assert!(m.files.iter().all(|f| !f.path.starts_with("trajectory/")));
        assert!(!staged.staging_dir.join("raw").exists());
    }

    #[test]
    fn written_content_never_contains_unredacted_placeholders_of_raw() {
        let tmp = tempfile::tempdir().unwrap();
        let mut inp = input(tmp.path(), Profile::Annotation, PackageParseStatus::Parsed);
        inp.files[0].content = Some(b"clean [PHONE_1]\n".to_vec());
        let staged = create_package(&inp).unwrap();
        let mut all = String::new();
        for rel in ["manifest.json", "trajectory/run.redacted.jsonl", "redact_report.json", "RULESET_VERSION", "git/commits.json"] {
            all.push_str(&fs::read_to_string(staged.staging_dir.join(rel)).unwrap());
        }
        assert!(!all.contains("/Users/alex"));
        assert!(!all.contains("13812345678"));
    }
}
