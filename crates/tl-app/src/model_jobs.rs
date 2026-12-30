//! 两次确认之间只保留内存票据。发送器只能取走票据里的固定字节。
pub use crate::model_scope::{ModelScope, ModelSelection, SelectedSegment};
use crate::{
    credentials::Secret,
    model_scope::{checked_segments, scope},
    model_settings::{denied, stale, ModelService, ModelSettings, ModelStore, Purpose},
    task_analysis::{self, Candidate, Draft},
    tasks, ApiError, Task,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tl_model::{
    consent::{Consent, ConsentError, Frozen, Ticket},
    Protocol, SendError, Sender,
};

#[derive(Debug, Serialize)]
pub struct ModelPreview {
    pub preview_id: String,
    pub expires_at: u64,
    pub destination: String,
    pub model: String,
    pub credential_alias: Option<String>,
    pub requests: Vec<String>,
    pub local_checks: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Stale,
}
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ModelSuggestion {
    pub segment_id: String,
    pub original: String,
    pub replacement: String,
    pub reason: String,
}
#[derive(Debug, Serialize, Clone)]
pub struct ModelResult {
    pub job_id: String,
    pub status: JobStatus,
    pub sent: usize,
    pub unknown: usize,
    pub total: usize,
    pub error: Option<ApiError>,
    pub suggestions: Vec<ModelSuggestion>,
    pub candidates: Vec<Candidate>,
    pub drafts: Vec<Draft>,
}
impl ModelResult {
    fn new(id: &str, total: usize) -> Self {
        Self {
            job_id: id.into(),
            status: JobStatus::Running,
            sent: 0,
            unknown: 0,
            total,
            error: None,
            suggestions: vec![],
            candidates: vec![],
            drafts: vec![],
        }
    }
    fn discard(&mut self, status: JobStatus, error: Option<ApiError>) {
        self.status = status;
        self.error = error;
        self.suggestions.clear();
        self.candidates.clear();
        self.drafts.clear();
    }
}
fn invalid() -> ApiError {
    ApiError::new("PREVIEW_INVALID", "预览已过期、撤销或使用，请重新确认范围")
}
pub(crate) fn invalid_response() -> ApiError {
    ApiError::new(
        "MODEL_RESPONSE_INVALID",
        "模型未返回可核对的选区建议，请继续手工处理",
    )
}
fn internal() -> ApiError {
    ApiError::new("MODEL_JOB_FAILED", "本机作业无法继续，请重新预览或手工处理")
}
fn send_error(error: SendError) -> ApiError {
    match error {
        SendError::Unknown => ApiError::new(
            "MODEL_RESULT_UNKNOWN",
            "请求超时或连接中断，无法确认模型是否收到。再次发送需要重新预览",
        ),
        SendError::Rejected => {
            ApiError::new("MODEL_REJECTED", "服务拒绝请求，请检查接收方、模型和凭据")
        }
        SendError::InvalidResponse => invalid_response(),
        SendError::Unavailable => ApiError::new(
            "MODEL_UNAVAILABLE",
            "无法连接模型，请检查服务或继续手工处理",
        ),
        SendError::LocalUnverified => ApiError::new(
            "LOCAL_UNVERIFIED",
            "无法确认本机推理，请核对回环地址、云功能和已下载的模型",
        ),
    }
}

struct Binding {
    batches: Vec<std::ops::Range<usize>>,
    manual_fields: Vec<String>,
    revision: u64,
    settings_revision: u64,
    service: ModelService,
    local: bool,
    selection: ModelSelection,
}
struct Job {
    ticket: Ticket<Binding>,
    cancel: AtomicBool,
    result: Mutex<ModelResult>,
    started: Instant,
}
#[derive(Clone)]
pub struct ModelJobs {
    home: PathBuf,
    store: ModelStore,
    sender: Arc<dyn Sender>,
    previews: Arc<Consent<Binding>>,
    jobs: Arc<Mutex<HashMap<String, Arc<Job>>>>,
}

fn authorize<'a>(
    settings: &'a ModelSettings,
    task: &Task,
    s: &ModelSelection,
) -> Result<&'a ModelService, ApiError> {
    settings.authorize(
        &s.service_id,
        s.service_version,
        &s.model,
        s.credential_id.as_deref(),
        s.purpose,
        task.model_policy,
    )
}

impl ModelJobs {
    pub fn new(home: &Path, store: ModelStore) -> Self {
        Self::with_sender(
            home,
            store,
            Arc::new(tl_model::transport::HttpSender::default()),
        )
    }
    pub fn verify_local_model(&self, id: &str, version: u64) -> Result<ModelSettings, ApiError> {
        let settings = self.store.list_model_services()?;
        let service = settings.service(id, version)?;
        if service.protocol != Protocol::Ollama || service.purposes.contains(&Purpose::Capture) {
            return Err(denied());
        }
        tl_model::ollama::local_checks(&service.destination).map_err(send_error)?;
        let verification = self
            .sender
            .verify_local(&service.destination, &service.model);
        let updated = self
            .store
            .record_verification(service, verification.is_ok())?;
        verification.map_err(send_error)?;
        Ok(updated)
    }
    pub fn with_sender(home: &Path, store: ModelStore, sender: Arc<dyn Sender>) -> Self {
        Self {
            home: home.into(),
            store,
            sender,
            previews: Arc::default(),
            jobs: Arc::default(),
        }
    }
    pub fn get_model_scope(
        &self,
        id: &str,
        revision: u64,
        purpose: Purpose,
        pasted: &[String],
    ) -> Result<ModelScope, ApiError> {
        let (_guard, task) = tasks::lock_for_edit(&self.home, id, revision)?;
        let _rules = crate::rules::LEXICON_LOCK.read().map_err(|_| internal())?;
        scope(&self.home, &task, purpose, pasted)
    }
    pub fn prepare_model_review(
        &self,
        id: &str,
        revision: u64,
        mut selection: ModelSelection,
    ) -> Result<ModelPreview, ApiError> {
        self.store.with_settings(|settings, _| {
            let (_guard, task) = tasks::lock_for_edit(&self.home, id, revision)?;
            let _rules = crate::rules::LEXICON_LOCK.read().map_err(|_| internal())?;
            let service = authorize(settings, &task, &selection)?;
            let prompt = task_analysis::prompt(selection.purpose, &task.manual_fields)?;
            let roles = checked_segments(&self.home, &task, &mut selection)?;
            let batches = task_analysis::batches(&selection);
            let mut requests = Vec::with_capacity(batches.len());
            for batch in &batches {
                let segments = &selection.segments[batch.clone()];
                let body = if selection.purpose == Purpose::Redact {
                    let segment = &segments[0];
                    tl_model::chat_body(&service.model, &prompt, &segment.segment_id, &segment.text)
                } else {
                    let inputs: Vec<_> = segments
                        .iter()
                        .zip(&roles[batch.clone()])
                        .map(|(segment, role)| {
                            serde_json::json!({
                                "segment_id": segment.segment_id,
                                "role": role,
                                "text": segment.text,
                            })
                        })
                        .collect();
                    tl_model::chat_message(
                        &service.model,
                        &prompt,
                        serde_json::json!({"segments": inputs}),
                    )
                };
                requests.push(body);
            }
            let destination = service.destination.clone();
            let credential_alias = settings
                .credentials
                .iter()
                .find(|c| Some(&c.credential_id) == selection.credential_id.as_ref())
                .map(|c| c.alias.clone());
            let local =
                settings.policy.min(task.model_policy) == crate::model_settings::ModelPolicy::Local;
            let local_checks = if local {
                let urls = tl_model::ollama::local_checks(&destination).map_err(send_error)?;
                requests.iter().flat_map(|_| urls.clone()).collect()
            } else {
                vec![]
            };
            let purpose = selection.purpose;
            let binding = Binding {
                batches,
                manual_fields: task.manual_fields,
                revision,
                settings_revision: settings.revision,
                service: service.clone(),
                local,
                selection,
            };
            let frozen = Frozen {
                destination: destination.clone(),
                requests: requests.clone(),
            };
            let preview = self
                .previews
                .prepare(id, &format!("{purpose:?}"), binding, frozen);
            Ok(ModelPreview {
                preview_id: preview.id,
                expires_at: preview.expires_at,
                destination,
                model: service.model.clone(),
                credential_alias,
                requests,
                local_checks,
            })
        })
    }
    // 配置、任务和规则按固定顺序加锁，直到复核和作业登记完成。网络 I/O 始终在锁外。
    fn validated<T>(
        &self,
        ticket: &Ticket<Binding>,
        read_key: bool,
        run: impl FnOnce(Task, Option<Secret>) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let binding = &ticket.binding;
        let selection = &binding.selection;
        self.store.with_settings(|settings, resolve| {
            let _guard = tasks::lock_task(&self.home, &ticket.task_id).map_err(|_| stale())?;
            let task = tasks::load_unlocked(&self.home, &ticket.task_id).map_err(|_| stale())?;
            let _rules = crate::rules::LEXICON_LOCK.read().map_err(|_| internal())?;
            // 五分钟核验标记只约束首次确认。已授权的本机作业在每次 POST 前实时核验。
            let mut current = settings.clone();
            if !read_key && binding.local {
                if let Some(endpoint) = current
                    .services
                    .iter_mut()
                    .find(|s| s.service_id == selection.service_id)
                {
                    endpoint.local_verified = true;
                }
            }
            let service = authorize(&current, &task, selection)?;
            tasks::check_revision(&task, binding.revision).map_err(|_| stale())?;
            let mut frozen_service = binding.service.clone();
            frozen_service.local_verified = service.local_verified;
            if settings.revision != binding.settings_revision
                || service != &frozen_service
                || service.destination != ticket.frozen.destination
            {
                return Err(stale());
            }
            if scope(&self.home, &task, selection.purpose, &selection.pasted)
                .map_err(|_| stale())?
                .scope_id
                != selection.scope_id
            {
                return Err(stale());
            }
            let key = if read_key {
                selection
                    .credential_id
                    .as_deref()
                    .map(|id| resolve(service, id))
                    .transpose()?
            } else {
                None
            };
            if key.as_ref().is_some_and(|k| {
                ticket
                    .frozen
                    .requests
                    .iter()
                    .any(|body| body.contains(k.as_str()))
            }) {
                return Err(denied());
            }
            run(task, key)
        })
    }
    pub fn confirm_model_send(&self, id: &str) -> Result<ModelResult, ApiError> {
        let mut jobs = self.jobs.lock().map_err(|_| internal())?;
        jobs.retain(|_, job| {
            job.started.elapsed() < Duration::from_secs(1800)
                || job
                    .result
                    .lock()
                    .is_ok_and(|r| r.status == JobStatus::Running)
        });
        let ticket = self.previews.take(id).map_err(|e| match e {
            ConsentError::Invalid => invalid(),
            ConsentError::Stale => stale(),
        })?;
        let result = ModelResult::new(id, ticket.frozen.requests.len());
        let job = Arc::new(Job {
            ticket,
            cancel: AtomicBool::new(false),
            result: Mutex::new(result.clone()),
            started: Instant::now(),
        });
        let key = self.validated(&job.ticket, true, |_, key| {
            if !self.previews.is_current(&job.ticket) {
                return Err(invalid());
            }
            self.audit(&job.ticket, &result)?;
            jobs.insert(id.into(), job.clone());
            Ok(key)
        })?;
        drop(jobs);
        let manager = self.clone();
        if std::thread::Builder::new()
            .name("model-review".into())
            .spawn(move || manager.run(job, key))
            .is_err()
        {
            let job = self.job(id)?;
            self.finish(&job, JobStatus::Failed, Some(internal()));
            return Err(internal());
        }
        Ok(result)
    }
    fn job(&self, id: &str) -> Result<Arc<Job>, ApiError> {
        self.jobs
            .lock()
            .map_err(|_| internal())?
            .get(id)
            .cloned()
            .ok_or_else(invalid)
    }
    pub fn cancel_model_review(&self, id: &str) -> bool {
        if self.previews.cancel(id) {
            return true;
        }
        let Ok(job) = self.job(id) else { return false };
        let Ok(result) = job.result.lock() else {
            return false;
        };
        result.status == JobStatus::Running && !job.cancel.swap(true, Ordering::SeqCst)
    }
    pub fn get_model_result(&self, id: &str) -> Result<ModelResult, ApiError> {
        let job = self.job(id)?;
        let mut result = job.result.lock().map_err(|_| internal())?.clone();
        if result.status == JobStatus::Running {
            result.suggestions.clear();
            result.candidates.clear();
            result.drafts.clear();
        } else if result.status == JobStatus::Succeeded
            && (job.started.elapsed() >= Duration::from_secs(1800)
                || self.validated(&job.ticket, false, |_, _| Ok(())).is_err())
        {
            result.discard(JobStatus::Stale, Some(stale()));
        }
        Ok(result)
    }
    fn audit(&self, ticket: &Ticket<Binding>, result: &ModelResult) -> Result<(), ApiError> {
        let b = &ticket.binding;
        let path = self.home.join("model-audit.jsonl");
        tasks::check_local_path(&path)?;
        let mut file = OpenOptions::new()
            .read(true)
            .create(true)
            .append(true)
            .open(path)
            .map_err(|_| internal())?;
        let mut line = serde_json::json!({
            "task_id":ticket.task_id,"revision":b.revision,"time":chrono::Utc::now(),
            "purpose":b.selection.purpose,"service_id":b.service.service_id,
            "version":b.service.version,"model":b.service.model,
            "total":result.total,"sent":result.sent,"unknown":result.unknown,
            "range_confirmed":true,"send_confirmed":true,"status":result.status,
            "code":result.error.as_ref().map(|e|&e.code)
        })
        .to_string();
        line.push('\n');
        file.lock()
            .and_then(|_| file.write_all(line.as_bytes()))
            .map_err(|_| internal())
    }
    fn finish(&self, job: &Job, status: JobStatus, error: Option<ApiError>) {
        let mut result = job.result.lock().unwrap();
        if job.cancel.load(Ordering::SeqCst) {
            result.discard(JobStatus::Cancelled, None)
        } else if status == JobStatus::Succeeded {
            result.status = status
        } else {
            result.discard(status, error)
        }
        if let Err(error) = self.audit(&job.ticket, &result) {
            result.discard(JobStatus::Failed, Some(error))
        }
    }
    fn run(&self, job: Arc<Job>, key: Option<Secret>) {
        let ticket = &job.ticket;
        let service = &ticket.binding.service;
        let secret = key.as_ref().map(|k| k.as_str());
        for (index, body) in ticket.frozen.requests.iter().enumerate() {
            if job.cancel.load(Ordering::SeqCst) {
                break;
            }
            if ticket.binding.local {
                if service.protocol != Protocol::Ollama
                    || self
                        .sender
                        .verify_local(&ticket.frozen.destination, &service.model)
                        .is_err()
                {
                    let _ = self.store.record_verification(service, false);
                    self.finish(
                        &job,
                        JobStatus::Failed,
                        Some(send_error(SendError::LocalUnverified)),
                    );
                    return;
                }
            }
            if let Err(error) = self.validated(ticket, false, |_, _| Ok(())) {
                self.finish(&job, JobStatus::Stale, Some(error));
                return;
            }
            if job.cancel.load(Ordering::SeqCst) {
                break;
            }
            let response =
                self.sender
                    .send(service.protocol, &ticket.frozen.destination, body, secret);
            let mut result = job.result.lock().unwrap();
            match response {
                Err(SendError::Unknown) => result.unknown += 1,
                Err(SendError::Unavailable | SendError::LocalUnverified) => {}
                _ => result.sent += 1,
            }
            let accepted = response.map_err(send_error).and_then(|answer| {
                if secret.is_some_and(|s| answer.contains(s)) {
                    return Err(invalid_response());
                }
                let selection = &ticket.binding.selection;
                let segments = &selection.segments[ticket.binding.batches[index].clone()];
                if selection.purpose == Purpose::Redact {
                    parse_answer(&segments[0], &answer, &mut result)
                } else {
                    task_analysis::collect(
                        selection.purpose,
                        &service.model,
                        &ticket.binding.manual_fields,
                        segments,
                        &answer,
                        &mut result,
                    )
                }
            });
            drop(result);
            if let Err(error) = accepted {
                self.finish(&job, JobStatus::Failed, Some(error));
                return;
            }
        }
        if self.validated(ticket, false, |_, _| Ok(())).is_err() {
            self.finish(&job, JobStatus::Stale, Some(stale()))
        } else {
            self.finish(&job, JobStatus::Succeeded, None)
        }
    }

    pub fn accept_model_suggestion(
        &self,
        id: &str,
        revision: u64,
        job_id: &str,
        indices: &[usize],
    ) -> Result<Task, ApiError> {
        let job = self.job(job_id)?;
        let ticket = &job.ticket;
        if ticket.task_id != id || job.started.elapsed() >= Duration::from_secs(1800) {
            return Err(invalid());
        }
        if ticket.binding.revision != revision {
            return Err(stale());
        }
        let result = job.result.lock().map_err(|_| internal())?.clone();
        if result.status != JobStatus::Succeeded
            || ticket.binding.selection.purpose == Purpose::Redact
        {
            return Err(invalid());
        }
        self.validated(ticket, false, |task, _| {
            let selection = &ticket.binding.selection;
            let current = scope(&self.home, &task, selection.purpose, &selection.pasted)?;
            if current.scope_id != selection.scope_id {
                return Err(stale());
            }
            task_analysis::stage(
                &self.home,
                task,
                current,
                &result,
                &ticket.binding.service.model,
                indices,
            )
        })
    }
}

fn parse_answer(
    segment: &SelectedSegment,
    answer: &str,
    result: &mut ModelResult,
) -> Result<(), ApiError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Answer {
        suggestions: Vec<ModelSuggestion>,
    }
    let parsed: Answer = serde_json::from_str(answer).map_err(|_| invalid_response())?;
    for item in parsed.suggestions {
        if item.segment_id != segment.segment_id
            || item.original.trim().is_empty()
            || !segment.text.contains(&item.original)
            || item.replacement == item.original
            || item
                .replacement
                .trim_start()
                .starts_with(['=', '+', '-', '@'])
            || item.replacement.chars().any(char::is_control)
        {
            return Err(invalid_response());
        }
        result.suggestions.push(item);
    }
    Ok(())
}
