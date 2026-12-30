// 唯一 IPC 访问层：组件禁止直接 invoke / listen / dialog；全部错误统一为 ApiError。
// VITE_USE_MOCK=true 时走 mock.ts 合成数据（与契约一致）。
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import * as mock from "./mock";
import {
  toApiError,
  type AboutDto,
  type AppSettings,
  type ExportBatchResult,
  type ExportProgress,
  type ExportHistoryPage,
  type ExportRequest,
  type HistoryEntry,
  type IndexQuery,
  type LexiconDto,
  type LexiconEntry,
  type ParseLexiconResult,
  type PreflightDto,
  type RulesetSummaryDto,
  type ScanDonePayload,
  type ScanProgress,
  type SessionListDto,
  type SessionGitDto,
  type SessionRunDto,
  type SessionSourceInfo,
  type SourceProbeDto,
  type StartExportResponse,
  type StartScanResponse,
  type TestSourceResult,
  type Task, type TaskEdit, type MaterialRole,
  type LinkEdit, type SourceSession,
  type ModelSettings, type ModelPolicy, type ModelServiceEdit, type CredentialEdit,
  type ReviewPurpose, type ModelPreview, type ModelScope, type ModelResult, type ModelSelection,
  type MaterialReview, type ReviewAction, type DeliveryFormat, type DeliveryPreview, type DeliveryResult,
  type AgentCapability, type CaptureAction, type CaptureRequest, type CaptureSource, type CaptureStatus, type CaptureTemplate,
  type HarborBuild, type HarborEvaluation, type HarborProbe, type HarborRun, type HarborTask,
} from "./types";

export const USE_MOCK = import.meta.env.VITE_USE_MOCK === "true";

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (raw) {
    throw toApiError(raw);
  }
}

// ---------------- 设置 / 来源 ----------------

export async function getSettings(): Promise<AppSettings> {
  if (USE_MOCK) return mock.mockGetSettings();
  return call<AppSettings>("get_settings");
}

export async function updateSettings(patch: Record<string, unknown>): Promise<AppSettings> {
  if (USE_MOCK) return mock.mockUpdateSettings(patch);
  return call<AppSettings>("update_settings", { patch });
}

export async function testSource(harness: string, path: string): Promise<TestSourceResult> {
  if (USE_MOCK) return mock.mockTestSource(harness, path);
  return call<TestSourceResult>("test_source", { harness, path });
}

export async function getAbout(): Promise<AboutDto> {
  if (USE_MOCK) return mock.mockGetAbout();
  return call<AboutDto>("get_about");
}

export async function probeSources(): Promise<SourceProbeDto[]> {
  if (USE_MOCK) return mock.mockProbeSources();
  return call<SourceProbeDto[]>("probe_sources");
}

// ---------------- 模型与凭据 ----------------

export async function listModelServices(): Promise<ModelSettings> {
  return USE_MOCK ? mock.mockListModelServices() : call("list_model_services");
}

export async function saveModelService(service: ModelServiceEdit): Promise<ModelSettings> {
  return USE_MOCK ? mock.mockSaveModelService(service) : call("save_model_service", { service });
}

export async function verifyLocalModel(service_id: string, service_version: number): Promise<ModelSettings> {
  if (USE_MOCK) return mock.mockVerifyLocalModel(service_id, service_version);
  return call("verify_local_model", { service_id, service_version });
}

export async function storeCredential(credential: CredentialEdit, key: string): Promise<ModelSettings> {
  if (USE_MOCK) return mock.mockStoreCredential(credential, key);
  return call("store_credential", { credential, key });
}

export async function deleteCredential(credential_id: string): Promise<ModelSettings> {
  return USE_MOCK ? mock.mockDeleteCredential(credential_id) : call("delete_credential", { credential_id });
}

export async function setModelPolicy(policy: ModelPolicy): Promise<ModelSettings> {
  return USE_MOCK ? mock.mockSetModelPolicy(policy) : call("set_model_policy", { policy });
}

export async function setTaskPolicy(task: Task, policy: ModelPolicy, manual_fields: string[]): Promise<Task> {
  if (USE_MOCK) return mock.mockSetTaskPolicy(task, policy, manual_fields);
  return call("set_task_policy", { ...revision(task), policy, manual_fields });
}

export async function getModelScope(task: Task, purpose: ReviewPurpose, pasted: string[]): Promise<ModelScope> {
  if (USE_MOCK) return mock.mockGetModelScope(task, purpose, pasted);
  return call("get_model_scope", { ...revision(task), purpose, pasted });
}

export async function prepareModelReview(task: Task, selection: ModelSelection): Promise<ModelPreview> {
  if (USE_MOCK) return mock.mockPrepareModelReview(task, selection);
  return call("prepare_model_review", { ...revision(task), selection });
}

export async function confirmModelSend(preview_id: string): Promise<ModelResult> {
  return USE_MOCK ? mock.mockConfirmModelSend(preview_id) : call("confirm_model_send", { preview_id });
}

export async function cancelModelReview(preview_id: string): Promise<boolean> {
  return USE_MOCK ? mock.mockCancelModelReview(preview_id) : call("cancel_model_review", { preview_id });
}

export async function getModelResult(job_id: string): Promise<ModelResult> {
  return USE_MOCK ? mock.mockGetModelResult(job_id) : call("get_model_result", { job_id });
}

export async function acceptModelSuggestion(task: Task, job_id: string, index: number, additional_indices: number[] = []): Promise<Task> {
  if (USE_MOCK) return mock.mockAcceptModelSuggestion(task, job_id, index, additional_indices);
  return call("accept_model_suggestion", { ...revision(task), job_id, index, additional_indices });
}

// ---------------- 扫描 / 索引 ----------------

export async function refreshTraces(): Promise<string[] | null> {
  if (USE_MOCK) return null;
  return call<string[] | null>("refresh_traces");
}

export async function startScan(): Promise<StartScanResponse> {
  if (USE_MOCK) return mock.mockStartScan();
  return call<StartScanResponse>("start_scan");
}

export async function cancelScan(jobId: string): Promise<boolean> {
  if (USE_MOCK) return mock.mockCancelScan(jobId);
  return call<boolean>("cancel_scan", { job_id: jobId });
}

export async function listSessions(query: IndexQuery = {}): Promise<SessionListDto> {
  if (USE_MOCK) return mock.mockListSessions(query);
  return call<SessionListDto>("list_sessions", { query });
}

export async function getSessionRun(sessionId: string): Promise<SessionRunDto> {
  if (USE_MOCK) return mock.mockGetSessionRun(sessionId);
  return call<SessionRunDto>("get_session_run", { session_id: sessionId });
}

export async function getSessionGit(sessionId: string): Promise<SessionGitDto> {
  if (USE_MOCK) return mock.mockGetSessionGit(sessionId);
  return call<SessionGitDto>("get_session_git", { session_id: sessionId });
}

export async function getSessionSourceInfo(sessionId: string): Promise<SessionSourceInfo> {
  if (USE_MOCK) return mock.mockGetSessionSourceInfo(sessionId);
  return call<SessionSourceInfo>("get_session_source_info", { session_id: sessionId });
}

// ---------------- 导出 ----------------

export async function preflight(req: ExportRequest): Promise<PreflightDto> {
  if (USE_MOCK) return mock.mockPreflight(req);
  return call<PreflightDto>("preflight", { req });
}

export async function startExport(req: ExportRequest): Promise<StartExportResponse> {
  if (USE_MOCK) return mock.mockStartExport(req);
  return call<StartExportResponse>("start_export", { req });
}

export async function cancelExport(jobId: string): Promise<boolean> {
  if (USE_MOCK) return mock.mockCancelExport(jobId);
  return call<boolean>("cancel_export", { job_id: jobId });
}

export async function getExportResult(batchId: string): Promise<ExportBatchResult | null> {
  if (USE_MOCK) return mock.mockGetExportResult(batchId);
  return call<ExportBatchResult | null>("get_export_result", { batch_id: batchId });
}

export async function getLatestReport(sessionId: string): Promise<HistoryEntry | null> {
  if (USE_MOCK) return mock.mockGetLatestReport(sessionId);
  return call<HistoryEntry | null>("get_latest_report", { session_id: sessionId });
}

export async function readReportJson(jobId: string): Promise<string> {
  if (USE_MOCK) return mock.mockReadReportJson(jobId);
  return call<string>("read_report_json", { job_id: jobId });
}

export async function listExportHistory(limit = 20, offset = 0): Promise<ExportHistoryPage> {
  if (USE_MOCK) return mock.mockListExportHistory(limit, offset);
  return call<ExportHistoryPage>("list_export_history", { limit, offset });
}

export async function clearExportHistory(): Promise<boolean> {
  if (USE_MOCK) return mock.mockClearExportHistory();
  return call<boolean>("clear_export_history");
}

export async function openLocalPath(path: string): Promise<void> {
  if (USE_MOCK) return mock.mockOpenLocalPath(path);
  await call<void>("open_local_path", { path });
}

// ---------------- 规则 / 词表 ----------------

export async function getLexicon(): Promise<LexiconDto> {
  if (USE_MOCK) return mock.mockGetLexicon();
  return call<LexiconDto>("get_lexicon");
}

export async function saveLexicon(entries: LexiconEntry[]): Promise<LexiconDto> {
  if (USE_MOCK) return mock.mockSaveLexicon(entries);
  return call<LexiconDto>("save_lexicon", { entries });
}

export async function parseLexiconYaml(yamlText: string): Promise<ParseLexiconResult> {
  if (USE_MOCK) return mock.mockParseLexiconYaml(yamlText);
  return call<ParseLexiconResult>("parse_lexicon_yaml", { yaml_text: yamlText });
}

export async function exportLexiconYaml(): Promise<string> {
  if (USE_MOCK) return mock.mockExportLexiconYaml();
  return call<string>("export_lexicon_yaml");
}

export async function getRulesetSummary(): Promise<RulesetSummaryDto> {
  if (USE_MOCK) return mock.mockGetRulesetSummary();
  return call<RulesetSummaryDto>("get_ruleset_summary");
}

// ---------------- 本地对话框 ----------------

export async function pickDirectory(title = "选择导出目录"): Promise<string | null> {
  if (USE_MOCK) return mock.mockPickDirectory();
  try {
    const selected = await open({ directory: true, multiple: false, title });
    return typeof selected === "string" ? selected : null;
  } catch (raw) {
    throw toApiError(raw);
  }
}

/** 选择要导入的词表 YAML 文件（文件对话框，仅 yaml/yml）。 */
export async function pickLexiconFile(): Promise<string | null> {
  if (USE_MOCK) return mock.mockPickLexiconFile();
  try {
    const selected = await open({
      multiple: false,
      directory: false,
      title: "选择词表 YAML 文件",
      filters: [{ name: "YAML", extensions: ["yaml", "yml"] }],
    });
    return typeof selected === "string" && selected ? selected : null;
  } catch (raw) {
    throw toApiError(raw);
  }
}

/** 选择词表 YAML 的导出保存路径。 */
export async function pickSavePath(defaultName: string): Promise<string | null> {
  if (USE_MOCK) return mock.mockPickSavePath(defaultName);
  try {
    const selected = await save({
      title: "导出词表 YAML",
      defaultPath: defaultName,
      filters: [{ name: "YAML", extensions: ["yaml", "yml"] }],
    });
    return typeof selected === "string" && selected ? selected : null;
  } catch (raw) {
    throw toApiError(raw);
  }
}

/** 读取用户选择的词表文件文本（后端校验扩展名与大小；只读）。 */
export async function readLexiconFile(path: string): Promise<string> {
  if (USE_MOCK) return mock.mockReadLexiconFile(path);
  return call<string>("read_lexicon_file", { path });
}

/** 把当前生效词表的规范化 YAML 写入用户选择路径（后端生成内容）。 */
export async function writeLexiconFile(path: string): Promise<string> {
  if (USE_MOCK) return mock.mockWriteLexiconFile(path);
  return call<string>("write_lexicon_file", { path });
}

// ---------------- 事件订阅 ----------------

export async function beforeWindowClose(ready: () => Promise<boolean>): Promise<UnlistenFn> {
  if (USE_MOCK || !isTauri()) return () => {};
  return getCurrentWindow().onCloseRequested(async (event) => {
    if (!(await ready())) event.preventDefault();
  });
}

function safeListen<T>(event: string, cb: (payload: T) => void): () => void {
  let unlisten: UnlistenFn | null = null;
  let disposed = false;
  listen<T>(event, (e) => cb(e.payload))
    .then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    })
    .catch(() => {
      // 事件注册失败不阻断页面（无进度时退化为完成回执）
    });
  return () => {
    disposed = true;
    if (unlisten) unlisten();
  };
}

export function onScanProgress(cb: (p: ScanProgress) => void): () => void {
  if (USE_MOCK) return mock.mockOnScanProgress(cb);
  return safeListen<ScanProgress>("scan://progress", cb);
}

export function onScanDone(cb: (p: ScanDonePayload) => void): () => void {
  if (USE_MOCK) return mock.mockOnScanDone(cb);
  return safeListen<ScanDonePayload>("scan://done", cb);
}

export function onExportProgress(cb: (p: ExportProgress) => void): () => void {
  if (USE_MOCK) return mock.mockOnExportProgress(cb);
  return safeListen<ExportProgress>("export://progress", cb);
}

// ---------------- 离线工作任务 ----------------

function revision(task: Task) {
  return { task_id: task.task_id, expected_revision: task.revision };
}

export async function createTask(): Promise<Task> {
  return USE_MOCK ? mock.mockCreateTask() : call("create_task");
}

export async function listTasks(): Promise<Task[]> {
  return USE_MOCK ? mock.mockListTasks() : call("list_tasks");
}

export async function getTask(task_id: string): Promise<Task> {
  return USE_MOCK ? mock.mockGetTask(task_id) : call("get_task", { task_id });
}

export async function saveTask(task: Task, edit: TaskEdit): Promise<Task> {
  return USE_MOCK ? mock.mockSaveTask(task, edit) : call("save_task", { ...revision(task), edit });
}

export async function deleteTask(task: Task): Promise<void> {
  return USE_MOCK ? mock.mockDeleteTask(task) : call("delete_task", revision(task));
}

export async function findTaskSources(task: Task, session_ids: string[], version_id: string | null): Promise<SourceSession[]> {
  if (USE_MOCK) return mock.mockFindTaskSources(task, session_ids, version_id);
  return call("find_task_sources", { ...revision(task), session_ids, version_id });
}

export async function saveTraceLinks(task: Task, edit: LinkEdit): Promise<Task> {
  return USE_MOCK ? mock.mockSaveTraceLinks(task, edit) : call("save_trace_links", { ...revision(task), edit });
}

export async function reviewAiDraft(task: Task, index: number, action: "confirm" | "discard", text: string): Promise<Task> {
  if (USE_MOCK) return mock.mockReviewAiDraft(task, index, action, text);
  return call("review_ai_draft", { ...revision(task), index, action, text });
}

export async function pickMaterial(role: MaterialRole): Promise<string | null> {
  if (USE_MOCK) return mock.mockPickMaterial(role);
  try {
    const path = await open({ title: "选择本地材料", multiple: false, directory: false });
    return typeof path === "string" && path ? path : null;
  } catch (error) {
    throw toApiError(error);
  }
}

export async function importMaterial(task: Task, path: string, role: MaterialRole): Promise<Task> {
  if (USE_MOCK) return mock.mockImportMaterial(task, path, role);
  return call("import_material", { ...revision(task), path, role });
}

export async function createWorkCopy(task: Task, version_id: string): Promise<string> {
  if (USE_MOCK) return mock.mockCreateWorkCopy(task, version_id);
  return call("create_work_copy", { ...revision(task), version_id });
}

export async function importWorkCopy(task: Task, version_id: string, path: string): Promise<Task> {
  if (USE_MOCK) return mock.mockImportMaterial(task, path, undefined, version_id);
  return call("import_work_copy", { ...revision(task), version_id, path });
}

export async function reviewMaterials(task: Task): Promise<MaterialReview> {
  return USE_MOCK ? mock.mockReviewMaterials(task) : call("review_materials", revision(task));
}

export async function applyReview(task: Task, scope_id: string, action: ReviewAction): Promise<Task> {
  if (USE_MOCK) return mock.mockApplyReview(task, scope_id, action);
  return call("apply_review", { ...revision(task), scope_id, action });
}

export async function previewDelivery(task: Task, package_name: string, format: DeliveryFormat): Promise<DeliveryPreview> {
  if (USE_MOCK) return mock.mockPreviewDelivery(task, package_name, format);
  return call("preview_delivery", { ...revision(task), package_name, format });
}

export async function startDelivery(job_id: string, out_dir: string, confirmed_paths?: string[]): Promise<DeliveryResult> {
  if (USE_MOCK) return mock.mockStartDelivery(job_id, out_dir, confirmed_paths);
  return call("start_delivery", { job_id, out_dir, confirmed_paths });
}

export async function cancelDelivery(job_id: string): Promise<boolean> {
  return USE_MOCK ? mock.mockCancelDelivery(job_id) : call("cancel_delivery", { job_id });
}

export async function getDeliveryResult(job_id: string): Promise<DeliveryResult> {
  return USE_MOCK ? mock.mockGetDeliveryResult(job_id) : call("get_delivery_result", { job_id });
}

// ---------------- 甲方模型采集 ----------------

export async function getAgentCapabilities(): Promise<AgentCapability[]> {
  return USE_MOCK ? mock.mockGetAgentCapabilities() : call("get_agent_capabilities");
}

export async function previewCaptureSource(task_id: string, source_dir: string): Promise<CaptureSource> {
  if (USE_MOCK) return mock.mockPreviewCaptureSource(task_id, source_dir);
  return call("preview_capture_source", { task_id, source_dir });
}

export async function startCapture(request: CaptureRequest): Promise<CaptureStatus> {
  return USE_MOCK ? mock.mockStartCapture(request) : call("start_capture", { request });
}

export async function getCaptureStatus(task_id: string): Promise<CaptureStatus | null> {
  return USE_MOCK ? mock.mockGetCaptureStatus(task_id) : call("get_capture_status", { task_id });
}

export async function finishCapture(
  task_id: string, attempt_id: string, action: CaptureAction, candidate_id: string | null = null,
): Promise<CaptureStatus> {
  if (USE_MOCK) return mock.mockFinishCapture(task_id, attempt_id, action, candidate_id);
  return call("finish_capture", { task_id, attempt_id, action, candidate_id });
}

export async function previewCaptureDelivery(
  task: Task, attempt_id: string, package_name: string, format: DeliveryFormat, template: CaptureTemplate,
): Promise<DeliveryPreview> {
  if (USE_MOCK) return mock.mockPreviewCaptureDelivery(task, attempt_id, package_name, format, template);
  return call("preview_capture_delivery", { ...revision(task), attempt_id, package_name, format, template });
}

// ---------------- Harbor 任务与本机验证 ----------------

export async function buildHarborTask(request: HarborBuild): Promise<HarborTask> {
  return USE_MOCK ? mock.mockBuildHarborTask(request) : call("build_harbor_task", { request });
}

export async function getHarborTask(task_id: string): Promise<HarborTask | null> {
  return USE_MOCK ? mock.mockGetHarborTask(task_id) : call("get_harbor_task", { task_id });
}

export async function saveHarborFile(task_id: string, digest: string, path: string, content: string): Promise<HarborTask> {
  if (USE_MOCK) return mock.mockSaveHarborFile(task_id, digest, path, content);
  return call("save_harbor_file", { task_id, digest, path, content });
}

export async function exportHarborTask(task_id: string, digest: string, out_dir: string, format: DeliveryFormat): Promise<string> {
  if (USE_MOCK) return mock.mockExportHarborTask(task_id, digest, out_dir, format);
  return call("export_harbor_task", { task_id, digest, out_dir, format });
}

export async function probeHarbor(): Promise<HarborProbe> {
  return USE_MOCK ? mock.mockProbeHarbor() : call("probe_harbor");
}

export async function harborActive(): Promise<boolean> {
  return USE_MOCK ? mock.mockHarborActive() : call("harbor_active");
}

export async function startHarborCheck(task_id: string, digest: string, image: string): Promise<HarborRun> {
  if (USE_MOCK) return mock.mockStartHarborCheck(task_id, digest, image);
  return call("start_harbor_check", { task_id, digest, image });
}

export async function startHarborEvaluation(request: HarborEvaluation): Promise<HarborRun> {
  if (USE_MOCK) return mock.mockStartHarborEvaluation(request);
  return call("start_harbor_evaluation", { request });
}

export async function cancelHarborCheck(task_id: string, job_id: string): Promise<HarborRun> {
  if (USE_MOCK) return mock.mockCancelHarborCheck(task_id, job_id);
  return call("cancel_harbor_check", { task_id, job_id });
}

export async function getHarborResult(task_id: string): Promise<HarborRun[]> {
  return USE_MOCK ? mock.mockGetHarborResult(task_id) : call("get_harbor_result", { task_id });
}
