<script setup lang="ts">
// 按完整筛选结果分组，再分页。页码与跨页选择保存在会话 store 中。
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useAppStore } from "../stores/app";
import { useSessionsStore, type HarnessFilter, type StatusFilter, type TimeRange } from "../stores/sessions";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import TlButton from "../components/ui/TlButton.vue";
import TlEmpty from "../components/ui/TlEmpty.vue";
import TlIcon from "../components/ui/TlIcon.vue";
import TlCheckbox from "../components/ui/TlCheckbox.vue";
import TlPagination from "../components/ui/TlPagination.vue";
import TlSegmented from "../components/ui/TlSegmented.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";
import HarnessBadge from "../components/common/HarnessBadge.vue";
import StatusBadge from "../components/common/StatusBadge.vue";
import ProjectPicker from "../components/common/ProjectPicker.vue";
import { harnesses } from "../utils/harnesses";
import { formatDuration, formatShortTime, timeRangeLabel } from "../utils/format";
import { sessionProjects } from "../utils/sessionProjects";

const app = useAppStore();
const store = useSessionsStore();
const ui = useUiStore();
const wizard = useWizardStore();

const listRef = ref<HTMLElement | null>(null);
const searchInput = ref(store.filters.keyword);
const timeOpen = ref(false);
let searchTimer: ReturnType<typeof setTimeout> | null = null;

const statusOptions = computed(() => [
  { value: "all", label: "全部" },
  { value: "parsed", label: "已解析" },
  { value: "archived", label: "仅归档" },
  { value: "failed", label: "失败" },
]);

const viewOptions = [
  { value: "time", label: "按时间" },
  { value: "project", label: "按项目" },
];

const timeOptions: Array<{ value: TimeRange; label: string }> = [
  { value: "all", label: "全部时间" },
  { value: "d7", label: "近 7 天" },
  { value: "d30", label: "近 30 天" },
  { value: "d90", label: "近 90 天" },
];

const results = computed(() => sessionProjects(store.list));
const ordered = computed(() => {
  const { rows } = results.value;
  const key = store.filters.project;
  if (key !== null) return rows.filter((row) => row.project.key === key);
  if (store.grouped) return [...rows].sort((a, b) => a.project.order - b.project.order);
  return rows;
});
const pageRows = computed(() => {
  const offset = (store.page - 1) * store.pageSize;
  return ordered.value.slice(offset, offset + store.pageSize);
});
const visibleIds = computed(() => pageRows.value.map((s) => s.id));
const allVisibleSelected = computed(
  () => visibleIds.value.length > 0 && visibleIds.value.every((id) => store.selectedSet.has(id)),
);
const someVisibleSelected = computed(() => {
  if (visibleIds.value.length === 0) return false;
  const n = visibleIds.value.filter((id) => store.selectedSet.has(id)).length;
  return n > 0 && n < visibleIds.value.length;
});
const scanPercent = computed(() => {
  const t = app.scan.total;
  if (!t) return 8;
  return Math.min(100, Math.round((app.scan.done / t) * 100));
});
const isEmptyIndex = computed(() => store.loaded && store.total === 0);
const showNoMatch = computed(() => store.loaded && ordered.value.length === 0 && store.total > 0);
const initialLoading = computed(() => !store.loaded && store.loading);

watch([store.filters, () => store.grouped, () => store.pageSize], () => {
  store.page = 1;
  resetScroll();
});

// 重新扫描后可能少了几页。
watch(() => ordered.value.length, (count) => {
  const last = Math.max(1, Math.ceil(count / store.pageSize));
  if (store.page > last) store.page = last;
});

function resetScroll(): void {
  store.setScroll(0);
  if (listRef.value) listRef.value.scrollTop = 0;
}

watch(() => store.page, resetScroll);

function onSearchInput(ev: Event): void {
  const value = (ev.target as HTMLInputElement).value;
  searchInput.value = value;
  if (searchTimer) clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    searchTimer = null;
    if (store.filters.keyword !== value) {
      store.filters.keyword = value;
      void store.load();
    }
  }, 200);
}

function setStatus(value: string): void {
  store.filters.status = value as StatusFilter;
  void store.load();
}

function setHarness(event: Event): void {
  store.filters.harness = (event.target as HTMLSelectElement).value as HarnessFilter;
  store.filters.project = null;
  void store.load();
}

function setTime(value: TimeRange): void {
  store.filters.timeRange = value;
  timeOpen.value = false;
  void store.load();
}

async function clearFilters(): Promise<void> {
  if (searchTimer) {
    clearTimeout(searchTimer);
    searchTimer = null;
  }
  searchInput.value = "";
  store.resetFilters();
  await store.load();
}

function toggleAll(checked: boolean): void {
  store.selectAllVisible(visibleIds.value, checked);
}

function openRow(id: string): void {
  ui.goDetail(id, "p-timeline");
}

async function exportWizard(): Promise<void> {
  const settings = await app.ensureSettings();
  if (store.selectedIds.length > 0) {
    wizard.enterWithSelection(store.selectedIds, settings.default_profile);
    ui.navigate("wizard", { step: 2, profile: wizard.profile });
  } else {
    wizard.startNew(settings.default_profile);
    ui.navigate("wizard", { step: 1, profile: wizard.profile });
  }
}

async function exportSelected(): Promise<void> {
  if (store.selectedIds.length === 0) return;
  const settings = await app.ensureSettings();
  wizard.enterWithSelection(store.selectedIds, settings.default_profile);
  ui.navigate("wizard", { step: 2, profile: wizard.profile });
}

function goHome(): void {
  ui.navigate("home");
}

function onDocClick(ev: MouseEvent): void {
  if (!timeOpen.value) return;
  const target = ev.target as HTMLElement | null;
  if (target && target.closest("[data-time-menu]")) return;
  timeOpen.value = false;
}

function onKeydown(ev: KeyboardEvent): void {
  if (ev.key === "Escape") timeOpen.value = false;
}

onMounted(() => {
  document.addEventListener("click", onDocClick);
  document.addEventListener("keydown", onKeydown);
  if (listRef.value) listRef.value.scrollTop = store.scrollTop;
  void store.load();
});

onBeforeUnmount(() => {
  document.removeEventListener("click", onDocClick);
  document.removeEventListener("keydown", onKeydown);
  if (searchTimer) clearTimeout(searchTimer);
  if (listRef.value) store.setScroll(listRef.value.scrollTop);
});

watch(() => app.traceChanges, () => void store.load());

watch(
  () => app.scan.doneTick,
  () => {
    if (app.scan.lastDone && !app.scan.lastDone.summary.cancelled) void store.load();
  },
);
</script>

<template>
  <section class="view" id="view-sessions" aria-label="会话列表" data-testid="view-sessions">
    <div class="page-head">
      <div>
        <div class="sessions-title">
          <h1 class="page-title">会话</h1>
          <TlSegmented
            :model-value="store.grouped ? 'project' : 'time'"
            :options="viewOptions"
            aria-label="会话排列方式"
            test-id="sessions-layout"
            @update:model-value="store.grouped = $event === 'project'"
          />
        </div>
        <p class="page-sub" data-testid="sessions-summary">
          <template v-if="initialLoading">正在加载会话索引…</template>
          <template v-else>
            共 {{ store.total }} 个会话 · {{ store.counts.parsed }} 已解析 · {{ store.counts.archived }} 仅归档 ·
            {{ store.counts.failed }} 解析失败
            <template v-if="store.isFiltered"> · 匹配 {{ ordered.length }} 个</template>
          </template>
        </p>
      </div>
      <div class="page-actions">
        <ProjectPicker
          v-model="store.filters.project"
          :projects="results.projects"
          data-testid="sessions-project"
        />
        <TlButton variant="tint" icon="export" data-testid="sessions-export-wizard" @click="exportWizard">导出向导</TlButton>
      </div>
    </div>

    <div class="toolbar">
      <div class="search">
        <TlIcon name="search" />
        <input
          :value="searchInput"
          type="search"
          placeholder="搜索标题或摘要"
          autocomplete="off"
          aria-label="搜索会话"
          data-testid="sessions-search"
          @input="onSearchInput"
        />
      </div>
      <TlSegmented
        :model-value="store.filters.status"
        :options="statusOptions"
        aria-label="解析状态"
        test-id="sessions-status"
        @update:model-value="setStatus"
      />
      <label class="source-filter">
        <select aria-label="来源" data-testid="sessions-harness" :value="store.filters.harness" @change="setHarness">
          <option value="all">全部来源</option>
          <option v-for="tool in harnesses" :key="tool.id" :value="tool.id">{{ tool.label }}</option>
        </select>
        <TlIcon name="chev-d" />
      </label>
      <span class="spacer"></span>
      <div class="menu-wrap" data-time-menu>
        <TlButton
          variant="plain"
          size="sm"
          icon="clock"
          data-testid="sessions-time"
          :aria-expanded="timeOpen"
          @click="timeOpen = !timeOpen"
        >
          {{ timeRangeLabel(store.filters.timeRange) }}
        </TlButton>
        <div v-if="timeOpen" class="menu" role="menu">
          <button
            v-for="opt in timeOptions"
            :key="opt.value"
            type="button"
            class="menu-item"
            :class="{ on: store.filters.timeRange === opt.value }"
            role="menuitem"
            :data-value="opt.value"
            @click="setTime(opt.value)"
          >
            {{ opt.label }}
            <TlIcon v-if="store.filters.timeRange === opt.value" name="check" />
          </button>
        </div>
      </div>
    </div>

    <div v-if="app.scan.running" class="scan-bar" style="margin: 0 0 10px" data-testid="sessions-scan-progress">
      <span class="scan-label">正在扫描…</span>
      <span class="scan-progress"><i :style="{ width: scanPercent + '%' }"></i></span>
    </div>

    <div class="table-card sessions-table" :class="{ grouped: store.grouped }">
      <div ref="listRef" class="sessions-list">
        <div class="t-head sg">
          <TlCheckbox
            :model-value="allVisibleSelected"
            :indeterminate="someVisibleSelected"
            aria-label="全选本页会话"
            :disabled="visibleIds.length === 0"
            data-testid="sessions-check-all"
            @update:model-value="toggleAll"
          />
          <span>会话</span>
          <span v-if="!store.grouped">项目</span>
          <span>来源</span>
          <span>开始时间</span>
          <span class="session-stat">时长</span>
          <span class="session-stat">步骤</span>
          <span>状态</span>
        </div>

        <div v-if="initialLoading" class="sk-stack" style="padding: 16px 20px" data-testid="sessions-skeleton">
          <TlSkeleton v-for="i in 4" :key="i" width="100%" height="42px" radius="12px" />
        </div>

        <template v-else>
          <div v-if="store.error" class="err-box" style="margin: 14px 20px" data-testid="sessions-error">
            <TlIcon name="warn" />
            <div>
              <div>{{ store.error }}</div>
              <TlButton size="sm" variant="plain" style="margin-top: 8px" data-testid="sessions-retry" @click="store.load()">
                重试
              </TlButton>
            </div>
          </div>

          <template v-for="(item, index) in pageRows" :key="item.id">
            <div
              v-if="store.grouped && item.project !== pageRows[index - 1]?.project"
              class="project-heading"
              data-testid="project-heading"
            >
              <TlIcon name="folder" />
              <strong>{{ item.project.name }}</strong>
              <span>{{ item.project.count }} 个会话</span>
              <span v-if="item.project.path" class="project-path" :title="item.project.path">{{ item.project.path }}</span>
            </div>
            <div
              class="t-row sg"
              :class="{ sel: store.selectedSet.has(item.id) }"
              data-testid="session-row"
              :data-id="item.id"
              role="button"
              tabindex="0"
              @click="openRow(item.id)"
              @keydown.enter.self="openRow(item.id)"
            >
              <TlCheckbox
                :model-value="store.selectedSet.has(item.id)"
                :aria-label="`选择 ${item.title}`"
                data-testid="session-check"
                @update:model-value="store.toggleSelect(item.id)"
              />
              <div class="row-main">
                <div class="s-title" :title="item.title">{{ item.title }}</div>
                <div class="s-sum">{{ item.summary }}</div>
              </div>
              <span v-if="!store.grouped" class="session-project" :title="item.project.path || undefined">
                {{ item.project.name }}
              </span>
              <HarnessBadge :harness="item.harness" />
              <span class="t-dim">{{ formatShortTime(item.started_at) }}</span>
              <span class="t-dim session-stat">{{ item.duration_ms != null ? formatDuration(item.duration_ms) : "—" }}</span>
              <span class="t-dim session-stat">{{ item.step_count != null ? item.step_count : "—" }}</span>
              <span><StatusBadge :status="item.status" :error="item.error" /></span>
            </div>
          </template>

          <TlEmpty v-if="!store.error && isEmptyIndex" title="还没有会话记录" desc="去首页扫描本机的会话记录。">
            <TlButton variant="tint" size="sm" data-testid="sessions-go-home" @click="goHome">去首页扫描</TlButton>
          </TlEmpty>

          <TlEmpty
            v-else-if="!store.error && showNoMatch"
            title="没有符合条件的会话"
            desc="换个关键词，或清除部分筛选条件试试。"
          >
            <TlButton variant="tint" size="sm" data-testid="sessions-clear-filters" @click="clearFilters">清除筛选</TlButton>
          </TlEmpty>
        </template>
      </div>
      <TlPagination
        v-model:page="store.page"
        v-model:page-size="store.pageSize"
        :total="ordered.length"
        :sizes="[10, 20, 50]"
        aria-label="会话分页"
        data-testid="sessions-pager"
      />
    </div>

    <div v-if="store.selectedIds.length > 0" class="batchbar" data-testid="batchbar">
      <span>已选择 <b>{{ store.selectedIds.length }}</b> 个会话</span>
      <button class="bb-clear" type="button" data-testid="batch-clear" @click="store.clearSelection()">取消</button>
      <button class="bb-go" type="button" data-testid="batch-export" @click="exportSelected">
        导出所选<TlIcon name="arrow-r" />
      </button>
    </div>
  </section>
</template>
