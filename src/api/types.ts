// IPC 契约类型（与 crates/tl-app/src/dto.rs 一一对应，字段 snake_case）。

export type Profile = "annotation" | "internal";
export type StepKind =
  | "user"
  | "assistant"
  | "reasoning"
  | "tool_call"
  | "tool_result"
  | "system"
  | "unknown";
export type FileRole = "input" | "output" | "attachment" | "workspace";
export type ThemeSetting = "system" | "light" | "dark";
export type BigFileThreshold = "2MB" | "10MB" | "unlimited";
export type BinaryPolicy = "metadata_only" | "truncate_hash";

export interface Step {
  index: number;
  kind: StepKind;
  ts?: string | null;
  text?: string | null;
  tool_call_id?: string | null;
  tool_name?: string | null;
  args?: unknown;
  result?: unknown;
  is_error?: boolean | null;
  duration_ms?: number | null;
  raw_type?: string | null;
  extensions?: Record<string, unknown>;
}

export interface FileRef {
  path: string;
  role: FileRole;
  sha256?: string | null;
  size?: number | null;
  mime?: string | null;
}

export interface GitCommit {
  sha: string;
  short_sha: string;
  time?: string | null;
  message: string;
}

export interface GitDiffRef {
  path: string;
  additions: number;
  deletions: number;
  patch?: string | null;
}

export interface GitInfo {
  base_sha?: string | null;
  head_sha: string;
  commits: GitCommit[];
  diff_refs: GitDiffRef[];
}

export interface SourceMeta {
  path: string;
  adapter_version: string;
  status: "parsed" | "archived" | "failed";
  error?: string | null;
}

export interface RunIR {
  schema_version: number;
  id: string;
  harness: string;
  adapter_id: string;
  adapter_version: string;
  model?: string | null;
  started_at?: string | null;
  ended_at?: string | null;
  cwd?: string | null;
  source: SourceMeta;
  steps: Step[];
  files: FileRef[];
  git?: GitInfo | null;
  extensions?: Record<string, unknown>;
}

export interface AppSettings {
  schema_version: number;
  theme: ThemeSetting;
  dsh_root?: string | null;
  workbuddy_root?: string | null;
  codex_root?: string | null;
  claude_code_root?: string | null;
  claude_desktop_root?: string | null;
  big_file_threshold: BigFileThreshold;
  binary_policy: BinaryPolicy;
  git_padding_minutes: number;
  default_profile: Profile;
  out_dir?: string | null;
}

export interface AboutDto {
  app_version: string;
  product_name: string;
  ruleset_version: string;
  lexicon_hash: string;
  lexicon_hash_short: string;
  lexicon_entries: number;
  lexicon_enabled: number;
  offline_note: string;
}

export interface RootProbe {
  harness: string;
  root: string;
  status: { status: "found"; session_count: number } | { status: "empty" } | { status: "not_found" } | { status: "unreadable"; reason: string };
}

export interface TestSourceResult {
  probe: RootProbe;
  session_count: number;
}

export interface SourceProbeDto {
  harness: string;
  root: string;
  roots: string[];
  root_source: "settings" | "env" | "default";
  status: "found" | "empty" | "not_found" | "unreadable";
  session_count: number;
  archived_count: number;
  failed_count: number;
  reason?: string | null;
  from_index: boolean;
}

export interface IndexQuery {
  status?: string | null;
  harness?: string | null;
  time_range?: "all" | "d7" | "d30" | "d90" | null;
  keyword?: string | null;
}

export interface SessionEntry {
  id: string;
  harness: string;
  source_path: string;
  cwd?: string | null;
  title: string;
  summary: string;
  started_at?: string | null;
  ended_at?: string | null;
  duration_ms?: number | null;
  step_count?: number | null;
  tool_call_count?: number | null;
  status: "parsed" | "archived" | "failed";
  error?: string | null;
  cache_key: string;
  /** 归档原因（仅 archived 状态有值；error 对归档保持为空） */
  archived_reason?: string | null;
  /** 归档清单摘要：归档文件数（仅 archived 状态有值） */
  archived_file_count?: number | null;
}

export interface StatusCounts {
  all: number;
  parsed: number;
  archived: number;
  failed: number;
}

export interface SessionListDto {
  scanned_at?: string | null;
  total: number;
  counts: StatusCounts;
  sessions: SessionEntry[];
}

export interface CollectedFile {
  path: string;
  rel_path?: string | null;
  role: FileRole;
  exists: boolean;
  size?: number | null;
  mtime_ms?: number | null;
  sha256?: string | null;
  mime?: string | null;
  read_error?: string | null;
}

export interface SessionRunDto {
  session: SessionEntry;
  source_digest?: string | null;
  run?: RunIR | null;
  collected_files: CollectedFile[];
  unresolved: string[];
}

/** Git 对齐结果：git 为空时 reason 为原因码 */
export interface SessionGitDto {
  git: GitInfo | null;
  reason: string | null;
}

export interface SessionSourceInfo {
  session_id: string;
  source_path: string;
  source_dir: string;
  cwd?: string | null;
  exists: boolean;
  harness: string;
  open_dir: string;
}

export interface ExportRequest {
  session_ids: string[];
  profile: Profile;
  out_dir?: string | null;
  retry_of?: string | null;
}

export interface WillWriteItem {
  label: string;
  detail?: string | null;
  size_bytes?: number | null;
}

export interface WillSkipItem {
  name: string;
  reason_kind: "binary" | "oversize" | "secret_file" | "missing" | "unreadable" | "unresolved" | string;
  policy_label: string;
}

export interface RiskItem {
  kind: string;
  message: string;
  location: string;
  length?: number | null;
}

export interface PreflightSession {
  id: string;
  title: string;
  status: "parsed" | "archived" | "failed" | "missing" | string;
}

export interface PreflightDto {
  profile: string;
  ruleset_version: string;
  lexicon_hash: string;
  lexicon_hash_short: string;
  lexicon_entries: number;
  lexicon_enabled: number;
  out_dir: string;
  job_names: string[];
  estimated_files: number;
  estimated_bytes: number;
  will_write: WillWriteItem[];
  will_skip: WillSkipItem[];
  risks: RiskItem[];
  secret_file_hits: number;
  blocking_errors: string[];
  notices: string[];
  sessions: PreflightSession[];
}

export interface CategoryCounts {
  pii: number;
  credential: number;
  path_identity: number;
  network: number;
  business: number;
  custom: number;
}

export interface ReportSummaryData {
  total_hits: number;
  categories: CategoryCounts;
}

export interface ReportSample {
  category: "pii" | "credential" | "path_identity" | "network" | "business" | "custom";
  rule_id: string;
  placeholder: string;
  count: number;
  excerpt: string;
}

export interface HeuristicItem {
  kind: string;
  location: string;
  length: number;
}

export interface RescanInfo {
  status: "pending" | "PASS" | "FAIL";
  hits: Record<string, number>;
}

export interface RedactReport {
  schema_version: number;
  ruleset_version: string;
  lexicon_hash: string;
  profile: Profile;
  generated_at: string;
  summary: ReportSummaryData;
  samples: ReportSample[];
  heuristics: HeuristicItem[];
  rescan: RescanInfo;
}

export type ExportJobStatus = "succeeded" | "failed" | "cancelled";

export interface ExportJobError {
  stage: string;
  code: string;
  message: string;
  retryable: boolean;
}

export interface ExportJobStats {
  files_written: number;
  total_hits: number;
  package_bytes: number;
  elapsed_ms: number;
}

export interface ExportJobResult {
  job_id: string;
  session_id: string;
  session_title?: string | null;
  job_name?: string | null;
  status: ExportJobStatus;
  job_dir?: string | null;
  error?: ExportJobError | null;
  report_summary?: RedactReport | null;
  stats: ExportJobStats;
}

export interface ExportBatchResult {
  batch_id: string;
  profile: Profile;
  out_dir: string;
  jobs: ExportJobResult[];
  started_at: string;
  elapsed_ms: number;
}

export type ExportStageName = "align" | "redact" | "pack" | "rescan";
export type StageState = "pending" | "running" | "done" | "failed";
export type JobState = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface ExportProgress {
  job_id: string;
  session_id: string;
  session_index: number;
  session_total: number;
  stage: ExportStageName;
  stage_state: StageState;
  stage_detail?: string | null;
  job_state: JobState;
  percent: number;
}

export interface ScanProgress {
  job_id: string;
  harness: string;
  root: string;
  done: number;
  total: number;
  current_label: string;
}

export interface ScanSummary {
  added: number;
  updated: number;
  unchanged: number;
  failed: number;
  total: number;
  cancelled: boolean;
}

export interface ScanDonePayload {
  job_id: string;
  summary: ScanSummary;
}

export interface StartScanResponse {
  job_id: string;
}

export interface StartExportResponse {
  batch_id: string;
  job_ids: string[];
}

export interface LexiconEntry {
  type: "exact" | "regex";
  content: string;
  label: "CLIENT" | "PROJECT" | "EMP_ID" | "INTERNAL";
  enabled: boolean;
}

export interface LexiconDto {
  path: string;
  exists: boolean;
  valid: boolean;
  error?: string | null;
  hash: string;
  hash_short: string;
  entries: LexiconEntry[];
  total: number;
  enabled: number;
  mtime?: string | null;
}

export interface CategoryDto {
  id: string;
  name: string;
  description: string;
  examples: string[];
}

export interface RulesetSummaryDto {
  ruleset_version: string;
  ruleset_raw_version: string;
  categories: CategoryDto[];
  rules_count: number;
  lexicon_hash: string;
  lexicon_hash_short: string;
  lexicon_entries: number;
  lexicon_enabled: number;
  lexicon_valid: boolean;
  lexicon_error?: string | null;
  lexicon_mtime?: string | null;
}

export interface ValidationIssueDto {
  index?: number | null;
  field: string;
  code: string;
  message: string;
}

export interface ParseLexiconResult {
  valid: boolean;
  entries: LexiconEntry[];
  error?: string | null;
  hash?: string | null;
  issues?: ValidationIssueDto[];
}

export interface ExportHistoryItem {
  time: string;
  session_id: string;
  session_title: string;
  job_id: string;
  job_dir?: string | null;
  profile: Profile;
  status: "succeeded" | "failed";
  ruleset_version: string;
  lexicon_hash: string;
  dir_exists: boolean;
  error?: string | null;
}

export interface ExportHistoryPage {
  total: number;
  limit: number;
  offset: number;
  entries: ExportHistoryItem[];
}

export interface HistoryEntry {
  time: string;
  session_id: string;
  session_title: string;
  job_id: string;
  job_dir?: string | null;
  profile: Profile;
  status: "succeeded" | "failed";
  ruleset_version: string;
  lexicon_hash: string;
  report: RedactReport;
  error?: string | null;
}

export interface ApiErrorShape {
  code: string;
  message: string;
  detail?: string;
  issues?: ValidationIssueDto[];
}

export class ApiError extends Error {
  code: string;
  detail?: string;
  issues?: ValidationIssueDto[];
  constructor(code: string, message: string, detail?: string, issues?: ValidationIssueDto[]) {
    super(message);
    this.name = "ApiError";
    this.code = code;
    this.detail = detail;
    this.issues = issues;
  }
}

function parseIssues(raw: unknown): ValidationIssueDto[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const out: ValidationIssueDto[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const o = item as Record<string, unknown>;
    out.push({
      index: typeof o.index === "number" ? o.index : null,
      field: typeof o.field === "string" ? o.field : "",
      code: typeof o.code === "string" ? o.code : "",
      message: typeof o.message === "string" ? o.message : "",
    });
  }
  return out.length > 0 ? out : undefined;
}

export function toApiError(raw: unknown): ApiError {
  if (raw instanceof ApiError) return raw;
  if (raw && typeof raw === "object") {
    const obj = raw as Record<string, unknown>;
    const code = typeof obj.code === "string" ? obj.code : "UNKNOWN";
    const message = typeof obj.message === "string" ? obj.message : "操作失败，请稍后重试";
    const detail = typeof obj.detail === "string" ? obj.detail : undefined;
    const issues = parseIssues(obj.issues);
    return new ApiError(code, message, detail, issues);
  }
  if (typeof raw === "string") return new ApiError("UNKNOWN", raw);
  return new ApiError("UNKNOWN", "操作失败，请稍后重试");
}

// 离线工作任务。TaskEdit 是唯一允许前端直接提交的草稿字段集。
export type MaterialRole = "input" | "output" | "answer";

export interface MaterialVersion {
  version_id: string;
  file_name: string;
  source_path: string;
  sha256: string;
  size: number;
  created_at: string;
  parent_id: string | null;
}

export interface MaterialUse {
  version_id: string;
  role: MaterialRole;
  file_name: string;
}

export interface TaskEdit {
  title: string;
  instruction: string;
  approach: string;
  answer_text: string;
  uses: MaterialUse[];
  step: number;
  pending_edits?: Record<number, string>;
}

export interface TraceLink {
  session_id: string;
  step_index: number;
  source_digest: string;
  adapter_version: string;
  step_digest: string;
}

export interface LinkEdit {
  links: TraceLink[];
  parent_id: string | null;
  dependencies: string[];
}

export interface SourceFile {
  path: string;
  path_key: string | null;
  write: boolean;
  status: "current" | "missing" | "unresolved";
  sha256: string | null;
  mtime_ms: number | null;
  matches: ("path" | "name" | "sha256")[];
}

export interface SourceStep {
  link: TraceLink;
  turn: number;
  kind: StepKind;
  text: string | null;
  tool_name: string | null;
  tool_call_id: string | null;
  ts: string | null;
  is_error: boolean | null;
  files: SourceFile[];
}

export interface SourceSession {
  session_id: string;
  title: string;
  problem: string | null;
  cache_key: string;
  source_digest?: string | null;
  steps: SourceStep[];
}

export interface Task extends TaskEdit {
  task_id: string;
  schema_version: number;
  revision: number;
  target: "work";
  versions: MaterialVersion[];
  trace_links: TraceLink[];
  parent_id?: string | null;
  dependencies?: string[];
  read_only: boolean;
  answer_stale: boolean;
  model_policy?: ModelPolicy;
  manual_fields?: string[];
  ai_drafts?: ModelDraft[];
}

export const MODEL_POLICIES = { manual: "纯手动", local: "仅限本机模型", allowed: "允许指定服务" };
export type ModelPolicy = keyof typeof MODEL_POLICIES;
export const MODEL_PURPOSES = {
  redact: "辅助脱敏", analyze: "分析历史", compose: "拟写草稿", capture: "甲方采集", evaluate: "评测",
};
export type ModelPurpose = keyof typeof MODEL_PURPOSES;
export type ReviewPurpose = Extract<ModelPurpose, "redact" | "analyze" | "compose">;

export function isLoopback(address: string) {
  const host = new URL(address).hostname;
  return /^127(?:\.\d+){3}$/.test(host) || host === "[::1]" || host === "localhost";
}

export interface ModelService {
  service_id: string;
  version: number;
  name: string;
  protocol: "openai" | "ollama";
  base_url: string;
  model: string;
  purposes: ModelPurpose[];
  destination: string;
  local_verified: boolean;
}

export type ModelServiceEdit = Omit<ModelService, "service_id" | "destination" | "local_verified"> & {
  service_id: string | null;
};

export interface CredentialRef {
  credential_id: string;
  service_id: string;
  service_version: number;
  alias: string;
  purposes: ModelPurpose[];
  session_only: boolean;
}

export type CredentialEdit = Omit<CredentialRef, "credential_id"> & { credential_id: string | null };

export interface ModelSettings {
  pending_removals?: number;
  revision: number;
  policy: ModelPolicy;
  services: ModelService[];
  credentials: CredentialRef[];
}

export interface ModelDraft {
  field: string;
  text: string;
  segment_ids: string[];
  model: string;
  source_labels?: string[];
  source_links?: TraceLink[];
  basis?: string;
  original?: string;
  confirmed?: boolean;
  evidence?: string;
}

export interface ModelSegment {
  segment_id: string;
  label: string;
  text: string;
  role?: string;
  // 仅限本机定位。外发选择只取 segment_id 和 text。
  source_text?: string | null;
  source_start?: number;
  document_id: string | null;
  row: number | null;
}

export interface ModelScope {
  scope_id: string;
  segments: ModelSegment[];
}

export interface ModelSelection {
  purpose: ReviewPurpose;
  service_id: string;
  service_version: number;
  credential_id: string | null;
  model: string;
  scope_id: string;
  pasted: string[];
  segments: Array<Pick<ModelSegment, "segment_id" | "text">>;
}

export interface ModelPreview {
  preview_id: string;
  expires_at: number;
  destination: string;
  model: string;
  credential_alias: string | null;
  requests: string[];
  local_checks: string[];
}

export interface ModelSuggestion {
  segment_id: string;
  original: string;
  replacement: string;
  reason: string;
}

export interface ModelCandidate {
  title: string;
  segment_ids: string[];
  owner: string;
  dependencies: string[];
  missing: string[];
  evidence: string;
}

export interface ModelResult {
  job_id: string;
  status: "running" | "succeeded" | "failed" | "cancelled" | "stale";
  sent: number;
  unknown: number;
  total: number;
  error: ApiErrorShape | null;
  suggestions: ModelSuggestion[];
  candidates: ModelCandidate[];
  drafts: ModelDraft[];
}

export interface ReviewDocument {
  id: string;
  label: string;
  original: string;
  text: string;
  suggestions: Array<{ id: string; original: string; replacement: string; rule_id: string; line: number }>;
}

export interface ReviewAttachment {
  version_id: string;
  file_name: string;
  sha256: string;
  manual: boolean;
  problem: string | null;
}

export interface MaterialReview {
  scope_id: string;
  rules_version: string;
  documents: ReviewDocument[];
  attachments: ReviewAttachment[];
  confirmed: boolean;
  can_undo: boolean;
  missing_input: boolean;
}

export type ReviewAction =
  | { kind: "replace"; fragment_ids: string[]; replacement: string | null }
  | { kind: "manual"; document_id: string; before: string; selected: string; replacement: string; all: boolean }
  | { kind: "undo" }
  | { kind: "confirm"; version_ids: string[]; business_checked: boolean };

export type DeliveryFormat = "directory" | "zip";

export interface DeliveryPreview {
  job_id: string;
  task_id: string;
  revision: number;
  package_name: string;
  format: DeliveryFormat;
  scope_id: string;
  entries: Array<{
    path: string;
    size: number;
    sha256: string;
    version_id: string | null;
    manual: boolean;
    text: string | null;
  }>;
}

export interface DeliveryResult {
  job_id: string;
  status: "running" | "succeeded" | "failed" | "cancelled";
  done: number;
  total: number;
  path: string | null;
  error: { code: string; message: string } | null;
}

export interface ExecutionModel {
  service_id: string;
  service_version: number;
  model: string;
  credential_id: string;
}

export interface AgentCapability {
  agent_id: string;
  name: string;
  version: string;
  workspace_root: string;
  interactive: boolean;
  automatic: boolean;
  full_access: boolean;
  model_address: boolean;
  new_session: boolean;
  native_jsonl: boolean;
  authentication: string;
  reason: string | null;
}

export interface CaptureSource {
  digest: string;
  files: string[];
  excluded: string[];
  git_status: string | null;
}

export interface CaptureRequest extends ExecutionModel {
  task_id: string;
  revision: number;
  attempt_id: string;
  agent_id: string;
  rerun_from: string | null;
  source_dir: string | null;
  source_digest: string | null;
}

export type CaptureAction = "collect" | "confirm" | "cancel";

export interface CaptureTemplate {
  include_input: boolean;
  include_instruction: boolean;
  include_output: boolean;
  include_patch: boolean;
  require_output: boolean;
  require_patch: boolean;
}

export interface NativeTrace {
  name: string;
  session_id: string;
  model: string;
  size: number;
  sha256: string;
  warnings: string[];
  content: string;
}

export interface CaptureDiff {
  git: boolean;
  changes: Array<{ path: string; kind: "added" | "modified" | "deleted"; size: number; sha256: string | null }>;
  patch: string | null;
  warnings: string[];
}

export interface CaptureStatus {
  task_id: string;
  revision: number;
  attempt_id: string;
  agent_id: string;
  version: string;
  model: string;
  destination: string;
  workspace: string;
  source_dir: string | null;
  git_status: string | null;
  status: "preparing" | "running" | "collecting" | "review" | "ready" | "failed" | "cancelled" | "blocked";
  error: ApiErrorShape | null;
  candidates: Array<{ candidate_id: string; name: string }>;
  trace: NativeTrace | null;
  diff: CaptureDiff | null;
}

export interface HarborBuild {
  task_id: string;
  revision: number;
  version_id: string;
  output_name: string;
  requirement: string;
  weight: 100;
  previous_digest: string | null;
}

export interface HarborFile {
  path: string;
  size: number;
  sha256: string;
  content: string | null;
  editable: boolean;
}

export interface HarborTask {
  task_id: string;
  version_id: string;
  output_name: string;
  requirement: string;
  digest: string;
  directory: string;
  files: HarborFile[];
  stale_reason: string | null;
}

export interface HarborProbe {
  available: boolean;
  version: string;
  image: string;
  docker: string;
  reason: string | null;
}

export interface HarborEvaluation extends ExecutionModel {
  task_id: string;
  digest: string;
  image: string;
  agent_id: "terminus-2";
}

export interface HarborTrial {
  agent: string;
  trial_name: string;
  reward: number;
  input_tokens: number | null;
  output_tokens: number | null;
  duration_ms: number;
}

export interface HarborRun {
  task_id: string;
  job_id: string;
  digest: string;
  image: string;
  version: string;
  started_at: string;
  directory: string;
  stage: "lint" | "oracle" | "nop" | "wrong" | "evaluation";
  duration_ms: number;
  status: "running" | "passed" | "failed" | "cancelled" | "stale";
  evaluation: boolean;
  model: string | null;
  destination: string | null;
  error: ApiErrorShape | null;
  trials: HarborTrial[];
}
