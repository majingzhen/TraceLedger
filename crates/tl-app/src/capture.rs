//! 单次采集的持久状态。任务锁串行化启动、重启核对、选择主原件、确认和发布。
use crate::{
    agent_launch::{self as agent, Exit, Process},
    material_review::digest,
    materials::{verify_version, version_path},
    model_settings::{ModelStore, Purpose},
    native_trace::{self as native, Candidate, Inventory, KeyCheck, NativeTrace},
    tasks::{check_local_path, lock_for_edit, lock_task},
    workspace_snapshot::{self as snapshot, CaptureDiff, Snapshot},
    ApiError, MaterialRole, Task,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use tl_model::Protocol;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CaptureRequest {
    pub task_id: String,
    pub revision: u64,
    pub attempt_id: String,
    pub agent_id: String,
    pub service_id: String,
    pub service_version: u64,
    pub model: String,
    pub credential_id: String,
    pub rerun_from: Option<String>,
    pub source_dir: Option<PathBuf>,
    pub source_digest: Option<String>,
}

#[derive(Serialize)]
pub struct CaptureSource {
    pub digest: String,
    pub files: Vec<String>,
    pub excluded: Vec<String>,
    pub git_status: Option<String>,
}

fn source_changed() -> ApiError {
    ApiError::new(
        "CAPTURE_SOURCE_CHANGED",
        "目录、工作树或材料已改变，请重新核对文件清单",
    )
}

fn source_scope(source: &Snapshot) -> Result<String, ApiError> {
    Ok(digest(&serde_json::to_vec(source).map_err(io_error)?))
}

fn check_source(home: &Path, source: &Path) -> Result<(), ApiError> {
    check_local_path(source)?;
    let path = fs::canonicalize(source).map_err(io_error)?;
    let managed = fs::canonicalize(home).map_err(io_error)?;
    if !source.is_absolute()
        || !source.is_dir()
        || path.starts_with(&managed)
        || managed.starts_with(&path)
        || source.join(agent::ANSWER).exists()
    {
        return Err(ApiError::new(
            "CAPTURE_INPUT_INVALID",
            "请选择独立的本机项目目录，并为 codex-answer.md 预留文件名",
        ));
    }
    Ok(())
}

pub fn preview_capture_source(
    home: &Path,
    task_id: &str,
    source_dir: &Path,
) -> Result<CaptureSource, ApiError> {
    let _guard = lock_task(home, task_id)?;
    check_source(home, source_dir)?;
    let source = snapshot::inspect_source(source_dir)?;
    Ok(CaptureSource {
        digest: source_scope(&source)?,
        files: source.files.into_keys().collect(),
        excluded: source.excluded,
        git_status: source.git_status,
    })
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureState {
    Preparing,
    Running,
    Collecting,
    Review,
    Ready,
    Failed,
    Cancelled,
    Blocked,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureAction {
    Collect,
    Confirm,
    Cancel,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureTemplate {
    pub include_input: bool,
    pub include_instruction: bool,
    pub include_output: bool,
    pub include_patch: bool,
    pub require_output: bool,
    pub require_patch: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaptureStatus {
    pub task_id: String,
    pub revision: u64,
    pub attempt_id: String,
    pub agent_id: String,
    pub version: String,
    pub model: String,
    pub destination: String,
    pub workspace: PathBuf,
    pub source_dir: Option<PathBuf>,
    pub git_status: Option<String>,
    pub status: CaptureState,
    pub error: Option<ApiError>,
    pub candidates: Vec<Candidate>,
    pub trace: Option<NativeTrace>,
    pub diff: Option<CaptureDiff>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Attempt {
    pub status: CaptureStatus,
    request: CaptureRequest,
    pub instruction: String,
    pub baseline: Snapshot,
    pub source: Inventory,
    process: Option<Process>,
    start: DateTime<Utc>,
    ended: Option<DateTime<Utc>>,
    key: KeyCheck,
    reviewed_scope: Option<String>,
}

fn io_error<E>(_: E) -> ApiError {
    ApiError::new(
        "CAPTURE_IO",
        "采集记录不完整或无法写入，请核对本机目录与可用空间",
    )
}
fn invalid() -> ApiError {
    ApiError::new(
        "CAPTURE_INVALID",
        "请核对本次任务、客户端、正式需求与采集状态",
    )
}
fn active() -> ApiError {
    ApiError::new("CAPTURE_ACTIVE", "已有运行正在进行，请先完成或取消本次采集")
}
fn valid_id(id: &str) -> bool {
    Uuid::try_parse(id).is_ok_and(|u| u.to_string() == id)
}
fn root(home: &Path, task_id: &str) -> PathBuf {
    home.join("captures").join(task_id)
}

fn persist(path: &Path, bytes: &[u8]) -> Result<(), ApiError> {
    check_local_path(path)?;
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(invalid)?).map_err(io_error)?;
    temp.write_all(bytes).map_err(io_error)?;
    temp.as_file().sync_all().map_err(io_error)?;
    temp.persist(path).map_err(io_error)?;
    Ok(())
}

fn latest(home: &Path, task_id: &str) -> Result<Option<Attempt>, ApiError> {
    if !valid_id(task_id) {
        return Err(invalid());
    }
    let base = root(home, task_id);
    let current = base.join("current");
    check_local_path(&current)?;
    let id = match fs::read_to_string(current) {
        Ok(id) if valid_id(&id) => id,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(invalid()),
    };
    let dir = base.join(&id);
    let path = dir.join("state.json");
    check_local_path(&path)?;
    let attempt: Attempt =
        serde_json::from_slice(&fs::read(path).map_err(io_error)?).map_err(io_error)?;
    let status = &attempt.status;
    if status.attempt_id != id
        || status.task_id != task_id
        || status.workspace != dir.join("work")
        || status.agent_id != "codex"
        || status.version != agent::CODEX_VERSION
        || status.model != attempt.request.model
    {
        return Err(invalid());
    }
    Ok(Some(attempt))
}

impl Attempt {
    fn scope(&self) -> Result<String, ApiError> {
        let trace = self.status.trace.as_ref().ok_or_else(invalid)?;
        let bytes = serde_json::to_vec(&(
            &self.request,
            &self.instruction,
            &self.status.destination,
            &self.baseline,
            &self.status.diff,
            &self.source,
            &trace.sha256,
            &trace.name,
            &trace.model,
            &trace.size,
        ))
        .map_err(io_error)?;
        Ok(digest(&bytes))
    }
    pub(crate) fn dir(&self) -> &Path {
        self.status.workspace.parent().expect("workspace 已核对")
    }
    fn save(&self) -> Result<(), ApiError> {
        let mut record = serde_json::to_value(self).map_err(io_error)?;
        // 复核页只读回归档；状态文件不复制会话全文。
        if let Some(trace) = record["status"]["trace"].as_object_mut() {
            trace.remove("content");
        }
        persist(
            &self.dir().join("state.json"),
            &serde_json::to_vec(&record).map_err(io_error)?,
        )
    }
    fn active(&self) -> bool {
        matches!(
            self.status.status,
            CaptureState::Preparing | CaptureState::Running | CaptureState::Collecting
        )
    }
    fn stop(&mut self, state: CaptureState, error: Option<ApiError>) {
        self.status.status = state;
        self.status.error = error;
        self.status.trace = None;
        self.status.candidates.clear();
        self.status.diff = None;
        self.reviewed_scope = None;
    }
    fn check_config(&self) -> Result<(), ApiError> {
        let file = self.dir().join("cli/config.toml");
        check_local_path(&file)?;
        if fs::read_to_string(file).map_err(io_error)?
            != agent::configuration(&self.status.destination)?
        {
            return Err(native::blocked("运行配置发生变化"));
        }
        Ok(())
    }
    pub(crate) fn verify(&self) -> Result<(PathBuf, PathBuf), ApiError> {
        self.check_config()?;
        let trace = self.status.trace.as_ref().ok_or_else(invalid)?;
        let diff = self.status.diff.as_ref().ok_or_else(invalid)?;
        if self.reviewed_scope.as_ref() != Some(&self.scope()?) {
            return Err(native::blocked("复核的采集范围或补丁已改变"));
        }
        let paths = native::verify(self.dir(), &self.source, trace)?;
        let content = fs::read_to_string(&paths.1).map_err(io_error)?;
        native::validate(
            self.dir().ancestors().nth(3).ok_or_else(invalid)?,
            &content,
            &trace.session_id,
            &native::Expected {
                workspace: &self.status.workspace,
                model: &self.status.model,
                instruction: &self.instruction,
                start: self.start,
                end: self.ended.ok_or_else(invalid)?,
                key: &self.key,
            },
        )?;
        snapshot::verify_work(
            &self.status.workspace,
            &self.dir().join("before"),
            &self.baseline,
            diff,
        )?;
        Ok(paths)
    }
    fn refresh(&mut self, selection: Option<&str>) -> Result<(), ApiError> {
        let dir = self.dir().to_owned();
        match self.status.status {
            CaptureState::Preparing => self.stop(CaptureState::Failed, Some(agent::launch_error())),
            CaptureState::Running => {
                let process = self.process.as_ref().ok_or_else(invalid)?;
                match agent::examine(&dir, process, false)? {
                    Exit::Running => return Ok(()),
                    Exit::Failed => self.stop(CaptureState::Failed, Some(agent::launch_error())),
                    Exit::Detached | Exit::Success => {
                        self.ended = Some(Utc::now());
                        self.source.session_id = native::thread_id(&dir)?;
                        self.status.status = CaptureState::Collecting;
                    }
                }
            }
            CaptureState::Collecting => {
                self.check_config()?;
                if self
                    .source
                    .collect(&dir, selection, &mut self.status.candidates)?
                {
                    let expected = native::Expected {
                        workspace: &self.status.workspace,
                        model: &self.status.model,
                        instruction: &self.instruction,
                        start: self.start,
                        end: self.ended.ok_or_else(invalid)?,
                        key: &self.key,
                    };
                    let trace = native::archive(&dir, &self.source, &expected)?;
                    let mut diff = snapshot::compare(
                        &self.status.workspace,
                        &dir.join("before"),
                        &self.baseline,
                    )?;
                    let home = dir.ancestors().nth(3).ok_or_else(invalid)?;
                    snapshot::review(home, &self.status.workspace, &mut diff, &self.key)?;
                    self.status.trace = Some(trace);
                    self.status.diff = Some(diff);
                    self.reviewed_scope = Some(self.scope()?);
                    self.status.status = CaptureState::Review;
                }
            }
            CaptureState::Review | CaptureState::Ready => {
                let (_, archive) = self.verify()?;
                let trace = self.status.trace.as_mut().ok_or_else(invalid)?;
                trace.content = fs::read_to_string(archive).map_err(io_error)?;
                if digest(trace.content.as_bytes()) != trace.sha256 {
                    return Err(native::blocked("归档已变化"));
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.save()
    }
    fn update(&mut self, choice: Option<&str>) -> Result<(), ApiError> {
        if let Err(error) = self.refresh(choice) {
            // 无法确认进程身份时保留 running，防止覆盖仍在运行的尝试。
            if self.status.status == CaptureState::Running && self.ended.is_none() {
                return Err(error);
            }
            self.stop(CaptureState::Blocked, Some(error));
            self.save()?;
        }
        Ok(())
    }
}

/// 调用方须已持有任务锁。
pub fn check_delete(home: &Path, task_id: &str) -> Result<(), ApiError> {
    if latest(home, task_id)?.is_some_and(|run| run.active()) {
        return Err(active());
    }
    Ok(())
}

fn prepare_inputs(home: &Path, task: &Task, work: &Path) -> Result<(), ApiError> {
    fs::create_dir(work).map_err(io_error)?;
    for input in task.uses.iter().filter(|u| u.role == MaterialRole::Input) {
        if snapshot::excluded(&input.file_name)
            || input.file_name.eq_ignore_ascii_case(agent::ANSWER)
        {
            return Err(ApiError::new(
                "CAPTURE_INPUT_INVALID",
                "请移除密钥、历史 JSONL、客户端配置并为 codex-answer.md 预留文件名",
            ));
        }
        let version = task
            .versions
            .iter()
            .find(|v| v.version_id == input.version_id)
            .ok_or_else(invalid)?;
        verify_version(home, &task.task_id, version)?;
        let path = work.join(&input.file_name);
        let mut file = fs::File::create_new(&path)
            .map_err(|_| ApiError::new("CAPTURE_INPUT_INVALID", "请核对输入材料并处理重名文件"))?;
        let mut src =
            fs::File::open(version_path(home, &task.task_id, version)).map_err(io_error)?;
        std::io::copy(&mut src, &mut file).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        if digest(&fs::read(path).map_err(io_error)?) != version.sha256 {
            return Err(invalid());
        }
    }
    Ok(())
}

pub fn start_capture(
    home: &Path,
    models: &ModelStore,
    request: CaptureRequest,
) -> Result<CaptureStatus, ApiError> {
    start_capture_with(home, models, request, agent::codex)
}

/// 测试可注入独立进程，桌面 IPC 仅开放固定的已验证启动器。
pub fn start_capture_with(
    home: &Path,
    models: &ModelStore,
    request: CaptureRequest,
    factory: impl FnOnce(&[String]) -> Result<Command, ApiError>,
) -> Result<CaptureStatus, ApiError> {
    let (_guard, task) = lock_for_edit(home, &request.task_id, request.revision)?;
    if request.agent_id != "codex"
        || !valid_id(&request.attempt_id)
        || task.instruction.trim().is_empty()
    {
        return Err(invalid());
    }
    let mut last = latest(home, &request.task_id)?;
    if let Some(previous) = last.as_mut() {
        if previous.status.attempt_id == request.attempt_id {
            if previous.request != request {
                return Err(invalid());
            }
            previous.update(None)?;
            return Ok(previous.status.clone());
        }
        if previous.active() {
            return Err(active());
        }
        if previous.status.revision == request.revision
            && request.rerun_from.as_ref() != Some(&previous.status.attempt_id)
        {
            return Err(invalid());
        }
        if request
            .rerun_from
            .as_ref()
            .is_some_and(|id| id != &previous.status.attempt_id)
        {
            return Err(invalid());
        }
    } else if request.rerun_from.is_some() {
        return Err(invalid());
    }
    let base = root(home, &task.task_id);
    let dir = base.join(&request.attempt_id);
    check_local_path(&dir)?;
    let work = dir.join("work");
    if request.source_dir.is_some() != request.source_digest.is_some() {
        return Err(invalid());
    }
    if let Some(source) = &request.source_dir {
        check_source(home, source)?;
    }
    let review = crate::material_review::inspect(home, &task)?;
    let input_edited = review
        .documents
        .iter()
        .filter(|d| d.original != d.text)
        .any(|d| {
            if d.key == "instruction" {
                return true;
            }
            let version = d.key.split(':').next().unwrap_or_default();
            request.source_dir.is_none()
                && task.uses.iter().any(|u| {
                    u.role == MaterialRole::Input
                        && (version == u.version_id || d.key == crate::material_review::name_key(u))
                })
        });
    if input_edited {
        return Err(ApiError::new(
            "CAPTURE_INPUT_INVALID",
            "任务包含手工替换，请把处理后的需求和材料另存为实际输入再启动采集",
        ));
    }
    models.with_settings(|settings, resolve| {
        let service = settings.authorize(
            &request.service_id,
            request.service_version,
            &request.model,
            Some(&request.credential_id),
            Purpose::Capture,
            task.model_policy,
        )?;
        if service.protocol != Protocol::Openai {
            return Err(agent::unavailable(
                "Codex 需要支持 Responses API 的 OpenAI 兼容服务",
            ));
        }
        let url = service
            .destination
            .strip_suffix("/chat/completions")
            .ok_or_else(invalid)?;
        let destination = format!("{url}/responses");
        let key = resolve(service, &request.credential_id)?;
        if task.instruction.contains(key.as_str())
            || destination.contains(key.as_str())
            || request.model.contains(key.as_str())
        {
            return Err(invalid());
        }
        fs::create_dir_all(&base).map_err(io_error)?;
        let staging = tempfile::tempdir_in(&base).map_err(io_error)?;
        let before = staging.path().join("before");
        let copy = staging.path().join("work");
        let mut source_dir = request.source_dir.clone();
        let baseline = if let Some(source) = &source_dir {
            let baseline = snapshot::freeze(source, &before)?;
            if Some(source_scope(&baseline)?) != request.source_digest {
                return Err(source_changed());
            }
            snapshot::freeze(&before, &copy)?;
            baseline
        } else if let Some(previous) = last.as_ref().filter(|_| request.rerun_from.is_some()) {
            let original = previous.dir().join("before");
            snapshot::verify_base(&original, &previous.baseline)?;
            snapshot::freeze(&original, &before)?;
            snapshot::verify_base(&before, &previous.baseline)?;
            snapshot::freeze(&before, &copy)?;
            source_dir = previous.status.source_dir.clone();
            previous.baseline.clone()
        } else {
            prepare_inputs(home, &task, &copy)?;
            snapshot::freeze(&copy, &before)?
        };
        snapshot::verify_base(&copy, &baseline)?;
        for path in baseline.files.keys() {
            let bytes = fs::read(copy.join(path)).map_err(io_error)?;
            if path.contains(key.as_str()) || bytes.windows(key.len()).any(|s| s == key.as_bytes())
            {
                return Err(native::blocked("输入材料含有执行凭据"));
            }
        }
        crate::delivery::move_new(staging.path(), &dir).map_err(io_error)?;
        let cli = dir.join("cli");
        fs::create_dir(&cli).map_err(io_error)?;
        persist(
            &cli.join("config.toml"),
            agent::configuration(&destination)?.as_bytes(),
        )?;
        let status = CaptureStatus {
            task_id: task.task_id,
            revision: task.revision,
            attempt_id: request.attempt_id.clone(),
            agent_id: request.agent_id.clone(),
            version: agent::CODEX_VERSION.into(),
            model: request.model.clone(),
            destination,
            workspace: work,
            source_dir,
            git_status: baseline.git_status.clone(),
            status: CaptureState::Preparing,
            error: None,
            candidates: Vec::new(),
            trace: None,
            diff: None,
        };
        let mut run = Attempt {
            key: KeyCheck::new(&request.attempt_id, key.as_str()),
            request,
            status,
            instruction: task.instruction.clone(),
            baseline,
            source: Inventory::before(&dir)?,
            process: None,
            start: Utc::now(),
            ended: None,
            reviewed_scope: None,
        };
        run.save()?;
        persist(&base.join("current"), run.status.attempt_id.as_bytes())?;
        let result = agent::launch(
            &dir,
            &service.model,
            key.as_str(),
            &task.instruction,
            factory,
            |process| {
                run.process = Some(process);
                run.status.status = CaptureState::Running;
                run.save()
            },
        );
        if let Err(error) = result {
            run.stop(CaptureState::Failed, Some(error));
            run.save()?;
        }
        Ok(run.status)
    })
}

pub fn get_capture_status(home: &Path, task_id: &str) -> Result<Option<CaptureStatus>, ApiError> {
    let _guard = lock_task(home, task_id)?;
    let Some(mut run) = latest(home, task_id)? else {
        return Ok(None);
    };
    run.update(None)?;
    Ok(Some(run.status))
}

pub fn finish_capture(
    home: &Path,
    task_id: &str,
    attempt_id: &str,
    action: CaptureAction,
    candidate_id: Option<String>,
) -> Result<CaptureStatus, ApiError> {
    let _guard = lock_task(home, task_id)?;
    let mut run = latest(home, task_id)?
        .filter(|run| run.status.attempt_id == attempt_id)
        .ok_or_else(invalid)?;
    match action {
        CaptureAction::Cancel if run.active() || run.status.status == CaptureState::Review => {
            if run.status.status == CaptureState::Running {
                agent::examine(run.dir(), run.process.as_ref().ok_or_else(invalid)?, true)?;
            }
            run.stop(CaptureState::Cancelled, None);
        }
        CaptureAction::Collect if run.status.status == CaptureState::Collecting => {
            if !run
                .status
                .candidates
                .iter()
                .any(|c| Some(&c.candidate_id) == candidate_id.as_ref())
            {
                return Err(invalid());
            }
            run.update(candidate_id.as_deref())?;
        }
        CaptureAction::Confirm
            if matches!(
                run.status.status,
                CaptureState::Review | CaptureState::Ready
            ) =>
        {
            run.update(None)?;
            if run.status.status == CaptureState::Review {
                run.status.status = CaptureState::Ready;
            }
        }
        _ => return Err(invalid()),
    }
    run.save()?;
    Ok(run.status)
}

pub(crate) fn reviewed(home: &Path, task: &Task, attempt_id: &str) -> Result<Attempt, ApiError> {
    let run = latest(home, &task.task_id)?
        .filter(|run| {
            run.status.attempt_id == attempt_id
                && run.status.status == CaptureState::Ready
                && run.status.revision == task.revision
                && run.instruction == task.instruction
        })
        .ok_or_else(|| native::blocked("请先核对本轮完整原件及文件清单"))?;
    Ok(run)
}
