import { mount, flushPromises } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, expect, it, vi } from "vitest";
import TaskView from "../../views/TaskView.vue";
import * as api from "../../api";
import { resetTestEnv } from "../../test-helpers";
import { useTasksStore } from "../../stores/tasks";

let view: ReturnType<typeof mount>;
afterEach(() => {
  view?.unmount();
  vi.restoreAllMocks();
});

async function openReview(approach = "按客户分组", answer = "20.00、10.00") {
  resetTestEnv();
  const empty = await api.createTask();
  const input = await api.importMaterial(empty, "D:/样例/订单.xlsx", "input");
  const output = await api.importMaterial(input, "D:/样例/汇总.xlsx", "output");
  const uses = [...output.uses, { ...output.uses[1], role: "answer" as const }];
  const task = await api.saveTask(output, {
    uses, title: "订单汇总", instruction: "", approach, answer_text: answer, step: 4,
  });
  view = mount(TaskView, { props: { taskId: task.task_id }, global: { plugins: [createPinia()] } });
  await flushPromises();
  return task;
}

function get(name: string) {
  return view.get('[data-testid="' + name + '"]');
}

async function click(name: string) {
  await get(name).trigger("click");
  await flushPromises();
}

it("按材料与行号批量处理，复扫显示处理前后对照，支持撤销", async () => {
  const task = await openReview("先求和\n星海银行", "星海银行 20.00");
  const apply = vi.spyOn(api, "applyReview");
  const suggestions = view.findAll('[data-testid="review-suggestion"]');
  const report = await api.reviewMaterials(task);
  expect(suggestions.map((item) => item.text())).toEqual([
    expect.stringMatching(/人工做法.*第 2 行.*星海银行.*CLIENT_1/),
    expect.stringMatching(/文字答案.*第 1 行.*星海银行.*CLIENT_1/),
  ]);
  await get("review-all").setValue(true);
  await click("review-replace");
  expect(apply.mock.calls[0][2]).toEqual({
    kind: "replace", fragment_ids: report.documents.flatMap((doc) => doc.suggestions.map((hit) => hit.id)), replacement: null,
  });
  expect(view.findAll('[data-testid="review-suggestion"]')).toHaveLength(0);
  await get("review-document").setValue("approach");
  expect((get("review-current").element as HTMLTextAreaElement).value).toBe("先求和\n[CLIENT_1]");
  expect((get("review-original").element as HTMLTextAreaElement).value).toBe(task.approach);
  expect((await api.getTask(task.task_id)).approach).toBe(task.approach);
  await click("review-undo");
  expect(view.findAll('[data-testid="review-suggestion"]')).toHaveLength(2);
});

it("手工框选按中文及 emoji 后的原文和前缀提交，可替换任务内所有同名内容", async () => {
  await openReview("🏠\n隐私客户", "隐私客户 10.00");
  const apply = vi.spyOn(api, "applyReview");
  await get("review-document").setValue("approach");
  const current = get("review-current");
  (current.element as HTMLTextAreaElement).setSelectionRange(3, 7);
  await current.trigger("select");
  await get("review-manual-text").setValue("客户甲");
  await get("review-manual-all").setValue(true);
  await click("review-manual");
  expect(apply.mock.calls[0][2]).toEqual({
    kind: "manual", document_id: "approach", before: "🏠\n", selected: "隐私客户", replacement: "客户甲", all: true,
  });
  await get("review-document").setValue("answer_text");
  expect((get("review-current").element as HTMLTextAreaElement).value).toBe("客户甲 10.00");
});

it("换入新的输出副本要求重选标准答案，保留其他版本", async () => {
  const task = await openReview();
  const open = vi.spyOn(api, "openLocalPath").mockResolvedValue(undefined);
  const output = view.findAll('[data-testid="review-attachment"]')[1];
  await output.get('[data-testid="review-copy"]').trigger("click");
  await flushPromises();
  expect(open).toHaveBeenCalledWith("D:/MockHome/working/汇总.xlsx");
  await output.get('[data-testid="review-locate"]').trigger("click");
  expect(open).toHaveBeenCalledWith("D:/MockHome/working");
  await output.get('[data-testid="review-import"]').trigger("click");
  await flushPromises();
  expect(useTasksStore().step).toBe(3);
  expect(view.text()).toContain("重新选定");
  const updated = await api.getTask(task.task_id);
  expect(updated.versions[2].parent_id).toBe(task.versions[1].version_id);
  expect(updated.answer_stale).toBe(true);
  await click("task-step-1");
  expect(useTasksStore().step).toBe(1);
});

it("排除原始输入后显示待补充，无法直接预览", async () => {
  const task = await openReview();
  await click("review-exclude");
  expect(view.text()).toContain("输入文件待补充");
  const updated = await api.getTask(task.task_id);
  expect(updated.versions).toHaveLength(2);
  expect(updated.uses.some((use) => use.role === "input")).toBe(false);
  await click("task-next");
  expect(useTasksStore().step).toBe(1);
});

it("核对每个办公版本与业务后才能复核，记录准确的版本列表，重新检查能恢复已复核状态", async () => {
  const task = await openReview();
  const apply = vi.spyOn(api, "applyReview");
  for (const label of ["内容由你核对", "隐藏页", "批注", "作者", "公式", "外链", "嵌入对象"]) {
    expect(view.text()).toContain(label);
  }
  await click("task-next");
  expect(useTasksStore().step).toBe(4);
  const checkboxes = view.findAll('[data-testid="review-manual-check"]');
  expect(checkboxes).toHaveLength(2);
  for (const checkbox of checkboxes) await checkbox.setValue(true);
  expect(get("review-confirm").attributes("disabled")).toBeDefined();
  await get("review-business").setValue(true);
  await click("review-confirm");
  expect(apply.mock.calls[0][2]).toEqual({
    kind: "confirm", business_checked: true, version_ids: task.versions.map((v) => v.version_id),
  });
  await click("review-refresh");
  expect(view.text()).toContain("已复核");
});

it("更换一个已核定输出后即使有其他答案也要重新选定", async () => {
  await openReview();
  await click("task-step-3");
  await click("task-answer");
  await click("task-step-1");
  await click("task-replace-output");
  expect(useTasksStore().step).toBe(3);
  expect(view.text()).toContain("重新选定");
});

it("受阻或不支持的文件仅可移除和换入，禁止从界面打开副本", async () => {
  const review = api.reviewMaterials;
  vi.spyOn(api, "reviewMaterials").mockImplementationOnce(async (task) => {
    const report = await review(task);
    report.attachments[0].problem = "文件内容无法核实，请换入副本";
    report.attachments[1].file_name = "未支持的类型.bin";
    return report;
  });
  await openReview();
  expect(view.text()).toContain("文件内容无法核实");
  expect(view.findAll('[data-testid="review-copy"]')).toHaveLength(0);
  expect(view.findAll('[data-testid="review-exclude"]')).toHaveLength(2);
  expect(view.findAll('[data-testid="review-import"]')).toHaveLength(2);
});
