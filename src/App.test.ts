import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia } from "pinia";
import App from "./App.vue";
import * as api from "./api";
import { useUiStore } from "./stores/ui";
import { delay, resetTestEnv } from "./test-helpers";

let wrapper: ReturnType<typeof mount> | null = null;

beforeEach(() => {
  resetTestEnv("#view=home");
});

afterEach(() => {
  wrapper?.unmount();
  wrapper = null;
  vi.restoreAllMocks();
});

describe("App 应用壳", () => {
  it("离开任务页后仍等待 Harbor 结束，完成清理后允许关闭", async () => {
    const close = vi.spyOn(api, "beforeWindowClose");
    const active = vi.spyOn(api, "harborActive").mockResolvedValue(true);
    wrapper = mount(App, { global: { plugins: [createPinia()] } });
    await flushPromises();
    const ready = close.mock.calls[0][0];
    expect(await ready()).toBe(false);
    await flushPromises();
    expect(wrapper.get('[data-testid="toast"]').text()).toContain("Harbor");
    active.mockResolvedValue(false);
    expect(await ready()).toBe(true);
  });

  it("挂载后渲染应用根节点、产品名与 6 个导航入口", async () => {
    wrapper = mount(App, { global: { plugins: [createPinia()] } });
    await flushPromises();
    const root = wrapper.get('[data-testid="app-root"]');
    expect(root.text()).toContain("轨迹账本");
    expect(root.text()).toContain("默认本地处理，使用外部模型前按次确认");
    for (const nav of ["home", "tasks", "sessions", "wizard", "rules", "settings"]) {
      expect(wrapper.find(`[data-testid="nav-${nav}"]`).exists()).toBe(true);
    }
    expect(wrapper.find('[data-testid="theme-toggle"]').exists()).toBe(true);
    expect(wrapper.find('[data-testid="toast"]').exists()).toBe(true);
    // 默认首页
    expect(wrapper.find('[data-testid="view-home"]').exists()).toBe(true);
  });

  it("主题按钮按 跟随系统 → 浅色 → 深色 循环并切换 data-theme", async () => {
    wrapper = mount(App, { global: { plugins: [createPinia()] } });
    await flushPromises();
    const btn = wrapper.get('[data-testid="theme-toggle"]');
    expect(btn.text()).toContain("跟随系统");
    await btn.trigger("click");
    expect(btn.text()).toContain("浅色");
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    await btn.trigger("click");
    expect(btn.text()).toContain("深色");
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
    await btn.trigger("click");
    expect(btn.text()).toContain("跟随系统");
  });

  it("点击侧栏导航切换页面并写回 hash", async () => {
    wrapper = mount(App, { global: { plugins: [createPinia()] } });
    await flushPromises();
    await wrapper.get('[data-testid="nav-sessions"]').trigger("click");
    await delay(30);
    expect(wrapper.find('[data-testid="view-sessions"]').exists()).toBe(true);
    expect(window.location.hash).toContain("view=sessions");
    await wrapper.get('[data-testid="nav-wizard"]').trigger("click");
    await delay(30);
    expect(wrapper.find('[data-testid="view-wizard"]').exists()).toBe(true);
    expect(window.location.hash).toContain("view=wizard");
  });

  it("从 hash 深链进入详情页并渲染头部", async () => {
    resetTestEnv("#view=detail&id=dsh%3Aws-alpha%2Frag-rerank%2Fsession.jsonl&tab=p-tools");
    wrapper = mount(App, { global: { plugins: [createPinia()] } });
    await flushPromises();
    await delay(80);
    await flushPromises();
    expect(wrapper.find('[data-testid="view-detail"]').exists()).toBe(true);
    expect(wrapper.get('[data-testid="detail-title"]').text()).toContain("qwen3-rerank");
    expect(wrapper.find('[data-testid="panel-tools"]').exists()).toBe(true);
    const ui = useUiStore();
    expect(ui.route.tab).toBe("p-tools");
  });
});
