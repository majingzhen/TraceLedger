<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import * as api from "../../api";
import {
  toApiError, type AgentCapability, type CaptureAction, type CaptureSource, type CaptureStatus, type ExecutionModel, type Task,
} from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import { shortSha } from "../../utils/format";
import TlButton from "../ui/TlButton.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import ExecutionModelPicker from "./ExecutionModelPicker.vue";
import MaterialFiles from "./MaterialFiles.vue";
import NativeTraceReview from "./NativeTraceReview.vue";
import DeliveryPreview from "./DeliveryPreview.vue";

const props = defineProps<{ task: Task }>();
const emit = defineEmits<{ running: [value: boolean] }>();
const store = useTasksStore();
const stages = {
  preparing: "正在准备工作副本", running: "正在执行", collecting: "正在核对会话与文件",
  review: "待复核原件", ready: "已复核，可交付", failed: "启动或执行失败", cancelled: "已取消", blocked: "原件交付受阻",
};
const agents = shallowRef<AgentCapability[]>([]);
const agentId = ref("codex");
const agent = computed(() => agents.value.find((item) => item.agent_id === agentId.value));
const run = shallowRef<CaptureStatus | null>(null);
const attempt = ref(crypto.randomUUID());
const model = shallowRef<ExecutionModel | null>(null);
const project = shallowRef<{ dir: string; preview: CaptureSource }>();
const candidate = ref("");
const authorized = ref(false);
const busy = ref(false);
const delivering = ref(false);
const loaded = ref(false);
const error = ref("");
const capabilityError = ref("");
const active = computed(() => run.value && ["preparing", "running", "collecting"].includes(run.value.status));
const stale = computed(() => run.value && (run.value.revision !== props.task.revision || store.dirty || store.saving));
const rerun = computed(() => run.value && !stale.value ? run.value : null);
const frozen = computed(() => !project.value && rerun.value);
const workspace = computed(() => {
  const root = agent.value?.workspace_root ?? "";
  return [root, props.task.task_id, attempt.value, "work"].join(root.includes("\\") ? "\\" : "/");
});
const disabled = computed(() => busy.value || delivering.value || store.busy || store.conflict);
const canStart = computed(() => !disabled.value && !active.value && loaded.value && authorized.value && model.value
  && agent.value?.automatic && agent.value.new_session && agent.value.native_jsonl && agent.value.model_address
  && !agent.value.reason && !!store.draft.instruction.trim());
let timer: ReturnType<typeof setTimeout> | undefined;
let disposed = false;
let operation = 0;

// 保存会替换草稿对象。只在实际发送的内容或接收方改变时撤回确认。
watch([() => model.value, agentId, () => project.value, attempt, () => store.draft.instruction, () => JSON.stringify(store.draft.uses)], () => {
  authorized.value = false;
});
watch(delivering, (value) => emit("running", value));

function fail(raw: unknown) {
  if (disposed) return;
  const issue = toApiError(raw);
  if (issue.code === "TASK_CONFLICT") store.error = issue;
  else error.value = issue.message;
}

function update(next: CaptureStatus | null) {
  if (disposed) return;
  clearTimeout(timer);
  if (next?.attempt_id !== run.value?.attempt_id) {
    attempt.value = crypto.randomUUID();
    project.value = undefined;
  }
  run.value = next;
  loaded.value = true;
  candidate.value = "";
  if (active.value && !next?.candidates.length) timer = setTimeout(() => void poll(), 800);
}

async function poll() {
  const token = ++operation;
  try {
    const next = await api.getCaptureStatus(props.task.task_id);
    if (token === operation) update(next);
  } catch (raw) {
    if (token === operation) fail(raw);
  }
}

async function refresh() {
  if (busy.value) return;
  clearTimeout(timer);
  busy.value = true;
  authorized.value = false;
  error.value = "";
  capabilityError.value = "";
  loaded.value = false;
  await Promise.all([poll(), api.getAgentCapabilities().then((options) => {
    agents.value = options;
  }).catch((raw) => {
    agents.value = [];
    capabilityError.value = toApiError(raw).message;
  })]);
  busy.value = false;
}

async function pickSource() {
  if (disabled.value) return;
  busy.value = true;
  error.value = "";
  try {
    const dir = await api.pickDirectory("从现有项目目录创建副本");
    if (dir && !disposed) {
      authorized.value = false;
      project.value = undefined;
      project.value = { dir, preview: await api.previewCaptureSource(props.task.task_id, dir) };
    }
  } catch (raw) {
    fail(raw);
  } finally {
    busy.value = false;
  }
}

async function start() {
  if (!canStart.value || !model.value) return;
  busy.value = true;
  error.value = "";
  try {
    if (!(await store.save()) || disposed || !authorized.value || !store.task || !model.value) return;
    const { task_id, revision } = store.task;
    update(await api.startCapture({
      ...model.value, task_id, revision, agent_id: agentId.value, attempt_id: attempt.value,
      rerun_from: run.value?.revision === revision ? run.value.attempt_id : null,
      source_dir: project.value?.dir ?? null, source_digest: project.value?.preview.digest ?? null,
    }));
  } catch (raw) {
    fail(raw);
    if (!disposed) await poll();
  } finally {
    busy.value = false;
    authorized.value = false;
  }
}

async function finish(action: CaptureAction) {
  if (!run.value || disabled.value || (action === "confirm" && stale.value)) return;
  clearTimeout(timer);
  operation++;
  busy.value = true;
  error.value = "";
  try {
    update(await api.finishCapture(props.task.task_id, run.value.attempt_id, action, action === "collect" ? candidate.value : null));
  } catch (raw) {
    fail(raw);
    if (!disposed) await poll();
  } finally {
    busy.value = false;
  }
}

onMounted(refresh);
onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(timer);
});
</script>

<template>
  <div class="sec-head">
    <h2 class="wiz-h">{{ run ? stages[run.status] : '用甲方模型跑一次' }}</h2>
    <div class="wiz-actions">
      <TlButton v-if="active || run?.status === 'review'" size="sm" :disabled="disabled" data-testid="capture-cancel" @click="finish('cancel')">取消采集</TlButton>
      <TlButton icon="refresh" size="sm" data-testid="capture-refresh" :disabled="busy || delivering" @click="refresh">刷新状态</TlButton>
    </div>
  </div>
  <p v-if="error" class="callout err" role="alert">{{ error }}</p>
  <TlSkeleton v-if="!loaded && busy" height="140px" />
  <section v-if="run" aria-label="最近一次采集">
    <p class="wiz-d" role="status">{{ run.agent_id }} {{ run.version }} · {{ run.model }} · {{ run.destination }}</p>
    <p class="wiz-d">运行 {{ run.attempt_id }}　任务修订 {{ run.revision }}</p>
    <p v-if="run.source_dir" class="wiz-d">项目来源　{{ run.source_dir }}</p>
    <p class="wiz-d">工作副本　{{ run.workspace }}</p>
    <pre v-if="run.git_status" class="code">{{ run.git_status }}</pre>
    <p v-if="run.error" role="alert" class="callout err">{{ run.error.message }}</p>
    <p v-if="stale" class="callout">任务已更新，本次结果仅供查看。请按当前需求重新采集。</p>
    <div v-if="run.status === 'collecting' && run.candidates.length" class="wiz-btns">
      <label class="field-label">找到多份原件，请核对主会话
        <select v-model="candidate" class="input" data-testid="capture-candidate" :disabled="disabled">
          <option value="" disabled>选择原生 JSONL</option>
          <option v-for="entry in run.candidates" :key="entry.candidate_id" :value="entry.candidate_id">{{ entry.name }}</option>
        </select>
      </label>
      <TlButton variant="tint" :disabled="!candidate || disabled" data-testid="capture-collect" @click="finish('collect')">核对所选原件</TlButton>
    </div>
    <NativeTraceReview v-if="run.trace && run.diff" :key="run.attempt_id" :trace="run.trace" :diff="run.diff"
      :workspace="run.workspace" :reviewing="run.status === 'review' && !stale" :disabled="disabled" @confirm="finish('confirm')" />
    <div v-if="run.status === 'ready' && !stale && loaded" class="delivery">
      <DeliveryPreview :key="run.attempt_id" :task="task" :attempt-id="run.attempt_id" @running="delivering = $event" />
    </div>
  </section>
  <details v-if="loaded && !active" :open="!run || stale || run.status === 'cancelled' || run.status === 'failed' || run.status === 'blocked'">
    <summary v-show="run">重新采集</summary>
    <fieldset :disabled="disabled">
      <label class="field">
        <span class="field-label">正式需求 · 作为新会话首条消息</span>
        <textarea v-model="store.draft.instruction" class="textarea" rows="3" data-testid="capture-instruction" placeholder="写明要完成的任务、产物和验收要求" />
      </label>
      <div class="source">
        <template v-if="project">
          <h3 class="sec-title">项目副本</h3>
          <p class="wiz-d">{{ project.dir }} · 摘要 {{ shortSha(project.preview.digest) }}</p>
          <details open>
            <summary>纳入 {{ project.preview.files.length }} 项 · 排除 {{ project.preview.excluded.length }} 项</summary>
            <pre class="code">{{ project.preview.files.join('\n') }}</pre>
            <p v-if="project.preview.excluded.length" class="wiz-d">排除　{{ project.preview.excluded.join('、') }}</p>
          </details>
          <p class="wiz-d">{{ project.preview.git_status === null ? '普通文件夹' : '已有 Git 改动' }}</p>
          <pre v-if="project.preview.git_status !== null" class="code">{{ project.preview.git_status || '工作树干净' }}</pre>
        </template>
        <p v-else-if="frozen" class="wiz-d">复用上次冻结的原始输入　{{ frozen.source_dir || '任务输入文件' }}</p>
        <MaterialFiles v-else role="input" />
        <div class="wiz-btns">
          <TlButton size="sm" icon="folder" data-testid="capture-source" @click="pickSource">{{ project ? '重选项目目录' : '从现有项目目录创建副本' }}</TlButton>
          <TlButton v-if="project" size="sm" variant="ghost" @click="project = undefined">{{ rerun ? '使用上次冻结输入' : '使用任务输入' }}</TlButton>
        </div>
      </div>
      <label class="field">
        <span class="field-label">执行客户端</span>
        <select v-model="agentId" class="input" data-testid="capture-agent">
          <option v-for="item in agents" :key="item.agent_id" :value="item.agent_id">{{ item.name }} · {{ item.version }}</option>
        </select>
      </label>
      <p v-if="capabilityError || agent?.reason" role="alert" class="callout err">{{ capabilityError || agent?.reason }}</p>
      <template v-else-if="agent">
        <p class="wiz-d">自动执行 · 仅申请写入工作副本 · 审批请求自动拒绝 · {{ agent.authentication }}</p>
        <p class="wiz-d">新会话保留完整原生 JSONL，最终回复保存为 codex-answer.md。</p>
        <p class="wiz-d" data-testid="capture-workspace">工作副本　{{ workspace }}</p>
      </template>
      <ExecutionModelPicker v-model="model" purpose="capture" />
      <div class="wiz-foot">
        <label><input v-model="authorized" type="checkbox" data-testid="capture-authorize" />已核对正式需求与输入材料，允许本次发送</label>
        <TlButton variant="primary" :disabled="!canStart" data-testid="capture-start" @click="start">
          {{ frozen ? '从原始输入重跑' : run ? '按当前需求重新采集' : '启动采集' }}
        </TlButton>
      </div>
    </fieldset>
  </details>
</template>

<style scoped>
fieldset { min-width: 0; margin: 0; border: 0; padding: 0; }
.field { margin-top: 14px; }
.field textarea { font: inherit; }
option { background: var(--bg-card); }
.source, .delivery, section + details { border-top: 1px solid var(--line); margin-top: 16px; padding-top: 16px; }
summary { cursor: pointer; color: var(--accent); font-weight: 600; padding: 4px 0; }
.code { white-space: pre-wrap; max-height: 175px; overflow: auto; margin-top: 6px; }
.wiz-btns { align-items: end; }
.wiz-btns label { min-width: 0; }
.wiz-foot label { font-size: 13px; }
input[type=checkbox] { accent-color: var(--accent); margin-right: 6px; vertical-align: middle; }
</style>
