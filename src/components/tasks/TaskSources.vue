<script setup lang="ts">
import { computed, ref, shallowRef } from "vue";
import * as api from "../../api";
import { toApiError, type SessionEntry, type SourceFile, type SourceSession, type SourceStep, type Task, type TraceLink } from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import { formatDateTime, shortSha } from "../../utils/format";
import TlButton from "../ui/TlButton.vue";
import TlModal from "../ui/TlModal.vue";
import TlPagination from "../ui/TlPagination.vue";
import { useToast } from "../ui/useToast";
import { appendLinks, linkKey, taskLabel } from "./traceLinks";

const store = useTasksStore();
const toast = useToast();
const open = ref(false);
const loading = ref(false);
const saving = ref(false);
const error = ref("");
const stale = ref(false);
const sessions = shallowRef<SessionEntry[]>([]);
const otherTasks = shallowRef<Task[]>([]);
const target = ref("");
const parent = ref("");
const dependencies = ref<string[]>([]);
const sessionIds = ref<string[]>([]);
const keyword = ref("");
const output = ref("");
const evidence = shallowRef<SourceSession[]>([]);
const selected = ref(new Map<string, TraceLink>());
const page = ref(1);
const pageSize = ref(20);
let generation = 0;

const busy = computed(() => loading.value || saving.value || store.busy || store.conflict);
const filtered = computed(() => {
  const term = keyword.value.trim().toLowerCase();
  return sessions.value.filter((s) => [s.title, s.harness, s.summary, s.id].some((text) => text.toLowerCase().includes(term)));
});
const matchLabels = { path: "路径匹配", name: "文件名匹配", sha256: "摘要匹配" };
const stepLabels = { user: "用户", tool_call: "工具调用", tool_result: "工具结果", assistant: "助手", reasoning: "思考", system: "系统", unknown: "未知步骤" };

// 同一会话按步骤判断。只有解析为同一本机路径且时间明确的写入才影响其他会话。
const writes = computed(() => {
  const paths = new Map<string, Map<string, { index: number; time: number }>>();
  for (const session of evidence.value) {
    for (const step of session.steps) {
      if (step.kind !== "tool_call" || step.is_error !== false) continue;
      for (const file of step.files) {
        if (!file.write) continue;
        const key = file.path_key ?? file.path;
        const bySession = paths.get(key) ?? new Map<string, { index: number; time: number }>();
        const last = bySession.get(session.session_id);
        const time = Date.parse(step.ts ?? "");
        bySession.set(session.session_id, {
          index: Math.max(last?.index ?? -1, step.link.step_index),
          time: Math.max(last?.time ?? -Infinity, Number.isFinite(time) ? time : -Infinity),
        });
        paths.set(key, bySession);
      }
    }
  }
  return paths;
});

function hasLaterWrite(step: SourceStep, file: SourceFile) {
  if (step.kind !== "tool_call" || file.write) return false;
  const bySession = writes.value.get(file.path_key ?? file.path);
  if (!bySession) return false;
  for (const [id, last] of bySession) {
    if (id === step.link.session_id) {
      if (last.index > step.link.step_index) return true;
    } else if (file.path_key && step.ts && last.time > Date.parse(step.ts)) return true;
  }
  return false;
}

function groupTurns(session: SourceSession) {
  const groups = new Map<number, SourceStep[]>();
  for (const step of session.steps) {
    const group = groups.get(step.turn) ?? [];
    group.push(step);
    groups.set(step.turn, group);
  }
  return Array.from(groups, ([turn, steps]) => {
    const files = steps.flatMap((step) => step.files.map((file) => ({
      file, step, overwritten: hasLaterWrite(step, file),
    })));
    return { turn, session, steps, files, matched: files.some(({ file }) => file.matches.length) };
  });
}
const turns = computed(() => evidence.value.flatMap(groupTurns));
const pageTurns = computed(() => turns.value.slice((page.value - 1) * pageSize.value, page.value * pageSize.value));
const problems = computed(() => evidence.value.filter((source) => source.problem));
const selectedTitle = computed(() => selected.value.size + " 个步骤");
const selectedTask = computed(() => otherTasks.value.find((task) => task.task_id === target.value));
const saveLabel = computed(() => {
  if (target.value === "child") return "创建子任务";
  if (target.value === "new") return "拆分到新任务";
  return selectedTask.value ? "合并到所选任务" : "保存关联";
});

function toggle(steps: SourceStep[], checked: boolean) {
  for (const { link } of steps) {
    if (checked) selected.value.set(linkKey(link), link);
    else selected.value.delete(linkKey(link));
  }
}
function checked(step: SourceStep) {
  return selected.value.has(linkKey(step.link));
}
function resetResults() {
  evidence.value = [];
  page.value = 1;
  error.value = "";
}
function changeRange() {
  resetResults();
  const retained = new Set(sessionIds.value);
  for (const [id, link] of selected.value) {
    if (!retained.has(link.session_id)) selected.value.delete(id);
  }
}
async function query() {
  const current = store.task;
  if (!current || !sessionIds.value.length) return;
  const token = generation;
  loading.value = true;
  resetResults();
  try {
    const result = await api.findTaskSources(current, [...sessionIds.value], output.value || null);
    if (token !== generation) return;
    evidence.value = result;
    const available = new Set(result.flatMap((source) => source.steps.map((s) => linkKey(s.link))));
    for (const key of selected.value.keys()) {
      if (!available.has(key)) {
        selected.value.delete(key);
        stale.value = true;
      }
    }
  } catch (err) {
    if (token === generation) error.value = toApiError(err).message;
  } finally {
    if (token === generation) loading.value = false;
  }
}
async function start() {
  if (busy.value || !(await store.save()) || !store.task) return;
  const task = store.task;
  const token = ++generation;
  open.value = true;
  loading.value = true;
  selected.value = new Map(task.trace_links.map((link) => [linkKey(link), link]));
  sessionIds.value = [...new Set(task.trace_links.map((link) => link.session_id))];
  target.value = "";
  parent.value = task.parent_id ?? "";
  dependencies.value = [...(task.dependencies ?? [])];
  output.value = "";
  keyword.value = "";
  stale.value = false;
  resetResults();
  sessions.value = [];
  otherTasks.value = [];
  try {
    const [list, tasks] = await Promise.all([api.listSessions(), api.listTasks()]);
    if (token !== generation) return;
    otherTasks.value = tasks.filter((other) => !other.read_only && other.task_id !== task.task_id);
    const missing = sessionIds.value.filter((id) => !list.sessions.some((s) => s.id === id));
    sessions.value = list.sessions;
    if (missing.length) stale.value = true;
    if (sessionIds.value.length) await query();
  } catch (err) {
    if (token === generation) error.value = toApiError(err).message;
  } finally {
    if (token === generation) loading.value = false;
  }
}
function close() {
  if (saving.value) return;
  generation++;
  open.value = false;
  loading.value = false;
}
async function save() {
  if (busy.value || !store.task) return;
  const links = [...selected.value.values()].map((link) => ({ ...link }));
  if (target.value && !links.length) return;
  saving.value = true;
  error.value = "";
  try {
    if (target.value) {
      const parentId = target.value === "child" ? store.task.task_id : undefined;
      const saved = await appendLinks(selectedTask.value ?? null, async () => links, parentId);
      toast.show("已关联到" + taskLabel(saved));
    } else {
      const saved = await store.change((task) => api.saveTraceLinks(task, {
        links, parent_id: parent.value || null, dependencies: [...dependencies.value],
      }));
      if (!saved) throw store.error;
    }
    open.value = false;
  } catch (err) {
    const issue = toApiError(err);
    if (issue.code === "TRACE_STALE") stale.value = true;
    error.value = issue.message;
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <TlButton data-testid="sources-open" size="sm" :disabled="busy" @click="start">
    {{ store.task?.trace_links.length ? '历史来源 · ' + store.task.trace_links.length + ' 步' : '关联历史工作' }}
  </TlButton>
  <TlModal :open="open" title="关联历史工作" width="880px" @close="close">
    <fieldset :disabled="busy" class="source-fields">
      <div class="source-grid">
        <aside>
          <label class="field-label">会话范围
            <input v-model="keyword" type="search" class="input" placeholder="搜索会话或客户端" />
          </label>
          <div class="sessions">
            <label v-for="item in filtered" :key="item.id" :class="{ picked: sessionIds.includes(item.id) }">
              <input v-model="sessionIds" type="checkbox" data-testid="sources-session" :value="item.id" @change="changeRange" />
              <span>{{ item.title || item.id }}<small>{{ item.harness }} · {{ formatDateTime(item.started_at) }}</small></span>
            </label>
            <p v-if="!loading && !filtered.length">{{ sessions.length ? '没有匹配的会话' : '暂无会话，可继续手工补充材料。' }}</p>
          </div>
        </aside>
        <section>
          <div class="line">
            <select v-model="output" class="input" aria-label="用于反查的成果" data-testid="sources-output" @change="resetResults">
              <option value="">查看全部轮次</option>
              <option v-for="file in store.outputs" :key="file.version_id" :value="file.version_id">按成果查找 · {{ file.file_name }}</option>
            </select>
            <TlButton size="sm" variant="tint" :disabled="!sessionIds.length" data-testid="sources-find" @click="query">查找来源（{{ sessionIds.length }}）</TlButton>
          </div>
          <div class="turns">
            <p v-if="loading" role="status">正在读取本机来源…</p>
            <p v-else-if="!evidence.length">选择会话后查找轮次。取消勾选会话会移除其中已选的步骤。</p>
            <p v-for="source in problems" :key="source.session_id" class="notice">{{ source.title }} · {{ source.problem }}</p>
            <p v-if="output && evidence.length" role="status">{{ turns.filter((row) => row.matched).length }} 轮命中成果线索，其他轮次可作为上下文补选。</p>
            <div v-for="row in pageTurns" :key="row.session.session_id + '-' + row.turn" class="source-row" :class="{ picked: row.steps.some(checked) }">
              <small>{{ row.session.title || row.session.session_id }} · {{ row.turn ? '第 ' + row.turn + ' 轮' : '对话前记录' }}</small>
              <label class="turn-title">
                <input type="checkbox" data-testid="sources-turn" :checked="row.steps.every(checked)"
                  :indeterminate="row.steps.some(checked) && !row.steps.every(checked)"
                  @change="toggle(row.steps, ($event.target as HTMLInputElement).checked)" />
                {{ row.steps[0].text || '选择这组步骤' }}
              </label>
              <div v-for="({ file, step, overwritten }, i) in row.files" :key="i" class="file">
                <strong>{{ step.kind === 'tool_result' ? '返回路径' : file.write ? '写入' : '读取' }}</strong> {{ file.path }}
                <b v-if="step.is_error">操作失败</b>
                <b v-else-if="file.write && step.is_error === null" class="notice">结果待确认</b>
                <small>{{ formatDateTime(step.ts) }} · {{ step.tool_name }} {{ step.tool_call_id }}</small>
                <b v-if="file.matches.length">{{ file.matches.map((key) => matchLabels[key]).join('、') }}</b>
                <span v-if="overwritten" class="notice">缺修改前版本，请补充原始输入。</span>
                <small v-if="file.status === 'current'">当前版本待核对
                  <span v-if="file.mtime_ms"> · {{ formatDateTime(new Date(file.mtime_ms).toISOString()) }}</span>
                  <span v-if="file.sha256" class="mono" :title="file.sha256"> · SHA-256 {{ shortSha(file.sha256) }}</span>
                </small>
                <small v-else class="notice">仅找到路径，请人工补充材料。</small>
              </div>
              <details v-if="row.steps.length > 1">
                <summary>逐步选择（{{ row.steps.filter(checked).length }}/{{ row.steps.length }}）</summary>
                <label v-for="step in row.steps" :key="step.link.step_index">
                  <input type="checkbox" :checked="checked(step)" @change="toggle([step], ($event.target as HTMLInputElement).checked)" />
                  步骤 {{ step.link.step_index }} · {{ stepLabels[step.kind] }} {{ step.tool_name }} {{ step.tool_call_id }} {{ step.is_error ? '失败' : '' }}
                </label>
              </details>
            </div>
          </div>
          <TlPagination v-model:page="page" v-model:page-size="pageSize" :sizes="[20, 50, 100]" :total="turns.length" @update:page-size="page = 1" />
        </section>
      </div>
      <div class="line">
        <span role="status">已选 {{ selectedTitle }}</span>
        <TlButton size="sm" variant="ghost" data-testid="sources-clear" :disabled="!selected.size" @click="selected.clear()">清空选择</TlButton>
        <span class="spacer" />
        <TlButton size="sm" data-testid="sources-supply" @click="store.pick('input')">补充输入</TlButton>
        <TlButton size="sm" @click="store.pick('output')">补充输出</TlButton>
      </div>
      <label>保存到
        <select v-model="target" class="input" data-testid="sources-target">
          <option value="">当前任务</option>
          <option value="new">拆分到新任务</option>
          <option value="child">创建当前任务的子任务</option>
          <option v-for="other in otherTasks" :key="other.task_id" :value="other.task_id">合并到 {{ taskLabel(other) }}</option>
        </select>
      </label>
      <details v-if="!target && otherTasks.length" class="relations">
        <summary>主任务和依赖（{{ (parent ? 1 : 0) + dependencies.length }}）</summary>
        <label>主任务
          <select v-model="parent" class="input" data-testid="sources-parent">
            <option value="">独立任务</option>
            <option v-for="other in otherTasks" :key="other.task_id" :value="other.task_id">{{ taskLabel(other) }}</option>
          </select>
        </label>
        <span>依赖的任务</span>
        <label v-for="other in otherTasks" :key="other.task_id">
          <input v-model="dependencies" data-testid="sources-dependency" type="checkbox" :value="other.task_id" />{{ taskLabel(other) }}
        </label>
      </details>
      <p v-if="target">只追加所选来源，当前任务可另行删减。各任务独立选择交付材料。</p>
      <p v-else>历史来源仅用于本机核对。补充的文件会直接保存到当前任务。</p>
      <p v-if="stale" role="alert" class="notice">历史来源已更新，请重新选择。保存会移除无法核实的关联。</p>
      <p v-if="error || store.error" role="alert" class="field-err">{{ error || store.error?.message }}</p>
    </fieldset>
    <template #footer>
      <TlButton :disabled="saving" @click="close">返回</TlButton>
      <TlButton variant="primary" data-testid="sources-save" :disabled="busy || (!!target && !selected.size)" @click="save">{{ saveLabel }}</TlButton>
    </template>
  </TlModal>
</template>

<style scoped>
.source-fields { border: none; min-width: 0; padding: 0; margin: 0; overflow-wrap: anywhere; }
.source-grid { display: grid; grid-template-columns: minmax(180px, 30%) minmax(0, 1fr); gap: 18px; }
.source-grid aside { border-right: 1px solid var(--line); padding-right: 14px; }
.source-grid section, aside { min-width: 0; }
.field-label, small { display: block; }
small { font-size: 12px; color: var(--ink-2); }
.sessions, .turns { overflow-y: auto; max-height: 34vh; margin-top: 8px; }
.sessions label, .source-row { display: flex; gap: 6px; padding: 7px; align-items: start; color: var(--ink); }
.source-row { display: block; border-top: 1px solid var(--line); }
.source-row label, .relations label { display: block; margin-block: 4px; }
label, summary, input[type=checkbox] { cursor: pointer; }
input[type=checkbox] { accent-color: var(--accent); margin: 4px 4px 0 0; flex: none; }
.picked { background: var(--accent-soft); border-radius: var(--r-xs); }
.notice { color: var(--orange-ink); }
.turn-title { font-size: 14px; font-weight: 550; white-space: pre-wrap; }
.file, .source-row details { font-size: 12px; margin: 6px 0 0 18px; }
.file b, summary { color: var(--accent); margin-right: 6px; }
.line { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; margin: 8px 0; }
.line select { flex: 1 1 140px; width: auto; }
.input { min-width: 0; max-width: 100%; padding: 6px 8px; }
.spacer { flex: 1; }
.relations, p { margin-top: 8px; }
@media (max-width: 680px) {
  .source-grid { grid-template-columns: minmax(0, 1fr); gap: 8px; }
  .source-grid aside { border-right: none; padding-right: 0; }
  .sessions { max-height: 20vh; }
}
</style>
