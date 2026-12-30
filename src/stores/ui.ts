// UI store：hash 路由状态、主题（system/light/dark）与全局壳层状态。
import { defineStore } from "pinia";
import { computed, reactive, ref } from "vue";
import {
  mergeRoute,
  parseHash,
  serializeRoute,
  type DetailTab,
  type RouteState,
  type ViewName,
} from "../router";
import * as api from "../api";
import type { ThemeSetting } from "../api/types";

const THEME_KEY = "tl-theme-preference";
const THEME_ORDER: ThemeSetting[] = ["system", "light", "dark"];

function readStoredTheme(): ThemeSetting {
  try {
    const v = localStorage.getItem(THEME_KEY);
    if (v === "system" || v === "light" || v === "dark") return v;
  } catch {
    // 忽略存储不可用
  }
  return "system";
}

function storeTheme(v: ThemeSetting): void {
  try {
    localStorage.setItem(THEME_KEY, v);
  } catch {
    // 忽略
  }
}

export const useUiStore = defineStore("ui", () => {
  const route = reactive<RouteState>({ view: "home" });
  const preference = ref<ThemeSetting>(readStoredTheme());
  const systemDark = ref(false);
  const ready = ref(false);

  const effectiveTheme = computed<"light" | "dark">(() => {
    if (route.theme === "light" || route.theme === "dark") return route.theme;
    if (preference.value === "system") return systemDark.value ? "dark" : "light";
    return preference.value;
  });

  let media: MediaQueryList | null = null;
  let hashHandler: (() => void) | null = null;
  let mediaHandler: (() => void) | null = null;
  let themeTouched = false;
  let hydratePromise: Promise<void> | null = null;

  function applyTheme(): void {
    if (typeof document === "undefined") return;
    document.documentElement.setAttribute("data-theme", effectiveTheme.value);
  }

  function commit(next: RouteState, replace: boolean): void {
    // 原地更新 reactive route，避免组件持有旧引用
    const keys = Object.keys(route) as Array<keyof RouteState>;
    for (const k of keys) delete (route as Record<string, unknown>)[k];
    Object.assign(route, next);
    const hash = serializeRoute(next);
    try {
      if (window.location.hash !== hash) {
        if (replace && window.history?.replaceState) {
          window.history.replaceState(null, "", hash);
        } else {
          window.location.hash = hash;
        }
      }
    } catch {
      // 非浏览器环境忽略
    }
  }

  function syncFromHash(): void {
    const parsed = parseHash(window.location.hash || "#view=home");
    if (parsed.theme) {
      themeTouched = true;
      if (parsed.theme !== preference.value) {
        preference.value = parsed.theme;
        storeTheme(parsed.theme);
      }
    }
    const keys = Object.keys(route) as Array<keyof RouteState>;
    for (const k of keys) delete (route as Record<string, unknown>)[k];
    Object.assign(route, parsed);
    applyTheme();
  }

  /** 开始监听 hashchange 与系统主题（幂等）。 */
  function init(): void {
    if (ready.value) return;
    ready.value = true;
    try {
      const mq = window.matchMedia?.("(prefers-color-scheme: dark)");
      if (mq) {
        media = mq;
        systemDark.value = mq.matches;
        mediaHandler = () => {
          systemDark.value = media?.matches ?? false;
          applyTheme();
        };
        if (mq.addEventListener) mq.addEventListener("change", mediaHandler);
        else if (mq.addListener) mq.addListener(mediaHandler);
      }
    } catch {
      media = null;
    }
    hashHandler = () => syncFromHash();
    window.addEventListener("hashchange", hashHandler);
    syncFromHash();
  }

  function dispose(): void {
    if (hashHandler) window.removeEventListener("hashchange", hashHandler);
    if (media && mediaHandler) {
      if (media.removeEventListener) media.removeEventListener("change", mediaHandler);
      else if (media.removeListener) media.removeListener(mediaHandler);
    }
    hashHandler = null;
    mediaHandler = null;
    ready.value = false;
  }

  function navigate(view: ViewName, patch: Partial<RouteState> = {}): void {
    const base: RouteState = { ...route };
    const next = mergeRoute(base, { ...patch, view });
    if (next.view === "detail" && !next.id) next.view = "sessions";
    // 目标 hash 若带 theme 参数，theme 覆盖保留
    commit(next, false);
    applyTheme();
  }

  /** 仅更新当前路由参数（不新增历史记录）。 */
  function patchRoute(patch: Partial<RouteState>): void {
    const next = mergeRoute({ ...route }, patch);
    commit(next, true);
    applyTheme();
  }

  function goDetail(id: string, tab?: DetailTab): void {
    navigate("detail", { id, tab: tab ?? "p-timeline", view: "detail" });
  }

  function goTask(id: string): void {
    navigate("task", { id });
  }

  function setTheme(next: ThemeSetting): void {
    themeTouched = true;
    preference.value = next;
    storeTheme(next);
    if (route.theme) {
      const cleaned: RouteState = { ...route };
      delete cleaned.theme;
      commit(cleaned, true);
    }
    applyTheme();
    // 持久化到 <home>/config.json（失败不阻断界面，本地偏好仍生效）
    void api.updateSettings({ theme: next }).catch(() => undefined);
  }

  /**
   * 从 config.json 读取持久化的主题（启动挂载前调用，避免闪烁）；只应用一次。
   * 若本次会话已由用户切换或 hash 指定主题，则以用户操作为准。
   */
  function hydrateTheme(): Promise<void> {
    if (hydratePromise) return hydratePromise;
    hydratePromise = (async () => {
      try {
        const settings = await api.getSettings();
        const saved = settings?.theme;
        if (!themeTouched && (saved === "system" || saved === "light" || saved === "dark")) {
          preference.value = saved;
          storeTheme(saved);
          applyTheme();
        }
      } catch {
        // 读取设置失败：保留本地缓存 / 系统主题
      }
    })();
    return hydratePromise;
  }

  function cycleTheme(): ThemeSetting {
    const idx = THEME_ORDER.indexOf(preference.value);
    const next = THEME_ORDER[(idx + 1) % THEME_ORDER.length];
    setTheme(next);
    return next;
  }

  return {
    route,
    preference,
    effectiveTheme,
    ready,
    init,
    dispose,
    syncFromHash,
    navigate,
    patchRoute,
    goDetail,
    goTask,
    setTheme,
    cycleTheme,
    applyTheme,
    hydrateTheme,
  };
});

export const THEME_LABELS: Record<ThemeSetting, string> = {
  system: "跟随系统",
  light: "浅色",
  dark: "深色",
};
