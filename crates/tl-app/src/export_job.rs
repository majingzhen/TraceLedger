//! 导出执行引擎：逐会话独立 Job，四阶段（align → redact → pack → rescan）与可取消 / 清理。
//!
//! 唯一的导出路径始终经过 `RedactEngine → Packager → 整包复扫门禁`；生产代码中不存在任何跳过脱敏或复扫的开关。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::{DateTime, Utc};
use tl_ir::{FileRef, FileRole, Profile, RunIR};
use tl_pack::{
    create_package, is_safe_rel_path, safe_file_stem, Manifest, ManifestMeta, PackageAction,
    PackageFile, PackageInput, PackageParseStatus, RedactedDiff, RedactedGitPackage, StagedPackage,
};
use tl_redact::{
    decide_files, preview_file_action, redact_diff, redact_json_value, redact_path_str, redact_text,
    scan_heuristics, set_rescan, DetectCtx, FileInput, FileOutcome, FilePolicy, Lexicon,
    PreviewAction, RedactReport, ReportBuilder, RescanStatus, RuleSet, SessionMap,
};

use crate::archive::{archive_collected_files, list_archive, ArchiveListing};
use crate::collector::{collect_artifacts, CollectedFile};
use crate::dto::{
    ApiError, ExportBatchResult, ExportJobError, ExportJobResult, ExportJobStats, ExportJobStatus,
    ExportProgress, ExportRequest, StartExportResponse,
};
use crate::history::{append_history, HistoryEntry};
use crate::index::{load_index, SessionEntry};
use crate::preflight::{
    check_out_dir_writable, file_heuristic_input, file_policy, resolve_out_dir_request,
    run_heuristic_inputs, HEURISTIC_MAX_FILES,
};
use crate::registry::AdapterRegistry;
use crate::rules::{display_ruleset_version, load_active_lexicon};
use crate::scan::load_run_for_entry;
use crate::settings::AppSettings;

/// 复扫门禁模式：生产仅有 `Real`；`Fail` 仅在单元测试构建中存在，用于验证 FAIL 清理路径。
enum GateMode {
    Real,
    #[cfg(test)]
    Fail,
}

struct StagingGuard {
    dir: PathBuf,
    armed: bool,
}

impl StagingGuard {
    fn new(dir: PathBuf) -> Self {
        Self { dir, armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn base_name(path: &str) -> String {
    let norm = path.replace('\\', "/");
    norm.rsplit('/').next().unwrap_or(path).to_string()
}

fn role_str(role: FileRole) -> String {
    match role {
        FileRole::Input => "input",
        FileRole::Output => "output",
        FileRole::Attachment => "attachment",
        FileRole::Workspace => "workspace",
    }
    .to_string()
}

fn action_to_package(action: tl_redact::FileAction) -> Option<PackageAction> {
    match action {
        tl_redact::FileAction::Written => Some(PackageAction::Written),
        tl_redact::FileAction::Truncated => Some(PackageAction::Truncated),
        tl_redact::FileAction::Marker => Some(PackageAction::Marker),
        tl_redact::FileAction::MetadataOnly => Some(PackageAction::MetadataOnly),
        tl_redact::FileAction::Skipped => None,
    }
}

fn package_rel_path(
    collected: &CollectedFile,
    outcome: &FileOutcome,
    ctx: &DetectCtx,
    map: &mut SessionMap,
    used: &mut HashSet<String>,
) -> String {
    let mut base = if let Some(rel) = collected.rel_path.as_deref() {
        let red = redact_path_str(rel, ctx, map).replace('\\', "/");
        let trimmed = red.trim_start_matches('/').to_string();
        trimmed
    } else {
        let raw_base = Path::new(&collected.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());
        let red = redact_path_str(&raw_base, ctx, map).replace('\\', "/");
        let sha = outcome
            .source_sha256
            .as_deref()
            .or(outcome.sha256.as_deref())
            .unwrap_or("00000000");
        let prefix: String = sha.chars().take(8).collect();
        format!("external/{}_{}", prefix, safe_file_stem(&red))
    };
    if base.is_empty() {
        base = "file".to_string();
    }
    let mut candidate = format!("artifacts/{}", base);
    if !is_safe_rel_path(&candidate) {
        let sha = outcome
            .source_sha256
            .as_deref()
            .or(outcome.sha256.as_deref())
            .unwrap_or("00000000");
        let prefix: String = sha.chars().take(8).collect();
        let name = Path::new(&collected.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());
        candidate = format!("artifacts/external/{}_{}", prefix, safe_file_stem(&name));
    }
    if !used.insert(candidate.clone()) {
        let mut n = 2usize;
        loop {
            let next = format!("{}-{}", candidate, n);
            if used.insert(next.clone()) {
                candidate = next;
                break;
            }
            n += 1;
        }
    }
    candidate
}

fn empty_report(ruleset: &RuleSet, lexicon: &Lexicon, profile: Profile, now: DateTime<Utc>) -> RedactReport {
    let mut report = ReportBuilder::new(ruleset, lexicon, profile).finish(now);
    set_rescan(&mut report, RescanStatus::Fail, BTreeMap::new());
    report
}

fn count_dir_files(dir: &Path) -> (usize, u64) {
    fn walk(dir: &Path, files: &mut usize, bytes: &mut u64) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                walk(&p, files, bytes);
            } else if ft.is_file() {
                *files += 1;
                *bytes += fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    walk(dir, &mut files, &mut bytes);
    (files, bytes)
}

fn list_staging_dirs(out_root: &Path) -> HashSet<PathBuf> {
    let mut set = HashSet::new();
    if let Ok(rd) = fs::read_dir(out_root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".staging_") {
                set.insert(e.path());
            }
        }
    }
    set
}

fn cleanup_new_staging(out_root: &Path, before: &HashSet<PathBuf>) {
    for p in list_staging_dirs(out_root) {
        if !before.contains(&p) {
            let _ = fs::remove_dir_all(&p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(
    progress: &mut dyn FnMut(ExportProgress),
    job_id: &str,
    session_id: &str,
    session_index: usize,
    session_total: usize,
    stage: &str,
    stage_state: &str,
    stage_detail: Option<String>,
    job_state: &str,
    percent: u8,
) {
    progress(ExportProgress {
        job_id: job_id.to_string(),
        session_id: session_id.to_string(),
        session_index,
        session_total,
        stage: stage.to_string(),
        stage_state: stage_state.to_string(),
        stage_detail,
        job_state: job_state.to_string(),
        percent,
    });
}

struct JobFailure {
    job_id: String,
    session_id: String,
    title: String,
    error: ExportJobError,
    report: Option<RedactReport>,
    elapsed_ms: u64,
    job_name: Option<String>,
}

fn finish_failure(history_home: &Path, failure: JobFailure, ruleset_version: &str, lexicon_hash: &str, profile: Profile) -> ExportJobResult {
    let now = Utc::now();
    let total_hits = failure
        .report
        .as_ref()
        .map(|r| r.summary.total_hits)
        .unwrap_or(0);
    let report_for_history = failure.report.clone();
    let mut report_for_result = failure.report;
    if report_for_result
        .as_ref()
        .map(|r| r.rescan.status == RescanStatus::Pending)
        .unwrap_or(false)
    {
        if let Some(r) = report_for_result.as_mut() {
            set_rescan(r, RescanStatus::Fail, BTreeMap::new());
        }
    }
    if let Some(report) = report_for_history {
        let entry = HistoryEntry {
            time: now,
            session_id: failure.session_id.clone(),
            session_title: failure.title.clone(),
            job_id: failure.job_id.clone(),
            job_dir: None,
            profile,
            status: "failed".to_string(),
            ruleset_version: ruleset_version.to_string(),
            lexicon_hash: lexicon_hash.to_string(),
            report,
            error: Some(failure.error.message.clone()),
        };
        let _ = append_history(history_home, entry);
    }
    ExportJobResult {
        job_id: failure.job_id,
        session_id: failure.session_id,
        session_title: Some(failure.title),
        job_name: failure.job_name,
        status: ExportJobStatus::Failed,
        job_dir: None,
        error: Some(failure.error),
        report_summary: report_for_result,
        stats: ExportJobStats {
            files_written: 0,
            total_hits,
            package_bytes: 0,
            elapsed_ms: failure.elapsed_ms,
        },
    }
}

struct RunPlan {
    raw_run: RunIR,
    run_for_export: RunIR,
    collected: Vec<CollectedFile>,
}

fn build_redacted_files(
    collected: &[CollectedFile],
    ctx: &DetectCtx,
    policy: &FilePolicy,
    map: &mut SessionMap,
    builder: &mut ReportBuilder,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<PackageFile>, ()> {
    let mut used: HashSet<String> = HashSet::new();
    let mut package_files: Vec<PackageFile> = Vec::new();
    for f in collected {
        if cancelled() {
            return Err(());
        }
        let input = FileInput {
            path: f.path.clone(),
            role: f.role,
        };
        let outcomes = decide_files(&[input], ctx, policy, map);
        let Some(outcome) = outcomes.into_iter().next() else {
            continue;
        };
        if !outcome.hits.is_empty() {
            builder.add_hits(&outcome.hits);
            builder.add_samples(&outcome.hits);
        }
        let Some(pkg_action) = action_to_package(outcome.action) else {
            continue;
        };
        let rel_path = package_rel_path(f, &outcome, ctx, map, &mut used);
        let role = role_str(f.role);
        let file = match pkg_action {
            PackageAction::MetadataOnly => {
                let sha = outcome
                    .sha256
                    .clone()
                    .or_else(|| outcome.source_sha256.clone())
                    .unwrap_or_default();
                PackageFile {
                    rel_path,
                    role,
                    action: PackageAction::MetadataOnly,
                    content: None,
                    size: f.size.unwrap_or(0),
                    sha256: sha.clone(),
                    source_sha256: Some(outcome.source_sha256.clone().unwrap_or(sha)),
                    reason: outcome.reason.clone(),
                }
            }
            other => {
                let content = outcome.content.clone();
                if content.is_none() {
                    continue;
                }
                PackageFile {
                    rel_path,
                    role,
                    action: other,
                    content,
                    size: 0,
                    sha256: String::new(),
                    source_sha256: outcome.source_sha256.clone(),
                    reason: outcome.reason.clone(),
                }
            }
        };
        package_files.push(file);
    }
    Ok(package_files)
}

fn collect_diffs(run_git: &tl_ir::GitInfo, ctx: &DetectCtx, map: &mut SessionMap, builder: &mut ReportBuilder) -> RedactedGitPackage {
    let mut commits = Vec::new();
    for c in &run_git.commits {
        let red = redact_text(&c.message, ctx, map);
        if !red.hits.is_empty() {
            builder.add_hits(&red.hits);
            builder.add_samples(&red.hits);
        }
        let mut next = c.clone();
        next.message = red.text;
        commits.push(next);
    }
    let mut diffs = Vec::new();
    for d in &run_git.diff_refs {
        let path = redact_path_str(&d.path, ctx, map);
        let Some(patch) = d.patch.as_deref() else { continue };
        let red = redact_diff(patch, ctx, map);
        if !red.hits.is_empty() {
            builder.add_hits(&red.hits);
            builder.add_samples(&red.hits);
        }
        diffs.push(RedactedDiff {
            path,
            patch: red.text,
        });
    }
    RedactedGitPackage {
        base_sha: run_git.base_sha.clone(),
        head_sha: Some(run_git.head_sha.clone()),
        commits,
        diffs,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_export_inner(
    home: &Path,
    registry: &AdapterRegistry,
    settings: &AppSettings,
    req: &ExportRequest,
    batch_id: &str,
    job_ids: &[String],
    progress: &mut dyn FnMut(ExportProgress),
    cancelled: &dyn Fn() -> bool,
    gate_mode: GateMode,
) -> ExportBatchResult {
    let started_at = Utc::now();
    let batch_start = Instant::now();
    let total = req.session_ids.len();
    let profile = req.profile;
    let policy = file_policy(settings);
    let out_dir = resolve_out_dir_request(settings, req.out_dir.as_deref());
    let out_dir_str = out_dir.to_string_lossy().into_owned();

    let ruleset = match RuleSet::builtin() {
        Ok(r) => r,
        Err(e) => {
            // 理论上不会发生：内置规则集已在单测保证合法。仍以 per-job 失败收口。
            let mut jobs = Vec::new();
            for (i, sid) in req.session_ids.iter().enumerate() {
                let job_id = job_ids.get(i).cloned().unwrap_or_default();
                emit_progress(progress, &job_id, sid, i, total, "align", "failed", Some(format!("规则集加载失败：{}", e)), "failed", 100);
                jobs.push(ExportJobResult {
                    job_id,
                    session_id: sid.clone(),
                    session_title: None,
                    job_name: None,
                    status: ExportJobStatus::Failed,
                    job_dir: None,
                    error: Some(ExportJobError {
                        stage: "validate".into(),
                        code: "RULESET_INVALID".into(),
                        message: format!("规则集加载失败：{}", e),
                        retryable: false,
                    }),
                    report_summary: None,
                    stats: ExportJobStats::default(),
                });
            }
            return ExportBatchResult {
                batch_id: batch_id.to_string(),
                profile,
                out_dir: out_dir_str,
                jobs,
                started_at,
                elapsed_ms: batch_start.elapsed().as_millis() as u64,
            };
        }
    };
    let ruleset_version = display_ruleset_version(&ruleset.ruleset_version);

    let lexicon_result = load_active_lexicon(home);
    let lex_error = lexicon_result.as_ref().err().cloned();
    let (lexicon, lexicon_hash) = match &lexicon_result {
        Ok(l) => (l.lexicon.clone(), l.lexicon.hash()),
        Err(_) => {
            let fallback = Lexicon::builtin().unwrap_or_default();
            let h = fallback.hash();
            (fallback, h)
        }
    };

    let out_dir_error = check_out_dir_writable(&out_dir).err();
    let index = load_index(home).unwrap_or_else(|| crate::index::SessionIndex::empty(Utc::now()));

    // 初始排队事件
    for (i, sid) in req.session_ids.iter().enumerate() {
        let job_id = job_ids.get(i).cloned().unwrap_or_default();
        emit_progress(progress, &job_id, sid, i, total, "align", "pending", None, "queued", 0);
    }

    let mut jobs: Vec<ExportJobResult> = Vec::new();

    for (i, session_id) in req.session_ids.iter().enumerate() {
        let job_id = job_ids.get(i).cloned().unwrap_or_default();
        let job_start = Instant::now();

        if cancelled() {
            emit_progress(progress, &job_id, session_id, i, total, "align", "failed", Some("已取消".into()), "cancelled", 0);
            jobs.push(ExportJobResult {
                job_id,
                session_id: session_id.clone(),
                session_title: index.find(session_id).map(|e| e.title.clone()),
                job_name: None,
                status: ExportJobStatus::Cancelled,
                job_dir: None,
                error: None,
                report_summary: None,
                stats: ExportJobStats::default(),
            });
            continue;
        }

        // ------- 校验（不信任前端） -------
        let entry: Option<&SessionEntry> = index.find(session_id);
        let title = entry.map(|e| e.title.clone()).unwrap_or_else(|| session_id.clone());
        let validation_error: Option<(String, String, String)> = if let Some(e) = lex_error.as_ref() {
            Some(("LEXICON_INVALID".into(), e.clone(), e.clone()))
        } else if let Some(e) = out_dir_error.as_ref() {
            Some(("OUT_DIR_NOT_WRITABLE".into(), e.clone(), e.clone()))
        } else {
            match entry {
                None => Some((
                    "SESSION_NOT_FOUND".into(),
                    format!("会话不存在：{}", session_id),
                    format!("会话不存在：{}", session_id),
                )),
                Some(e) if e.status == "failed" => Some((
                    "SESSION_FAILED".into(),
                    format!("会话「{}」解析失败，无法导出", e.title),
                    format!(
                        "会话「{}」解析失败，无法导出：{}",
                        e.title,
                        e.error.as_deref().unwrap_or("未知解析错误")
                    ),
                )),
                _ => None,
            }
        };
        if let Some((code, message, detail)) = validation_error {
            emit_progress(progress, &job_id, session_id, i, total, "align", "failed", Some(message.clone()), "failed", 100);
            let dummy = empty_report(&ruleset, &lexicon, profile, Utc::now());
            let result = finish_failure(
                home,
                JobFailure {
                    job_id,
                    session_id: session_id.clone(),
                    title,
                    error: ExportJobError {
                        stage: "validate".into(),
                        code,
                        message: detail,
                        retryable: false,
                    },
                    report: Some(dummy),
                    elapsed_ms: job_start.elapsed().as_millis() as u64,
                    job_name: None,
                },
                &ruleset_version,
                &lexicon_hash,
                profile,
            );
            jobs.push(result);
            continue;
        }
        let entry = entry.expect("校验通过后必有 entry");
        let is_archived = entry.status == "archived";

        // ------- Stage 1: align -------
        emit_progress(progress, &job_id, session_id, i, total, "align", "running", None, "running", 5);
        let mut archived_listing: Option<ArchiveListing> = None;
        let plan_result: Result<Option<RunPlan>, String> = if is_archived {
            // 归档会话不调用 ArtifactCollector：重新枚举归档清单（只读）
            match list_archive(registry, entry) {
                Ok(l) => {
                    archived_listing = Some(l);
                    Ok(None)
                }
                Err(e) => Err(format!("读取归档清单失败：{}", e)),
            }
        } else {
            match load_run_for_entry(home, registry, entry) {
                Ok(raw_run) => {
                    let mut raw_run = raw_run;
                    let collected = collect_artifacts(&raw_run);
                    // GitAlign hook：外部未注入 run.git 时按时间窗 + 关联文件只读对齐；
                    // 失败只记录 extensions.git_reason，不阻断导出。
                    crate::git_align::align_and_attach(
                        &mut raw_run,
                        &collected.files,
                        settings.git_padding_minutes,
                        Utc::now(),
                    );
                    let mut run_for_export = raw_run.clone();
                    run_for_export.files = collected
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
                    Ok(Some(RunPlan {
                        raw_run,
                        run_for_export,
                        collected: collected.files,
                    }))
                }
                Err(e) => Err(format!("读取会话失败：{}", e)),
            }
        };
        let plan = match plan_result {
            Ok(p) => p,
            Err(msg) => {
                emit_progress(progress, &job_id, session_id, i, total, "align", "failed", Some(msg.clone()), "failed", 100);
                let dummy = empty_report(&ruleset, &lexicon, profile, Utc::now());
                let result = finish_failure(
                    home,
                    JobFailure {
                        job_id,
                        session_id: session_id.clone(),
                        title,
                        error: ExportJobError {
                            stage: "align".into(),
                            code: "LOAD_RUN_FAILED".into(),
                            message: msg,
                            retryable: true,
                        },
                        report: Some(dummy),
                        elapsed_ms: job_start.elapsed().as_millis() as u64,
                        job_name: None,
                    },
                    &ruleset_version,
                    &lexicon_hash,
                    profile,
                );
                jobs.push(result);
                continue;
            }
        };
        let archived_collected: Vec<CollectedFile> = match &archived_listing {
            Some(listing) if plan.is_none() => archive_collected_files(entry, &listing.files),
            _ => Vec::new(),
        };
        let align_detail = format!(
            "{} files",
            match &plan {
                Some(p) => p.collected.len(),
                None => archived_collected.len(),
            }
        );
        emit_progress(progress, &job_id, session_id, i, total, "align", "done", Some(align_detail), "running", 22);

        // ------- Stage 2: redact -------
        emit_progress(progress, &job_id, session_id, i, total, "redact", "running", None, "running", 28);
        let ctx = DetectCtx::new(&ruleset, &lexicon, profile);
        let mut map = SessionMap::new();
        let mut builder = ReportBuilder::new(&ruleset, &lexicon, profile);

        let mut redacted_run_json: Option<String> = None;
        let package_files: Vec<PackageFile>;
        let mut git_pkg: Option<RedactedGitPackage> = None;
        let mut cancelled_in_redact = false;

        if let Some(plan) = &plan {
            // 启发项：原始步骤文本 + 原始可读文本文件（先于脱敏采集）
            let mut hinputs = Vec::new();
            run_heuristic_inputs(&plan.raw_run, &mut hinputs);
            let mut budget = HEURISTIC_MAX_FILES;
            for f in &plan.collected {
                if !f.exists || f.read_error.is_some() {
                    continue;
                }
                if cancelled() {
                    cancelled_in_redact = true;
                    break;
                }
                if matches!(
                    preview_file_action(Path::new(&f.path), &policy),
                    PreviewAction::WriteText | PreviewAction::TruncateText
                ) {
                    let label = f.rel_path.clone().unwrap_or_else(|| base_name(&f.path));
                    file_heuristic_input(Path::new(&f.path), &label, &mut hinputs, &mut budget);
                }
            }
            if cancelled_in_redact {
                emit_progress(progress, &job_id, session_id, i, total, "redact", "failed", Some("已取消".into()), "cancelled", 28);
                jobs.push(ExportJobResult {
                    job_id,
                    session_id: session_id.clone(),
                    session_title: Some(title),
                    job_name: None,
                    status: ExportJobStatus::Cancelled,
                    job_dir: None,
                    error: None,
                    report_summary: None,
                    stats: ExportJobStats::default(),
                });
                continue;
            }
            let heur = scan_heuristics(&hinputs, &ctx);
            builder.add_heuristics(heur);

            // RunIR JSON 整体脱敏
            let mut value = match serde_json::to_value(&plan.run_for_export) {
                Ok(v) => v,
                Err(e) => {
                    let msg = format!("序列化会话失败：{}", e);
                    emit_progress(progress, &job_id, session_id, i, total, "redact", "failed", Some(msg.clone()), "failed", 100);
                    let dummy = empty_report(&ruleset, &lexicon, profile, Utc::now());
                    jobs.push(finish_failure(
                        home,
                        JobFailure {
                            job_id,
                            session_id: session_id.clone(),
                            title,
                            error: ExportJobError {
                                stage: "redact".into(),
                                code: "RUN_SERIALIZE_FAILED".into(),
                                message: msg,
                                retryable: true,
                            },
                            report: Some(dummy),
                            elapsed_ms: job_start.elapsed().as_millis() as u64,
                            job_name: None,
                        },
                        &ruleset_version,
                        &lexicon_hash,
                        profile,
                    ));
                    continue;
                }
            };
            let json_hits = redact_json_value(&mut value, &ctx, &mut map);
            if !json_hits.is_empty() {
                builder.add_hits(&json_hits);
                builder.add_samples(&json_hits);
            }
            match serde_json::to_string(&value) {
                Ok(s) => redacted_run_json = Some(s),
                Err(e) => {
                    let msg = format!("序列化脱敏会话失败：{}", e);
                    emit_progress(progress, &job_id, session_id, i, total, "redact", "failed", Some(msg.clone()), "failed", 100);
                    let dummy = empty_report(&ruleset, &lexicon, profile, Utc::now());
                    jobs.push(finish_failure(
                        home,
                        JobFailure {
                            job_id,
                            session_id: session_id.clone(),
                            title,
                            error: ExportJobError {
                                stage: "redact".into(),
                                code: "RUN_SERIALIZE_FAILED".into(),
                                message: msg,
                                retryable: true,
                            },
                            report: Some(dummy),
                            elapsed_ms: job_start.elapsed().as_millis() as u64,
                            job_name: None,
                        },
                        &ruleset_version,
                        &lexicon_hash,
                        profile,
                    ));
                    continue;
                }
            }

            // 文件脱敏（逐文件，便于取消检查）
            match build_redacted_files(&plan.collected, &ctx, &policy, &mut map, &mut builder, cancelled) {
                Ok(files) => package_files = files,
                Err(()) => {
                    emit_progress(progress, &job_id, session_id, i, total, "redact", "failed", Some("已取消".into()), "cancelled", 28);
                    jobs.push(ExportJobResult {
                        job_id,
                        session_id: session_id.clone(),
                        session_title: Some(title),
                        job_name: None,
                        status: ExportJobStatus::Cancelled,
                        job_dir: None,
                        error: None,
                        report_summary: None,
                        stats: ExportJobStats::default(),
                    });
                    continue;
                }
            }

            if let Some(git) = &plan.raw_run.git {
                git_pkg = Some(collect_diffs(git, &ctx, &mut map, &mut builder));
            }
        } else {
            // 归档会话：无结构化轨迹；每个归档文件作为 FileInput 走同一脱敏引擎（T1-08）
            let mut hinputs = Vec::new();
            let mut budget = HEURISTIC_MAX_FILES;
            for f in &archived_collected {
                if !f.exists || f.read_error.is_some() {
                    continue;
                }
                if cancelled() {
                    cancelled_in_redact = true;
                    break;
                }
                if matches!(
                    preview_file_action(Path::new(&f.path), &policy),
                    PreviewAction::WriteText | PreviewAction::TruncateText
                ) {
                    let label = f.rel_path.clone().unwrap_or_else(|| base_name(&f.path));
                    file_heuristic_input(Path::new(&f.path), &label, &mut hinputs, &mut budget);
                }
            }
            if cancelled_in_redact {
                emit_progress(progress, &job_id, session_id, i, total, "redact", "failed", Some("已取消".into()), "cancelled", 28);
                jobs.push(ExportJobResult {
                    job_id,
                    session_id: session_id.clone(),
                    session_title: Some(title),
                    job_name: None,
                    status: ExportJobStatus::Cancelled,
                    job_dir: None,
                    error: None,
                    report_summary: None,
                    stats: ExportJobStats::default(),
                });
                continue;
            }
            let heur = scan_heuristics(&hinputs, &ctx);
            builder.add_heuristics(heur);
            match build_redacted_files(&archived_collected, &ctx, &policy, &mut map, &mut builder, cancelled) {
                Ok(files) => package_files = files,
                Err(()) => {
                    emit_progress(progress, &job_id, session_id, i, total, "redact", "failed", Some("已取消".into()), "cancelled", 28);
                    jobs.push(ExportJobResult {
                        job_id,
                        session_id: session_id.clone(),
                        session_title: Some(title),
                        job_name: None,
                        status: ExportJobStatus::Cancelled,
                        job_dir: None,
                        error: None,
                        report_summary: None,
                        stats: ExportJobStats::default(),
                    });
                    continue;
                }
            }
        }

        let redacted_report = builder.finish(Utc::now());
        let redact_detail = format!("{} hits", redacted_report.summary.total_hits);
        emit_progress(progress, &job_id, session_id, i, total, "redact", "done", Some(redact_detail), "running", 52);

        if cancelled() {
            emit_progress(progress, &job_id, session_id, i, total, "pack", "failed", Some("已取消".into()), "cancelled", 52);
            jobs.push(ExportJobResult {
                job_id,
                session_id: session_id.clone(),
                session_title: Some(title),
                job_name: None,
                status: ExportJobStatus::Cancelled,
                job_dir: None,
                error: None,
                report_summary: None,
                stats: ExportJobStats::default(),
            });
            continue;
        }

        // ------- Stage 3: pack -------
        emit_progress(progress, &job_id, session_id, i, total, "pack", "running", None, "running", 56);
        let (parse_status, archived_reason, run_id, meta) = match &plan {
            Some(p) => (
                PackageParseStatus::Parsed,
                None,
                p.raw_run.id.clone(),
                ManifestMeta {
                    harness: p.raw_run.harness.clone(),
                    adapter_id: p.raw_run.adapter_id.clone(),
                    adapter_version: p.raw_run.adapter_version.clone(),
                },
            ),
            None => (
                PackageParseStatus::Archived,
                Some(
                    archived_listing
                        .as_ref()
                        .map(|l| l.reason.clone())
                        .filter(|r| !r.trim().is_empty())
                        .or_else(|| entry.archived_reason.clone())
                        .or_else(|| entry.error.clone())
                        .unwrap_or_else(|| "未识别到受支持的结构化消息格式".to_string()),
                ),
                entry.id.clone(),
                ManifestMeta {
                    harness: entry.harness.clone(),
                    adapter_id: entry.harness.clone(),
                    adapter_version: registry
                        .get(&entry.harness)
                        .map(|a| a.version().to_string())
                        .unwrap_or_else(|| "0.0.0".to_string()),
                },
            ),
        };
        let input = PackageInput {
            out_root: out_dir.clone(),
            run_id_source: run_id.clone(),
            run_id,
            profile,
            parse_status,
            archived_reason,
            manifest_meta: meta,
            ruleset_version: ruleset_version.clone(),
            lexicon_hash: lexicon_hash.clone(),
            redacted_run_json,
            redacted_report: redacted_report.clone(),
            files: package_files,
            git: git_pkg,
            created_at: Utc::now(),
        };
        let staging_before = list_staging_dirs(&out_dir);
        let staged: StagedPackage = match create_package(&input) {
            Ok(s) => s,
            Err(e) => {
                cleanup_new_staging(&out_dir, &staging_before);
                let msg = format!("打包失败：{}", e);
                emit_progress(progress, &job_id, session_id, i, total, "pack", "failed", Some(msg.clone()), "failed", 100);
                let result = finish_failure(
                    home,
                    JobFailure {
                        job_id,
                        session_id: session_id.clone(),
                        title,
                        error: ExportJobError {
                            stage: "pack".into(),
                            code: "PACK_FAILED".into(),
                            message: msg,
                            retryable: true,
                        },
                        report: Some(redacted_report.clone()),
                        elapsed_ms: job_start.elapsed().as_millis() as u64,
                        job_name: None,
                    },
                    &ruleset_version,
                    &lexicon_hash,
                    profile,
                );
                jobs.push(result);
                continue;
            }
        };
        let job_name = staged.job_name.clone();
        let manifest_file_count = fs::read_to_string(&staged.manifest_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Manifest>(&s).ok())
            .map(|m| m.files.len())
            .unwrap_or(0);
        let pack_detail = format!("{} files", manifest_file_count);
        emit_progress(progress, &job_id, session_id, i, total, "pack", "done", Some(pack_detail), "running", 78);

        // ------- Stage 4: rescan -------
        let mut guard = StagingGuard::new(staged.staging_dir.clone());
        if cancelled() {
            emit_progress(progress, &job_id, session_id, i, total, "rescan", "failed", Some("已取消".into()), "cancelled", 80);
            jobs.push(ExportJobResult {
                job_id,
                session_id: session_id.clone(),
                session_title: Some(title),
                job_name: Some(job_name),
                status: ExportJobStatus::Cancelled,
                job_dir: None,
                error: None,
                report_summary: None,
                stats: ExportJobStats::default(),
            });
            continue;
        }
        emit_progress(progress, &job_id, session_id, i, total, "rescan", "running", None, "running", 82);

        #[cfg(test)]
        let test_fail = matches!(gate_mode, GateMode::Fail);
        #[cfg(not(test))]
        let test_fail = { let _ = &gate_mode; false };
        if test_fail {
            // 仅测试构建：注入违规文件让真实门禁判定 FAIL
            let raw_dir = staged.staging_dir.join("raw");
            let _ = fs::create_dir_all(&raw_dir);
            let _ = fs::write(raw_dir.join("leak.txt"), b"13800001234");
        }

        let gate = tl_redact::run_gate(&staged.staging_dir, &staged.report_path, &ctx, Utc::now());
        if !gate.outcome.status.is_pass() {
            let msg = "整包复扫未通过，产物已清理".to_string();
            emit_progress(progress, &job_id, session_id, i, total, "rescan", "failed", Some("FAIL".into()), "failed", 100);
            let result = finish_failure(
                home,
                JobFailure {
                    job_id,
                    session_id: session_id.clone(),
                    title,
                    error: ExportJobError {
                        stage: "rescan".into(),
                        code: "RESCAN_FAILED".into(),
                        message: msg,
                        retryable: true,
                    },
                    report: Some(gate.report.clone()),
                    elapsed_ms: job_start.elapsed().as_millis() as u64,
                    job_name: Some(job_name),
                },
                &ruleset_version,
                &lexicon_hash,
                profile,
            );
            // guard 在作用域结束时删除 staging
            jobs.push(result);
            continue;
        }

        if cancelled() {
            emit_progress(progress, &job_id, session_id, i, total, "rescan", "failed", Some("已取消".into()), "cancelled", 95);
            jobs.push(ExportJobResult {
                job_id,
                session_id: session_id.clone(),
                session_title: Some(title),
                job_name: Some(job_name),
                status: ExportJobStatus::Cancelled,
                job_dir: None,
                error: None,
                report_summary: None,
                stats: ExportJobStats::default(),
            });
            continue;
        }

        if let Err(e) = fs::rename(&staged.staging_dir, &staged.final_dir) {
            let msg = format!("产物重命名失败：{}", e);
            emit_progress(progress, &job_id, session_id, i, total, "rescan", "failed", Some(msg.clone()), "failed", 100);
            let result = finish_failure(
                home,
                JobFailure {
                    job_id,
                    session_id: session_id.clone(),
                    title,
                    error: ExportJobError {
                        stage: "rescan".into(),
                        code: "RENAME_FAILED".into(),
                        message: msg,
                        retryable: true,
                    },
                    report: Some(gate.report.clone()),
                    elapsed_ms: job_start.elapsed().as_millis() as u64,
                    job_name: Some(job_name),
                },
                &ruleset_version,
                &lexicon_hash,
                profile,
            );
            jobs.push(result);
            continue;
        }
        guard.disarm();

        let (files_written, package_bytes) = count_dir_files(&staged.final_dir);
        let elapsed_ms = job_start.elapsed().as_millis() as u64;
        emit_progress(progress, &job_id, session_id, i, total, "rescan", "done", Some("PASS".into()), "succeeded", 100);

        // 历史记录（成功）
        let history_entry = HistoryEntry {
            time: Utc::now(),
            session_id: session_id.clone(),
            session_title: title.clone(),
            job_id: job_id.clone(),
            job_dir: Some(staged.final_dir.to_string_lossy().into_owned()),
            profile,
            status: "succeeded".to_string(),
            ruleset_version: ruleset_version.clone(),
            lexicon_hash: lexicon_hash.clone(),
            report: gate.report.clone(),
            error: None,
        };
        let _ = append_history(home, history_entry);

        jobs.push(ExportJobResult {
            job_id,
            session_id: session_id.clone(),
            session_title: Some(title),
            job_name: Some(job_name),
            status: ExportJobStatus::Succeeded,
            job_dir: Some(staged.final_dir.to_string_lossy().into_owned()),
            error: None,
            report_summary: Some(gate.report),
            stats: ExportJobStats {
                files_written,
                total_hits: redacted_report.summary.total_hits,
                package_bytes,
                elapsed_ms,
            },
        });
    }

    ExportBatchResult {
        batch_id: batch_id.to_string(),
        profile,
        out_dir: out_dir_str,
        jobs,
        started_at,
        elapsed_ms: batch_start.elapsed().as_millis() as u64,
    }
}

/// 同步执行一次导出批次（供测试与后台线程调用）。
pub fn run_export(
    home: &Path,
    registry: &AdapterRegistry,
    settings: &AppSettings,
    req: &ExportRequest,
    batch_id: &str,
    job_ids: &[String],
    progress: &mut dyn FnMut(ExportProgress),
    cancelled: &dyn Fn() -> bool,
) -> ExportBatchResult {
    run_export_inner(
        home,
        registry,
        settings,
        req,
        batch_id,
        job_ids,
        progress,
        cancelled,
        GateMode::Real,
    )
}

struct ActiveBatch {
    batch_id: String,
    job_ids: Vec<String>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct ManagerState {
    active: Option<ActiveBatch>,
    results: HashMap<String, ExportBatchResult>,
    job_to_batch: HashMap<String, String>,
}

/// 导出批次管理器：同一时间只允许一个批次，后台线程执行，结果按 batch_id 取回。
#[derive(Clone, Default)]
pub struct ExportManager {
    state: Arc<Mutex<ManagerState>>,
}

impl ExportManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_busy(&self) -> bool {
        self.state.lock().map(|s| s.active.is_some()).unwrap_or(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        home: PathBuf,
        registry: Arc<AdapterRegistry>,
        settings: AppSettings,
        req: ExportRequest,
        on_progress: Arc<dyn Fn(ExportProgress) + Send + Sync>,
        on_done: Option<Arc<dyn Fn(&ExportBatchResult) + Send + Sync>>,
    ) -> Result<StartExportResponse, ApiError> {
        if req.session_ids.is_empty() {
            return Err(ApiError::new("EMPTY_SELECTION", "请至少选择 1 个会话"));
        }
        let batch_id = uuid::Uuid::new_v4().to_string();
        let job_ids: Vec<String> = (0..req.session_ids.len())
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut st = self
                .state
                .lock()
                .map_err(|_| ApiError::new("INTERNAL", "导出管理器状态异常"))?;
            if st.active.is_some() {
                return Err(ApiError::new("EXPORT_BUSY", "已有导出任务正在进行，请等待完成"));
            }
            for jid in &job_ids {
                st.job_to_batch.insert(jid.clone(), batch_id.clone());
            }
            st.active = Some(ActiveBatch {
                batch_id: batch_id.clone(),
                job_ids: job_ids.clone(),
                cancel: cancel.clone(),
            });
        }

        let state = self.state.clone();
        let batch_id_thread = batch_id.clone();
        let req_thread = req.clone();
        let job_ids_thread = job_ids.clone();
        let progress_cb = on_progress;
        std::thread::spawn(move || {
            let cancel_flag = cancel.clone();
            let cancelled = move || cancel_flag.load(Ordering::SeqCst);
            let mut progress = move |p: ExportProgress| progress_cb(p);
            let result = run_export(
                &home,
                &registry,
                &settings,
                &req_thread,
                &batch_id_thread,
                &job_ids_thread,
                &mut progress,
                &cancelled,
            );
            if let Ok(mut st) = state.lock() {
                st.results.insert(batch_id_thread.clone(), result.clone());
                if st
                    .active
                    .as_ref()
                    .map(|a| a.batch_id == batch_id_thread)
                    .unwrap_or(false)
                {
                    st.active = None;
                }
            }
            if let Some(cb) = on_done {
                cb(&result);
            }
        });

        Ok(StartExportResponse { batch_id, job_ids })
    }

    /// 取消：接受 batch_id 或任一 job_id；返回是否命中活动批次。
    pub fn cancel(&self, id: &str) -> bool {
        let Ok(st) = self.state.lock() else {
            return false;
        };
        let Some(active) = st.active.as_ref() else {
            return false;
        };
        if active.batch_id == id || active.job_ids.iter().any(|j| j == id) {
            active.cancel.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    pub fn result(&self, batch_id: &str) -> Option<ExportBatchResult> {
        let st = self.state.lock().ok()?;
        st.results.get(batch_id).cloned()
    }

    pub fn result_for_job(&self, job_id: &str) -> Option<ExportBatchResult> {
        let st = self.state.lock().ok()?;
        let batch = st.job_to_batch.get(job_id)?;
        st.results.get(batch).cloned()
    }

    pub fn job_dir(&self, job_id: &str) -> Option<String> {
        let st = self.state.lock().ok()?;
        for result in st.results.values() {
            for job in &result.jobs {
                if job.job_id == job_id {
                    return job.job_dir.clone();
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tl_ir::{AdapterError, HarnessAdapter, ParseOutput, SessionRef};

    fn fixture_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/dsh/root")
    }

    fn copy_dir(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for e in fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            if p.is_dir() {
                copy_dir(&p, &dst.join(e.file_name()));
            } else {
                fs::copy(&p, dst.join(e.file_name())).unwrap();
            }
        }
    }

    fn setup_home() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        fs::create_dir_all(&home).unwrap();
        (d, home)
    }

    fn scan_fixture(home: &Path) -> (PathBuf, AdapterRegistry, AppSettings, Vec<SessionEntry>) {
        let persistent = home.parent().unwrap().join("root-copy");
        if persistent.exists() {
            fs::remove_dir_all(&persistent).unwrap();
        }
        copy_dir(&fixture_root(), &persistent);
        let mut registry = AdapterRegistry::new();
        registry.register(std::sync::Arc::new(tl_adapter_dsh::DshAdapter::new()));
        let settings = AppSettings {
            dsh_root: Some(persistent.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let summary = crate::scan(&home.to_path_buf(), &settings, &registry, &mut |_| {}, &|| false);
        assert!(!summary.cancelled);
        let idx = load_index(home).unwrap();
        (persistent, registry, settings, idx.sessions)
    }

    #[test]
    fn export_success_layout_redaction_rescan_pass_and_determinism() {
        let (_d, home) = setup_home();
        let out = home.parent().unwrap().join("exports");
        let (_root, registry, settings, sessions) = scan_fixture(&home);
        let parsed = sessions
            .iter()
            .find(|s| s.id == "dsh:ws-alpha/auth-refactor/session.jsonl")
            .unwrap();
        let req = ExportRequest {
            session_ids: vec![parsed.id.clone()],
            profile: Profile::Annotation,
            out_dir: Some(out.to_string_lossy().into_owned()),
            retry_of: None,
        };
        let job_ids = vec![uuid::Uuid::new_v4().to_string()];
        let mut events = Vec::new();
        let result = run_export(&home, &registry, &settings, &req, "batch-1", &job_ids, &mut |p| events.push(p), &|| false);
        assert_eq!(result.jobs.len(), 1);
        let job = &result.jobs[0];
        assert_eq!(job.status, ExportJobStatus::Succeeded, "err={:?}", job.error);
        let job_dir = PathBuf::from(job.job_dir.as_ref().unwrap());
        assert!(job_dir.exists());
        assert!(job_dir.join("manifest.json").exists());
        assert!(job_dir.join("trajectory/run.redacted.jsonl").exists());
        assert!(job_dir.join("redact_report.json").exists());
        assert!(job_dir.join("RULESET_VERSION").exists());
        assert!(!job_dir.join("raw").exists());
        // staging 无残留
        let leftovers: Vec<_> = fs::read_dir(&out)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".staging_"))
            .collect();
        assert!(leftovers.is_empty());
        let manifest: Manifest = serde_json::from_str(&fs::read_to_string(job_dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.run_id, parsed.id);
        assert_eq!(manifest.harness, "dsh");
        assert_eq!(manifest.parse_status, PackageParseStatus::Parsed);
        assert_eq!(manifest.profile, "annotation");
        assert_eq!(manifest.ruleset_version, "v1.3.0");
        assert_eq!(manifest.lexicon_hash.len(), 64);
        assert!(!manifest.files.is_empty());
        // 报告 rescan PASS
        let report: RedactReport = serde_json::from_str(&fs::read_to_string(job_dir.join("redact_report.json")).unwrap()).unwrap();
        assert_eq!(report.rescan.status, RescanStatus::Pass);
        // 无原始 /Users/alex 或手机号
        let mut all_text = String::new();
        fn walk(dir: &Path, out: &mut String) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push_str(&String::from_utf8_lossy(&fs::read(&p).unwrap()));
                }
            }
        }
        walk(&job_dir, &mut all_text);
        assert!(!all_text.contains("/Users/alex"), "包内泄漏原始家目录");
        assert!(!all_text.contains("13800001234"));
        assert_eq!(job.stats.files_written, count_dir_files(&job_dir).0);
        assert!(job.stats.files_written > 0);
        // 事件包含四阶段
        for stage in ["align", "redact", "pack", "rescan"] {
            assert!(events.iter().any(|e| e.stage == stage && e.stage_state == "done"), "缺少阶段 {}", stage);
        }
        assert!(events.iter().any(|e| e.job_state == "succeeded"));
        // 相同输入再导出：trajectory 与报告核心字段一致
        let req2 = req.clone();
        let job_ids2 = vec![uuid::Uuid::new_v4().to_string()];
        let r2 = run_export(&home, &registry, &settings, &req2, "batch-2", &job_ids2, &mut |_| {}, &|| false);
        let job2 = &r2.jobs[0];
        assert_eq!(job2.status, ExportJobStatus::Succeeded);
        let dir2 = PathBuf::from(job2.job_dir.as_ref().unwrap());
        assert_ne!(dir2, job_dir);
        let t1 = fs::read(job_dir.join("trajectory/run.redacted.jsonl")).unwrap();
        let t2 = fs::read(dir2.join("trajectory/run.redacted.jsonl")).unwrap();
        assert_eq!(t1, t2);
        let rep1: RedactReport = serde_json::from_str(&fs::read_to_string(job_dir.join("redact_report.json")).unwrap()).unwrap();
        let rep2: RedactReport = serde_json::from_str(&fs::read_to_string(dir2.join("redact_report.json")).unwrap()).unwrap();
        assert_eq!(rep1.summary, rep2.summary);
        assert_eq!(rep1.samples, rep2.samples);
        assert_eq!(rep1.heuristics, rep2.heuristics);
    }

    #[test]
    fn force_fail_gate_cleans_up_and_records_history() {
        let (_d, home) = setup_home();
        let out = home.parent().unwrap().join("exports");
        let (_root, registry, settings, sessions) = scan_fixture(&home);
        let sid = sessions[0].id.clone();
        let req = ExportRequest {
            session_ids: vec![sid.clone()],
            profile: Profile::Internal,
            out_dir: Some(out.to_string_lossy().into_owned()),
            retry_of: None,
        };
        let mut events = Vec::new();
        let job_ids = vec!["job-fail-1".to_string()];
        let result = run_export_inner(
            &home,
            &registry,
            &settings,
            &req,
            "batch-fail",
            &job_ids,
            &mut |p| events.push(p),
            &|| false,
            GateMode::Fail,
        );
        let job = &result.jobs[0];
        assert_eq!(job.status, ExportJobStatus::Failed);
        let err = job.error.as_ref().unwrap();
        assert_eq!(err.stage, "rescan");
        assert!(err.message.contains("整包复扫未通过"));
        assert!(job.report_summary.is_some());
        assert_eq!(job.report_summary.as_ref().unwrap().rescan.status, RescanStatus::Fail);
        assert!(job.job_dir.is_none());
        let entries: Vec<_> = fs::read_dir(&out).unwrap().flatten().collect();
        assert!(entries.is_empty(), "out_root 不应有 final 或 staging 残留: {:?}", entries);
        let hist = crate::history::load_history(&home);
        assert_eq!(hist.entries.len(), 1);
        assert_eq!(hist.entries[0].status, "failed");
        assert!(hist.entries[0].job_dir.is_none());
        assert!(events.iter().any(|e| e.stage == "rescan" && e.stage_state == "failed"));
    }

    #[test]
    fn cancel_during_redact_leaves_no_artifacts_and_no_history_then_retry_succeeds() {
        let (_d, home) = setup_home();
        let out = home.parent().unwrap().join("exports");
        let (_root, registry, settings, sessions) = scan_fixture(&home);
        let sid = sessions[0].id.clone();
        let req = ExportRequest {
            session_ids: vec![sid.clone()],
            profile: Profile::Annotation,
            out_dir: Some(out.to_string_lossy().into_owned()),
            retry_of: None,
        };
        let flag = AtomicBool::new(false);
        let job_ids = vec!["job-cancel-1".to_string()];
        let result = run_export_inner(
            &home,
            &registry,
            &settings,
            &req,
            "batch-cancel",
            &job_ids,
            &mut |p| {
                if p.stage == "redact" && p.stage_state == "running" {
                    flag.store(true, Ordering::SeqCst);
                }
            },
            &|| flag.load(Ordering::SeqCst),
            GateMode::Real,
        );
        let job = &result.jobs[0];
        assert_eq!(job.status, ExportJobStatus::Cancelled);
        assert!(job.job_dir.is_none());
        assert!(crate::history::load_history(&home).entries.is_empty());
        if out.exists() {
            assert!(fs::read_dir(&out).unwrap().flatten().count() == 0);
        }
        // 重新 start 原请求可成功
        let job_ids2 = vec!["job-cancel-2".to_string()];
        let r2 = run_export(&home, &registry, &settings, &req, "batch-retry", &job_ids2, &mut |_| {}, &|| false);
        assert_eq!(r2.jobs[0].status, ExportJobStatus::Succeeded);
        assert_eq!(crate::history::load_history(&home).entries.len(), 1);
    }

    #[test]
    fn multi_session_creates_independent_jobs_with_ordered_events() {
        let (_d, home) = setup_home();
        let out = home.parent().unwrap().join("exports");
        let (_root, registry, settings, sessions) = scan_fixture(&home);
        let ids: Vec<String> = sessions.iter().take(2).map(|s| s.id.clone()).collect();
        let req = ExportRequest {
            session_ids: ids.clone(),
            profile: Profile::Annotation,
            out_dir: Some(out.to_string_lossy().into_owned()),
            retry_of: None,
        };
        let job_ids = vec!["j0".to_string(), "j1".to_string()];
        let mut events: Vec<ExportProgress> = Vec::new();
        let result = run_export(&home, &registry, &settings, &req, "batch-multi", &job_ids, &mut |p| events.push(p), &|| false);
        assert_eq!(result.jobs.len(), 2);
        assert!(result.jobs.iter().all(|j| j.status == ExportJobStatus::Succeeded));
        let dirs: HashSet<String> = result.jobs.iter().map(|j| j.job_dir.clone().unwrap()).collect();
        assert_eq!(dirs.len(), 2);
        assert!(events.iter().any(|e| e.session_index == 0 && e.session_total == 2));
        assert!(events.iter().any(|e| e.session_index == 1 && e.session_total == 2));
        // 事件中 session_index 单调
        let idxs: Vec<usize> = events.iter().filter(|e| e.stage == "align" && e.stage_state == "running").map(|e| e.session_index).collect();
        assert_eq!(idxs, vec![0, 1]);
    }

    struct SlowAdapter {
        calls: Arc<AtomicUsize>,
    }
    impl HarnessAdapter for SlowAdapter {
        fn id(&self) -> &str { "slow" }
        fn version(&self) -> &str { "0.1.0" }
        fn default_roots(&self) -> Vec<PathBuf> { vec![PathBuf::from("slow-root")] }
        fn discover(&self, _root: &Path) -> Result<Vec<SessionRef>, AdapterError> { Ok(Vec::new()) }
        fn parse(&self, _session: &SessionRef) -> Result<ParseOutput, AdapterError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(150));
            Err(AdapterError::Unsupported { reason: "慢桩".into() })
        }
    }

    #[test]
    fn manager_busy_returns_export_busy_and_recovers_after_done() {
        let (_d, home) = setup_home();
        let out = home.parent().unwrap().join("exports");
        let (root, _registry, settings, _sessions) = scan_fixture(&home);
        // 构造一个没有 run 缓存的旧索引项，迫使后台导出走 parse（慢桩）
        let mut idx = load_index(&home).unwrap();
        let mut e = idx.sessions.remove(0);
        e.id = "slow:1".into();
        e.harness = "slow".into();
        e.source_path = root.to_string_lossy().into_owned();
        e.cache_key = "missing-cache-key".into();
        e.status = "parsed".into();
        idx.sessions.push(e.clone());
        crate::index::save_index(&home, &idx).unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let mut reg = AdapterRegistry::new();
        reg.register(Arc::new(SlowAdapter { calls: calls.clone() }));
        let reg = Arc::new(reg);
        let mgr = ExportManager::new();
        let req = ExportRequest {
            session_ids: vec!["slow:1".into()],
            profile: Profile::Annotation,
            out_dir: Some(out.to_string_lossy().into_owned()),
            retry_of: None,
        };
        let resp = mgr
            .start(home.clone(), reg.clone(), settings.clone(), req.clone(), Arc::new(|_| {}), None)
            .unwrap();
        // 第一批运行中，第二次 start 返回 EXPORT_BUSY
        let second = mgr.start(home.clone(), reg.clone(), settings.clone(), req.clone(), Arc::new(|_| {}), None);
        let err = second.err().unwrap();
        assert_eq!(err.code, "EXPORT_BUSY");
        // 等待结束（慢桩 parse 失败）
        let mut waited = 0;
        loop {
            if let Some(r) = mgr.result(&resp.batch_id) {
                assert_eq!(r.jobs[0].status, ExportJobStatus::Failed);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            waited += 1;
            assert!(waited < 200, "等待导出超时");
        }
        assert!(calls.load(Ordering::SeqCst) >= 1);
        assert!(!mgr.is_busy());
        // 结束后可再次启动
        let again = mgr.start(home, reg, settings, req, Arc::new(|_| {}), None);
        assert!(again.is_ok());
        // 等其结束
        let mut waited = 0;
        while mgr.is_busy() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            waited += 1;
            assert!(waited < 200);
        }
    }
}
