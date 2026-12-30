import { flushPromises, mount } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as api from "../../api";
import { __mock } from "../../api/mock";
import type { Task } from "../../api/types";
import { resetTestEnv, until } from "../../test-helpers";
import TaskView from "../../views/TaskView.vue";

const sample = __mock.records[0];
const sales = sample.entry.id;
const check = __mock.records[1].entry.id;
const archived = __mock.records.find((r) => r.entry.status === "archived")!.entry.id;
const original = sample.run!.steps;
let view: ReturnType<typeof mount>;
const selector = (name: string) => '[data-testid="' + name + '"]';
const get = (name: string) => view.get(selector(name));
const all = (name: string) => view.findAll(selector(name));
async function click(name: string) {
  await get(name).trigger("click");
  await flushPromises();
}
async function open() {
  await click("sources-open");
  await until(() => !!all("sources-session").length);
}
async function session(id: string) {
  await all("sources-session").find((box) => (box.element as HTMLInputElement).value === id)!.setValue(true);
}
async function mountTask(task: Task) {
  view = mount(TaskView, { props: { taskId: task.task_id }, global: { plugins: [createPinia()] } });
  await flushPromises();
}
beforeEach(() => {
  resetTestEnv();
  sample.run!.steps = ["按客户汇总订单", "培训签到", "给销售汇总增加排名", "核对销售总额"].map((text, index) => ({ index, kind: "user", text }));
});
afterEach(() => {
  view?.unmount();
  sample.run!.steps = original;
  vi.restoreAllMocks();
});

it("按选择的会话范围提取销售轮次，追加复核，培训轮次和子任务独立保存", async () => {
  const sale = await api.createTask();
  const training = await api.createTask();
  await mountTask(sale);
  const find = vi.spyOn(api, "findTaskSources");
  await open();
  expect(find).not.toHaveBeenCalled();
  await session(sales);
  await click("sources-find");
  expect(find).toHaveBeenCalledWith(expect.objectContaining({ task_id: sale.task_id }), [sales], null);
  for (const i of [0, 2, 3]) await all("sources-turn")[i].setValue(true);
  await click("sources-save");
  expect((await api.getTask(sale.task_id)).trace_links.map((link) => link.step_index)).toEqual([0, 2, 3]);
  await open();
  await session(check);
  await click("sources-find");
  await all("sources-turn")[4].setValue(true);
  await click("sources-save");
  const saved = await api.getTask(sale.task_id);
  expect(saved.trace_links.filter((l) => l.session_id === sales)).toHaveLength(3);
  expect(saved.trace_links.some((l) => l.session_id === check)).toBe(true);
  await open();
  await click("sources-clear");
  await all("sources-turn")[1].setValue(true);
  await get("sources-target").setValue(training.task_id);
  await click("sources-save");
  expect((await api.getTask(training.task_id)).trace_links).toMatchObject([{ session_id: sales, step_index: 1 }]);
  await open();
  await click("sources-clear");
  await all("sources-turn")[2].setValue(true);
  await get("sources-target").setValue("child");
  await click("sources-save");
  expect((await api.listTasks()).find((t) => t.parent_id === sale.task_id)?.trace_links).toMatchObject([{ step_index: 2 }]);
  expect(await api.getTask(sale.task_id)).toEqual(saved);
});

it("来源变化强制重选，归档只显示人工补交入口", async () => {
  const t = await api.createTask();
  await mountTask(t);
  await open();
  await session(sales);
  await session(archived);
  await click("sources-find");
  expect(view.text()).toContain("归档");
  expect(get("sources-supply").text()).toContain("补充");
  await all("sources-turn")[0].setValue(true);
  sample.run!.steps[0].text = "改动后的原文";
  await click("sources-save");
  expect(view.text()).toContain("重新选择");
  expect((await api.getTask(t.task_id)).trace_links).toHaveLength(0);
  await click("sources-find");
  expect(view.text()).toContain("改动后的原文");
  expect((all("sources-turn")[0].element as HTMLInputElement).checked).toBe(false);
});

it("按成果反查，分别保留读取、写入和当前版本证据", async () => {
  sample.run!.steps = original;
  const path = sample.collected[0].path;
  const task = await api.importMaterial(await api.createTask(), path, "output");
  await mountTask(task);
  await open();
  await session(sales);
  await get("sources-output").setValue(task.versions[0].version_id);
  await click("sources-find");
  expect(view.text()).toContain("路径匹配");
  expect(view.text()).toContain("缺修改前版本");
  expect(view.text()).toContain("当前版本待核对");
  expect(view.text()).toContain("读取");
  expect(view.text()).toContain("写入");
  expect(view.text()).toContain("RagService.java");
});

it("主子关系与依赖不能形成循环", async () => {
  const a = await api.createTask();
  const b = await api.createTask();
  await api.saveTraceLinks(b, { links: [], parent_id: a.task_id, dependencies: [] });
  await mountTask(a);
  await open();
  await all("sources-dependency")[0].setValue(true);
  await click("sources-save");
  expect(view.text()).toContain("循环");
  expect(await api.getTask(a.task_id)).toEqual(a);
});

it("跨会话只把同一路径且明确晚于读取的成功写入视为覆盖", async () => {
  const second = __mock.records[1].run!;
  const saved = second.steps;
  try {
    const path = "C:/work/Sales.xlsx";
    sample.run!.steps = [
      { kind: "tool_call", index: 0, tool_name: "Read", args: { path }, ts: "2026-12-29T08:01:00Z" },
      { kind: "tool_call", index: 1, tool_name: "Read", args: { path }, ts: "2026-12-29T08:03:00Z" },
      { kind: "tool_call", index: 2, tool_name: "Read", args: { path } },
    ];
    second.steps = [
      { kind: "tool_call", index: 0, tool_name: "Write", args: { path: "C:/work/sales.xlsx" },
        ts: "2026-12-29T08:02:00Z", is_error: false },
    ];
    await mountTask(await api.createTask());
    await open();
    await session(check);
    await session(sales);
    await click("sources-find");
    expect(view.text().match(/缺修改前版本/g)).toHaveLength(1);
  } finally {
    second.steps = saved;
  }
});

it("写入未返回时只显示结果待确认，返回路径和读写操作分别描述", async () => {
  const path = sample.collected[0].path;
  sample.run!.steps = [
    sample.run!.steps[0],
    { kind: "tool_call", index: 1, tool_name: "Read", tool_call_id: "r-1", args: { path } },
    { kind: "tool_result", index: 2, tool_call_id: "r-1", result: { path }, is_error: false },
    { kind: "tool_call", index: 3, tool_name: "Write", tool_call_id: "w-1", args: { path } },
  ];
  await mountTask(await api.createTask());
  await open();
  await session(sales);
  await click("sources-find");
  expect(view.text()).toContain("结果待确认");
  expect(view.text()).toContain("返回路径");
  expect(view.text()).not.toContain("缺修改前版本");
});

async function modelTask() {
  const initial = await api.createTask();
  const task = await api.saveTask(initial, { title: "销售", instruction: "人工说明", approach: "", answer_text: "", step: 1, uses: [] });
  await api.setModelPolicy("allowed");
  await api.saveModelService({ service_id: null, version: 0, name: "合成服务", model: "demo", protocol: "ollama",
    base_url: new URL("http:127.0.0.1:11434").href, purposes: ["compose", "analyze"] });
  return task;
}
async function request(purpose: string) {
  await click("model-open-" + purpose);
  await get("model-credential").setValue("anonymous");
  await all("model-select")[0].setValue(true);
  await click("model-prepare");
  await click("model-send");
}

it("拒绝模型结果后无改动，采纳到待核对区后还可丢弃，确认才写回并保存人工原文", async () => {
  const task = await modelTask();
  await mountTask(task);
  await request("compose");
  await click("model-reject");
  await click("model-close");
  expect(await api.getTask(task.task_id)).toEqual(task);
  await request("compose");
  await click("model-accept");
  expect((await api.getTask(task.task_id)).instruction).toBe("人工说明");
  expect(view.text()).toContain("待你核对");
  await click("ai-discard");
  expect((await api.getTask(task.task_id)).ai_drafts).toHaveLength(0);
  await request("compose");
  await click("model-accept");
  await get("ai-text").setValue("人工已核对");
  await click("ai-confirm");
  const confirmed = await api.getTask(task.task_id);
  expect(confirmed.instruction).toBe("人工已核对");
  expect(confirmed.ai_drafts).toMatchObject([{ confirmed: true, original: "人工说明" }]);
  expect(view.text()).toContain("人工说明");
});

it("分析只引用选中步骤，采纳前清楚展示历史调整范围", async () => {
  const t = await modelTask();
  const [source] = await api.findTaskSources(t, [sales], null);
  const task = await api.saveTraceLinks(t, { links: source.steps.map((s) => s.link), parent_id: null, dependencies: [] });
  await mountTask(task);
  await click("model-open-analyze");
  await get("model-credential").setValue("anonymous");
  const target = all("model-field").find((field) => (field.get("textarea").element as HTMLTextAreaElement).value === "培训签到")!;
  await target.get("input").setValue(true);
  await click("model-prepare");
  await click("model-send");
  expect(view.text()).toContain("只保留");
  await click("model-accept");
  const saved = await api.getTask(task.task_id);
  expect(saved.title).toBe("销售");
  expect(saved.trace_links).toEqual(task.trace_links);
  expect(saved.ai_drafts).toMatchObject([{ field: "title", text: "培训签到" }]);
  expect(view.text()).toContain("只保留");
  await click("ai-confirm");
  const confirmed = await api.getTask(task.task_id);
  expect(confirmed.trace_links).toMatchObject([{ session_id: sales, step_index: 1 }]);
  expect(confirmed.title).toBe("培训签到");
});

it("批量采纳后修改第二项，丢弃首项、切换步骤及重开任务都保留待核对的人工修改", async () => {
  const task = await modelTask();
  await mountTask(task);
  await click("model-open-compose");
  await get("model-credential").setValue("anonymous");
  for (const input of all("model-select").slice(0, 2)) await input.setValue(true);
  await click("model-prepare");
  await click("model-send");
  await click("model-accept-all");
  expect(all("ai-text")).toHaveLength(2);
  const edited = "核对每笔销售额";
  await all("ai-text")[1].setValue(edited);
  await click("ai-discard");
  expect((get("ai-text").element as HTMLTextAreaElement).value).toBe(edited);
  await click("task-step-2");
  await click("task-step-1");
  expect((get("ai-text").element as HTMLTextAreaElement).value).toBe(edited);
  view.unmount();
  await mountTask(task);
  expect((get("ai-text").element as HTMLTextAreaElement).value).toBe(edited);
  expect((await api.getTask(task.task_id)).answer_text).toBe("");
  await click("ai-confirm");
  expect((await api.getTask(task.task_id)).answer_text).toBe(edited);
});

it("纯人工字段无法从待核对区确认，仍允许丢弃", async () => {
  const task = await modelTask();
  await mountTask(task);
  await request("compose");
  await click("model-accept");
  const saved = await api.getTask(task.task_id);
  const manual = await api.setTaskPolicy(saved, "allowed", ["instruction"]);
  view.unmount();
  await mountTask(manual);
  expect(get("ai-confirm").attributes("disabled")).toBeDefined();
  await click("ai-discard");
  expect((await api.getTask(task.task_id)).instruction).toBe("人工说明");
});
