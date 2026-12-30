import { harnesses } from "../utils/harnesses";
// Mock 数据源：VITE_USE_MOCK=true 时与真实 IPC 契约保持一致，供 6 个页面离线开发与演示。
import {
  ApiError,
  isLoopback,
  type AboutDto,
  type AppSettings,
  type CollectedFile,
  type ExportBatchResult,
  type ExportJobResult,
  type ExportHistoryPage,
  type ExportProgress,
  type ExportRequest,
  type GitInfo,
  type HistoryEntry,
  type IndexQuery,
  type LexiconDto,
  type LexiconEntry,
  type ParseLexiconResult,
  type PreflightDto,
  type RulesetSummaryDto,
  type RunIR,
  type ScanDonePayload,
  type ScanProgress,
  type SessionEntry,
  type SessionListDto,
  type SessionGitDto,
  type SessionRunDto,
  type SessionSourceInfo,
  type SourceProbeDto,
  type StartExportResponse,
  type StartScanResponse,
  type Step,
  type TestSourceResult,
  type ValidationIssueDto,
  type Task, type TaskEdit, type MaterialRole,
  type LinkEdit, type SourceSession, type SourceFile, type TraceLink, type ModelDraft,
  type ModelSettings, type ModelPolicy, type ModelServiceEdit, type CredentialEdit,
  type ReviewPurpose, type ModelScope, type ModelSelection, type ModelPreview, type ModelResult,
  type MaterialReview, type ReviewAction, type DeliveryFormat, type DeliveryPreview, type DeliveryResult,
  type ExecutionModel, type AgentCapability, type CaptureAction, type CaptureRequest, type CaptureSource,
  type CaptureStatus, type CaptureTemplate,
  type HarborBuild, type HarborEvaluation, type HarborFile, type HarborProbe, type HarborRun, type HarborTask,
} from "./types";

const NOW = Date.now();
const isoAgo = (ms: number) => new Date(NOW - ms).toISOString();
const MIN = 60 * 1000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

const MOCK_LEXICON: LexiconEntry[] = [
  { type: "exact", content: "星海银行", label: "CLIENT", enabled: true },
  { type: "exact", content: "Project Aurora", label: "PROJECT", enabled: true },
  { type: "exact", content: "灵图内部", label: "INTERNAL", enabled: true },
  { type: "regex", content: "EMP-[0-9]{5}", label: "EMP_ID", enabled: true },
  { type: "regex", content: "(?i)workmind-internal", label: "PROJECT", enabled: false },
  { type: "exact", content: "青禾计划", label: "PROJECT", enabled: true },
];

const MOCK_RULESET_VERSION = "v1.3.0";
const MOCK_RULESET_RAW = "1.3.0";

function hex64(seed: string): string {
  let out = "";
  let h = 5381;
  for (let i = 0; i < seed.length; i++) h = ((h << 5) + h + seed.charCodeAt(i)) >>> 0;
  for (let i = 0; i < 64; i++) {
    h = (h * 1664525 + 1013904223) >>> 0;
    out += "0123456789abcdef"[(h >>> 24) % 16];
  }
  return out;
}

function jobHash8(seed: string): string {
  let h = 5381;
  for (let i = 0; i < seed.length; i++) h = ((h << 5) + h + seed.charCodeAt(i)) >>> 0;
  let s = "";
  for (let i = 0; i < 8; i++) {
    h = (h * 1664525 + 1013904223) >>> 0;
    s += "0123456789abcdef"[(h >>> 28) % 16];
  }
  return s;
}

function mkStep(index: number, kind: Step["kind"], patch: Partial<Step> = {}): Step {
  return { index, kind, extensions: {}, ...patch };
}

function buildRichSteps(): Step[] {
  const t0 = NOW - 2 * HOUR;
  const at = (sec: number) => new Date(t0 + sec * 1000).toISOString();
  const longAssistant =
    "已修复并验证：候选窗口放宽到 max(topK × 3, 30)，重排改由 qwen3-rerank 选出最终的 10 条。RagServiceTest 5 项全部通过，30 / 31 口径恢复达标。" +
    "（以下为超长说明，用于验证超过 4000 字符时的折叠与展开行为。）" +
    "排查过程回顾：".repeat(1) +
    "先核对混合检索的候选集大小，再确认截断发生在 rerank 之前，最后把窗口放宽并补充回归测试。".repeat(70);
  return [
    mkStep(0, "user", {
      ts: at(11),
      text: "为什么 RAG 还是只召回了 30 / 31 条？把 qwen3-rerank 接进重排，topK 固定 10，别再在 rerank 之前就把候选截断到 topK 了。",
    }),
    mkStep(1, "reasoning", {
      ts: at(15),
      text: "先确认召回链路：向量 + BM25 混合检索 → 候选集 → rerank → 取 topK。掉了 1 条，很可能是候选集在进入 rerank 之前就被 subList(0, topK) 截断了。",
    }),
    mkStep(2, "tool_call", {
      ts: at(36),
      tool_call_id: "c1",
      tool_name: "Grep",
      args: { pattern: "hybridSearch|rerank|subList", path: "src/main/java/com/workmind/rag" },
    }),
    mkStep(3, "tool_result", {
      ts: at(37),
      tool_call_id: "c1",
      tool_name: "Grep",
      duration_ms: 32,
      is_error: false,
      result:
        "RagService.java:118  List<Chunk> candidates = hybridSearch(query, topK);\nRagService.java:131  List<Chunk> top = candidates.subList(0, topK);\nRerankClient.java:24  public List<Chunk> rerank(String query, List<Chunk> docs, int topK)",
    }),
    mkStep(4, "tool_call", {
      ts: at(41),
      tool_call_id: "c2",
      tool_name: "Read",
      args: { file_path: "src/main/java/com/workmind/rag/RagService.java", offset: 112, limit: 28 },
    }),
    mkStep(5, "tool_result", {
      ts: at(42),
      tool_call_id: "c2",
      tool_name: "Read",
      duration_ms: 14,
      is_error: false,
      result:
        "126  List<Chunk> candidates = hybridSearch(query, topK);\n127\n128  // 候选窗口被截断，第 31 条无法进入重排\n131  List<Chunk> top = candidates.subList(0, topK);\n132  return top;",
    }),
    mkStep(6, "assistant", {
      ts: at(58),
      text: "定位到了。第 131 行在送入 rerank 之前就把候选截成了 topK，第 31 条永远进不了重排。我把候选窗口放宽到 max(topK × 3, 30)，再由 qwen3-rerank 选出最终的 10 条。",
    }),
    mkStep(7, "tool_call", {
      ts: at(72),
      tool_call_id: "c3",
      tool_name: "Edit",
      args: {
        file_path: "src/main/java/com/workmind/rag/RagService.java",
        old_string: "candidates.subList(0, topK)",
        new_string: "candidates.subList(0, Math.max(topK * 3, 30))",
      },
    }),
    mkStep(8, "tool_result", {
      ts: at(73),
      tool_call_id: "c3",
      tool_name: "Edit",
      duration_ms: 9,
      is_error: false,
      result: "已修改 · +1 −1",
    }),
    mkStep(9, "tool_call", {
      ts: at(200),
      tool_call_id: "c4",
      tool_name: "Bash",
      args: { command: "mvn -q test -Dtest=RagServiceTest", timeout: 120000 },
    }),
    mkStep(10, "tool_result", {
      ts: at(208),
      tool_call_id: "c4",
      tool_name: "Bash",
      duration_ms: 8200,
      is_error: true,
      result: "[ERROR] Tests run: 5, Failures: 1, Errors: 0\n[ERROR]   RagServiceTest.shouldRerankBeforeCutoff:143\n[ERROR]     expected: <10> but was: <31>",
    }),
    mkStep(11, "tool_call", {
      ts: at(220),
      tool_call_id: "c5",
      tool_name: "Edit",
      args: {
        file_path: "src/main/java/com/workmind/rag/RagService.java",
        old_string: "return top;",
        new_string: "return rerankClient.rerank(query, pool, topK);",
      },
    }),
    mkStep(12, "tool_result", {
      ts: at(221),
      tool_call_id: "c5",
      tool_name: "Edit",
      duration_ms: 11,
      is_error: false,
      result: "已修改 · +1 −1",
    }),
    mkStep(13, "tool_call", {
      ts: at(300),
      tool_call_id: "c6",
      tool_name: "Bash",
      args: { command: "mvn -q test -Dtest=RagServiceTest", timeout: 120000 },
    }),
    mkStep(14, "tool_result", {
      ts: at(318),
      tool_call_id: "c6",
      tool_name: "Bash",
      duration_ms: 18400,
      is_error: false,
      result: "[INFO] Tests run: 5, Failures: 0, Errors: 0, Skipped: 0\n[INFO] BUILD SUCCESS  (18.4 s)",
    }),
    mkStep(15, "assistant", { ts: at(342), text: longAssistant }),
    mkStep(16, "system", { ts: at(343), text: "会话自动保存完成（本地缓存，未上传）。" }),
    mkStep(17, "unknown", {
      ts: at(344),
      raw_type: "telemetry",
      extensions: { raw: { type: "telemetry", payload: '<img src=x onerror="alert(1)"> <script>alert(1)</script>' } },
    }),
  ];
}

function buildSimpleRun(
  id: string,
  harness: string,
  project: string,
  title: string,
  assistant: string,
  startedAt: string,
  toolName: string,
  toolArgs: Record<string, unknown>,
  model = "deepseek-v3.2",
): RunIR {
  const t = new Date(startedAt).getTime();
  const at = (s: number) => new Date(t + s * 1000).toISOString();
  const steps: Step[] = [
    mkStep(0, "user", { ts: at(0), text: title }),
    mkStep(1, "tool_call", { ts: at(5), tool_call_id: "t1", tool_name: toolName, args: toolArgs }),
    mkStep(2, "tool_result", { ts: at(6), tool_call_id: "t1", tool_name: toolName, duration_ms: 21, is_error: false, result: "ok" }),
    mkStep(3, "assistant", { ts: at(12), text: assistant }),
  ];
  return {
    schema_version: 1,
    id,
    harness,
    adapter_id: harness,
    adapter_version: harness === "dsh" ? "1.0.0" : "0.1.0",
    model,
    started_at: startedAt,
    ended_at: at(20),
    cwd: `D:/mock/projects/${project}`,
    source: { path: `D:/mock/sources/${id}.jsonl`, adapter_version: "1.0.0", status: "parsed" },
    steps,
    files: [],
    extensions: {},
  };
}

interface MockRecord {
  entry: SessionEntry;
  run?: RunIR;
  collected: CollectedFile[];
  unresolved: string[];
  sourceInfo: SessionSourceInfo;
  /** 未关联 Git 时的原因码（供详情页降级提示） */
  gitReason?: string;
}

function mkEntry(partial: Partial<SessionEntry> & Pick<SessionEntry, "id" | "harness" | "title" | "status" | "started_at">): SessionEntry {
  return {
    summary: "",
    source_path: `D:/mock/sources/${partial.id}.jsonl`,
    duration_ms: null,
    step_count: null,
    tool_call_count: null,
    error: null,
    cache_key: `mock-${partial.id}`,
    archived_reason: null,
    archived_file_count: null,
    ...partial,
  };
}

function mkCollected(partial: Partial<CollectedFile> & Pick<CollectedFile, "path" | "role">): CollectedFile {
  return {
    rel_path: null,
    exists: true,
    size: 1024,
    mtime_ms: NOW - DAY,
    sha256: hex64(partial.path),
    mime: "text/plain",
    read_error: null,
    ...partial,
  };
}

// Mock Git 对齐结果：2 条提交 + 2 个文本 diff（含用于验证转义安全的 HTML 注入串与 \ No newline 标记）。
function buildMockGit(): GitInfo {
  const t1 = isoAgo(2 * HOUR + 15 * MIN);
  const t2 = isoAgo(2 * HOUR + 5 * MIN);
  const sha1 = "3f9c2a7b1d4e5f60718293a4b5c6d7e8f9012345";
  const sha2 = "8b1e4d7c2a9f305162738495a6b7c8d9e0f12345";
  const base = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
  const patch1 = [
    "diff --git a/src/main/java/com/workmind/rag/RagService.java b/src/main/java/com/workmind/rag/RagService.java",
    "index 3a1f2b4..7c9d0e1 100644",
    "--- a/src/main/java/com/workmind/rag/RagService.java",
    "+++ b/src/main/java/com/workmind/rag/RagService.java",
    "@@ -116,7 +116,12 @@ public class RagService {",
    "     public List<Chunk> retrieve(String query) {",
    "-        List<Chunk> candidates = hybridSearch(query, topK);",
    "-        List<Chunk> top = candidates.subList(0, topK);",
    "-        return top;",
    "+        int window = Math.max(topK * 3, 30);",
    "+        List<Chunk> candidates = hybridSearch(query, window);",
    "+        // 备注：<img src=x onerror=alert(1)> 仅作纯文本展示，不应被执行",
    "+        List<Chunk> top = rerankClient.rerank(query, candidates, topK);",
    "+        return top;",
    "     }",
    " }",
  ].join("\n");
  const patch2 = [
    "diff --git a/src/test/java/com/workmind/rag/RagServiceTest.java b/src/test/java/com/workmind/rag/RagServiceTest.java",
    "index 9b8c7d6..1a2b3c4 100644",
    "--- a/src/test/java/com/workmind/rag/RagServiceTest.java",
    "+++ b/src/test/java/com/workmind/rag/RagServiceTest.java",
    "@@ -40,4 +40,7 @@ class RagServiceTest {",
    "     @Test",
    "     void rerankKeepsTopK() {",
    "-        assertEquals(9, service.retrieve(\"q\").size());",
    "+        assertEquals(10, service.retrieve(\"q\").size());",
    "+        verify(rerankClient).rerank(anyString(), anyList(), eq(10));",
    "     }",
    " }",
    "\\ No newline at end of file",
  ].join("\n");
  return {
    base_sha: base,
    head_sha: sha2,
    commits: [
      { sha: sha1, short_sha: sha1.slice(0, 7), time: t1, message: "refactor(rag): 抽出 rerank 调用入口" },
      { sha: sha2, short_sha: sha2.slice(0, 7), time: t2, message: "fix(rag): 候选窗口放宽到 max(topK×3, 30) 并接入 qwen3-rerank" },
    ],
    diff_refs: [
      { path: "src/main/java/com/workmind/rag/RagService.java", additions: 5, deletions: 3, patch: patch1 },
      { path: "src/test/java/com/workmind/rag/RagServiceTest.java", additions: 2, deletions: 1, patch: patch2 },
    ],
  };
}

const RICH_STEPS = buildRichSteps();
const RICH_RUN: RunIR = {
  schema_version: 1,
  id: "dsh:ws-alpha/rag-rerank/session.jsonl",
  harness: "dsh",
  adapter_id: "dsh",
  adapter_version: "1.0.0",
  model: "deepseek-v3.2",
  started_at: isoAgo(2 * HOUR + 20 * MIN),
  ended_at: isoAgo(2 * HOUR),
  cwd: "D:/mock/projects/workmind",
  source: { path: "D:/mock/sources/ws-alpha/rag-rerank/session.jsonl", adapter_version: "1.0.0", status: "parsed" },
  steps: RICH_STEPS,
  files: [],
  git: buildMockGit(),
  extensions: {},
};

const RECORDS: MockRecord[] = [];
function addRecord(rec: MockRecord) {
  rec.entry.cwd = rec.run?.cwd;
  RECORDS.push(rec);
}

// 1. rich parsed DSH session
addRecord({
  entry: mkEntry({
    id: RICH_RUN.id,
    harness: "dsh",
    title: "为 workmind 接入 qwen3-rerank 重排",
    summary: "排查 topK=10 召回丢失，补齐混合检索后的重排链路",
    started_at: RICH_RUN.started_at ?? null,
    ended_at: RICH_RUN.ended_at ?? null,
    duration_ms: 20 * MIN,
    step_count: RICH_STEPS.length,
    tool_call_count: 6,
    status: "parsed",
  }),
  run: RICH_RUN,
  collected: [
    mkCollected({ path: "D:/mock/projects/workmind/src/main/java/com/workmind/rag/RagService.java", rel_path: "src/main/java/com/workmind/rag/RagService.java", role: "output", size: 8600, mime: "text/plain" }),
    mkCollected({ path: "D:/mock/projects/workmind/src/test/java/com/workmind/rag/RagServiceTest.java", rel_path: "src/test/java/com/workmind/rag/RagServiceTest.java", role: "output", size: 5200 }),
    mkCollected({ path: "D:/mock/projects/workmind/docs/adr/ADR-qwen3-rerank.md", rel_path: "docs/adr/ADR-qwen3-rerank.md", role: "input", size: 4700 }),
    mkCollected({ path: "D:/mock/projects/workmind/assets/screenshot.png", rel_path: "assets/screenshot.png", role: "attachment", size: 184320, mime: "image/png" }),
    mkCollected({ path: "D:/mock/projects/workmind/src/legacy/OldService.java", rel_path: "src/legacy/OldService.java", role: "input", exists: false, size: null, sha256: null }),
    mkCollected({ path: "D:/mock/projects/workmind/docs/notes.md", rel_path: "docs/notes.md", role: "input", size: 2100, read_error: "权限不足，无法读取", mime: "text/markdown" }),
  ],
  unresolved: [],
  sourceInfo: {
    session_id: RICH_RUN.id,
    source_path: RICH_RUN.source.path,
    source_dir: "D:/mock/sources/ws-alpha/rag-rerank",
    cwd: RICH_RUN.cwd,
    exists: true,
    harness: "dsh",
    open_dir: RICH_RUN.cwd ?? "D:/mock/sources/ws-alpha/rag-rerank",
  },
});

// 2. DSH parsed with long args (>20 lines)
const run502 = buildSimpleRun(
  "dsh:ws-alpha/prism-502/session.jsonl",
  "dsh",
  "lingtu",
  "排查灵图 Prism 上游模型同步 502",
  "核对网关超时与渠道重试策略，确认是上游渠道限流导致。",
  isoAgo(2 * DAY + 40 * MIN),
  "Edit",
  {
    file_path: "src/main/java/com/lingtu/prism/ChannelSyncService.java",
    patch: Array.from({ length: 26 }, (_, i) => `+ line ${i + 1}: retryPolicy.setMaxAttempts(${i + 1});`).join("\n"),
    extra: { lines: Array.from({ length: 22 }, (_, i) => i) },
  },
  "deepseek-v3.2",
);
addRecord({
  entry: mkEntry({
    id: run502.id,
    harness: "dsh",
    title: "排查灵图 Prism 上游模型同步 502",
    summary: "网关超时与渠道重试策略核对",
    started_at: run502.started_at ?? null,
    ended_at: run502.ended_at ?? null,
    duration_ms: 18 * MIN,
    step_count: run502.steps.length,
    tool_call_count: 1,
    status: "parsed",
  }),
  run: run502,
  collected: [mkCollected({ path: "D:/mock/projects/lingtu/src/main/java/com/lingtu/prism/ChannelSyncService.java", rel_path: "src/main/java/com/lingtu/prism/ChannelSyncService.java", role: "output", size: 6400 })],
  unresolved: [],
  gitReason: "no_commits_matched",
  sourceInfo: { session_id: run502.id, source_path: run502.source.path, source_dir: "D:/mock/sources/ws-alpha/prism-502", cwd: run502.cwd, exists: true, harness: "dsh", open_dir: run502.cwd ?? "" },
});

// 3. WorkBuddy parsed
const runAichat = buildSimpleRun(
  "wb:memory-channel/session.jsonl",
  "workbuddy",
  "aichat",
  "重构 aichat 长期记忆读取通道",
  "拆分 P1 读取与 P2 写入的边界，补齐读取回退策略。",
  isoAgo(5 * DAY),
  "Read",
  { file_path: "src/main/java/com/aichat/memory/MemoryReader.java" },
  "qwen3-max",
);
addRecord({
  entry: mkEntry({
    id: runAichat.id,
    harness: "workbuddy",
    title: "重构 aichat 长期记忆读取通道",
    summary: "拆分 P1 读取与 P2 写入的边界",
    started_at: runAichat.started_at ?? null,
    ended_at: runAichat.ended_at ?? null,
    duration_ms: 47 * MIN + 52 * 1000,
    step_count: runAichat.steps.length,
    tool_call_count: 1,
    status: "parsed",
  }),
  run: runAichat,
  collected: [mkCollected({ path: "D:/mock/projects/aichat/src/main/java/com/aichat/memory/MemoryReader.java", rel_path: "src/main/java/com/aichat/memory/MemoryReader.java", role: "input", size: 3200 })],
  unresolved: [],
  sourceInfo: { session_id: runAichat.id, source_path: runAichat.source.path, source_dir: "D:/mock/sources/wb-memory", cwd: runAichat.cwd, exists: true, harness: "workbuddy", open_dir: runAichat.cwd ?? "" },
});

// 4. WorkBuddy archived
addRecord({
  entry: mkEntry({
    id: "wb:archive-notes/session.json",
    harness: "workbuddy",
    title: "整理 12 月标注批次提示词",
    summary: "原始归档，未识别到结构化步骤",
    started_at: isoAgo(12 * DAY),
    ended_at: isoAgo(12 * DAY - 6 * MIN),
    status: "archived",
    error: null,
    archived_reason: "未识别到受支持的结构化消息格式",
    archived_file_count: 3,
  }),
  collected: [
    mkCollected({ path: "D:/mock/archive/archive-notes/session.json", rel_path: "session.json", role: "workspace", size: 20480, mime: "application/json" }),
    mkCollected({ path: "D:/mock/archive/archive-notes/notes.md", rel_path: "notes.md", role: "workspace", size: 1240, mime: "text/markdown" }),
    mkCollected({ path: "D:/mock/archive/archive-notes/restricted.log", rel_path: "restricted.log", role: "workspace", size: 58, mime: "text/plain", sha256: null, read_error: "读取失败：拒绝访问" }),
  ],
  unresolved: [],
  sourceInfo: {
    session_id: "wb:archive-notes/session.json",
    source_path: "D:/mock/archive/archive-notes/session.json",
    source_dir: "D:/mock/archive/archive-notes",
    exists: true,
    harness: "workbuddy",
    open_dir: "D:/mock/archive/archive-notes",
  },
});

// 5. DSH parsed older
const runGsb = buildSimpleRun(
  "dsh:ws-beta/gsb-prompts/session.jsonl",
  "dsh",
  "gsb",
  "为 gsb 标注平台生成批量提示词",
  "新增随机类型与 20 条批量生成，输出保持纯文本。",
  isoAgo(20 * DAY),
  "Write",
  { file_path: "prompts/batch-template.txt" },
);
addRecord({
  entry: mkEntry({
    id: runGsb.id,
    harness: "dsh",
    title: "为 gsb 标注平台生成批量提示词",
    summary: "新增随机类型与 20 条批量生成",
    started_at: runGsb.started_at ?? null,
    ended_at: runGsb.ended_at ?? null,
    duration_ms: 25 * MIN + 41 * 1000,
    step_count: runGsb.steps.length,
    tool_call_count: 1,
    status: "parsed",
  }),
  run: runGsb,
  collected: [mkCollected({ path: "D:/mock/projects/gsb/prompts/batch-template.txt", rel_path: "prompts/batch-template.txt", role: "output", size: 900 })],
  unresolved: [],
  sourceInfo: { session_id: runGsb.id, source_path: runGsb.source.path, source_dir: "D:/mock/sources/ws-beta/gsb-prompts", cwd: runGsb.cwd, exists: true, harness: "dsh", open_dir: runGsb.cwd ?? "" },
});

// 6. WorkBuddy failed
addRecord({
  entry: mkEntry({
    id: "wb:interview-db/session.jsonl",
    harness: "workbuddy",
    title: "初始化 interview_agent 数据库",
    summary: "Flyway 迁移在 V3 中断，JSON 截断",
    started_at: isoAgo(45 * DAY),
    ended_at: isoAgo(45 * DAY - 2 * MIN),
    status: "failed",
    error: "第 18 行 JSON 解析失败：expected ',' or '}' at line 18 column 42",
  }),
  collected: [],
  unresolved: [],
  sourceInfo: {
    session_id: "wb:interview-db/session.jsonl",
    source_path: "D:/mock/sources/wb/interview-db/session.jsonl",
    source_dir: "D:/mock/sources/wb/interview-db",
    exists: true,
    harness: "workbuddy",
    open_dir: "D:/mock/sources/wb/interview-db",
  },
});

// 7. DSH parsed old (beyond 90 days)
const runInterview = buildSimpleRun(
  "dsh:ws-alpha/interview-jdprep/session.jsonl",
  "dsh",
  "InterviewAgent",
  "InterviewAgent JdPrep 页面联调",
  "语音面试与间隔复习视图联调通过。",
  isoAgo(100 * DAY),
  "Read",
  { file_path: "web/src/views/JdPrep.vue" },
);
addRecord({
  entry: mkEntry({
    id: runInterview.id,
    harness: "dsh",
    title: "InterviewAgent JdPrep 页面联调",
    summary: "语音面试与间隔复习视图",
    started_at: runInterview.started_at ?? null,
    ended_at: runInterview.ended_at ?? null,
    duration_ms: 38 * MIN,
    step_count: runInterview.steps.length,
    tool_call_count: 1,
    status: "parsed",
  }),
  run: runInterview,
  collected: [mkCollected({ path: "D:/mock/projects/InterviewAgent/web/src/views/JdPrep.vue", rel_path: "web/src/views/JdPrep.vue", role: "input", size: 4100 })],
  unresolved: [],
  sourceInfo: { session_id: runInterview.id, source_path: runInterview.source.path, source_dir: "D:/mock/sources/ws-alpha/interview-jdprep", cwd: runInterview.cwd, exists: true, harness: "dsh", open_dir: runInterview.cwd ?? "" },
});

// 8. WorkBuddy archived 2
addRecord({
  entry: mkEntry({
    id: "wb:old-script-archive/session.json",
    harness: "workbuddy",
    title: "归档：旧版口播脚本草稿",
    summary: "原始归档，未识别到结构化步骤",
    started_at: isoAgo(33 * DAY),
    ended_at: isoAgo(33 * DAY - 3 * MIN),
    status: "archived",
    error: null,
    archived_reason: "未识别到受支持的结构化消息格式",
    archived_file_count: 0,
  }),
  collected: [],
  unresolved: [],
  sourceInfo: {
    session_id: "wb:old-script-archive/session.json",
    source_path: "D:/mock/archive/old-script-archive/session.json",
    source_dir: "D:/mock/archive/old-script-archive",
    exists: true,
    harness: "workbuddy",
    open_dir: "D:/mock/archive/old-script-archive",
  },
});

// 9. DSH parsed recent (qwen keyword)
const runEval = buildSimpleRun(
  "dsh:ws-beta/qwen-eval/session.jsonl",
  "dsh",
  "workmind",
  "整理 qwen 检索评估基线",
  "固定 30 / 31 口径，补全召回率与重排对比表。",
  isoAgo(4 * HOUR),
  "Bash",
  { command: "python eval.py --topk 10" },
);
addRecord({
  entry: mkEntry({
    id: runEval.id,
    harness: "dsh",
    title: "整理 qwen 检索评估基线",
    summary: "30 / 31 口径召回率与重排对比",
    started_at: runEval.started_at ?? null,
    ended_at: runEval.ended_at ?? null,
    duration_ms: 9 * MIN,
    step_count: runEval.steps.length,
    tool_call_count: 1,
    status: "parsed",
  }),
  run: runEval,
  collected: [],
  unresolved: ["eval/reports/latest.json"],
  sourceInfo: { session_id: runEval.id, source_path: runEval.source.path, source_dir: "D:/mock/sources/ws-beta/qwen-eval", cwd: runEval.cwd, exists: true, harness: "dsh", open_dir: runEval.cwd ?? "" },
});

// ---------------- 可变 mock 状态 ----------------

let scanned = false;
let mockSettings: AppSettings = {
  schema_version: 1,
  theme: "system",
  dsh_root: "D:/MockHome/.dsh",
  workbuddy_root: "D:/MockHome/.workbuddy",
  big_file_threshold: "10MB",
  binary_policy: "metadata_only",
  git_padding_minutes: 10,
  default_profile: "annotation",
  out_dir: null,
};
let mockLexicon: LexiconEntry[] = MOCK_LEXICON.map((e) => ({ ...e }));
let mockLexiconMtime: string | null = "2026-12-23 18:20";
let mockOutDir = "D:/TraceLedger/exports";
let mockDirIndex = 0;
const mockDirs = ["D:/TraceLedger/exports", "D:/TraceLedger/exports/batch-2", "D:/TraceLedger/exports/batch-3"];

const scanListeners = new Set<(p: ScanProgress) => void>();
const scanDoneListeners = new Set<(p: ScanDonePayload) => void>();
const exportListeners = new Set<(p: ExportProgress) => void>();

const activeTimers: number[] = [];
let activeScan: { job_id: string; cancelled: boolean } | null = null;

function hasLocalFlag(key: string): boolean {
  try {
    return typeof localStorage !== "undefined" && localStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}

function clearLocalFlag(key: string) {
  try {
    if (typeof localStorage !== "undefined") localStorage.removeItem(key);
  } catch {
    // 忽略
  }
}

function noSourcesMode(): boolean {
  return hasLocalFlag("tl-mock-no-sources");
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function sessionVisible(): MockRecord[] {
  return noSourcesMode() ? [] : RECORDS;
}

function getRecordOrThrow(id: string): MockRecord {
  const rec = sessionVisible().find((r) => r.entry.id === id);
  if (!rec) throw new ApiError("SESSION_NOT_FOUND", `会话不存在：${id}`);
  return rec;
}

// ---------------- 设置 / 来源 ----------------

export async function mockGetSettings(): Promise<AppSettings> {
  return { ...mockSettings };
}

export async function mockUpdateSettings(patch: Record<string, unknown>): Promise<AppSettings> {
  if (hasLocalFlag("tl-mock-fail-next-settings")) {
    clearLocalFlag("tl-mock-fail-next-settings");
    throw new ApiError("SETTINGS_SAVE_FAILED", "设置保存失败：配置文件不可写");
  }
  const next: AppSettings = { ...mockSettings, ...(patch as Partial<AppSettings>) };
  if (next.git_padding_minutes > 30) next.git_padding_minutes = 30;
  if (next.git_padding_minutes < 0) next.git_padding_minutes = 0;
  mockSettings = next;
  return { ...mockSettings };
}

export async function mockProbeSources(): Promise<SourceProbeDto[]> {
  await sleep(260);
  return harnesses.map(({ id: harness, root: defaultRoot }) => {
    const configured = mockSettings[`${harness}_root`];
    const root = configured || defaultRoot.replace("~", "D:/MockHome");
    const records = noSourcesMode() ? [] : RECORDS.filter((r) => r.entry.harness === harness);
    return {
      harness, root, roots: [root], root_source: configured ? "settings" : "default",
      status: records.length ? "found" : "not_found",
      session_count: records.length,
      archived_count: records.filter((r) => r.entry.status === "archived").length,
      failed_count: records.filter((r) => r.entry.status === "failed").length,
      reason: null,
      from_index: scanned && records.length > 0,
    };
  });
}

export async function mockTestSource(harness: string, path: string): Promise<TestSourceResult> {
  await sleep(120);
  const input = path.trim();
  const notFound: TestSourceResult = {
    probe: { harness, root: path, status: { status: "not_found" } },
    session_count: 0,
  };
  if (!input) return notFound;
  const lower = input.toLowerCase();
  if (/(not[-_ ]?exist|nope|missing|不存在|找不到)/.test(lower)) return notFound;
  if (/\.(txt|json|md|yaml|yml|jsonl)$/.test(lower)) {
    return {
      probe: { harness, root: path, status: { status: "unreadable", reason: "所选路径不是目录" } },
      session_count: 0,
    };
  }
  if (/(empty|空)/.test(lower)) {
    return { probe: { harness, root: path, status: { status: "empty" } }, session_count: 0 };
  }
  const count = RECORDS.filter((r) => r.entry.harness === harness).length;
  return {
    probe: { harness, root: path, status: { status: "found", session_count: count } },
    session_count: count,
  };
}

export async function mockGetAbout(): Promise<AboutDto> {
  const lx = mockLexicon;
  const hash = hex64(JSON.stringify(lx));
  return {
    app_version: "0.1.1",
    product_name: "轨迹账本",
    ruleset_version: MOCK_RULESET_VERSION,
    lexicon_hash: hash,
    lexicon_hash_short: `${hash.slice(0, 4)}…${hash.slice(-4)}`,
    lexicon_entries: lx.length,
    lexicon_enabled: lx.filter((e) => e.enabled).length,
    offline_note: "无账号 · 无云同步 · 无遥测 · 默认本地处理，使用外部模型前按次确认。",
  };
}

// ---------------- 扫描 / 索引 ----------------

export async function mockStartScan(): Promise<StartScanResponse> {
  if (activeScan) throw new ApiError("SCAN_BUSY", "已有扫描任务正在进行");
  const job_id = `mock-scan-${Date.now()}`;
  activeScan = { job_id, cancelled: false };
  const first = !scanned;
  const sources = [
    { harness: "dsh", root: "D:/MockHome/.dsh", total: 5 },
    { harness: "workbuddy", root: "D:/MockHome/.workbuddy", total: 4 },
  ];
  let done = 0;
  const total = first ? 9 : 4;
  let step = 0;
  const tick = () => {
    if (!activeScan || activeScan.job_id !== job_id) return;
    if (activeScan.cancelled) {
      const summary = { added: 0, updated: 0, unchanged: 0, failed: 0, total, cancelled: true };
      activeScan = null;
      scanDoneListeners.forEach((cb) => cb({ job_id, summary }));
      return;
    }
    if (step < 8) {
      const src = sources[step < 4 ? 0 : 1];
      step += 1;
      const add = first ? 1 : step === 2 || step === 6 ? 1 : 0;
      done = Math.min(total, done + add);
      scanListeners.forEach((cb) =>
        cb({ job_id, harness: src.harness, root: src.root, done: step, total: 8, current_label: `${src.harness} 会话 ${step}` }),
      );
      const t = window.setTimeout(tick, 70);
      activeTimers.push(t);
      return;
    }
    scanned = true;
    activeScan = null;
    const summary = first
      ? { added: 9, updated: 0, unchanged: 0, failed: 1, total: 9, cancelled: false }
      : { added: 0, updated: 2, unchanged: 7, failed: 1, total: 9, cancelled: false };
    scanDoneListeners.forEach((cb) => cb({ job_id, summary }));
  };
  const t = window.setTimeout(tick, 40);
  activeTimers.push(t);
  return { job_id };
}

export async function mockCancelScan(jobId: string): Promise<boolean> {
  if (activeScan && activeScan.job_id === jobId) {
    activeScan.cancelled = true;
    return true;
  }
  return false;
}

export async function mockListSessions(query: IndexQuery = {}): Promise<SessionListDto> {
  await sleep(15);
  if (hasLocalFlag("tl-mock-fail-next-sessions")) {
    clearLocalFlag("tl-mock-fail-next-sessions");
    throw new ApiError("LIST_SESSIONS_FAILED", "会话列表读取失败：索引文件不可读");
  }
  const all = sessionVisible();
  const counts = { all: all.length, parsed: 0, archived: 0, failed: 0 };
  for (const r of all) {
    if (r.entry.status === "parsed") counts.parsed += 1;
    else if (r.entry.status === "archived") counts.archived += 1;
    else counts.failed += 1;
  }
  if (!scanned && !noSourcesMode()) {
    // 未扫描时真实后端索引为空；mock 为便于首屏演示保留样例数据，但 scanned_at 为空使用户可手动扫描
  }
  const status = query.status && query.status !== "all" ? query.status : null;
  const harness = query.harness && query.harness !== "all" ? query.harness : null;
  const keyword = (query.keyword ?? "").trim().toLowerCase();
  const range = query.time_range ?? "all";
  const days = range === "d7" ? 7 : range === "d30" ? 30 : range === "d90" ? 90 : null;
  const cutoff = days ? Date.now() - days * DAY : null;
  const sessions = all
    .map((r) => r.entry)
    .filter((s) => (status ? s.status === status : true))
    .filter((s) => (harness ? s.harness === harness : true))
    .filter((s) => (cutoff ? !!s.started_at && new Date(s.started_at).getTime() >= cutoff : true))
    .filter((s) => (keyword ? s.title.toLowerCase().includes(keyword) || s.summary.toLowerCase().includes(keyword) : true))
    .sort((a, b) => {
      const at = a.started_at ? new Date(a.started_at).getTime() : -Infinity;
      const bt = b.started_at ? new Date(b.started_at).getTime() : -Infinity;
      if (bt !== at) return bt - at;
      return a.id.localeCompare(b.id);
    });
  return {
    scanned_at: scanned ? new Date(NOW).toISOString() : null,
    total: all.length,
    counts,
    sessions,
  };
}

export async function mockGetSessionRun(id: string): Promise<SessionRunDto> {
  await sleep(40);
  const rec = getRecordOrThrow(id);
  return {
    session: rec.entry,
    source_digest: sourceDigest(rec),
    run: rec.run ? { ...rec.run, git: null } : null,
    collected_files: rec.collected,
    unresolved: rec.unresolved,
  };
}

export async function mockGetSessionGit(id: string): Promise<SessionGitDto> {
  const rec = getRecordOrThrow(id);
  const git = rec.run?.git ?? null;
  return { git, reason: git ? null : (rec.gitReason ?? "not_a_git_repo") };
}

export async function mockGetSessionSourceInfo(id: string): Promise<SessionSourceInfo> {
  return getRecordOrThrow(id).sourceInfo;
}

// ---------------- 规则 / 词表 ----------------

function lexiconHash(entries: LexiconEntry[]): string {
  return hex64(JSON.stringify(entries));
}

function lexiconDto(): LexiconDto {
  const hash = lexiconHash(mockLexicon);
  return {
    path: "D:/MockHome/business_lexicon.yaml",
    exists: true,
    valid: true,
    hash,
    hash_short: `${hash.slice(0, 4)}…${hash.slice(-4)}`,
    entries: mockLexicon.map((e) => ({ ...e })),
    total: mockLexicon.length,
    enabled: mockLexicon.filter((e) => e.enabled).length,
    mtime: mockLexiconMtime,
  };
}

export async function mockGetLexicon(): Promise<LexiconDto> {
  return lexiconDto();
}

function mockNowMinute(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** 模拟 Rust regex 校验：JS 正则编译 + 拒绝 lookaround / 反向引用（Rust regex 不支持）。 */
function mockRegexError(content: string): string | null {
  if (/\(\?[=!<]/.test(content)) return "不支持 lookaround（?= / ?! / ?<= / ?<!）";
  if (/\\[1-9]/.test(content)) return "不支持反向引用";
  // Rust regex 支持前置 inline flag（如 (?i)），JS 需转为 RegExp flags 再编译
  let body = content;
  let flags = "";
  const inline = /^((?:\(\?[imsxuU-]+\))+)/.exec(content);
  if (inline) {
    body = content.slice(inline[1].length);
    for (const m of inline[1].matchAll(/\(\?([imsxuU-]+)\)/g)) {
      if (m[1].includes("i")) flags += "i";
      if (m[1].includes("m")) flags += "m";
      if (m[1].includes("s")) flags += "s";
    }
  }
  try {
    // eslint-disable-next-line no-new
    new RegExp(body, flags);
    return null;
  } catch (e) {
    return e instanceof Error ? e.message : "正则表达式非法";
  }
}

function validateMockEntries(entries: LexiconEntry[]): ValidationIssueDto[] {
  const issues: ValidationIssueDto[] = [];
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i];
    if (!e.content.trim()) {
      issues.push({ index: i, field: "content", code: "empty_content", message: `第 ${i + 1} 条词表条目：内容不能为空` });
      continue;
    }
    if (e.type === "regex") {
      const err = mockRegexError(e.content);
      if (err) {
        issues.push({
          index: i,
          field: "content",
          code: "invalid_regex",
          message: `第 ${i + 1} 条词表条目：正则无法编译（不支持 lookaround / 反向引用）：${err}`,
        });
      }
    }
    const dup = entries.findIndex((o, j) => j < i && o.type === e.type && o.content === e.content);
    if (dup >= 0) {
      issues.push({
        index: i,
        field: "content",
        code: "duplicate_entry",
        message: `第 ${i + 1} 条词表条目：与第 ${dup + 1} 条重复（type=${e.type}，content=${e.content}）`,
      });
    }
  }
  return issues;
}

export async function mockSaveLexicon(entries: LexiconEntry[]): Promise<LexiconDto> {
  await sleep(30);
  const issues = validateMockEntries(entries);
  if (issues.length > 0) {
    throw new ApiError(
      "LEXICON_INVALID",
      `词表校验失败：${issues.map((i) => i.message).join("；")}`,
      issues.map((i) => i.message).join("\n"),
      issues,
    );
  }
  mockLexicon = entries.map((e) => ({ ...e }));
  mockLexiconMtime = mockNowMinute();
  return lexiconDto();
}

function unquoteYaml(raw: string): string {
  const s = raw.trim();
  if (s.length >= 2 && s.startsWith("'") && s.endsWith("'")) return s.slice(1, -1).replace(/''/g, "'");
  if (s.length >= 2 && s.startsWith('"') && s.endsWith('"')) {
    try {
      return JSON.parse(s) as string;
    } catch {
      return s.slice(1, -1);
    }
  }
  return s;
}

/** 极简 YAML 词表解析：仅覆盖本应用导出的规范格式（entries 列表：type/content/label/enabled）。 */
function parseMockLexiconYaml(yamlText: string): { entries: LexiconEntry[]; issues: ValidationIssueDto[]; parseError?: string } {
  const lines = yamlText.replace(/\r\n/g, "\n").split("\n");
  if (!lines.some((l) => /^entries:\s*$/.test(l.trimEnd()))) {
    return { entries: [], issues: [], parseError: "词表 YAML 解析失败：缺少 entries 字段" };
  }
  const issues: ValidationIssueDto[] = [];
  const rawEntries: Array<Record<string, string>> = [];
  let cur: Record<string, string> | null = null;
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#") || trimmed === "entries:") continue;
    const start = trimmed.match(/^-\s*(\w+):\s*(.*)$/);
    if (start) {
      cur = { [start[1]]: unquoteYaml(start[2]) };
      rawEntries.push(cur);
      continue;
    }
    const kv = trimmed.match(/^(\w+):\s*(.*)$/);
    if (kv && cur) {
      cur[kv[1]] = unquoteYaml(kv[2]);
    }
  }
  if (rawEntries.length === 0) {
    return { entries: [], issues: [], parseError: "词表 YAML 解析失败：entries 为空或格式不正确" };
  }
  const entries: LexiconEntry[] = [];
  rawEntries.forEach((r, i) => {
    const type = (r.type ?? "").trim();
    const content = r.content ?? "";
    const label = (r.label ?? "").trim();
    const enabled = (r.enabled ?? "true").trim().toLowerCase() !== "false";
    if (type !== "exact" && type !== "regex") {
      issues.push({
        index: i,
        field: "type",
        code: "unknown_type",
        message: `第 ${i + 1} 条词表条目：type 必须为 exact 或 regex（实际 ${type || "空"}）`,
      });
      return;
    }
    if (!["CLIENT", "PROJECT", "EMP_ID", "INTERNAL"].includes(label)) {
      issues.push({
        index: i,
        field: "label",
        code: "unknown_label",
        message: `第 ${i + 1} 条词表条目：label 非法（CLIENT / PROJECT / EMP_ID / INTERNAL）`,
      });
      return;
    }
    entries.push({ type, content, label: label as LexiconEntry["label"], enabled });
  });
  if (issues.length > 0) return { entries: [], issues };
  const validated = validateMockEntries(entries);
  return { entries, issues: validated };
}

export async function mockParseLexiconYaml(yamlText: string): Promise<ParseLexiconResult> {
  await sleep(30);
  const { entries, issues, parseError } = parseMockLexiconYaml(yamlText);
  if (parseError) {
    return {
      valid: false,
      entries: [],
      error: parseError,
      hash: null,
      issues: [{ index: null, field: "yaml", code: "parse_error", message: parseError }],
    };
  }
  if (issues.length > 0) {
    return {
      valid: false,
      entries: [],
      error: issues.map((i) => i.message).join("；"),
      hash: null,
      issues,
    };
  }
  return { valid: true, entries, hash: lexiconHash(entries), issues: [] };
}

function mockExportLexiconYamlText(): string {
  const lines = ["entries:"];
  for (const e of mockLexicon) {
    lines.push(`  - type: ${e.type}`);
    lines.push(`    content: '${e.content.replace(/'/g, "''")}'`);
    lines.push(`    label: ${e.label}`);
    lines.push(`    enabled: ${e.enabled}`);
  }
  return lines.join("\n") + "\n";
}

export async function mockExportLexiconYaml(): Promise<string> {
  return mockExportLexiconYamlText();
}

const mockFiles = new Map<string, string>();
let mockLexiconFilePick = "D:/MockHome/import_business_lexicon.yaml";

export async function mockPickLexiconFile(): Promise<string | null> {
  await sleep(20);
  return mockLexiconFilePick;
}

export async function mockPickSavePath(defaultName: string): Promise<string | null> {
  await sleep(20);
  return `D:/MockHome/${defaultName}`;
}

export async function mockReadLexiconFile(path: string): Promise<string> {
  await sleep(30);
  const p = path.trim();
  if (!/\.(ya?ml)$/i.test(p)) {
    throw new ApiError("LEXICON_READ_FAILED", "仅支持导入 .yaml 或 .yml 文件");
  }
  if (mockFiles.has(p)) return mockFiles.get(p)!;
  if (/(missing|not[-_ ]?exist|不存在)/i.test(p)) {
    throw new ApiError("LEXICON_READ_FAILED", `读取词表文件失败：找不到文件 ${p}`);
  }
  return mockExportLexiconYamlText();
}

export async function mockWriteLexiconFile(path: string): Promise<string> {
  await sleep(30);
  const p = path.trim();
  if (!/\.(ya?ml)$/i.test(p)) {
    throw new ApiError("LEXICON_WRITE_FAILED", "导出文件名需以 .yaml 或 .yml 结尾");
  }
  mockFiles.set(p, mockExportLexiconYamlText());
  return p;
}

export async function mockGetRulesetSummary(): Promise<RulesetSummaryDto> {
  const lex = lexiconDto();
  return {
    ruleset_version: MOCK_RULESET_VERSION,
    ruleset_raw_version: MOCK_RULESET_RAW,
    categories: [
      { id: "pii", name: "PII", description: "中国大陆手机号、邮箱、18 位身份证、银行卡号", examples: ["[PHONE_1]", "[EMAIL_1]", "[ID_1]", "[BANK_1]"] },
      { id: "credential", name: "凭证", description: "sk- 密钥、AKIA 云密钥、Bearer token、PEM 私钥块、.env 赋值", examples: ["[SECRET_n]", "整段屏蔽"] },
      { id: "path_identity", name: "路径身份", description: "macOS / Linux / Windows 用户目录段，~ 展开后的用户段", examples: ["[USER_HOME]", "/home/user"] },
      { id: "network", name: "网络", description: "IPv4（内网 / 公网分策略）、URL 中的 token 与 query 参数", examples: ["[IP_n]", "query 剥离"] },
      { id: "business", name: "业务敏感词", description: "客户名、项目代号、工号等，由上方业务词表驱动", examples: ["[BIZ_n]", "[CLIENT_n]", "[EMP_n]"] },
      { id: "custom", name: "自定义", description: "用户自定义正则与关键词，随词表一起计算哈希", examples: ["自定义模板"] },
    ],
    rules_count: 14,
    lexicon_hash: lex.hash,
    lexicon_hash_short: lex.hash_short,
    lexicon_entries: lex.total,
    lexicon_enabled: lex.enabled,
    lexicon_valid: true,
    lexicon_mtime: lex.mtime,
  };
}

// ---------------- 预检 ----------------

export async function mockPreflight(req: ExportRequest): Promise<PreflightDto> {
  await sleep(60);
  if (!req.session_ids.length) throw new ApiError("EMPTY_SELECTION", "请至少选择 1 个会话");
  const lex = lexiconDto();
  const blocking: string[] = [];
  const notices: string[] = [];
  const will_write: PreflightDto["will_write"] = [];
  const will_skip: PreflightDto["will_skip"] = [];
  const job_names: string[] = [];
  let estimated_files = 0;
  let estimated_bytes = 0;
  let risks: PreflightDto["risks"] = [];
  let secret_hits = 0;
  const sessionsOut: PreflightDto["sessions"] = [];

  for (const id of req.session_ids) {
    const rec = RECORDS.find((r) => r.entry.id === id);
    if (!rec) {
      sessionsOut.push({ id, title: id, status: "missing" });
      blocking.push(`会话不存在：${id}`);
      continue;
    }
    if (rec.entry.status === "failed") {
      sessionsOut.push({ id, title: rec.entry.title, status: "failed" });
      blocking.push(`会话「${rec.entry.title}」解析失败，无法导出：${rec.entry.error ?? "未知解析错误"}`);
      continue;
    }
    if (rec.entry.status === "archived") {
      sessionsOut.push({ id, title: rec.entry.title, status: "archived" });
      notices.push(`「${rec.entry.title}」为归档会话，将按文件级脱敏导出归档文件，不包含结构化轨迹`);
      job_names.push(`job_${jobHash8(id)}`);
      let archiveFiles = 0;
      let archiveBytes = 0;
      for (const f of rec.collected) {
        const name = f.rel_path ?? f.path.split("/").pop() ?? f.path;
        if (!f.exists) {
          will_skip.push({ name, reason_kind: "missing", policy_label: "文件不存在，已跳过" });
          continue;
        }
        if (f.read_error) {
          will_skip.push({ name, reason_kind: "unreadable", policy_label: "文件不可读，已跳过" });
          continue;
        }
        const fileName = name.toLowerCase();
        if (fileName === ".env" || fileName.startsWith(".env.") || fileName.endsWith(".pem") || fileName.endsWith(".key")) {
          will_skip.push({ name, reason_kind: "secret_file", policy_label: "整文件替换为标记" });
          secret_hits += 1;
          archiveFiles += 1;
          archiveBytes += 21;
        } else if (fileName.endsWith(".png") || fileName.endsWith(".jpg") || fileName.endsWith(".mp4")) {
          will_skip.push({
            name,
            reason_kind: "binary",
            policy_label: mockSettings.binary_policy === "metadata_only" ? "仅元数据 + sha256" : "截断头尾后脱敏",
          });
          if (mockSettings.binary_policy !== "metadata_only") {
            archiveFiles += 1;
            archiveBytes += 16 * 1024;
          }
        } else {
          archiveFiles += 1;
          archiveBytes += f.size ?? 0;
        }
      }
      if (archiveFiles > 0) {
        will_write.push({
          label: `artifacts/ · ${archiveFiles} 个脱敏后文件 · 约 ${Math.max(1, Math.ceil(archiveBytes / 1024))} KB`,
          size_bytes: archiveBytes,
        });
      }
      will_write.push({
        label: "manifest · redact_report · RULESET_VERSION",
        detail: `归档会话 · ${rec.entry.title}`,
        size_bytes: 3 * 1024,
      });
      estimated_files += archiveFiles + 3;
      estimated_bytes += archiveBytes + 3 * 1024;
      continue;
    }
    sessionsOut.push({ id, title: rec.entry.title, status: "parsed" });
    job_names.push(`job_${jobHash8(id)}`);
    const trajLen = 4096 + (rec.run?.steps.length ?? 0) * 180;
    will_write.push({ label: "trajectory/run.redacted.jsonl", detail: rec.entry.title, size_bytes: trajLen });
    let artifactFiles = 0;
    let artifactBytes = 0;
    for (const f of rec.collected) {
      const name = f.rel_path ?? f.path.split("/").pop() ?? f.path;
      if (!f.exists) {
        will_skip.push({ name, reason_kind: "missing", policy_label: "文件不存在，已跳过" });
        continue;
      }
      if (f.read_error) {
        will_skip.push({ name, reason_kind: "unreadable", policy_label: "文件不可读，已跳过" });
        continue;
      }
      const fileName = name.toLowerCase();
      if (fileName.includes(".env") || fileName.endsWith(".pem") || fileName.endsWith(".key")) {
        will_skip.push({ name, reason_kind: "secret_file", policy_label: "整文件替换为标记" });
        secret_hits += 1;
        artifactFiles += 1;
        artifactBytes += 21;
      } else if (fileName.endsWith(".png") || fileName.endsWith(".jpg") || fileName.endsWith(".mp4")) {
        will_skip.push({
          name,
          reason_kind: "binary",
          policy_label: mockSettings.binary_policy === "metadata_only" ? "仅元数据 + sha256" : "截断头尾后脱敏",
        });
        if (mockSettings.binary_policy !== "metadata_only") {
          artifactFiles += 1;
          artifactBytes += 16 * 1024;
        }
      } else if ((f.size ?? 0) > 10 * 1024 * 1024) {
        will_skip.push({ name, reason_kind: "oversize", policy_label: "截断头尾后脱敏" });
        artifactFiles += 1;
        artifactBytes += 16 * 1024;
      } else {
        artifactFiles += 1;
        artifactBytes += f.size ?? 0;
      }
    }
    for (const u of rec.unresolved) {
      will_skip.push({ name: u, reason_kind: "unresolved", policy_label: "会话未记录工作目录，相对路径无法解析" });
    }
    if (artifactFiles > 0) {
      will_write.push({ label: `artifacts/ · ${artifactFiles} 个脱敏后文件 · 约 ${Math.max(1, Math.ceil(artifactBytes / 1024))} KB`, size_bytes: artifactBytes });
    }
    will_write.push({ label: "manifest · redact_report · RULESET_VERSION", size_bytes: 3 * 1024 });
    estimated_files += 1 + artifactFiles + 3;
    estimated_bytes += trajLen + artifactBytes + 3 * 1024;
    if (id === RICH_RUN.id && rec.run?.git) {
      const diffs = rec.run.git.diff_refs.length;
      will_write.push({ label: `git/diffs/ · ${diffs} 个 diff`, size_bytes: 4096 });
      estimated_files += 1 + diffs;
      estimated_bytes += 4096;
    }
    if (id === RICH_RUN.id) {
      risks = [
        ...risks,
        {
          kind: "long_base64",
          message: "检测到超长 base64 片段，未命中任何规则，建议人工复核后再对外交付",
          location: "steps[10].result",
          length: 156,
        },
      ];
    }
  }
  const out_dir = (req.out_dir && req.out_dir.trim()) || mockSettings.out_dir || mockOutDir;
  // 合并跳过项同名计数
  const skipMap = new Map<string, (typeof will_skip)[number]>();
  for (const item of will_skip) {
    const key = `${item.reason_kind}|${item.name}`;
    const prev = skipMap.get(key);
    if (prev) {
      const m = prev.name.match(/ ×(\d+)$/);
      const n = m ? Number(m[1]) + 1 : 2;
      prev.name = `${item.name} ×${n}`;
    } else {
      skipMap.set(key, { ...item });
    }
  }
  return {
    profile: req.profile,
    ruleset_version: MOCK_RULESET_VERSION,
    lexicon_hash: lex.hash,
    lexicon_hash_short: lex.hash_short,
    lexicon_entries: lex.total,
    lexicon_enabled: lex.enabled,
    out_dir,
    job_names,
    estimated_files,
    estimated_bytes,
    will_write,
    will_skip: Array.from(skipMap.values()),
    risks,
    secret_file_hits: secret_hits,
    blocking_errors: blocking,
    notices,
    sessions: sessionsOut,
  };
}

// ---------------- 导出 ----------------

interface MockExportBatch {
  batch_id: string;
  session_ids: string[];
  job_ids: string[];
  profile: ExportRequest["profile"];
  out_dir: string;
  cancelled: boolean;
  cancelled_jobs: Set<string>;
  results?: ExportJobResult[];
  result?: ExportBatchResult;
}

let activeExport: MockExportBatch | null = null;
const mockResults = new Map<string, ExportBatchResult>();
const mockJobDirs = new Map<string, string>();
const mockHistory: HistoryEntry[] = [];
let mockReportOk = true;

function buildMockReport(profile: ExportRequest["profile"], fail: boolean, withHeuristics: boolean, nowIso: string) {
  const lex = lexiconDto();
  const total = fail ? 0 : 30;
  return {
    schema_version: 1,
    ruleset_version: MOCK_RULESET_RAW,
    lexicon_hash: lex.hash,
    profile,
    generated_at: nowIso,
    summary: {
      total_hits: total,
      categories: fail
        ? { pii: 0, credential: 0, path_identity: 0, network: 0, business: 0, custom: 0 }
        : { pii: 12, credential: 3, path_identity: 9, network: 4, business: 2, custom: 0 },
    },
    samples: fail
      ? []
      : [
          { category: "pii", rule_id: "pii.phone_cn", placeholder: "[PHONE_1]", count: 4, excerpt: "联系电话 [PHONE_1]" },
          { category: "pii", rule_id: "pii.email", placeholder: "[EMAIL_2]", count: 8, excerpt: "邮箱 [EMAIL_2]" },
          { category: "credential", rule_id: "cred.secret", placeholder: "[SECRET_1]", count: 3, excerpt: "密钥 [SECRET_1]" },
          { category: "path_identity", rule_id: "path.home_dir", placeholder: "[USER_HOME]", count: 9, excerpt: "[USER_HOME]/proj" },
          { category: "network", rule_id: "net.url_sensitive", placeholder: "[URL_1]", count: 4, excerpt: "https://example.com/[URL_1]" },
          { category: "business", rule_id: "biz.lexicon", placeholder: "[BIZ_1]", count: 2, excerpt: "客户 [CLIENT_1]" },
        ],
    heuristics: withHeuristics && !fail ? [{ kind: "long_base64", location: "steps[10].result", length: 156 }] : [],
    rescan: { status: fail ? "FAIL" : "PASS", hits: fail ? { pii: 1 } : {} },
  } as NonNullable<ExportJobResult["report_summary"]>;
}

function scheduleExport(batch: MockExportBatch) {
  const stages: Array<{ stage: ExportProgress["stage"]; detail: string }> = [
    { stage: "align", detail: "3 files" },
    { stage: "redact", detail: "30 hits" },
    { stage: "pack", detail: "6 files" },
    { stage: "rescan", detail: "PASS" },
  ];
  const total = batch.session_ids.length;
  const forceFail = hasLocalFlag("tl-mock-fail-next-export");
  if (forceFail) clearLocalFlag("tl-mock-fail-next-export");

  let jobIdx = 0;
  const emit = (p: ExportProgress) => exportListeners.forEach((cb) => cb(p));

  const runJob = () => {
    if (!activeExport || activeExport.batch_id !== batch.batch_id) return;
    if (jobIdx >= total) {
      finishExport(batch);
      return;
    }
    const idx = jobIdx;
    const job_id = batch.job_ids[idx];
    const session_id = batch.session_ids[idx];
    let stageIdx = 0;
    const failThis = forceFail && idx === 0;
    const emitStage = () => {
      if (!activeExport || activeExport.batch_id !== batch.batch_id) return;
      if (batch.cancelled || batch.cancelled_jobs.has(job_id)) {
        emit({
          job_id,
          session_id,
          session_index: idx,
          session_total: total,
          stage: stages[Math.min(stageIdx, 3)].stage,
          stage_state: "failed",
          stage_detail: "已取消",
          job_state: "cancelled",
          percent: 40,
        });
        recordJobResult(batch, idx, "cancelled");
        if (batch.cancelled) {
          finishExport(batch);
          return;
        }
        jobIdx += 1;
        const t = window.setTimeout(runJob, 40);
        activeTimers.push(t);
        return;
      }
      if (stageIdx >= stages.length) {
        recordJobResult(batch, idx, failThis ? "failed" : "succeeded");
        emit({
          job_id,
          session_id,
          session_index: idx,
          session_total: total,
          stage: "rescan",
          stage_state: failThis ? "failed" : "done",
          stage_detail: failThis ? "FAIL" : "PASS",
          job_state: failThis ? "failed" : "succeeded",
          percent: 100,
        });
        jobIdx += 1;
        const t = window.setTimeout(runJob, 60);
        activeTimers.push(t);
        return;
      }
      const cur = stages[stageIdx];
      emit({
        job_id,
        session_id,
        session_index: idx,
        session_total: total,
        stage: cur.stage,
        stage_state: "running",
        stage_detail: null,
        job_state: "running",
        percent: 20 + stageIdx * 20,
      });
      const t1 = window.setTimeout(() => {
        emit({
          job_id,
          session_id,
          session_index: idx,
          session_total: total,
          stage: cur.stage,
          stage_state: "done",
          stage_detail: cur.stage === "rescan" && failThis ? "FAIL" : cur.detail,
          job_state: "running",
          percent: 20 + stageIdx * 20 + 15,
        });
        stageIdx += 1;
        const t2 = window.setTimeout(emitStage, 50);
        activeTimers.push(t2);
      }, 90);
      activeTimers.push(t1);
    };
    emit({
      job_id,
      session_id,
      session_index: idx,
      session_total: total,
      stage: "align",
      stage_state: "pending",
      job_state: "queued",
      percent: 0,
    });
    emitStage();
  };

  const t = window.setTimeout(runJob, 60);
  activeTimers.push(t);
}

function recordJobResult(batch: MockExportBatch, idx: number, status: "succeeded" | "failed" | "cancelled") {
  const job_id = batch.job_ids[idx];
  if ((batch.results ?? []).some((j) => j.job_id === job_id)) return;
  const session_id = batch.session_ids[idx];
  const rec = RECORDS.find((r) => r.entry.id === session_id);
  const title = rec?.entry.title ?? session_id;
  const nowIso = new Date().toISOString();
  const job_name = `job_${jobHash8(session_id)}`;
  const report = buildMockReport(batch.profile, status === "failed", session_id === RICH_RUN.id, nowIso);
  batch.results = batch.results ?? [];
  if (status === "succeeded") {
    const dir = `${batch.out_dir.replace(/\/$/, "")}/${job_name}`;
    mockJobDirs.set(job_id, dir);
    mockJobDirs.set(`dir:${dir}`, dir);
    const result: ExportJobResult = {
      job_id,
      session_id,
      session_title: title,
      job_name,
      status: "succeeded",
      job_dir: dir,
      report_summary: report,
      stats: { files_written: 6, total_hits: 30, package_bytes: 114688, elapsed_ms: 4200 },
    };
    batch.results.push(result);
    mockHistory.push({
      time: nowIso,
      session_id,
      session_title: title,
      job_id,
      job_dir: dir,
      profile: batch.profile,
      status: "succeeded",
      ruleset_version: MOCK_RULESET_VERSION,
      lexicon_hash: report.lexicon_hash,
      report,
    });
  } else if (status === "failed") {
    const result: ExportJobResult = {
      job_id,
      session_id,
      session_title: title,
      job_name,
      status: "failed",
      job_dir: null,
      error: { stage: "rescan", code: "RESCAN_FAILED", message: "整包复扫未通过，产物已清理", retryable: true },
      report_summary: report,
      stats: { files_written: 0, total_hits: 0, package_bytes: 0, elapsed_ms: 3200 },
    };
    batch.results.push(result);
    mockHistory.push({
      time: nowIso,
      session_id,
      session_title: title,
      job_id,
      job_dir: null,
      profile: batch.profile,
      status: "failed",
      ruleset_version: MOCK_RULESET_VERSION,
      lexicon_hash: report.lexicon_hash,
      report,
      error: "整包复扫未通过，产物已清理",
    });
  } else {
    batch.results.push({
      job_id,
      session_id,
      session_title: title,
      job_name: null,
      status: "cancelled",
      job_dir: null,
      error: null,
      report_summary: null,
      stats: { files_written: 0, total_hits: 0, package_bytes: 0, elapsed_ms: 0 },
    });
  }
}

function finishExport(batch: MockExportBatch) {
  // 补全因整批取消而未记录的 job
  for (let i = 0; i < batch.job_ids.length; i++) {
    if (!(batch.results ?? []).some((j) => j.job_id === batch.job_ids[i])) {
      recordJobResult(batch, i, "cancelled");
    }
  }
  const result: ExportBatchResult = {
    batch_id: batch.batch_id,
    profile: batch.profile,
    out_dir: batch.out_dir,
    jobs: batch.results ?? [],
    started_at: new Date(Date.now() - 1000).toISOString(),
    elapsed_ms: 1000,
  };
  batch.result = result;
  mockResults.set(batch.batch_id, result);
  if (activeExport && activeExport.batch_id === batch.batch_id) activeExport = null;
}

export async function mockStartExport(req: ExportRequest): Promise<StartExportResponse> {
  if (activeExport) throw new ApiError("EXPORT_BUSY", "已有导出任务正在进行，请等待完成");
  if (!req.session_ids.length) throw new ApiError("EMPTY_SELECTION", "请至少选择 1 个会话");
  // 校验会话存在且非失败
  for (const id of req.session_ids) {
    const rec = RECORDS.find((r) => r.entry.id === id);
    if (!rec) throw new ApiError("SESSION_NOT_FOUND", `会话不存在：${id}`);
    if (rec.entry.status === "failed") throw new ApiError("SESSION_FAILED", `会话「${rec.entry.title}」解析失败，无法导出`);
  }
  const batch_id = `batch-${Date.now()}`;
  const job_ids = req.session_ids.map((_, i) => `job-${Date.now()}-${i}`);
  const out_dir = (req.out_dir && req.out_dir.trim()) || mockSettings.out_dir || mockOutDir;
  const batch: MockExportBatch = {
    batch_id,
    session_ids: [...req.session_ids],
    job_ids,
    profile: req.profile,
    out_dir,
    cancelled: false,
    cancelled_jobs: new Set<string>(),
  };
  activeExport = batch;
  scheduleExport(batch);
  return { batch_id, job_ids };
}

export async function mockCancelExport(jobId: string): Promise<boolean> {
  if (!activeExport) return false;
  if (activeExport.batch_id === jobId) {
    activeExport.cancelled = true;
    activeExport.cancelled_jobs = new Set(activeExport.job_ids);
    return true;
  }
  if (activeExport.job_ids.includes(jobId)) {
    activeExport.cancelled_jobs.add(jobId);
    return true;
  }
  return false;
}

export async function mockGetExportResult(batchId: string): Promise<ExportBatchResult | null> {
  return mockResults.get(batchId) ?? null;
}

export async function mockGetLatestReport(sessionId: string): Promise<HistoryEntry | null> {
  for (let i = mockHistory.length - 1; i >= 0; i--) {
    if (mockHistory[i].session_id === sessionId) return mockHistory[i];
  }
  return null;
}

export async function mockReadReportJson(jobId: string): Promise<string> {
  const dir = mockJobDirs.get(jobId);
  if (!dir || !mockReportOk) {
    throw new ApiError("REPORT_NOT_FOUND", "产物目录已不存在，仅显示历史摘要");
  }
  // 找报告：优先 results 中的 job
  for (const result of mockResults.values()) {
    const job = result.jobs.find((j) => j.job_id === jobId);
    if (job?.report_summary) return JSON.stringify(job.report_summary, null, 2);
  }
  const hist = mockHistory.find((h) => h.job_id === jobId);
  if (hist) return JSON.stringify(hist.report, null, 2);
  throw new ApiError("REPORT_NOT_FOUND", "产物目录已不存在，仅显示历史摘要");
}

export async function mockListExportHistory(limit = 20, offset = 0): Promise<ExportHistoryPage> {
  await sleep(15);
  const sorted = mockHistory
    .map((e, i) => ({ e, i }))
    .sort((a, b) => {
      const ta = Date.parse(a.e.time);
      const tb = Date.parse(b.e.time);
      if (!Number.isNaN(ta) && !Number.isNaN(tb) && tb !== ta) return tb - ta;
      return b.i - a.i;
    })
    .map((x) => x.e);
  const total = sorted.length;
  const page = sorted.slice(offset, offset + limit).map((e) => ({
    time: e.time,
    session_id: e.session_id,
    session_title: e.session_title,
    job_id: e.job_id,
    job_dir: e.job_dir ?? null,
    profile: e.profile,
    status: e.status,
    ruleset_version: e.ruleset_version,
    lexicon_hash: e.lexicon_hash,
    dir_exists: !!e.job_dir && mockJobDirs.has(e.job_id),
    error: e.error ?? null,
  }));
  return { total, limit, offset, entries: page };
}

export async function mockClearExportHistory(): Promise<boolean> {
  await sleep(15);
  mockHistory.length = 0;
  return true;
}

export async function mockOpenLocalPath(path: string): Promise<void> {
  await sleep(30);
  if (!path) throw new ApiError("INVALID_ARGUMENT", "路径为空");
}

export async function mockPickDirectory(): Promise<string | null> {
  mockDirIndex = (mockDirIndex + 1) % mockDirs.length;
  mockOutDir = mockDirs[mockDirIndex];
  return mockOutDir;
}

// ---------------- 监听 ----------------

export function mockOnScanProgress(cb: (p: ScanProgress) => void): () => void {
  scanListeners.add(cb);
  return () => scanListeners.delete(cb);
}

export function mockOnScanDone(cb: (p: ScanDonePayload) => void): () => void {
  scanDoneListeners.add(cb);
  return () => scanDoneListeners.delete(cb);
}

export function mockOnExportProgress(cb: (p: ExportProgress) => void): () => void {
  exportListeners.add(cb);
  return () => exportListeners.delete(cb);
}

// ---------------- 测试辅助 ----------------

export const __mock = {
  reset() {
    modelSettings = { policy: "manual", services: [], credentials: [], revision: 0 };
    modelPreviews.clear();
    modelResults.clear();
    mockTasks.clear();
    mockReviews.clear();
    mockPreviews.clear();
    mockDeliveries.clear();
    mockCaptures.clear();
    mockInstructions.clear();
    captureJobs.clear();
    harborDrafts.clear();
    harborRuns.clear();
    scanned = false;
    activeExport = null;
    activeScan = null;
    mockResults.clear();
    mockJobDirs.clear();
    mockHistory.length = 0;
    mockReportOk = true;
    mockLexicon = MOCK_LEXICON.map((e) => ({ ...e }));
    mockLexiconMtime = "2026-12-23 18:20";
    mockFiles.clear();
    mockLexiconFilePick = "D:/MockHome/import_business_lexicon.yaml";
    mockSettings = {
      schema_version: 1,
      theme: "system",
      dsh_root: "D:/MockHome/.dsh",
      workbuddy_root: "D:/MockHome/.workbuddy",
      big_file_threshold: "10MB",
      binary_policy: "metadata_only",
      git_padding_minutes: 10,
      default_profile: "annotation",
      out_dir: null,
    };
  },
  records: RECORDS,
  setNextExportFail() {
    try {
      localStorage.setItem("tl-mock-fail-next-export", "1");
    } catch {
      // 忽略
    }
  },
  setNextSettingsFail() {
    try {
      localStorage.setItem("tl-mock-fail-next-settings", "1");
    } catch {
      // 忽略
    }
  },
  setNextSessionsFail() {
    try {
      localStorage.setItem("tl-mock-fail-next-sessions", "1");
    } catch {
      // 忽略
    }
  },
  deleteJobDir(jobId: string) {
    mockJobDirs.delete(jobId);
  },
  setJobDir(jobId: string, dir: string | null) {
    if (dir === null) {
      mockJobDirs.delete(jobId);
      return;
    }
    mockJobDirs.set(jobId, dir);
    mockJobDirs.set(`dir:${dir}`, dir);
  },
  noSources(on: boolean) {
    try {
      if (on) localStorage.setItem("tl-mock-no-sources", "1");
      else localStorage.removeItem("tl-mock-no-sources");
    } catch {
      // 忽略
    }
  },
  history: mockHistory,
  files: mockFiles,
  setLexiconFilePick(path: string | null) {
    mockLexiconFilePick = path ?? "";
  },
  setFile(path: string, content: string) {
    mockFiles.set(path, content);
  },
};

// 模型演示无需网络或凭据库。与 IPC 一样仅保留、返回凭据的引用。
let modelSettings: ModelSettings = { policy: "manual", services: [], credentials: [], revision: 0 };

function changedModelSettings() {
  modelSettings.revision++;
  modelPreviews.clear();
  return mockListModelServices();
}

export function mockListModelServices(): ModelSettings {
  return structuredClone(modelSettings);
}

export function mockSetModelPolicy(policy: ModelPolicy) {
  modelSettings.policy = policy;
  return changedModelSettings();
}

function modelService(id: string, version: number) {
  const service = modelSettings.services.find((item) => item.service_id === id && item.version === version);
  if (!service) throw new ApiError("PREVIEW_STALE", "服务配置已更改，请重新选择");
  return service;
}

export function mockSaveModelService(edit: ModelServiceEdit) {
  const url = new URL(edit.base_url);
  if (url.hostname === "localhost") url.hostname = "127.0.0.1";
  if (url.username || url.password || url.search || url.hash || (url.protocol !== "https:"
    && !(url.protocol === "http:" && isLoopback(edit.base_url)))) {
    throw new ApiError("MODEL_INVALID", "请填写有效的服务地址，远程服务须使用 HTTPS");
  }
  if (!edit.purposes.length || (edit.purposes.includes("capture") && edit.purposes.length > 1)) {
    throw new ApiError("MODEL_USE_DENIED", "采集用途必须独立配置");
  }
  const base_url = url.href.replace(/\/+$/, "");
  const suffix = edit.protocol === "ollama" ? "/api/chat" : "/chat/completions";
  const base = edit.protocol === "ollama" ? base_url.replace(/\/api$/, "") : base_url;
  const entry = {
    ...edit, base_url, service_id: edit.service_id ?? crypto.randomUUID(), version: edit.version + 1,
    purposes: [...edit.purposes], local_verified: false,
    destination: base.endsWith(suffix) ? base : base + suffix,
  };
  if (edit.service_id) {
    Object.assign(modelService(edit.service_id, edit.version), entry);
    modelSettings.credentials = modelSettings.credentials.filter((c) => c.service_id !== edit.service_id);
  } else modelSettings.services.push(entry);
  return changedModelSettings();
}

export function mockVerifyLocalModel(id: string, version: number) {
  const service = modelService(id, version);
  if (service.protocol !== "ollama" || service.purposes.includes("capture") || !isLoopback(service.base_url)) {
    throw new ApiError("MODEL_USE_DENIED", "只能核验回环地址上的 Ollama");
  }
  service.local_verified = true;
  return mockListModelServices();
}

export function mockStoreCredential(edit: CredentialEdit, key: string) {
  const service = modelService(edit.service_id, edit.service_version);
  if (!key.trim() || !edit.purposes.length || !edit.purposes.every((purpose) => service.purposes.includes(purpose))) {
    throw new ApiError("MODEL_USE_DENIED", "请检查凭据及用途");
  }
  if (edit.credential_id) mockDeleteCredential(edit.credential_id);
  modelSettings.credentials.push({ ...edit, purposes: [...edit.purposes], credential_id: crypto.randomUUID() });
  return changedModelSettings();
}

export function mockDeleteCredential(id: string) {
  const index = modelSettings.credentials.findIndex((entry) => entry.credential_id === id);
  if (index < 0) throw new ApiError("MODEL_USE_DENIED", "凭据已失效");
  modelSettings.credentials.splice(index, 1);
  return changedModelSettings();
}

export function mockSetTaskPolicy(task: Task, policy: ModelPolicy, fields: string[]) {
  const saved = currentTask(task);
  saved.manual_fields = [...fields];
  saved.model_policy = policy;
  return commitTask(saved);
}

function modelMasker() {
  const phones = new Map<string, string>();
  function phone(raw: string) {
    if (!phones.has(raw)) phones.set(raw, "[PHONE_" + (phones.size + 1) + "]");
    return phones.get(raw)!;
  }
  return (text: string) => text.replace(/星海银行/g, "[CLIENT_1]").replace(/1[3-9]\d{9}/g, phone)
    .replace(/\bsk-[\w-]+/g, "[SECRET_1]").replace(/[\w.+-]+@[\w.-]+/g, "[EMAIL_1]");
}

export function mockGetModelScope(task: Task, purpose: ReviewPurpose, pasted: string[], mask = modelMasker()): ModelScope {
  const saved = currentTask(task);
  const review = mockReviewMaterials(saved);
  const segments: ModelScope["segments"] = [];
  for (const doc of review.documents) {
    if (doc.id.startsWith("name-") || saved.manual_fields?.includes(doc.id)) continue;
    segments.push({ segment_id: doc.id, role: doc.id, label: doc.label, text: mask(doc.text), document_id: doc.id, row: null,
      source_text: doc.text, source_start: 0 });
  }
  if (purpose === "redact") {
    pasted.forEach((text, row) => {
      if (!text.trim()) return;
      segments.push({ segment_id: "paste-" + row, role: "pasted", label: "粘贴文字", text: mask(text), document_id: null, row,
        source_text: text, source_start: 0 });
    });
  } else {
    validateTraceLinks(saved, saved.trace_links);
    for (const { session_id, step_index, step_digest } of saved.trace_links) {
      const run = RECORDS.find((record) => record.entry.id === session_id)?.run;
      const step = run?.steps.find((entry) => entry.index === step_index);
      const message = step?.kind === "user" ? step.text : step?.kind === "tool_call" ? step.tool_name : null;
      if (message) segments.push({
        segment_id: "history-" + step_digest, label: "历史步骤 " + step_index,
        role: step?.kind === "user" ? "user" : "tool_name", text: mask(message), document_id: null, row: null,
      });
    }
  }
  const scope_id = hex64(JSON.stringify([saved.task_id, saved.revision, review.scope_id, purpose, pasted, segments]));
  return { scope_id, segments };
}

const modelPreviews = new Map<string, { task: Task; preview: ModelPreview; purpose: ReviewPurpose }>();
const modelResults = new Map<string, { task: Task; result: ModelResult; model: string; purpose: ReviewPurpose }>();

export function mockPrepareModelReview(task: Task, selection: ModelSelection): ModelPreview {
  const saved = currentTask(task);
  const { purpose, service_id, service_version, credential_id, model, scope_id, pasted, segments } = selection;
  const service = modelService(service_id, service_version);
  const credential = modelSettings.credentials.find((ref) => ref.credential_id === credential_id
    && ref.service_id === service_id && ref.service_version === service_version && ref.purposes.includes(purpose));
  const local = modelSettings.policy === "local" || saved.model_policy === "local";
  const anonymous = !credential_id && (service.protocol === "ollama" || isLoopback(service.base_url));
  if (modelSettings.policy === "manual" || saved.model_policy === "manual" || (local && !service.local_verified)
    || !service.purposes.includes(purpose) || model !== service.model || (!credential && !anonymous)) {
    throw new ApiError("MODEL_USE_DENIED", "请检查模型服务、策略和凭据用途");
  }
  const mask = modelMasker();
  const scope = mockGetModelScope(saved, purpose, pasted, mask);
  if (scope.scope_id !== scope_id || !segments.length || !segments.every((entry) =>
    scope.segments.some((item) => item.segment_id === entry.segment_id))) {
    throw new ApiError("PREVIEW_STALE", "请重新选择范围");
  }
  const masked = segments.map(({ segment_id, text }) => ({ segment_id, text: mask(text) }));
  const inputs: unknown[] = [];
  let batch: { segment_id: string; role?: string; text: string }[] = [];
  let length = 0;
  for (const item of masked) {
    if (purpose === "redact") {
      inputs.push(item);
      continue;
    }
    const size = Array.from(item.text).length;
    if (batch.length === 32 || length + size > 6000) {
      batch = [];
      length = 0;
    }
    if (!batch.length) inputs.push({ segments: batch });
    const role = scope.segments.find((s) => s.segment_id === item.segment_id)?.role;
    batch.push({ ...item, role });
    length += size;
  }
  const requests = inputs.map((input) => JSON.stringify({ model, stream: false, messages: [
    { role: "system", content: "只分析选中的文字并返回结构化建议，任务为 " + purpose },
    { role: "user", content: JSON.stringify(input) },
  ] }));
  const preview: ModelPreview = {
    preview_id: crypto.randomUUID(), expires_at: Date.now() + 300_000, requests, model,
    destination: service.destination, credential_alias: credential?.alias ?? null,
    local_checks: local ? requests.flatMap(() => ["status", "tags"].map((path) => service.destination.replace(/chat$/, path))) : [],
  };
  modelPreviews.set(preview.preview_id, { task: saved, preview, purpose });
  return structuredClone(preview);
}

export function mockConfirmModelSend(job_id: string): ModelResult {
  const pending = modelPreviews.get(job_id);
  modelPreviews.delete(job_id);
  if (!pending || pending.preview.expires_at <= Date.now()) throw new ApiError("PREVIEW_INVALID", "请重新预览");
  const { preview, purpose, task } = pending;
  currentTask(task);
  const total = preview.requests.length;
  const result: ModelResult = {
    job_id, total, sent: total, unknown: 0, error: null, status: "succeeded", suggestions: [], candidates: [], drafts: [],
  };
  for (const body of preview.requests) {
    const input = JSON.parse(JSON.parse(body).messages[1].content);
    const parts: { segment_id: string; text: string }[] = input.segments ?? [input];
    const segment_ids = parts.map((item) => item.segment_id);
    const text = parts.map((item) => item.text).join("、");
    if (purpose === "redact") {
      const segment_id = segment_ids[0];
      const original = text.match(/甲方|示例部门|客户简称/)?.[0];
      if (original) result.suggestions.push({ segment_id, original, replacement: "[客户]", reason: "可能识别客户" });
    } else if (purpose === "analyze" && !task.manual_fields?.includes("title")) {
      result.candidates.push({ segment_ids, title: text.slice(0, 48), owner: "待确认", dependencies: [], missing: [], evidence: text });
    } else if (purpose === "compose") {
      if (!task.manual_fields?.includes("instruction")) {
        result.drafts.push({ segment_ids, field: "instruction", model: preview.model, text: "请核对并完成「" + text + "」" });
      }
      if (parts.length > 1 && !task.manual_fields?.includes("answer_text")) {
        result.drafts.push({ segment_ids, field: "answer_text", model: preview.model, text: "待核对结果「" + text + "」" });
      }
    }
  }
  modelResults.set(job_id, { task, result, model: preview.model, purpose });
  return structuredClone(result);
}

export function mockCancelModelReview(id: string) {
  return modelPreviews.delete(id);
}

export function mockGetModelResult(id: string) {
  const result = modelResults.get(id)?.result;
  if (!result) throw new ApiError("PREVIEW_INVALID", "找不到本次模型作业");
  return structuredClone(result);
}

export function mockAcceptModelSuggestion(task: Task, id: string, index: number, additional: number[]) {
  const saved = currentTask(task);
  const job = modelResults.get(id);
  if (!job || job.task.task_id !== task.task_id || job.task.revision !== task.revision) {
    throw new ApiError("PREVIEW_STALE", "请重新核对任务材料");
  }
  const scope = mockGetModelScope(saved, job.purpose, []);
  const drafts = [index, ...additional].map((n) => {
    const candidate = job.result.candidates[n];
    const draft: ModelDraft | undefined = candidate ? {
      field: "title", text: candidate.title, segment_ids: candidate.segment_ids, model: job.model, evidence: candidate.evidence,
    } : job.result.drafts[n];
    if (!draft || saved.manual_fields?.includes(draft.field)) throw new ApiError("PREVIEW_STALE", "请重新核对任务材料");
    const source_labels = scope.segments.filter((s) => draft.segment_ids.includes(s.segment_id)).map((s) => s.label);
    const source_links = saved.trace_links.filter((link) => draft.segment_ids.includes("history-" + link.step_digest));
    const field = draft.field;
    const original = field === "title" || field === "instruction" || field === "answer_text" || field === "approach" ? saved[field] : "";
    const basis = draftBasis(saved, draft);
    return { ...draft, source_labels, source_links, original, basis, confirmed: false };
  });
  saved.ai_drafts = [...(saved.ai_drafts ?? []), ...drafts];
  return commitTask(saved);
}

function draftBasis(task: Task, draft: ModelDraft) {
  const report = mockReviewMaterials(task);
  const documents = report.documents.filter((doc) => draft.segment_ids.includes(doc.id));
  return hex64(JSON.stringify([report.rules_version, task.uses, documents, task.trace_links]));
}

export function mockReviewAiDraft(task: Task, index: number, action: "confirm" | "discard", text: string) {
  const saved = currentTask(task);
  const draft = saved.ai_drafts?.[index];
  if (!draft || draft.confirmed) throw new ApiError("PREVIEW_STALE", "请重新核对草稿");
  if (action === "discard") {
    saved.ai_drafts!.splice(index, 1);
  } else {
    const field = draft.field;
    if (!text.trim() || saved.manual_fields?.includes(field)) throw new ApiError("MODEL_USE_DENIED", "请手工填写");
    if (draftBasis(saved, draft) !== draft.basis) throw new ApiError("PREVIEW_STALE", "材料已更新，请重新确认");
    validateTraceLinks(saved, draft.source_links ?? []);
    if (field === "title" && draft.source_links?.length) saved.trace_links = draft.source_links;
    if (field === "title" || field === "instruction" || field === "answer_text" || field === "approach") {
      if (saved[field] !== draft.original) throw new ApiError("PREVIEW_STALE", "原文已更新，请重新确认");
      saved[field] = text;
      if (field === "answer_text") saved.answer_stale = false;
    }
    draft.text = text;
    draft.confirmed = true;
  }
  return commitTask(saved);
}

// 工作任务只存于演示进程，返回快照以模拟跨 IPC 传值。
const mockTasks = new Map<string, Task>();
const mockReviews = new Map<string, { scope: string; history: MaterialReview["documents"][]; confirmed: boolean }>();
const mockPreviews = new Map<string, DeliveryPreview>();
const mockDeliveries = new Map<string, DeliveryResult>();

export function mockCreateTask(): Task {
  const task: Task = {
    task_id: crypto.randomUUID(), schema_version: 1, revision: 1, target: "work", step: 1,
    title: "", instruction: "", approach: "", answer_text: "", uses: [], versions: [],
    trace_links: [], read_only: false, answer_stale: false,
  };
  mockTasks.set(task.task_id, task);
  return structuredClone(task);
}

export function mockListTasks(): Task[] {
  return structuredClone(Array.from(mockTasks.values()));
}

export function mockGetTask(id: string): Task {
  const task = mockTasks.get(id);
  if (!task) throw new ApiError("TASK_NOT_FOUND", "找不到任务");
  return structuredClone(task);
}

function currentTask(task: Task): Task {
  const saved = mockGetTask(task.task_id);
  if (saved.revision !== task.revision) throw new ApiError("TASK_CONFLICT", "草稿已更新，请重新打开");
  if (saved.read_only) throw new ApiError("TASK_READ_ONLY", "请升级应用");
  return saved;
}

function commitTask(next: Task): Task {
  next.revision++;
  mockTasks.set(next.task_id, next);
  return structuredClone(next);
}

export function mockSaveTask(task: Task, edit: TaskEdit): Task {
  const next = currentTask(task);
  const outputs = next.uses.filter((item) => item.role === "output");
  const removed = outputs.filter((old) => !edit.uses.some((u) => u.role === "output" && u.version_id === old.version_id));
  const stale = (item: TaskEdit["uses"][number]) => item.role === "answer" && removed.some((old) => item.version_id === old.version_id);
  const lostAnswer = next.uses.some(stale);
  const changedText = next.answer_text !== edit.answer_text && edit.answer_text.trim();
  const newAnswer = edit.uses.some((item) => item.role === "answer" && !next.uses.some((old) =>
    old.role === "answer" && old.version_id === item.version_id));
  const { pending_edits, ...fields } = edit;
  for (const [index, text] of Object.entries(pending_edits ?? {})) {
    const draft = next.ai_drafts?.[Number(index)];
    if (!draft || draft.confirmed || next.manual_fields?.includes(draft.field)) {
      throw new ApiError("TASK_INVALID", "请重新核对待确认的草稿");
    }
    draft.text = text;
  }
  Object.assign(next, JSON.parse(JSON.stringify(fields)));
  next.uses = next.uses.filter((item) => !stale(item));
  if (lostAnswer) next.answer_stale = true;
  if (changedText || newAnswer) next.answer_stale = false;
  return commitTask(next);
}

export function mockDeleteTask(task: Task): void {
  if (mockListTasks().some((t) => t.parent_id === task.task_id || t.dependencies?.includes(task.task_id))) {
    throw new ApiError("TASK_IN_USE", "请先解除关联的主子任务或依赖");
  }
  const saved = currentTask(task);
  if (captureActive(mockCaptures.get(saved.task_id))) throw new ApiError("CAPTURE_ACTIVE", "请先结束或取消采集");
  if (harborRuns.get(saved.task_id)?.some((item) => item.status === "running")) {
    throw new ApiError("HARBOR_ACTIVE", "请先结束或取消验证与评测");
  }
  mockCaptures.delete(saved.task_id);
  mockInstructions.delete(saved.task_id);
  harborDrafts.delete(saved.task_id);
  harborRuns.delete(saved.task_id);
  mockTasks.delete(saved.task_id);
}

function sourceDigest(record: MockRecord) {
  return record.run ? hex64(JSON.stringify([record.entry.cache_key, record.run.steps])) : null;
}

export function mockFindTaskSources(task: Task, ids: string[], versionId: string | null): SourceSession[] {
  const saved = currentTask(task);
  const version = saved.versions.find((v) => v.version_id === versionId);
  return ids.map((session_id) => {
    const rec = sessionVisible().find((r) => r.entry.id === session_id);
    const source_digest = rec ? sourceDigest(rec) : null;
    const session = { session_id, title: rec?.entry.title ?? session_id, source_digest, cache_key: rec?.entry.cache_key ?? "" };
    if (!rec?.run || !source_digest) {
      const problem = rec?.entry.status === "archived" ? "只读归档，请人工补充材料" : "无法读取会话，请人工补充材料";
      return { ...session, problem, steps: [] };
    }
    const { steps, adapter_version } = rec.run;
    const results = new Map(steps.filter((s) => s.kind === "tool_result" && s.tool_call_id)
      .map((step) => [step.tool_call_id, step.is_error]));
    let turn = 0;
    return { ...session, problem: null, steps: steps.map((step) => {
      if (step.kind === "user") turn++;
      const link = { session_id, step_index: step.index, adapter_version, source_digest, step_digest: hex64(source_digest + JSON.stringify(step)) };
      const args = (step.kind === "tool_result" ? step.result : step.args) as { file_path?: string; path?: string } | undefined;
      const candidate = args?.file_path || args?.path;
      const files: SourceFile[] = [];
      if (candidate) {
        const file = rec.collected.find((f) => f.path === candidate || f.rel_path === candidate);
        const path = file?.path ?? candidate;
        const matches: SourceFile["matches"] = [];
        if (version && version.source_path === path) matches.push("path");
        if (version && version.file_name === path.split(/[\\/]/).pop()) matches.push("name");
        if (version && version.sha256 === file?.sha256) matches.push("sha256");
        const windowsPath = path.replaceAll("\\", "/");
        const path_key = /^[a-z]:\//i.test(windowsPath) ? windowsPath.toLowerCase() : path.startsWith("/") ? path : null;
        files.push({ path, path_key, write: step.kind === "tool_call" && /^(write|edit|apply_patch|create_file)$/i.test(step.tool_name ?? ""),
          sha256: file?.sha256 ?? null, status: !file ? "unresolved" : file.exists ? "current" : "missing",
          mtime_ms: file?.mtime_ms ?? null, matches });
      }
      const resultError = step.kind === "tool_call" ? results.get(step.tool_call_id) : undefined;
      return { link, turn, kind: step.kind, text: step.kind === "user" ? step.text ?? null : null,
        tool_name: step.tool_name ?? null, tool_call_id: step.tool_call_id ?? null, ts: step.ts ?? null, is_error: step.is_error ?? resultError ?? null, files };
    }) };
  });
}

function validateTraceLinks(task: Task, links: TraceLink[]) {
  const ids = Array.from(new Set(links.map((link) => link.session_id)));
  const sessions = mockFindTaskSources(task, ids, null);
  const valid = new Set(sessions.flatMap((session) => session.steps.map(({ link }) => JSON.stringify(link))));
  if (links.some((link) => !valid.has(JSON.stringify(link)))) throw new ApiError("TRACE_STALE", "历史来源已更新，请重新选择");
}

export function mockSaveTraceLinks(task: Task, edit: LinkEdit) {
  const next = currentTask(task);
  validateTraceLinks(next, edit.links);
  const seen = new Set<string>();
  const queue = [...edit.dependencies];
  if (edit.parent_id) queue.push(edit.parent_id);
  while (queue.length) {
    const id = queue.pop()!;
    if (seen.has(id)) continue;
    if (id === next.task_id) throw new ApiError("TASK_RELATION_CYCLE", "主子任务或依赖形成循环，请调整关系");
    seen.add(id);
    const linked = mockGetTask(id);
    if (linked.parent_id) queue.push(linked.parent_id);
    queue.push(...(linked.dependencies ?? []));
  }
  next.trace_links = edit.links.map((link) => ({ ...link }));
  next.parent_id = edit.parent_id;
  next.dependencies = [...edit.dependencies];
  return commitTask(next);
}

export function mockPickMaterial(role: MaterialRole): string {
  const name = { input: "订单.xlsx", output: "汇总.xlsx", answer: "修正版.xlsx" }[role];
  return "D:/MockHome/" + name;
}

export function mockImportMaterial(task: Task, path: string, role?: MaterialRole, parentId?: string): Task {
  const next = currentTask(task);
  const file_name = path.split(/[\\/]/).pop();
  if (!file_name) throw new ApiError("MATERIAL_INVALID", "请选择普通文件");
  const version_id = crypto.randomUUID();
  next.versions.push({
    version_id, file_name, source_path: path, size: 4882, sha256: hex64(path),
    created_at: new Date().toISOString(), parent_id: parentId ?? null,
  });
  if (role) {
    next.uses.push({ version_id, role, file_name });
    if (role === "answer") next.answer_stale = false;
  } else {
    const linked = next.uses.some((u) => u.role === "output" && u.version_id === parentId);
    if (linked && next.uses.some((u) => u.role === "answer" && u.version_id === parentId)) {
      next.answer_stale = true;
      next.uses = next.uses.filter((u) => u.role !== "answer" || u.version_id !== parentId);
    }
    for (const use of next.uses) if (use.version_id === parentId) use.version_id = version_id;
  }
  return commitTask(next);
}

export function mockCreateWorkCopy(task: Task, versionId: string): string {
  const version = currentTask(task).versions.find((v) => v.version_id === versionId);
  if (!version) throw new ApiError("MATERIAL_INVALID", "请选择材料版本");
  return "D:/MockHome/working/" + version.file_name;
}

function mockScope(task: Task): string {
  return hex64(JSON.stringify([task.task_id, task.title, task.instruction, task.approach,
    task.answer_text, task.uses, mockLexicon]));
}

function reviewHistory(task: Task) {
  const scope = mockScope(task);
  const cached = mockReviews.get(task.task_id);
  if (cached?.scope === scope) return cached;
  const original = [
    ["title", "任务名称", task.title], ["instruction", "任务说明", task.instruction],
    ["approach", "人工做法", task.approach], ["answer_text", "文字答案", task.answer_text],
    ...task.uses.map((u, index) => ["name-" + index, "文件名 · " + u.file_name, u.file_name]),
  ];
  const documents = original.filter(([, , text]) => text).map(([id, label, text]) => ({
    id, label, text, original: text, suggestions: [],
  }));
  const state = { scope, history: [documents], confirmed: false };
  mockReviews.set(task.task_id, state);
  return state;
}

export function mockReviewMaterials(task: Task): MaterialReview {
  const saved = currentTask(task);
  const state = reviewHistory(saved);
  const documents: MaterialReview["documents"] = structuredClone(state.history.at(-1)!);
  for (const doc of documents) {
    for (const match of doc.text.matchAll(/星海银行|1[3-9]\d{9}/g)) {
      const client = match[0] === "星海银行";
      doc.suggestions.push({
        id: doc.id + ":" + match.index, original: match[0],
        rule_id: client ? "business.exact" : "pii.phone_cn", replacement: client ? "[CLIENT_1]" : "[PHONE_1]",
        line: doc.text.slice(0, match.index).split("\n").length,
      });
    }
  }
  const attachments = saved.versions.filter((v) => saved.uses.some((u) => u.version_id === v.version_id))
    .map((v) => ({ ...v, manual: !/\.(csv|txt|md)$/i.test(v.file_name), problem: null }));
  return {
    documents, attachments, confirmed: state.confirmed, can_undo: state.history.length > 1,
    missing_input: !saved.uses.some((u) => u.role === "input"), rules_version: MOCK_RULESET_VERSION,
    scope_id: state.scope + state.history.length,
  };
}

export function mockApplyReview(task: Task, scope: string, action: ReviewAction): Task {
  const saved = currentTask(task);
  const state = reviewHistory(saved);
  const report = mockReviewMaterials(saved);
  if (report.scope_id !== scope) throw new ApiError("REVIEW_STALE", "请重新检查材料");
  if (action.kind === "confirm") {
    const missing = report.attachments.some((v) => v.manual && !action.version_ids.includes(v.version_id));
    if (missing || !action.business_checked || report.documents.some((doc) => doc.suggestions.length)) {
      throw new ApiError("REVIEW_REQUIRED", "请完成材料复核和业务核对");
    }
  } else if (action.kind === "undo") {
    if (state.history.length <= 1) throw new ApiError("REVIEW_STALE", "没有可撤销的替换");
    state.history.pop();
  } else {
    for (const doc of report.documents) {
      if (action.kind === "replace") {
        for (const suggestion of [...doc.suggestions].reverse()) {
          if (!action.fragment_ids.includes(suggestion.id)) continue;
          const at = Number(suggestion.id.split(":").pop());
          doc.text = doc.text.slice(0, at) + (action.replacement ?? suggestion.replacement)
            + doc.text.slice(at + suggestion.original.length);
        }
      } else if (action.all) {
        doc.text = doc.text.split(action.selected).join(action.replacement);
      } else if (doc.id === action.document_id && doc.text.startsWith(action.before + action.selected)) {
        doc.text = action.before + action.replacement + doc.text.slice(action.before.length + action.selected.length);
      }
      doc.suggestions = [];
    }
    state.history.push(report.documents);
  }
  state.confirmed = action.kind === "confirm";
  return commitTask(saved);
}

export function mockPreviewDelivery(task: Task, package_name: string, format: DeliveryFormat): DeliveryPreview {
  const review = mockReviewMaterials(task);
  if (!review.confirmed || !package_name.trim() || /[\\/:*?"<>|]/.test(package_name)) {
    throw new ApiError("REVIEW_REQUIRED", "请核对包名并完成材料复核");
  }
  const entries: DeliveryPreview["entries"] = [];
  const field = (id: string) => review.documents.find((doc) => doc.id === id)?.text ?? "";
  const paths: string[] = [];
  task.uses.forEach((u, index) => {
    const linked = task.uses.findIndex((other) => other.role === "output" && other.version_id === u.version_id);
    if (u.role === "answer" && linked >= 0) {
      paths.push("output/" + field("name-" + linked));
      return;
    }
    const v = review.attachments.find((item) => item.version_id === u.version_id)!;
    const path = u.role + "/" + field("name-" + index);
    if (u.role === "answer") paths.push(path);
    entries.push({ path, size: 4882, sha256: v.sha256, version_id: v.version_id, manual: v.manual, text: null });
  });
  const answer = [field("answer_text"), ...paths].filter(Boolean).join("\n");
  if (review.missing_input || !task.uses.some((u) => u.role === "output") || !field("approach").trim() || !answer.trim() || task.answer_stale) {
    throw new ApiError("DELIVERY_INCOMPLETE", "请补齐输入、输出、人工做法和答案");
  }
  for (const [path, text] of [["approach.md", field("approach")], ["answer.md", answer], ["instruction.md", field("instruction")]]) {
    if (text) entries.push({ path, text, size: new TextEncoder().encode(text).length, sha256: hex64(text), version_id: null, manual: false });
  }
  if (new Set(entries.map((e) => e.path.toLowerCase())).size !== entries.length) {
    throw new ApiError("DELIVERY_PATH", "文件名重复，请修改出包名");
  }
  const preview = { task_id: task.task_id, revision: task.revision, job_id: crypto.randomUUID(),
    package_name, format, scope_id: review.scope_id, entries };
  mockPreviews.set(preview.job_id, preview);
  return structuredClone(preview);
}

export function mockStartDelivery(job_id: string, out_dir: string, confirmed_paths?: string[]): DeliveryResult {
  if (mockDeliveries.has(job_id)) return mockGetDeliveryResult(job_id);
  const preview = mockPreviews.get(job_id);
  if (!preview || preview.revision !== mockGetTask(preview.task_id).revision) {
    throw new ApiError("PREVIEW_STALE", "请重新预览交付清单");
  }
  const attempt = captureJobs.get(job_id);
  if (attempt && (attempt !== mockCaptures.get(preview.task_id)?.attempt_id
    || preview.entries.some((entry) => entry.manual && !confirmed_paths?.includes(entry.path)))) {
    throw new ApiError("NATIVE_TRACE_BLOCKED", "请核对本轮原件与所有人工复核文件");
  }
  const result: DeliveryResult = { job_id, status: "running", done: 0, total: preview.entries.length, path: null, error: null };
  mockDeliveries.set(job_id, result);
  setTimeout(() => {
    if (result.status !== "running") return;
    result.done = result.total;
    result.status = "succeeded";
    result.path = out_dir + "/" + preview.package_name + (preview.format === "zip" ? ".zip" : "");
  }, 350);
  return structuredClone(result);
}

export function mockCancelDelivery(job: string): boolean {
  const result = mockDeliveries.get(job);
  if (result?.status !== "running") return false;
  result.status = "cancelled";
  return true;
}

export function mockGetDeliveryResult(job: string): DeliveryResult {
  const result = mockDeliveries.get(job);
  if (!result) throw new ApiError("DELIVERY_NOT_FOUND", "找不到交付记录");
  return structuredClone(result);
}

// 采集和评测只使用已授权的服务与专用凭据引用。
function executionService(task: Task, request: ExecutionModel, purpose: "capture" | "evaluate") {
  const service = modelService(request.service_id, request.service_version);
  const credential = modelSettings.credentials.find((entry) => entry.credential_id === request.credential_id
    && entry.service_id === service.service_id && entry.service_version === service.version
    && entry.purposes.length === 1 && entry.purposes[0] === purpose);
  const policies = [task.model_policy, modelSettings.policy];
  if (!credential || policies.includes("manual") || (policies.includes("local") && !service.local_verified)
    || !service.purposes.includes(purpose) || service.protocol !== "openai" || service.model !== request.model) {
    throw new ApiError("MODEL_USE_DENIED", "请核对模型服务、策略和凭据用途");
  }
  return service;
}

const mockCaptures = new Map<string, CaptureStatus>();
const mockInstructions = new Map<string, string>();
const captureJobs = new Map<string, string>();

export function mockGetAgentCapabilities(): AgentCapability[] {
  return [{
    agent_id: "codex", name: "Codex CLI", version: "0.180.0", workspace_root: "D:/MockHome/captures",
    interactive: false, automatic: true, full_access: false, model_address: true, new_session: true,
    native_jsonl: true, authentication: "Bearer · 专用环境凭据", reason: null,
  }];
}

export function mockPreviewCaptureSource(task_id: string, source_dir: string): CaptureSource {
  mockGetTask(task_id);
  return { digest: hex64(source_dir), files: ["订单.xlsx", "说明.md"], excluded: [".git", ".env"], git_status: "M 说明.md" };
}

function captureActive(run?: CaptureStatus) {
  return run && ["running", "preparing", "collecting"].includes(run.status);
}

export function mockStartCapture(request: CaptureRequest): CaptureStatus {
  const { task_id, attempt_id, revision, agent_id, model, source_dir, rerun_from } = request;
  const task = mockGetTask(task_id);
  if (task.revision !== revision) throw new ApiError("TASK_CONFLICT", "草稿已更新，请重新打开");
  const last = mockCaptures.get(task_id);
  if (last?.attempt_id === attempt_id) return structuredClone(last);
  if (captureActive(last)) throw new ApiError("CAPTURE_ACTIVE", "已有运行正在进行");
  if (!task.instruction.trim() || agent_id !== "codex" || (rerun_from && rerun_from !== last?.attempt_id)
    || (last?.revision === revision && !rerun_from)) throw new ApiError("CAPTURE_INVALID", "请核对需求和本次采集");
  const service = executionService(task, request, "capture");
  const [agent] = mockGetAgentCapabilities();
  const source = source_dir ? mockPreviewCaptureSource(task_id, source_dir) : null;
  if ((source?.digest ?? null) !== request.source_digest) throw new ApiError("CAPTURE_BASELINE_CHANGED", "项目已更新，请重新选择");
  const original = rerun_from ? last : null;
  const run: CaptureStatus = {
    task_id, revision, attempt_id, agent_id, model, version: agent.version,
    source_dir: source_dir ?? original?.source_dir ?? null, git_status: source?.git_status ?? original?.git_status ?? null,
    destination: service.destination.replace(/\/chat\/completions$/, "/responses"),
    workspace: [agent.workspace_root, task_id, attempt_id, "work"].join("/"),
    status: "running", candidates: [], error: null, trace: null, diff: null,
  };
  mockCaptures.set(task_id, run);
  mockInstructions.set(task_id, task.instruction);
  return structuredClone(run);
}

export function mockGetCaptureStatus(task_id: string): CaptureStatus | null {
  const run = mockCaptures.get(task_id);
  if (!run) return null;
  if (run.status === "running") run.status = "collecting";
  else if (run.status === "collecting" && !run.candidates.length) {
    const session_id = crypto.randomUUID();
    const content = [
      { type: "session_meta", payload: { id: session_id, model: run.model, cwd: run.workspace } },
      { type: "event_msg", payload: { type: "user_message", message: mockInstructions.get(task_id) } },
      { type: "event_msg", payload: { type: "agent_message", message: "完成" } },
      { type: "turn.completed" },
    ].map((event) => JSON.stringify(event)).join("\r\n");
    run.trace = {
      session_id, name: "rollout-" + session_id + ".jsonl", model: run.model, warnings: [],
      sha256: hex64(content), size: new TextEncoder().encode(content).length, content,
    };
    run.diff = {
      git: !!run.source_dir, warnings: [], patch: run.source_dir ? "diff --git a/codex-answer.md b/codex-answer.md\n" : null,
      changes: [{ path: "codex-answer.md", kind: "added", size: 6, sha256: hex64("完成") }],
    };
    run.status = "review";
  }
  return structuredClone(run);
}

export function mockFinishCapture(
  task_id: string, attempt: string, action: CaptureAction, candidate: string | null,
): CaptureStatus {
  const run = mockCaptures.get(task_id);
  if (run?.attempt_id !== attempt) throw new ApiError("CAPTURE_INVALID", "采集已更新，请刷新状态");
  if (action === "cancel" && (captureActive(run) || run.status === "review")) run.status = "cancelled";
  else if (action === "confirm" && run.status === "review") run.status = "ready";
  else if (action === "collect" && run.candidates.some((item) => item.candidate_id === candidate)) run.candidates = [];
  else throw new ApiError("CAPTURE_INVALID", "请核对采集状态");
  return structuredClone(run);
}

export function mockPreviewCaptureDelivery(
  task: Task, attempt: string, package_name: string, format: DeliveryFormat, template: CaptureTemplate,
): DeliveryPreview {
  const saved = currentTask(task);
  const run = mockCaptures.get(task.task_id);
  if (run?.attempt_id !== attempt || run.revision !== saved.revision || run.status !== "ready" || !run.trace || !run.diff) {
    throw new ApiError("NATIVE_TRACE_BLOCKED", "请核对本轮完整原件与清单");
  }
  if (template.require_patch && !run.diff.patch) throw new ApiError("DELIVERY_INVALID", "当前模板要求可重放的完整补丁");
  const entries: DeliveryPreview["entries"] = [{
    path: "native/" + run.trace.name, size: run.trace.size, sha256: run.trace.sha256,
    manual: true, text: null, version_id: run.trace.session_id,
  }];
  function add(path: string, text: string) {
    entries.push({ path, text, size: new TextEncoder().encode(text).length, sha256: hex64(text), manual: false, version_id: null });
  }
  if (template.include_input) {
    const inputs = run.source_dir ? mockPreviewCaptureSource(task.task_id, run.source_dir).files
      : saved.uses.filter((item) => item.role === "input").map((item) => item.file_name);
    if (!inputs.length) throw new ApiError("DELIVERY_INVALID", "请添加输入后重新采集");
    for (const file of inputs) {
      entries.push({ path: "input/" + file, text: null, size: 4882, sha256: hex64(file), manual: true, version_id: null });
    }
  }
  if (template.include_instruction) add("instruction.md", saved.instruction);
  if (template.include_output || template.require_output) add("output/codex-answer.md", "完成");
  add("changes.json", JSON.stringify(run.diff.changes));
  if (run.diff.patch && (template.include_patch || template.require_patch)) add("changes.patch", run.diff.patch);
  const preview = { task_id: task.task_id, revision: saved.revision, job_id: crypto.randomUUID(), package_name,
    format, scope_id: hex64(JSON.stringify(entries)), entries };
  mockPreviews.set(preview.job_id, preview);
  captureJobs.set(preview.job_id, attempt);
  return structuredClone(preview);
}

// 直接展示同一份模板文本，模拟目录、作业和得分。演示进程不会执行脚本。
const harborTemplates = import.meta.glob<string>([
  "../../crates/tl-app/templates/harbor/sales-summary/{instruction.md,task.toml}",
  "../../crates/tl-app/templates/harbor/sales-summary/{environment,solution,tests}/*",
], { query: "?raw", import: "default", eager: true });
const harborDrafts = new Map<string, HarborTask>();
const harborRuns = new Map<string, HarborRun[]>();

function harborText(path: string, content: string): HarborFile {
  const editable = ["instruction.md", "solution/solve.py", "solution/solve.sh", "tests/test.sh", "tests/verify.py"].includes(path);
  return { path, content, editable, size: new TextEncoder().encode(content).length, sha256: hex64(content) };
}

function saveHarborDraft(task_id: string, version_id: string, output_name: string, requirement: string, files: HarborFile[]) {
  const digest = hex64(JSON.stringify(files));
  const directory = ["D:/MockHome/harbor", task_id, digest, "sales-summary"].join("/");
  const draft = { task_id, version_id, output_name, requirement, directory, digest, files, stale_reason: null };
  harborDrafts.set(task_id, draft);
  return structuredClone(draft);
}

export function mockGetHarborTask(task_id: string): HarborTask | null {
  const draft = harborDrafts.get(task_id);
  if (!draft) return null;
  const task = mockGetTask(task_id);
  const current = task.uses.some((use) => use.role === "input" && use.version_id === draft.version_id);
  if (!current || !mockReviewMaterials(task).confirmed) {
    return { ...draft, directory: "", files: [], stale_reason: "材料有变动，请重新核对并生成任务" };
  }
  return structuredClone(draft);
}

function currentHarbor(task_id: string, digest: string) {
  const draft = mockGetHarborTask(task_id);
  if (draft?.digest !== digest || draft.stale_reason) throw new ApiError("HARBOR_CHANGED", "任务已更改，请重新核对");
  return draft;
}

export function mockBuildHarborTask(request: HarborBuild): HarborTask {
  const { task_id, version_id, output_name, requirement } = request;
  const task = mockGetTask(task_id);
  if (request.revision !== task.revision) throw new ApiError("TASK_CONFLICT", "草稿已更新，请重新打开");
  if ((harborDrafts.get(task_id)?.digest ?? null) !== request.previous_digest) {
    throw new ApiError("HARBOR_CHANGED", "目录已更新，请重新核对");
  }
  const input = task.versions.find((v) => v.version_id === version_id && /\.xlsx$/i.test(v.file_name));
  if (!input || !task.uses.some((use) => use.version_id === version_id && use.role === "input") || !mockReviewMaterials(task).confirmed) {
    throw new ApiError("REVIEW_REQUIRED", "请选择已复核的订单 XLSX");
  }
  if (/标准答案|\.jsonl/i.test(requirement)) throw new ApiError("HARBOR_CONTENT", "请移除答案和会话");
  const files = Object.entries(harborTemplates).map(([key, template]) => {
    const path = key.split("/sales-summary/")[1];
    let content = template.replaceAll("汇总.xlsx", output_name);
    if (path === "instruction.md" && requirement.trim()) content += "\n" + requirement.trim() + "\n";
    return harborText(path, content);
  });
  for (const path of ["environment/input/订单.xlsx", "tests/订单.xlsx"]) {
    files.push({ path, editable: false, content: null, size: input.size, sha256: input.sha256 });
  }
  return saveHarborDraft(task_id, version_id, output_name, requirement, files);
}

export function mockSaveHarborFile(task_id: string, digest: string, path: string, content: string): HarborTask {
  const draft = currentHarbor(task_id, digest);
  const item = draft.files.find((file) => file.path === path);
  if (/标准答案|\.jsonl/i.test(content)) throw new ApiError("HARBOR_CONTENT", "请移除答案和会话");
  if (!item?.editable || !content.trim()) {
    throw new ApiError("HARBOR_CONTENT", "请核对文件内容和可编辑范围");
  }
  Object.assign(item, harborText(path, content.replaceAll("\r\n", "\n")));
  return saveHarborDraft(task_id, draft.version_id, draft.output_name, draft.requirement, draft.files);
}

export function mockProbeHarbor(): HarborProbe {
  return { available: true, image: "sha256:" + hex64("harbor"), version: "0.32.0", docker: "linux 29.0 · 模拟环境", reason: null };
}

function harborPassed(task_id: string, digest: string) {
  const last = harborRuns.get(task_id)?.find((run) => !run.evaluation);
  return last?.digest === digest && last.image === mockProbeHarbor().image && last.status === "passed";
}

export function mockExportHarborTask(task_id: string, digest: string, out_dir: string, format: DeliveryFormat) {
  currentHarbor(task_id, digest);
  const name = harborPassed(task_id, digest) ? "sales-summary" : "sales-summary-未验证";
  return out_dir + "/" + name + (format === "zip" ? ".zip" : "");
}

export function mockStartHarborCheck(task_id: string, digest: string, image: string, evaluation?: HarborEvaluation): HarborRun {
  currentHarbor(task_id, digest);
  const probe = mockProbeHarbor();
  if (image !== probe.image) throw new ApiError("HARBOR_CHANGED", "镜像已改变，请重新检测");
  const history = harborRuns.get(task_id) ?? [];
  if (history.some((run) => run.status === "running")) throw new ApiError("HARBOR_ACTIVE", "已有验证或试跑在进行");
  const service = evaluation ? executionService(mockGetTask(task_id), evaluation, "evaluate") : null;
  const job_id = crypto.randomUUID();
  const record: HarborRun = {
    task_id, job_id, image, digest, started_at: new Date().toISOString(), version: probe.version,
    directory: ["D:/MockHome/harbor", task_id, "runs", job_id].join("/"), duration_ms: 0,
    stage: evaluation ? "evaluation" : "lint", status: "running", evaluation: !!evaluation,
    model: service?.model ?? null, destination: service?.destination ?? null, trials: [], error: null,
  };
  harborRuns.set(task_id, [record, ...history]);
  return structuredClone(record);
}

export function mockStartHarborEvaluation(request: HarborEvaluation): HarborRun {
  const { task_id, digest, image } = request;
  if (!harborPassed(task_id, digest)) throw new ApiError("HARBOR_UNVERIFIED", "请先验证这个版本的任务");
  return mockStartHarborCheck(task_id, digest, image, request);
}

export function mockCancelHarborCheck(task_id: string, job_id: string): HarborRun {
  const run = harborRuns.get(task_id)?.find((entry) => entry.job_id === job_id);
  if (!run) throw new ApiError("HARBOR_RESULT_INVALID", "找不到作业");
  if (run.status === "running") run.status = "cancelled";
  return structuredClone(run);
}

export function mockHarborActive(): boolean {
  return Array.from(harborRuns.values()).some((runs) => runs.some((run) => run.status === "running"));
}

export function mockGetHarborResult(task_id: string): HarborRun[] {
  const history = harborRuns.get(task_id) ?? [];
  const draft = mockGetHarborTask(task_id);
  for (const run of history) {
    if (run.status !== "running") continue;
    const agents = run.evaluation ? ["terminus-2"] : ["oracle", "nop", "wrong-amount"];
    const agent = agents[run.trials.length];
    run.stage = run.evaluation ? "evaluation" : (["oracle", "nop", "wrong"] as const)[run.trials.length];
    run.trials.push({ agent, trial_name: agent + "-demo", reward: agent === "oracle" ? 1 : 0,
      input_tokens: run.evaluation ? 320 : null, output_tokens: run.evaluation ? 153 : null, duration_ms: 350 });
    run.duration_ms += 350;
    if (run.trials.length === agents.length) run.status = "passed";
  }
  return structuredClone(history).map((run) => {
    if (run.status === "passed" && (run.digest !== draft?.digest || draft.stale_reason)) run.status = "stale";
    return run;
  });
}
