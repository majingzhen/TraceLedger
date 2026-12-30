<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import * as api from "../../api";
import { toApiError, type DeliveryFormat, type ExecutionModel, type HarborProbe, type HarborRun, type HarborTask } from "../../api/types";
import { formatDateTime, formatElapsed, shortSha } from "../../utils/format";
import TlBadge from "../ui/TlBadge.vue";
import TlButton from "../ui/TlButton.vue";
import TlSegmented from "../ui/TlSegmented.vue";
import ExecutionModelPicker from "./ExecutionModelPicker.vue";

const props = defineProps<{ draft: HarborTask; disabled: boolean }>();
const formats = [{ value: "directory", label: "文件夹" }, { value: "zip", label: "ZIP" }];
const stages = { lint: "静态检查", oracle: "Oracle 参考解法", nop: "NOP 空操作", wrong: "金额互换", evaluation: "模型试跑" };
const outcomes = { running: "执行中", passed: "验证通过", failed: "验证失败", cancelled: "已取消", stale: "需重新验证" };
const trials: Record<string, string> = { oracle: "Oracle", nop: "NOP", "wrong-amount": "金额互换" };
const history = shallowRef<HarborRun[]>([]);
const probe = shallowRef<HarborProbe>();
const model = shallowRef<ExecutionModel | null>(null);
const format = ref<DeliveryFormat>("directory");
const exported = ref("");
const error = ref("");
const probeError = ref("");
const historyError = ref("");
const probing = ref(false);
const loading = ref(false);
const busy = ref(false);
const cancelling = ref("");
const active = computed(() => history.value.find((run) => run.status === "running"));
const latest = computed(() => history.value.find((run) => !run.evaluation));
const blocked = computed(() => props.disabled || busy.value || !!active.value || !!props.draft.stale_reason);
const canCheck = computed(() => !blocked.value && !probing.value && !loading.value && !historyError.value && probe.value?.available);
const state = computed(() => {
  if (historyError.value || !latest.value) return "未验证";
  const last = latest.value;
  if (last.status === "running") return "验证中";
  if (props.draft.stale_reason || last.digest !== props.draft.digest) return "需重新验证";
  if (last.status === "passed" && !probe.value?.available) return "未验证";
  return status(last);
});
const canEvaluate = computed(() => canCheck.value && state.value === "验证通过" && !!model.value);
let timer: ReturnType<typeof setTimeout> | undefined;
let disposed = false;
let sequence = 0;

function status(run: HarborRun) {
  if (run.status === "passed" && (run.digest !== props.draft.digest || props.draft.stale_reason
    || (probe.value?.available && (run.image !== probe.value.image || run.version !== probe.value.version)))) {
    return outcomes.stale;
  }
  if (!run.evaluation) return outcomes[run.status];
  if (run.status === "passed") return "试跑完成";
  if (run.status === "failed") return "试跑失败";
  return outcomes[run.status];
}

function update(records: HarborRun[]) {
  if (disposed) return;
  clearTimeout(timer);
  history.value = records;
  historyError.value = "";
  if (active.value) timer = setTimeout(() => void poll(), 750);
  if (active.value?.job_id !== cancelling.value) cancelling.value = "";
}

async function poll() {
  clearTimeout(timer);
  const token = ++sequence;
  loading.value = true;
  try {
    const records = await api.getHarborResult(props.draft.task_id);
    if (token === sequence) update(records);
  } catch (raw) {
    if (token === sequence) historyError.value = toApiError(raw).message;
  } finally {
    if (token === sequence) loading.value = false;
  }
}

async function refresh() {
  if (probing.value || busy.value) return;
  probing.value = true;
  probeError.value = "";
  probe.value = undefined;
  void poll();
  try {
    probe.value = await api.probeHarbor();
  } catch (raw) {
    probeError.value = toApiError(raw).message;
  } finally {
    probing.value = false;
  }
}

async function run(action: "check" | "evaluate" | "cancel") {
  if (busy.value) return;
  const { task_id, digest } = props.draft;
  const image = probe.value?.image;
  const job = active.value;
  if (action === "cancel" ? !job || cancelling.value : !canCheck.value || !image) return;
  if (action === "evaluate" && !canEvaluate.value) return;
  busy.value = true;
  error.value = "";
  clearTimeout(timer);
  sequence++;
  loading.value = false;
  try {
    let next: HarborRun;
    if (action === "cancel" && job) {
      cancelling.value = job.job_id;
      next = await api.cancelHarborCheck(task_id, job.job_id);
    } else if (action === "evaluate" && model.value && image) {
      next = await api.startHarborEvaluation({ ...model.value, task_id, digest, image, agent_id: "terminus-2" });
    } else if (action === "check" && image) {
      next = await api.startHarborCheck(task_id, digest, image);
    } else return;
    update([next, ...history.value.filter((item) => item.job_id !== next.job_id)]);
  } catch (raw) {
    cancelling.value = "";
    error.value = toApiError(raw).message;
    if (!disposed) await poll();
  } finally {
    busy.value = false;
  }
}

async function exportDraft() {
  if (blocked.value) return;
  const { task_id, digest } = props.draft;
  busy.value = true;
  exported.value = "";
  error.value = "";
  try {
    const directory = await api.pickDirectory();
    if (!directory || disposed || digest !== props.draft.digest) return;
    const path = await api.exportHarborTask(task_id, digest, directory, format.value);
    if (digest === props.draft.digest) exported.value = path;
  } catch (raw) {
    error.value = toApiError(raw).message;
  } finally {
    busy.value = false;
  }
}

async function open(path: string) {
  error.value = "";
  try {
    await api.openLocalPath(path);
  } catch (raw) {
    error.value = toApiError(raw).message;
  }
}

watch(() => props.draft, () => {
  exported.value = "";
  if (!busy.value) void poll();
});
watch(format, () => { exported.value = ""; });
onMounted(refresh);
onBeforeUnmount(() => {
  disposed = true;
  clearTimeout(timer);
});
</script>

<template>
  <section class="validation" aria-label="Harbor 验证和评测">
    <div class="sec-head">
      <h3 class="sec-title">本机验证 <TlBadge :tone="state === '验证通过' ? 'green' : 'orange'" data-testid="harbor-state">{{ state }}</TlBadge></h3>
      <TlButton size="sm" icon="refresh" data-testid="harbor-refresh" :disabled="probing || busy" @click="refresh">重新检测</TlButton>
    </div>
    <p v-if="probing" class="wiz-d" role="status">正在检查 Harbor 0.32.0 与 Docker Linux 容器…</p>
    <p v-if="probe" class="wiz-d">Harbor {{ probe.version || '待安装' }} · Docker {{ probe.docker || '待启动' }}</p>
    <p v-if="probe?.image" class="wiz-d mono">镜像 {{ probe.image }}</p>
    <p v-if="probe?.reason || probeError" class="callout" role="alert">{{ probe?.reason || probeError }}。可先导出未验证草稿。</p>
    <p v-if="historyError" class="callout err" role="alert">{{ historyError }}</p>
    <p class="wiz-d">镜像构建需下载依赖。工作和独立评分容器各用 1 CPU、1024 MB，运行时断网。运行器用 2 CPU、2 GB，仅连接本机 Docker 和获准的评测服务。</p>
    <p class="wiz-d">先做静态检查，再运行 Oracle、NOP 和金额互换样例，预期依次得 1、0、0 分。验证全程无需模型凭据。</p>
    <div v-if="active || busy" class="callout info" role="status">
      <template v-if="active">
        <span>{{ stages[active.stage] }} · 可切换任务。关闭应用前请等待完成或取消运行。</span>
        <TlButton size="sm" data-testid="harbor-cancel" :disabled="busy || !!cancelling" @click="run('cancel')">
          {{ cancelling ? '正在取消…' : '取消运行' }}
        </TlButton>
      </template>
      <span v-else>正在处理…</span>
    </div>
    <div class="wiz-btns">
      <TlButton variant="primary" data-testid="harbor-check" :disabled="!canCheck" @click="run('check')">执行验证</TlButton>
    </div>
    <details :open="state === '验证通过'">
      <summary>指定模型试跑 · terminus-2</summary>
      <p class="wiz-d">当前任务验证通过后可试跑 1 次，最多 12 轮。模型可读取任务说明、只读订单和执行过程，评分依据在独立容器中注入。</p>
      <fieldset :disabled="busy || !!active">
        <ExecutionModelPicker v-model="model" purpose="evaluate" />
        <div class="wiz-btns">
          <TlButton variant="tint" data-testid="harbor-evaluate" :disabled="!canEvaluate" @click="run('evaluate')">用所选模型试跑</TlButton>
        </div>
      </fieldset>
    </details>
    <p v-if="error" class="callout err" role="alert">{{ error }}</p>
    <div v-if="history.length" data-testid="harbor-history" class="history">
      <h3 class="sec-title">运行记录 · {{ history.length }}</h3>
      <details v-for="(item, index) in history" :key="item.job_id" :open="index === 0">
        <summary>{{ formatDateTime(item.started_at) }}　{{ status(item) }} · {{ item.model || stages[item.stage] }} · {{ formatElapsed(item.duration_ms) }}</summary>
        <p v-if="item.error" class="callout err" role="alert">{{ stages[item.stage] }} · {{ item.error.message }}</p>
        <p v-if="item.destination" class="wiz-d">服务　{{ item.destination }}</p>
        <div v-for="trial in item.trials" :key="trial.trial_name" class="trial">
          <b>{{ trials[trial.agent] || trial.agent }}　得分 {{ trial.reward }}</b> · {{ formatElapsed(trial.duration_ms) }} · {{ trial.trial_name }}
          <span v-if="trial.input_tokens !== null || trial.output_tokens !== null">　Token 输入 {{ trial.input_tokens ?? '—' }} / 输出 {{ trial.output_tokens ?? '—' }}</span>
        </div>
        <p class="wiz-d" :title="item.digest + ' · ' + item.image">任务 {{ shortSha(item.digest) }} · Harbor {{ item.version }} · 镜像 {{ shortSha(item.image) }}</p>
        <div class="trial-path"><span class="wiz-hint">{{ item.directory }}</span><TlButton size="sm" @click="open(item.directory)">打开试验目录</TlButton></div>
      </details>
    </div>
    <div v-if="!draft.stale_reason" class="wiz-foot">
      <fieldset :disabled="blocked">
        <TlSegmented :model-value="format" :options="formats" aria-label="Harbor 导出格式" @update:model-value="format = $event === 'zip' ? 'zip' : 'directory'" />
      </fieldset>
      <TlButton variant="primary" icon="export" data-testid="harbor-export" :disabled="blocked" @click="exportDraft">
        {{ state === '验证通过' ? '导出 Harbor 任务' : '导出未验证草稿' }}
      </TlButton>
    </div>
    <div v-if="exported" class="callout ok" role="status">
      <span>导出成功　{{ exported }}</span><TlButton data-testid="harbor-open" size="sm" @click="open(exported)">打开交付包</TlButton>
    </div>
  </section>
</template>

<style scoped>
.validation, .history, details { border-top: 1px solid var(--line); margin-top: 16px; padding-top: 15px; }
summary { cursor: pointer; color: var(--accent); font-weight: 600; }
fieldset { min-width: 0; padding: 0; border: 0; margin: 0; }
.history { max-height: 380px; overflow: auto; }
.history details { margin-top: 10px; padding-top: 10px; }
.history summary { font-size: 13px; color: var(--ink); }
.trial { font-size: 12px; margin-top: 8px; }
.trial-path, .callout { display: flex; align-items: center; gap: 10px; justify-content: space-between; flex-wrap: wrap; }
.trial-path { margin-top: 6px; }
.wiz-hint { flex: 1; min-width: 0; }
</style>
