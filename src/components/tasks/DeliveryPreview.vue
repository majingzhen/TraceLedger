<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import * as api from "../../api";
import {
  toApiError, type CaptureTemplate, type DeliveryFormat, type DeliveryPreview, type DeliveryResult, type Task,
} from "../../api/types";
import { missingItem, useTasksStore, validFileName } from "../../stores/tasks";
import { formatBytes, shortSha } from "../../utils/format";
import TlBadge from "../ui/TlBadge.vue";
import TlButton from "../ui/TlButton.vue";
import TlIcon from "../ui/TlIcon.vue";
import TlSegmented from "../ui/TlSegmented.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";

const props = defineProps<{ task: Task; attemptId?: string }>();
const emit = defineEmits<{ running: [value: boolean]; go: [step: number] }>();
const store = useTasksStore();
const deliveryKey = props.attemptId ? props.task.task_id + "/" + props.attemptId : props.task.task_id;
const captureTemplate = ref<CaptureTemplate>({
  include_input: false, include_instruction: false, include_output: true, include_patch: false,
  require_output: true, require_patch: false,
});
const checked = ref<string[]>([]);
const manual = computed(() => props.attemptId ? preview.value?.entries.filter((item) => item.manual) ?? [] : []);
const confirmed = computed(() => manual.value.every((item) => checked.value.includes(item.path)));
const formats = [{ value: "directory", label: "文件夹" }, { value: "zip", label: "ZIP" }];
const format = ref<DeliveryFormat>("directory");
const name = ref("");
const directory = ref("");
const preview = shallowRef<DeliveryPreview>();
const result = shallowRef<DeliveryResult>();
const error = ref("");
const loading = ref(true);
const starting = ref(false);
const cancelling = ref(false);
const running = computed(() => starting.value || result.value?.status === "running");
const active = computed(() => running.value || loading.value || store.busy);
const invalid = computed(() => !validFileName(name.value));
const totalBytes = computed(() => preview.value?.entries.reduce((sum, entry) => sum + entry.size, 0));
let timer: ReturnType<typeof setTimeout> | undefined;
let disposed = false;

function fail(raw: unknown) {
  if (disposed) return;
  const issue = toApiError(raw);
  if (issue.code === "TASK_CONFLICT") store.error = issue;
  else error.value = issue.message;
}

function reset() {
  preview.value = undefined;
  result.value = undefined;
  error.value = "";
  cancelling.value = false;
  checked.value = [];
  store.deliveries.delete(deliveryKey);
}

watch([name, format, captureTemplate], reset, { flush: "sync", deep: true });
watch(() => captureTemplate.value.require_patch, (required) => {
  if (required) captureTemplate.value.include_patch = true;
});
watch(() => captureTemplate.value.require_output, (required) => {
  if (required) captureTemplate.value.include_output = true;
});
watch(running, (value) => emit("running", value));

async function generate() {
  if (invalid.value || running.value) return;
  reset();
  loading.value = true;
  try {
    preview.value = props.attemptId
      ? await api.previewCaptureDelivery(props.task, props.attemptId, name.value, format.value, { ...captureTemplate.value })
      : await api.previewDelivery(props.task, name.value, format.value);
  } catch (err) {
    fail(err);
  } finally {
    loading.value = false;
  }
}

function update(next: DeliveryResult) {
  result.value = next;
  if (disposed) return;
  clearTimeout(timer);
  if (next.status === "running") timer = setTimeout(() => void progress(next.job_id), 250);
}

async function progress(job: string) {
  try {
    const next = await api.getDeliveryResult(job);
    error.value = "";
    update(next);
  } catch (err) {
    fail(err);
  }
}

async function initialise() {
  const { task } = props;
  const missing = !props.attemptId && missingItem(task, task.answer_stale);
  if (missing) {
    emit("go", missing.step);
    return;
  }
  try {
    const previous = store.deliveries.get(deliveryKey);
    if (previous) {
      name.value = previous.preview.package_name;
      format.value = previous.preview.format;
      if (previous.template) captureTemplate.value = { ...previous.template };
      preview.value = previous.preview;
      directory.value = previous.directory;
      store.deliveries.set(deliveryKey, previous);
      await progress(previous.preview.job_id);
      return;
    }
    if (props.attemptId) {
      name.value = "原生采集包-" + props.attemptId.slice(0, 8);
      await generate();
      return;
    }
    const report = await api.reviewMaterials(task);
    if (disposed) return;
    if (!report.confirmed) {
      emit("go", 4);
      return;
    }
    // 任务名称也可能被替换，默认包名只能取自复核后的文本。
    name.value = report.documents.find((doc) => doc.label === "任务名称")?.text.trim() || "工作交付包";
    if (!invalid.value) await generate();
  } catch (err) {
    fail(err);
  } finally {
    loading.value = false;
  }
}

async function pick() {
  loading.value = true;
  try {
    const path = await api.pickDirectory();
    if (path) directory.value = path;
  } catch (err) {
    fail(err);
  } finally {
    loading.value = false;
  }
}

async function start() {
  const locked = preview.value;
  if (!locked || !directory.value || active.value || result.value || !confirmed.value) return;
  starting.value = true;
  error.value = "";
  store.deliveries.set(deliveryKey, {
    preview: locked, directory: directory.value, template: props.attemptId ? { ...captureTemplate.value } : undefined,
  });
  try {
    const next = props.attemptId
      ? await api.startDelivery(locked.job_id, directory.value, manual.value.map((entry) => entry.path))
      : await api.startDelivery(locked.job_id, directory.value);
    update(next);
  } catch (err) {
    store.deliveries.delete(deliveryKey);
    preview.value = undefined;
    fail(err);
  } finally {
    starting.value = false;
  }
}

async function cancel() {
  const job = result.value?.job_id;
  if (!job || !running.value || cancelling.value) return;
  cancelling.value = true;
  try {
    await api.cancelDelivery(job);
  } catch (err) {
    cancelling.value = false;
    fail(err);
  }
}

async function open() {
  if (!result.value?.path) return;
  try {
    await api.openLocalPath(result.value.path);
  } catch (err) {
    fail(err);
  }
}

onMounted(initialise);
onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(timer);
});
</script>

<template>
  <h2 class="wiz-h">预览交付包</h2>
  <fieldset v-if="attemptId" class="options template" :disabled="active">
    <legend class="field-label">甲方模板 · 完整原件与变更清单随包交付。补丁可能包含原始输入，请核对后选用。</legend>
    <label><input v-model="captureTemplate.include_input" type="checkbox" data-testid="capture-include-input" />附输入文件</label>
    <label><input v-model="captureTemplate.include_instruction" type="checkbox" data-testid="capture-include-instruction" />附正式需求</label>
    <label><input v-model="captureTemplate.include_output" :disabled="captureTemplate.require_output" type="checkbox" data-testid="capture-include-output" />附最终产物</label>
    <label><input v-model="captureTemplate.require_output" type="checkbox" data-testid="capture-require-output" />必须有产物</label>
    <label><input v-model="captureTemplate.include_patch" :disabled="captureTemplate.require_patch" type="checkbox" data-testid="capture-include-patch" />附 Git 补丁</label>
    <label><input v-model="captureTemplate.require_patch" type="checkbox" data-testid="capture-require-patch" />必须有 Git 补丁</label>
  </fieldset>
  <fieldset class="options" :disabled="active">
    <label class="name">
      <span class="field-label">包名</span>
      <input v-model="name" aria-label="包名" data-testid="delivery-name" class="input" :aria-invalid="invalid" />
    </label>
    <TlSegmented
      :model-value="format" :options="formats" aria-label="交付格式"
      @update:model-value="format = $event === 'zip' ? 'zip' : 'directory'"
    />
    <TlButton
      data-testid="delivery-preview" :disabled="invalid || active" :variant="preview && !result ? 'plain' : 'primary'"
      @click="generate"
    >{{ preview || error ? '重新预览' : '生成预览' }}</TlButton>
  </fieldset>
  <p v-if="!loading && invalid && !error" class="callout err" role="alert">
    请修改包名。请避开系统保留名、末尾的空格和句点，以及 \ / : * ? &quot; &lt; &gt; |。
  </p>
  <div v-if="error" class="callout err" role="alert">
    {{ error }}
    <TlButton v-if="running && result" size="sm" @click="progress(result.job_id)">刷新进度</TlButton>
    <TlButton v-else-if="!name" size="sm" @click="initialise">重试</TlButton>
  </div>
  <TlSkeleton v-if="loading && !preview" height="140px" />
  <template v-if="preview">
    <div class="manifest-head" data-testid="delivery-locked">
      <h3 class="sec-title">
        <TlIcon name="lock" />{{ preview.package_name }}{{ preview.format === 'zip' ? '.zip' : '/' }}
      </h3>
      <span class="wiz-hint">已锁定修订 {{ preview.revision }}，共 {{ preview.entries.length }} 项，{{ formatBytes(totalBytes) }}</span>
    </div>
    <div class="entries" data-testid="delivery-entries">
      <details v-for="entry in preview.entries" :key="entry.path">
        <summary>
          <span class="entry-path">{{ entry.path }}</span>
          <span v-if="attemptId">{{ entry.version_id ? '会话 ' + shortSha(entry.version_id) : '运行文件' }}</span>
          <span v-else>{{ entry.version_id ? '版本 ' + shortSha(entry.version_id) : '生成文本' }}</span>
          <span>{{ formatBytes(entry.size) }}</span>
          <TlBadge :tone="entry.manual ? 'orange' : 'green'">{{ entry.manual ? '人工核对' : '文本检查' }}</TlBadge>
        </summary>
        <div class="entry-info">
          <p v-if="entry.version_id">{{ attemptId ? '原生会话' : '材料版本' }} {{ entry.version_id }}</p>
          <p>大小 {{ entry.size }} 字节</p>
          <p>SHA-256 <span class="mono">{{ entry.sha256 }}</span></p>
          <pre v-if="entry.text !== null" class="code">{{ entry.text }}</pre>
          <p v-else-if="entry.manual">内容由你核对</p>
        </div>
      </details>
    </div>
    <p class="wiz-d">展开文件可查看完整版本、摘要和文本。复核范围 {{ shortSha(preview.scope_id) }}</p>
    <fieldset v-if="manual.length && !result" class="options template" :disabled="active">
      <legend class="field-label">逐项核对内容及交付范围（{{ checked.length }} / {{ manual.length }}）</legend>
      <label v-for="entry in manual" :key="entry.path">
        <input v-model="checked" type="checkbox" data-testid="capture-manual" :value="entry.path" />已核对 {{ entry.path }}
      </label>
    </fieldset>
    <div v-if="!result" class="destination">
      <TlButton icon="folder" :disabled="active" data-testid="delivery-dir" @click="pick">选择保存目录</TlButton>
      <span class="wiz-hint">{{ directory }}</span>
      <TlButton variant="primary" icon="export" :disabled="active || !directory || !confirmed" data-testid="delivery-start" @click="start">
        {{ starting ? '正在启动…' : '开始导出' }}
      </TlButton>
    </div>
    <div v-else-if="result.status === 'running'" class="destination" role="status" data-testid="delivery-progress">
      <span>正在导出 {{ result.done }} / {{ result.total }}</span>
      <progress :value="result.done" :max="result.total" aria-label="交付进度" />
      <TlButton :disabled="cancelling" data-testid="delivery-cancel" @click="cancel">{{ cancelling ? '正在取消…' : '取消导出' }}</TlButton>
    </div>
    <div v-else-if="result.status === 'succeeded'" class="callout ok" role="status">
      <span>导出成功　{{ result.path }}</span>
      <span v-if="result.error" role="alert">{{ result.error.message }}</span>
      <TlButton v-if="result.path" size="sm" data-testid="delivery-open" @click="open">打开交付包</TlButton>
    </div>
    <p v-else-if="result.status === 'cancelled'" class="callout" role="status">已取消导出，可重新预览后再试。</p>
    <p v-else class="callout err" role="alert">导出失败　{{ result.error?.message }}，请重新预览后再试。</p>
  </template>
</template>

<style scoped>
.options, .name, .destination, .manifest-head { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
.options { margin: 16px 0 0; border: 0; padding: 0; min-width: 0; }
.template { font-size: 13px; }
.template legend { margin-bottom: 8px; }
.template label { min-width: 0; }
.template input { accent-color: var(--accent); margin-right: 6px; vertical-align: middle; }
.name { flex: 1; }
.name .input { flex: 1; min-width: 140px; }
.manifest-head { margin: 22px 0 8px; justify-content: space-between; }
.entries { border-bottom: 1px solid var(--line); }
.entries details { border-top: 1px solid var(--line); }
.entries summary { display: grid; grid-template-columns: auto minmax(0, 1fr) 154px 74px 84px; align-items: center; gap: 10px; padding: 11px 6px; font-size: 12px; color: var(--ink-2); cursor: pointer; }
.entries summary::before { content: ''; width: 7px; height: 7px; border: solid currentColor; border-width: 0 1.5px 1.5px 0; transform: rotate(-45deg); }
.entries details[open] summary::before { transform: rotate(45deg); }
.entries summary:hover { background: var(--bg-hover); }
.entry-path { color: var(--ink); font-size: 13px; font-weight: 600; }
.entry-info { margin: 0 0 14px 22px; line-height: 1.8; color: var(--ink-2); font-size: 12px; }
.entry-info pre { white-space: pre-wrap; margin-top: 6px; max-height: 320px; }
.callout { align-items: center; justify-content: space-between; }
.destination { margin-top: 18px; }
.destination .wiz-hint, progress { flex: 1; min-width: 0; }
progress { accent-color: var(--accent); }
@media (max-width: 760px) {
  .entries summary { grid-template-columns: auto minmax(0, 1fr) 64px 84px; }
  .entries summary span:nth-child(2) { display: none; }
}
</style>
