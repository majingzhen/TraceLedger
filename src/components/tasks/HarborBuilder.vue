<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import * as api from "../../api";
import { toApiError, type HarborTask, type Task } from "../../api/types";
import { useTasksStore, validFileName } from "../../stores/tasks";
import { formatBytes, shortSha } from "../../utils/format";
import TlButton from "../ui/TlButton.vue";
import TlModal from "../ui/TlModal.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import MaterialFiles from "./MaterialFiles.vue";
import ModelReview from "./ModelReview.vue";
import AiDraftReview from "./AiDraftReview.vue";
import ReviewMaterials from "./ReviewMaterials.vue";
import HarborValidation from "./HarborValidation.vue";

const props = defineProps<{ task: Task }>();
const store = useTasksStore();
const draft = shallowRef<HarborTask | null>(null);
const current = computed(() => draft.value?.stale_reason ? null : draft.value);
const version = ref("");
const output = ref("汇总.xlsx");
const requirement = ref("");
const confirmed = ref(false);
const instruction = ref("");
const path = ref("instruction.md");
const content = ref("");
const selected = computed(() => current.value?.files.find((file) => file.path === path.value));
const edited = computed(() => !!selected.value?.editable && content.value !== selected.value.content);
const confirming = ref(false);
const loading = ref(false);
const saving = ref(false);
const error = ref("");
const loadError = ref("");
const inputs = computed(() => props.task.uses.filter((use) => use.role === "input"
  && /\.xlsx$/i.test(store.versions.get(use.version_id)?.file_name ?? "")));
const source = computed(() => store.versions.get(version.value));
const invalid = computed(() => !/^[\p{L}\p{N}_-]+\.xlsx$/u.test(output.value) || output.value === "订单.xlsx"
  || !validFileName(output.value) || new TextEncoder().encode(output.value).length > 95);
const blocked = computed(() => loading.value || saving.value || store.busy || store.conflict || store.saving);
const canBuild = computed(() => !blocked.value && !loadError.value && !store.dirty && !edited.value
  && confirmed.value && inputs.value.some((item) => item.version_id === version.value) && !invalid.value);
const changed = computed(() => !!current.value && (output.value !== current.value.output_name
  || version.value !== current.value.version_id || requirement.value !== current.value.requirement));
let disposed = false;
let loadId = 0;
let initialized = false;

function review(checked: boolean, text = "") {
  confirmed.value = checked;
  instruction.value = text;
}

function restoreText() {
  content.value = selected.value?.content ?? "";
}

async function load() {
  const token = ++loadId;
  loading.value = true;
  loadError.value = "";
  error.value = "";
  try {
    const saved = await api.getHarborTask(props.task.task_id);
    if (disposed || token !== loadId) return;
    draft.value = saved;
    if (!initialized) {
      const form = store.harborForms.get(props.task.task_id);
      const values = form && form.previous_digest === (saved?.digest ?? null) ? form : saved;
      if (values) {
        version.value = values.version_id;
        output.value = values.output_name;
        requirement.value = values.requirement;
      }
      initialized = true;
    }
    const requested = version.value || saved?.version_id;
    const existing = inputs.value.find((item) => item.version_id === requested);
    version.value = existing?.version_id ?? inputs.value[0]?.version_id ?? "";
    restoreText();
  } catch (raw) {
    if (token === loadId) loadError.value = toApiError(raw).message;
  } finally {
    if (token === loadId) loading.value = false;
  }
}

function fail(raw: unknown) {
  if (disposed) return;
  const issue = toApiError(raw);
  if (issue.code === "TASK_CONFLICT") store.error = issue;
  else error.value = issue.message;
}

async function build() {
  if (!canBuild.value) return;
  if (draft.value && !confirming.value) {
    confirming.value = true;
    return;
  }
  confirming.value = false;
  saving.value = true;
  error.value = "";
  try {
    draft.value = await api.buildHarborTask({
      task_id: props.task.task_id, revision: props.task.revision, version_id: version.value,
      output_name: output.value, requirement: requirement.value, weight: 100,
      previous_digest: draft.value?.digest ?? null,
    });
    path.value = "instruction.md";
    requirement.value = draft.value.requirement;
    store.harborForms.delete(props.task.task_id);
    restoreText();
  } catch (raw) {
    fail(raw);
  } finally {
    saving.value = false;
  }
}

async function saveFile() {
  if (!edited.value) return true;
  if (loading.value || saving.value || !current.value || !selected.value?.editable) return false;
  saving.value = true;
  error.value = "";
  try {
    const { task_id, digest } = current.value;
    draft.value = await api.saveHarborFile(task_id, digest, path.value, content.value);
    restoreText();
    return true;
  } catch (raw) {
    fail(raw);
    return false;
  } finally {
    saving.value = false;
  }
}

watch(() => props.task, load, { immediate: true });
watch(path, restoreText);
watch(edited, (dirty) => { store.pendingFile = dirty ? saveFile : null; }, { flush: "sync" });
onBeforeUnmount(() => {
  disposed = true;
  if (initialized && (!current.value || changed.value)) {
    store.harborForms.set(props.task.task_id, {
      version_id: version.value, output_name: output.value, requirement: requirement.value,
      previous_digest: draft.value?.digest ?? null,
    });
  } else if (initialized) store.harborForms.delete(props.task.task_id);
  if (store.pendingFile === saveFile) store.pendingFile = null;
});
</script>

<template>
  <div class="sec-head">
    <h2 class="wiz-h">销售汇总 · Harbor</h2>
    <span class="wiz-hint">二元评分 · 权重 100%</span>
  </div>
  <p class="wiz-d">逐个客户核对金额、精度和总额。每位客户一行，金额精确到分，顺序不限。全部正确得 1 分，否则得 0 分。</p>
  <div v-if="loadError" class="callout err" role="alert">
    {{ loadError }} <TlButton size="sm" @click="load">重新读取</TlButton>
  </div>
  <p v-if="draft?.stale_reason" class="callout" role="alert">{{ draft.stale_reason }}</p>
  <details class="setup" :open="!current || changed">
    <summary>初始材料与验收要求</summary>
    <fieldset :disabled="saving || edited || store.busy">
      <MaterialFiles role="input" />
      <p class="wiz-d">选一份单工作表的 XLSX，表头依次为「客户」「金额」，至少两位客户。请先将公式转为数值。</p>
      <div class="wiz-btns">
        <ModelReview purpose="compose" :disabled="blocked || edited" />
        <span v-if="task.trace_links.length" class="wiz-hint">可选取已关联的 {{ task.trace_links.length }} 个历史步骤拟写任务说明</span>
      </div>
      <AiDraftReview v-for="(item, index) in task.ai_drafts" :key="index" :draft="item" :index="index" />
      <details v-if="task.uses.length" class="review" :open="!confirmed">
        <summary>{{ confirmed ? '材料已复核' : '复核材料和业务要求' }}</summary>
        <ReviewMaterials harbor @checked="review" />
      </details>
      <div class="fields">
        <label class="field">
          <span class="field-label">交给模型的初始输入</span>
          <select v-model="version" class="input" data-testid="harbor-input">
            <option disabled value="">请选择订单 XLSX</option>
            <option v-for="item in inputs" :key="item.version_id" :value="item.version_id">{{ item.file_name }} · {{ shortSha(item.version_id) }}</option>
          </select>
        </label>
        <label class="field">
          <span class="field-label">结果文件名</span>
          <input v-model="output" class="input" :class="{ invalid }" :aria-invalid="invalid" data-testid="harbor-output" />
          <span v-if="invalid" class="field-err">请填写新的 .xlsx 名称，只用中英文、数字、短横线或下划线。</span>
        </label>
      </div>
      <p v-if="source" class="wiz-d">来源　{{ source.source_path }} · {{ shortSha(source.sha256) }}，放入 /work/input/订单.xlsx</p>
      <label class="field">
        <span class="field-label">补充要求 · 选填，生成后保存</span>
        <textarea v-model="requirement" class="textarea" data-testid="harbor-requirement" rows="3" placeholder="只写交给执行模型的要求，省去参考解法和答案" />
      </label>
      <div class="wiz-foot">
        <TlButton v-if="instruction" size="sm" variant="tint" data-testid="harbor-import-requirement" @click="requirement = instruction">带入已复核的任务说明</TlButton>
        <span v-else-if="!confirmed" class="wiz-hint">添加并复核初始材料后可生成任务</span>
        <TlButton :disabled="!canBuild" :variant="current ? 'plain' : 'primary'" data-testid="harbor-build" @click="build">
          {{ draft ? '重新生成任务' : '生成 Harbor 任务' }}
        </TlButton>
      </div>
    </fieldset>
  </details>
  <TlModal :open="confirming" title="重新生成 Harbor 任务？" @close="confirming = false">
    将按当前输入、结果文件名与补充要求重建目录，已编辑的任务文件将恢复为模板。文件变化后需重新验证。
    <template #footer>
      <TlButton @click="confirming = false">返回</TlButton>
      <TlButton variant="primary" :disabled="!canBuild" data-testid="harbor-rebuild" @click="build">确认重新生成</TlButton>
    </template>
  </TlModal>
  <TlSkeleton v-if="loading && !draft" height="110px" />
  <p v-if="changed" class="callout">生成条件有变动，请重新生成后再验证或导出。下方显示上次保存的版本。</p>
  <section v-if="current && !loadError" class="files" aria-label="任务文件">
    <h3 class="sec-title">任务目录 · {{ current.files.length }} 项</h3>
    <p class="wiz-d">{{ current.directory }}</p>
    <p class="wiz-d mono">摘要 {{ current.digest }}</p>
    <label class="field">
      <span class="field-label">查看文件</span>
      <select v-model="path" class="input" data-testid="harbor-files" :disabled="blocked || edited">
        <option v-for="item in current.files" :key="item.path" :value="item.path">
          {{ item.path }} · {{ item.editable ? '可编辑' : '只读' }}
        </option>
      </select>
    </label>
    <template v-if="selected">
      <p class="wiz-d">{{ formatBytes(selected.size) }}　SHA-256 <span class="mono">{{ selected.sha256 }}</span></p>
      <textarea v-if="selected.content !== null" v-model="content" :aria-label="path" class="textarea" rows="8" spellcheck="false"
        :readonly="!selected.editable" :disabled="blocked || !!changed" data-testid="harbor-content" />
      <p v-else class="wiz-d">此处使用已复核的订单文件，内容可在材料复核中查看。</p>
      <div v-if="selected.editable" class="wiz-btns">
        <TlButton size="sm" variant="tint" data-testid="harbor-save" :disabled="!edited || blocked || !content.trim()" @click="store.save">保存文件</TlButton>
        <TlButton v-if="edited" size="sm" :disabled="blocked" @click="restoreText(); error = ''">放弃编辑</TlButton>
        <span v-if="edited" class="wiz-hint">请先保存当前文件或放弃编辑，再切换文件。</span>
      </div>
    </template>
  </section>
  <div v-if="error" class="callout err" role="alert">
    {{ error }} <TlButton v-if="!edited" size="sm" :disabled="blocked" @click="load">重新读取</TlButton>
  </div>
  <HarborValidation v-if="draft" :draft="draft" :disabled="blocked || edited || changed || !confirmed || !!loadError || store.dirty" />
</template>

<style scoped>
.sec-head { flex-wrap: wrap; }
.setup, .files { padding-top: 16px; margin-top: 16px; border-top: 1px solid var(--line); }
summary { cursor: pointer; font-weight: 600; color: var(--accent); }
summary + * { margin-top: 12px; }
fieldset { min-width: 0; margin-inline: 0; border: 0; padding: 0; }
.review { margin-top: 16px; }
.fields { display: grid; grid-template-columns: repeat(auto-fit, minmax(230px, 1fr)); gap: 12px; margin-top: 16px; }
.fields .field { margin: 0; min-width: 0; }
option { background: var(--bg-card); }
.field .textarea { font: inherit; }
.files .textarea { margin-top: 10px; }
.wiz-foot { justify-content: end; }
.wiz-foot .wiz-hint { margin-right: auto; }
</style>
