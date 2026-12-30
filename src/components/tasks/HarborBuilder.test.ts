import { flushPromises, mount } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as api from "../../api";
import type { Task } from "../../api/types";
import { resetTestEnv } from "../../test-helpers";
import TaskView from "../../views/TaskView.vue";

let view: ReturnType<typeof mount>;
let task: Task;
const get = (name: string) => view.get('[data-testid="' + name + '"]');
const value = (name: string) => (get(name).element as HTMLInputElement).value;
const disabled = (name: string) => get(name).attributes("disabled") !== undefined;

beforeEach(async () => {
  resetTestEnv();
  task = await api.createTask();
});
afterEach(() => {
  view?.unmount();
  vi.restoreAllMocks();
});

async function click(name: string) {
  await get(name).trigger("click");
  await flushPromises();
}

async function open() {
  view = mount(TaskView, { props: { taskId: task.task_id }, global: { plugins: [createPinia()] } });
  await flushPromises();
  const tab = view.find('[data-value="harbor"]');
  expect(tab.exists()).toBe(true);
  await tab.trigger("click");
  await flushPromises();
}

async function check() {
  for (const input of view.findAll('[data-testid="review-manual-check"]')) await input.setValue(true);
  await get("review-business").setValue(true);
  await click("review-confirm");
}

async function build() {
  await open();
  await click("task-input");
  await check();
  await click("harbor-build");
}

it("只添加订单即可复核，显示来源并按选定初始版本与输出约定生成二元模板", async () => {
  await open();
  expect(disabled("harbor-build")).toBe(true);
  await click("task-input");
  await click("task-input");
  const saved = await api.getTask(task.task_id);
  expect(saved.step).toBe(1);
  expect(saved.uses.map((use) => use.role)).toEqual(["input", "input"]);
  expect(disabled("harbor-build")).toBe(true);
  await check();
  const generate = vi.spyOn(api, "buildHarborTask");
  const source = saved.versions[1];
  await get("harbor-input").setValue(source.version_id);
  expect(view.text()).toContain(source.source_path);
  await get("harbor-output").setValue("../结果.xlsx");
  expect(disabled("harbor-build")).toBe(true);
  await get("harbor-output").setValue("客户汇总.xlsx");
  await get("harbor-requirement").setValue("按客户名排序");
  await click("harbor-build");
  expect(generate).toHaveBeenCalledWith({
    task_id: task.task_id, revision: (await api.getTask(task.task_id)).revision, version_id: source.version_id,
    output_name: "客户汇总.xlsx", requirement: "按客户名排序", weight: 100, previous_digest: null,
  });
  expect(value("harbor-content")).toContain("按客户名排序");
  expect(value("harbor-content")).toContain("/work/output/客户汇总.xlsx");
  expect(get("harbor-files").text()).toContain("environment/input/订单.xlsx");
  expect(get("harbor-files").text()).toContain("tests/verify.py");
  expect(view.text()).toContain("100%");
  view.unmount();
  await open();
  expect(value("harbor-input")).toBe(source.version_id);
  expect(value("harbor-output")).toBe("客户汇总.xlsx");
  expect(value("harbor-requirement")).toBe("按客户名排序");
  await get("harbor-output").setValue("新汇总.xlsx");
  await click("harbor-build");
  await click("harbor-rebuild");
  expect(value("harbor-content")).toContain("按客户名排序");
  expect(value("harbor-content")).toContain("/work/output/新汇总.xlsx");
});

it("切换目标后找回本次输入的生成条件，明确提示需要生成才能保存", async () => {
  await build();
  await get("harbor-output").setValue("新汇总.xlsx");
  await get("harbor-requirement").setValue("客户名排序");
  for (const target of ["work", "harbor"]) {
    await view.get('[data-value="' + target + '"]').trigger("click");
    await flushPromises();
  }
  expect(value("harbor-output")).toBe("新汇总.xlsx");
  expect(value("harbor-requirement")).toBe("客户名排序");
  expect(disabled("harbor-export")).toBe(true);
  expect(view.text()).toContain("生成后保存");
});

it("只允许编辑说明和解法、评分脚本，保存时绑定原清单，退出重进恢复新摘要", async () => {
  await build();
  const save = vi.spyOn(api, "saveHarborFile");
  const first = (await api.getHarborTask(task.task_id))!;
  for (const path of ["task.toml", "environment/Dockerfile", "tests/Dockerfile"]) {
    await get("harbor-files").setValue(path);
    expect(get("harbor-content").attributes("readonly")).toBeDefined();
    expect(view.find('[data-testid="harbor-save"]').exists()).toBe(false);
  }
  await get("harbor-files").setValue("solution/solve.py");
  const content = value("harbor-content") + "\n# 核对精度";
  await get("harbor-content").setValue(content);
  expect(disabled("harbor-files")).toBe(true);
  expect(disabled("harbor-export")).toBe(true);
  expect(disabled("harbor-check")).toBe(true);
  await click("harbor-save");
  expect(save).toHaveBeenCalledWith(task.task_id, first.digest, "solution/solve.py", content);
  const saved = (await api.getHarborTask(task.task_id))!;
  expect(saved.digest).not.toBe(first.digest);
  view.unmount();
  await open();
  await get("harbor-files").setValue("solution/solve.py");
  expect(value("harbor-content")).toBe(content);
  expect(view.text()).toContain(saved.digest);
});

it("输入变更后重启能看到失效原因，重新复核并确认重建使用旧摘要", async () => {
  await build();
  const first = (await api.getHarborTask(task.task_id))!;
  await click("task-replace-input");
  view.unmount();
  await open();
  expect(view.text()).toContain("重新");
  expect(view.find('[data-testid="harbor-export"]').exists()).toBe(false);
  await check();
  const generate = vi.spyOn(api, "buildHarborTask");
  await click("harbor-build");
  expect(generate).not.toHaveBeenCalled();
  await click("harbor-rebuild");
  const saved = await api.getTask(task.task_id);
  expect(generate.mock.calls[0][0]).toMatchObject({ version_id: saved.uses[0].version_id, previous_digest: first.digest });
  expect(get("harbor-files").text()).toContain("instruction.md");
});

it("未保存文件在切换目标前写入，保存失败时保留编辑并允许修正", async () => {
  await build();
  const original = value("harbor-content");
  await get("harbor-content").setValue(original + "\n标准答案");
  const work = view.get('[data-value="work"]');
  await work.trigger("click");
  await flushPromises();
  expect(view.text()).toContain("请移除");
  expect(value("harbor-content")).toContain("标准答案");
  await get("harbor-content").setValue(original + "\n请复核金额");
  await work.trigger("click");
  await flushPromises();
  expect(view.find('[data-testid="task-step-1"]').exists()).toBe(true);
  const saved = (await api.getHarborTask(task.task_id))!;
  expect(saved.files.find((file) => file.path === "instruction.md")?.content).toContain("请复核金额");
});

it("模型草稿经两次确认发送并人工核对，用户主动带入后才形成补充要求", async () => {
  await api.setModelPolicy("allowed");
  await api.saveModelService({ service_id: null, version: 0, name: "合成服务", model: "demo", protocol: "ollama",
    base_url: new URL("http:127.0.0.1:11434").href, purposes: ["compose"] });
  task = await api.saveTask(task, { title: "销售", instruction: "", approach: "", answer_text: "", uses: [], step: 1 });
  await open();
  await click("task-input");
  const send = vi.spyOn(api, "confirmModelSend");
  await click("model-open-compose");
  await get("model-credential").setValue("anonymous");
  await get("model-select").setValue(true);
  await click("model-prepare");
  expect(send).not.toHaveBeenCalled();
  await click("model-send");
  expect(send).toHaveBeenCalledOnce();
  await click("model-accept");
  expect(value("harbor-requirement")).toBe("");
  await get("ai-text").setValue("按客户名升序");
  await click("ai-confirm");
  await check();
  expect(value("harbor-requirement")).toBe("");
  await click("harbor-import-requirement");
  expect(value("harbor-requirement")).toBe("按客户名升序");
});
