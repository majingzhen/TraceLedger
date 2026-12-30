//! 预检 API：只读计算将写入 / 将跳过 / 风险与阻断项（零副作用：不创建目录、不写文件、不写索引）。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use tl_ir::{Profile, RunIR};
use tl_redact::{
    preview_file_action, scan_heuristics, DetectCtx, FilePolicy, HeuristicInput, Lexicon,
    PreviewAction, RuleSet,
};

use crate::collector::collect_artifacts;
use crate::dto::{
    ApiError, ExportRequest, PreflightDto, PreflightSession, RiskItem, WillSkipItem, WillWriteItem,
};
use crate::index::load_index;
use crate::paths::{default_out_dir, user_home};
use crate::registry::AdapterRegistry;
use crate::rules::{display_ruleset_version, load_active_lexicon};
use crate::scan::load_run_for_entry;
use crate::settings::AppSettings;

pub const HEURISTIC_MAX_FILE_BYTES: u64 = 1024 * 1024;
pub const HEURISTIC_MAX_FILES: usize = 200;

pub fn file_policy(settings: &AppSettings) -> FilePolicy {
    FilePolicy {
        big_file_threshold: settings.big_file_threshold,
        binary_policy: settings.binary_policy,
    }
}

/// 导出目录解析：请求值 > 设置值 > 默认 `~/Documents/TraceLedger/exports`。
pub fn resolve_out_dir_request(
    settings: &AppSettings,
    request_out: Option<&str>,
) -> PathBuf {
    if let Some(v) = request_out.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(v);
    }
    if let Some(v) = settings.out_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(v);
    }
    match user_home() {
        Some(h) => default_out_dir(&h),
        None => PathBuf::from("exports"),
    }
}

fn is_writable_dir(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    if meta.permissions().readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o222 == 0 {
            return false;
        }
    }
    true
}

/// 只做 stat / 权限检查，不创建目录。
pub fn check_out_dir_writable(out: &Path) -> Result<(), String> {
    if out.as_os_str().is_empty() {
        return Err("输出目录不可写：路径为空".to_string());
    }
    if out.exists() {
        if out.is_file() {
            return Err(format!("输出目录不可写：{} 不是目录", out.display()));
        }
        if !is_writable_dir(out) {
            return Err(format!("输出目录不可写：{} 没有写入权限", out.display()));
        }
        return Ok(());
    }
    // 向上找到最近存在的祖先，检查是目录且可写
    let mut cur = out.parent();
    loop {
        match cur {
            Some(p) if !p.as_os_str().is_empty() && p.exists() => {
                if p.is_file() {
                    return Err(format!(
                        "输出目录不可写：{} 的父路径 {} 是文件",
                        out.display(),
                        p.display()
                    ));
                }
                if !is_writable_dir(p) {
                    return Err(format!(
                        "输出目录不可写：{} 没有写入权限",
                        p.display()
                    ));
                }
                return Ok(());
            }
            Some(p) if !p.as_os_str().is_empty() => {
                cur = p.parent();
            }
            _ => {
                // 相对路径且没有可检查的父目录
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                if !is_writable_dir(&cwd) {
                    return Err("输出目录不可写：当前工作目录不可写".to_string());
                }
                return Ok(());
            }
        }
    }
}

pub fn format_kb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", (bytes as f64 / 1024.0).ceil())
    }
}

/// 从 RunIR 提取启发扫描输入（步骤文本与工具参数 / 结果文本），不含任何逻辑判断。
pub fn run_heuristic_inputs(run: &RunIR, out: &mut Vec<HeuristicInput>) {
    for (i, step) in run.steps.iter().enumerate() {
        if let Some(text) = step.text.as_deref() {
            if !text.is_empty() {
                out.push(HeuristicInput::new(format!("steps[{}].text", i), text));
            }
        }
        if let Some(args) = &step.args {
            if let Ok(s) = serde_json::to_string(args) {
                out.push(HeuristicInput::new(format!("steps[{}].args", i), s));
            }
        }
        if let Some(result) = &step.result {
            let text = match result {
                serde_json::Value::String(s) => s.clone(),
                other => serde_json::to_string(other).unwrap_or_default(),
            };
            if !text.is_empty() {
                out.push(HeuristicInput::new(format!("steps[{}].result", i), text));
            }
        }
    }
}

/// 读取用于启发扫描的原始文本文件（单文件 ≤ 1MB、最多 200 个，超出截断 / 忽略并继续）。
pub fn file_heuristic_input(
    abs_path: &Path,
    label: &str,
    out: &mut Vec<HeuristicInput>,
    budget: &mut usize,
) {
    if *budget == 0 {
        return;
    }
    let Ok(meta) = fs::metadata(abs_path) else {
        return;
    };
    if !meta.is_file() {
        return;
    }
    *budget -= 1;
    let Ok(bytes) = fs::read(abs_path) else {
        return;
    };
    let end = bytes.len().min(HEURISTIC_MAX_FILE_BYTES as usize);
    let slice = &bytes[..end];
    if slice.contains(&0) {
        return;
    }
    let Ok(text) = std::str::from_utf8(slice) else {
        return;
    };
    out.push(HeuristicInput::new(format!("file:{}", label), text));
}

pub fn risk_message(kind: &str) -> String {
    match kind {
        "long_base64" => "检测到超长 base64 片段，未命中任何规则，建议人工复核后再对外交付".to_string(),
        "suspected_secret" => "检测到疑似密钥赋值，未命中任何规则，建议人工复核后再对外交付".to_string(),
        other => format!("检测到启发项 {}，建议人工复核后再对外交付", other),
    }
}

pub fn heuristic_inputs(entries: &[HeuristicInput], profile: Profile, ruleset: &RuleSet, lexicon: &Lexicon) -> Vec<RiskItem> {
    let ctx = DetectCtx::new(ruleset, lexicon, profile);
    scan_heuristics(entries, &ctx)
        .into_iter()
        .map(|item| RiskItem {
            message: risk_message(&item.kind),
            kind: item.kind,
            location: item.location,
            length: Some(item.length),
        })
        .collect()
}

fn file_display_name(rel_path: Option<&str>, path: &str) -> String {
    if let Some(rel) = rel_path {
        return rel.to_string();
    }
    let norm = path.replace('\\', "/");
    norm.rsplit('/').next().unwrap_or(path).to_string()
}

struct SkipAcc {
    name: String,
    reason_kind: String,
    policy_label: String,
    count: usize,
}

/// 按 T1-08 文件策略对一组文件做只读分类：累计将写入的脱敏文件数与字节数，
/// 其余进入跳过项 / 密钥文件命中计数；可读文本文件同时纳入启发扫描输入。
#[allow(clippy::too_many_arguments)]
fn classify_collected_files(
    collected: &[crate::collector::CollectedFile],
    policy: &FilePolicy,
    add_skip: &mut dyn FnMut(String, &str, &str),
    secret_file_hits: &mut usize,
    heuristic_inputs_all: &mut Vec<HeuristicInput>,
    heuristic_file_budget: &mut usize,
) -> (usize, u64) {
    let mut artifact_files = 0usize;
    let mut artifact_bytes = 0u64;
    for f in collected {
        let name = file_display_name(f.rel_path.as_deref(), &f.path);
        if !f.exists {
            add_skip(name, "missing", "文件不存在，已跳过");
            continue;
        }
        if f.read_error.is_some() {
            add_skip(name, "unreadable", "文件不可读，已跳过");
            continue;
        }
        let p = Path::new(&f.path);
        match preview_file_action(p, policy) {
            PreviewAction::WriteText => {
                artifact_files += 1;
                let sz = f.size.unwrap_or(0);
                artifact_bytes += sz;
                file_heuristic_input(p, &name, heuristic_inputs_all, heuristic_file_budget);
            }
            PreviewAction::TruncateText => {
                add_skip(name.clone(), "oversize", "截断头尾后脱敏");
                artifact_files += 1;
                artifact_bytes += 16 * 1024;
                file_heuristic_input(p, &name, heuristic_inputs_all, heuristic_file_budget);
            }
            PreviewAction::TruncateBinary => {
                add_skip(name, "binary", "截断头尾后脱敏");
                artifact_files += 1;
                artifact_bytes += 16 * 1024;
            }
            PreviewAction::MetadataOnly => {
                add_skip(name, "binary", "仅元数据 + sha256");
            }
            PreviewAction::Marker => {
                add_skip(name, "secret_file", "整文件替换为标记");
                *secret_file_hits += 1;
                artifact_files += 1;
                artifact_bytes += 21;
            }
            PreviewAction::Missing => {
                add_skip(name, "missing", "文件不存在，已跳过");
            }
            PreviewAction::Unreadable => {
                add_skip(name, "unreadable", "文件不可读，已跳过");
            }
            PreviewAction::OverHardLimit => {
                add_skip(name, "oversize", "超出 100 MB 安全上限，已跳过");
            }
        }
    }
    (artifact_files, artifact_bytes)
}

fn push_artifacts_will_write(
    will_write: &mut Vec<WillWriteItem>,
    artifact_files: usize,
    artifact_bytes: u64,
) {
    if artifact_files > 0 {
        will_write.push(WillWriteItem {
            label: format!(
                "artifacts/ · {} 个脱敏后文件 · 约 {}",
                artifact_files,
                format_kb(artifact_bytes)
            ),
            detail: None,
            size_bytes: Some(artifact_bytes),
        });
    }
}

pub fn run_preflight(
    home: &Path,
    registry: &AdapterRegistry,
    settings: &AppSettings,
    req: &ExportRequest,
) -> Result<PreflightDto, ApiError> {
    if req.session_ids.is_empty() {
        return Err(ApiError::new("EMPTY_SELECTION", "请至少选择 1 个会话"));
    }
    let policy = file_policy(settings);
    let mut blocking: Vec<String> = Vec::new();
    let mut notices: Vec<String> = Vec::new();

    let ruleset = RuleSet::builtin()
        .map_err(|e| ApiError::new("RULESET_INVALID", format!("内置规则集加载失败：{}", e)))?;
    let ruleset_version = display_ruleset_version(&ruleset.ruleset_version);
    let lex_loaded = load_active_lexicon(home);
    let mut lex_valid = true;
    let (lexicon, lexicon_hash, lexicon_hash_short, lexicon_entries, lexicon_enabled) = match &lex_loaded {
        Ok(l) => (
            l.lexicon.clone(),
            l.lexicon.hash(),
            l.lexicon.hash_short(),
            l.lexicon.entries.len(),
            l.lexicon.enabled_count(),
        ),
        Err(e) => {
            lex_valid = false;
            blocking.push(e.clone());
            let fallback = Lexicon::builtin().unwrap_or_default();
            let h = fallback.hash();
            let hs = fallback.hash_short();
            (fallback, h, hs, 0, 0)
        }
    };

    let out_dir = resolve_out_dir_request(settings, req.out_dir.as_deref());
    if let Err(msg) = check_out_dir_writable(&out_dir) {
        blocking.push(msg);
    }

    let index = load_index(home).unwrap_or_else(|| crate::index::SessionIndex::empty(chrono::Utc::now()));
    let mut will_write: Vec<WillWriteItem> = Vec::new();
    let mut skip_map: HashMap<(String, String), SkipAcc> = HashMap::new();
    let mut skip_order: Vec<(String, String)> = Vec::new();
    let mut add_skip = |name: String, reason_kind: &str, policy_label: &str| {
        let key = (reason_kind.to_string(), name.clone());
        if let Some(acc) = skip_map.get_mut(&key) {
            acc.count += 1;
        } else {
            skip_order.push(key.clone());
            skip_map.insert(
                key,
                SkipAcc {
                    name,
                    reason_kind: reason_kind.to_string(),
                    policy_label: policy_label.to_string(),
                    count: 1,
                },
            );
        }
    };

    let mut secret_file_hits = 0usize;
    let mut estimated_files = 0usize;
    let mut estimated_bytes = 0u64;
    let mut job_names: Vec<String> = Vec::new();
    let mut sessions_out: Vec<PreflightSession> = Vec::new();
    let mut heuristic_inputs_all: Vec<HeuristicInput> = Vec::new();
    let mut heuristic_file_budget = HEURISTIC_MAX_FILES;

    for id in &req.session_ids {
        let Some(entry) = index.find(id) else {
            sessions_out.push(PreflightSession {
                id: id.clone(),
                title: id.clone(),
                status: "missing".into(),
            });
            blocking.push(format!("会话不存在：{}", id));
            continue;
        };
        match entry.status.as_str() {
            "failed" => {
                sessions_out.push(PreflightSession {
                    id: entry.id.clone(),
                    title: entry.title.clone(),
                    status: "failed".into(),
                });
                blocking.push(format!(
                    "会话「{}」解析失败，无法导出：{}",
                    entry.title,
                    entry.error.as_deref().unwrap_or("未知解析错误")
                ));
            }
            "archived" => {
                sessions_out.push(PreflightSession {
                    id: entry.id.clone(),
                    title: entry.title.clone(),
                    status: "archived".into(),
                });
                let listing = match crate::archive::list_archive(registry, entry) {
                    Ok(l) => l,
                    Err(e) => {
                        blocking.push(format!("读取会话「{}」归档清单失败：{}", entry.title, e));
                        continue;
                    }
                };
                notices.push(format!(
                    "「{}」为归档会话，将按文件级脱敏导出归档文件，不包含结构化轨迹",
                    entry.title
                ));
                let job_hash = job_hash8(&entry.id);
                job_names.push(format!("job_{}", job_hash));
                let collected = crate::archive::archive_collected_files(entry, &listing.files);
                let (artifact_files, artifact_bytes) = classify_collected_files(
                    &collected,
                    &policy,
                    &mut add_skip,
                    &mut secret_file_hits,
                    &mut heuristic_inputs_all,
                    &mut heuristic_file_budget,
                );
                push_artifacts_will_write(&mut will_write, artifact_files, artifact_bytes);
                will_write.push(WillWriteItem {
                    label: "manifest · redact_report · RULESET_VERSION".into(),
                    detail: Some(format!("归档会话 · {}", entry.title)),
                    size_bytes: Some(3 * 1024),
                });
                estimated_files += artifact_files + 3;
                estimated_bytes += artifact_bytes + 3 * 1024;
            }
            _ => {
                sessions_out.push(PreflightSession {
                    id: entry.id.clone(),
                    title: entry.title.clone(),
                    status: "parsed".into(),
                });
                let mut run = match load_run_for_entry(home, registry, entry) {
                    Ok(r) => r,
                    Err(e) => {
                        blocking.push(format!("读取会话「{}」失败：{}", entry.title, e));
                        continue;
                    }
                };
                job_names.push(format!("job_{}", job_hash8(&run.id)));

                let collected = collect_artifacts(&run);
                // 预跑 GitAlign：成功才在 will_write 中显示 git/ 行；失败只写 extensions.git_reason
                crate::git_align::align_and_attach(
                    &mut run,
                    &collected.files,
                    settings.git_padding_minutes,
                    Utc::now(),
                );

                run_heuristic_inputs(&run, &mut heuristic_inputs_all);
                let (artifact_files, artifact_bytes) = classify_collected_files(
                    &collected.files,
                    &policy,
                    &mut add_skip,
                    &mut secret_file_hits,
                    &mut heuristic_inputs_all,
                    &mut heuristic_file_budget,
                );
                for unresolved in &collected.unresolved {
                    add_skip(
                        unresolved.clone(),
                        "unresolved",
                        "会话未记录工作目录，相对路径无法解析",
                    );
                }

                let run_json_len = serde_json::to_string(&run).map(|s| s.len() as u64).unwrap_or(0);
                will_write.push(WillWriteItem {
                    label: "trajectory/run.redacted.jsonl".into(),
                    detail: Some(entry.title.clone()),
                    size_bytes: Some(run_json_len),
                });
                estimated_files += 1;
                estimated_bytes += run_json_len;

                push_artifacts_will_write(&mut will_write, artifact_files, artifact_bytes);
                estimated_files += artifact_files;
                estimated_bytes += artifact_bytes;
                if let Some(git) = &run.git {
                    let diffs = git.diff_refs.len();
                    let git_bytes: u64 = git
                        .diff_refs
                        .iter()
                        .map(|d| d.patch.as_deref().map(|p| p.len() as u64).unwrap_or(512) + 256)
                        .sum::<u64>()
                        + 512;
                    let label = if diffs > 0 {
                        format!("git/diffs/ · {} 个 diff", diffs)
                    } else {
                        format!("git/commits.json · {} 个 commit", git.commits.len())
                    };
                    will_write.push(WillWriteItem {
                        label,
                        detail: None,
                        size_bytes: Some(git_bytes),
                    });
                    estimated_files += 1 + diffs;
                    estimated_bytes += git_bytes;
                }
                will_write.push(WillWriteItem {
                    label: "manifest · redact_report · RULESET_VERSION".into(),
                    detail: None,
                    size_bytes: Some(3 * 1024),
                });
                estimated_files += 3;
                estimated_bytes += 3 * 1024;
            }
        }
    }

    let mut will_skip: Vec<WillSkipItem> = Vec::new();
    for key in skip_order {
        if let Some(acc) = skip_map.remove(&key) {
            let name = if acc.count > 1 {
                format!("{} ×{}", acc.name, acc.count)
            } else {
                acc.name
            };
            will_skip.push(WillSkipItem {
                name,
                reason_kind: acc.reason_kind,
                policy_label: acc.policy_label,
            });
        }
    }

    let risks = if lex_valid {
        heuristic_inputs(&heuristic_inputs_all, req.profile, &ruleset, &lexicon)
    } else {
        Vec::new()
    };

    Ok(PreflightDto {
        profile: req.profile.as_str().to_string(),
        ruleset_version,
        lexicon_hash,
        lexicon_hash_short,
        lexicon_entries,
        lexicon_enabled,
        out_dir: out_dir.to_string_lossy().into_owned(),
        job_names,
        estimated_files,
        estimated_bytes,
        will_write,
        will_skip,
        risks,
        secret_file_hits,
        blocking_errors: blocking,
        notices,
        sessions: sessions_out,
    })
}

pub fn job_hash8(run_id_source: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(run_id_source.as_bytes());
    let digest = h.finalize();
    let mut s = String::with_capacity(8);
    for b in digest.iter().take(4) {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tl_ir::{AdapterError, ArchiveFile, ArchivedSession, HarnessAdapter, ParseOutput, SessionRef};

    /// 固定返回归档清单的桩：用于验证预检对缺失 / 不可读归档文件的跳过说明。
    struct ArchiveStub {
        files: Vec<ArchiveFile>,
    }

    impl HarnessAdapter for ArchiveStub {
        fn id(&self) -> &str {
            "mock-archive"
        }
        fn version(&self) -> &str {
            "0.1.0"
        }
        fn default_roots(&self) -> Vec<PathBuf> {
            Vec::new()
        }
        fn discover(&self, _root: &Path) -> Result<Vec<SessionRef>, AdapterError> {
            Ok(Vec::new())
        }
        fn parse(&self, _session: &SessionRef) -> Result<ParseOutput, AdapterError> {
            Ok(ParseOutput::Archived(ArchivedSession {
                reason: "合成归档".into(),
                files: self.files.clone(),
            }))
        }
    }

    #[test]
    fn archived_preflight_marks_missing_and_unreadable_files_as_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let src = tmp.path().join("archive-dir");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&src).unwrap();
        let present = src.join("present.md");
        fs::write(&present, b"# synthetic note\n").unwrap();
        // 存在但不可读（清单里 sha256=None 且有原因）
        fs::write(src.join("locked.log"), b"synthetic\n").unwrap();
        let src_str = src.to_string_lossy().into_owned();
        let sha_of_present = {
            let bytes = fs::read(&present).unwrap();
            let mut h = sha2::Sha256::new();
            use sha2::Digest;
            h.update(&bytes);
            h.finalize().iter().map(|b| format!("{:02x}", b)).collect::<String>()
        };
        let entry = crate::index::SessionEntry {
            id: "mock-archive:dir".into(),
            harness: "mock-archive".into(),
            source_path: src_str.clone(),
            cwd: None,
            title: "dir".into(),
            summary: "原始归档，未识别到结构化步骤".into(),
            started_at: None,
            ended_at: None,
            duration_ms: None,
            step_count: None,
            tool_call_count: None,
            status: "archived".into(),
            error: None,
            cache_key: "k".into(),
            archived_reason: Some("合成归档".into()),
            archived_file_count: Some(3),
        };
        let index = crate::index::SessionIndex {
            schema_version: crate::index::INDEX_SCHEMA_VERSION,
            scanned_at: chrono::Utc::now(),
            sources: Vec::new(),
            sessions: vec![entry],
        };
        crate::index::save_index(&home, &index).unwrap();
        let mut registry = AdapterRegistry::new();
        registry.register(Arc::new(ArchiveStub {
            files: vec![
                ArchiveFile {
                    rel_path: "present.md".into(),
                    size: 17,
                    sha256: Some(sha_of_present),
                    reason: None,
                },
                ArchiveFile {
                    rel_path: "gone.md".into(),
                    size: 10,
                    sha256: Some("0".repeat(64)),
                    reason: None,
                },
                ArchiveFile {
                    rel_path: "locked.log".into(),
                    size: 8,
                    sha256: None,
                    reason: Some("读取失败：拒绝访问".into()),
                },
            ],
        }));
        let settings = AppSettings::default();
        let req = ExportRequest {
            session_ids: vec!["mock-archive:dir".into()],
            profile: Profile::Annotation,
            out_dir: Some(tmp.path().join("out").to_string_lossy().into_owned()),
            retry_of: None,
        };
        let pf = run_preflight(&home, &registry, &settings, &req).unwrap();
        assert!(pf.blocking_errors.is_empty(), "blocking={:?}", pf.blocking_errors);
        assert!(pf.will_write.iter().all(|w| !w.label.contains("trajectory")));
        assert!(pf
            .will_write
            .iter()
            .any(|w| w.label.starts_with("artifacts/ · 1 个脱敏后文件")));
        let kind_of = |name: &str| {
            pf.will_skip
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.reason_kind.clone())
        };
        assert_eq!(kind_of("present.md"), None);
        assert_eq!(kind_of("gone.md").as_deref(), Some("missing"));
        assert_eq!(kind_of("locked.log").as_deref(), Some("unreadable"));
        assert_eq!(pf.secret_file_hits, 0);
    }
}
