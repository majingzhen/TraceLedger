import { mount, flushPromises } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, expect, it, vi } from "vitest";
import App from "../../App.vue";
import { resetTestEnv } from "../../test-helpers";
import * as api from "../../api";
import { useWizardStore } from "../../stores/wizard";

let app: ReturnType<typeof mount>;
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

async function openPreview(title = "按客户汇总") {
  resetTestEnv("#view=tasks");
  app = mount(App, { global: { plugins: [createPinia()] } });
  await flushPromises();
  await click("task-new");
  await app.get('[aria-label="任务名称"]').setValue(title);
  await click("task-input");
  await click("task-output");
  await click("task-next");
  await app.get('[aria-label="人工做法"]').setValue("按客户求和");
  await click("task-next");
  await click("task-use-answer");
  await click("task-next");
  if (title.includes("星海银行")) {
    await get("review-all").setValue(true);
    await click("review-replace");
  }
  for (const checkbox of app.findAll('[data-testid="review-manual-check"]')) await checkbox.setValue(true);
  await get("review-business").setValue(true);
  await click("review-confirm");
  await click("task-next");
}

it("使用处理后的标题生成目录预览，改为 ZIP 后重新锁定清单并导出，成功后可打开路径", async () => {
  const open = vi.spyOn(api, "openLocalPath").mockResolvedValue(undefined);
  await openPreview("星海银行汇总");
  const name = get("delivery-name");
  expect((name.element as HTMLInputElement).value).toBe("[CLIENT_1]汇总");
  const [task] = await api.listTasks();
  expect(task.step).toBe(5);
  const list = get("delivery-entries").text();
  for (const item of ["input/订单.xlsx", "output/汇总.xlsx", "approach.md", "answer.md", "按客户求和", "人工核对", "文本检查"]) {
    expect(list).toContain(item);
  }
  for (const file of task.versions) {
    expect(list).toContain(file.version_id);
    expect(list).toContain(file.sha256);
  }
  await name.setValue("sales-summary");
  await app.get('[data-value="zip"]').trigger("click");
  expect(app.find('[data-testid="delivery-entries"]').exists()).toBe(false);
  await click("delivery-preview");
  expect(get("delivery-locked").text()).toContain("sales-summary.zip");
  expect(get("delivery-start").attributes("disabled")).toBeDefined();
  await click("delivery-dir");
  await click("delivery-start");
  expect(get("delivery-progress").text()).toContain("4");
  await vi.waitFor(() => expect(app.text()).toContain("导出成功"), { timeout: 2500 });
  await click("delivery-open");
  expect(open).toHaveBeenCalledWith(expect.stringMatching(/sales-summary\.zip$/));
  expect(useWizardStore().step).toBe(1);
  expect(useWizardStore().outDir).toBeNull();
});

it("命名不合法时定位包名，修改后允许预览，取消后可重新预览", async () => {
  await openPreview("客户:统计");
  expect(app.get('[role="alert"]').text()).toContain("包名");
  expect(get("delivery-preview").attributes("disabled")).toBeDefined();
  for (const reserved of ["COM1 .txt", "AUX.pdf", "LPT³", "CONOUT$", "订单."]) {
    await get("delivery-name").setValue(reserved);
    expect(get("delivery-preview").attributes("disabled"), reserved).toBeDefined();
  }
  await get("delivery-name").setValue("有效名称");
  await click("delivery-preview");
  await click("delivery-dir");
  await click("delivery-start");
  await click("delivery-cancel");
  await vi.waitFor(() => expect(app.text()).toContain("已取消"));
  await click("delivery-preview");
  expect(get("delivery-start").attributes("disabled")).toBeUndefined();
});

it("导出失败后重试生成新预览，保留目标目录", async () => {
  const preview = vi.spyOn(api, "previewDelivery");
  await openPreview();
  await click("delivery-dir");
  const first = await preview.mock.results[0].value;
  vi.spyOn(api, "startDelivery").mockResolvedValueOnce({
    job_id: first.job_id, status: "failed", done: 0, total: 4, path: null, error: { code: "IO", message: "磁盘空间不足" },
  });
  await click("delivery-start");
  expect(app.text()).toContain("磁盘空间不足");
  await click("delivery-preview");
  const second = await preview.mock.results[1].value;
  expect(second.job_id).not.toBe(first.job_id);
  expect(get("delivery-start").attributes("disabled")).toBeUndefined();
});

it("离开后按任务找回进行中的作业，可继续查看结果", async () => {
  await openPreview();
  const start = vi.spyOn(api, "startDelivery");
  await click("delivery-dir");
  await click("delivery-start");
  await click("nav-wizard");
  expect(get("view-wizard").text()).toContain("导出脱敏数据包");
  await click("nav-tasks");
  await click("task-open");
  await vi.waitFor(() => expect(app.text()).toContain("导出成功"), { timeout: 2500 });
  expect(start).toHaveBeenCalledTimes(1);
});

it("读取预览期间离开页面，较晚的错误不会写入另一个任务", async () => {
  let fail!: () => void;
  const pending = new Promise<never>((_, reject) => {
    fail = () => reject({ code: "TASK_CONFLICT", message: "旧任务冲突" });
  });
  vi.spyOn(api, "previewDelivery").mockReturnValueOnce(pending);
  await openPreview();
  await click("nav-tasks");
  await click("task-new");
  fail();
  await flushPromises();
  expect(app.text()).not.toContain("旧任务冲突");
});
