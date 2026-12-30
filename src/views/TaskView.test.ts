import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia } from "pinia";
import App from "../App.vue";
import { resetTestEnv } from "../test-helpers";
import { useWizardStore } from "../stores/wizard";
import { useTasksStore } from "../stores/tasks";
import * as api from "../api";
import { __mock } from "../api/mock";

describe("离线任务草稿", () => {
  beforeEach(() => __mock.reset());

  it("新建、保存、重新打开，拒绝过期修订", async () => {
    expect(await api.listTasks()).toEqual([]);
    const draft = await api.createTask();
    const edit = { title: "订单", instruction: "", approach: "", answer_text: "", uses: [], step: 1 };
    const saved = await api.saveTask(draft, edit);
    expect((await api.getTask(draft.task_id)).title).toBe("订单");
    await expect(api.saveTask(draft, edit)).rejects.toMatchObject({ code: "TASK_CONFLICT" });
    await api.deleteTask(saved);
    expect(await api.listTasks()).toEqual([]);
  });
});

let app: ReturnType<typeof mount>;
afterEach(() => {
  app?.unmount();
  vi.restoreAllMocks();
});

async function click(name: string) {
  await app.get('[data-testid="' + name + '"]').trigger("click");
  await flushPromises();
}

async function newTask() {
  resetTestEnv();
  __mock.noSources(true);
  app = mount(App, { global: { plugins: [createPinia()] } });
  await flushPromises();
  await click("home-tasks");
  await click("task-new");
}

async function begin() {
  await newTask();
  await app.get('[aria-label="任务名称"]').setValue("按客户汇总订单");
  await click("task-input");
  await click("task-output");
  await click("task-next");
  await app.get('[aria-label="人工做法"]').setValue("按客户分组求和");
  await click("task-next");
}

it("没有会话和模型时从首页进入，保存文字答案，离开再恢复到上次步骤", async () => {
  await begin();
  await app.get('[aria-label="文字答案"]').setValue("20.00、10.00");
  await click("task-save");
  const [draft] = await api.listTasks();
  expect(draft).toMatchObject({ step: 3, approach: "按客户分组求和", answer_text: "20.00、10.00" });
  expect(draft.uses.map((u) => u.role)).toEqual(["input", "output"]);
  expect(window.location.hash).toBe("#view=task&id=" + draft.task_id);
  await click("nav-wizard");
  expect(useWizardStore().step).toBe(1);
  await click("nav-tasks");
  await click("task-open");
  expect((app.get('[aria-label="文字答案"]').element as HTMLTextAreaElement).value).toBe("20.00、10.00");
});

it("核定输出版本后可另传修正版并独立移除引用", async () => {
  await begin();
  await click("task-use-answer");
  await click("task-save");
  const [draft] = await api.listTasks();
  expect(draft.uses[2]).toEqual({ ...draft.uses[1], role: "answer" });
  await click("task-use-answer");
  await click("task-answer");
  const [updated] = await api.listTasks();
  expect(updated.versions).toHaveLength(3);
  expect(updated.uses[2]).toMatchObject({ file_name: "修正版.xlsx", role: "answer" });
  expect(updated.uses[2].version_id).not.toEqual(updated.uses[1].version_id);
});

it("缺项定位到对应步骤，保留可稍后补充的草稿", async () => {
  await newTask();
  await click("task-step-5");
  expect(app.get('[role="alert"]').text()).toContain("输入");
  await click("task-input");
  await click("task-output");
  await click("task-step-5");
  expect(app.get('[aria-current="step"]').text()).toContain("写做法");
  await app.get('[aria-label="人工做法"]').setValue("按客户求和");
  await click("task-step-5");
  expect(app.get('[aria-current="step"]').text()).toContain("定答案");
});

it("离开时保存最后的编辑，删除任务必须在弹窗中确认", async () => {
  await newTask();
  await app.get('[aria-label="任务名称"]').setValue("等客户确认");
  await click("nav-tasks");
  expect(app.text()).toContain("等客户确认");
  await click("task-delete");
  expect(app.get('[role="dialog"]').text()).toContain("等客户确认");
  await app.get('[role="dialog"]').trigger("keydown", { key: "Escape" });
  expect(await api.listTasks()).toHaveLength(1);
  await click("task-delete");
  await click("task-delete-confirm");
  expect(await api.listTasks()).toHaveLength(0);
});

it("更换已核定的输出后保留历史、文件来源和出包名，要求重选答案", async () => {
  await begin();
  await click("task-use-answer");
  await click("task-step-1");
  await app.get('[aria-label="输出文件出包名 1"]').setValue("结果.xlsx");
  await click("task-replace-output");
  expect(app.get('[aria-current="step"]').text()).toContain("定答案");
  expect(app.text()).toContain("重新选定");
  expect(app.text()).toContain("结果.xlsx");
  expect(app.text()).toContain("D:/MockHome/汇总.xlsx");
  const [draft] = await api.listTasks();
  expect(draft.versions).toHaveLength(3);
  expect(draft.versions[2].parent_id).toBe(draft.versions[1].version_id);
  expect(draft.answer_stale).toBe(true);
  expect(draft.uses).toHaveLength(2);
  await click("task-use-answer");
  await click("task-save");
  expect((await api.getTask(draft.task_id)).answer_stale).toBe(false);
});

it("修订冲突保留本地文字，用户可主动重新打开新修订", async () => {
  await newTask();
  const [draft] = await api.listTasks();
  await api.saveTask(draft, { title: "其他窗口", approach: "", instruction: "", answer_text: "", step: 1, uses: [] });
  await app.get('[aria-label="任务名称"]').setValue("当前窗口");
  await click("task-save");
  expect(app.get('[role="alert"]').text()).toContain("草稿已更新");
  await click("nav-tasks");
  expect((app.get('[aria-label="任务名称"]').element as HTMLInputElement).value).toBe("当前窗口");
  await click("task-reload");
  expect((app.get('[aria-label="任务名称"]').element as HTMLInputElement).value).toBe("其他窗口");
});

it("自动保存时只传人工字段和版本引用，保留写入期间的新输入", async () => {
  await newTask();
  const save = api.saveTask;
  const sent = vi.spyOn(api, "saveTask");
  let release!: () => void;
  const wait = new Promise<void>((resolve) => { release = resolve; });
  sent.mockImplementationOnce(async (task, edit) => {
    await wait;
    return save(task, edit);
  });
  const title = app.get('[aria-label="任务名称"]');
  await title.setValue("初稿");
  await vi.waitFor(() => expect(sent).toHaveBeenCalledOnce(), { timeout: 2000 });
  expect(sent.mock.calls[0][1]).toEqual({ title: "初稿", instruction: "", approach: "", answer_text: "", uses: [], step: 1 });
  await title.setValue("最新输入");
  release();
  await click("task-save");
  expect((await api.listTasks())[0].title).toBe("最新输入");
});

it("快速切换任务时较早的读取结果不会覆盖当前任务", async () => {
  await newTask();
  const [first] = await api.listTasks();
  const latest = await api.createTask();
  const store = useTasksStore();
  let finish!: () => void;
  const wait = new Promise<void>((resolve) => { finish = resolve; });
  vi.spyOn(api, "getTask").mockImplementationOnce(async () => {
    await wait;
    return first;
  });
  const pending = store.load(first.task_id);
  await flushPromises();
  await store.load(latest.task_id);
  finish();
  await pending;
  expect(store.task?.task_id).toBe(latest.task_id);
});

it("移除已核定输出时遇到并发输入，仍需重新选定答案", async () => {
  await begin();
  await click("task-use-answer");
  await click("task-step-1");
  const save = api.saveTask;
  let release!: () => void;
  const wait = new Promise<void>((resolve) => { release = resolve; });
  vi.spyOn(api, "saveTask").mockImplementationOnce(async (task, edit) => {
    await wait;
    return save(task, edit);
  });
  await click("task-remove-output");
  await app.get('[aria-label="任务名称"]').setValue("待补结果");
  release();
  await click("task-save");
  const [updated] = await api.listTasks();
  expect(updated.title).toBe("待补结果");
  expect(updated.uses.map((use) => use.role)).toEqual(["input"]);
  expect(updated.answer_stale).toBe(true);
});
