import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import DetailView from "./DetailView.vue";
import Timeline from "../components/detail/Timeline.vue";
import { buildTimeline } from "../utils/timeline";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import { useTasksStore } from "../stores/tasks";
import { useAppStore } from "../stores/app";
import { delay, resetTestEnv, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";
import * as api from "../api";
import { __mock } from "../api/mock";

const RICH = "dsh:ws-alpha/rag-rerank/session.jsonl";
const ARCHIVED = "wb:archive-notes/session.json";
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

async function mountDetail(id: string, tab = "p-timeline", rawHash?: string): Promise<void> {
  const hash = rawHash ?? `#view=detail&id=${encodeURIComponent(id)}&tab=${tab}`;
  resetTestEnv(hash);
  const ui = useUiStore(pinia);
  ui.syncFromHash();
  wrapper = mount(DetailView, { global: { plugins: [pinia] } });
  await flushPromises();
  await delay(70);
  await flushPromises();
}

async function expandAll(): Promise<void> {
  for (const line of wrapper!.findAll(".trace-line")) await line.trigger("click");
}

describe("DetailView 解析态：头部与时间线", () => {
  it("会话勾选轮次后可直接进入 Harbor 构造，历史只作来源", async () => {
    await mountDetail(RICH);
    await wrapper!.get('[data-testid="trace-pick-turn"]').setValue(true);
    await wrapper!.get('[data-testid="trace-add-task"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="trace-task-harbor"]').trigger("click");
    await flushPromises();
    const [created] = await api.listTasks();
    expect(created.uses).toEqual([]);
    expect(created.trace_links[0].session_id).toBe(RICH);
    expect(useUiStore(pinia).route).toMatchObject({ view: "task", id: created.task_id });
    expect(useTasksStore(pinia).targets.get(created.task_id)).toBe("harbor");
  });

  it("勾选轮次加入已有任务，重扫时拒绝把同索引新内容写入草稿", async () => {
    await mountDetail(RICH);
    const task = await api.createTask();
    const sample = __mock.records.find((r) => r.entry.id === RICH)!.run!;
    const original = sample.steps;
    const turns = wrapper!.findAll('[data-testid="trace-pick-turn"]');
    await turns[0].setValue(true);
    await wrapper!.get('[data-testid="trace-add-task"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="trace-task-target"]').setValue(task.task_id);
    try {
      sample.steps = original.map((step, index) => index === 0 ? { ...step, text: "新的工作" } : step);
      await wrapper!.get('[data-testid="trace-task-save"]').trigger("click");
      await flushPromises();
      expect(wrapper!.text()).toContain("重新选择");
      expect((await api.getTask(task.task_id)).trace_links).toHaveLength(0);
    } finally {
      sample.steps = original;
    }
    await wrapper!.get('[data-testid="trace-task-save"]').trigger("click");
    await flushPromises();
    const saved = await api.getTask(task.task_id);
    expect(saved.trace_links[0]).toMatchObject({ session_id: RICH, step_index: 0 });
    expect(saved.versions).toHaveLength(0);
  });

  it("勾选轮次可以直接新建任务", async () => {
    await mountDetail(RICH);
    await wrapper!.get('[data-testid="trace-pick-turn"]').setValue(true);
    await wrapper!.get('[data-testid="trace-add-task"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="trace-task-save"]').trigger("click");
    await flushPromises();
    const [created] = await api.listTasks();
    expect(created.trace_links[0]).toMatchObject({ session_id: RICH, step_index: 0 });
    expect(useUiStore(pinia).route).toMatchObject({ view: "task", id: created.task_id });
  });

  it("轨迹按页展示，缩略图跨页定位，搜索覆盖全部页，空思考有明确提示", async () => {
    const nodes = buildTimeline(Array.from({ length: 43 }, (_, index) => ({
      index,
      kind: "reasoning",
      text: index === 0 ? "  " : `思考内容 ${index}`,
    })));
    wrapper = mount(Timeline, { props: { nodes } });
    const thoughts = () => wrapper!.findAll('[data-testid="timeline-reasoning"]');
    expect(thoughts()).toHaveLength(20);
    expect(thoughts()[0].text()).toContain("源记录未保存思考正文");
    await thoughts()[0].get("button").trigger("click");
    expect(thoughts()[0].get(".trace-full").text()).toBe("源记录未保存思考正文");
    await wrapper.get('[aria-label="下一页"]').trigger("click");
    expect(thoughts()[0].text()).toContain("思考内容 20");
    const map = wrapper.get('[data-testid="trace-map"]');
    vi.spyOn(map.element, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 430, 60));
    await map.trigger("click", { clientX: 425 });
    expect(thoughts()).toHaveLength(3);
    expect(wrapper.get(".trace-row.active").text()).toContain("思考内容 42");
    const search = wrapper.get('[data-testid="trace-search"]');
    await search.setValue("内容 12");
    expect(thoughts()).toHaveLength(1);
    expect(thoughts()[0].text()).toContain("思考内容 12");
    await search.setValue("");
    expect(wrapper.get('[aria-current="page"]').text()).toBe("1");
    await wrapper.get('[data-testid="trace-pager"] select').setValue("50");
    expect(thoughts()).toHaveLength(43);
  });

  it("渲染标题、元信息与时间线节点（用户/助手/思考/工具/未知事件）", async () => {
    await mountDetail(RICH);
    expect(wrapper!.get('[data-testid="detail-title"]').text()).toBe("为 workmind 接入 qwen3-rerank 重排");
    const meta = wrapper!.get('[data-testid="detail-meta"]');
    expect(meta.text()).toContain("DSH");
    expect(meta.text()).toContain("deepseek-v3.2");
    expect(meta.text()).toContain("D:/mock/projects/workmind");
    expect(meta.text()).toContain("18 步");
    expect(wrapper!.find('[data-testid="timeline"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="timeline-user"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="timeline-assistant"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="timeline-reasoning"]').exists()).toBe(true);
    expect(wrapper!.findAll('[data-testid="timeline-tool"]').length).toBeGreaterThan(0);
    const unknown = wrapper!.find('[data-testid="timeline-unknown"]');
    expect(unknown.exists()).toBe(true);
    expect(wrapper!.get('[data-testid="timeline"]').text()).toContain("未知事件 · telemetry");
    expect(unknown.text()).toContain("telemetry");
  });

  it("每行默认收起为单行摘要，可展开、收起与全部收起", async () => {
    await mountDetail(RICH);
    expect(wrapper!.find('[data-testid="trace-body"]').exists()).toBe(false);
    const user = wrapper!.get('[data-testid="timeline-user"]');
    expect(user.text()).toContain("第 1 轮");
    await user.get(".trace-line").trigger("click");
    expect(user.find('[data-testid="trace-body"]').exists()).toBe(true);
    await user.get(".trace-line").trigger("click");
    expect(user.find('[data-testid="trace-body"]').exists()).toBe(false);

    await expandAll();
    await wrapper!.get('[data-testid="trace-collapse-all"]').trigger("click");
    expect(wrapper!.find('[data-testid="trace-body"]').exists()).toBe(false);
  });

  it("类型筛选与搜索过滤轨迹行，无匹配时显示空态", async () => {
    await mountDetail(RICH);
    await wrapper!.get('[data-testid="trace-filter-user"]').trigger("click");
    expect(wrapper!.find('[data-testid="timeline-user"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="timeline-tool"]').exists()).toBe(true);
    // 命中折叠在原始负载里的内容
    await wrapper!.get('[data-testid="trace-search"]').setValue("ONERROR");
    expect(wrapper!.find('[data-testid="timeline-unknown"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="timeline-tool"]').exists()).toBe(false);
    await wrapper!.get('[data-testid="trace-search"]').setValue("不存在的内容");
    expect(wrapper!.find('[data-testid="trace-empty"]').exists()).toBe(true);
  });

  it("展开工具行后显示参数与结果；失败卡红描边", async () => {
    await mountDetail(RICH);
    await expandAll();
    const cards = wrapper!.findAll(".toolcard");
    expect(cards.length).toBeGreaterThan(0);
    const failed = cards.find((c) => c.classes().includes("err"))!;
    expect(failed).toBeTruthy();
    expect(failed.text()).toContain("Bash");
    expect(failed.text()).toContain("失败");
    const failedDetails = failed.find("details.result-details");
    expect(failedDetails.exists()).toBe(true);
    expect(failedDetails.attributes("open")).toBeDefined();

    const okCards = cards.filter((c) => !c.classes().includes("err"));
    const withResult = okCards.find((c) => c.find("details.result-details").exists());
    expect(withResult).toBeTruthy();
    expect(withResult!.find("details.result-details").attributes("open")).toBeDefined();

    // 无参数卡片显示「无参数」，参数卡默认展开并可收起
    const argCard = cards.find((c) => c.find(".chip-btn").exists());
    expect(argCard).toBeTruthy();
    const codeBefore = argCard!.findAll("pre.code").length;
    expect(codeBefore).toBeGreaterThan(0);
    await argCard!.find(".chip-btn").trigger("click");
    expect(argCard!.findAll("pre.code").length).toBe(codeBefore - 1);
  });

  it("XSS 文本按纯文本渲染，不产生实际 img/script 元素", async () => {
    await mountDetail(RICH);
    await expandAll();
    const tl = wrapper!.get('[data-testid="timeline"]');
    expect(tl.text()).toContain("<script>alert(1)</script>");
    expect(tl.findAll("img").length).toBe(0);
    expect(tl.findAll("script").length).toBe(0);
  });

  it("详情元信息可收起/展开；导出此会话进入向导步 2 并选中当前会话；打开源目录 Toast", async () => {
    await mountDetail(RICH);
    const meta = wrapper!.get('[data-testid="detail-meta"]');
    expect(meta.isVisible()).toBe(true);
    await wrapper!.get('[data-testid="detail-meta-toggle"]').trigger("click");
    expect(wrapper!.get('[data-testid="detail-meta-toggle"]').text()).toContain("展开信息");
    expect((wrapper!.get('[data-testid="detail-meta"]').element as HTMLElement).style.display).toBe("none");
    await wrapper!.get('[data-testid="detail-meta-toggle"]').trigger("click");
    expect(wrapper!.get('[data-testid="detail-meta-toggle"]').text()).toContain("收起信息");

    await wrapper!.get('[data-testid="detail-open-source"]').trigger("click");
    await delay(50);
    await flushPromises();
    expect(useToast().state.message).toContain("已打开源目录");

    const ui = useUiStore();
    const wizard = useWizardStore();
    await wrapper!.get('[data-testid="detail-export"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("wizard");
    expect(ui.route.step).toBe(2);
    expect(wizard.step).toBe(2);
    expect(wizard.selectedIds).toEqual([RICH]);
  });

  it("切 Tab 写回 hash；ToolsPanel/FilesPanel 数据正确；深链 tab=p-files 直达", async () => {
    await mountDetail(RICH);
    const ui = useUiStore();
    await wrapper!.get('[data-testid="detail-tabs"] [data-value="p-tools"]').trigger("click");
    await flushPromises();
    expect(ui.route.tab).toBe("p-tools");
    expect(window.location.hash).toContain("tab=p-tools");
    const statRows = wrapper!.findAll('[data-testid="tool-stat-row"]');
    expect(statRows.length).toBeGreaterThan(0);
    const bashRow = statRows.find((r) => r.text().includes("Bash"))!;
    const dims = bashRow.findAll(".dim");
    expect(dims[0].text()).toBe("2");
    expect(dims[1].text()).toBe("1");
    expect(dims[1].classes()).toContain("fail");
    expect(dims[2].text()).toMatch(/^\d{2}:\d{2}:\d{2}$/);
    wrapper!.unmount();
    wrapper = null;

    await mountDetail(RICH, "p-files");
    expect(wrapper!.find('[data-testid="panel-files"]').exists()).toBe(true);
    const fileRows = wrapper!.findAll('[data-testid="file-row"]');
    expect(fileRows).toHaveLength(6);
    expect(wrapper!.get('[data-testid="detail-tabs"]').text()).toContain("6");
    const missing = fileRows.find((r) => r.text().includes("OldService.java"))!;
    expect(missing.text()).toContain("文件已缺失");
    const unreadable = fileRows.find((r) => r.text().includes("notes.md"))!;
    expect(unreadable.text()).toContain("不可读");
    const reveal = wrapper!.findAll('[data-testid="file-reveal"]');
    expect(reveal).toHaveLength(4);
    await reveal[0].trigger("click");
    await delay(50);
    await flushPromises();
    expect(useToast().state.message).toContain("已打开文件位置");
  });

  it("Git Tab：commit 卡倒序、diff 卡着色与计数接线", async () => {
    await mountDetail(RICH, "p-git");
    const panel = wrapper!.get('[data-testid="panel-git"]');
    const commits = panel.findAll('[data-testid="git-commit"]');
    expect(commits).toHaveLength(2);
    // 倒序：最新在前（mock 中 t2 晚于 t1）
    expect(commits[0].get('[data-testid="commit-short"]').text()).toBe("8b1e4d7");
    expect(commits[1].get('[data-testid="commit-short"]').text()).toBe("3f9c2a7");
    expect(commits[0].text()).toContain("fix(rag)");
    expect(commits[0].text()).toMatch(/\d{4}-\d{2}-\d{2} \d{2}:\d{2}/);
    expect(commits[0].get('[data-testid="commit-short"]').attributes("title")).toBe(
      "8b1e4d7c2a9f305162738495a6b7c8d9e0f12345",
    );
    const cards = panel.findAll('[data-testid="diff-card"]');
    expect(cards).toHaveLength(2);
    expect(cards[0].text()).toContain("RagService.java");
    expect(cards[0].text()).toContain("+5");
    expect(cards[0].text()).toContain("−3");
    expect(cards[0].findAll(".dl.add").length).toBeGreaterThan(0);
    expect(cards[0].findAll(".dl.del").length).toBeGreaterThan(0);
    expect(cards[0].findAll(".dl.hunk").length).toBeGreaterThan(0);
    // XSS 文本按纯文本展示，不产生实际 img 元素
    expect(panel.text()).toContain("<img src=x onerror=alert(1)>");
    expect(panel.findAll("img").length).toBe(0);
    // Tab 计数 = diff_refs.length
    expect(wrapper!.get('[data-testid="detail-tabs"] [data-value="p-git"] .n').text()).toBe("2");
  });

  it("无 Git 会话：Git Tab 计数 0，深链显示未关联原因与如何关联提示", async () => {
    await mountDetail("dsh:ws-alpha/prism-502/session.jsonl", "p-git");
    expect(wrapper!.get('[data-testid="detail-tabs"] [data-value="p-git"] .n').text()).toBe("0");
    expect(wrapper!.find('[data-testid="git-empty"]').exists()).toBe(true);
    expect(wrapper!.get('[data-testid="git-empty"]').text()).toContain("未关联 Git");
    expect(wrapper!.get('[data-testid="git-empty-reason"]').text()).toBe("会话时间窗内没有涉及关联文件的提交");
    expect(wrapper!.get('[data-testid="git-howto"]').text()).toContain("如何关联");
    expect(wrapper!.find('[data-testid="diff-card"]').exists()).toBe(false);
  });

  it("Inspector 概览展示步骤/调用/失败/时长与关联文件", async () => {
    await mountDetail(RICH);
    expect(wrapper!.find('[data-testid="inspector"]').exists()).toBe(false);
    await wrapper!.get('[data-testid="trace-overview"]').trigger("click");
    const insp = wrapper!.get('[data-testid="inspector"]');
    expect(insp.text()).toContain("18");
    expect(insp.text()).toContain("失败");
    expect(insp.text()).toContain("RagService.java");
  });

  it("WorkBuddy 可解析会话：来源徽标 WorkBuddy，显示时间线与工具节点而非归档面板", async () => {
    const wbParsed = "wb:memory-channel/session.jsonl";
    await mountDetail(wbParsed);
    const meta = wrapper!.get('[data-testid="detail-meta"]');
    expect(meta.text()).toContain("WorkBuddy");
    expect(meta.text()).toMatch(/\d+\s*步/);
    expect(wrapper!.find('[data-testid="timeline"]').exists()).toBe(true);
    expect(wrapper!.findAll('[data-testid="timeline-tool"]').length).toBeGreaterThan(0);
    expect(wrapper!.find('[data-testid="panel-archived"]').exists()).toBe(false);
    expect(wrapper!.get('[data-testid="detail-export"]').text()).toContain("导出此会话");
    expect(wrapper!.get('[data-testid="detail-export"]').text()).not.toContain("归档");
  });
});

describe("DetailView 降级态与报告 Tab", () => {
  it("归档会话：无 Tabs 与时间线，显示仅归档徽标、说明条、文件清单与导出入口", async () => {
    await mountDetail(ARCHIVED);
    expect(wrapper!.find('[data-testid="panel-archived"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="detail-tabs"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="timeline"]').exists()).toBe(false);
    expect(wrapper!.get('[data-testid="panel-archived"]').text()).toContain("仅归档会话");
    expect(wrapper!.get('[data-testid="archived-note"]').text()).toContain(
      "该会话无法结构化解析，仅保留归档文件；导出时将按文件级脱敏处理",
    );
    const metaText = wrapper!.get('[data-testid="detail-meta"]').text();
    expect(metaText).toContain("仅归档");
    expect(metaText).toContain("WorkBuddy");
    expect(wrapper!.find('[data-testid="detail-status"]').exists()).toBe(true);
    const rows = wrapper!.findAll('[data-testid="archived-file-row"]');
    expect(rows).toHaveLength(3);
    expect(rows[0].text()).toContain("session.json");
    expect(rows[1].text()).toContain("notes.md");
    // 不可读文件：SHA-256 显示 —，状态显示不可读 + 原因
    const locked = rows.find((r) => r.text().includes("restricted.log"))!;
    expect(locked.text()).toContain("—");
    expect(locked.text()).toContain("不可读");
    expect(locked.text()).toContain("读取失败：拒绝访问");
    expect(wrapper!.find('[data-testid="archived-open-dir"]').exists()).toBe(true);
    expect(wrapper!.get('[data-testid="detail-export"]').text()).toContain("导出此会话（归档）");
    expect(wrapper!.get('[data-testid="panel-archived"]').text()).not.toMatch(/\d+\s*步/);
    expect(metaText).not.toContain("步");

    // 导出此会话（归档）进入向导步 2 并选中当前会话
    await wrapper!.get('[data-testid="detail-export"]').trigger("click");
    await flushPromises();
    const ui = useUiStore();
    const wizard = useWizardStore();
    expect(ui.route.view).toBe("wizard");
    expect(ui.route.step).toBe(2);
    expect(wizard.step).toBe(2);
    expect(wizard.selectedIds).toEqual([ARCHIVED]);
  });

  it("失败会话：显示原因、源路径、打开目录与重试，导出按钮禁用", async () => {
    await mountDetail(FAILED);
    expect(wrapper!.find('[data-testid="panel-failed"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="detail-tabs"]').exists()).toBe(false);
    expect(wrapper!.get('[data-testid="failed-error"]').text()).toContain("第 18 行 JSON 解析失败");
    expect(wrapper!.get('[data-testid="failed-source-path"]').text()).toContain("wb/interview-db/session.jsonl");
    expect(wrapper!.find('[data-testid="failed-open-dir"]').exists()).toBe(true);
    expect(wrapper!.find('[data-testid="failed-retry"]').exists()).toBe(true);
    const exp = wrapper!.get('[data-testid="detail-export"]');
    expect(exp.attributes("disabled")).toBeDefined();
    expect(exp.attributes("title")).toBe("解析失败，无法导出");
  });

  it("失败会话点击重试解析触发扫描", async () => {
    await mountDetail(FAILED);
    const app = useAppStore();
    app.bindScanListeners();
    await wrapper!.get('[data-testid="failed-retry"]').trigger("click");
    await delay(60);
    expect(app.scan.running).toBe(true);
    await until(() => app.scan.lastDone !== null && !app.scan.running, 4000);
    expect(app.scan.lastDone).not.toBeNull();
  });

  it("报告 Tab 无记录显示空态，点去导出进入向导步 2", async () => {
    await mountDetail(RICH, "p-report");
    expect(wrapper!.get('[data-testid="panel-report"]').text()).toContain("本会话尚未导出");
    const ui = useUiStore();
    await wrapper!.get('[data-testid="report-go-export"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("wizard");
    expect(useWizardStore().selectedIds).toEqual([RICH]);
    expect(useWizardStore().step).toBe(2);
  });
});
