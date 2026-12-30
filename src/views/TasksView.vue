<script setup lang="ts">
import { onMounted, ref } from "vue";
import * as api from "../api";
import { toApiError, type Task } from "../api/types";
import { useUiStore } from "../stores/ui";
import { TASK_STEPS, missingItem, useTasksStore } from "../stores/tasks";
import TlBadge from "../components/ui/TlBadge.vue";
import TlButton from "../components/ui/TlButton.vue";
import TlEmpty from "../components/ui/TlEmpty.vue";
import TlModal from "../components/ui/TlModal.vue";
import TlSkeleton from "../components/ui/TlSkeleton.vue";

const ui = useUiStore();
const store = useTasksStore();
const tasks = ref<Task[]>([]);
const deleting = ref<Task | null>(null);
const loading = ref(true);
const busy = ref(false);
const error = ref("");

async function refresh() {
  loading.value = true;
  error.value = "";
  try {
    await store.settle();
    tasks.value = await api.listTasks();
  } catch (err) {
    error.value = toApiError(err).message;
  } finally {
    loading.value = false;
  }
}

async function create() {
  busy.value = true;
  try {
    const task = await api.createTask();
    if (ui.route.view === "tasks") ui.goTask(task.task_id);
  } catch (err) {
    error.value = toApiError(err).message;
  } finally {
    busy.value = false;
  }
}

async function remove() {
  if (!deleting.value || busy.value) return;
  busy.value = true;
  try {
    const task = deleting.value;
    await api.deleteTask(task);
    store.targets.delete(task.task_id);
    store.harborForms.delete(task.task_id);
    for (const [key, job] of store.deliveries) {
      if (job.preview.task_id === task.task_id) store.deliveries.delete(key);
    }
    await refresh();
  } catch (err) {
    await refresh();
    error.value = toApiError(err).message;
  } finally {
    deleting.value = null;
    busy.value = false;
  }
}

function status(task: Task) {
  if (task.read_only) return "只读 · 请升级应用";
  const missing = missingItem(task, task.answer_stale);
  if (missing) return missing.text;
  const count = new Set(task.uses.map((use) => use.version_id)).size;
  return count + " 份材料，修订 " + task.revision;
}

onMounted(refresh);
</script>

<template>
  <section class="view" data-testid="view-tasks" aria-label="任务制作">
    <div class="page-head">
      <div>
        <h1 class="page-title">制作交付包</h1>
        <p class="page-sub">选取本地文件，记录做法和答案，复核后导出文件夹或 ZIP。</p>
      </div>
      <TlButton variant="primary" icon="plus" data-testid="task-new" :disabled="busy" @click="create">新建任务</TlButton>
    </div>
    <div v-if="error" role="alert" class="callout err">
      {{ error }} <TlButton size="sm" @click="refresh">刷新列表</TlButton>
    </div>
    <TlSkeleton v-if="loading" height="88px" />
    <div v-else-if="tasks.length" class="card list-card">
      <div v-for="task in tasks" :key="task.task_id" class="row task-row">
        <div class="row-main">
          <h2 class="row-title" :title="task.title">{{ task.title || '未命名任务' }}</h2>
          <p class="row-sub">{{ status(task) }}</p>
        </div>
        <TlBadge>{{ TASK_STEPS[task.step - 1] }}</TlBadge>
        <TlButton size="sm" variant="tint" data-testid="task-open" @click="ui.goTask(task.task_id)">
          {{ task.read_only ? '查看' : '继续制作' }}
        </TlButton>
        <TlButton
          size="sm" variant="ghost" data-testid="task-delete" :disabled="task.read_only || busy" @click="deleting = task"
        >删除</TlButton>
      </div>
    </div>
    <div v-else-if="!error" class="card pad">
      <TlEmpty title="还没有任务" desc="新建任务后，随时可以回到这里继续制作。" />
    </div>
    <TlModal :open="!!deleting" title="删除这份任务？" @close="deleting = null">
      <p>将删除「{{ deleting?.title || '未命名任务' }}」的本地草稿、材料版本和工作副本。源文件会保留。</p>
      <template #footer>
        <TlButton :disabled="busy" @click="deleting = null">取消</TlButton>
        <TlButton variant="primary" :disabled="busy" data-testid="task-delete-confirm" @click="remove">确认删除</TlButton>
      </template>
    </TlModal>
  </section>
</template>

<style scoped>
.task-row { grid-template-columns: minmax(0, 1fr) auto auto auto; cursor: default; }
.modal-body p { overflow-wrap: anywhere; }
</style>
