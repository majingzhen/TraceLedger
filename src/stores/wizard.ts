// 导出向导 store：步骤、选择、档位、批次结果与进度事件（内存持久，切换页面不丢）。
import { defineStore } from "pinia";
import { computed, reactive, ref } from "vue";
import * as api from "../api";
import {
  toApiError,
  type ExportBatchResult,
  type ExportJobResult,
  type ExportProgress,
  type ExportRequest,
  type ExportStageName,
  type Profile,
  type StageState,
} from "../api/types";
import type { RouteState } from "../router";

export type WizardRunState = "idle" | "running" | "failed" | "cancelled" | "done";

export const STAGE_ORDER: ExportStageName[] = ["align", "redact", "pack", "rescan"];
export const STAGE_LABELS: Record<ExportStageName, string> = {
  align: "对齐文件与 Git 变更",
  redact: "脱敏 RedactEngine",
  pack: "打包 Packager",
  rescan: "整包复扫",
};

export interface StageView {
  stage: ExportStageName;
  state: StageState;
  detail: string | null;
}

type StageMap = Partial<Record<ExportStageName, { state: StageState; detail: string | null }>>;

function initialPickFilters() {
  return { tool: "", project: null as string | null, keyword: "", review: false, page: 1, pageSize: 5 };
}

export const useWizardStore = defineStore("wizard", () => {
  const step = ref(1);
  const pickFilters = reactive(initialPickFilters());
  const selectedIds = ref<string[]>([]);
  const profile = ref<Profile>("annotation");
  const internalConfirmed = ref(false);
  const outDir = ref<string | null>(null);

  const runState = ref<WizardRunState>("idle");
  const batchId = ref<string | null>(null);
  const activeJobId = ref<string | null>(null);
  const jobIds = ref<string[]>([]);
  const result = ref<ExportBatchResult | null>(null);
  const startError = ref<string | null>(null);
  const cancelling = ref(false);
  const startedAtMs = ref(0);
  const events = ref<ExportProgress[]>([]);
  const stages = reactive<Record<string, StageMap>>({});
  const jobStates = reactive<Record<string, string>>({});
  const initialized = ref(false);

  let earlyEvents: ExportProgress[] = [];
  let polling = false;

  const running = computed(() => runState.value === "running");
  const selectedCount = computed(() => selectedIds.value.length);
  const request = computed<ExportRequest>(() => ({
    session_ids: [...selectedIds.value],
    profile: profile.value,
    out_dir: outDir.value,
  }));

  function clearBatch(): void {
    batchId.value = null;
    activeJobId.value = null;
    jobIds.value = [];
    result.value = null;
    events.value = [];
    earlyEvents = [];
    startError.value = null;
    cancelling.value = false;
    for (const k of Object.keys(stages)) delete stages[k];
    for (const k of Object.keys(jobStates)) delete jobStates[k];
  }

  /** 清空到步 1（保留在向导内）。 */
  function resetToStart(defaultProfile: Profile): void {
    step.value = 1;
    Object.assign(pickFilters, initialPickFilters());
    selectedIds.value = [];
    profile.value = defaultProfile;
    internalConfirmed.value = false;
    outDir.value = null;
    runState.value = "idle";
    clearBatch();
  }

  /** 首页 B / 侧栏「开始新导出」/ 继续导出：运行中忽略。 */
  function startNew(defaultProfile: Profile): boolean {
    if (step.value === 5 && runState.value === "running") return false;
    resetToStart(defaultProfile);
    return true;
  }

  /** 列表/详情「导出所选 / 导出此会话」→ 步 2，带入选中的会话。 */
  function enterWithSelection(ids: string[], defaultProfile: Profile): void {
    const unique = Array.from(new Set(ids.filter(Boolean)));
    selectedIds.value = unique;
    Object.assign(pickFilters, initialPickFilters(), { review: unique.length > 0 });
    step.value = unique.length > 0 ? 2 : 1;
    profile.value = defaultProfile;
    internalConfirmed.value = false;
    runState.value = "idle";
    clearBatch();
  }

  /** 从 hash 恢复步骤与档位（刷新场景：无选择时至多停在步 1）。 */
  function applyRoute(route: RouteState): void {
    if (runState.value === "running") return;
    if (route.profile) {
      if (route.profile !== profile.value) {
        profile.value = route.profile;
        internalConfirmed.value = false;
      }
    }
    if (route.step && route.step >= 1 && route.step <= 5) {
      if (route.step > 1 && selectedIds.value.length === 0) step.value = 1;
      else if (route.step === 5 && !batchId.value && runState.value === "idle") step.value = 1;
      else step.value = route.step;
    }
  }

  function setProfile(next: Profile): void {
    if (next === profile.value) return;
    profile.value = next;
    internalConfirmed.value = false;
  }

  function confirmInternal(): void {
    profile.value = "internal";
    internalConfirmed.value = true;
  }

  function toggleSelect(id: string): void {
    if (selectedIds.value.includes(id)) {
      selectedIds.value = selectedIds.value.filter((x) => x !== id);
    } else {
      selectedIds.value = [...selectedIds.value, id];
    }
  }

  function goStep(next: number): void {
    if (next >= 1 && next <= 5) step.value = next;
  }

  function applyProgress(p: ExportProgress): void {
    if (jobIds.value.length === 0) {
      if (batchId.value === null) earlyEvents.push(p);
      return;
    }
    if (!jobIds.value.includes(p.job_id)) return;
    events.value = [...events.value, p];
    const map = stages[p.job_id] ?? (stages[p.job_id] = {});
    map[p.stage] = { state: p.stage_state, detail: p.stage_detail ?? null };
    jobStates[p.job_id] = p.job_state;
    if (runState.value === "running" && hasTerminalEvents()) void finalizeBatch();
  }

  function stagesFor(jobId: string): StageView[] {
    const map = stages[jobId] ?? {};
    return STAGE_ORDER.map((stage) => ({
      stage,
      state: map[stage]?.state ?? "pending",
      detail: map[stage]?.detail ?? null,
    }));
  }

  function hasTerminalEvents(): boolean {
    if (jobIds.value.length === 0) return false;
    return jobIds.value.every((id) => {
      const st = jobStates[id];
      return st === "succeeded" || st === "failed" || st === "cancelled";
    });
  }

  function applyBatchResult(res: ExportBatchResult): void {
    result.value = res;
    const succ = res.jobs.filter((j) => j.status === "succeeded").length;
    const fail = res.jobs.filter((j) => j.status === "failed").length;
    if (succ > 0) runState.value = "done";
    else if (fail > 0) runState.value = "failed";
    else runState.value = "cancelled";
    cancelling.value = false;
  }

  /** 拉取批次结果；后端在最后一个事件后才写入结果，因此带重试。 */
  async function finalizeBatch(): Promise<void> {
    const id = batchId.value;
    if (!id || polling) return;
    polling = true;
    try {
      for (let i = 0; i < 20; i++) {
        const res = await api.getExportResult(id);
        if (res) {
          applyBatchResult(res);
          return;
        }
        await new Promise((r) => setTimeout(r, 80));
      }
    } catch {
      // 查询失败时保持运行态，可再次触发
    } finally {
      polling = false;
    }
  }

  /** 运行态兜底轮询：当事件丢失（或全部取消）时仍能收敛到结果。 */
  function maybeFinalize(): void {
    if (runState.value !== "running") return;
    if (!batchId.value) return;
    if (hasTerminalEvents() || cancelling.value) void finalizeBatch();
  }

  async function startExport(reqOverride?: ExportRequest): Promise<boolean> {
    if (runState.value === "running") return false;
    startError.value = null;
    const req = reqOverride ?? { ...request.value };
    clearBatch();
    runState.value = "idle";
    earlyEvents = [];
    try {
      const res = await api.startExport(req);
      batchId.value = res.batch_id;
      activeJobId.value = res.batch_id;
      jobIds.value = res.job_ids;
      for (const ev of earlyEvents) {
        if (res.job_ids.includes(ev.job_id)) applyProgress(ev);
      }
      earlyEvents = [];
      runState.value = "running";
      startedAtMs.value = Date.now();
      step.value = 5;
      return true;
    } catch (err) {
      startError.value = toApiError(err).message;
      return false;
    }
  }

  async function cancelExport(): Promise<void> {
    if (!batchId.value || cancelling.value) return;
    cancelling.value = true;
    try {
      await api.cancelExport(batchId.value);
      // 事件流会推进到 cancelled 终态；若结果仍为空，稍后兜底拉取
      if (runState.value === "running") {
        setTimeout(() => {
          void (async () => {
            if (runState.value !== "running" || !batchId.value) return;
            try {
              const res = await api.getExportResult(batchId.value);
              if (res) applyBatchResult(res);
            } catch {
              // 忽略
            }
          })();
        }, 900);
      }
    } catch (err) {
      cancelling.value = false;
      throw toApiError(err);
    }
  }

  /** 重试失败项（无参则重试当前结果中所有失败 job；无失败则重发全部已选）。 */
  async function retryFailed(onlyJobId?: string): Promise<boolean> {
    const jobs: ExportJobResult[] = result.value?.jobs ?? [];
    let ids: string[];
    let retryOf: string | null = null;
    if (onlyJobId) {
      const job = jobs.find((j) => j.job_id === onlyJobId);
      ids = job ? [job.session_id] : [...selectedIds.value];
      retryOf = onlyJobId;
    } else {
      const failed = jobs.filter((j) => j.status === "failed");
      ids = failed.length > 0 ? failed.map((j) => j.session_id) : [...selectedIds.value];
    }
    selectedIds.value = ids;
    const req: ExportRequest = {
      session_ids: ids,
      profile: profile.value,
      out_dir: outDir.value,
      retry_of: retryOf,
    };
    return startExport(req);
  }

  function backToPreflight(): void {
    step.value = 4;
    runState.value = "idle";
    clearBatch();
  }

  function continueExport(defaultProfile: Profile): void {
    resetToStart(defaultProfile);
  }

  return {
    step,
    pickFilters,
    selectedIds,
    profile,
    internalConfirmed,
    outDir,
    runState,
    batchId,
    activeJobId,
    jobIds,
    result,
    startError,
    cancelling,
    startedAtMs,
    events,
    jobStates,
    initialized,
    running,
    selectedCount,
    request,
    resetToStart,
    startNew,
    enterWithSelection,
    applyRoute,
    setProfile,
    confirmInternal,
    toggleSelect,
    goStep,
    applyProgress,
    stagesFor,
    hasTerminalEvents,
    finalizeBatch,
    maybeFinalize,
    startExport,
    cancelExport,
    retryFailed,
    backToPreflight,
    continueExport,
  };
});
