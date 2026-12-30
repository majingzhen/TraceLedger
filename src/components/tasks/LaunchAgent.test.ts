import { flushPromises, mount } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as api from "../../api";
import type { CaptureStatus, DeliveryPreview, Task } from "../../api/types";
import { resetTestEnv } from "../../test-helpers";
import TaskView from "../../views/TaskView.vue";

let app: ReturnType<typeof mount>;
let task: Task;
const pinia = createPinia();
const instruction = "按客户汇总订单，输出到汇总.xlsx";
const baseUrl = "https://example.com/v1";

beforeEach(async () => {
  resetTestEnv();
  task = await api.createTask();
});
afterEach(() => {
  app?.unmount();
  vi.restoreAllMocks();
});

function get(name: string) {
  return app.get('[data-testid="' + name + '"]');
}

async function click(name: string) {
  await get(name).trigger("click");
  await flushPromises();
}

async function open() {
  app = mount(TaskView, { global: { plugins: [pinia] }, props: { taskId: task.task_id } });
  await flushPromises();
  const button = app.find('[data-value="capture"]');
  expect(button.exists()).toBe(true);
  await button.trigger("click");
  await flushPromises();
}

async function configure(purpose: "capture" | "evaluate" = "capture") {
  await api.setModelPolicy("allowed");
  const settings = await api.saveModelService({
    service_id: null, version: 0, name: purpose === "capture" ? "正式运行" : "试验服务",
    protocol: "openai", model: "gpt-4o-mini", base_url: baseUrl, purposes: [purpose],
  });
  const { service_id, version } = settings.services.at(-1)!;
  const saved = await api.storeCredential({
    service_id, service_version: version, purposes: [purpose], alias: purpose === "capture" ? "甲方" : "试验",
    credential_id: null, session_only: true,
  }, "synthetic-value");
  return saved.credentials.at(-1)!;
}

it("未开放服务或客户端不可用时说明原因，禁止启动", async () => {
  await open();
  expect(app.text()).toContain("纯手动");
  expect(get("capture-start").attributes("disabled")).toBeDefined();
  const capabilities = await api.getAgentCapabilities();
  vi.spyOn(api, "getAgentCapabilities").mockResolvedValue(capabilities.map((agent) => ({
    ...agent, automatic: false, reason: "未找到此版本的可执行文件",
  })));
  await click("capture-refresh");
  expect(app.text()).toContain("未找到此版本的可执行文件");
  expect(get("capture-start").attributes("disabled")).toBeDefined();
});

it("仅选采集凭据，保存正式需求后单次启动，可取消并以新 ID 从冻结输入重跑", async () => {
  const credential = await configure();
  await configure("evaluate");
  await open();
  const start = vi.spyOn(api, "startCapture");
  await get("capture-instruction").setValue(instruction);
  await click("task-input");
  expect(get("capture-credential").text()).toContain("甲方");
  expect(get("capture-credential").text()).not.toContain("试验");
  expect(app.text()).toContain(baseUrl + "/responses");
  expect(app.text()).toContain("自动拒绝");
  expect(app.text()).toContain("codex-answer.md");
  expect(get("capture-start").attributes("disabled")).toBeDefined();
  await get("capture-authorize").setValue(true);
  const path = get("capture-workspace").text();
  await Promise.all([get("capture-start").trigger("click"), get("capture-start").trigger("click")]);
  await flushPromises();
  expect(start).toHaveBeenCalledOnce();
  const [request] = start.mock.calls[0];
  const saved = await api.getTask(task.task_id);
  expect(saved.instruction).toBe(instruction);
  expect(request).toEqual({
    task_id: task.task_id, revision: saved.revision, agent_id: "codex", model: "gpt-4o-mini",
    service_id: credential.service_id, service_version: credential.service_version, credential_id: credential.credential_id,
    attempt_id: expect.stringMatching(/^[0-9a-f-]{36}$/), source_dir: null, source_digest: null, rerun_from: null,
  });
  expect(path).toContain(request.attempt_id);
  await click("capture-cancel");
  expect(app.text()).toContain("已取消");
  expect(get("capture-start").text()).toContain("从原始输入重跑");
  expect(get("capture-start").attributes("disabled")).toBeDefined();
  await get("capture-authorize").setValue(true);
  await click("capture-start");
  const [retry] = start.mock.calls[1];
  expect(retry.attempt_id).not.toBe(request.attempt_id);
  expect(retry.rerun_from).toBe(request.attempt_id);
});

it("目录副本展示纳入与排除文件和已有 Git 改动，更换来源后重新核对摘要", async () => {
  await configure();
  await open();
  const preview = vi.spyOn(api, "previewCaptureSource");
  const start = vi.spyOn(api, "startCapture");
  await get("capture-instruction").setValue(instruction);
  await click("task-save");
  await get("capture-authorize").setValue(true);
  await click("capture-source");
  const source = await preview.mock.results[0].value;
  for (const file of [...source.files, ...source.excluded, source.git_status]) expect(app.text()).toContain(file);
  expect(get("capture-start").attributes("disabled")).toBeDefined();
  await get("capture-authorize").setValue(true);
  await click("capture-start");
  expect(start.mock.calls[0][0]).toMatchObject({ source_dir: preview.mock.calls[0][1], source_digest: source.digest });
  await click("capture-refresh");
  await click("capture-refresh");
  expect(get("native-content").text()).toContain(instruction);
  await get("native-reviewed").setValue(true);
  await click("capture-confirm");
  expect(get("delivery-entries").text()).not.toContain("changes.patch");
  expect(get("delivery-entries").text()).toContain("output/codex-answer.md");
  await get("capture-require-patch").setValue(true);
  expect((get("capture-include-patch").element as HTMLInputElement).checked).toBe(true);
  expect(get("capture-include-patch").attributes("disabled")).toBeDefined();
  await get("capture-require-output").setValue(false);
  await get("capture-include-output").setValue(false);
  await click("delivery-preview");
  expect(get("delivery-entries").text()).toContain("changes.patch");
  expect(get("delivery-entries").text()).not.toContain("output/codex-answer.md");
});

it("从运行恢复到全量只读复核，目录和 ZIP 按本次模板逐个确认人工项，单独恢复导出", async () => {
  await configure();
  await open();
  const launch = vi.spyOn(api, "startCapture");
  const preview = vi.spyOn(api, "previewCaptureDelivery");
  const start = vi.spyOn(api, "startDelivery");
  await get("capture-instruction").setValue(instruction);
  await click("task-input");
  await get("capture-authorize").setValue(true);
  await click("capture-start");
  app.unmount();
  await open();
  await vi.waitFor(() => expect(app.find('[data-testid="native-content"]').exists()).toBe(true), { timeout: 3500 });
  expect(launch).toHaveBeenCalledOnce();
  const run = await api.getCaptureStatus(task.task_id);
  expect(get("native-content").element.textContent).toBe(run!.trace!.content);
  expect(app.text()).toContain(run!.trace!.sha256);
  expect(app.text()).toContain("codex-answer.md");
  const openPath = vi.spyOn(api, "openLocalPath").mockResolvedValue();
  await click("capture-baseline");
  expect(openPath).toHaveBeenCalledWith(run!.workspace.replace(/work$/, "before"));
  expect(get("capture-confirm").attributes("disabled")).toBeDefined();
  await get("native-reviewed").setValue(true);
  await click("capture-confirm");
  expect(get("delivery-entries").text()).toContain("native/");
  expect(get("delivery-entries").text()).toContain("changes.json");
  expect(get("delivery-entries").text()).not.toContain("input/");
  await get("capture-include-input").setValue(true);
  expect(app.find('[data-testid="delivery-entries"]').exists()).toBe(false);
  await app.get('[data-value="zip"]').trigger("click");
  await click("delivery-preview");
  const locked: DeliveryPreview = await preview.mock.results.at(-1)!.value;
  expect(locked.format).toBe("zip");
  expect(get("delivery-entries").text()).toContain("input/订单.xlsx");
  await click("delivery-dir");
  const manual = locked.entries.filter((item) => item.manual).map((item) => item.path);
  expect(manual.length).toBeGreaterThan(1);
  for (const box of app.findAll('[data-testid="capture-manual"]')) {
    expect(get("delivery-start").attributes("disabled")).toBeDefined();
    await box.setValue(true);
  }
  await click("delivery-start");
  expect(start).toHaveBeenCalledWith(locked.job_id, expect.any(String), manual);
  app.unmount();
  await open();
  await vi.waitFor(() => expect(app.text()).toContain("导出成功"), { timeout: 2500 });
  expect(get("delivery-locked").text()).toContain(".zip");
  expect(start).toHaveBeenCalledOnce();
});

function status(status: CaptureStatus["status"]): CaptureStatus {
  return {
    task_id: task.task_id, revision: task.revision, attempt_id: crypto.randomUUID(), status,
    version: "0.180.0", agent_id: "codex", destination: baseUrl + "/responses", model: "gpt-4o-mini",
    source_dir: null, git_status: null, workspace: "D:/MockHome/work", error: null,
    candidates: [], diff: null, trace: null,
  };
}

it("多个候选必须指定本轮 ID，原件受阻后展示原因并支持重跑", async () => {
  const run = status("collecting");
  run.candidates = ["a", "b"].map((name) => ({ candidate_id: name, name: name + ".jsonl" }));
  const blocked = { ...run, status: "blocked" as const, candidates: [], error: { code: "NATIVE_TRACE_BLOCKED", message: "检出凭据，请重新采集" } };
  vi.spyOn(api, "getCaptureStatus").mockResolvedValue(run);
  const finish = vi.spyOn(api, "finishCapture").mockResolvedValue(blocked);
  await open();
  expect(get("capture-collect").attributes("disabled")).toBeDefined();
  await get("capture-candidate").setValue("b");
  await click("capture-collect");
  expect(finish).toHaveBeenCalledWith(task.task_id, run.attempt_id, "collect", "b");
  expect(app.text()).toContain("检出凭据");
  expect(get("capture-start").text()).toContain("重跑");
  expect(app.find('[data-testid="delivery-start"]').exists()).toBe(false);
});

it("旧采集对应的任务已更新时阻止复用交付资格", async () => {
  const old = status("ready");
  old.revision--;
  vi.spyOn(api, "getCaptureStatus").mockResolvedValue(old);
  await open();
  expect(app.text()).toContain("任务已更新");
  expect(app.find('[data-testid="delivery-start"]').exists()).toBe(false);
  expect(get("capture-start").text()).toContain("重新采集");
});

it("同名多个模型必须主动选择接收方，最新选择或需求变化时撤销原授权", async () => {
  const first = await configure();
  const second = await configure();
  await open();
  await get("capture-instruction").setValue(instruction);
  await get("capture-service").setValue(first.service_id);
  await get("capture-authorize").setValue(true);
  expect(get("capture-start").attributes("disabled")).toBeUndefined();
  await get("capture-service").setValue(second.service_id);
  expect(get("capture-start").attributes("disabled")).toBeDefined();
  await get("capture-authorize").setValue(true);
  await get("capture-instruction").setValue("新需求");
  expect(get("capture-start").attributes("disabled")).toBeDefined();
  await get("capture-authorize").setValue(true);
  expect(get("capture-start").attributes("disabled")).toBeUndefined();
  const start = vi.spyOn(api, "startCapture");
  await click("capture-start");
  expect(start).toHaveBeenCalledOnce();
  expect(start.mock.calls[0][0]).toMatchObject({ service_id: second.service_id, credential_id: second.credential_id });
});
