import * as api from "../../api";
import type { Task, TraceLink } from "../../api/types";
import { shortSha } from "../../utils/format";

export function taskLabel(task: Task) {
  return (task.title || "未命名任务") + " · " + shortSha(task.task_id);
}

export function linkKey(link: TraceLink) {
  return [link.session_id, link.source_digest, link.adapter_version, link.step_index, link.step_digest].join("/");
}

/** 仅追加历史引用。已有任务的材料、父级、依赖和其它来源独立保留。 */
export async function appendLinks(target: Task | null, read: (task: Task) => Promise<TraceLink[]>, parentId?: string) {
  const task = target ?? await api.createTask();
  try {
    const links = new Map(task.trace_links.map((link) => [linkKey(link), link]));
    for (const link of await read(task)) links.set(linkKey(link), link);
    return await api.saveTraceLinks(task, {
      links: [...links.values()], parent_id: parentId ?? task.parent_id ?? null, dependencies: task.dependencies ?? [],
    });
  } catch (error) {
    // 撤回刚创建且仍为空的草稿，若已被编辑，后端按修订号拒绝删除。
    if (!target) await api.deleteTask(task).catch(() => undefined);
    throw error;
  }
}
