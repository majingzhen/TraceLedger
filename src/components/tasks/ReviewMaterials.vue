<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import * as api from "../../api";
import { toApiError, type MaterialReview, type ReviewAction, type ReviewAttachment, type Task } from "../../api/types";
import { ROLE_NAMES, useTasksStore } from "../../stores/tasks";
import { dirOf, shortSha } from "../../utils/format";
import TlButton from "../ui/TlButton.vue";
import TlBadge from "../ui/TlBadge.vue";
import TlIcon from "../ui/TlIcon.vue";
import TlSkeleton from "../ui/TlSkeleton.vue";
import ModelReview from "./ModelReview.vue";

const props = defineProps<{ harbor?: boolean }>();
const emit = defineEmits<{ checked: [confirmed: boolean, instruction?: string] }>();
const store = useTasksStore();
const review = shallowRef<MaterialReview>();
const loading = ref(false);
const chosen = ref<string[]>([]);
const checked = ref<string[]>([]);
const business = ref(false);
const copies = ref<Record<string, string>>({});
const opening = ref(false);
const documentId = ref("");
const before = ref("");
const selected = ref("");
const replacement = ref("");
const replaceAll = ref(false);
const batchText = ref("");
const disabled = computed(() => loading.value || store.busy || store.saving || opening.value || store.conflict);
const doc = computed(() => review.value?.documents.find((entry) => entry.id === documentId.value));
const suggestions = computed(() => review.value?.documents.flatMap((entry) =>
  entry.suggestions.map((hit) => ({ ...hit, documentId: entry.id, label: entry.label })),
) ?? []);
const manualIds = computed(() => review.value?.attachments.filter((file) => file.manual).map((file) => file.version_id) ?? []);
const canConfirm = computed(() => business.value && manualIds.value.every((id) => checked.value.includes(id))
  && !suggestions.value.length && !review.value?.attachments.some((file) => file.problem));

function clearSelection() {
  selected.value = "";
  before.value = "";
  replacement.value = "";
  replaceAll.value = false;
}

async function refresh(task: Task | null) {
  if (!task || (!props.harbor && task.step !== 4)) return;
  emit("checked", false);
  loading.value = true;
  store.error = null;
  try {
    const report = await api.reviewMaterials(task);
    if (store.task !== task) return;
    review.value = report;
    chosen.value = [];
    batchText.value = "";
    clearSelection();
    if (!report.documents.some((entry) => entry.id === documentId.value)) {
      documentId.value = suggestions.value[0]?.documentId ?? report.documents[0]?.id ?? "";
    }
    checked.value = report.confirmed ? [...manualIds.value] : [];
    business.value = report.confirmed;
    const instruction = report.documents.find((item) => item.id === "instruction")?.text;
    emit("checked", report.confirmed, report.confirmed ? instruction : undefined);
  } catch (err) {
    if (store.task !== task) return;
    review.value = undefined;
    store.error = toApiError(err);
  } finally {
    if (store.task === task) loading.value = false;
  }
}

// 文件更换和每次替换、撤销、复核都会返回新的任务修订。按新修订重读范围和建议。
watch(() => store.task, refresh, { immediate: true });
watch(documentId, clearSelection);

function apply(action: ReviewAction) {
  const scope = review.value?.scope_id;
  if (!scope || disabled.value) return;
  return store.change((task) => api.applyReview(task, scope, action));
}

function selectAll(event: Event) {
  const all = (event.target as HTMLInputElement).checked;
  chosen.value = all ? suggestions.value.map((hit) => hit.id) : [];
}

function captureSelection(event: Event) {
  const area = event.target as HTMLTextAreaElement;
  before.value = area.value.slice(0, area.selectionStart);
  selected.value = area.value.slice(area.selectionStart, area.selectionEnd);
}

function manual() {
  if (!selected.value || !doc.value) return;
  return apply({
    kind: "manual", document_id: doc.value.id, before: before.value, selected: selected.value,
    replacement: replacement.value, all: replaceAll.value,
  });
}

function roles(id: string) {
  return store.draft.uses.filter((use) => use.version_id === id);
}

function canOpen(file: ReviewAttachment) {
  return !file.problem && /\.(xlsx|docx|pptx|pdf|png|jpe?g|gif|webp|bmp|tiff?|csv|txt|md|markdown)$/i.test(file.file_name);
}

async function openCopy(file: ReviewAttachment, locate = false) {
  const task = store.task;
  if (disabled.value || !task || !canOpen(file)) return;
  const id = file.version_id;
  opening.value = true;
  store.error = null;
  try {
    const path = copies.value[id] || await api.createWorkCopy(task, id);
    copies.value[id] = path;
    await api.openLocalPath(locate ? dirOf(path) : path);
  } catch (err) {
    if (store.task === task) store.error = toApiError(err);
  } finally {
    opening.value = false;
  }
}
</script>

<template>
  <div class="sec-head">
    <div>
      <h2 class="wiz-h">处理敏感信息</h2>
      <p v-if="review" class="wiz-d" :title="review.rules_version">本机规则 {{ shortSha(review.rules_version) }}　检查范围 {{ shortSha(review.scope_id) }}</p>
    </div>
    <div class="wiz-actions">
      <ModelReview purpose="redact" :disabled="disabled || !review" />
      <TlButton size="sm" data-testid="review-undo" :disabled="disabled || !review?.can_undo" @click="apply({ kind: 'undo' })">撤销上次替换</TlButton>
      <TlButton size="sm" icon="refresh" data-testid="review-refresh" :disabled="disabled" @click="refresh(store.task)">重新检查</TlButton>
    </div>
  </div>
  <TlSkeleton v-if="loading && !review" height="150px" />
  <fieldset v-if="review" class="review" :disabled="disabled" :aria-busy="loading">
    <p v-if="review.missing_input" class="callout">{{ harbor ? '请先在上方添加订单 XLSX。' : '输入文件待补充，请在「选材料」中添加原始文件。' }}</p>
    <div v-if="suggestions.length" class="suggestions">
      <div class="tools">
        <label>
          <input
            type="checkbox" data-testid="review-all" :checked="chosen.length === suggestions.length"
            :indeterminate="chosen.length > 0 && chosen.length < suggestions.length" @change="selectAll"
          />全选 {{ suggestions.length }} 处建议
        </label>
        <input v-model="batchText" class="input" aria-label="批量替换为" placeholder="留空使用各项建议" />
        <TlButton variant="tint" size="sm" data-testid="review-replace" :disabled="!chosen.length"
          @click="apply({ kind: 'replace', fragment_ids: [...chosen], replacement: batchText || null })"
        >替换选中项（{{ chosen.length }}）</TlButton>
      </div>
      <div class="suggestion-list">
        <div v-for="hit in suggestions" :key="hit.id" data-testid="review-suggestion" class="suggestion">
          <label>
            <input v-model="chosen" type="checkbox" :value="hit.id" />
            <span>{{ hit.label }}　第 {{ hit.line }} 行<br /><small>{{ hit.rule_id }}</small></span>
          </label>
          <span>{{ hit.original }}</span>
          <TlIcon name="arrow-r" />
          <b>{{ hit.replacement || '删除' }}</b>
          <TlButton variant="ghost" size="sm" @click="documentId = hit.documentId">对照</TlButton>
        </div>
      </div>
    </div>
    <p v-else class="wiz-d">当前文本和文件名没有待处理的规则建议。</p>
    <section v-if="doc" class="review-part">
      <div class="tools">
        <h3 class="sec-title">文字对照</h3>
        <select v-model="documentId" class="input" aria-label="选择对照材料" data-testid="review-document">
          <option v-for="entry in review.documents" :key="entry.id" :value="entry.id">{{ entry.label }}</option>
        </select>
      </div>
      <div class="compare">
        <label class="field-label">原文
          <textarea class="textarea" rows="3" readonly :value="doc.original" data-testid="review-original" />
        </label>
        <label class="field-label">当前文本 · 框选文字后可手动替换
          <textarea
            class="textarea" rows="3" readonly :value="doc.text" data-testid="review-current"
            @select="captureSelection" @mouseup="captureSelection" @keyup="captureSelection"
          />
        </label>
      </div>
      <div v-if="selected" class="tools">
        <span class="selection" :title="selected">{{ selected }}</span>
        <input v-model="replacement" class="input" aria-label="手工替换为" data-testid="review-manual-text" placeholder="输入替换文本" />
        <label><input v-model="replaceAll" type="checkbox" data-testid="review-manual-all" />替换任务内全部同名内容</label>
        <TlButton size="sm" variant="tint" :disabled="!replacement || selected === replacement" data-testid="review-manual" @click="manual">手工替换</TlButton>
      </div>
    </section>
    <section v-if="review.attachments.length" class="review-part">
      <h3 class="sec-title">核对文件版本</h3>
      <p v-if="manualIds.length" class="wiz-d">逐份检查隐藏页、批注、作者、嵌入对象、公式、外链和图片，核实遮盖后无法恢复原文。编辑并保存工作副本后，换入处理后的文件。</p>
      <div v-for="file in review.attachments" :key="file.version_id" data-testid="review-attachment" class="attachment">
        <div class="tools">
          <b>{{ file.file_name }}</b>
          <span>{{ roles(file.version_id).map((use) => ROLE_NAMES[use.role]).join('、') }}</span>
          <TlBadge :tone="file.problem ? 'red' : file.manual ? 'orange' : 'blue'">
            {{ file.problem ? '待处理' : file.manual ? '内容由你核对' : '已检查文本' }}
          </TlBadge>
          <label v-if="file.manual">
            <input v-model="checked" type="checkbox" data-testid="review-manual-check" :value="file.version_id" :disabled="review.confirmed" />
            已核对这个版本
          </label>
        </div>
        <p class="wiz-d">版本 {{ shortSha(file.version_id) }}　SHA-256 <span class="mono">{{ file.sha256 }}</span></p>
        <p v-if="file.problem" class="callout err">{{ file.problem }}</p>
        <p v-if="copies[file.version_id]" class="wiz-d">工作副本 {{ copies[file.version_id] }}</p>
        <div class="tools">
          <template v-if="canOpen(file)">
            <TlButton size="sm" icon="copy" data-testid="review-copy" @click="openCopy(file)">
              {{ copies[file.version_id] ? '打开副本' : '创建并打开副本' }}
            </TlButton>
            <TlButton v-if="copies[file.version_id]" size="sm" data-testid="review-locate" @click="openCopy(file, true)">定位副本</TlButton>
          </template>
          <TlButton size="sm" variant="tint" data-testid="review-import" @click="store.pick(roles(file.version_id)[0].role, file.version_id)">换入处理后的文件</TlButton>
          <TlButton size="sm" variant="ghost" data-testid="review-exclude" @click="store.remove(file.version_id)">从材料中移除</TlButton>
        </div>
      </div>
    </section>
    <div class="review-part confirmation">
      <label>
        <input v-model="business" type="checkbox" data-testid="review-business" :disabled="review.confirmed" />
        {{ harbor ? '已核对初始输入和业务要求' : '已核对业务内容、计算结果和答案引用' }}
      </label>
      <TlBadge v-if="review.confirmed" tone="green">当前范围已复核</TlBadge>
      <TlButton v-else variant="tint" :disabled="!canConfirm" data-testid="review-confirm"
        @click="apply({ kind: 'confirm', version_ids: [...manualIds], business_checked: business })"
      >确认复核</TlButton>
    </div>
  </fieldset>
</template>

<style scoped>
.review { min-width: 0; border: 0; margin: 0; padding: 0; overflow-wrap: anywhere; }
.sec-head { flex-wrap: wrap; }
.review input[type=checkbox] { accent-color: var(--accent); margin: 0 6px 0 0; width: 15px; height: 15px; flex: none; }
.review-part { padding-top: 16px; margin-top: 16px; border-top: 1px solid var(--line); }
.tools, .confirmation { display: flex; align-items: center; gap: 8px 14px; flex-wrap: wrap; }
.tools { margin-top: 8px; }
.tools label, .confirmation label, .suggestion label { display: inline-flex; align-items: center; cursor: pointer; }
.tools .input { flex: 1; min-width: 140px; padding-block: 6px; }
.tools select { max-width: 100%; }
.tools option { background: var(--bg-card); }
.suggestion-list { max-height: 220px; margin-top: 8px; overflow-y: auto; }
.suggestion { display: grid; grid-template-columns: 1.3fr 1fr auto 1fr auto; align-items: center; gap: 12px; padding: 8px 4px; border-top: 1px solid var(--line); }
.suggestion small { color: var(--ink-2); }
.suggestion b { color: var(--green-ink); }
.compare { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; margin-top: 10px; }
.compare textarea { display: block; font-family: inherit; margin-top: 5px; }
.selection { max-width: 180px; white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
.attachment { padding: 9px 0; }
.attachment + .attachment { border-top: 1px solid var(--line); }
.attachment label { margin-left: auto; }
.confirmation { justify-content: space-between; }
@media (max-width: 730px) {
  .compare { grid-template-columns: minmax(0, 1fr); }
  .suggestion { grid-template-columns: 1fr auto 1fr auto; }
  .suggestion label { grid-column: 1 / -1; }
}
</style>
