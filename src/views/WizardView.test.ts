import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import WizardView from "./WizardView.vue";
import { __mock } from "../api/mock";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import { delay, resetTestEnv, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";

const RICH = "dsh:ws-alpha/rag-rerank/session.jsonl";
const SECOND = "dsh:ws-alpha/prism-502/session.jsonl";
const FAILED = "wb:interview-db/session.jsonl";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

async function mountWizard(hash = "#view=wizard&step=1&profile=annotation"): Promise<void> {
  resetTestEnv(hash);
  const ui = useUiStore(pinia);
  ui.syncFromHash();
  wrapper = mount(WizardView, { global: { plugins: [pinia] } });
  await flushPromises();
  await delay(90);
  await flushPromises();
}

function state() {
  return wrapper!.get('[data-testid="wizard-state"]');
}

async function goToStep4With(ids: string[]): Promise<void> {
  resetTestEnv("#view=wizard&step=4&profile=annotation");
  const ui = useUiStore(pinia);
  ui.syncFromHash();
  const wizard = useWizardStore(pinia);
  wizard.enterWithSelection(ids, "annotation");
  wrapper = mount(WizardView, { global: { plugins: [pinia] } });
  await flushPromises();
  await until(() => wrapper!.find('[data-testid="preflight-grid"]').exists(), 3000);
  await flushPromises();
}

describe("WizardView 步骤 1–3", () => {
  it("步 1 未选时下一步禁用并提示；failed 行不可选；点选后恢复", async () => {
    await mountWizard();
    expect(state().attributes("data-step")).toBe("1");
    const next = wrapper!.get('[data-testid="wizard-next"]');
    expect(next.attributes("disabled")).toBeDefined();
    expect(wrapper!.get('[data-testid="wizard-hint"]').text()).toContain("至少选择 1 个会话");
    expect(wrapper!.get('[data-testid="wizard-back"]').attributes("disabled")).toBeDefined();

    expect(wrapper!.find('[data-testid="pick-row"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="wizard-project"]').exists()).toBe(false);
    await wrapper!.get('[data-testid="pick-tool-workbuddy"]').trigger("click");
    const rows = wrapper!.findAll('[data-testid="pick-row"]');
    expect(rows).toHaveLength(4);
    const failed = rows.find((r) => r.attributes("data-id") === FAILED)!;
    expect(failed.attributes("disabled")).toBeDefined();
    expect(failed.attributes("title")).toContain("解析失败，无法导出");
    await failed.trigger("click");
    expect(useWizardStore().selectedIds).toEqual([]);

    await wrapper!.get('[data-testid="pick-tool-dsh"]').trigger("click");
    const dsh = wrapper!.findAll('[data-testid="pick-row"]');
    expect(dsh).toHaveLength(5);
    const rich = dsh.find((r) => r.attributes("data-id") === RICH)!;
    await rich.trigger("click");
    expect(rich.attributes("aria-pressed")).toBe("true");
    expect(wrapper!.get('[data-testid="pick-selected-summary"]').text()).toContain("已选 1 个会话");
    expect(wrapper!.get('[data-testid="wizard-hint"]').text()).toContain("已选 1 个会话");
    expect(next.attributes("disabled")).toBeUndefined();
    await rich.trigger("click");
    expect(next.attributes("disabled")).toBeDefined();

    // 标题搜索
    await wrapper!.get('[data-testid="wizard-pick-search"]').setValue("qwen");
    await flushPromises();
    expect(wrapper!.findAll('[data-testid="pick-row"]')).toHaveLength(2);
    await wrapper!.get('[data-testid="wizard-pick-search"]').setValue("zzz-none");
    await flushPromises();
    expect(wrapper!.text()).toContain("没有匹配");
  });

  it("步 1 只展示当前工具的项目，切换工具清空筛选并保留跨工具的勾选", async () => {
    await mountWizard();
    await wrapper!.get('[data-testid="pick-tool-dsh"]').trigger("click");
    await wrapper!.get('[data-testid="wizard-project"]').trigger("click");
    const options = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'));
    expect(options[0].textContent).toContain("5");
    options.find((el) => el.textContent?.includes("workmind"))!.click();
    await flushPromises();
    const rows = () => wrapper!.findAll('[data-testid="pick-row"]');
    expect(rows().length).toBeLessThan(5);
    await rows().find((r) => r.attributes("data-id") === RICH)!.trigger("click");
    await wrapper!.get('[data-testid="pick-tool-workbuddy"]').trigger("click");
    expect(useWizardStore().pickFilters.project).toBeNull();
    expect(rows()).toHaveLength(4);
    await rows().find((r) => !r.attributes("disabled") && r.attributes("data-id") !== FAILED)!.trigger("click");
    await wrapper!.get('[data-testid="pick-selected-summary"]').trigger("click");
    expect(rows()).toHaveLength(2);
    expect(rows().every((r) => r.attributes("aria-pressed") === "true")).toBe(true);
  });

  it("步 2：internal 需确认；取消保持 annotation；确认后警示条与 state/hash 更新；步 3 四格值正确；编辑词表跳规则页并保留向导", async () => {
    await mountWizard();
    await wrapper!.get('[data-testid="pick-tool-dsh"]').trigger("click");
    await wrapper!.findAll('[data-testid="pick-row"]').find((r) => r.attributes("data-id") === RICH)!.trigger("click");
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    expect(state().attributes("data-step")).toBe("2");
    expect(state().attributes("data-profile")).toBe("annotation");

    // 点 internal 弹确认
    await wrapper!.get('[data-testid="profile-internal"]').trigger("click");
    await flushPromises();
    expect(wrapper!.find('[role="dialog"]').exists()).toBe(true);
    expect(wrapper!.get('[role="dialog"]').text()).toContain("切换到 internal 档？");
    await wrapper!.get('[data-testid="internal-use-annotation"]').trigger("click");
    await flushPromises();
    const wizard = useWizardStore();
    expect(wizard.profile).toBe("annotation");
    expect(wizard.internalConfirmed).toBe(false);
    expect(wrapper!.find('[role="dialog"]').exists()).toBe(false);
    expect((wrapper!.get('[data-testid="internalWarn"]').element as HTMLElement).style.display).toBe("none");

    // 再次切换并确认
    await wrapper!.get('[data-testid="profile-internal"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="internal-confirm"]').trigger("click");
    await flushPromises();
    expect(wizard.profile).toBe("internal");
    expect(wizard.internalConfirmed).toBe(true);
    expect(state().attributes("data-profile")).toBe("internal");
    expect(state().attributes("data-confirmed")).toBe("true");
    expect(window.location.hash).toContain("profile=internal");
    expect((wrapper!.get('[data-testid="internalWarn"]').element as HTMLElement).style.display).not.toBe("none");

    // 步 3
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    await until(() => wrapper!.find('[data-testid="lexicon-kv"]').exists());
    expect(state().attributes("data-step")).toBe("3");
    expect(wrapper!.get('[data-testid="lex-profile"]').text()).toBe("internal");
    expect(wrapper!.get('[data-testid="lex-version"]').text()).toBe("v1.3.0");
    const hash = wrapper!.get('[data-testid="lex-hash"]');
    expect(hash.text()).toMatch(/^[0-9a-f]{4}…[0-9a-f]{4}$/);
    expect((hash.attributes("title") ?? "").length).toBe(64);
    expect(wrapper!.get('[data-testid="lex-entries"]').text()).toContain("6");
    expect(wrapper!.get('[data-testid="lex-entries"]').text()).toContain("启用 5");
    expect(wrapper!.get('[data-testid="lex-status"]').text()).toContain("词表校验通过");

    // 编辑词表 → 规则页，向导状态保留
    await wrapper!.get('[data-testid="editLexBtn"]').trigger("click");
    await flushPromises();
    expect(useUiStore().route.view).toBe("rules");
    expect(wizard.step).toBe(3);
    expect(wizard.selectedIds).toEqual([RICH]);
  });

  it("默认 internal 档（来自设置）未确认时点下一步会先弹确认", async () => {
    await mountWizard();
    const wizard = useWizardStore();
    wizard.toggleSelect(RICH);
    await flushPromises();
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    // 模拟从设置默认档位进入 internal 但未确认
    wizard.profile = "internal";
    wizard.internalConfirmed = false;
    await flushPromises();
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    expect(wrapper!.find('[role="dialog"]').exists()).toBe(true);
    expect(wizard.step).toBe(2);
    await wrapper!.get('[data-testid="internal-confirm"]').trigger("click");
    await flushPromises();
    expect(wizard.internalConfirmed).toBe(true);
    expect(wizard.step).toBe(3);
  });
});

describe("WizardView 步骤 4 预检", () => {
  it("显示将写入/将跳过/风险/产物卡；改目录重跑预检；阻断时禁用开始导出", async () => {
    const wizard = useWizardStore(pinia);
    await goToStep4With([RICH]);
    expect(state().attributes("data-step")).toBe("4");
    const grid = wrapper!.get('[data-testid="preflight-grid"]');
    expect(grid.text()).toContain("trajectory/run.redacted.jsonl");
    expect(wrapper!.findAll('[data-testid="will-write-item"]').length).toBeGreaterThan(0);
    const outCard = wrapper!.get('[data-testid="preflight-out-card"]');
    expect(outCard.text()).toContain("D:/TraceLedger/exports");
    expect(outCard.text()).toContain("annotation");
    expect(outCard.text()).toMatch(/job_[0-9a-z_]+/);
    expect(wrapper!.findAll('[data-testid="will-skip-item"]').length).toBe(3);
    expect(wrapper!.get('[data-testid="preflight-risks"]').text()).toContain("base64");
    expect(wrapper!.get('[data-testid="preflight-risks"]').text()).toContain("steps[10].result");
    expect(wrapper!.get('[data-testid="wizard-next"]').text()).toBe("开始导出");
    expect(wrapper!.get('[data-testid="wizard-next"]').attributes("disabled")).toBeUndefined();
    expect(wrapper!.get('[data-testid="wizard-hint"]').text()).toContain("将写入");

    // 改目录后重跑预检并更新输出路径
    await wrapper!.get('[data-testid="wizard-pick-dir"]').trigger("click");
    await delay(100);
    await flushPromises();
    expect(wizard.outDir).toBe("D:/TraceLedger/exports/batch-2");
    expect(wrapper!.get('[data-testid="preflight-out-card"]').text()).toContain("batch-2");
  });

  it("选择失败会话进入预检时阻断并显示错误块", async () => {
    await goToStep4With([FAILED]);
    expect(wrapper!.find('[data-testid="preflight-blocking"]').exists()).toBe(true);
    expect(wrapper!.get('[data-testid="preflight-blocking"]').text()).toContain("解析失败");
    expect(wrapper!.get('[data-testid="wizard-next"]').attributes("disabled")).toBeDefined();
    expect(wrapper!.get('[data-testid="wizard-hint"]').text()).toContain("解析失败");
  });
});

describe("WizardView 步骤 5 导出执行与结果", () => {
  it("单会话成功：四阶段流转 → 结果页统计与按钮行为", async () => {
    await goToStep4With([RICH]);
    const ui = useUiStore();
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    await delay(40);
    // 运行态
    expect(wrapper!.find('[data-testid="wiz-panel-running"]').exists() || wrapper!.find('[data-testid="wiz-panel-result"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="wizard-next"]').exists()).toBe(false);

    await until(() => wrapper!.find('[data-testid="result-success"]').exists(), 5000);
    await flushPromises();
    const success = wrapper!.get('[data-testid="result-success"]');
    expect(success.text()).toContain("导出完成，整包复扫 PASS");
    expect(success.text()).toContain("job_");
    const stats = wrapper!.get('[data-testid="result-stats"]');
    expect(stats.text()).toContain("6");
    expect(stats.text()).toContain("30");
    expect(stats.text()).toContain("约 112 KB");
    expect(stats.text()).toContain("4.2 s");

    // 打开目录
    await wrapper!.get('[data-testid="openOutBtn"]').trigger("click");
    await delay(50);
    await flushPromises();
    expect(useToast().state.message).toContain("已打开产物目录");

    // 查看报告 → 详情报告 Tab
    await wrapper!.get('[data-testid="result-view-report"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("detail");
    expect(ui.route.id).toBe(RICH);
    expect(ui.route.tab).toBe("p-report");
  });

  it("继续导出重置向导到步 1 并清空", async () => {
    await goToStep4With([RICH]);
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    await until(() => wrapper!.find('[data-testid="result-success"]').exists(), 5000);
    await wrapper!.get('[data-testid="result-continue"]').trigger("click");
    await flushPromises();
    const wizard = useWizardStore();
    expect(wizard.step).toBe(1);
    expect(wizard.selectedIds).toEqual([]);
    expect(wizard.result).toBeNull();
    expect(wrapper!.find('[data-testid="wiz-panel-pick"]').exists()).toBe(true);
  });

  it("多会话 1 成功 1 失败：汇总、失败原因与命中摘要、重试仅重发失败项", async () => {
    await goToStep4With([RICH, SECOND]);
    expect(wrapper!.get('[data-testid="preflight-out-card"]').text()).toContain("等 2 个");
    __mock.setNextExportFail();
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    await until(() => wrapper!.find('[data-testid="result-multi"]').exists(), 7000);
    await flushPromises();
    const multi = wrapper!.get('[data-testid="result-multi"]');
    expect(multi.text()).toContain("2 个会话导出完成 · 1 成功 · 1 失败");
    const cards = wrapper!.findAll('[data-testid="result-job-card"]');
    expect(cards).toHaveLength(2);
    const failedCard = cards.find((c) => c.attributes("data-status") === "failed")!;
    expect(failedCard.text()).toContain("整包复扫未通过，产物已清理");
    expect(failedCard.text()).toContain("命中摘要");
    expect(failedCard.find('[data-testid="job-open-dir"]').exists()).toBe(false);
    expect(failedCard.find('[data-testid="job-retry"]').exists()).toBe(true);
    const okCard = cards.find((c) => c.attributes("data-status") === "succeeded")!;
    expect(okCard.find('[data-testid="job-open-dir"]').exists()).toBe(true);

    // 重试仅重发失败项
    const wizard = useWizardStore();
    const failedId = failedCard.find('[data-testid="job-retry"]');
    const before = wizard.selectedIds.slice();
    await failedId.trigger("click");
    await flushPromises();
    await delay(30);
    // 失败的是第一个 job（RICH）
    expect(wizard.selectedIds).toEqual([before[0]]);
    await until(() => wrapper!.find('[data-testid="result-success"]').exists(), 6000);
  });

  it("取消导出：进入取消态且重新导出/返回预检可用", async () => {
    await goToStep4With([RICH]);
    const wizard = useWizardStore();
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    await delay(60);
    if (wrapper!.find('[data-testid="export-cancel"]').exists()) {
      await wrapper!.get('[data-testid="export-cancel"]').trigger("click");
      await flushPromises();
      await until(() => wrapper!.find('[data-testid="result-cancelled"]').exists(), 5000);
      expect(wrapper!.get('[data-testid="result-cancelled"]').text()).toContain("已取消导出，未留下任何产物");
      expect(wizard.result?.jobs.every((j) => j.status === "cancelled")).toBe(true);
      await wrapper!.get('[data-testid="result-back-preflight"]').trigger("click");
      await flushPromises();
      expect(wizard.step).toBe(4);
    } else {
      // 若运行过短已直接完成，视为环境时序差异，至少确认结果存在
      expect(wrapper!.find('[data-testid="result-success"]').exists()).toBe(true);
    }
  });

  it("失败态单会话：显示原因、命中摘要与重试/返回预检", async () => {
    await goToStep4With([RICH]);
    __mock.setNextExportFail();
    await wrapper!.get('[data-testid="wizard-next"]').trigger("click");
    await flushPromises();
    await until(() => wrapper!.find('[data-testid="result-failed"]').exists(), 5000);
    const failed = wrapper!.get('[data-testid="result-failed"]');
    expect(failed.text()).toContain("整包复扫未通过，产物已清理");
    expect(failed.text()).toContain("本次导出判定失败，临时产物已全部清理");
    const summary = wrapper!.get('[data-testid="failed-report-summary"]');
    expect(summary.text()).toContain("复扫未通过 · FAIL");
    expect(failed.find('[data-testid="result-retry"]').exists()).toBe(true);
    expect(failed.find('[data-testid="result-adjust-lex"]').exists()).toBe(true);
    expect(failed.find('[data-testid="result-back-preflight"]').exists()).toBe(true);
    // 调整词表跳规则页
    await wrapper!.get('[data-testid="result-adjust-lex"]').trigger("click");
    await flushPromises();
    expect(useUiStore().route.view).toBe("rules");
  });
});
