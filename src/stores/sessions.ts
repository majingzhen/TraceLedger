// 会话列表 store：筛选、分组、页码、选择与滚动位置跨页面保留。
import type { HarnessId } from "../utils/harnesses";
import { defineStore } from "pinia";
import { computed, reactive, ref, shallowRef } from "vue";
import * as api from "../api";
import { toApiError, type SessionEntry, type StatusCounts } from "../api/types";
import { useAppStore } from "./app";

export type StatusFilter = "all" | "parsed" | "archived" | "failed";
export type HarnessFilter = "all" | HarnessId;
export type TimeRange = "all" | "d7" | "d30" | "d90";

export interface SessionFilters {
  keyword: string;
  status: StatusFilter;
  harness: HarnessFilter;
  timeRange: TimeRange;
  /** null 表示全部项目，空字符串表示未分组。 */
  project: string | null;
}

function defaultFilters(): SessionFilters {
  return { keyword: "", status: "all", harness: "all", timeRange: "all", project: null };
}

export const useSessionsStore = defineStore("sessions", () => {
  const filters = reactive<SessionFilters>(defaultFilters());
  const selectedIds = ref<string[]>([]);
  const list = shallowRef<SessionEntry[]>([]);
  const grouped = ref(false);
  const page = ref(1);
  const pageSize = ref(10);
  const counts = ref<StatusCounts>({ all: 0, parsed: 0, archived: 0, failed: 0 });
  const total = ref(0);
  const scannedAt = ref<string | null>(null);
  const loading = ref(false);
  const loaded = ref(false);
  const error = ref<string | null>(null);
  const scrollTop = ref(0);
  let requestId = 0;

  const isFiltered = computed(
    () =>
      filters.keyword.trim() !== "" ||
      filters.status !== "all" ||
      filters.harness !== "all" ||
      filters.timeRange !== "all" ||
      filters.project !== null,
  );

  const selectedSet = computed(() => new Set(selectedIds.value));

  async function load(): Promise<void> {
    const id = ++requestId;
    loading.value = true;
    error.value = null;
    try {
      const res = await api.listSessions({
        status: filters.status === "all" ? null : filters.status,
        harness: filters.harness === "all" ? null : filters.harness,
        time_range: filters.timeRange === "all" ? null : filters.timeRange,
        keyword: filters.keyword.trim() || null,
      });
      if (id !== requestId) return;
      list.value = res.sessions;
      counts.value = res.counts;
      total.value = res.total;
      scannedAt.value = res.scanned_at ?? null;
      loaded.value = true;
      useAppStore().sessionCount = res.total;
    } catch (err) {
      if (id === requestId) error.value = toApiError(err).message;
    } finally {
      if (id === requestId) loading.value = false;
    }
  }

  function resetFilters(): void {
    Object.assign(filters, defaultFilters());
  }

  function isSelected(id: string): boolean {
    return selectedIds.value.includes(id);
  }

  function toggleSelect(id: string): void {
    if (selectedIds.value.includes(id)) {
      selectedIds.value = selectedIds.value.filter((x) => x !== id);
    } else {
      selectedIds.value = [...selectedIds.value, id];
    }
  }

  /** 全选/取消全选仅作用于当前可见行，其他已选项保留。 */
  function selectAllVisible(visibleIds: string[], checked: boolean): void {
    if (checked) {
      const merged = new Set(selectedIds.value);
      for (const id of visibleIds) merged.add(id);
      selectedIds.value = [...merged];
    } else {
      const visible = new Set(visibleIds);
      selectedIds.value = selectedIds.value.filter((id) => !visible.has(id));
    }
  }

  function clearSelection(): void {
    selectedIds.value = [];
  }

  function setScroll(top: number): void {
    scrollTop.value = top;
  }

  return {
    filters,
    selectedIds,
    selectedSet,
    list,
    grouped,
    page,
    pageSize,
    counts,
    total,
    scannedAt,
    loading,
    loaded,
    error,
    scrollTop,
    isFiltered,
    load,
    resetFilters,
    isSelected,
    toggleSelect,
    selectAllVisible,
    clearSelection,
    setScroll,
  };
});
