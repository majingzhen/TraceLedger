import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, expect, it, vi } from "vitest";
import * as api from "../../api";
import type { ModelPurpose, ModelResult, ModelSuggestion } from "../../api/types";
import { useTasksStore } from "../../stores/tasks";
import { resetTestEnv } from "../../test-helpers";
import TaskView from "../../views/TaskView.vue";
import ModelReview from "./ModelReview.vue";

let view: ReturnType<typeof mount>;
const selector = (name: string) => '[data-testid="model-' + name + '"]';
const get = (name: string) => view.get(selector(name));
const all = (name: string) => view.findAll(selector(name));
const select = (index: number, checked = true) => all("select")[index].setValue(checked);
const value = (name: string) => (get(name).element as HTMLInputElement).value;
const disabled = (name: string) => get(name).attributes("disabled") !== undefined;
async function click(name: string) {
  await get(name).trigger("click");
  await flushPromises();
}

afterEach(() => {
  view?.unmount();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function review() {
  resetTestEnv();
  const initial = await api.createTask();
  const task = await api.saveTask(initial, {
    step: 4, title: "订单核对", instruction: "星海银行 13800000000", approach: "🏠甲方和甲方", answer_text: "人工答案", uses: [],
  });
  view = mount(TaskView, { attachTo: document.body, props: { taskId: task.task_id }, global: { plugins: [createPinia()] } });
  await flushPromises();
  return task;
}

async function service(purpose: ModelPurpose = "redact", local = false) {
  await api.setModelPolicy("allowed");
  const { services } = await api.saveModelService({
    service_id: null, version: 0, name: "业务核对", model: "review-1", protocol: local ? "ollama" : "openai",
    base_url: new URL(local ? "http:127.0.0.1:11434" : "https:review.example.com/v1").href, purposes: [purpose],
  });
  const item = services[0];
  if (local) return item;
  await api.storeCredential({
    credential_id: null, service_id: item.service_id, service_version: item.version,
    purposes: [purpose], alias: "核对专用", session_only: true,
  }, "synthetic-model-test");
  return item;
}

async function openReview() {
  const task = await review();
  const item = await service();
  await click("open-redact");
  await get("credential").setValue((await api.listModelServices()).credentials[0].credential_id);
  return { task, item };
}

function result(status: ModelResult["status"], suggestions: ModelSuggestion[] = []): ModelResult {
  return { job_id: "demo", status, suggestions, candidates: [], drafts: [], sent: 1, total: 1, unknown: 0, error: null };
}

it("复核页的辅助入口默认纯手动，可保存更严的任务策略并排除纯人工字段", async () => {
  await review();
  await click("open-redact");
  expect(view.get('[role="dialog"]').text()).toContain("纯手动");
  expect(disabled("prepare")).toBe(true);
  await get("task-policy").setValue("local");
  await get("manual-approach").setValue(true);
  await click("save-policy");
  expect(useTasksStore().task).toMatchObject({ model_policy: "local", manual_fields: ["approach"] });
  await click("close");
  const ollama = await service("redact", true);
  await click("open-redact");
  expect(view.get('[role="dialog"]').text()).toContain("核验本机 Ollama");
  await click("close");
  await api.verifyLocalModel(ollama.service_id, ollama.version);
  await click("open-redact");
  expect(view.get('[role="dialog"]').text()).not.toContain("甲方和甲方");
  await select(0);
  expect(disabled("prepare")).toBe(true);
  await get("credential").setValue("anonymous");
  await select(1);
  await click("prepare");
  expect(view.text()).toContain("4 个核验请求");
  expect(view.text()).toContain("/api/status");
  expect(view.text()).toContain("/api/tags");
});

it("空选区本机先遮盖，确切显示接收方、编辑后正文和有序请求，返回和 Esc 撤销授权", async () => {
  const { item } = await openReview();
  const send = vi.spyOn(api, "confirmModelSend");
  const prepare = vi.spyOn(api, "prepareModelReview");
  const cancel = vi.spyOn(api, "cancelModelReview");
  expect(disabled("prepare")).toBe(true);
  expect(all("select").every((entry) => !(entry.element as HTMLInputElement).checked)).toBe(true);
  expect(get("recipient").text()).toContain(item.destination);
  expect((all("text")[1].element as HTMLTextAreaElement).value).toContain("[PHONE_1]");
  await select(1);
  await select(2);
  await all("text")[2].setValue("只保留甲方");
  await click("prepare");
  const preview = await prepare.mock.results[0].value;
  expect(all("request").map((el) => el.element.textContent)).toEqual(preview.requests);
  const dialog = view.get('[role="dialog"]');
  expect(dialog.text()).toContain("只保留甲方");
  expect(dialog.text()).toContain(item.destination);
  expect(dialog.text()).toContain("核对专用");
  expect(dialog.text()).toContain("有效至");
  expect(dialog.text()).not.toContain("人工答案");
  expect(dialog.text()).not.toContain("13800000000");
  expect(dialog.text()).not.toContain("synthetic-model-test");
  expect(document.activeElement).toBe(get("back").element);
  await get("send").trigger("keydown", { key: "Enter" });
  await click("back");
  expect(cancel).toHaveBeenCalledWith(preview.preview_id);
  await all("text")[2].setValue("再次修改");
  await click("prepare");
  const second = await prepare.mock.results[1].value;
  expect(second.preview_id).not.toBe(preview.preview_id);
  expect(dialog.text()).toContain("再次修改");
  await dialog.trigger("keydown", { key: "Escape" });
  expect(cancel).toHaveBeenCalledWith(second.preview_id);
  expect(send).not.toHaveBeenCalled();
  expect(view.find('[role="dialog"]').exists()).toBe(false);
});

it("双击仅发送预览 ID 一次，失败和未知段落留在本机，重试需重新确认两步", async () => {
  await openReview();
  const prepare = vi.spyOn(api, "prepareModelReview");
  const send = vi.spyOn(api, "confirmModelSend").mockImplementationOnce(async (id) => ({
    ...result("failed"), job_id: id, sent: 0, unknown: 1, error: { code: "MODEL_TIMEOUT", message: "请求超时" },
  }));
  await select(1);
  await click("prepare");
  const button = get("send");
  await Promise.all([button.trigger("click"), button.trigger("click")]);
  await flushPromises();
  expect(send.mock.calls).toEqual([[(await prepare.mock.results[0].value).preview_id]]);
  expect(view.text()).toContain("请求超时");
  expect(view.text()).toContain("结果未知 1");
  await click("retry");
  expect(all("send")).toHaveLength(0);
  await click("prepare");
  expect(send).toHaveBeenCalledTimes(1);
  expect(prepare).toHaveBeenCalledTimes(2);
});

it("运行中只轮询状态，可停止剩余请求并显示已发、未知和未发数", async () => {
  await openReview();
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const pending = { ...result("running"), total: 3 };
  vi.spyOn(api, "confirmModelSend").mockImplementation(async (job_id) => ({ ...pending, job_id }));
  const poll = vi.spyOn(api, "getModelResult").mockImplementation(async (job_id) => ({ ...pending, job_id }));
  const cancel = vi.spyOn(api, "cancelModelReview").mockResolvedValue(true);
  await select(0);
  await click("prepare");
  await click("send");
  await vi.advanceTimersByTimeAsync(500);
  expect(poll).toHaveBeenCalled();
  poll.mockImplementation(async (job_id) => ({ ...pending, job_id, status: "cancelled" }));
  await click("stop");
  expect(cancel).toHaveBeenCalledOnce();
  expect(view.text()).toMatch(/已发.*1.*结果未知 0.*未发.*2/);
  expect(view.text()).toContain("已取消");
  const count = poll.mock.calls.length;
  await vi.advanceTimersByTimeAsync(1000);
  expect(poll).toHaveBeenCalledTimes(count);
});

it("拒绝未勾选或不匹配的文字，重复内容手选位置后编辑采用、复查并撤销", async () => {
  const { task } = await openReview();
  const apply = vi.spyOn(api, "applyReview");
  const report = vi.spyOn(api, "reviewMaterials");
  const prepare = vi.spyOn(api, "prepareModelReview");
  await select(2);
  await click("prepare");
  const hit = { segment_id: prepare.mock.calls[0][1].segments[0].segment_id, original: "甲方", replacement: "客户", reason: "可识别简称" };
  vi.spyOn(api, "confirmModelSend").mockImplementation(async (job_id) => ({
    ...result("succeeded", [hit, { ...hit, segment_id: "omitted" }, { ...hit, original: "不存在" }]), job_id,
  }));
  await click("send");
  expect(all("apply")).toHaveLength(1);
  expect(view.text()).toContain("可识别简称");
  expect(apply).not.toHaveBeenCalled();
  expect(disabled("apply")).toBe(true);
  await get("position").setValue(String("🏠甲方和".length));
  await get("replacement").setValue("客户乙");
  await click("apply");
  expect(apply.mock.calls[0][2]).toEqual({ kind: "manual", document_id: "approach", before: "🏠甲方和", selected: "甲方", replacement: "客户乙", all: false });
  expect(report.mock.calls.at(-1)?.[0].revision).toBe(task.revision + 1);
  expect(view.text()).toContain("已采用");
  await click("undo");
  expect(apply.mock.calls[1][2]).toEqual({ kind: "undo" });
  expect((await api.getTask(task.task_id)).approach).toBe("🏠甲方和甲方");
});

it.each([
  { source_text: null, source_start: 0, text: "甲方", editable: false },
  { source_text: "甲方和甲方", source_start: 2, text: "甲方", editable: false },
  { source_text: "甲方", source_start: 5, text: "甲方", editable: true },
])("只允许定位到所选片段内部的候选 $source_text", async ({ source_text, source_start, text, editable }) => {
  await review();
  await service();
  const scope = api.getModelScope;
  vi.spyOn(api, "getModelScope").mockImplementation(async (...args) => {
    const data = await scope(...args);
    Object.assign(data.segments[2], { source_text, source_start, text });
    return data;
  });
  const apply = vi.spyOn(api, "applyReview");
  const prepare = vi.spyOn(api, "prepareModelReview");
  await click("open-redact");
  await get("credential").setValue((await api.listModelServices()).credentials[0].credential_id);
  await select(2);
  await click("prepare");
  expect(prepare.mock.calls[0][1].segments[0]).toEqual({ segment_id: "approach", text });
  await click("send");
  expect(view.text()).toContain("可能识别客户");
  expect(all("position")).toHaveLength(0);
  if (editable) {
    await click("apply");
    expect(apply.mock.calls[0][2]).toMatchObject({ kind: "manual", before: "🏠甲方和", selected: "甲方" });
  } else {
    expect(all("apply")).toHaveLength(0);
    expect(view.text()).toContain("手动核对位置");
  }
});

it("修改后再次本机掩盖，过期预览自动退回第一步并失效", async () => {
  await openReview();
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
  const cancel = vi.spyOn(api, "cancelModelReview");
  const send = vi.spyOn(api, "confirmModelSend");
  await select(1);
  await all("text")[1].setValue("客户 13900000001");
  await click("prepare");
  expect(view.get('[role="dialog"]').text()).toContain("客户 [PHONE_2]");
  expect(view.get('[role="dialog"]').text()).not.toContain("13900000001");
  await vi.advanceTimersByTimeAsync(301000);
  expect(all("send")).toHaveLength(0);
  expect(cancel).toHaveBeenCalledOnce();
  expect(send).not.toHaveBeenCalled();
});

it("已有预览时修改任务，旧授权立即失效", async () => {
  await openReview();
  const cancel = vi.spyOn(api, "cancelModelReview");
  await select(0);
  await click("prepare");
  useTasksStore().draft.title = "人工改动";
  await flushPromises();
  expect(cancel).toHaveBeenCalledOnce();
  expect(all("send")).toHaveLength(0);
  await useTasksStore().save();
});

it("确认范围期间关闭弹窗，后返回的预览也会撤销", async () => {
  await openReview();
  const cancel = vi.spyOn(api, "cancelModelReview");
  const prepare = api.prepareModelReview;
  let finish!: () => void;
  const wait = new Promise<void>((resolve) => { finish = resolve; });
  vi.spyOn(api, "prepareModelReview").mockImplementation(async (...args) => {
    await wait;
    return prepare(...args);
  });
  await select(2);
  await click("prepare");
  await click("close");
  finish();
  await flushPromises();
  expect(cancel).toHaveBeenCalledOnce();
  expect(all("send")).toHaveLength(0);
});

it("单列保留重复、空行、引号、单元格内换行与取消选中行，只复制已采用的结果", async () => {
  await openReview();
  const prepare = vi.spyOn(api, "prepareModelReview");
  const copy = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
  await get("paste").setValue('甲方\n\n"甲方""组\n备注"\n甲方');
  await get("first-row").setValue("8");
  await click("mask");
  const rows = all("pasted");
  expect(rows.map((row) => row.text())).toEqual([expect.stringContaining("第 8 行"), expect.stringContaining("第 10 行"), expect.stringContaining("第 11 行")]);
  for (const row of rows) await row.get(selector("select")).setValue(true);
  await rows[0].get(selector("select")).setValue(false);
  await click("prepare");
  const input = prepare.mock.calls[0][1];
  expect(input.segments.map((item) => item.text)).toEqual(['甲方"组\n备注', '甲方']);
  vi.spyOn(api, "confirmModelSend").mockImplementation(async (job_id) => ({
    ...result("succeeded", input.segments.map(({ segment_id }) => ({ segment_id, original: "甲方", replacement: "客户", reason: "名称" }))), job_id,
  }));
  await click("send");
  expect(disabled("copy")).toBe(true);
  await click("apply");
  await click("ignore");
  await click("copy");
  expect(copy).toHaveBeenCalledWith('甲方\n\n"客户""组\n备注"\n甲方');
});

it("单列结构不确定时显示逐条建议限制，修改粘贴区后须重新本机遮盖", async () => {
  await openReview();
  await get("paste").setValue("名称\t电话\n甲方\t13800000000");
  await click("mask");
  expect(view.text()).toContain("仅提供逐条建议");
  expect(all("copy")).toHaveLength(0);
  await all("pasted")[0].get(selector("select")).setValue(true);
  await get("paste").setValue("新的一列");
  expect(disabled("prepare")).toBe(true);
  expect(value("paste")).toBe("新的一列");
});

it.each(["analyze", "compose"] as const)("%s 允许无会话材料，候选包含来源，拒绝不写入，采纳只进入待核对区", async (purpose) => {
  resetTestEnv();
  const initial = await api.createTask();
  const original = await api.saveTask(initial, {
    step: 1, title: "人工原文", instruction: "整理订单", approach: "", answer_text: "", uses: [],
  });
  await service(purpose);
  const pinia = createPinia();
  setActivePinia(pinia);
  await useTasksStore().load(original.task_id);
  view = mount(ModelReview, { props: { purpose }, global: { plugins: [pinia] } });
  const confirm = vi.spyOn(api, "confirmModelSend");
  const accept = vi.spyOn(api, "acceptModelSuggestion");
  for (const action of ["reject", "accept"]) {
    await click("open-" + purpose);
    await get("credential").setValue((await api.listModelServices()).credentials[0].credential_id);
    await select(0);
    await select(1);
    await click("prepare");
    expect(all("request")).toHaveLength(1);
    expect(view.text()).toContain("人工原文");
    expect(view.text()).toContain("整理订单");
    await click("send");
    expect(view.text()).toContain("来源");
    expect(view.text()).toContain("任务说明");
    await click(action);
    if (action === "reject") {
      expect(accept).not.toHaveBeenCalled();
      expect(await api.getTask(original.task_id)).toEqual(original);
      await click("close");
    }
  }
  expect(confirm).toHaveBeenCalledTimes(2);
  expect(accept).toHaveBeenCalledOnce();
  const updated = await api.getTask(original.task_id);
  expect(updated.title).toBe("人工原文");
  expect(updated.instruction).toBe("整理订单");
  expect(updated.ai_drafts).toHaveLength(1);
});
