import { flushPromises, mount } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as api from "../../api";
import type { HarborProbe, HarborRun, Task } from "../../api/types";
import { resetTestEnv } from "../../test-helpers";
import TaskView from "../../views/TaskView.vue";

let view: ReturnType<typeof mount>;
let task: Task;
const get = (name: string) => view.get('[data-testid="' + name + '"]');
const disabled = (name: string) => get(name).attributes("disabled") !== undefined;
const probe: HarborProbe = { available: true, version: "0.32.0", image: "sha256:abc", docker: "linux 29", reason: null };

beforeEach(async () => {
  resetTestEnv();
  task = await api.importMaterial(await api.createTask(), "D:/MockHome/订单.xlsx", "input");
  const report = await api.reviewMaterials(task);
  task = await api.applyReview(task, report.scope_id, {
    kind: "confirm", version_ids: [task.versions[0].version_id], business_checked: true,
  });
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

async function build() {
  await open();
  await click("harbor-build");
  return (await api.getHarborTask(task.task_id))!;
}

it("缺少 Docker 时保留未验证标记，可导出 ZIP 并打开，恢复环境后重新探测", async () => {
  await open();
  vi.spyOn(api, "probeHarbor").mockResolvedValueOnce({ ...probe, available: false, reason: "请启动 Docker Desktop" });
  await click("harbor-build");
  const draft = (await api.getHarborTask(task.task_id))!;
  expect(view.text()).toContain("请启动 Docker Desktop");
  expect(disabled("harbor-check")).toBe(true);
  expect(get("harbor-state").text()).toContain("未验证");
  const save = vi.spyOn(api, "exportHarborTask");
  const openPath = vi.spyOn(api, "openLocalPath").mockResolvedValue();
  await view.get('[data-value="zip"]').trigger("click");
  await click("harbor-export");
  expect(save).toHaveBeenCalledWith(task.task_id, draft.digest, expect.any(String), "zip");
  await click("harbor-open");
  expect(openPath).toHaveBeenCalledWith(expect.stringContaining("sales-summary-未验证.zip"));
  await click("harbor-refresh");
  expect(disabled("harbor-check")).toBe(false);
});

it("只启动一次，关闭任务再打开找回正在执行的作业，能取消并重试", async () => {
  const draft = await build();
  const start = vi.spyOn(api, "startHarborCheck");
  const cancel = vi.spyOn(api, "cancelHarborCheck");
  const current = await api.probeHarbor();
  await Promise.all([get("harbor-check").trigger("click"), get("harbor-check").trigger("click")]);
  await flushPromises();
  expect(start).toHaveBeenCalledOnce();
  expect(start).toHaveBeenCalledWith(task.task_id, draft.digest, current.image);
  view.unmount();
  await open();
  expect(view.text()).toContain("关闭应用前请等待完成或取消运行");
  expect(await api.harborActive()).toBe(true);
  await click("harbor-cancel");
  expect(cancel).toHaveBeenCalledWith(task.task_id, (await start.mock.results[0].value).job_id);
  expect(view.text()).toContain("已取消");
  expect(await api.harborActive()).toBe(false);
  await click("harbor-check");
  expect(start).toHaveBeenCalledTimes(2);
  await vi.waitFor(() => expect(get("harbor-state").text()).toContain("验证通过"), { timeout: 4000 });
  expect(get("harbor-history").text()).toContain("金额互换");
  expect(get("harbor-history").text()).toMatch(/Oracle.*1.*NOP.*0/);
});

it("试跑仅开放专用评测凭据，0 分有效，任务验证状态独立，改脚本后需重新验证", async () => {
  await api.setModelPolicy("allowed");
  const { services } = await api.saveModelService({
    service_id: null, version: 0, name: "评测", model: "gpt-4o-mini", protocol: "openai",
    base_url: "https://example.com/v1", purposes: ["evaluate", "compose"],
  });
  const credential = { credential_id: null, session_only: true, service_id: services[0].service_id, service_version: 1 };
  await api.storeCredential({ ...credential, alias: "多用途", purposes: ["evaluate", "compose"] }, "demo-mixed");
  const settings = await api.storeCredential({ ...credential, alias: "仅评测", purposes: ["evaluate"] }, "demo-eval");
  const draft = await build();
  const evaluate = vi.spyOn(api, "startHarborEvaluation");
  expect(disabled("harbor-evaluate")).toBe(true);
  expect(get("evaluate-credential").text()).not.toContain("多用途");
  expect(view.text()).toContain(services[0].destination);
  expect(view.text()).toContain("12 轮");
  await click("harbor-check");
  await vi.waitFor(() => expect(disabled("harbor-evaluate")).toBe(false), { timeout: 4000 });
  await click("harbor-evaluate");
  expect(evaluate).toHaveBeenCalledWith({
    task_id: task.task_id, digest: draft.digest, image: (await api.probeHarbor()).image, agent_id: "terminus-2",
    service_id: services[0].service_id, service_version: 1, model: services[0].model,
    credential_id: settings.credentials[1].credential_id,
  });
  await vi.waitFor(() => expect(get("harbor-history").text()).toMatch(/试跑完成.*得分 0/), { timeout: 4000 });
  expect(get("harbor-state").text()).toContain("验证通过");
  await get("harbor-files").setValue("solution/solve.py");
  await get("harbor-content").setValue("print('updated')");
  await click("harbor-save");
  expect(get("harbor-state").text()).toContain("需重新验证");
  expect(disabled("harbor-evaluate")).toBe(true);
});

it("新验证失败优先于旧成功结果，变更镜像使旧结论失效，运行异常不显示为有效零分", async () => {
  const draft = await build();
  const old: HarborRun = {
    task_id: task.task_id, job_id: "a", digest: draft.digest, image: probe.image, version: probe.version,
    started_at: new Date().toISOString(), duration_ms: 1000, directory: "D:/MockHome/job-a", stage: "wrong",
    status: "passed", evaluation: false, model: null, destination: null, error: null, trials: [],
  };
  const failed: HarborRun = { ...old, job_id: "b", stage: "oracle", status: "failed",
    error: { code: "HARBOR_FAILED", message: "参考解法执行异常" } };
  vi.spyOn(api, "probeHarbor").mockResolvedValue(probe);
  const history = vi.spyOn(api, "getHarborResult").mockResolvedValue([failed, old]);
  await click("harbor-refresh");
  expect(get("harbor-state").text()).toContain("验证失败");
  expect(view.text()).toContain("参考解法执行异常");
  expect(get("harbor-history").text()).not.toContain("得分 0");
  history.mockResolvedValue([{ ...old, image: "sha256:previous" }]);
  await click("harbor-refresh");
  expect(get("harbor-state").text()).toContain("需重新验证");
  expect(get("harbor-history").text()).toContain("需重新验证");
});
