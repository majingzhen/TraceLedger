<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { useUiStore } from "../stores/ui";
import { TASK_STEPS, missingItem, useTasksStore } from "../stores/tasks";
import { formatBytes, formatDateTime, shortSha } from "../utils/format";
import MaterialFiles from "../components/tasks/MaterialFiles.vue";
import ReviewMaterials from "../components/tasks/ReviewMaterials.vue";
import DeliveryPreview from "../components/tasks/DeliveryPreview.vue";
import LaunchAgent from "../components/tasks/LaunchAgent.vue";
import HarborBuilder from "../components/tasks/HarborBuilder.vue";
import TaskSources from "../components/tasks/TaskSources.vue";
import ModelReview from "../components/tasks/ModelReview.vue";
import AiDraftReview from "../components/tasks/AiDraftReview.vue";
import TlButton from "../components/ui/TlButton.vue";
import TlIcon from "../components/ui/TlIcon.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";
import TlSegmented from "../components/ui/TlSegmented.vue";

const props = defineProps<{ taskId: string }>();
const ui = useUiStore();
const store = useTasksStore();
const task = computed(() => store.task?.task_id === props.taskId ? store.task : null);
const targets = [
  { value: "work", label: "工作交付" }, { value: "capture", label: "甲方模型采集" }, { value: "harbor", label: "构造 Harbor 任务" },
];
const target = ref(store.targets.get(props.taskId) ?? "work");
const content = ref<HTMLElement>();
const message = ref("");
const confirmed = ref(false);
const delivering = ref(false);
const status = computed(() => {
  if (store.saving) return "正在保存…";
  if (store.dirty || store.pendingFile) return "有未保存的修改";
  return "已保存到本机";
});

async function reload() {
  message.value = "";
  delivering.value = false;
  await store.load(props.taskId);
}

async function switchTarget(next: string) {
  if (store.busy || delivering.value || !(await store.save()) || !task.value) return;
  target.value = next;
  store.targets.set(props.taskId, next);
  message.value = "";
  confirmed.value = false;
}

async function back() {
  if (await store.save()) ui.navigate("tasks");
}

async function go(next: number) {
  message.value = "";
  if (!(await store.save()) || !task.value) return;
  if (next === 5) {
    const missing = missingItem(store.draft, task.value.answer_stale);
    if (missing) {
      message.value = missing.text;
      next = missing.step;
    } else if (store.step !== 5 && (store.step !== 4 || !confirmed.value)) {
      message.value = "请先核对文件和业务内容，并确认复核";
      next = 4;
    }
  }
  if (store.step !== next) await store.goStep(next);
  await nextTick();
  content.value?.focus();
}

onMounted(reload);
onBeforeUnmount(() => {
  if (task.value && store.dirty) void store.save();
});
</script>

<template>
  <section class="view task-view" data-testid="view-task" aria-label="制作交付包">
    <div class="page-head">
      <div class="task-title">
        <TlButton icon="chev-l" variant="ghost" data-testid="task-list" :disabled="store.busy" @click="back">任务列表</TlButton>
        <h1 class="page-title" :title="store.draft.title">{{ task?.title || '制作交付包' }}</h1>
      </div>
      <div v-if="task && !task.read_only" class="page-actions">
        <span class="wiz-hint" role="status">{{ status }}</span>
        <TlButton data-testid="task-save" :disabled="store.busy || store.conflict" @click="store.save">保存草稿</TlButton>
      </div>
    </div>
    <div v-if="store.error" class="callout err static" role="alert">
      {{ store.error.message }}
      <TlButton v-if="store.conflict || !task" size="sm" data-testid="task-reload" @click="reload">
        {{ store.dirty ? '放弃本次修改并重新打开' : '重新打开' }}
      </TlButton>
    </div>
    <TlSkeleton v-if="!task && !store.error" height="180px" />
    <template v-if="task">
      <div v-if="task.read_only" role="status" class="callout static">当前草稿为只读，请升级应用后继续编辑。</div>
      <template v-else>
        <fieldset class="task-fields targets" :disabled="store.busy || store.conflict || delivering">
          <TlSegmented :model-value="target" :options="targets" aria-label="交付目标" tabs @update:model-value="switchTarget" />
        </fieldset>
        <div v-if="target === 'capture'" class="wiz-card">
          <LaunchAgent :task="task" @running="delivering = $event" />
        </div>
        <div v-else-if="target === 'harbor'" class="wiz-card">
          <HarborBuilder :task="task" />
        </div>
        <template v-else>
        <nav class="steps" aria-label="交付步骤">
          <template v-for="(label, index) in TASK_STEPS" :key="label">
            <div v-if="index" class="step-line" :class="{ done: index < store.step }" />
            <button
              type="button" class="step-i" :class="{ on: store.step === index + 1, done: store.step > index + 1 }"
              :aria-current="store.step === index + 1 ? 'step' : undefined" :aria-label="'第 ' + (index + 1) + ' 步 ' + label"
              :disabled="store.busy || store.conflict || delivering" :data-testid="'task-step-' + (index + 1)" @click="go(index + 1)"
            >
              <span class="step-dot"><span class="num">{{ index + 1 }}</span><TlIcon name="check" /></span>
              <span class="st-name">{{ label }}</span>
            </button>
          </template>
        </nav>
        <div class="wiz-card">
          <div ref="content" tabindex="-1" class="wiz-panel">
            <div v-if="message && !store.error" class="callout static" role="alert">{{ message }}</div>
            <fieldset v-if="store.step <= 3" class="task-fields" :disabled="store.busy" @input="message = ''">
              <template v-if="store.step === 1">
                <div class="task-columns">
                  <label class="field">
                    <span class="field-label">任务名称</span>
                    <input v-model="store.draft.title" class="input" aria-label="任务名称" placeholder="例如，按客户汇总订单" />
                  </label>
                  <label class="field">
                    <span class="field-label">任务说明 · 选填</span>
                    <textarea v-model="store.draft.instruction" class="textarea" rows="1" aria-label="任务说明" placeholder="写下交付要求或验收标准" />
                  </label>
                </div>
                <div class="task-columns material-columns">
                  <MaterialFiles role="input" />
                  <MaterialFiles role="output" />
                </div>
                <div class="task-tools">
                  <TaskSources />
                  <ModelReview purpose="analyze" />
                  <ModelReview purpose="compose" />
                </div>
                <AiDraftReview v-for="(draft, index) in task.ai_drafts" :key="index" :draft="draft" :index="index" />
              </template>
              <template v-else-if="store.step === 2">
                <h2 class="wiz-h">你是怎样完成这项工作的？</h2>
                <label class="field">
                  <span class="field-label">人工做法</span>
                  <textarea
                    v-model="store.draft.approach" class="textarea" rows="9" aria-label="人工做法"
                    placeholder="按顺序写下操作步骤、公式、判断依据和核对结果。"
                  />
                </label>
              </template>
              <template v-else>
                <h2 class="wiz-h">哪份结果已经核对？</h2>
                <p v-if="task.answer_stale" class="callout">输出已更换，请重新选定答案或更新文字答案。</p>
                <div v-for="out in store.outputs" :key="out.version_id" class="answer-row">
                  <span>{{ out.file_name }} <small>版本 {{ shortSha(out.version_id) }}</small></span>
                  <TlButton
                    size="sm" :variant="store.usesOutput(out.version_id) ? 'tint' : 'plain'"
                    :aria-pressed="store.usesOutput(out.version_id)" data-testid="task-use-answer" @click="store.toggleAnswer(out)"
                  >{{ store.usesOutput(out.version_id) ? '已核定 · 取消引用' : '输出就是标准答案' }}</TlButton>
                </div>
                <div class="task-columns material-columns">
                  <label class="field">
                    <span class="field-label">文字答案</span>
                    <textarea v-model="store.draft.answer_text" class="textarea" rows="5" aria-label="文字答案" placeholder="填写核对过的结论、金额或验收值" />
                  </label>
                  <MaterialFiles role="answer" />
                </div>
              </template>
            </fieldset>
            <ReviewMaterials v-else-if="store.step === 4" @checked="confirmed = $event; message = ''" />
            <DeliveryPreview v-else :task="task" @running="delivering = $event" @go="go" />
          </div>
          <footer class="wiz-foot">
            <div v-if="store.step < 4" class="wiz-hint">
              <TlIcon name="lock" />人工原文和源文件保留在本机
            </div>
            <div class="wiz-actions">
              <TlButton v-if="store.step > 1" data-testid="task-back" :disabled="store.busy || store.conflict || delivering" @click="go(store.step - 1)">上一步</TlButton>
              <TlButton v-if="store.step < 5" variant="primary" data-testid="task-next" :disabled="store.busy || store.conflict" @click="go(store.step + 1)">
                {{ store.step === 4 ? '预览导出' : '下一步' }}
              </TlButton>
            </div>
          </footer>
        </div>
        </template>
      </template>
      <div class="task-records">
        <details>
          <summary>材料来源与历史版本（{{ task.versions.length }}）</summary>
          <p v-if="!task.versions.length">添加材料后可在这里查看版本。</p>
          <div v-for="v in task.versions" :key="v.version_id" class="history-line">
            <b>{{ v.file_name }}</b>　{{ formatBytes(v.size) }}　{{ formatDateTime(v.created_at) }}
            <p>来源 {{ v.source_path }}</p>
            <p>版本 {{ v.version_id }} <span v-if="v.parent_id">，来自 {{ shortSha(v.parent_id) }}</span></p>
            <p>SHA-256 <span class="mono">{{ v.sha256 }}</span></p>
          </div>
        </details>
        <details>
          <summary>{{ task.ai_drafts?.some((draft) => draft.confirmed) ? '当前文字与人工原文' : '人工原文' }}</summary>
          <dl>
            <dt>任务名称</dt><dd>{{ store.draft.title || '未命名' }}</dd>
            <dt>任务说明</dt><dd>{{ store.draft.instruction || '未填写' }}</dd>
            <dt>人工做法</dt><dd>{{ store.draft.approach || '待补充' }}</dd>
            <dt>文字答案</dt><dd>{{ store.draft.answer_text || '未填写' }}</dd>
            <template v-for="(draft, index) in task.ai_drafts" :key="index">
              <template v-if="draft.confirmed && draft.field !== 'checklist'">
                <dt>采用 {{ draft.model }} 建议前的人工原文</dt><dd>{{ draft.original || '未填写' }}</dd>
              </template>
            </template>
          </dl>
        </details>
      </div>
    </template>
  </section>
</template>

<style scoped>
.task-view { overflow-wrap: anywhere; }
.page-head { align-items: center; }
.task-title { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
.task-title .page-title { font-size: 22px; white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
.callout.static { margin-bottom: 16px; align-items: center; justify-content: space-between; }
.steps .step-i { cursor: pointer; }
.steps .st-name { display: inline; }
.wiz-card { min-height: 348px; }
.wiz-panel:focus { outline: none; }
.task-fields { min-width: 0; padding: 0; margin: 0; border: none; }
.targets { margin-bottom: 16px; }
.targets .seg { flex-wrap: wrap; }
.task-columns { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 26px; }
.task-columns .field { margin: 0; }
.material-columns { border-top: 1px solid var(--line); margin-top: 20px; padding-top: 16px; }
.task-tools { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 16px; }
.textarea { font: inherit; min-height: 38px; }
.answer-row { display: flex; align-items: center; gap: 12px; justify-content: space-between; margin-top: 12px; }
.answer-row small { color: var(--ink-2); }
.task-records { margin-top: 14px; font-size: 12.5px; color: var(--ink-2); }
.task-records summary { padding: 8px 0; cursor: pointer; }
.history-line { padding: 10px 0; line-height: 1.8; border-top: 1px solid var(--line); }
.history-line b, dt { color: var(--ink); font-weight: 600; }
.task-records dd { white-space: pre-wrap; margin: 4px 0 14px; }
@media (max-width: 760px) {
  .steps .step-i:not(.on) .st-name { display: none; }
  .task-columns { grid-template-columns: minmax(0, 1fr); gap: 14px; }
}
</style>
