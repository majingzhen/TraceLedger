import { afterEach, describe, expect, it, vi } from "vitest";
import { mount } from "@vue/test-utils";
import { nextTick, ref } from "vue";
import TlButton from "./TlButton.vue";
import TlBadge from "./TlBadge.vue";
import TlSegmented from "./TlSegmented.vue";
import TlSwitch from "./TlSwitch.vue";
import TlCheckbox from "./TlCheckbox.vue";
import TlModal from "./TlModal.vue";
import TlToast from "./TlToast.vue";
import { resetToastForTest, TOAST_DURATION, useToast } from "./useToast";

afterEach(() => {
  resetToastForTest();
  vi.useRealTimers();
  document.body.innerHTML = "";
});

describe("TlButton", () => {
  it("四种变体与禁用态", async () => {
    for (const variant of ["primary", "tint", "plain", "ghost"] as const) {
      const w = mount(TlButton, { props: { variant }, slots: { default: variant } });
      expect(w.classes()).toContain(`btn-${variant}`);
      expect(w.classes()).toContain("btn");
    }
    const w = mount(TlButton, { props: { disabled: true }, slots: { default: "禁用" } });
    expect(w.attributes("disabled")).toBeDefined();
    await w.trigger("click");
    expect(w.emitted("click")).toBeUndefined();
  });

  it("可点击并传出事件，size/icon 生效", async () => {
    const w = mount(TlButton, { props: { size: "sm", icon: "check" }, slots: { default: "好" } });
    expect(w.classes()).toContain("btn-sm");
    expect(w.find("svg.ic").exists()).toBe(true);
    await w.trigger("click");
    expect(w.emitted("click")).toHaveLength(1);
  });
});

describe("TlBadge", () => {
  it("语义色与可圆点", () => {
    const w = mount(TlBadge, { props: { tone: "green", dot: true }, slots: { default: "已解析" } });
    expect(w.classes()).toContain("badge");
    expect(w.classes()).toContain("b-green");
    expect(w.find("i.dot").exists()).toBe(true);
    expect(w.text()).toBe("已解析");
    const noDot = mount(TlBadge, { slots: { default: "x" } });
    expect(noDot.find("i.dot").exists()).toBe(false);
    expect(noDot.classes()).toContain("b-gray");
  });
});

describe("TlSegmented", () => {
  it("渲染选中态并在点击其他项时触发 v-model 更新", async () => {
    const options = [
      { value: "all", label: "全部", count: 9 },
      { value: "parsed", label: "已解析", count: 5 },
    ];
    const w = mount(TlSegmented, {
      props: { modelValue: "all", options, testId: "seg-demo", ariaLabel: "状态" },
    });
    expect(w.attributes("data-testid")).toBe("seg-demo");
    const buttons = w.findAll("button");
    expect(buttons).toHaveLength(2);
    expect(buttons[0].classes()).toContain("on");
    expect(buttons[0].text()).toContain("9");
    await buttons[1].trigger("click");
    expect(w.emitted("update:modelValue")).toEqual([["parsed"]]);
    // 点击当前值不重复触发
    await buttons[0].trigger("click");
    expect(w.emitted("update:modelValue")).toHaveLength(1);
  });

  it("方向键 / Home / End 切换选中项并移动焦点（roving tabindex）", async () => {
    const options = [
      { value: "all", label: "全部" },
      { value: "parsed", label: "已解析" },
      { value: "failed", label: "失败" },
    ];
    const w = mount(
      {
        components: { TlSegmented },
        setup() {
          const v = ref("all");
          return { v, options };
        },
        template: '<TlSegmented v-model="v" :options="options" test-id="seg-kb" aria-label="状态" />',
      },
      { attachTo: document.body },
    );
    await nextTick();
    const seg = w.get('[data-testid="seg-kb"]');
    const buttons = w.findAll("button");
    expect(buttons.map((b) => b.attributes("tabindex"))).toEqual(["0", "-1", "-1"]);
    expect(buttons[0].attributes("aria-selected")).toBe("true");
    buttons[0].element.focus();

    await seg.trigger("keydown", { key: "ArrowRight" });
    await nextTick();
    await nextTick();
    expect(w.vm.v).toBe("parsed");
    expect(w.findAll("button")[1].attributes("aria-selected")).toBe("true");
    expect(w.findAll("button")[1].attributes("tabindex")).toBe("0");
    expect((document.activeElement as HTMLElement).dataset.value).toBe("parsed");

    await seg.trigger("keydown", { key: "ArrowRight" });
    await nextTick();
    expect(w.vm.v).toBe("failed");
    // 末尾再按右键回到第一项
    await seg.trigger("keydown", { key: "ArrowRight" });
    await nextTick();
    expect(w.vm.v).toBe("all");
    // Home / End
    await seg.trigger("keydown", { key: "End" });
    await nextTick();
    expect(w.vm.v).toBe("failed");
    await seg.trigger("keydown", { key: "Home" });
    await nextTick();
    expect(w.vm.v).toBe("all");
    // 左键从第一项回到最后一项
    await seg.trigger("keydown", { key: "ArrowLeft" });
    await nextTick();
    expect(w.vm.v).toBe("failed");
    // 未处理的键不改变选中
    await seg.trigger("keydown", { key: "a" });
    await nextTick();
    expect(w.vm.v).toBe("failed");
    w.unmount();
  });
});

describe("TlSwitch", () => {
  it("role=switch，点击与 Space/Enter 均可切换", async () => {
    const w = mount(TlSwitch, { props: { modelValue: false } });
    expect(w.attributes("role")).toBe("switch");
    expect(w.attributes("aria-checked")).toBe("false");
    await w.trigger("click");
    await w.trigger("keydown", { key: " " });
    await w.trigger("keydown", { key: "Enter" });
    expect(w.emitted("update:modelValue")).toEqual([[true], [true], [true]]);
    const w2 = mount(TlSwitch, { props: { modelValue: true, disabled: true } });
    await w2.trigger("click");
    expect(w2.emitted("update:modelValue")).toBeUndefined();
  });
});

describe("TlCheckbox", () => {
  it("支持勾选、半选与阻止冒泡", async () => {
    const onParent = vi.fn();
    const w = mount({
      components: { TlCheckbox },
      setup() {
        return { onParent };
      },
      template: '<div @click="onParent"><TlCheckbox :model-value="false" :indeterminate="true" aria-label="全选" /></div>',
    });
    const input = w.find("input[type=checkbox]");
    expect(input.attributes("aria-checked")).toBe("mixed");
    expect((input.element as HTMLInputElement).indeterminate).toBe(true);
    expect(input.attributes("aria-label")).toBe("全选");
    await input.trigger("click");
    expect(onParent).not.toHaveBeenCalled();

    const w2 = mount(TlCheckbox, { props: { modelValue: false } });
    const el = w2.find("input");
    (el.element as HTMLInputElement).checked = true;
    await el.trigger("change");
    expect(w2.emitted("update:modelValue")).toEqual([[true]]);
  });
});

describe("useToast / TlToast", () => {
  it("展示后 2.2 秒自动消失", async () => {
    vi.useFakeTimers();
    const { state, show } = useToast();
    const w = mount(TlToast);
    expect(state.visible).toBe(false);
    show("扫描完成 · 新增 9");
    await nextTick();
    expect(state.visible).toBe(true);
    expect(w.classes()).toContain("show");
    expect(w.text()).toContain("扫描完成");
    vi.advanceTimersByTime(TOAST_DURATION - 1);
    expect(state.visible).toBe(true);
    vi.advanceTimersByTime(1);
    await nextTick();
    expect(state.visible).toBe(false);
    expect(w.classes()).not.toContain("show");
  });
});

describe("TlModal", () => {
  it("打开时聚焦首个可聚焦元素，Esc 关闭并归还焦点", async () => {
    const opener = document.createElement("button");
    opener.textContent = "open";
    document.body.appendChild(opener);
    opener.focus();
    expect(document.activeElement).toBe(opener);

    const w = mount(TlModal, {
      attachTo: document.body,
      props: { open: false, title: "切换到 internal 档？" },
      slots: {
        default: "<p>仅限本人复盘</p>",
        footer: '<button id="m-a">改用 annotation</button><button id="m-b">确认切换</button>',
      },
    });
    await w.setProps({ open: true });
    await nextTick();
    await nextTick();
    const dialog = document.body.querySelector(".modal") as HTMLElement;
    expect(dialog).toBeTruthy();
    expect(document.activeElement?.id).toBe("m-a");

    await w.find(".modal").trigger("keydown", { key: "Escape" });
    expect(w.emitted("update:open")).toEqual([[false]]);
    expect(w.emitted("close")).toHaveLength(1);

    await w.setProps({ open: false });
    await nextTick();
    expect(document.activeElement).toBe(opener);
    w.unmount();
  });

  it("Tab 焦点陷阱在首尾元素间循环", async () => {
    const w = mount(TlModal, {
      attachTo: document.body,
      props: { open: true, title: "t" },
      slots: { default: "<p>b</p>", footer: '<button id="f1">a</button><button id="f2">b</button>' },
    });
    await nextTick();
    await nextTick();
    const dialog = w.find(".modal");
    const f2 = document.getElementById("f2") as HTMLElement;
    f2.focus();
    await dialog.trigger("keydown", { key: "Tab" });
    expect(document.activeElement?.id).toBe("f1");
    await dialog.trigger("keydown", { key: "Tab", shiftKey: true });
    expect(document.activeElement?.id).toBe("f2");
    w.unmount();
  });
});
