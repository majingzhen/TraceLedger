<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import * as api from "../../api";
import {
  isLoopback, MODEL_POLICIES, MODEL_PURPOSES, toApiError,
  type ModelPolicy, type ModelPreview, type ModelResult, type ModelSegment, type ModelSettings, type ReviewPurpose,
} from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import TlButton from "../ui/TlButton.vue";
import TlModal from "../ui/TlModal.vue";
import RedactionSuggestions from "./RedactionSuggestions.vue";
import { readColumn } from "./modelColumn";

const props = defineProps<{ purpose: ReviewPurpose; disabled?: boolean }>();
const store = useTasksStore();
const fields: Record<string, string> = { title: "任务名称", instruction: "任务说明", approach: "人工做法", answer_text: "文字答案" };
const labels = { redact: "用模型辅助脱敏", analyze: "分析历史任务", compose: "拟写任务草稿" };
const statuses = { running: "正在处理", succeeded: "模型已返回", failed: "处理失败", cancelled: "已取消", stale: "材料已更新，请重新准备" };
const open = ref(false);
const settings = shallowRef<ModelSettings>();
const taskPolicy = ref<ModelPolicy>("allowed");
const manual = ref<string[]>([]);
const serviceId = ref("");
const credentialId = ref("");
const paste = ref("");
const firstRow = ref(1);
const column = shallowRef(readColumn(""));
const scopeId = ref("");
const segments = ref<Array<ModelSegment & { selected: boolean }>>([]);
const preview = shallowRef<ModelPreview>();
const groups = shallowRef<ModelSegment[][]>([]);
const frozen = computed(() => groups.value.flat());
const result = shallowRef<ModelResult>();
const rejected = ref<number[]>([]);
const loading = ref(false);
const sending = ref(false);
const cancelling = ref(false);
const error = ref("");
const backButton = ref<InstanceType<typeof TlButton>>();
let operation = 0;
let changingPolicy = false;
let timer: ReturnType<typeof setTimeout> | undefined;

const unsavedPolicy = computed(() => taskPolicy.value !== (store.task?.model_policy ?? "allowed")
  || JSON.stringify(manual.value) !== JSON.stringify(store.task?.manual_fields ?? []));
const policy = computed(() => {
  const policies = [settings.value?.policy ?? "manual", taskPolicy.value];
  if (policies.includes("manual")) return "manual";
  return policies.includes("local") ? "local" : "allowed";
});
const services = computed(() => settings.value?.services.filter((service) => service.purposes.includes(props.purpose)
  && (policy.value === "allowed" || (policy.value === "local" && service.local_verified))) ?? []);
const service = computed(() => services.value.find((item) => item.service_id === serviceId.value));
const credentials = computed(() => settings.value?.credentials.filter((entry) => entry.service_id === serviceId.value
  && entry.service_version === service.value?.version && entry.purposes.includes(props.purpose)) ?? []);
const anonymous = computed(() => service.value && (service.value.protocol === "ollama" || isLoopback(service.value.base_url)));
const validCredential = computed(() => credentialId.value === "anonymous" ? anonymous.value
  : credentials.value.some((entry) => entry.credential_id === credentialId.value));
const selected = computed(() => segments.value.filter((item) => item.selected));
const blocked = computed(() => loading.value || store.busy || store.saving || store.dirty || store.conflict);
const validRow = computed(() => Number.isSafeInteger(firstRow.value) && firstRow.value > 0
  && Number.isSafeInteger(firstRow.value + column.value.cells.length));
const canPrepare = computed(() => !blocked.value && !unsavedPolicy.value && !!scopeId.value && validCredential.value
  && !!service.value && selected.value.length > 0 && selected.value.every((item) => item.text.trim())
  && (!paste.value || validRow.value));
const editing = computed(() => !preview.value && !result.value && !sending.value);
const options = computed(() => {
  const rows = props.purpose === "analyze" ? result.value?.candidates : result.value?.drafts;
  return (rows ?? []).map((item, index) => ({ item, index })).filter(({ item, index }) => !rejected.value.includes(index)
    && !manual.value.includes("field" in item ? item.field : "title") && item.segment_ids.length > 0
    && item.segment_ids.every((id) => frozen.value.some((segment) => segment.segment_id === id)));
});

function label(item: ModelSegment) {
  return item.row === null ? item.label : "粘贴文字 · 第 " + (firstRow.value + item.row) + " 行";
}

function source(id: string) {
  return frozen.value.find((entry) => entry.segment_id === id)!;
}

function fail(err: unknown) {
  const issue = toApiError(err);
  if (issue.code === "TASK_CONFLICT") store.error = issue;
  error.value = issue.message;
}

function clearPreview() {
  clearTimeout(timer);
  operation++;
  const pending = preview.value;
  preview.value = undefined;
  result.value = undefined;
  groups.value = [];
  rejected.value = [];
  error.value = "";
  sending.value = false;
  cancelling.value = false;
  loading.value = false;
  if (pending) void api.cancelModelReview(pending.preview_id).catch(fail);
}

function close() {
  clearPreview();
  open.value = false;
  segments.value = [];
  scopeId.value = "";
  paste.value = "";
  column.value = readColumn("");
}

onBeforeUnmount(close);
watch(() => store.task, () => {
  if (open.value && !changingPolicy && result.value?.status !== "succeeded") close();
}, { flush: "sync" });
watch(() => store.dirty, (dirty) => {
  if (dirty && open.value) close();
}, { flush: "sync" });

async function loadScope() {
  const task = store.task;
  if (!task || !open.value) return;
  const token = ++operation;
  loading.value = true;
  error.value = "";
  scopeId.value = "";
  segments.value = [];
  column.value = readColumn(paste.value);
  try {
    const scope = await api.getModelScope(task, props.purpose, column.value.cells);
    if (token !== operation) return;
    scopeId.value = scope.scope_id;
    segments.value = scope.segments.map((item) => ({ ...item, selected: false }));
  } catch (err) {
    if (token === operation) fail(err);
  } finally {
    if (token === operation) loading.value = false;
  }
}

async function start() {
  if (loading.value || store.busy || !(await store.save()) || !store.task) return;
  open.value = true;
  loading.value = true;
  error.value = "";
  if (!paste.value) firstRow.value = 1;
  settings.value = undefined;
  taskPolicy.value = store.task.model_policy ?? "allowed";
  manual.value = [...(store.task.manual_fields ?? [])];
  const token = ++operation;
  try {
    const data = await api.listModelServices();
    if (token !== operation) return;
    settings.value = data;
    serviceId.value = services.value[0]?.service_id ?? "";
    credentialId.value = "";
    if (services.value.length) await loadScope();
  } catch (err) {
    if (token === operation) fail(err);
  } finally {
    if (token === operation) loading.value = false;
  }
}

async function savePolicy() {
  if (!unsavedPolicy.value || blocked.value) return;
  changingPolicy = true;
  const saved = await store.change((task) => api.setTaskPolicy(task, taskPolicy.value, [...manual.value]));
  changingPolicy = false;
  if (!open.value) return;
  if (saved) await start();
  else error.value = store.error?.message ?? "保存失败，请重新核对任务策略";
}

// 预览以 Rust 再次掩盖并冻结的正文为准。原始 JSON 仍逐字完整显示。
function previewSegments(prepared: ModelPreview): ModelSegment[][] {
  const invalid = () => new Error("请求与选中范围不符，请返回修改");
  let offset = 0;
  const batches = prepared.requests.map((body) => {
    const input = JSON.parse(JSON.parse(body).messages[1].content);
    const batch = input.segments ?? [input];
    if (!Array.isArray(batch) || !batch.length) throw invalid();
    return batch.map(({ segment_id, text }) => {
      const original = selected.value[offset++];
      if (!original || original.segment_id !== segment_id || typeof text !== "string") throw invalid();
      return { ...original, text };
    });
  });
  if (offset !== selected.value.length) throw invalid();
  return batches;
}

async function prepare() {
  const item = service.value;
  if (!editing.value || !canPrepare.value || !item || !store.task) return;
  const token = ++operation;
  loading.value = true;
  error.value = "";
  try {
    const prepared = await api.prepareModelReview(store.task, {
      purpose: props.purpose, service_id: item.service_id, service_version: item.version, model: item.model,
      credential_id: credentialId.value === "anonymous" ? null : credentialId.value, scope_id: scopeId.value,
      pasted: column.value.cells, segments: selected.value.map(({ segment_id, text }) => ({ segment_id, text })),
    });
    if (token !== operation) {
      await api.cancelModelReview(prepared.preview_id);
      return;
    }
    preview.value = prepared;
    groups.value = previewSegments(prepared);
    const remaining = prepared.expires_at - Date.now();
    timer = setTimeout(() => {
      clearPreview();
      error.value = "预览已过期，请重新确认范围。";
    }, Math.max(0, remaining));
    loading.value = false;
    await nextTick();
    backButton.value?.$el.focus({ preventScroll: true });
  } catch (err) {
    if (token !== operation) return;
    clearPreview();
    fail(err);
  }
}

function update(job: ModelResult) {
  clearTimeout(timer);
  result.value = job;
  error.value = job.error?.message ?? "";
  sending.value = job.status === "running";
  if (sending.value) timer = setTimeout(poll, 300);
  else preview.value = undefined;
}

async function poll() {
  const id = preview.value?.preview_id;
  if (!id || !sending.value) return;
  const token = ++operation;
  try {
    const job = await api.getModelResult(id);
    if (token === operation) update(job);
  } catch (err) {
    if (token === operation) fail(err);
  }
}

async function send(event: MouseEvent) {
  const pending = preview.value;
  if (event.detail > 1 || !pending || sending.value || blocked.value) return;
  if (pending.expires_at <= Date.now()) {
    clearPreview();
    error.value = "预览已过期，请重新确认范围。";
    return;
  }
  const token = ++operation;
  sending.value = true;
  clearTimeout(timer);
  try {
    const job = await api.confirmModelSend(pending.preview_id);
    if (token === operation) update(job);
  } catch (err) {
    if (token !== operation) return;
    clearPreview();
    fail(err);
  }
}

async function cancelJob() {
  if (cancelling.value || !preview.value) return;
  const token = ++operation;
  cancelling.value = true;
  clearTimeout(timer);
  try {
    await api.cancelModelReview(preview.value.preview_id);
    if (token === operation) await poll();
  } catch (err) {
    if (token === operation) fail(err);
  } finally {
    cancelling.value = false;
  }
}

async function accept(index: number, additional: number[] = []) {
  const job = result.value;
  if (!job || blocked.value) return;
  const saved = await store.change((task) => api.acceptModelSuggestion(task, job.job_id, index, additional));
  if (saved) close();
  else error.value = store.error?.message ?? "草稿保存失败，请返回手动处理。";
}
</script>

<template>
  <TlButton size="sm" variant="tint" :data-testid="'model-open-' + purpose"
    :disabled="disabled || store.busy || store.conflict || loading" @click="start">
    {{ labels[purpose] }}
  </TlButton>
  <TlModal :open="open" :title="labels[purpose]" width="740px" @close="close">
    <div class="model-body">
      <fieldset v-if="editing && settings" :disabled="loading || store.busy">
        <div class="row">
          <span>全局策略 · {{ MODEL_POLICIES[settings.policy] }}</span>
          <label>本任务
            <select v-model="taskPolicy" class="input" data-testid="model-task-policy">
              <option v-for="(name, key) of MODEL_POLICIES" :key="key" :value="key">{{ name }}</option>
            </select>
          </label>
          <TlButton size="sm" data-testid="model-save-policy" :disabled="!unsavedPolicy || blocked" @click="savePolicy">保存任务策略</TlButton>
        </div>
        <div class="row">
          仅限人工处理
          <label v-for="(name, key) in fields" :key="key">
            <input v-model="manual" type="checkbox" :value="key" :data-testid="'model-manual-' + key" />{{ name }}
          </label>
        </div>
        <p v-if="unsavedPolicy" class="callout">请保存任务策略后重新选择材料。</p>
        <p v-else-if="policy === 'manual'" class="callout neutral">当前策略为纯手动。使用模型时请在设置和本任务中选择允许的范围。</p>
        <p v-else-if="!services.length" class="callout neutral">
          {{ policy === 'local' ? '请在设置中核验本机 Ollama，或返回手动处理。' : '请在设置中添加支持「' + MODEL_PURPOSES[purpose] + '」的服务，或返回手动处理。' }}
        </p>
        <template v-else>
          <div class="row">
            <label>模型服务
              <select v-model="serviceId" class="input" data-testid="model-service" @change="credentialId = ''">
                <option v-for="item in services" :key="item.service_id" :value="item.service_id">{{ item.name }} · {{ item.model }}</option>
              </select>
            </label>
            <label>凭据
              <select v-model="credentialId" class="input" data-testid="model-credential">
                <option disabled value="">选择凭据</option>
                <option v-if="anonymous" value="anonymous">匿名（不使用凭据）</option>
                <option v-for="entry in credentials" :key="entry.credential_id" :value="entry.credential_id">{{ entry.alias }}</option>
              </select>
            </label>
          </div>
          <p v-if="!credentials.length && !anonymous" class="callout">请为此服务添加「{{ MODEL_PURPOSES[purpose] }}」凭据。</p>
          <p v-if="service" data-testid="model-recipient">{{ policy === 'local' ? '本机模型' : '按外部服务处理' }} · {{ service.destination }}</p>
          <div v-if="purpose === 'redact'" class="paste">
            <label>帮我检查这段文字
              <textarea v-model="paste" class="textarea" data-testid="model-paste" rows="2" placeholder="粘贴文字或表格中的一列"
                @input="scopeId = ''; segments = []" />
            </label>
            <div class="row">
              <label>首行行号 <input v-model.number="firstRow" type="number" min="1" class="input" data-testid="model-first-row" /></label>
              <TlButton size="sm" :disabled="!!paste && !validRow" data-testid="model-mask" @click="loadScope">在本机遮盖并重新列出范围</TlButton>
            </div>
            <p v-if="scopeId && !column.valid" class="callout">无法确认单列结构，仅提供逐条建议。</p>
          </div>
          <p v-if="!loading && !segments.length" class="callout neutral">{{ paste ? '请先在本机遮盖粘贴内容。' : '暂无可用文字，请补充材料或继续手动处理。' }}</p>
          <template v-else>
            <p>本机已先遮盖识别到的敏感项。勾选需要发送的文字，可编辑或取消勾选。</p>
            <div class="segments">
              <div v-for="item in segments" :key="item.segment_id" class="segment" :data-testid="item.row !== null ? 'model-pasted' : 'model-field'">
                <label><input v-model="item.selected" type="checkbox" data-testid="model-select" />{{ label(item) }}</label>
                <textarea v-model="item.text" rows="2" class="textarea" data-testid="model-text" :aria-label="label(item) + '待发文字'" />
              </div>
            </div>
          </template>
        </template>
      </fieldset>

      <template v-else-if="preview && !sending">
        <p class="lead">{{ service?.name }} · {{ preview.model }} · {{ preview.credential_alias || '匿名' }}</p>
        <p class="destination">{{ preview.destination }}</p>
        <p>{{ preview.requests.length }} 个模型请求，已发送 0。有效至 {{ new Date(preview.expires_at).toLocaleString() }}</p>
        <div v-if="preview.local_checks.length">
          发送前将复核本机推理，另有 {{ preview.local_checks.length }} 个核验请求
          <p v-for="(path, index) in preview.local_checks" :key="index" class="mono">GET {{ path }}</p>
        </div>
        <p>已在本机再次遮盖已识别内容。排除 {{ segments.length - selected.length }} 段，排除行及空行保留在本机，请另行核对。</p>
        <div class="segments">
          <div v-for="(body, index) in preview.requests" :key="index" class="body-text">
            <strong>请求 {{ index + 1 }}</strong>
            <div v-for="item in groups[index]" :key="item.segment_id">
              <strong>{{ label(item) }}</strong>
              <p>{{ item.text }}</p>
            </div>
            <details>
              <summary>查看完整请求和指令</summary>
              <pre class="code" data-testid="model-request">{{ body }}</pre>
            </details>
          </div>
        </div>
      </template>

      <p v-if="!result && service && !sending && !unsavedPolicy" class="callout">文字仍可能包含客户名称或业务数据。{{ policy === 'local' ? '本机模型会收到所选文字。' : '模型服务商会先收到这些文字，再给出建议。' }}</p>
      <p v-if="loading" role="status">正在本机准备…</p>
      <p v-if="sending && !result" role="status">正在确认本次授权…</p>
      <template v-if="result">
        <p class="lead" role="status">{{ statuses[result.status] }} · 已发送 {{ result.sent }}，结果未知 {{ result.unknown }}，未发送 {{ result.total - result.sent - result.unknown }}</p>
        <template v-if="result.status === 'succeeded'">
          <RedactionSuggestions v-if="purpose === 'redact'" :suggestions="result.suggestions" :segments="frozen" :column="column" :first-row="firstRow" />
          <template v-else>
            <p v-if="!options.length">没有待处理的有效建议，可继续手动处理。</p>
            <TlButton v-if="purpose === 'compose' && options.length > 1" size="sm" :disabled="blocked"
              data-testid="model-accept-all" @click="accept(options[0].index, options.slice(1).map(row => row.index))">
              将这 {{ options.length }} 项加入待核对区
            </TlButton>
            <div v-for="{ item, index } in options" :key="index" class="body-text">
              <template v-if="'title' in item">
                <strong>{{ item.title }}</strong>
                <p>归属 · {{ item.owner || '待核对' }}</p>
                <p>依赖 · {{ item.dependencies.join('、') || '无' }}</p>
                <p>缺失材料 · {{ item.missing.join('、') || '无' }}</p>
                <p>依据 · {{ item.evidence }}</p>
                <p v-if="store.task?.trace_links.length" class="callout">候选先进入待核对区。确认标题时，涉及历史的候选将只保留所引用的步骤。</p>
              </template>
              <template v-else>
                <strong>{{ item.field === 'checklist' ? '核对项' : fields[item.field] || item.field }} · {{ item.model }}</strong>
                <p>{{ item.text }}</p>
              </template>
              <details>
                <summary>来源 · {{ item.segment_ids.map(id => label(source(id))).join('、') }}</summary>
                <p v-for="id in item.segment_ids" :key="id">{{ label(source(id)) }} · {{ source(id).text }}</p>
              </details>
              <div class="row">
                <TlButton size="sm" :disabled="blocked" data-testid="model-reject" @click="rejected.push(index)">拒绝</TlButton>
                <TlButton size="sm" variant="tint" :disabled="blocked" data-testid="model-accept" @click="accept(index)">采纳到待核对区</TlButton>
              </div>
            </div>
          </template>
        </template>
      </template>
      <p v-if="error" role="alert" class="callout err">{{ error }}</p>
    </div>
    <template #footer>
      <template v-if="sending">
        <TlButton v-if="error" @click="poll">重新查询进度</TlButton>
        <TlButton :disabled="cancelling" data-testid="model-stop" @click="cancelJob">停止剩余请求</TlButton>
      </template>
      <template v-else-if="preview">
        <TlButton ref="backButton" data-testid="model-back" @click="clearPreview">返回修改</TlButton>
        <TlButton variant="primary" :disabled="blocked" data-testid="model-send" @keydown.enter.prevent.stop @click="send">仅本次发送给该模型</TlButton>
      </template>
      <template v-else>
        <TlButton data-testid="model-close" @click="close">返回手动处理</TlButton>
        <TlButton v-if="result && result.status !== 'succeeded'" data-testid="model-retry" @click="clearPreview">重新选择范围</TlButton>
        <TlButton v-if="editing && error" :disabled="loading" @click="start">重新准备</TlButton>
        <TlButton v-if="editing" variant="primary" data-testid="model-prepare" :disabled="!canPrepare" @click="prepare">确认范围，查看将发送的内容</TlButton>
      </template>
    </template>
  </TlModal>
</template>

<style scoped>
.model-body { display: grid; gap: 10px; overflow-wrap: anywhere; max-height: 64vh; overflow-y: auto; padding: 4px; }
fieldset { min-width: 0; margin: 0; border: 0; padding: 0; display: grid; gap: 10px; }
.row { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 14px; }
.row label { display: inline-flex; align-items: center; gap: 5px; min-width: 0; }
.row .input { width: auto; min-width: 0; max-width: 290px; padding-block: 6px; }
.row input[type=number] { width: 92px; }
input[type=checkbox] { accent-color: var(--accent); margin: 0 6px 0 0; vertical-align: middle; }
option { background: var(--bg-card); }
.paste { padding-top: 8px; border-top: 1px solid var(--line); }
.segments { max-height: 34vh; overflow-y: auto; padding: 4px; }
.segment { display: grid; grid-template-columns: minmax(130px, 25%) 1fr; align-items: start; gap: 8px; margin: 0 0 6px; }
.segment label { color: var(--ink); cursor: pointer; }
.textarea { font: inherit; color: var(--ink); display: block; min-height: 38px; padding: 6px 9px; }
.paste .textarea { margin: 4px 0 8px; }
.destination { font-family: var(--font-mono); color: var(--ink); }
.lead, strong { font-size: 14px; font-weight: 600; color: var(--ink); }
.body-text { padding: 10px 0; border-top: 1px solid var(--line); }
.body-text p, pre.code { white-space: pre-wrap; overflow-wrap: anywhere; color: var(--ink); }
summary { color: var(--accent); cursor: pointer; padding: 5px 0; }
@media (max-width: 560px) {
  .segment { grid-template-columns: minmax(0, 1fr); }
}
</style>
