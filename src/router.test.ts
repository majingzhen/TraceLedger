import { describe, expect, it } from "vitest";
import {
  DETAIL_TABS,
  mergeRoute,
  parseHash,
  serializeRoute,
  themeFromHash,
  type RouteState,
} from "./router";

describe("hash 路由解析", () => {
  it("空 hash 回退首页", () => {
    expect(parseHash("")).toEqual({ view: "home" });
    expect(parseHash("#")).toEqual({ view: "home" });
  });

  it("未知 view 回退 home，合法参数保留", () => {
    const r = parseHash("#view=nope&theme=dark");
    expect(r.view).toBe("home");
    expect(r.theme).toBe("dark");
  });

  it("详情页解析 id 与 tab，非法 tab 回退 p-timeline", () => {
    expect(parseHash("#view=detail&id=dsh%3Aws%2Fs1%2Fsession.jsonl&tab=p-files")).toEqual({
      view: "detail",
      id: "dsh:ws/s1/session.jsonl",
      tab: "p-files",
    });
    const fallback = parseHash("#view=detail&id=abc&tab=bogus");
    expect(fallback.tab).toBe("p-timeline");
    for (const tab of DETAIL_TABS) {
      expect(parseHash(`#view=detail&id=x&tab=${tab}`).tab).toBe(tab);
    }
  });

  it("向导页解析 step 与 profile，越界 step 忽略", () => {
    expect(parseHash("#view=wizard&step=3&profile=internal")).toEqual({
      view: "wizard",
      step: 3,
      profile: "internal",
    });
    expect(parseHash("#view=wizard&step=9&profile=bad")).toEqual({ view: "wizard" });
    expect(parseHash("#view=wizard&step=abc")).toEqual({ view: "wizard" });
  });

  it("兼容 exported 与 theme 参数", () => {
    const r = parseHash("#view=home&exported=1&theme=light");
    expect(r.exported).toBe(true);
    expect(r.theme).toBe("light");
    expect(themeFromHash("#view=home&theme=dark")).toBe("dark");
    expect(themeFromHash("#view=home")).toBeUndefined();
  });

  it("加减号编码的 id 可还原", () => {
    expect(parseHash("#view=detail&id=a+b%20c").id).toBe("a b c");
  });
});

describe("路由序列化与合并", () => {
  it("从会话提取任务后保留任务 ID，离开后清理", () => {
    const current = parseHash("#view=detail&id=session-a&tab=p-files");
    const task = mergeRoute(current, { view: "task", id: "task-a" });
    expect(parseHash(serializeRoute(task))).toEqual({ view: "task", id: "task-a" });
    expect(mergeRoute(task, { view: "tasks" }).id).toBeUndefined();
    expect(parseHash("#view=task&id=x&step=4&profile=internal&tab=p-git")).toEqual({ view: "task", id: "x" });
  });

  it("固定字段顺序并做 URL 编码，可往返", () => {
    const state: RouteState = {
      view: "detail",
      id: "dsh:ws/a b/session.jsonl",
      tab: "p-report",
      theme: "dark",
    };
    const hash = serializeRoute(state);
    expect(hash).toBe("#view=detail&id=dsh%3Aws%2Fa%20b%2Fsession.jsonl&tab=p-report&theme=dark");
    expect(parseHash(hash)).toEqual(state);
  });

  it("向导序列化包含 step/profile", () => {
    expect(serializeRoute({ view: "wizard", step: 2, profile: "annotation" })).toBe(
      "#view=wizard&step=2&profile=annotation",
    );
  });

  it("切换 view 清理不适用字段，详情默认 tab 不写入", () => {
    const cur: RouteState = { view: "detail", id: "abc", tab: "p-files", theme: "dark" };
    const next = mergeRoute(cur, { view: "sessions" });
    expect(next).toEqual({ view: "sessions", theme: "dark" });
    const detail = mergeRoute({ view: "home" }, { view: "detail", id: "x" });
    // 默认 tab 不写入 hash，解析时再补 p-timeline
    expect(detail).toEqual({ view: "detail", id: "x" });
    expect(serializeRoute(detail)).toBe("#view=detail&id=x");
    expect(parseHash(serializeRoute(detail))).toEqual({ view: "detail", id: "x", tab: "p-timeline" });
  });

  it("进入向导保留 step/profile，离开向导清理", () => {
    const w = mergeRoute({ view: "home" }, { view: "wizard", step: 2, profile: "internal" });
    expect(w).toEqual({ view: "wizard", step: 2, profile: "internal" });
    const left = mergeRoute(w, { view: "rules" });
    expect(left).toEqual({ view: "rules" });
  });
});
