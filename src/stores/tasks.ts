import { defineStore } from "pinia";
import { computed, ref, shallowRef, watch } from "vue";
import * as api from "../api";
import {
  toApiError, type ApiError, type CaptureTemplate, type DeliveryPreview, type HarborBuild,
  type MaterialRole, type MaterialUse, type Task, type TaskEdit,
} from "../api/types";

export const TASK_STEPS = ["选材料", "写做法", "定答案", "处理敏感信息", "预览导出"];
export const ROLE_NAMES = { input: "输入文件", output: "输出文件", answer: "答案文件" };

export function validFileName(name: string): boolean {
  const base = name.split(".")[0].trimEnd();
  return !!name.trim() && !/[\\/:*?"<>|\p{Cc}]|[. ]$/u.test(name)
    && !/^(con|prn|aux|nul|conin\$|conout\$|clock\$|com[0-9¹²³]|lpt[0-9¹²³])$/i.test(base);
}

export function missingItem(edit: TaskEdit, answerStale: boolean) {
  const has = (role: MaterialRole) => edit.uses.some((use) => use.role === role);
  if (!has("input")) return { step: 1, text: "请补充原始输入文件" };
  if (!has("output")) return { step: 1, text: "请补充实际输出文件" };
  if (!edit.approach.trim()) return { step: 2, text: "请填写人工做法" };
  if (answerStale) return { step: 3, text: "输出已更换，请重新选定答案" };
  if (!edit.answer_text.trim() && !has("answer")) return { step: 3, text: "请填写文字答案、核定输出或添加修正版" };
  return null;
}

// 草稿与保存中的快照都只包含人工字段和引用。材料版本、复核凭据由后端管理。
function editOf({ title, instruction, approach, answer_text, uses, step, pending_edits }: TaskEdit): TaskEdit {
  const edit: TaskEdit = { title, instruction, approach, answer_text, uses: uses.map((use) => ({ ...use })), step };
  if (pending_edits) edit.pending_edits = { ...pending_edits };
  return edit;
}

export const useTasksStore = defineStore("tasks", () => {
  const task = shallowRef<Task | null>(null);
  const draft = ref<TaskEdit>({ title: "", instruction: "", approach: "", answer_text: "", uses: [], step: 1 });
  const error = shallowRef<ApiError | null>(null);
  const busy = ref(false);
  const dirty = ref(false);
  const saving = ref(false);
  const conflict = computed(() => error.value?.code === "TASK_CONFLICT");
  const step = computed(() => draft.value.step);
  const outputs = computed(() => draft.value.uses.filter((use) => use.role === "output"));
  const versions = computed(() => new Map(task.value?.versions.map((v) => [v.version_id, v])));
  // 用户切到其他页面时，保留当前修订的交付作业以便重新查看进度。
  const deliveries = new Map<string, { preview: DeliveryPreview; directory: string; template?: CaptureTemplate }>();
  const targets = new Map<string, string>();
  const harborForms = new Map<string, Pick<HarborBuild, "version_id" | "output_name" | "requirement" | "previous_digest">>();
  const pendingFile = shallowRef<(() => Promise<boolean>) | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let writing: Promise<boolean> | undefined;
  let action: Promise<boolean> | undefined;
  let loadingId = 0;

  function accept(saved: Task) {
    for (const [key, { preview }] of deliveries) {
      if (preview.task_id === saved.task_id && preview.revision !== saved.revision) deliveries.delete(key);
    }
    task.value = saved;
    draft.value = editOf(saved);
    dirty.value = false;
    error.value = null;
  }

  watch(draft, (next, old) => {
    if (next !== old) return;
    dirty.value = true;
    clearTimeout(timer);
    if (!conflict.value) timer = setTimeout(() => void save(), 600);
  }, { deep: true, flush: "sync" });

  async function writeChanges(): Promise<boolean> {
    saving.value = true;
    try {
      // 键入不中断。上一次写入返回后只更新修订号，再保存期间累积的输入。
      while (dirty.value && task.value) {
        const edit = editOf(draft.value);
        if (edit.uses.some((use) => !validFileName(use.file_name))) {
          error.value = toApiError("请修改标出的出包名后保存");
          return false;
        }
        dirty.value = false;
        const saved = await api.saveTask(task.value, edit);
        if (dirty.value) task.value = saved;
        else accept(saved);
      }
      return true;
    } catch (err) {
      dirty.value = true;
      error.value = toApiError(err);
      return false;
    } finally {
      saving.value = false;
    }
  }

  function save(): Promise<boolean> {
    clearTimeout(timer);
    if (writing) return writing;
    if (conflict.value) return Promise.resolve(false);
    if (pendingFile.value) {
      writing = pendingFile.value().then((ok) => ok && writeChanges()).finally(() => { writing = undefined; });
      return writing;
    }
    if (!dirty.value) return Promise.resolve(true);
    writing = writeChanges().finally(() => { writing = undefined; });
    return writing;
  }

  async function settle() {
    await action;
    await writing;
  }

  async function load(id: string) {
    const token = ++loadingId;
    await settle();
    if (token !== loadingId) return;
    clearTimeout(timer);
    task.value = null;
    error.value = null;
    dirty.value = false;
    try {
      const loaded = await api.getTask(id);
      if (token === loadingId) accept(loaded);
    } catch (err) {
      if (token === loadingId) error.value = toApiError(err);
    }
  }

  // 选文件、换版本、换步骤或复核前先写完草稿，所有操作都使用返回的新修订。
  function change(operation: (current: Task) => Promise<Task | null>): Promise<boolean> {
    if (busy.value || !task.value || task.value.read_only) return Promise.resolve(false);
    busy.value = true;
    action = (async () => {
      try {
        if (!(await save()) || !task.value) return false;
        error.value = null;
        const current = task.value;
        const updated = await operation(current);
        if (!updated) return false;
        accept(updated);
        if (updated.answer_stale && !current.answer_stale && updated.step !== 3) {
          const edit = editOf(updated);
          edit.step = 3;
          accept(await api.saveTask(updated, edit));
        }
        return true;
      } catch (err) {
        error.value = toApiError(err);
        return false;
      } finally {
        busy.value = false;
        action = undefined;
      }
    })();
    return action;
  }

  function goStep(next: number) {
    return change((current) => api.saveTask(current, { ...editOf(current), step: next }));
  }

  function pick(role: MaterialRole, replace?: string) {
    return change(async (current) => {
      const path = await api.pickMaterial(role);
      if (!path) return null;
      return replace ? api.importWorkCopy(current, replace, path) : api.importMaterial(current, path, role);
    });
  }

  function remove(id: string, role?: MaterialRole) {
    // 输出与引用该版本的答案同时撤下，避免保存期间再次输入把失效引用送回后端。
    draft.value.uses = draft.value.uses.filter((use) => {
      if (use.version_id !== id) return true;
      if (role === "output" && use.role === "answer") return false;
      return role !== undefined && use.role !== role;
    });
    return save();
  }

  function usesOutput(id: string) {
    return draft.value.uses.some((use) => use.role === "answer" && use.version_id === id);
  }

  function toggleAnswer(output: MaterialUse) {
    if (usesOutput(output.version_id)) return remove(output.version_id, "answer");
    draft.value.uses.push({ ...output, role: "answer" });
    return save();
  }

  return {
    task, draft, step, outputs, versions, deliveries, targets, harborForms, pendingFile, error, conflict, busy, dirty, saving,
    load, save, settle, change, goStep, pick, remove, usesOutput, toggleAnswer,
  };
});
