import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import HomeView from "./HomeView.vue";
import { __mock } from "../api/mock";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import { useAppStore } from "../stores/app";
import { delay, resetTestEnv, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  resetTestEnv("#view=home");
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

async function mountHome(): Promise<void> {
  wrapper = mount(HomeView, { global: { plugins: [pinia] } });
  await flushPromises();
}

describe("HomeView 首页", () => {
  it("先显示数据源骨架，探测返回后显示来源计数与最近 4 条", async () => {
    wrapper = mount(HomeView, { global: { plugins: [pinia] } });
    // 探测有 260ms 延迟：首屏为骨架而非 0 假值
    expect(wrapper.find('[data-testid="home-sources-skeleton"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="home-source-dsh"]').exists()).toBe(false);

    await until(() => !!wrapper?.find('[data-testid="home-source-dsh"]').exists());
    await flushPromises();

    const dsh = wrapper!.get('[data-testid="home-source-dsh"]');
    const wb = wrapper!.get('[data-testid="home-source-wb"]');
    const sources = wrapper!.get('[data-testid="home-sources"]');
    expect(sources.findAll('[data-testid="home-source-codex"]')).toHaveLength(1);
    expect(sources.text()).not.toContain("ChatGPT");
    expect(dsh.text()).toContain("已发现");
    expect(dsh.text()).toContain("D:/MockHome/.dsh");
    expect(dsh.text()).toContain("5");
    expect(dsh.text()).toContain("全部可解析");
    expect(wb.text()).toContain("4");
    expect(wb.text()).toContain("2 个仅归档");

    // 副标题：未扫描文案
    expect(wrapper!.get('[data-testid="home-subtitle"]').text()).toBe("尚未扫描 · 默认本地处理");

    // 最近 4 条，按开始时间倒序：rag-rerank(2h20m) > qwen-eval(4h) > prism-502(2d) > aichat(5d)
    const rows = wrapper!.findAll('[data-testid="home-recent-row"]');
    expect(rows).toHaveLength(4);
    expect(rows[0].text()).toContain("为 workmind 接入 qwen3-rerank 重排");
    expect(rows[1].text()).toContain("整理 qwen 检索评估基线");
    expect(rows[2].text()).toContain("排查灵图 Prism 上游模型同步 502");
    expect(rows[3].text()).toContain("重构 aichat 长期记忆读取通道");
    expect(rows[0].text()).toContain("DSH");
    expect(rows[3].text()).toContain("WorkBuddy");

    // 双入口卡与计数
    expect(wrapper!.get('[data-testid="home-hero-sessions"]').text()).toContain("9 个会话");
    expect(wrapper!.get('[data-testid="home-hero-export"]').text()).toContain("标注档 · 全链路强制脱敏");
  });

  it("点击第 2 条最近会话进入对应详情；点击入口卡跳转", async () => {
    await mountHome();
    await until(() => !!wrapper?.find('[data-testid="home-recent-row"]').exists());
    const rows = wrapper!.findAll('[data-testid="home-recent-row"]');
    await rows[1].trigger("click");
    const ui = useUiStore();
    expect(ui.route.view).toBe("detail");
    expect(ui.route.id).toBe("dsh:ws-beta/qwen-eval/session.jsonl");
    expect(ui.route.tab ?? "p-timeline").toBe("p-timeline");
  });

  it("首页 B 入口重置向导到步 1；首页 A 跳会话列表；查看全部/管理数据源跳转", async () => {
    await mountHome();
    const ui = useUiStore();
    const wizard = useWizardStore();
    wizard.enterWithSelection(["x"], "annotation");
    expect(wizard.step).toBe(2);
    await wrapper!.get('[data-testid="home-hero-export"]').trigger("click");
    await flushPromises();
    expect(wizard.step).toBe(1);
    expect(wizard.selectedIds).toEqual([]);
    expect(ui.route.view).toBe("wizard");
    expect(ui.route.step).toBe(1);

    ui.navigate("home");
    await wrapper!.get('[data-testid="home-hero-sessions"]').trigger("click");
    expect(ui.route.view).toBe("sessions");

    ui.navigate("home");
    await wrapper!.get('[data-testid="home-view-all"]').trigger("click");
    expect(ui.route.view).toBe("sessions");

    ui.navigate("home");
    await wrapper!.get('[data-testid="home-manage-sources"]').trigger("click");
    expect(ui.route.view).toBe("settings");
  });

  it("向导步 5 运行中时首页 B 忽略重置并停留", async () => {
    await mountHome();
    const ui = useUiStore();
    const wizard = useWizardStore();
    wizard.step = 5;
    wizard.runState = "running";
    wizard.selectedIds = ["a"];
    await wrapper!.get('[data-testid="home-hero-export"]').trigger("click");
    await flushPromises();
    expect(wizard.selectedIds).toEqual(["a"]);
    expect(wizard.runState).toBe("running");
    expect(ui.route.view).toBe("home");
  });

  it("无数据源时显示引导卡与 home-go-settings", async () => {
    __mock.noSources(true);
    await mountHome();
    await until(() => !!wrapper?.find('[data-testid="home-source-guide"]').exists());
    expect(wrapper!.find('[data-testid="home-source-dsh"]').exists()).toBe(false);
    await wrapper!.get('[data-testid="home-go-settings"]').trigger("click");
    expect(useUiStore().route.view).toBe("settings");
  });

  it("点击重新扫描：按钮进入扫描中、显示进度与取消，完成后 Toast 含新增/更新", async () => {
    await mountHome();
    const app = useAppStore();
    app.bindScanListeners();
    await wrapper!.get('[data-testid="home-rescan"]').trigger("click");
    await flushPromises();
    await delay(120);
    expect(wrapper!.get('[data-testid="home-rescan"]').text()).toContain("扫描中");
    expect(wrapper!.find('[data-testid="home-scan-progress"]').exists()).toBe(true);
    expect(wrapper!.get('[data-testid="home-scan-progress"]').text()).toContain("正在扫描");
    expect(wrapper!.find('[data-testid="home-scan-cancel"]').exists()).toBe(true);

    await until(() => app.scan.lastDone !== null && !app.scan.running, 4000);
    await flushPromises();
    const summary = app.scan.lastDone?.summary;
    expect(summary?.added).toBe(9);
    expect(useToast().state.message).toContain("扫描完成 · 新增 9");
    await until(() => wrapper!.get('[data-testid="home-subtitle"]').text().includes("最近扫描于"));
    expect(wrapper!.get('[data-testid="home-subtitle"]').text()).toContain("本地共 9 个会话，其中 2 个仅归档");
  });

  it("取消扫描后 Toast 显示已取消扫描，数据保持上次结果", async () => {
    await mountHome();
    const app = useAppStore();
    app.bindScanListeners();
    await wrapper!.get('[data-testid="home-rescan"]').trigger("click");
    await flushPromises();
    await delay(150);
    await wrapper!.get('[data-testid="home-scan-cancel"]').trigger("click");
    await until(() => app.scan.lastDone !== null && !app.scan.running, 3000);
    await flushPromises();
    expect(app.scan.lastDone?.summary.cancelled).toBe(true);
    expect(useToast().state.message).toContain("已取消扫描");
    expect(wrapper!.get('[data-testid="home-subtitle"]').text()).toContain("尚未扫描");
  });
});
