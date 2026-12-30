// IPC 命令薄壳：只做参数反序列化 → 调 tl-app 服务 → 错误转 ApiError；不承载业务逻辑。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tl_app::dto::*;
use tl_app::{
    AdapterRegistry, AppSettings, ExportManager, HistoryEntry, IndexQuery, ScanProgress,
    SettingsStore,
};

pub struct ActiveScan {
    job_id: String,
    cancel: Arc<AtomicBool>,
}

pub struct AppState {
    pub home: PathBuf,
    pub registry: Arc<AdapterRegistry>,
    pub settings: Mutex<SettingsStore>,
    pub manager: ExportManager,
    pub deliveries: tl_app::delivery::DeliveryManager,
    pub models: tl_app::model_settings::ModelStore,
    pub model_jobs: tl_app::model_jobs::ModelJobs,
    pub scan: Arc<Mutex<Option<ActiveScan>>>,
}

impl AppState {
    pub fn new() -> Self {
        let home = tl_app::tl_home_from_env();
        let _ = tl_app::ensure_home_dirs(&home);
        let store = SettingsStore::open_at(&home);
        let models = tl_app::model_settings::ModelStore::new(&home);
        Self {
            deliveries: tl_app::delivery::DeliveryManager::new(&home),
            model_jobs: tl_app::model_jobs::ModelJobs::new(&home, models.clone()),
            models,
            home,
            registry: Arc::new(AdapterRegistry::builtin()),
            settings: Mutex::new(store),
            manager: ExportManager::new(),
            scan: Arc::new(Mutex::new(None)),
        }
    }

    fn current_settings(&self) -> AppSettings {
        self.settings
            .lock()
            .map(|s| s.settings().clone())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize)]
struct ScanProgressPayload {
    job_id: String,
    harness: String,
    root: String,
    done: usize,
    total: usize,
    current_label: String,
}

// ---------------- 设置 / 来源 ----------------

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state.current_settings()
}

#[tauri::command(rename_all = "snake_case")]
pub fn update_settings(patch: serde_json::Value, state: State<'_, AppState>) -> Result<AppSettings, ApiError> {
    let saved = tl_app::update_settings_patch(&state.home, &patch)?;
    if let Ok(mut store) = state.settings.lock() {
        *store = SettingsStore::open_at(&state.home);
    }
    Ok(saved)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn test_source(
    harness: String,
    path: String,
    state: State<'_, AppState>,
) -> Result<TestSourceResult, ApiError> {
    let registry = state.registry.clone();
    tauri::async_runtime::spawn_blocking(move || tl_app::test_source(&registry, &harness, &path))
        .await
        .map_err(|e| ApiError::new("INTERNAL", format!("测试数据源失败：{}", e)))
}

#[tauri::command]
pub fn get_about(state: State<'_, AppState>) -> Result<AboutDto, ApiError> {
    tl_app::about(&state.home)
}

#[tauri::command]
pub async fn probe_sources(state: State<'_, AppState>) -> Result<Vec<SourceProbeDto>, ApiError> {
    let registry = state.registry.clone();
    let home = state.home.clone();
    let settings = state.current_settings();
    tauri::async_runtime::spawn_blocking(move || tl_app::probe_sources(&home, &registry, &settings))
        .await
        .map_err(|e| ApiError::new("INTERNAL", format!("探测数据源失败：{}", e)))
}

// ---------------- 扫描 / 索引 ----------------

#[tauri::command]
pub async fn refresh_traces(state: State<'_, AppState>) -> Result<Option<Vec<String>>, ApiError> {
    let slot = state.scan.clone();
    let home = state.home.clone();
    let registry = state.registry.clone();
    let settings = state.current_settings();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = slot.try_lock().ok()?;
        if guard.is_some() {
            return None;
        }
        tl_app::refresh_traces(&home, &settings, &registry)
    })
    .await
    .map_err(|e| ApiError::new("INTERNAL", format!("刷新轨迹失败：{}", e)))
}

#[tauri::command]
pub fn start_scan(app: AppHandle, state: State<'_, AppState>) -> Result<StartScanResponse, ApiError> {
    let job_id = uuid::Uuid::new_v4().to_string();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .scan
            .lock()
            .map_err(|_| ApiError::new("INTERNAL", "扫描状态异常"))?;
        if slot.is_some() {
            return Err(ApiError::new("SCAN_BUSY", "已有扫描任务正在进行"));
        }
        *slot = Some(ActiveScan {
            job_id: job_id.clone(),
            cancel: cancel.clone(),
        });
    }

    let home = state.home.clone();
    let registry = state.registry.clone();
    let settings = state.current_settings();
    let scan_slot = state.scan.clone();
    let job_id_thread = job_id.clone();
    std::thread::spawn(move || {
        let app_for_progress = app.clone();
        let job_for_progress = job_id_thread.clone();
        let mut progress = move |p: ScanProgress| {
            let payload = ScanProgressPayload {
                job_id: job_for_progress.clone(),
                harness: p.harness,
                root: p.root,
                done: p.done,
                total: p.total,
                current_label: p.current_label,
            };
            let _ = app_for_progress.emit("scan://progress", payload);
        };
        let cancel_flag = cancel.clone();
        let cancelled = move || cancel_flag.load(Ordering::SeqCst);
        let summary = tl_app::scan(&home, &settings, &registry, &mut progress, &cancelled);
        if let Ok(mut slot) = scan_slot.lock() {
            if slot.as_ref().map(|a| a.job_id == job_id_thread).unwrap_or(false) {
                *slot = None;
            }
        }
        let _ = app.emit(
            "scan://done",
            ScanDonePayload {
                job_id: job_id_thread,
                summary,
            },
        );
    });

    Ok(StartScanResponse { job_id })
}

#[tauri::command(rename_all = "snake_case")]
pub fn cancel_scan(job_id: String, state: State<'_, AppState>) -> bool {
    if let Ok(slot) = state.scan.lock() {
        if let Some(active) = slot.as_ref() {
            if active.job_id == job_id {
                active.cancel.store(true, Ordering::SeqCst);
                return true;
            }
        }
    }
    false
}

#[tauri::command]
pub fn list_sessions(query: IndexQuery, state: State<'_, AppState>) -> SessionListDto {
    tl_app::list_sessions(&state.home, &query)
}

// ---------------- 会话 ----------------

// `async`：读取大会话 / 启动 git 较慢，放到工作线程，避免阻塞窗口主线程
#[tauri::command(async, rename_all = "snake_case")]
pub fn get_session_run(session_id: String, state: State<'_, AppState>) -> Result<SessionRunDto, ApiError> {
    tl_app::session_run(&state.home, &state.registry, &session_id)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn get_session_git(session_id: String, state: State<'_, AppState>) -> Result<SessionGitDto, ApiError> {
    tl_app::session_git(&state.home, &state.registry, &session_id)
}

#[tauri::command(async, rename_all = "snake_case")]
pub fn get_session_source_info(session_id: String, state: State<'_, AppState>) -> Result<SessionSourceInfo, ApiError> {
    tl_app::session_source_info(&state.home, &session_id)
}

// ---------------- 导出 ----------------

#[tauri::command(async)]
pub fn preflight(req: ExportRequest, state: State<'_, AppState>) -> Result<PreflightDto, ApiError> {
    tl_app::preflight(&state.home, &state.registry, &state.current_settings(), &req)
}

#[tauri::command]
pub fn start_export(app: AppHandle, req: ExportRequest, state: State<'_, AppState>) -> Result<StartExportResponse, ApiError> {
    let home = state.home.clone();
    let registry = state.registry.clone();
    let settings = state.current_settings();
    let app_cb = app.clone();
    let on_progress: Arc<dyn Fn(ExportProgress) + Send + Sync> = Arc::new(move |p: ExportProgress| {
        let _ = app_cb.emit("export://progress", p);
    });
    state.manager.start(home, registry, settings, req, on_progress, None)
}

#[tauri::command(rename_all = "snake_case")]
pub fn cancel_export(job_id: String, state: State<'_, AppState>) -> bool {
    state.manager.cancel(&job_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_export_result(batch_id: String, state: State<'_, AppState>) -> Option<ExportBatchResult> {
    state.manager.result(&batch_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn get_latest_report(session_id: String, state: State<'_, AppState>) -> Option<HistoryEntry> {
    tl_app::latest_report(&state.home, &session_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn read_report_json(job_id: String, state: State<'_, AppState>) -> Result<String, ApiError> {
    tl_app::read_report_json(&state.home, Some(&state.manager), &job_id)
}

#[tauri::command(rename_all = "snake_case")]
pub fn list_export_history(
    limit: Option<usize>,
    offset: Option<usize>,
    state: State<'_, AppState>,
) -> ExportHistoryPageDto {
    tl_app::list_history(&state.home, limit.unwrap_or(20), offset.unwrap_or(0))
}

#[tauri::command]
pub fn clear_export_history(state: State<'_, AppState>) -> Result<bool, ApiError> {
    tl_app::clear_history(&state.home)
        .map(|_| true)
        .map_err(|e| ApiError::new("HISTORY_CLEAR_FAILED", format!("清除导出历史失败：{}", e)))
}

#[tauri::command(rename_all = "snake_case")]
pub fn open_local_path(app: AppHandle, path: String) -> Result<(), ApiError> {
    use tauri_plugin_opener::OpenerExt;
    if path.trim().is_empty() {
        return Err(ApiError::new("INVALID_ARGUMENT", "路径为空"));
    }
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| ApiError::new("OPEN_FAILED", format!("打开本地路径失败：{}", e)))
}

// ---------------- 规则 / 词表 ----------------

#[tauri::command]
pub fn get_lexicon(state: State<'_, AppState>) -> LexiconDto {
    tl_app::lexicon_dto(&state.home)
}

#[tauri::command]
pub fn save_lexicon(entries: Vec<tl_redact::LexiconEntry>, state: State<'_, AppState>) -> Result<LexiconDto, ApiError> {
    tl_app::save_lexicon_entries(&state.home, entries)
}

#[tauri::command(rename_all = "snake_case")]
pub fn parse_lexicon_yaml(yaml_text: String) -> ParseLexiconResult {
    tl_app::parse_lexicon_yaml_text(&yaml_text)
}

#[tauri::command]
pub fn export_lexicon_yaml(state: State<'_, AppState>) -> Result<String, ApiError> {
    tl_app::export_lexicon_yaml_text(&state.home)
}

#[tauri::command]
pub fn get_ruleset_summary(state: State<'_, AppState>) -> Result<RulesetSummaryDto, ApiError> {
    tl_app::ruleset_summary(&state.home)
}

#[tauri::command(rename_all = "snake_case")]
pub fn read_lexicon_file(path: String) -> Result<String, ApiError> {
    tl_app::read_lexicon_file(&path)
}

#[tauri::command(rename_all = "snake_case")]
pub fn write_lexicon_file(path: String, state: State<'_, AppState>) -> Result<String, ApiError> {
    tl_app::write_lexicon_file(&state.home, &path)
}

// ---------------- 离线工作任务 ----------------

async fn task_io<T: Send + 'static>(
    state: State<'_, AppState>,
    operation: impl FnOnce(PathBuf) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let home = state.home.clone();
    tauri::async_runtime::spawn_blocking(move || operation(home))
        .await
        .map_err(|e| ApiError::new("INTERNAL", format!("处理任务失败：{e}")))?
}

#[tauri::command]
pub async fn create_task(state: State<'_, AppState>) -> Result<Task, ApiError> {
    task_io(state, |home| tl_app::tasks::create_task(&home)).await
}

#[tauri::command]
pub async fn list_tasks(state: State<'_, AppState>) -> Result<Vec<Task>, ApiError> {
    task_io(state, |home| {
        Ok(tl_app::tasks::list_tasks(&home)?.into_iter().map(Task::for_display).collect())
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_task(task_id: String, state: State<'_, AppState>) -> Result<Task, ApiError> {
    task_io(state, move |home| tl_app::tasks::get_task(&home, &task_id)).await.map(Task::for_display)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_task(
    task_id: String,
    expected_revision: u64,
    edit: TaskEdit,
    state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::tasks::save_task(&home, &task_id, expected_revision, edit)
    }).await.map(Task::for_display)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn delete_task(
    task_id: String,
    expected_revision: u64,
    state: State<'_, AppState>,
) -> Result<(), ApiError> {
    task_io(state, move |home| {
        tl_app::tasks::delete_task(&home, &task_id, expected_revision)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn import_material(
    task_id: String,
    expected_revision: u64,
    path: PathBuf,
    role: MaterialRole,
    state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::materials::import_material(&home, &task_id, expected_revision, &path, role)
    }).await.map(Task::for_display)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn create_work_copy(
    task_id: String,
    expected_revision: u64,
    version_id: String,
    state: State<'_, AppState>,
) -> Result<PathBuf, ApiError> {
    task_io(state, move |home| {
        tl_app::materials::create_work_copy(&home, &task_id, expected_revision, &version_id)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn import_work_copy(
    task_id: String,
    expected_revision: u64,
    version_id: String,
    path: PathBuf,
    state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::materials::import_work_copy(&home, &task_id, expected_revision, &version_id, &path)
    }).await.map(Task::for_display)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn review_materials(
    task_id: String,
    expected_revision: u64,
    state: State<'_, AppState>,
) -> Result<MaterialReview, ApiError> {
    task_io(state, move |home| {
        tl_app::material_review::review_materials(&home, &task_id, expected_revision)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn apply_review(
    task_id: String,
    expected_revision: u64,
    scope_id: String,
    action: ReviewAction,
    state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::material_review::apply_review(&home, &task_id, expected_revision, &scope_id, action)
    }).await.map(Task::for_display)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn preview_delivery(
    task_id: String,
    expected_revision: u64,
    package_name: String,
    format: DeliveryFormat,
    state: State<'_, AppState>,
) -> Result<DeliveryPreview, ApiError> {
    let deliveries = state.deliveries.clone();
    task_io(state, move |_| {
        deliveries.preview_delivery(&task_id, expected_revision, &package_name, format)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_delivery(
    job_id: String,
    out_dir: PathBuf,
    confirmed_paths: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> Result<DeliveryResult, ApiError> {
    let deliveries = state.deliveries.clone();
    task_io(state, move |_| deliveries.start_reviewed_delivery(&job_id, &out_dir, &confirmed_paths.unwrap_or_default())).await
}

#[tauri::command(rename_all = "snake_case")]
pub fn cancel_delivery(job_id: String, state: State<'_, AppState>) -> bool {
    state.deliveries.cancel_delivery(&job_id)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_delivery_result(
    job_id: String,
    state: State<'_, AppState>,
) -> Result<DeliveryResult, ApiError> {
    let deliveries = state.deliveries.clone();
    task_io(state, move |_| deliveries.get_delivery_result(&job_id)).await
}

#[tauri::command]
pub async fn list_model_services(state: State<'_, AppState>) -> Result<ModelSettings, ApiError> {
    let models = state.models.clone();
    task_io(state, move |_| models.list_model_services()).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_model_service(service: ServiceEdit, state: State<'_, AppState>) -> Result<ModelSettings, ApiError> {
    let models = state.models.clone();
    task_io(state, move |_| models.save_model_service(service)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn store_credential(credential: CredentialEdit, key: String, state: State<'_, AppState>) -> Result<ModelSettings, ApiError> {
    let models = state.models.clone();
    task_io(state, move |_| models.store_credential(credential, key)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn delete_credential(credential_id: String, state: State<'_, AppState>) -> Result<ModelSettings, ApiError> {
    let models = state.models.clone();
    task_io(state, move |_| models.delete_credential(&credential_id)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_model_policy(policy: ModelPolicy, state: State<'_, AppState>) -> Result<ModelSettings, ApiError> {
    let models = state.models.clone();
    task_io(state, move |_| models.set_model_policy(policy)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_task_policy(
    task_id: String, expected_revision: u64, policy: ModelPolicy, manual_fields: Vec<String>, state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::model_settings::set_task_policy(&home, &task_id, expected_revision, policy, manual_fields)
    }).await.map(Task::for_display)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn verify_local_model(
    service_id: String, service_version: u64, state: State<'_, AppState>,
) -> Result<ModelSettings, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| jobs.verify_local_model(&service_id, service_version)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_model_scope(
    task_id: String, expected_revision: u64, purpose: Purpose, pasted: Vec<String>, state: State<'_, AppState>,
) -> Result<ModelScope, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| jobs.get_model_scope(&task_id, expected_revision, purpose, &pasted)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn prepare_model_review(
    task_id: String, expected_revision: u64, selection: ModelSelection, state: State<'_, AppState>,
) -> Result<ModelPreview, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| jobs.prepare_model_review(&task_id, expected_revision, selection)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn confirm_model_send(preview_id: String, state: State<'_, AppState>) -> Result<ModelResult, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| jobs.confirm_model_send(&preview_id)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn cancel_model_review(preview_id: String, state: State<'_, AppState>) -> Result<bool, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| Ok(jobs.cancel_model_review(&preview_id))).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_model_result(job_id: String, state: State<'_, AppState>) -> Result<ModelResult, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| jobs.get_model_result(&job_id)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn find_task_sources(
    task_id: String, expected_revision: u64, session_ids: Vec<String>, version_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<SourceSession>, ApiError> {
    task_io(state, move |home| {
        tl_app::task_sources::find_task_sources(&home, &task_id, expected_revision, &session_ids, version_id.as_deref())
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_trace_links(
    task_id: String, expected_revision: u64, edit: LinkEdit, state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::task_sources::save_trace_links(&home, &task_id, expected_revision, edit).map(Task::for_display)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn accept_model_suggestion(
    task_id: String, expected_revision: u64, job_id: String, index: usize, additional_indices: Option<Vec<usize>>, state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    let jobs = state.model_jobs.clone();
    task_io(state, move |_| {
        let mut indices = vec![index];
        indices.extend(additional_indices.unwrap_or_default());
        jobs.accept_model_suggestion(&task_id, expected_revision, &job_id, &indices).map(Task::for_display)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn review_ai_draft(
    task_id: String, expected_revision: u64, index: usize, action: DraftAction, text: String,
    state: State<'_, AppState>,
) -> Result<Task, ApiError> {
    task_io(state, move |home| {
        tl_app::task_analysis::review_ai_draft(&home, &task_id, expected_revision, index, action, text).map(Task::for_display)
    }).await
}

#[tauri::command]
pub async fn get_agent_capabilities(state: State<'_, AppState>) -> Result<Vec<AgentCapability>, ApiError> {
    task_io(state, |home| Ok(tl_app::agent_launch::get_agent_capabilities(&home))).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn preview_capture_source(task_id: String, source_dir: PathBuf, state: State<'_, AppState>) -> Result<CaptureSource, ApiError> {
    task_io(state, move |home| tl_app::capture::preview_capture_source(&home, &task_id, &source_dir)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_capture(request: CaptureRequest, state: State<'_, AppState>) -> Result<CaptureStatus, ApiError> {
    let models = state.models.clone();
    task_io(state, move |home| tl_app::capture::start_capture(&home, &models, request)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_capture_status(task_id: String, state: State<'_, AppState>) -> Result<Option<CaptureStatus>, ApiError> {
    task_io(state, move |home| tl_app::capture::get_capture_status(&home, &task_id)).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn finish_capture(
    task_id: String,
    attempt_id: String,
    action: CaptureAction,
    candidate_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<CaptureStatus, ApiError> {
    task_io(state, move |home| {
        tl_app::capture::finish_capture(&home, &task_id, &attempt_id, action, candidate_id)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn preview_capture_delivery(
    task_id: String,
    expected_revision: u64,
    attempt_id: String,
    package_name: String,
    format: DeliveryFormat,
    template: CaptureTemplate,
    state: State<'_, AppState>,
) -> Result<DeliveryPreview, ApiError> {
    let deliveries = state.deliveries.clone();
    task_io(state, move |_| {
        deliveries.preview_capture_delivery(&task_id, expected_revision, &attempt_id, &package_name, format, template)
    }).await
}

#[tauri::command]
pub fn harbor_active() -> bool {
    tl_app::harbor_runner::harbor_active()
}

#[tauri::command]
pub async fn probe_harbor(state: State<'_, AppState>) -> Result<HarborProbe, ApiError> {
    task_io(state, |_| Ok(tl_app::harbor_runner::probe_harbor())).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn build_harbor_task(
    request: HarborBuild,
    state: State<'_, AppState>,
) -> Result<HarborTask, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_task::build_harbor_task(&home, request)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_harbor_task(
    task_id: String,
    state: State<'_, AppState>,
) -> Result<Option<HarborTask>, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_task::get_harbor_task(&home, &task_id)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_harbor_file(
    task_id: String,
    digest: String,
    path: String,
    content: String,
    state: State<'_, AppState>,
) -> Result<HarborTask, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_task::save_harbor_file(&home, &task_id, &digest, &path, &content)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn export_harbor_task(
    task_id: String,
    digest: String,
    out_dir: PathBuf,
    format: DeliveryFormat,
    state: State<'_, AppState>,
) -> Result<PathBuf, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_task::export_harbor_task(&home, &task_id, &digest, &out_dir, format)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_harbor_check(
    task_id: String,
    digest: String,
    image: String,
    state: State<'_, AppState>,
) -> Result<HarborRun, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_runner::start_harbor_check(&home, &task_id, &digest, &image)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn cancel_harbor_check(
    task_id: String,
    job_id: String,
    state: State<'_, AppState>,
) -> Result<HarborRun, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_runner::cancel_harbor_check(&home, &task_id, &job_id)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_harbor_result(
    task_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<HarborRun>, ApiError> {
    task_io(state, move |home| {
        tl_app::harbor_runner::get_harbor_result(&home, &task_id)
    }).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_harbor_evaluation(
    request: HarborEvaluation,
    state: State<'_, AppState>,
) -> Result<HarborRun, ApiError> {
    let models = state.models.clone();
    task_io(state, move |home| {
        tl_app::harbor_runner::start_harbor_evaluation(&home, &models, request)
    }).await
}
