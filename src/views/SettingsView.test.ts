import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import SettingsView from "./SettingsView.vue";
import * as api from "../api";
import { __mock } from "../api/mock";
import { useUiStore } from "../stores/ui";
import { useAppStore } from "../stores/app";
import { useWizardStore } from "../stores/wizard";
import { delay, resetTestEnv, until } from "../test-helpers";
import { useToast } from "../components/ui/useToast";

let wrapper: ReturnType<typeof mount> | null = null;
let pinia: ReturnType<typeof createPinia>;

beforeEach(() => {
  resetTestEnv("#view=settings");
  pinia = createPinia();
  setActivePinia(pinia);
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
  vi.restoreAllMocks();
});

async function mountSettings(): Promise<void> {
  resetTestEnv("#view=settings");
  useUiStore(pinia).syncFromHash();
  wrapper = mount(SettingsView, { global: { plugins: [pinia] } });
  await flushPromises();
  // 等待 probeSources（mock 约 260ms）与 about 完成
  await delay(330);
  await flushPromises();
}

async function settle(ms = 40): Promise<void> {
  await flushPromises();
  await delay(ms);
  await flushPromises();
}

async function testSourceRow(short: "dsh" | "wb", path: string): Promise<void> {
  await wrapper!.get(`[data-testid="ds-set-${short}"]`).setValue(path);
  await wrapper!.get(`[data-testid="ds-test-${short}"]`).trigger("click");
}

describe("SettingsView 数据源", () => {
  it("Codex 桌面端与 CLI 共用一个数据根", async () => {
    await mountSettings();
    const sources = wrapper!.get('[data-testid="source-card"]');
    expect(sources.findAll('[data-testid="ds-set-codex"]')).toHaveLength(1);
    expect(sources.text()).not.toContain("ChatGPT");
  });

  it("测试 DSH 路径：pending 态 → 绿色结果含会话数 → Toast 并写入 config，触发扫描", async () => {
    await mountSettings();
    const input = wrapper!.get('[data-testid="ds-set-dsh"]');
    expect((input.element as HTMLInputElement).value).toBe("D:/MockHome/.dsh");
    await wrapper!.get('[data-testid="ds-set-dsh"]').setValue("D:/fixtures/dsh");
    await wrapper!.get('[data-testid="ds-test-dsh"]').trigger("click");
    await flushPromises();
    // pending 态
    const btn = wrapper!.get('[data-testid="ds-test-dsh"]');
    expect(btn.attributes("disabled")).toBeDefined();
    expect(btn.text()).toContain("正在测试…");
    expect(wrapper!.get('[data-testid="ds-result-dsh"]').text()).toBe("正在测试…");
    await delay(200);
    await flushPromises();
    // 绿色结果
    const result = wrapper!.get('[data-testid="ds-result-dsh"]');
    expect(result.text()).toBe("可读 · 已发现 5 个会话");
    expect(result.classes()).toContain("ok");
    expect(btn.attributes("disabled")).toBeUndefined();
    // Toast 与保存
    expect(useToast().state.message).toBe("已保存 · 下次扫描生效");
    expect((await api.getSettings()).dsh_root).toBe("D:/fixtures/dsh");
    // 触发扫描刷新索引
    const app = useAppStore(pinia);
    await until(() => app.scan.running || app.scan.starting, 1500);
  });

  it("测试可读但 0 个会话：橙色结果仍保存；不存在/非目录：红色原因且配置不变、输入保留", async () => {
    await mountSettings();
    await testSourceRow("dsh", "D:/empty-dir");
    await delay(180);
    await flushPromises();
    let result = wrapper!.get('[data-testid="ds-result-dsh"]');
    expect(result.text()).toBe("可读 · 未发现会话");
    expect(result.classes()).toContain("warn");
    expect((await api.getSettings()).dsh_root).toBe("D:/empty-dir");
    expect(useToast().state.message).toBe("已保存 · 下次扫描生效");

    // 不存在路径：红色，不保存，输入保留
    await testSourceRow("wb", "D:/wb-not-exist");
    await delay(180);
    await flushPromises();
    result = wrapper!.get('[data-testid="ds-result-wb"]');
    expect(result.text()).toBe("不可读：路径不存在");
    expect(result.classes()).toContain("error");
    expect((wrapper!.get('[data-testid="ds-set-wb"]').element as HTMLInputElement).value).toBe("D:/wb-not-exist");
    expect((await api.getSettings()).workbuddy_root).toBe("D:/MockHome/.workbuddy");

    // 普通文件当根：unreadable 原因
    await testSourceRow("wb", "D:/notes.txt");
    await delay(180);
    await flushPromises();
    result = wrapper!.get('[data-testid="ds-result-wb"]');
    expect(result.text()).toBe("不可读：所选路径不是目录");
    expect(result.classes()).toContain("error");
    expect((await api.getSettings()).workbuddy_root).toBe("D:/MockHome/.workbuddy");
  });

  it("恢复自动探测：清空覆盖值、Toast、按钮隐藏且输入恢复默认候选", async () => {
    await mountSettings();
    await testSourceRow("dsh", "D:/fixtures/dsh");
    await delay(180);
    await flushPromises();
    expect((await api.getSettings()).dsh_root).toBe("D:/fixtures/dsh");
    expect(wrapper!.find('[data-testid="ds-reset-dsh"]').exists()).toBe(true);

    await wrapper!.get('[data-testid="ds-reset-dsh"]').trigger("click");
    await delay(420);
    await flushPromises();
    expect((await api.getSettings()).dsh_root).toBeNull();
    expect(useToast().state.message).toBe("已恢复自动探测");
    expect(wrapper!.find('[data-testid="ds-reset-dsh"]').exists()).toBe(false);
    expect((wrapper!.get('[data-testid="ds-set-dsh"]').element as HTMLInputElement).value).toBe(
      "D:/MockHome/.dsh",
    );
    expect(wrapper!.find('[data-testid="ds-result-dsh"]').exists()).toBe(false);
  });
});

describe("SettingsView 导出策略", () => {
  it("阈值 / 二进制策略 / Git 时间窗步进器 / 默认档位即时保存并 Toast", async () => {
    await mountSettings();
    const wizard = useWizardStore(pinia);
    wizard.setProfile("annotation");

    // 阈值 10MB → 2MB
    await wrapper!.get('[data-testid="set-threshold"] [data-value="2MB"]').trigger("click");
    await settle();
    expect((await api.getSettings()).big_file_threshold).toBe("2MB");
    expect(useToast().state.message).toBe("已保存 · 影响后续导出");
    expect(wrapper!.get('[data-testid="set-threshold"] [data-value="2MB"]').classes()).toContain("on");

    // 二进制策略
    await wrapper!.get('[data-testid="set-binary"] [data-value="truncate_hash"]').trigger("click");
    await settle();
    expect((await api.getSettings()).binary_policy).toBe("truncate_hash");
    expect(useToast().state.message).toBe("已保存 · 影响后续导出");
    expect(wrapper!.get('[data-testid="set-binary"] [data-value="truncate_hash"]').classes()).toContain("on");

    // Git 时间窗步进器：±10 → 点击 10 次到 0，减号禁用
    expect(wrapper!.get('[data-testid="git-pad-value"]').text()).toBe("±10 分钟");
    await wrapper!.get('[data-testid="git-pad-minus"]').trigger("click");
    await settle(10);
    expect(wrapper!.get('[data-testid="git-pad-value"]').text()).toBe("±9 分钟");
    expect((await api.getSettings()).git_padding_minutes).toBe(9);
    for (let i = 0; i < 9; i++) {
      await wrapper!.get('[data-testid="git-pad-minus"]').trigger("click");
      await flushPromises();
    }
    await settle(10);
    expect(wrapper!.get('[data-testid="git-pad-value"]').text()).toBe("±0 分钟");
    expect((await api.getSettings()).git_padding_minutes).toBe(0);
    expect(wrapper!.get('[data-testid="git-pad-minus"]').attributes("disabled")).toBeDefined();
    // 0 → 加到 30，加号禁用
    for (let i = 0; i < 30; i++) {
      await wrapper!.get('[data-testid="git-pad-plus"]').trigger("click");
      await flushPromises();
    }
    await settle(10);
    expect(wrapper!.get('[data-testid="git-pad-value"]').text()).toBe("±30 分钟");
    expect((await api.getSettings()).git_padding_minutes).toBe(30);
    expect(wrapper!.get('[data-testid="git-pad-plus"]').attributes("disabled")).toBeDefined();

    // 默认档位：不改动已在进行中的向导档位
    await wrapper!.get('[data-testid="set-profile"] [data-value="internal"]').trigger("click");
    await settle();
    expect((await api.getSettings()).default_profile).toBe("internal");
    expect(useToast().state.message).toBe("已保存 · 影响后续导出");
    expect(wizard.profile).toBe("annotation");
  });

  it("保存失败：保持旧值并显示红色 Toast 原因", async () => {
    await mountSettings();
    __mock.setNextSettingsFail();
    await wrapper!.get('[data-testid="set-threshold"] [data-value="2MB"]').trigger("click");
    await settle();
    const toast = useToast();
    expect(toast.state.tone).toBe("warn");
    expect(toast.state.message).toContain("设置保存失败");
    expect((await api.getSettings()).big_file_threshold).toBe("10MB");
    expect(wrapper!.get('[data-testid="set-threshold"] [data-value="10MB"]').classes()).toContain("on");
    expect(wrapper!.get('[data-testid="set-threshold"] [data-value="2MB"]').classes()).not.toContain("on");
  });
});

describe("模型服务与凭据", () => {
  const control = (name: string) => wrapper!.get('[data-testid="model-' + name + '"]');
  async function click(name: string) {
    await control(name).trigger("click");
    await flushPromises();
  }

  async function addService() {
    await mountSettings();
    expect((control("policy").element as HTMLSelectElement).value).toBe("manual");
    await click("add-service");
    await control("name").setValue("业务审阅");
    await control("protocol").setValue("openai");
    await control("base-url").setValue(new URL("https:shop.example.com/v1").href);
    await control("id").setValue("review-1");
    await control("purpose-redact").setValue(true);
    await control("purpose-analyze").setValue(true);
    await click("save-service");
  }

  it("服务与凭据按用途配置，同服务可保存两把密钥，替换时清空输入，删除后仅剩其他引用", async () => {
    await addService();
    await control("policy").setValue("allowed");
    await flushPromises();
    expect((await api.listModelServices()).policy).toBe("allowed");
    expect(wrapper!.text()).toContain("review-1");
    for (const purpose of ["redact", "analyze"]) {
      await click("add-credential");
      await control("alias").setValue("团队-" + purpose);
      await control("purpose-" + purpose).setValue(true);
      expect(wrapper!.find('[data-testid="model-purpose-capture"]').exists()).toBe(false);
      await control("session").setValue(purpose === "analyze");
      const input = control("key");
      expect(input.attributes("type")).toBe("password");
      await input.setValue("synthetic-key-" + purpose);
      await click("save-credential");
      expect((input.element as HTMLInputElement).value).toBe("");
    }
    const settings = await api.listModelServices();
    expect(settings.credentials.map((cred) => [cred.alias, cred.session_only, cred.purposes])).toEqual([
      ["团队-redact", false, ["redact"]], ["团队-analyze", true, ["analyze"]],
    ]);
    expect(JSON.stringify([settings, localStorage, wrapper!.html()])).not.toContain("synthetic-key");
    await click("replace-credential");
    const key = control("key");
    expect((key.element as HTMLInputElement).value).toBe("");
    await key.setValue("synthetic-key-new");
    await click("save-credential");
    expect((key.element as HTMLInputElement).value).toBe("");
    expect((await api.listModelServices()).credentials).toHaveLength(2);
    await click("delete-credential");
    await click("confirm-delete");
    expect((await api.listModelServices()).credentials).toHaveLength(1);
  });

  it("凭据库不可用时清除密钥并可重新输入仅本次使用，错误信息不回显密钥", async () => {
    await addService();
    await click("add-credential");
    await control("alias").setValue("临时");
    await control("purpose-redact").setValue(true);
    vi.spyOn(api, "storeCredential").mockRejectedValueOnce(new Error("synthetic-key"));
    await control("key").setValue("synthetic-key");
    await click("save-credential");
    expect((control("key").element as HTMLInputElement).value).toBe("");
    expect(wrapper!.html()).not.toContain("synthetic-key");
    expect(wrapper!.get('[role="alert"]').text()).toContain("仅本次");
    await control("session").setValue(true);
    await control("key").setValue("synthetic-key-2");
    await click("save-credential");
    expect((await api.listModelServices()).credentials[0].session_only).toBe(true);
  });

  it("Ollama 验证须主动发起，甲方采集独占用途，地址或模型修改使旧凭据失效", async () => {
    await addService();
    await click("add-credential");
    await control("alias").setValue("脱敏");
    await control("purpose-redact").setValue(true);
    await control("key").setValue("synthetic-key");
    await click("save-credential");
    const verify = vi.spyOn(api, "verifyLocalModel");
    await click("edit-service");
    await control("protocol").setValue("ollama");
    await control("base-url").setValue(new URL("http:127.0.0.1:11434").href);
    await control("id").setValue("demo:latest");
    await control("purpose-capture").setValue(true);
    expect((control("purpose-redact").element as HTMLInputElement).checked).toBe(false);
    await click("save-service");
    const settings = await api.listModelServices();
    expect(settings.services[0]).toMatchObject({ protocol: "ollama", purposes: ["capture"], model: "demo:latest" });
    expect(settings.credentials.some((entry) => entry.service_version === settings.services[0].version)).toBe(false);
    expect(verify).not.toHaveBeenCalled();
    expect(wrapper!.find('[data-testid="model-verify"]').exists()).toBe(false);
    await click("edit-service");
    await control("purpose-redact").setValue(true);
    await click("save-service");
    await click("verify");
    expect(verify).toHaveBeenCalledOnce();
  });
});

describe("SettingsView 关于与主题持久化", () => {
  it("关于卡展示真实版本、规则集版本、词表哈希与隐私文案，无外链", async () => {
    await mountSettings();
    const about = await api.getAbout();
    expect(wrapper!.get('[data-testid="about-version"]').text()).toBe(
      `轨迹账本 ${about.app_version}`,
    );
    expect(wrapper!.get('[data-testid="about-ruleset"]').text()).toBe("ruleset v1.3.0");
    const hashEl = wrapper!.get('[data-testid="about-hash"]');
    expect(hashEl.text()).toBe(about.lexicon_hash_short);
    expect(hashEl.attributes("title")).toBe(about.lexicon_hash);
    expect(hashEl.attributes("title")).toHaveLength(64);
    expect(wrapper!.get('[data-testid="about-privacy"]').text()).toContain("默认本地处理，使用外部模型前按次确认");
    expect(wrapper!.get('[data-testid="about-card"]').text()).toContain("无遥测");
    expect(wrapper!.findAll("a").length).toBe(0);
    expect(wrapper!.html()).not.toContain("http");
  });

  it("外观卡：跟随系统 / 浅色 / 深色三态切换并写入 config.json、应用 data-theme", async () => {
    await mountSettings();
    const ui = useUiStore(pinia);
    const expected = { system: "跟随系统", light: "浅色", dark: "深色" } as const;

    await wrapper!.get('[data-testid="set-theme"] [data-value="dark"]').trigger("click");
    await settle(30);
    expect(ui.preference).toBe("dark");
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
    expect((await api.getSettings()).theme).toBe("dark");
    expect(useToast().state.message).toBe("外观：深色");
    expect(wrapper!.get('[data-testid="set-theme"] [data-value="dark"]').classes()).toContain("on");

    for (const key of ["system", "light", "dark"] as const) {
      await wrapper!.get(`[data-testid="set-theme"] [data-value="${key}"]`).trigger("click");
      await settle(30);
      expect(ui.preference).toBe(key);
      expect((await api.getSettings()).theme).toBe(key);
      expect(useToast().state.message).toBe(`外观：${expected[key]}`);
      expect(wrapper!.get(`[data-testid="set-theme"] [data-value="${key}"]`).attributes("aria-selected")).toBe(
        "true",
      );
      if (key !== "system") {
        expect(document.documentElement.getAttribute("data-theme")).toBe(key);
      }
    }
    // 点击当前项不重复触发
    useToast().hide();
    await wrapper!.get('[data-testid="set-theme"] [data-value="dark"]').trigger("click");
    await settle(20);
    expect(useToast().state.visible).toBe(false);
  });

  it("主题切换写入 config.json；新会话从 config.json hydrate 主题", async () => {
    await mountSettings();
    const ui = useUiStore(pinia);
    ui.setTheme("light");
    await flushPromises();
    expect((await api.getSettings()).theme).toBe("light");
    ui.setTheme("dark");
    await flushPromises();
    expect((await api.getSettings()).theme).toBe("dark");

    // 模拟重启：新 pinia，清空本地缓存，config.json 里保存 dark
    resetTestEnv("#view=home");
    await api.updateSettings({ theme: "dark" });
    const pinia2 = createPinia();
    setActivePinia(pinia2);
    const ui2 = useUiStore(pinia2);
    ui2.init();
    await ui2.hydrateTheme();
    expect(ui2.preference).toBe("dark");
    expect(ui2.effectiveTheme).toBe("dark");
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
    ui2.dispose();
  });
});
