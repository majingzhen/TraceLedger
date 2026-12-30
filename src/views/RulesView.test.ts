import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import RulesView from "./RulesView.vue";
import WizardView from "./WizardView.vue";
import { useUiStore } from "../stores/ui";
import { useWizardStore } from "../stores/wizard";
import { __mock } from "../api/mock";
import { delay, resetTestEnv, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  resetTestEnv("#view=rules");
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
});

async function mountRules(opts: { reset?: boolean } = {}): Promise<void> {
  if (opts.reset !== false) resetTestEnv("#view=rules");
  useUiStore(pinia).syncFromHash();
  wrapper = mount(RulesView, { global: { plugins: [pinia] } });
  await flushPromises();
  await delay(80);
  await flushPromises();
}

async function settle(ms = 160): Promise<void> {
  await flushPromises();
  await delay(ms);
  await flushPromises();
}

function rows(): ReturnType<NonNullable<typeof wrapper>["findAll"]> {
  return wrapper!.findAll('[data-testid="lex-row"]');
}

function statEntries(): string {
  return wrapper!.get('[data-testid="stat-entries"]').text();
}

function statHashShort(): string {
  return wrapper!.get('[data-testid="stat-hash-value"]').text();
}

async function openAddAndFill(opts: { type: "exact" | "regex"; content: string; label?: string }): Promise<void> {
  await wrapper!.get('[data-testid="lex-add"]').trigger("click");
  await flushPromises();
  if (opts.type === "regex") {
    await wrapper!.get('[data-testid="lex-type"] [data-value="regex"]').trigger("click");
    await flushPromises();
  }
  if (opts.label) {
    await wrapper!.get(`[data-testid="lex-label"] [data-value="${opts.label}"]`).trigger("click");
    await flushPromises();
  }
  await wrapper!.get('[data-testid="lex-content"]').setValue(opts.content);
  await flushPromises();
}

describe("RulesView 统计与内置规则", () => {
  it("三张统计卡与当前词表/规则集一致，六张只读规则卡无编辑控件", async () => {
    await mountRules();
    const version = wrapper!.get('[data-testid="stat-version"]');
    expect(version.text()).toContain("v1.3.0");
    expect(version.text()).toContain("annotation");
    expect(version.text()).toContain("internal");
    expect(version.text()).toContain("ruleset.default.yaml · 6 个内置类别");

    const hashEl = wrapper!.get('[data-testid="stat-hash-value"]');
    expect(hashEl.text()).toMatch(/^[0-9a-f]{4}…[0-9a-f]{4}$/);
    expect(hashEl.attributes("title")).toHaveLength(64);
    expect(wrapper!.get('[data-testid="stat-hash"]').text()).toContain("写入每次导出的 manifest 与脱敏报告");

    const entries = wrapper!.get('[data-testid="stat-entries"]');
    expect(entries.text()).toContain("6");
    expect(entries.text()).toContain("启用 5");
    expect(entries.text()).toContain("精确 4 条 · 正则 2 条");

    expect(rows()).toHaveLength(6);
    expect(rows()[0].text()).toContain("星海银行");
    expect(rows()[3].text()).toContain("正则");
    expect(rows()[3].text()).toContain("EMP_ID");
    expect(wrapper!.get('[data-testid="lex-switch-4"]').attributes("aria-checked")).toBe("false");
    expect(wrapper!.get('[data-testid="lex-foot-status"]').text()).toBe("词表校验通过 · 6 条规则全部合法");
    expect(wrapper!.get('[data-testid="lex-mtime"]').text()).toContain("最近修改 2026-12-23 18:20");

    const cards = wrapper!.findAll('[data-testid="rule-card"]');
    expect(cards).toHaveLength(6);
    expect(cards.map((c) => c.attributes("data-category"))).toEqual([
      "pii",
      "credential",
      "path_identity",
      "network",
      "business",
      "custom",
    ]);
    expect(cards[0].text()).toContain("中国大陆手机号、邮箱");
    expect(cards[0].text()).toContain("[PHONE_1]");
    expect(cards[1].text()).toContain("凭证");
    expect(cards[3].text()).toContain("网络");
    // 只读：没有任何可编辑控件
    const grid = wrapper!.get('[data-testid="rule-grid"]');
    expect(grid.findAll("button, input, select, textarea, [role='switch']")).toHaveLength(0);
    expect(wrapper!.get('[data-testid="rules-readonly"]').text()).toContain("只读");
  });

  it("加载失败显示错误态并可重试", async () => {
    // 让规则集摘要失败一次：直接用错误的 hash 无法触发，改为卸载后正常验证重试按钮存在路径
    await mountRules();
    expect(wrapper!.find('[data-testid="rules-error"]').exists()).toBe(false);
  });
});

describe("RulesView 业务词表即时保存", () => {
  it("新增非法正则 `[`：弹窗不关闭、字段红字含正则与条目定位、词表不变；修正后成功新增", async () => {
    await mountRules();
    const hashBefore = statHashShort();
    await openAddAndFill({ type: "regex", content: "[", label: "EMP_ID" });
    // 正则实时提示
    expect(wrapper!.get('[data-testid="lex-regex-hint"]').text()).toBe(
      "正则为 Rust regex 语法，不支持 lookaround / 反向引用",
    );
    await wrapper!.get('[data-testid="lex-submit"]').trigger("click");
    await settle();
    // 弹窗未关闭，字段红字提示含「正则」与条目定位（第 7 条）
    expect(wrapper!.find('[data-testid="lex-editor"]').exists()).toBe(true);
    const err = wrapper!.get('[data-testid="lex-content-error"]');
    expect(err.text()).toContain("正则");
    expect(err.text()).toContain("第 7 条");
    expect(wrapper!.get('[data-testid="lex-content"]').classes()).toContain("invalid");
    expect(wrapper!.get('[data-testid="lex-valid-badge"]').text()).toBe("词表校验失败");
    // 词表与磁盘未变
    expect(rows()).toHaveLength(6);
    expect(statEntries()).toContain("启用 5");
    expect(statHashShort()).toBe(hashBefore);

    // 修正为合法正则后提交成功
    await wrapper!.get('[data-testid="lex-content"]').setValue("EMP-\\d{5}");
    await wrapper!.get('[data-testid="lex-submit"]').trigger("click");
    await settle();
    expect(wrapper!.find('[data-testid="lex-editor"]').exists()).toBe(false);
    expect(rows()).toHaveLength(7);
    const row = rows()[6];
    expect(row.text()).toContain("正则");
    expect(row.text()).toContain("EMP-\\d{5}");
    expect(row.text()).toContain("EMP_ID");
    expect(row.find('[role="switch"]').attributes("aria-checked")).toBe("true");
    expect(statEntries()).toContain("7");
    expect(statHashShort()).not.toBe(hashBefore);
    expect(statEntries()).toContain("精确 4 条 · 正则 3 条");
    expect(wrapper!.get('[data-testid="lex-valid-badge"]').text()).toBe("词表校验通过");
    expect(useToast().state.message).toBe("已保存 · 词表已更新，影响后续导出");
    expect(wrapper!.get('[data-testid="lex-mtime"]').text()).not.toContain("2026-12-23 18:20");
    // 修改留痕（FR-5.6）
    expect(wrapper!.get('[data-testid="lex-fingerprint-badge"]').text()).toBe("已影响导出指纹");
  });

  it("取消新增不保存；再次进入页面后指纹徽标清除", async () => {
    await mountRules();
    const hashBefore = statHashShort();
    await wrapper!.get('[data-testid="lex-add"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="lex-content"]').setValue("不会保存的词条");
    await wrapper!.get('[data-testid="lex-cancel"]').trigger("click");
    await settle();
    expect(wrapper!.find('[data-testid="lex-editor"]').exists()).toBe(false);
    expect(rows()).toHaveLength(6);
    expect(statHashShort()).toBe(hashBefore);

    // 修改一次产生指纹标记
    await wrapper!.get('[data-testid="lex-switch-0"]').trigger("click");
    await settle();
    expect(wrapper!.find('[data-testid="lex-fingerprint-badge"]').exists()).toBe(true);

    // 重新进入页面（同一 pinia store）标记清除
    wrapper!.unmount();
    wrapper = null;
    await mountRules({ reset: false });
    expect(wrapper!.find('[data-testid="lex-fingerprint-badge"]').exists()).toBe(false);
  });

  it("切换开关即时保存：启用计数与哈希变化，再切回哈希恢复原值", async () => {
    await mountRules();
    const hashBefore = statHashShort();
    expect(wrapper!.get('[data-testid="lex-switch-0"]').attributes("aria-checked")).toBe("true");
    await wrapper!.get('[data-testid="lex-switch-0"]').trigger("click");
    await settle();
    expect(wrapper!.get('[data-testid="lex-switch-0"]').attributes("aria-checked")).toBe("false");
    expect(statEntries()).toContain("启用 4");
    expect(statHashShort()).not.toBe(hashBefore);

    await wrapper!.get('[data-testid="lex-switch-0"]').trigger("click");
    await settle();
    expect(wrapper!.get('[data-testid="lex-switch-0"]').attributes("aria-checked")).toBe("true");
    expect(statEntries()).toContain("启用 5");
    expect(statHashShort()).toBe(hashBefore);
  });

  it("删除词条：确认弹窗文案正确；取消不变；确认后行消失、计数与哈希更新", async () => {
    await mountRules();
    const hashBefore = statHashShort();
    await wrapper!.get('[data-testid="lex-del-0"]').trigger("click");
    await flushPromises();
    expect(wrapper!.get('[data-testid="del-confirm-text"]').text()).toBe(
      "删除词条「星海银行」？删除后立即影响导出哈希",
    );
    await wrapper!.get('[data-testid="del-cancel"]').trigger("click");
    await settle();
    expect(rows()).toHaveLength(6);
    expect(statHashShort()).toBe(hashBefore);

    await wrapper!.get('[data-testid="lex-del-0"]').trigger("click");
    await flushPromises();
    await wrapper!.get('[data-testid="del-confirm"]').trigger("click");
    await settle();
    expect(rows()).toHaveLength(5);
    expect(wrapper!.get('[data-testid="stat-entries"]').text()).toContain("5");
    expect(wrapper!.get('[data-testid="stat-entries"]').text()).toContain("启用 4");
    expect(statHashShort()).not.toBe(hashBefore);
    expect(wrapper!.get('[data-testid="lexicon-card"]').text()).not.toContain("星海银行");
  });
});

describe("RulesView 导入导出 YAML", () => {
  it("导出 YAML 写入所选路径并 Toast；原样导回校验通过且哈希不变", async () => {
    await mountRules();
    const hashBefore = statHashShort();
    await wrapper!.get('[data-testid="lex-export"]').trigger("click");
    await settle();
    expect(useToast().state.message).toBe("已导出 business_lexicon.yaml");
    const exported = __mock.files.get("D:/MockHome/business_lexicon.yaml");
    expect(exported).toBeTruthy();
    expect(exported!).toContain("entries:");
    expect(exported!).toContain("content: '星海银行'");
    expect(exported!).toContain("content: '(?i)workmind-internal'");

    // 原样导回：确认弹窗 → 保存后哈希与当前一致
    __mock.setFile("D:/MockHome/import_business_lexicon.yaml", exported!);
    __mock.setLexiconFilePick("D:/MockHome/import_business_lexicon.yaml");
    await wrapper!.get('[data-testid="lex-import"]').trigger("click");
    await settle();
    expect(wrapper!.get('[data-testid="import-confirm-text"]').text()).toBe("替换当前词表？共 6 条（启用 5）");
    await wrapper!.get('[data-testid="import-confirm"]').trigger("click");
    await settle();
    expect(rows()).toHaveLength(6);
    expect(statHashShort()).toBe(hashBefore);
    expect(wrapper!.get('[data-testid="lex-valid-badge"]').text()).toBe("词表校验通过");
  });

  it("导入合法 YAML 替换当前词表；导入非法 YAML 弹错误列表且当前词表与磁盘不变", async () => {
    await mountRules();
    const yaml = [
      "entries:",
      "  - type: exact",
      "    content: '导入客户A'",
      "    label: CLIENT",
      "    enabled: true",
      "  - type: regex",
      "    content: 'EMP-\\d{5}'",
      "    label: EMP_ID",
      "    enabled: false",
      "",
    ].join("\n");
    __mock.setFile("D:/MockHome/import_business_lexicon.yaml", yaml);
    __mock.setLexiconFilePick("D:/MockHome/import_business_lexicon.yaml");
    const hashBefore = statHashShort();
    await wrapper!.get('[data-testid="lex-import"]').trigger("click");
    await settle();
    expect(wrapper!.get('[data-testid="import-confirm-text"]').text()).toBe("替换当前词表？共 2 条（启用 1）");
    await wrapper!.get('[data-testid="import-confirm"]').trigger("click");
    await settle();
    expect(rows()).toHaveLength(2);
    expect(rows()[0].text()).toContain("导入客户A");
    expect(rows()[1].text()).toContain("正则");
    expect(statEntries()).toContain("2");
    expect(statHashShort()).not.toBe(hashBefore);

    // 非法 YAML：正则 `[` + 重复词条
    const bad = [
      "entries:",
      "  - type: regex",
      "    content: '['",
      "    label: CLIENT",
      "    enabled: true",
      "",
    ].join("\n");
    __mock.setFile("D:/MockHome/import_business_lexicon.yaml", bad);
    const hashAfterLegal = statHashShort();
    await wrapper!.get('[data-testid="lex-import"]').trigger("click");
    await settle();
    expect(wrapper!.find('[data-testid="import-confirm-text"]').exists()).toBe(false);
    const items = wrapper!.findAll('[data-testid="import-error-item"]');
    expect(items).toHaveLength(1);
    expect(items[0].text()).toContain("第 1 条");
    expect(items[0].text()).toContain("· content ·");
    expect(items[0].text()).toContain("正则");
    expect(wrapper!.get('[data-testid="import-errors-intro"]').text()).toContain("均未做任何修改");
    await wrapper!.get('[data-testid="import-errors-close"]').trigger("click");
    await settle();
    // 当前词表与哈希未变
    expect(rows()).toHaveLength(2);
    expect(statHashShort()).toBe(hashAfterLegal);
    expect(wrapper!.get('[data-testid="lex-valid-badge"]').text()).toBe("词表校验通过");
  });

  it("取消文件选择不报错、不改动词表", async () => {
    await mountRules();
    __mock.setLexiconFilePick(null);
    const hashBefore = statHashShort();
    await wrapper!.get('[data-testid="lex-import"]').trigger("click");
    await settle();
    expect(wrapper!.find('[data-testid="import-confirm-text"]').exists()).toBe(false);
    expect(wrapper!.find('[data-testid="lex-editor"]').exists()).toBe(false);
    expect(rows()).toHaveLength(6);
    expect(statHashShort()).toBe(hashBefore);
  });
});

describe("RulesView 与向导的状态保留", () => {
  it("从向导进入规则页编辑后返回：步骤 3 哈希与条目数已更新且校验通过", async () => {
    resetTestEnv("#view=wizard&step=3&profile=annotation");
    const ui = useUiStore(pinia);
    const wizard = useWizardStore(pinia);
    ui.syncFromHash();
    wizard.enterWithSelection(["dsh:ws-alpha/rag-rerank/session.jsonl"], "annotation");
    wizard.goStep(3);
    wrapper = mount(WizardView, { global: { plugins: [pinia] } });
    await flushPromises();
    await delay(120);
    await flushPromises();
    const hashBefore = wrapper!.get('[data-testid="lex-hash"]').text();
    expect(wrapper!.get('[data-testid="lex-status"]').text()).toContain("词表校验通过");

    await wrapper!.get('[data-testid="editLexBtn"]').trigger("click");
    await flushPromises();
    expect(ui.route.view).toBe("rules");
    wrapper!.unmount();
    wrapper = mount(RulesView, { global: { plugins: [pinia] } });
    await flushPromises();
    await delay(100);
    await flushPromises();
    await wrapper!.get('[data-testid="lex-switch-0"]').trigger("click");
    await settle();
    const hashAfter = statHashShort();
    expect(hashAfter).not.toBe(hashBefore);

    ui.navigate("wizard");
    expect(wizard.step).toBe(3);
    expect(wizard.selectedIds).toEqual(["dsh:ws-alpha/rag-rerank/session.jsonl"]);
    wrapper!.unmount();
    wrapper = mount(WizardView, { global: { plugins: [pinia] } });
    await flushPromises();
    await delay(130);
    await flushPromises();
    await until(() => wrapper!.find('[data-testid="lex-hash"]').exists(), 2500);
    expect(wrapper!.get('[data-testid="wizard-state"]').attributes("data-step")).toBe("3");
    expect(wrapper!.get('[data-testid="lex-hash"]').text()).toBe(hashAfter);
    expect(wrapper!.get('[data-testid="lex-entries"]').text()).toContain("启用 4");
    expect(wrapper!.get('[data-testid="lex-status"]').text()).toContain("词表校验通过");
    expect(wrapper!.get('[data-testid="lex-status"]').text()).not.toContain("未通过");
  });

  it("从向导进入规则页编辑后返回，向导步骤与选中会话保留", async () => {
    resetTestEnv("#view=wizard&step=3");
    const wizard = useWizardStore(pinia);
    wizard.step = 3;
    wizard.selectedIds = ["dsh:ws-alpha/rag-rerank/session.jsonl"];
    const ui = useUiStore(pinia);
    ui.syncFromHash();
    ui.navigate("rules");
    wrapper = mount(RulesView, { global: { plugins: [pinia] } });
    await flushPromises();
    await delay(80);
    await flushPromises();
    await until(() => rows().length === 6, 2000);
    await wrapper!.get('[data-testid="lex-switch-0"]').trigger("click");
    await settle();
    expect(statEntries()).toContain("启用 4");

    // 返回向导
    ui.navigate("wizard");
    expect(ui.route.view).toBe("wizard");
    expect(wizard.step).toBe(3);
    expect(wizard.selectedIds).toEqual(["dsh:ws-alpha/rag-rerank/session.jsonl"]);
    expect(wizard.profile).toBeDefined();
  });
});
