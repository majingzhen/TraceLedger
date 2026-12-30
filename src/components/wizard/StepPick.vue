<script setup lang="ts">
// 步骤 1：选择要导出的会话（可搜索标题；failed 行禁用；点击整行切换选中）。
import { computed, ref, watch } from "vue";
import { useWizardStore } from "../../stores/wizard";
import { harnesses } from "../../utils/harnesses";
import { sessionProjects } from "../../utils/sessionProjects";
import ProjectPicker from "../common/ProjectPicker.vue";
import TlPagination from "../ui/TlPagination.vue";
import type { SessionEntry } from "../../api/types";
import TlIcon from "../ui/TlIcon.vue";
import TlBadge from "../ui/TlBadge.vue";
import TlButton from "../ui/TlButton.vue";
import TlEmpty from "../ui/TlEmpty.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import HarnessBadge from "../common/HarnessBadge.vue";
import { formatShortTime, statusLabel, statusTone } from "../../utils/format";

const props = withDefaults(
  defineProps<{
    sessions: SessionEntry[];
    selectedIds: string[];
    loading?: boolean;
  }>(),
  { loading: false },
);
const emit = defineEmits<{ (e: "toggle", id: string): void; (e: "go-home"): void }>();

const filters = useWizardStore().pickFilters;
const list = ref<HTMLDivElement>();
const selectedIds = computed(() => new Set(props.selectedIds));
const tools = computed(() => {
  const counts = new Map<string, number>();
  for (const session of props.sessions) counts.set(session.harness, (counts.get(session.harness) ?? 0) + 1);
  return harnesses.filter((tool) => counts.has(tool.id)).map((tool) => ({ ...tool, count: counts.get(tool.id) }));
});
const results = computed(() => sessionProjects(props.sessions.filter((s) =>
  filters.review ? selectedIds.value.has(s.id) : s.harness === filters.tool,
)));
const filtered = computed(() => {
  const keyword = filters.keyword.trim().toLowerCase();
  return results.value.rows.filter((row) =>
    (filters.project === null || row.project.key === filters.project) && row.title.toLowerCase().includes(keyword),
  );
});
const pageRows = computed(() => {
  const offset = (filters.page - 1) * filters.pageSize;
  return filtered.value.slice(offset, offset + filters.pageSize);
});

function changeTool(tool: string, review = false): void {
  Object.assign(filters, { tool, review, project: null, keyword: "", page: 1 });
}

watch([tools, () => props.loading, () => filters.review], ([items, loading, review]) => {
  if (loading || !items.length || review) return;
  if (items.length === 1 && !filters.tool) changeTool(items[0].id);
  else if (filters.tool && !items.some((tool) => tool.id === filters.tool)) changeTool("");
}, { immediate: true });
watch(() => props.selectedIds.length, (count) => {
  if (filters.review && !count) changeTool(filters.tool || (tools.value.length === 1 ? tools.value[0].id : ""));
});
watch(() => results.value.projects, (projects) => {
  if (props.sessions.length && (projects.length <= 1 || !projects.some((p) => p.key === filters.project))) filters.project = null;
});
watch([() => filters.project, () => filters.keyword, () => filters.pageSize], () => { filters.page = 1; });
watch(() => filtered.value.length, (total) => {
  filters.page = Math.min(filters.page, Math.max(1, Math.ceil(total / filters.pageSize)));
});
watch([() => filters.page, () => filters.tool, () => filters.keyword, () => filters.project, () => filters.review], () => {
  if (list.value) list.value.scrollTop = 0;
});

function selected(id: string): boolean {
  return selectedIds.value.has(id);
}

function metaText(item: SessionEntry): string {
  if (item.step_count == null && item.tool_call_count == null) return "—";
  const steps = item.step_count != null ? `${item.step_count} 步` : "—";
  const calls = item.tool_call_count != null ? `${item.tool_call_count} 次工具调用` : "—";
  return `${steps} · ${calls}`;
}

function pick(item: SessionEntry): void {
  if (item.status === "failed") return;
  emit("toggle", item.id);
}
</script>

<template>
  <div class="wiz-panel on" data-testid="wiz-panel-pick">
    <div class="pick-head">
      <div class="wiz-h">{{ filters.tool || filters.review ? '选择要导出的会话' : '选择工具' }}</div>
      <button
        type="button"
        class="pick-review"
        data-testid="pick-selected-summary"
        :disabled="!props.selectedIds.length"
        :aria-pressed="filters.review"
        @click="changeTool(filters.tool, !filters.review)"
      >{{ filters.review ? '返回工具' : '已选 ' + props.selectedIds.length + ' 个会话' }}</button>
    </div>
    <div v-if="tools.length" class="pick-tools" :class="{ choosing: !filters.tool && !filters.review }" role="group" aria-label="选择工具">
      <button
        v-for="tool in tools"
        :key="tool.id"
        type="button"
        :data-testid="'pick-tool-' + tool.id"
        :aria-pressed="!filters.review && filters.tool === tool.id"
        @click="changeTool(tool.id)"
      >
        <HarnessBadge :harness="tool.id" />
        <span>{{ tool.count }}<template v-if="!filters.tool && !filters.review"> 个会话</template></span>
        <TlIcon v-if="!filters.tool && !filters.review" name="chev-r" />
      </button>
    </div>
    <div v-if="filters.tool || filters.review" class="pick-filters">
      <ProjectPicker
        v-if="results.projects.length > 1"
        v-model="filters.project"
        :projects="results.projects"
        data-testid="wizard-project"
      />
      <div class="search">
        <TlIcon name="search" />
        <input
          v-model="filters.keyword"
          type="search"
          placeholder="搜索会话标题"
          autocomplete="off"
          aria-label="搜索待导出会话"
          data-testid="wizard-pick-search"
        />
      </div>
    </div>

    <div v-if="props.loading" class="pick-list">
      <div v-for="i in 4" :key="i" class="pick">
        <TlSkeleton width="21px" height="21px" radius="50%" />
        <div class="pick-main sk-stack">
          <TlSkeleton width="56%" height="14px" />
          <TlSkeleton width="38%" height="11px" />
        </div>
      </div>
    </div>

    <div v-else-if="props.sessions.length === 0" class="pick-list">
      <TlEmpty title="还没有会话记录" desc="先到首页扫描本机的会话记录，再回来选择导出。">
        <TlButton variant="tint" size="sm" data-testid="wizard-go-home" @click="emit('go-home')">去首页扫描</TlButton>
      </TlEmpty>
    </div>

    <template v-else-if="filters.tool || filters.review">
      <div v-if="filtered.length === 0" class="pick-list">
        <div class="pick-empty">没有匹配的会话</div>
      </div>

      <div v-else ref="list" class="pick-list" data-testid="pick-list">
        <button
          v-for="item in pageRows"
          :key="item.id"
          type="button"
          class="pick"
          :class="{ off: !selected(item.id), disabled: item.status === 'failed' }"
          :disabled="item.status === 'failed'"
          :title="item.status === 'failed' ? `解析失败，无法导出：${item.error || '未知错误'}` : item.title"
          data-testid="pick-row"
          :data-id="item.id"
          :aria-pressed="selected(item.id)"
          @click="pick(item)"
        >
          <span class="tick"><TlIcon name="check" /></span>
          <div class="pick-main">
            <div class="pick-title">{{ item.title }}</div>
            <div class="pick-sub">
              <HarnessBadge v-if="filters.review" :harness="item.harness" />
              <span class="pick-project" :title="item.project.path">{{ item.project.name }}</span>
              <span>{{ formatShortTime(item.started_at) }}</span>
              <span>{{ metaText(item) }}</span>
            </div>
          </div>
          <TlBadge :tone="statusTone(item.status)" :dot="item.status === 'parsed'">{{ statusLabel(item.status) }}</TlBadge>
        </button>
      </div>
      <TlPagination
        v-model:page="filters.page"
        v-model:page-size="filters.pageSize"
        :total="filtered.length"
        :sizes="[5, 10, 20]"
        aria-label="待导出会话分页"
      />
    </template>
  </div>
</template>
