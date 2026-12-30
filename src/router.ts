// hash 路由纯函数：解析 / 写回 / 合并（不依赖 DOM，可由 Vitest 直接覆盖）。

export type ViewName = "home" | "tasks" | "task" | "sessions" | "detail" | "wizard" | "rules" | "settings";

export const VIEWS: ViewName[] = ["home", "tasks", "task", "sessions", "detail", "wizard", "rules", "settings"];
export const DETAIL_TABS = ["p-timeline", "p-tools", "p-files", "p-git", "p-report"] as const;
export type DetailTab = (typeof DETAIL_TABS)[number];

export interface RouteState {
  view: ViewName;
  id?: string;
  tab?: DetailTab;
  step?: number;
  profile?: "annotation" | "internal";
  theme?: "system" | "light" | "dark";
  /** 兼容原型参数，本应用不实现 exported，仅保留解析 */
  exported?: boolean;
}

export function isViewName(v: string): v is ViewName {
  return (VIEWS as string[]).includes(v);
}

export function isDetailTab(v: string): v is DetailTab {
  return (DETAIL_TABS as readonly string[]).includes(v);
}

/** 解析 hash（允许带或不带前导 `#`）；未知 view 回退 home，非法参数忽略。 */
export function parseHash(hash: string): RouteState {
  const raw = (hash || "").replace(/^#/, "");
  const params: Record<string, string> = {};
  if (raw) {
    for (const part of raw.split("&")) {
      if (!part) continue;
      const eq = part.indexOf("=");
      const key = eq >= 0 ? part.slice(0, eq) : part;
      const value = eq >= 0 ? part.slice(eq + 1) : "";
      const decode = (s: string) => {
        try {
          return decodeURIComponent(s.replace(/\+/g, " "));
        } catch {
          return s;
        }
      };
      params[decode(key)] = decode(value);
    }
  }
  const view: ViewName = params.view && isViewName(params.view) ? params.view : "home";
  const state: RouteState = { view };
  if (view === "task") return params.id ? { view, id: params.id } : { view: "tasks" };
  if (view === "tasks") return state;
  if (view === "detail") {
    if (params.id) state.id = params.id;
    state.tab = params.tab && isDetailTab(params.tab) ? params.tab : "p-timeline";
  } else if (params.id) {
    state.id = params.id;
  }
  if (view !== "detail" && params.tab && isDetailTab(params.tab)) {
    state.tab = params.tab;
  }
  if (params.step) {
    const n = Number(params.step);
    if (Number.isInteger(n) && n >= 1 && n <= 5) state.step = n;
  }
  if (params.profile === "annotation" || params.profile === "internal") {
    state.profile = params.profile;
  }
  if (params.theme === "system" || params.theme === "light" || params.theme === "dark") {
    state.theme = params.theme;
  }
  if (params.exported === "1" || params.exported === "true") state.exported = true;
  return state;
}

/** 序列化 RouteState 为 `#view=...&...`（固定顺序，值做 URL 编码）。 */
export function serializeRoute(state: RouteState): string {
  const pairs: string[] = [];
  const push = (k: string, v: string | number | undefined | null) => {
    if (v === undefined || v === null || v === "") return;
    pairs.push(`${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`);
  };
  push("view", state.view);
  if (state.view === "task" || state.view === "tasks") {
    if (state.view === "task") push("id", state.id);
    return `#${pairs.join("&")}`;
  }
  if (state.id) push("id", state.id);
  if (state.tab && state.view === "detail") push("tab", state.tab);
  else if (state.tab && state.view !== "detail") push("tab", state.tab);
  if (state.step) push("step", state.step);
  if (state.profile) push("profile", state.profile);
  if (state.theme) push("theme", state.theme);
  if (state.exported) push("exported", "1");
  return `#${pairs.join("&")}`;
}

/** 在当前路由基础上打补丁：切换 view 时清掉不适用的字段（id/tab/step/profile 由调用方显式给）。 */
export function mergeRoute(current: RouteState, patch: Partial<RouteState>): RouteState {
  const next: RouteState = { ...current, ...patch };
  if (patch.view && patch.view !== current.view) {
    if (patch.id === undefined) delete next.id;
    if (patch.tab === undefined && patch.view !== "detail") delete next.tab;
    if (patch.step === undefined && patch.view !== "wizard") delete next.step;
    if (patch.profile === undefined && patch.view !== "wizard") delete next.profile;
  }
  if (next.view !== "detail" && next.tab && patch.tab === undefined && patch.view !== undefined) {
    delete next.tab;
  }
  if (next.view === "detail" && !next.tab) next.tab = "p-timeline";
  if (next.view !== "wizard") {
    // theme 与 exported 保留；step/profile 仅在向导有意义
    if (patch.step === undefined) delete next.step;
    if (patch.profile === undefined) delete next.profile;
  }
  if (next.view !== "detail" && next.view !== "task") delete next.id;
  if (next.view === "task" || next.view === "tasks") {
    return next.view === "task" && next.id ? { view: "task", id: next.id } : { view: "tasks" };
  }
  if (next.view === "detail" && next.tab === "p-timeline") delete next.tab;
  return next;
}

/** 仅取 hash 中的主题覆盖（不写回路由）。 */
export function themeFromHash(hash: string): "system" | "light" | "dark" | undefined {
  return parseHash(hash).theme;
}
