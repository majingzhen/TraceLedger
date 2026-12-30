import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { useUiStore } from "./ui";
import { resetTestEnv } from "../test-helpers";

interface FakeMql {
  matches: boolean;
  media: string;
  listeners: Array<() => void>;
}

let fake: FakeMql;
let origMatchMedia: typeof window.matchMedia;
let ui: ReturnType<typeof useUiStore> | null = null;

function installMatchMedia(initialDark: boolean): void {
  fake = {
    matches: initialDark,
    media: "(prefers-color-scheme: dark)",
    listeners: [],
  };
  origMatchMedia = window.matchMedia;
  window.matchMedia = ((query: string) => ({
    get matches() {
      return fake.matches;
    },
    media: query,
    onchange: null,
    addEventListener: (_type: string, cb: () => void) => {
      fake.listeners.push(cb);
    },
    removeEventListener: (_type: string, cb: () => void) => {
      fake.listeners = fake.listeners.filter((x) => x !== cb);
    },
    addListener: (cb: () => void) => {
      fake.listeners.push(cb);
    },
    removeListener: (cb: () => void) => {
      fake.listeners = fake.listeners.filter((x) => x !== cb);
    },
    dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
}

function changeSystemDark(dark: boolean): void {
  fake.matches = dark;
  for (const cb of [...fake.listeners]) cb();
}

beforeEach(() => {
  resetTestEnv("#view=home");
  setActivePinia(createPinia());
});

afterEach(() => {
  ui?.dispose();
  ui = null;
  if (origMatchMedia) window.matchMedia = origMatchMedia;
});

describe("ui store 主题跟随系统", () => {
  it("跟随系统时随系统外观实时切换；切到固定主题后不再跟随", () => {
    installMatchMedia(false);
    ui = useUiStore();
    ui.init();
    expect(ui.preference).toBe("system");
    expect(ui.effectiveTheme).toBe("light");
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");

    changeSystemDark(true);
    expect(ui.effectiveTheme).toBe("dark");
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");

    changeSystemDark(false);
    expect(ui.effectiveTheme).toBe("light");
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");

    // 固定为深色后，系统切回浅色不影响界面
    ui.setTheme("dark");
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
    changeSystemDark(false);
    expect(ui.effectiveTheme).toBe("dark");
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
    expect(ui.preference).toBe("dark");

    // 切回跟随系统：立即采用当前系统外观（浅色）
    ui.setTheme("system");
    expect(ui.effectiveTheme).toBe("light");
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    changeSystemDark(true);
    expect(ui.effectiveTheme).toBe("dark");
    // dispose 后移除监听
    ui.dispose();
    ui = null;
    changeSystemDark(false);
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
  });
});
