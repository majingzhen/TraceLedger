<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
import * as api from "../../api";
import { toApiError, type MaterialReview, type ModelSegment, type ModelSuggestion, type ReviewAction } from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import TlButton from "../ui/TlButton.vue";
import { writeColumn, type ModelColumn } from "./modelColumn";

const props = defineProps<{
  segments: ModelSegment[];
  suggestions: ModelSuggestion[];
  column: ModelColumn;
  firstRow: number;
}>();
const store = useTasksStore();
const report = shallowRef<MaterialReview>();
const cells = ref([...props.column.cells]);
const error = ref("");
const copied = ref(false);
const busy = ref(false);
const history = ref<number[]>([]);
const items = ref(props.suggestions.flatMap((suggestion) => {
  const segment = props.segments.find((item) => item.segment_id === suggestion.segment_id);
  if (!segment || !suggestion.original || !segment.text.includes(suggestion.original)) return [];
  if (segment.row === null && !segment.document_id) return [];
  return [{
    ...suggestion, segment, position: "", start: -1, previous: "", applied: false, ignored: false,
    label: segment.row === null ? segment.label : "原表第 " + (props.firstRow + segment.row) + " 行",
  }];
}));
const taskId = store.task?.task_id;
const revision = ref(store.task?.revision);
const disabled = computed(() => busy.value || store.busy || store.conflict || store.task?.task_id !== taskId
  || store.task?.revision !== revision.value || store.saving || store.dirty);

function positions(text: string, original: string) {
  const offsets: number[] = [];
  for (let i = text.indexOf(original); i >= 0; i = text.indexOf(original, i + 1)) offsets.push(i);
  return offsets;
}

// 源片段之外的同名内容没有获准处理。只平移此前已采用的替换之后的位置，重叠的命中失效。
function locate(segment: ModelSegment, original: string, current: string) {
  const source = segment.source_text === undefined ? current : segment.source_text;
  const start = segment.source_start ?? 0;
  if (!source || !Number.isSafeInteger(start) || start < 0) return [];
  const matches = positions(source, original);
  if (segment.text !== source && (matches.length !== 1 || positions(segment.text, original).length !== 1)) return [];
  let offsets = matches.map((position) => start + position);
  for (const index of history.value) {
    const edit = items.value[index];
    if (edit.segment.row !== segment.row || edit.segment.document_id !== segment.document_id) continue;
    const end = edit.start + edit.original.length;
    offsets = offsets.flatMap((offset) => {
      if (offset + original.length <= edit.start) return [offset];
      if (offset < end) return [];
      return [offset + edit.replacement.length - edit.original.length];
    });
  }
  return offsets.filter((offset) => current.startsWith(original, offset));
}

const suggestions = computed(() => items.value.map((item, index) => {
  const { row, document_id } = item.segment;
  const text = row === null ? report.value?.documents.find((doc) => doc.id === document_id)?.text : cells.value[row];
  const offsets = text ? locate(item.segment, item.original, text) : [];
  const at = offsets.length === 1 ? offsets[0] : item.position ? Number(item.position) : -1;
  return { item, index, text: text ?? "", offsets, at };
}).filter(({ item }) => !item.ignored));

const hasColumn = computed(() => props.column.valid && props.segments.some((entry) => entry.row !== null));
const output = computed(() => writeColumn(props.column, cells.value));
const adopted = computed(() => items.value.filter((item) => item.applied && item.segment.row !== null).length);

async function refresh() {
  const task = store.task;
  if (!task || task.task_id !== taskId || task.revision !== revision.value) return;
  busy.value = true;
  report.value = undefined;
  try {
    report.value = await api.reviewMaterials(task);
    error.value = "";
  } catch (err) {
    error.value = toApiError(err).message;
  } finally {
    busy.value = false;
  }
}

onMounted(() => {
  if (items.value.some((item) => item.segment.document_id)) void refresh();
});

async function change(action: ReviewAction) {
  const scope = report.value?.scope_id;
  if (!scope || !store.task || disabled.value) return false;
  const changed = await store.change((task) => api.applyReview(task, scope, action));
  if (!changed) {
    error.value = store.error?.message ?? "材料已更改，请返回重新检查。";
    return false;
  }
  revision.value = store.task.revision;
  await refresh();
  return true;
}

async function apply(entry: typeof suggestions.value[number]) {
  const { item, text, offsets, at, index } = entry;
  const { row, document_id } = item.segment;
  if (disabled.value || item.applied || !offsets.includes(at) || item.replacement === item.original) return;
  const before = text.slice(0, at);
  if (row !== null) {
    const replacement = before + item.replacement + text.slice(at + item.original.length);
    if (/^\s*[=+@-]/.test(text) || /^\s*[=+@-]/.test(replacement)) {
      error.value = "请在工作副本中手工核对公式。";
      return;
    }
    item.previous = text;
    cells.value[row] = replacement;
    copied.value = false;
  } else if (!document_id || !(await change({
    kind: "manual", document_id, before, selected: item.original, replacement: item.replacement, all: false,
  }))) return;
  item.applied = true;
  item.start = at;
  history.value.push(index);
  for (const other of items.value) other.position = "";
}

async function undo() {
  const index = history.value.at(-1);
  if (disabled.value || index === undefined) return;
  const item = items.value[index];
  if (item.segment.row !== null) {
    cells.value[item.segment.row] = item.previous;
    copied.value = false;
  } else if (!(await change({ kind: "undo" }))) return;
  history.value.pop();
  item.applied = false;
  for (const other of items.value) other.position = "";
}

async function copy() {
  if (output.value === null || !adopted.value) return;
  try {
    await navigator.clipboard.writeText(output.value);
    copied.value = true;
    error.value = "";
  } catch {
    error.value = "无法写入剪贴板，请从下方文本框手工复制。";
  }
}
</script>

<template>
  <p v-if="error" role="alert" class="callout err">{{ error }}</p>
  <p v-if="busy" role="status">正在复查材料…</p>
  <p v-else-if="!suggestions.length">没有待处理的有效建议，请返回手动核对。</p>
  <div v-for="entry in suggestions" :key="entry.index" class="suggestion" data-testid="model-suggestion">
    <strong>{{ entry.item.label }} · {{ entry.item.reason }}</strong>
    <p v-if="entry.item.applied">已采用 · {{ entry.item.original }} → {{ entry.item.replacement || '删除' }}</p>
    <template v-else-if="!entry.offsets.length">
      <p>{{ entry.item.original }} → {{ entry.item.replacement || '删除' }} · 请手动核对位置</p>
      <TlButton size="sm" variant="ghost" :disabled="disabled" @click="entry.item.ignored = true">忽略</TlButton>
    </template>
    <template v-else>
      <p>{{ entry.item.original }} · 当前位置共 {{ entry.offsets.length }} 处</p>
      <label v-if="entry.offsets.length > 1">选择位置
        <select v-model="entry.item.position" data-testid="model-position" class="input">
          <option value="" disabled>请选择具体位置</option>
          <option v-for="(pos, number) in entry.offsets" :key="pos" :value="String(pos)">
            第 {{ number + 1 }} 处 · {{ entry.text.slice(Math.max(0, pos - 12), pos) }}【{{ entry.item.original }}】{{ entry.text.slice(pos + entry.item.original.length, pos + entry.item.original.length + 12) }}
          </option>
        </select>
      </label>
      <div class="row">
        <input v-model="entry.item.replacement" class="input" data-testid="model-replacement" aria-label="建议替换为" />
        <TlButton size="sm" variant="ghost" :disabled="disabled" data-testid="model-ignore" @click="entry.item.ignored = true">忽略</TlButton>
        <TlButton size="sm" variant="tint" data-testid="model-apply" @click="apply(entry)"
          :disabled="disabled || entry.at < 0 || entry.item.replacement === entry.item.original">
          {{ entry.item.replacement ? '采用此项' : '删除选中文字' }}
        </TlButton>
      </div>
    </template>
    <p class="context">{{ entry.text }}</p>
  </div>
  <div class="row">
    <TlButton v-if="history.length" size="sm" :disabled="disabled" data-testid="model-undo" @click="undo">撤销上次采用</TlButton>
    <TlButton v-if="!report && error" size="sm" :disabled="disabled" @click="refresh">重新复查</TlButton>
  </div>
  <template v-if="hasColumn && output !== null">
    <p>原表第 {{ firstRow }} 行起，共 {{ cells.length }} 行。仅复制已采用的替换，其余内容保留原文，请核对空行、排除行及本机遮盖项。</p>
    <textarea class="textarea" rows="4" :value="output" readonly aria-label="处理后的整列" />
    <div class="row">
      <TlButton size="sm" icon="copy" data-testid="model-copy" :disabled="!adopted || disabled" @click="copy">按原顺序复制整列</TlButton>
      <span v-if="copied" role="status">已复制，请粘回同一份工作副本。</span>
    </div>
  </template>
  <p v-else-if="column.cells.length">无法确认行数和顺序，仅提供逐条建议。</p>
</template>

<style scoped>
.suggestion { padding-top: 10px; border-top: 1px solid var(--line); }
strong { color: var(--ink); }
.context { white-space: pre-wrap; margin-top: 6px; max-height: 100px; overflow: auto; }
.row { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
.row .input { flex: 1 1 130px; }
select { margin-block: 4px; }
option { background: var(--bg-card); }
</style>
