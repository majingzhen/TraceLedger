<script setup lang="ts">
// 轨迹列表：缩略图 + 类型筛选 + 搜索 + 单行摘要（点击展开全文）。
// 搜索与缩略图覆盖完整轨迹，只渲染当前页，展开内容按需创建。
import { computed, nextTick, ref, watch } from "vue";
import type { TimelineNode } from "../../utils/timeline";
import {
  buildMinimap,
  buildRows,
  MAP_CELL,
  MAP_HEIGHT,
  ROW_LABELS,
  rowSearchText,
  type RowType,
  type TimelineRow,
} from "../../utils/timelineRows";
import { formatClock } from "../../utils/format";
import { highlightJson, type JsonLine } from "../../utils/jsonHighlight";
import TlIcon from "../ui/TlIcon.vue";
import TlPagination from "../ui/TlPagination.vue";
import ToolCard from "./ToolCard.vue";
import ToolResultBlock from "./ToolResultBlock.vue";

const props = defineProps<{ nodes: TimelineNode[] }>();
const selectedTurns = defineModel<number[]>("selectedTurns");

const TYPES: RowType[] = ["user", "assistant", "think", "tool", "system", "unknown"];
const TEST_IDS: Record<RowType, string> = {
  user: "timeline-user",
  assistant: "timeline-assistant",
  think: "timeline-reasoning",
  tool: "timeline-tool",
  system: "timeline-system",
  unknown: "timeline-unknown",
};

const openIds = ref(new Set<string>());
const hidden = ref(new Set<RowType>());
const keyword = ref("");
const page = ref(1);
const pageSize = ref(20);
const activeId = ref("");
const root = ref<HTMLElement | null>(null);
const mapScroll = ref<HTMLElement | null>(null);

const rows = computed(() => buildRows(props.nodes));
const filters = computed(() =>
  TYPES.map((type) => ({ type, label: ROW_LABELS[type], count: rows.value.filter((r) => r.type === type).length })).filter(
    (f) => f.count > 0,
  ),
);

// 全文索引仅在首次搜索时构建
const searchIndex = computed(() => new Map(rows.value.map((r) => [r.id, rowSearchText(r)])));
const matched = computed(() => {
  const key = keyword.value.trim().toLowerCase();
  return rows.value.filter((r) => !hidden.value.has(r.type) && (!key || searchIndex.value.get(r.id)!.includes(key)));
});
const offset = computed(() => (page.value - 1) * pageSize.value);
const shown = computed(() => matched.value.slice(offset.value, offset.value + pageSize.value));
const minimap = computed(() => buildMinimap(matched.value));
const mapStyle = computed(() => {
  const n = matched.value.length;
  return { width: `clamp(${n * 4}px, 100%, ${n * 14}px)` };
});

const toggleRow = (id: string): void => {
  if (!openIds.value.delete(id)) openIds.value.add(id);
};

const toggleType = (type: RowType): void => {
  if (!hidden.value.delete(type)) hidden.value.add(type);
};

function showPage(value: number): void {
  page.value = value;
  activeId.value = "";
  // 从中途翻页时让新一页的首行回到吸顶工具栏下方。
  const trace = root.value;
  if (trace && trace.getBoundingClientRect().top < 0) trace.scrollIntoView({ block: "start" });
  const map = mapScroll.value;
  if (map && matched.value.length) {
    const x = (map.scrollWidth * offset.value) / matched.value.length;
    const width = (map.scrollWidth * shown.value.length) / matched.value.length;
    if (x < map.scrollLeft || x + width > map.scrollLeft + map.clientWidth) map.scrollLeft = x;
  }
}

const jumpTo = async (ev: MouseEvent): Promise<void> => {
  const rect = (ev.currentTarget as SVGElement).getBoundingClientRect();
  const total = matched.value.length;
  const index = Math.min(total - 1, Math.max(0, Math.floor(((ev.clientX - rect.left) / rect.width) * total)));
  const row = matched.value[index];
  if (!row) return;
  page.value = Math.floor(index / pageSize.value) + 1;
  activeId.value = row.id;
  await nextTick();
  root.value?.querySelector(`[data-node-id="${row.id}"]`)?.scrollIntoView({ block: "center" });
};

function bodyText(row: TimelineRow): string {
  if (row.node.kind === "reasoning") return row.node.step.text?.trim() ? row.node.step.text : row.preview;
  return row.node.kind === "text" ? (row.node.step.text ?? "") : "";
}

const rawLines = (row: TimelineRow): JsonLine[] =>
  row.node.kind === "text" ? highlightJson(row.node.step.extensions?.raw ?? row.node.step) : [];

watch([matched, pageSize], () => showPage(1));
</script>

<template>
  <div ref="root" class="trace" data-testid="timeline">
    <div class="trace-head">
      <div class="trace-bar">
        <button
          v-for="f in filters"
          :key="f.type"
          type="button"
          class="trace-filter"
          :class="[`t-${f.type}`, { off: hidden.has(f.type) }]"
          :aria-pressed="!hidden.has(f.type)"
          :data-testid="`trace-filter-${f.type}`"
          @click="toggleType(f.type)"
        >
          <i></i>{{ f.label }}<span>{{ f.count }}</span>
        </button>
        <span class="trace-gap"></span>
        <button
          v-if="openIds.size > 0"
          type="button"
          class="trace-link"
          data-testid="trace-collapse-all"
          @click="openIds.clear()"
        >
          全部收起
        </button>
        <slot name="actions" />
        <label class="trace-search">
          <TlIcon name="search" />
          <input v-model="keyword" type="search" placeholder="搜索" aria-label="搜索轨迹" data-testid="trace-search" />
        </label>
      </div>

      <div v-if="matched.length > 0" class="trace-map">
        <div class="trace-lanes" aria-hidden="true"><span>输入</span><span>模型</span><span>工具</span></div>
        <div ref="mapScroll" class="trace-scroll">
          <svg
            :viewBox="`0 0 ${matched.length * MAP_CELL} ${MAP_HEIGHT}`"
            :style="mapStyle"
            preserveAspectRatio="none"
            role="img"
            aria-label="轨迹缩略图，点击跳转到对应步骤"
            data-testid="trace-map"
            @click="jumpTo"
          >
            <rect
              v-if="matched.length > pageSize"
              class="m-page"
              :x="offset * MAP_CELL"
              :width="shown.length * MAP_CELL"
              :height="MAP_HEIGHT"
            />
            <path v-for="p in minimap" :key="p.cls" :class="`m-${p.cls}`" :d="p.d" />
          </svg>
        </div>
      </div>
      <TlPagination
        :page="page"
        v-model:page-size="pageSize"
        :total="matched.length"
        :sizes="[20, 50, 100]"
        aria-label="轨迹分页"
        data-testid="trace-pager"
        @update:page="showPage"
      />
    </div>

    <div v-if="matched.length === 0" class="trace-empty" data-testid="trace-empty">
      <TlIcon :name="rows.length === 0 ? 'doc' : 'search'" />
      <b>{{ rows.length === 0 ? "暂无对话内容" : "没有匹配的步骤" }}</b>
      <span>{{ rows.length === 0 ? "该会话只有配置记录，没有产生对话" : "换个关键词，或打开上方的类型筛选" }}</span>
    </div>

    <div
      v-for="row in shown"
      :key="row.id"
      class="trace-row"
      :class="[`t-${row.type}`, { open: openIds.has(row.id), fail: row.failed, turn: row.turn, active: activeId === row.id }]"
      :data-node-id="row.id"
      :data-testid="TEST_IDS[row.type]"
    >
      <input v-if="row.turn && selectedTurns" v-model="selectedTurns" type="checkbox" class="turn-picker"
        :value="row.turn" :aria-label="'选择第 ' + row.turn + ' 轮'" data-testid="trace-pick-turn" />
      <button type="button" class="trace-line" :aria-expanded="openIds.has(row.id)" @click="toggleRow(row.id)">
        <span class="trace-turn">{{ row.turn ? `第 ${row.turn} 轮` : "" }}</span>
        <span class="trace-tag">{{ ROW_LABELS[row.type] }}</span>
        <span v-if="row.type === 'tool'" class="trace-tool">
          <span class="trace-call"><b>{{ row.tool }}</b> {{ row.preview }}</span>
          <TlIcon name="arrow-r" />
          <span class="trace-result"><em v-if="row.failed">失败</em>{{ row.result }}</span>
        </span>
        <span v-else class="trace-text">{{ row.preview }}</span>
        <span class="trace-time">{{ formatClock(row.ts) }}</span>
        <TlIcon name="chev-d" class="trace-chev" />
      </button>

      <div v-if="openIds.has(row.id)" class="trace-body" data-testid="trace-body">
        <ToolCard v-if="row.node.kind === 'tool'" :node="row.node" />
        <div v-else-if="row.node.kind === 'orphanResult'" class="toolcard">
          <ToolResultBlock :result="row.node.step" />
        </div>
        <pre v-else-if="row.type === 'unknown'" class="code"><div v-for="(line, i) in rawLines(row)" :key="i" class="code-line"><span v-for="(tok, j) in line.tokens" :key="j" :class="tok.cls">{{ tok.text }}</span></div></pre>
        <div v-else class="trace-full">{{ bodyText(row) || "无文本内容" }}</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.turn-picker { float: left; accent-color: var(--accent); margin: 11px 0 0 10px; cursor: pointer; }
.turn-picker + .trace-line { width: calc(100% - 28px); }
.turn-picker:checked + .trace-line { background: var(--accent-soft); }
.turn-picker + .trace-line .trace-turn { width: 50px; color: var(--ink-2); }
</style>
