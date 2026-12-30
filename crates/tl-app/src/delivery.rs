//! 离线工作包。预览只冻结交付清单的摘要，启动时从受锁的任务重建全部内容。
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tl_ir::Profile;
use tl_pack::delivery::{self as pack, FileSpec, Source};
use tl_redact::{files::is_secret_file, redact_text, DetectCtx, RuleSet, SessionMap};
use uuid::Uuid;

use crate::capture::{self, CaptureTemplate};
use crate::material_review::{digest, inspect, name_key, MaterialReview};
use crate::materials::version_path;
use crate::tasks::{check_local_path, lock_for_edit};
use crate::{load_active_lexicon, ApiError, MaterialRole, MaterialUse, Task};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryFormat {
    Directory,
    Zip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Serialize)]
pub struct DeliveryEntry {
    #[serde(flatten)]
    pub spec: FileSpec,
    pub version_id: Option<String>,
    pub manual: bool,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct Request {
    task_id: String,
    revision: u64,
    package_name: String,
    format: DeliveryFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture: Option<(String, CaptureTemplate)>,
}

#[derive(Debug, Serialize)]
pub struct DeliveryPreview {
    pub job_id: String,
    pub task_id: String,
    pub revision: u64,
    pub package_name: String,
    pub format: DeliveryFormat,
    pub scope_id: String,
    pub entries: Vec<DeliveryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryResult {
    pub job_id: String,
    pub status: DeliveryStatus,
    pub done: usize,
    pub total: usize,
    pub path: Option<PathBuf>,
    pub error: Option<ApiError>,
}

fn invalid(message: &str) -> ApiError {
    ApiError::new("DELIVERY_INVALID", message)
}

fn stale() -> ApiError {
    ApiError::new("DELIVERY_STALE", "材料、草稿或规则已变化，请重新复核和预览")
}

fn io_error(e: io::Error) -> ApiError {
    if e.kind() == io::ErrorKind::AlreadyExists {
        return ApiError::new("DELIVERY_EXISTS", "目标已存在，请修改包名或选择其他目录");
    }
    ApiError::new(
        "DELIVERY_IO",
        format!("交付失败，请检查文件、目录和可用空间：{e}"),
    )
}

fn relative_path(report: &MaterialReview, usage: &MaterialUse) -> String {
    let folder = match usage.role {
        MaterialRole::Input => "input",
        MaterialRole::Output => "output",
        MaterialRole::Answer => "answer",
    };
    format!("{folder}/{}", report.text(&name_key(usage)))
}

#[derive(Default)]
struct Contents {
    entries: Vec<DeliveryEntry>,
    sources: Vec<Source>,
}

impl Contents {
    fn captured_file(&mut self, dir: &Path, folder: &str, file: &FileSpec) -> Result<(), ApiError> {
        let path = dir.join(&file.path);
        check_local_path(&path)?;
        let bytes = fs::read(&path).map_err(io_error)?;
        if file.size != bytes.len() as u64 || digest(&bytes) != file.sha256 {
            return Err(stale());
        }
        if Path::new(&file.path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("jsonl"))
        {
            return Err(crate::native_trace::blocked(
                "原生交付中只能包含本轮已核实的主 JSONL",
            ));
        }
        let target = format!("{folder}/{}", file.path);
        if let Ok(text) = std::str::from_utf8(&bytes) {
            if !text.contains('\0') {
                self.add_text(&target, text);
                return Ok(());
            }
        }
        self.entries.push(DeliveryEntry {
            spec: FileSpec {
                path: target,
                ..file.clone()
            },
            version_id: None,
            manual: true,
            text: None,
        });
        self.sources.push(Source::ReviewedFile(path));
        Ok(())
    }

    fn capture(
        home: &Path,
        task: &Task,
        attempt_id: &str,
        template: CaptureTemplate,
    ) -> Result<Self, ApiError> {
        let run = capture::reviewed(home, task, attempt_id)?;
        let (original, archive) = run.verify()?;
        let trace = run.status.trace.as_ref().ok_or_else(stale)?;
        let diff = run.status.diff.as_ref().ok_or_else(stale)?;
        if template.require_patch && diff.patch.is_none() {
            return Err(invalid(
                "当前模板要求可重放的完整补丁，请检查 Git 环境和基线",
            ));
        }
        if template.require_output && !diff.changes.iter().any(|c| c.sha256.is_some()) {
            return Err(invalid("当前模板要求运行产生的最终文件"));
        }
        let mut contents = Self::default();
        contents.entries.push(DeliveryEntry {
            spec: FileSpec {
                path: format!("native/{}", trace.name),
                size: trace.size,
                sha256: trace.sha256.clone(),
            },
            version_id: Some(trace.session_id.clone()),
            manual: true,
            text: None,
        });
        contents.sources.push(Source::Native { original, archive });
        if template.include_input {
            if run.baseline.files.is_empty() {
                return Err(invalid("当前模板要求输入文件，请添加输入后重新采集"));
            }
            for file in run.baseline.files.values() {
                contents.captured_file(&run.dir().join("before"), "input", file)?;
            }
        }
        if template.include_instruction {
            contents.add_text("instruction.md", &run.instruction);
        }
        for change in diff
            .changes
            .iter()
            .filter(|_| template.include_output || template.require_output)
        {
            if let Some(hash) = &change.sha256 {
                let file = FileSpec {
                    path: change.path.clone(),
                    size: change.size,
                    sha256: hash.clone(),
                };
                contents.captured_file(&run.status.workspace, "output", &file)?;
            }
        }
        contents.add_text(
            "changes.json",
            &serde_json::to_string_pretty(&diff.changes).map_err(|_| internal())?,
        );
        if let Some(patch) = diff
            .patch
            .as_ref()
            .filter(|_| template.include_patch || template.require_patch)
        {
            contents.add_text("changes.patch", patch);
        }
        Ok(contents)
    }

    fn add_text(&mut self, path: &str, text: &str) {
        self.entries.push(DeliveryEntry {
            spec: FileSpec {
                path: path.into(),
                size: text.len() as u64,
                sha256: digest(text.as_bytes()),
            },
            version_id: None,
            manual: false,
            text: Some(text.into()),
        });
        self.sources.push(Source::Text(text.as_bytes().to_vec()));
    }

    fn add_material(
        &mut self,
        home: &Path,
        task: &Task,
        report: &MaterialReview,
        usage: &MaterialUse,
    ) -> Result<(), ApiError> {
        let version = task
            .versions
            .iter()
            .find(|v| v.version_id == usage.version_id)
            .ok_or_else(stale)?;
        let attachment = report
            .attachments
            .iter()
            .find(|a| a.version_id == usage.version_id)
            .ok_or_else(stale)?;
        let name = report.text(&name_key(usage));
        let extension = Path::new(&version.file_name)
            .extension()
            .ok_or_else(stale)?;
        if !pack::safe_name(name)
            || is_secret_file(Path::new(name))
            || !Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
        {
            return Err(invalid(
                "请核对交付文件名，保留材料的原扩展名并移除密钥类文件",
            ));
        }
        let (size, sha256, source) = match &attachment.content {
            Some(bytes) => (
                bytes.len() as u64,
                digest(bytes),
                Source::Text(bytes.clone()),
            ),
            None if attachment.manual && attachment.sha256 == version.sha256 => (
                version.size,
                version.sha256.clone(),
                Source::ReviewedFile(version_path(home, &task.task_id, version)),
            ),
            None => return Err(stale()),
        };
        self.entries.push(DeliveryEntry {
            spec: FileSpec {
                path: relative_path(report, usage),
                size,
                sha256,
            },
            version_id: Some(version.version_id.clone()),
            manual: attachment.manual,
            text: attachment
                .content
                .as_ref()
                .map(|bytes| String::from_utf8(bytes.clone()))
                .transpose()
                .map_err(|_| stale())?,
        });
        self.sources.push(source);
        Ok(())
    }

    fn build(home: &Path, task: &Task, report: &MaterialReview) -> Result<Self, ApiError> {
        report.check_clean()?;
        if !report.confirmed {
            return Err(ApiError::new("REVIEW_REQUIRED", "请先核对材料和业务结果"));
        }
        if report.missing_input || !task.uses.iter().any(|u| u.role == MaterialRole::Output) {
            return Err(invalid("请选择输入和输出材料"));
        }
        let approach = report.text("approach");
        if approach.trim().is_empty() {
            return Err(invalid("请填写人工做法"));
        }
        let mut contents = Self::default();
        let mut answer = report.text("answer_text").to_string();
        for usage in &task.uses {
            if usage.role == MaterialRole::Answer {
                let shared = task
                    .uses
                    .iter()
                    .find(|u| u.role == MaterialRole::Output && u.version_id == usage.version_id);
                if !answer.trim().is_empty() {
                    answer.push_str("\n\n");
                }
                answer.push_str(&relative_path(report, shared.unwrap_or(usage)));
                if shared.is_some() {
                    continue;
                }
            }
            contents.add_material(home, task, report, usage)?;
        }
        if task.answer_stale || answer.trim().is_empty() {
            return Err(invalid("请填写文字答案或重新选定答案文件"));
        }
        contents.add_text("approach.md", approach);
        contents.add_text("answer.md", &answer);
        let instruction = report.text("instruction");
        if !instruction.trim().is_empty() {
            contents.add_text("instruction.md", instruction);
        }
        Ok(contents)
    }
}

// 检查最终序列化的全文和相对路径，包含 CSV 重新转义和答案引用产生的新内容。
fn rescan(
    home: &Path,
    package_name: &str,
    specs: &[FileSpec],
    sources: &[Source],
    rules_version: &str,
) -> Result<(), ApiError> {
    let rules = RuleSet::builtin().map_err(|e| ApiError::new("RULESET_INVALID", e.to_string()))?;
    let lex = load_active_lexicon(home)
        .map_err(|e| ApiError::new("LEXICON_INVALID", e))?
        .lexicon;
    if format!("{} / {}", rules.ruleset_version, lex.hash()) != rules_version {
        return Err(stale());
    }
    let ctx = DetectCtx::new(&rules, &lex, Profile::Annotation);
    let mut map = SessionMap::new();
    let mut check = |text: &str, message: &str| {
        if tl_redact::detectors::path_identity::local_paths(text)
            .next()
            .is_none()
            && redact_text(text, &ctx, &mut map).hits.is_empty()
        {
            Ok(())
        } else {
            Err(ApiError::new("DELIVERY_RESIDUAL", message))
        }
    };
    check(package_name, "包名含有敏感信息，请修改包名")?;
    for (spec, source) in specs.iter().zip(sources) {
        check(&spec.path, "交付路径含有敏感信息，请修改文件名")?;
        check(
            &format!("{package_name}/{}", spec.path),
            "请处理包名或交付路径中的敏感信息",
        )?;
        if let Source::Text(bytes) = source {
            let text = std::str::from_utf8(bytes).map_err(|_| stale())?;
            let message = if spec.path == "changes.patch" {
                "补丁需要脱敏，请先处理基线与产物并重新采集，再核对补丁可应用性".to_owned()
            } else {
                format!("{} 仍含敏感信息，请返回上一步处理", spec.path)
            };
            check(text, &message)?;
        }
    }
    Ok(())
}

struct Plan {
    preview: DeliveryPreview,
    specs: Vec<FileSpec>,
    sources: Vec<Source>,
    rules_version: String,
}

fn build_plan(home: &Path, task: &Task, job_id: &str, request: &Request) -> Result<Plan, ApiError> {
    if !pack::safe_name(&request.package_name) || is_secret_file(Path::new(&request.package_name)) {
        return Err(invalid("请修改包名，避免使用路径、保留名和特殊字符"));
    }
    let (contents, scope_id, rules_version) = if let Some((attempt, template)) = &request.capture {
        let contents = Contents::capture(home, task, attempt, *template)?;
        let rules =
            RuleSet::builtin().map_err(|e| ApiError::new("RULESET_INVALID", e.to_string()))?;
        let lex = load_active_lexicon(home)
            .map_err(|e| ApiError::new("LEXICON_INVALID", e))?
            .lexicon;
        let version = format!("{} / {}", rules.ruleset_version, lex.hash());
        let scope = digest(&serde_json::to_vec(&(request, &version)).map_err(|_| internal())?);
        (contents, scope, version)
    } else {
        let report = inspect(home, task)?;
        (
            Contents::build(home, task, &report)?,
            report.scope_id,
            report.rules_version,
        )
    };
    let Contents { entries, sources } = contents;
    let specs: Vec<_> = entries.iter().map(|e| e.spec.clone()).collect();
    pack::validate_manifest(&specs).map_err(|e| invalid(&e.to_string()))?;
    rescan(
        home,
        &request.package_name,
        &specs,
        &sources,
        &rules_version,
    )?;
    Ok(Plan {
        preview: DeliveryPreview {
            job_id: job_id.into(),
            task_id: task.task_id.clone(),
            revision: task.revision,
            package_name: request.package_name.clone(),
            format: request.format,
            scope_id,
            entries,
        },
        specs,
        sources,
        rules_version,
    })
}

fn fingerprint(preview: &DeliveryPreview) -> Result<String, ApiError> {
    Ok(digest(&serde_json::to_vec(preview).map_err(|_| stale())?))
}

#[derive(Serialize)]
struct RecordedEntry {
    #[serde(flatten)]
    spec: FileSpec,
    version_id: Option<String>,
    manual: bool,
}

#[derive(Serialize)]
struct Frozen {
    job_id: String,
    request: Request,
    scope_id: String,
    fingerprint: String,
    entries: Vec<RecordedEntry>,
}

struct Job {
    cancelled: AtomicBool,
    result: Mutex<DeliveryResult>,
}

#[derive(Default)]
struct Jobs {
    pending: VecDeque<Frozen>,
    active: HashMap<String, Arc<Job>>,
}

#[derive(Clone)]
pub struct DeliveryManager {
    home: PathBuf,
    jobs: Arc<Mutex<Jobs>>,
}

fn internal() -> ApiError {
    ApiError::new("INTERNAL", "交付作业暂时不可用，请重新预览")
}

impl DeliveryManager {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            jobs: Arc::default(),
        }
    }

    pub fn preview_delivery(
        &self,
        task_id: &str,
        expected_revision: u64,
        package_name: &str,
        format: DeliveryFormat,
    ) -> Result<DeliveryPreview, ApiError> {
        self.preview(Request {
            task_id: task_id.into(),
            revision: expected_revision,
            package_name: package_name.into(),
            format,
            capture: None,
        })
    }

    pub fn preview_capture_delivery(
        &self,
        task_id: &str,
        revision: u64,
        attempt_id: &str,
        package_name: &str,
        format: DeliveryFormat,
        template: CaptureTemplate,
    ) -> Result<DeliveryPreview, ApiError> {
        self.preview(Request {
            task_id: task_id.into(),
            revision,
            package_name: package_name.into(),
            format,
            capture: Some((attempt_id.into(), template)),
        })
    }

    fn preview(&self, request: Request) -> Result<DeliveryPreview, ApiError> {
        let (_guard, task) = lock_for_edit(&self.home, &request.task_id, request.revision)?;
        let job_id = Uuid::new_v4().to_string();
        let preview = build_plan(&self.home, &task, &job_id, &request)?.preview;
        let entries = preview
            .entries
            .iter()
            .map(|entry| RecordedEntry {
                spec: entry.spec.clone(),
                version_id: entry.version_id.clone(),
                manual: entry.manual,
            })
            .collect();
        let frozen = Frozen {
            job_id,
            request,
            scope_id: preview.scope_id.clone(),
            fingerprint: fingerprint(&preview)?,
            entries,
        };
        let mut jobs = self.jobs.lock().map_err(|_| internal())?;
        if jobs.pending.len() == 64 {
            jobs.pending.pop_front();
        }
        jobs.pending.push_back(frozen);
        Ok(preview)
    }

    pub fn start_delivery(&self, job_id: &str, out_dir: &Path) -> Result<DeliveryResult, ApiError> {
        self.start_reviewed_delivery(job_id, out_dir, &[])
    }

    pub fn start_reviewed_delivery(
        &self,
        job_id: &str,
        out_dir: &Path,
        confirmed_paths: &[String],
    ) -> Result<DeliveryResult, ApiError> {
        let mut jobs = self.jobs.lock().map_err(|_| internal())?;
        let Some(pos) = jobs.pending.iter().position(|f| f.job_id == job_id) else {
            drop(jobs);
            return self.get_delivery_result(job_id);
        };
        let pending = &jobs.pending[pos];
        if pending.request.capture.is_some()
            && pending
                .entries
                .iter()
                .any(|e| e.manual && !confirmed_paths.contains(&e.spec.path))
        {
            return Err(ApiError::new(
                "REVIEW_REQUIRED",
                "请逐项核对原生会话和附件后再交付",
            ));
        }
        let frozen = jobs.pending.remove(pos).ok_or_else(internal)?;
        let result = DeliveryResult {
            job_id: job_id.into(),
            status: DeliveryStatus::Running,
            done: 0,
            total: frozen.entries.len(),
            path: None,
            error: None,
        };
        let job = Arc::new(Job {
            cancelled: AtomicBool::new(false),
            result: Mutex::new(result.clone()),
        });
        jobs.active.insert(job_id.into(), job.clone());
        drop(jobs);
        // 在返回作业号前获得任务锁，防止紧随其后的删除抢先清理版本。
        let locked = lock_for_edit(&self.home, &frozen.request.task_id, frozen.request.revision);
        let manager = self.clone();
        let out_dir = out_dir.to_path_buf();
        let worker = job.clone();
        let spawn = std::thread::Builder::new()
            .name("delivery".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let (_guard, task) = locked?;
                    publish(&manager.home, &out_dir, &frozen, &task, &worker)
                }))
                .unwrap_or_else(|_| Err(internal()));
                manager.finish(&frozen, &worker, outcome);
            });
        if let Err(e) = spawn {
            let mut state = job.result.lock().map_err(|_| internal())?;
            state.status = DeliveryStatus::Failed;
            state.error = Some(io_error(e));
            return Ok(state.clone());
        }
        Ok(result)
    }

    pub fn cancel_delivery(&self, job_id: &str) -> bool {
        let Some(job) = self
            .jobs
            .lock()
            .ok()
            .and_then(|jobs| jobs.active.get(job_id).cloned())
        else {
            return false;
        };
        let Ok(result) = job.result.lock() else {
            return false;
        };
        if result.status != DeliveryStatus::Running || result.path.is_some() {
            return false;
        }
        job.cancelled.store(true, Ordering::Release);
        true
    }

    pub fn get_delivery_result(&self, job_id: &str) -> Result<DeliveryResult, ApiError> {
        let active = self
            .jobs
            .lock()
            .map_err(|_| internal())?
            .active
            .get(job_id)
            .cloned();
        if let Some(job) = active {
            return Ok(job.result.lock().map_err(|_| internal())?.clone());
        }
        let missing = || ApiError::new("DELIVERY_NOT_FOUND", "找不到交付作业，请重新预览");
        if !Uuid::try_parse(job_id).is_ok_and(|id| id.to_string() == job_id) {
            return Err(missing());
        }
        let path = history_path(&self.home, job_id);
        check_local_path(&path)?;
        #[derive(Deserialize)]
        struct History {
            result: DeliveryResult,
        }
        let file = File::open(path).map_err(|_| missing())?;
        let history: History = serde_json::from_reader(file).map_err(|_| missing())?;
        if history.result.job_id != job_id {
            return Err(missing());
        }
        Ok(history.result)
    }

    fn finish(&self, frozen: &Frozen, job: &Job, outcome: Result<(), ApiError>) {
        let mut result = job.result.lock().unwrap_or_else(|e| e.into_inner());
        result.status = match outcome {
            Ok(()) => DeliveryStatus::Succeeded,
            Err(_) if job.cancelled.load(Ordering::Acquire) => DeliveryStatus::Cancelled,
            Err(error) => {
                result.error = Some(error);
                DeliveryStatus::Failed
            }
        };
        if result.status == DeliveryStatus::Succeeded && result.error.is_some() {
            return;
        }
        if result.status != DeliveryStatus::Succeeded
            && record(&self.home, frozen, &result).is_err()
        {
            return; // 历史目录不可写时仍可查询进程内的失败或取消结果。
        }
        drop(result);
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.active.remove(&frozen.job_id);
        }
    }
}

fn history_path(home: &Path, id: &str) -> PathBuf {
    home.join("deliveries").join(format!("{id}.json"))
}

fn prepare_record(
    home: &Path,
    frozen: &Frozen,
    result: &DeliveryResult,
) -> Result<tempfile::NamedTempFile, ApiError> {
    #[derive(Serialize)]
    struct History<'a> {
        finished_at: String,
        preview: &'a Frozen,
        result: &'a DeliveryResult,
    }
    let directory = home.join("deliveries");
    check_local_path(&directory)?;
    fs::create_dir_all(&directory).map_err(io_error)?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(io_error)?;
    let history = History {
        finished_at: chrono::Utc::now().to_rfc3339(),
        preview: frozen,
        result,
    };
    serde_json::to_writer(&mut file, &history).map_err(|_| internal())?;
    file.as_file().sync_all().map_err(io_error)?;
    Ok(file)
}

fn record(home: &Path, frozen: &Frozen, result: &DeliveryResult) -> Result<(), ApiError> {
    prepare_record(home, frozen, result)?
        .persist_noclobber(history_path(home, &frozen.job_id))
        .map_err(|e| io_error(e.error))?;
    Ok(())
}

// Windows 的 std::fs::rename 允许覆盖已有文件。使用无覆盖的同卷移动。
#[cfg(windows)]
pub(crate) fn move_new(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileW(src: *const u16, dst: *const u16) -> i32;
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(src), wide(dst));
    // SAFETY: 两个缓冲区均由本次调用持有，且为 NUL 结尾的 UTF-16 路径。
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn move_new(src: &Path, dst: &Path) -> io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    renameat_with(CWD, src, CWD, dst, RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn move_new(src: &Path, dst: &Path) -> io::Result<()> {
    if dst.try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(src, dst)
}

fn target_path(home: &Path, out: &Path, request: &Request) -> Result<PathBuf, ApiError> {
    check_local_path(out)?;
    if !out.is_absolute() || !out.is_dir() {
        return Err(invalid("请选择本机已有目录"));
    }
    let canonical = fs::canonicalize(out).map_err(io_error)?;
    let root = fs::canonicalize(home).map_err(io_error)?;
    for managed in [
        root.join("tasks"),
        root.join("deliveries"),
        root.join("captures"),
        root.join("harbor"),
    ] {
        if canonical.starts_with(managed) {
            return Err(invalid("请选择任务数据目录以外的位置"));
        }
    }
    let name = &request.package_name;
    let target = match request.format {
        DeliveryFormat::Directory => out.join(name),
        DeliveryFormat::Zip => out.join(format!("{name}.zip")),
    };
    check_local_path(&target)?;
    if target.try_exists().map_err(io_error)? {
        return Err(io_error(io::ErrorKind::AlreadyExists.into()));
    }
    Ok(target)
}

fn publish(
    home: &Path,
    out: &Path,
    frozen: &Frozen,
    task: &Task,
    job: &Job,
) -> Result<(), ApiError> {
    let cancelled = || job.cancelled.load(Ordering::Acquire);
    let check_cancel = || {
        if cancelled() {
            Err(ApiError::new("CANCELLED", "已取消交付"))
        } else {
            Ok(())
        }
    };
    check_cancel()?;
    let target = target_path(home, out, &frozen.request)?;
    let plan = build_plan(home, task, &frozen.job_id, &frozen.request)?;
    if fingerprint(&plan.preview)? != frozen.fingerprint {
        return Err(stale());
    }
    check_cancel()?;
    let temp = tempfile::TempDir::with_prefix_in(".delivery-", out).map_err(io_error)?;
    let root = temp.path().join("contents");
    pack::stage_files(&root, &plan.specs, &plan.sources, &cancelled, |n| {
        if let Ok(mut result) = job.result.lock() {
            result.done = n;
        }
    })
    .map_err(io_error)?;
    let name = &frozen.request.package_name;
    let archive = temp.path().join("delivery.zip");
    let staged = match frozen.request.format {
        DeliveryFormat::Directory => &root,
        DeliveryFormat::Zip => {
            pack::write_zip(&root, name, &plan.specs, &archive, &cancelled).map_err(io_error)?;
            &archive
        }
    };
    check_cancel()?;
    if let Some((attempt, _)) = &frozen.request.capture {
        let run = capture::reviewed(home, task, attempt)?;
        let (original, _) = run.verify()?;
        let spec = plan.specs.first().ok_or_else(stale)?;
        let result = match frozen.request.format {
            DeliveryFormat::Directory => {
                pack::compare_native(&original, &root.join(&spec.path), spec, &cancelled)
            }
            DeliveryFormat::Zip => {
                pack::compare_native_zip(&original, &archive, name, spec, &cancelled)
            }
        };
        result.map_err(|_| crate::native_trace::blocked("交付副本与本次原生会话字节不一致"))?;
    } else {
        let report = inspect(home, task)?;
        if !report.confirmed
            || report.scope_id != frozen.scope_id
            || report.rules_version != plan.rules_version
        {
            return Err(stale());
        }
    }
    // 复扫的完整字节与暂存回读使用同一清单的摘要。
    rescan(home, name, &plan.specs, &plan.sources, &plan.rules_version)?;
    check_local_path(staged)?;
    match frozen.request.format {
        DeliveryFormat::Directory => pack::verify_directory(staged, &plan.specs, &cancelled),
        DeliveryFormat::Zip => pack::verify_zip(staged, name, &plan.specs, &cancelled),
    }
    .map_err(io_error)?;
    let mut success = job.result.lock().map_err(|_| internal())?.clone();
    success.path = Some(target.clone());
    success.status = DeliveryStatus::Succeeded;
    let record = prepare_record(home, frozen, &success)?;
    let _rules_guard = crate::rules::LEXICON_LOCK.read().map_err(|_| internal())?;
    let current_lexicon =
        load_active_lexicon(home).map_err(|e| ApiError::new("LEXICON_INVALID", e))?;
    if !plan
        .rules_version
        .ends_with(&current_lexicon.lexicon.hash())
    {
        return Err(stale());
    }
    // 取消和发布共享临界区。已受理的取消一定发生在移动之前。
    let mut result = job.result.lock().map_err(|_| internal())?;
    check_cancel()?;
    check_local_path(&target)?;
    move_new(staged, &target).map_err(io_error)?;
    result.path = Some(target);
    if record
        .persist_noclobber(history_path(home, &frozen.job_id))
        .is_err()
    {
        result.error = Some(ApiError::new(
            "HISTORY_IO",
            "交付已完成，本机历史写入失败，请保存交付路径",
        ));
    }
    Ok(())
}
