// 应用级 store：设置、关于信息、侧栏计数、全局扫描状态。
import { defineStore } from "pinia";
import { reactive, ref } from "vue";
import * as api from "../api";
import { toApiError, type AboutDto, type AppSettings, type ScanDonePayload, type ScanProgress } from "../api/types";

export const useAppStore = defineStore("app", () => {
  let bound = false;
  const settings = ref<AppSettings | null>(null);
  const about = ref<AboutDto | null>(null);
  const sessionCount = ref(0);
  const autoScanAttempted = ref(false);
  const traceChanges = ref<string[] | null>(null);
  let refreshing: Promise<void> | null = null;
  const scan = reactive({
    jobId: "",
    running: false,
    starting: false,
    harness: "",
    done: 0,
    total: 0,
    label: "",
    lastDone: null as ScanDonePayload | null,
    doneTick: 0,
  });

  async function ensureSettings(force = false): Promise<AppSettings> {
    if (settings.value && !force) return settings.value;
    settings.value = await api.getSettings();
    return settings.value;
  }

  function setSettings(next: AppSettings): void {
    settings.value = next;
  }

  async function loadAbout(): Promise<AboutDto | null> {
    try {
      about.value = await api.getAbout();
    } catch {
      // 关于信息失败不阻断页面
    }
    return about.value;
  }

  async function refreshCount(): Promise<number> {
    try {
      const res = await api.listSessions({});
      sessionCount.value = res.total;
    } catch {
      // 保持旧值
    }
    return sessionCount.value;
  }

  function refreshTraces(): void {
    if (refreshing || scan.running || scan.starting) return;
    refreshing = api.refreshTraces().then(async (ids) => {
      if (ids === null) return;
      traceChanges.value = ids;
      await refreshCount();
    }).catch(() => {
      // 探测失败时保留当前索引，下次轮询重试。
    }).finally(() => { refreshing = null; });
  }

  function onProgress(p: ScanProgress): void {
    if (scan.jobId && p.job_id && p.job_id !== scan.jobId && scan.running) {
      // 其他任务忽略
      return;
    }
    scan.harness = p.harness;
    scan.done = p.done;
    scan.total = p.total;
    scan.label = p.current_label;
  }

  function onDone(p: ScanDonePayload): void {
    scan.running = false;
    scan.starting = false;
    scan.lastDone = p;
    if (!p.summary.cancelled) sessionCount.value = p.summary.total;
    scan.doneTick += 1;
    scan.jobId = "";
  }

  function bindScanListeners(): void {
    if (bound) return;
    bound = true;
    api.onScanProgress(onProgress);
    api.onScanDone(onDone);
  }

  async function startScan(): Promise<void> {
    if (scan.running || scan.starting) return;
    scan.starting = true;
    scan.lastDone = null;
    scan.done = 0;
    scan.total = 0;
    scan.harness = "";
    scan.label = "";
    try {
      if (refreshing) await refreshing;
      const res = await api.startScan();
      if (!scan.starting) return;
      scan.jobId = res.job_id;
      scan.running = true;
    } catch (err) {
      scan.starting = false;
      throw toApiError(err);
    } finally {
      scan.starting = false;
    }
  }

  async function cancelScan(): Promise<boolean> {
    if (!scan.jobId) return false;
    try {
      return await api.cancelScan(scan.jobId);
    } catch {
      return false;
    }
  }

  return {
    settings,
    about,
    sessionCount,
    autoScanAttempted,
    traceChanges,
    refreshTraces,
    scan,
    ensureSettings,
    setSettings,
    loadAbout,
    refreshCount,
    bindScanListeners,
    startScan,
    cancelScan,
  };
});
