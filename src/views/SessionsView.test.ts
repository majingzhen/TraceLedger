import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { nextTick } from "vue";
import { createPinia, setActivePinia } from "pinia";
import SessionsView from "./SessionsView.vue";
import { __mock } from "../api/mock";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import { useSessionsStore } from "../stores/sessions";
import { delay, resetTestEnv, until } from "../test-helpers";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  resetTestEnv("#view=sessions");
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

function rows(): ReturnType<NonNullable<typeof wrapper>["findAll"]> {
  return wrapper!.findAll('[data-testid="session-row"]');
}

async function mountList(): Promise<void> {
  useUiStore(pinia).syncFromHash();
  wrapper = mount(SessionsView, { global: { plugins: [pinia] } });
  await flushPromises();
  await delay(30);
  await flushPromises();
}

describe("SessionsView 会话列表", () => {
  it("按页展示历史，翻页保留勾选，全选只处理本页，切换筛选与每页条数回到首页", async () => {
    await mountList();
    const store = useSessionsStore();
    const example = store.list[0];
    store.list = Array.from({ length: 23 }, (_, i) => ({ ...example, id: `s${i}` }));
    await nextTick();
    const pager = wrapper!.get('[data-testid="sessions-pager"]');
    const all = wrapper!.get('[data-testid="sessions-check-all"] input');
    expect(rows()).toHaveLength(10);
    expect(pager.text()).toContain("1–10 / 共 23 条");
    expect(pager.get('[aria-label="上一页"]').attributes("disabled")).toBeDefined();
    await rows()[0].get('[data-testid="session-check"] input').setValue(true);
    await pager.get('[aria-label="下一页"]').trigger("click");
    expect(rows()[0].attributes("data-id")).toBe("s10");
    expect((all.element as HTMLInputElement).indeterminate).toBe(false);
    await all.setValue(true);
    expect(store.selectedIds).toHaveLength(11);
    await all.setValue(false);
    expect(store.selectedIds).toEqual(["s0"]);
    await pager.get('[aria-label="第 3 页"]').trigger("click");
    expect(rows()).toHaveLength(3);
    expect(pager.get('[aria-label="下一页"]').attributes("disabled")).toBeDefined();
    await pager.get("select").setValue("20");
    expect(rows()).toHaveLength(20);
    expect(rows()[0].classes()).toContain("sel");
    await pager.get('[aria-label="下一页"]').trigger("click");
    await wrapper!.get('[data-testid="sessions-status"] [data-value="parsed"]').trigger("click");
    await until(() => !store.loading);
    expect(store.page).toBe(1);
    expect(rows()).toHaveLength(6);
  });

  it("项目分组先于分页，同目录跨来源合并，同名目录分开，独立会话可单独筛选", async () => {
    await mountList();
    const store = useSessionsStore();
    const base = store.list[0];
    const other = { ...base, harness: "workbuddy" };
    store.list = [
      { ...base, id: "first", cwd: "D:/Workspace/Demo" },
      { ...other, id: "second", cwd: "D:/Elsewhere/Demo" },
      { ...other, id: "third", cwd: "C:/Users/alex/WorkBuddy/2026-01-02-03-04-05" },
      { ...base, id: "fourth", cwd: null },
      ...Array.from({ length: 10 }, (_, i) => ({ ...other, id: `wb${i}`, cwd: "d:\\workspace\\demo\\" })),
    ];
    await nextTick();
    expect(rows()[0].get(".session-project").text()).toBe("Demo");
    await wrapper!.get('[data-testid="sessions-layout"] [data-value="project"]').trigger("click");
    const headings = () => wrapper!.findAll('[data-testid="project-heading"]').map((h) => h.text());
    expect(headings()).toHaveLength(1);
    expect(headings()[0]).toContain("11 个会话");
    expect(rows()[1].attributes("data-id")).toBe("wb0");
    await wrapper!.get('[aria-label="下一页"]').trigger("click");
    expect(headings()).toHaveLength(3);
    expect(headings()[0]).toContain("D:/Workspace/Demo");
    expect(headings()[1]).toContain("D:/Elsewhere/Demo");
    expect(headings()[2]).toContain("未分组");
    const picker = wrapper!.get('[data-testid="sessions-project"]');
    await picker.trigger("click");
    const search = document.querySelector<HTMLInputElement>('[role="combobox"]')!;
    search.value = "elsewhere";
    search.dispatchEvent(new Event("input"));
    await nextTick();
    expect(document.querySelectorAll('[role="option"]')).toHaveLength(1);
    search.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await nextTick();
    expect(store.page).toBe(1);
    expect(rows().map((r) => r.attributes("data-id"))).toEqual(["second"]);
    await picker.trigger("click");
    const options = () => Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'));
    options().find((option) => option.textContent?.includes("未分组"))!.click();
    await nextTick();
    expect(rows().map((r) => r.attributes("data-id"))).toEqual(["third", "fourth"]);
    await picker.trigger("click");
    options()[0].click();
    await nextTick();
    expect(store.filters.project).toBeNull();
    expect(rows()).toHaveLength(10);
    await wrapper!.get('[aria-label="下一页"]').trigger("click");
    store.list = [base];
    await nextTick();
    expect(store.page).toBe(1);
    expect(rows()).toHaveLength(1);
  });

  it("默认开始时间倒序，计数与各列字段正确", async () => {
    await mountList();
    expect(wrapper!.get('[data-testid="sessions-summary"]').text()).toContain("共 9 个会话 · 6 已解析 · 2 仅归档 · 1 解析失败");
    expect(rows()).toHaveLength(9);
    expect(rows()[0].text()).toContain("为 workmind 接入 qwen3-rerank 重排");
    expect(rows()[0].text()).toContain("DSH");
    expect(rows()[0].attributes("data-id")).toBe("dsh:ws-alpha/rag-rerank/session.jsonl");
    expect(rows()[0].text()).toContain("20m 00s");
    expect(rows()[0].text()).toContain("18");
    const evalRow = rows()[1];
    expect(evalRow.text()).toContain("整理 qwen 检索评估基线");
    expect(evalRow.attributes("data-id")).toBe("dsh:ws-beta/qwen-eval/session.jsonl");
    expect(evalRow.text()).toContain("9m 00s");
    expect(evalRow.text()).toContain("4");

    // 失败行的状态徽标 title 为具体错误原因
    const failed = rows().find((r) => r.text().includes("初始化 interview_agent 数据库"))!;
    expect(failed.text()).toContain("解析失败");
    expect(failed.find(".badge").attributes("title")).toBe(
      "第 18 行 JSON 解析失败：expected ',' or '}' at line 18 column 42",
    );
    // 归档行
    const archived = rows().find((r) => r.text().includes("整理 12 月标注批次提示词"))!;
    expect(archived.text()).toContain("仅归档");
  });

  it("搜索 qwen 只留匹配行；叠加 已解析 + DSH + 近 30 天结果正确；清除筛选恢复", async () => {
    await mountList();
    const input = wrapper!.get('[data-testid="sessions-search"]');
    await input.setValue("qwen");
    await delay(280);
    await flushPromises();
    expect(rows().length).toBe(2);
    expect(rows().every((r) => r.text().includes("qwen") || r.text().includes("Qwen"))).toBe(true);

    // 叠加 已解析 + DSH + 近 30 天
    await wrapper!.get('[data-testid="sessions-status"] [data-value="parsed"]').trigger("click");
    await flushPromises();
    expect(rows().length).toBe(2);
    await wrapper!.get('[data-testid="sessions-harness"]').setValue("dsh");
    await flushPromises();
    expect(rows().length).toBe(2);
    await wrapper!.get('[data-testid="sessions-time"]').trigger("click");
    expect(wrapper!.find('[data-testid="sessions-time"]').attributes("aria-expanded")).toBe("true");
    await wrapper!.find('.menu-item[data-value="d30"]').trigger("click");
    await flushPromises();
    expect(wrapper!.get('[data-testid="sessions-time"]').text()).toContain("近 30 天");
    // qwen3-rerank 会话在 2 小时前，qwen 评估在 4 小时前，均在 30 天内
    expect(rows().length).toBe(2);

    // 清空搜索只保留已解析 + DSH + 近 30 天：rag-rerank、prism-502、qwen-eval、gsb（20 天前）共 4 个
    await input.setValue("");
    await delay(280);
    await flushPromises();
    expect(rows().length).toBe(4);

    // 清除筛选
    await wrapper!.get('[data-testid="sessions-search"]').setValue("不存在的关键词xyz");
    await delay(280);
    await flushPromises();
    expect(rows().length).toBe(0);
    expect(wrapper!.text()).toContain("没有符合条件的会话");
    await wrapper!.get('[data-testid="sessions-clear-filters"]').trigger("click");
    await flushPromises();
    expect((wrapper!.get('[data-testid="sessions-search"]').element as HTMLInputElement).value).toBe("");
    await until(() => rows().length === 9, 2000);
    expect(rows().length).toBe(9);
    expect(wrapper!.find('[data-testid="sessions-clear-filters"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="sessions-time"]').text()).toContain("全部时间");
  });

  it("勾选两行显示选中样式与批量条 2，表头半选，全选只作用于可见行，取消清空", async () => {
    await mountList();
    const first = rows()[0].get('[data-testid="session-check"] input');
    const second = rows()[1].get('[data-testid="session-check"] input');
    await first.setValue(true);
    await second.setValue(true);
    await flushPromises();
    const store = useSessionsStore();
    expect(store.selectedIds).toHaveLength(2);
    expect(rows()[0].classes()).toContain("sel");
    expect(wrapper!.get('[data-testid="batchbar"]').text()).toContain("2");
    const head = wrapper!.get('[data-testid="sessions-check-all"] input').element as HTMLInputElement;
    expect(head.indeterminate).toBe(true);

    // 全选：选中当前 9 条
    await wrapper!.get('[data-testid="sessions-check-all"] input').setValue(true);
    await flushPromises();
    expect(store.selectedIds).toHaveLength(9);
    expect(head.indeterminate).toBe(false);
    expect(head.checked).toBe(true);

    // 取消清空
    await wrapper!.get('[data-testid="batch-clear"]').trigger("click");
    await flushPromises();
    expect(store.selectedIds).toHaveLength(0);
    expect(wrapper!.find('[data-testid="batchbar"]').exists()).toBe(false);
  });

  it("全选只增删当前可见项，保留被筛掉的已选项", async () => {
    await mountList();
    const store = useSessionsStore();
    const firstId = rows()[0].attributes("data-id")!;
    store.toggleSelect(firstId); // 选中 qwen 评估
    await flushPromises();

    // 搜索 qwen 只剩 2 行，其中一行已选
    await wrapper!.get('[data-testid="sessions-search"]').setValue("qwen");
    await delay(280);
    await flushPromises();
    expect(rows()).toHaveLength(2);
    // 取消全选：只清除可见项
    await wrapper!.get('[data-testid="sessions-check-all"] input').setValue(true);
    await flushPromises();
    expect(store.selectedIds).toHaveLength(2);
    await wrapper!.get('[data-testid="sessions-check-all"] input').setValue(false);
    await flushPromises();
    expect(store.selectedIds).toHaveLength(0);
  });

  it("点勾选框不跳转；点行进入详情", async () => {
    await mountList();
    const ui = useUiStore();
    await rows()[0].get('[data-testid="session-check"] input').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("sessions");
    await rows()[0].trigger("click");
    expect(ui.route.view).toBe("detail");
    expect(ui.route.id).toBe("dsh:ws-alpha/rag-rerank/session.jsonl");
  });

  it("导出所选进入向导步 2 且带上选中会话；无选中时导出向导进入步 1", async () => {
    await mountList();
    const ui = useUiStore();
    const wizard = useWizardStore();
    await rows()[0].get('[data-testid="session-check"] input').setValue(true);
    await rows()[1].get('[data-testid="session-check"] input').setValue(true);
    await flushPromises();
    await wrapper!.get('[data-testid="batch-export"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("wizard");
    expect(wizard.step).toBe(2);
    expect(wizard.selectedIds).toHaveLength(2);
    expect(wizard.selectedIds).toContain("dsh:ws-beta/qwen-eval/session.jsonl");

    // 重置后从页头按钮无选中进入步 1
    wizard.resetToStart("annotation");
    useSessionsStore().clearSelection();
    ui.navigate("sessions");
    await flushPromises();
    await wrapper!.get('[data-testid="sessions-export-wizard"]').trigger("click");
    await flushPromises();
    expect(wizard.step).toBe(1);
    expect(wizard.selectedIds).toEqual([]);
  });

  it("索引为空时显示空态与 sessions-go-home", async () => {
    __mock.noSources(true);
    await mountList();
    await until(() => wrapper!.text().includes("还没有会话记录"));
    expect(wrapper!.find('[data-testid="sessions-go-home"]').exists()).toBe(true);
    await wrapper!.get('[data-testid="sessions-go-home"]').trigger("click");
    expect(useUiStore().route.view).toBe("home");
  });

  it("首次加载显示骨架与加载文案；索引读取失败显示错误块并可重试恢复", async () => {
    useUiStore(pinia).syncFromHash();
    wrapper = mount(SessionsView, { global: { plugins: [pinia] } });
    await nextTick();
    expect(wrapper.find('[data-testid="sessions-skeleton"]').exists()).toBe(true);
    expect(wrapper.get('[data-testid="sessions-summary"]').text()).toBe("正在加载会话索引…");
    expect(rows()).toHaveLength(0);

    await delay(40);
    await flushPromises();
    expect(wrapper.find('[data-testid="sessions-skeleton"]').exists()).toBe(false);
    expect(rows()).toHaveLength(9);

    // 让下一次列表请求失败
    __mock.setNextSessionsFail();
    await wrapper.get('[data-testid="sessions-status"] [data-value="parsed"]').trigger("click");
    await flushPromises();
    await delay(40);
    await flushPromises();
    const err = wrapper.get('[data-testid="sessions-error"]');
    expect(err.text()).toContain("会话列表读取失败：索引文件不可读");
    expect(err.text()).not.toContain("undefined");
    expect(err.text()).not.toContain("[object Object]");
    expect(wrapper.find('[data-testid="sessions-retry"]').exists()).toBe(true);

    // 重试成功后错误消失，按当前筛选（已解析）加载
    await wrapper.get('[data-testid="sessions-retry"]').trigger("click");
    await flushPromises();
    await delay(40);
    await flushPromises();
    expect(wrapper.find('[data-testid="sessions-error"]').exists()).toBe(false);
    const parsedRows = rows();
    expect(parsedRows.length).toBeGreaterThan(0);
    expect(parsedRows.length).toBeLessThan(9);
    expect(parsedRows.every((r) => r.text().includes("已解析"))).toBe(true);
  });
});
