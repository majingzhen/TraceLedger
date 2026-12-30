import { describe, expect, it } from "vitest";
import type { Step } from "../api/types";
import { buildTimeline, toolStatus } from "./timeline";
import { buildMinimap, buildRows } from "./timelineRows";
import { summarizeTools, summarizeToolTotals } from "./toolStats";
import { highlightJson, plainLines, prettyJsonValue } from "./jsonHighlight";
import {
  approxSize,
  dirOf,
  fileNameOf,
  formatBytes,
  formatClock,
  formatDateTime,
  formatDuration,
  formatShortTime,
  formatRelativeTime,
  greeting,
  roleLabel,
  shortHash4,
  shortSha,
  truncateMiddle,
} from "./format";

function step(partial: Partial<Step> & { index: number; kind: Step["kind"] }): Step {
  return { ts: null, ...partial };
}

describe("buildRows", () => {
  it("压成单行摘要并按用户消息划分轮次", () => {
    const rows = buildRows(
      buildTimeline([
        step({ index: 0, kind: "user", text: "第一行\n  第二行" }),
        step({ index: 1, kind: "system", text: "x".repeat(5000) }),
        step({ index: 2, kind: "tool_call", tool_call_id: "a", tool_name: "Read", args: { path: "a.ts" } }),
        step({ index: 3, kind: "tool_result", tool_call_id: "a", result: "boom", is_error: true }),
        step({ index: 4, kind: "user", text: "继续" }),
      ]),
    );
    expect(rows.map((r) => r.type)).toEqual(["user", "system", "tool", "user"]);
    expect(rows.map((r) => r.turn)).toEqual([1, undefined, undefined, 2]);
    expect(rows[0].preview).toBe("第一行 第二行");
    expect(rows[1].preview).toHaveLength(300);
    expect(rows[2]).toMatchObject({ tool: "Read", preview: '{"path":"a.ts"}', result: "boom", failed: true });
    expect(buildMinimap(rows).map((p) => p.cls)).toEqual(["turn", "user", "system", "fail"]);
  });
});

describe("buildTimeline", () => {
  it("按 tool_call_id 配对 tool_result，并保持源顺序", () => {
    const steps: Step[] = [
      step({ index: 0, kind: "user", text: "帮我改代码", ts: "2026-01-01T10:00:00Z" }),
      step({ index: 1, kind: "tool_call", tool_call_id: "c1", tool_name: "Read", args: { path: "a.ts" }, ts: "2026-01-01T10:00:01Z" }),
      step({ index: 2, kind: "assistant", text: "先看看", ts: "2026-01-01T10:00:02Z" }),
      step({ index: 3, kind: "tool_call", tool_call_id: "c2", tool_name: "Bash", args: { command: "npm test" }, ts: "2026-01-01T10:00:03Z" }),
      step({ index: 4, kind: "tool_result", tool_call_id: "c2", tool_name: "Bash", result: "ok", is_error: false }),
      // 故意乱序：先返回 c1 的结果（结果紧跟其后仍按 id 匹配）
      step({ index: 5, kind: "tool_result", tool_call_id: "c1", tool_name: "Read", result: "file", is_error: false }),
    ];
    const nodes = buildTimeline(steps);
    expect(nodes.map((n) => n.kind)).toEqual(["text", "tool", "text", "tool"]);
    const tools = nodes.filter((n) => n.kind === "tool");
    expect(tools[0].kind === "tool" && tools[0].call.tool_call_id).toBe("c1");
    expect(tools[0].kind === "tool" && tools[0].result?.tool_call_id).toBe("c1");
    expect(tools[1].kind === "tool" && tools[1].result?.result).toBe("ok");
    expect(nodes[0].ts).toBe("2026-01-01T10:00:00Z");
  });

  it("缺 tool_call_id 时按同名工具就近配对，不跨工具名", () => {
    const steps: Step[] = [
      step({ index: 0, kind: "tool_call", tool_name: "Read" }),
      step({ index: 1, kind: "tool_call", tool_name: "Bash" }),
      step({ index: 2, kind: "tool_result", tool_name: "Read", result: 1 }),
      step({ index: 3, kind: "tool_result", tool_name: "Bash", result: 2 }),
    ];
    const nodes = buildTimeline(steps);
    expect(nodes).toHaveLength(2);
    expect(nodes[0].kind === "tool" && nodes[0].result?.result).toBe(1);
    expect(nodes[1].kind === "tool" && nodes[1].result?.result).toBe(2);

    // 同工具多次调用：就近取最近一个未配对
    const same: Step[] = [
      step({ index: 0, kind: "tool_call", tool_name: "Bash" }),
      step({ index: 1, kind: "tool_call", tool_name: "Bash" }),
      step({ index: 2, kind: "tool_result", tool_name: "Bash", result: "last" }),
    ];
    const n2 = buildTimeline(same);
    expect(n2[1].kind === "tool" && n2[1].result?.result).toBe("last");
    expect(n2[0].kind === "tool" && n2[0].result).toBeUndefined();
  });

  it("找不到对应调用的 tool_result 成为孤立结果块", () => {
    const steps: Step[] = [
      step({ index: 0, kind: "tool_result", tool_call_id: "missing", tool_name: "Bash", result: "x" }),
    ];
    const nodes = buildTimeline(steps);
    expect(nodes).toHaveLength(1);
    expect(nodes[0].kind).toBe("orphanResult");
  });

  it("已配对的调用不会被第二个结果重复挂载", () => {
    const steps: Step[] = [
      step({ index: 0, kind: "tool_call", tool_call_id: "c1", tool_name: "Read" }),
      step({ index: 1, kind: "tool_result", tool_call_id: "c1", tool_name: "Read", result: "a" }),
      step({ index: 2, kind: "tool_result", tool_call_id: "c1", tool_name: "Read", result: "b" }),
    ];
    const nodes = buildTimeline(steps);
    expect(nodes.map((n) => n.kind)).toEqual(["tool", "orphanResult"]);
    expect(nodes[0].kind === "tool" && nodes[0].result?.result).toBe("a");
  });

  it("无 result 三态：pending / failed / success", () => {
    expect(toolStatus(undefined)).toBe("pending");
    expect(toolStatus(step({ index: 0, kind: "tool_result", is_error: true }))).toBe("failed");
    expect(toolStatus(step({ index: 0, kind: "tool_result", is_error: false }))).toBe("success");
    expect(toolStatus(step({ index: 0, kind: "tool_result", is_error: null }))).toBe("success");

    const nodes = buildTimeline([
      step({ index: 0, kind: "tool_call", tool_call_id: "a", tool_name: "A" }),
      step({ index: 1, kind: "tool_call", tool_call_id: "b", tool_name: "B" }),
      step({ index: 2, kind: "tool_result", tool_call_id: "b", tool_name: "B", is_error: true, result: "boom" }),
    ]);
    const [a, b] = nodes;
    expect(a.kind === "tool" && toolStatus(a.result)).toBe("pending");
    expect(b.kind === "tool" && toolStatus(b.result)).toBe("failed");
  });

  it("user/assistant/system/reasoning/unknown 各自成为文本或思考节点", () => {
    const raw = { type: "telemetry", foo: 1 };
    const nodes = buildTimeline([
      step({ index: 0, kind: "user", text: "u" }),
      step({ index: 1, kind: "reasoning", text: "想一下" }),
      step({ index: 2, kind: "system", text: "s" }),
      step({ index: 3, kind: "unknown", raw_type: "telemetry", extensions: { raw } }),
    ]);
    expect(nodes.map((n) => n.kind)).toEqual(["text", "reasoning", "text", "text"]);
    const last = nodes[3];
    expect(last.kind === "text" && last.stepKind).toBe("unknown");
    expect(last.kind === "text" && last.step.extensions?.raw).toEqual(raw);
  });
});

describe("summarizeTools", () => {
  it("5 工具 12 次调用 1 次失败：排序、失败计数、最近时间精确", () => {
    const steps: Step[] = [];
    let idx = 0;
    const plan: Array<[string, string, boolean?]> = [
      ["Bash", "t1"],
      ["Bash", "t2", true],
      ["Bash", "t3"],
      ["Bash", "t4"],
      ["Read", "t5"],
      ["Read", "t6"],
      ["Read", "t7"],
      ["Edit", "t8"],
      ["Edit", "t9"],
      ["Grep", "t10"],
      ["Write", "t11"],
      ["Write", "t12"],
    ];
    for (const [name, ts, fail] of plan) {
      const id = `c${idx}`;
      steps.push(step({ index: idx++, kind: "tool_call", tool_call_id: id, tool_name: name, ts }));
      // 部分调用不返回结果（不计失败）
      if (name !== "Write") {
        steps.push(
          step({
            index: idx++,
            kind: "tool_result",
            tool_call_id: id,
            tool_name: name,
            is_error: fail === true,
            result: fail ? "err" : "ok",
          }),
        );
      }
    }
    const stats = summarizeTools(steps);
    expect(stats.map((s) => [s.tool_name, s.calls, s.failures, s.last_ts])).toEqual([
      ["Bash", 4, 1, "t4"],
      ["Read", 3, 0, "t7"],
      ["Edit", 2, 0, "t9"],
      ["Write", 2, 0, "t12"],
      ["Grep", 1, 0, "t10"],
    ]);
    expect(summarizeToolTotals(steps)).toEqual({ calls: 12, failures: 1 });
  });

  it("无结果工具不计失败，空闲为空数组", () => {
    const stats = summarizeTools([
      step({ index: 0, kind: "tool_call", tool_call_id: "x", tool_name: "Bash" }),
      step({ index: 1, kind: "tool_call", tool_call_id: "y", tool_name: "Bash" }),
    ]);
    expect(stats).toEqual([{ tool_name: "Bash", calls: 2, failures: 0, last_ts: null }]);
    expect(summarizeTools([step({ index: 0, kind: "user", text: "hi" })])).toEqual([]);
  });
});

describe("jsonHighlight", () => {
  it("美化 JSON 并区分键、字符串、数字", () => {
    const lines = highlightJson({ path: "a.ts", count: 3 });
    const kinds = lines.flatMap((l) => l.tokens.map((t) => t.cls));
    expect(kinds).toContain("tok-k");
    expect(kinds).toContain("tok-s");
    expect(kinds).toContain("tok-n");
    expect(lines.map((l) => l.text).join("\n")).toBe('{\n  "path": "a.ts",\n  "count": 3\n}');
  });

  it("字符串 JSON 尝试解析，非 JSON 原样保留", () => {
    expect(prettyJsonValue('{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(prettyJsonValue("mvn -q test")).toBe("mvn -q test");
    expect(prettyJsonValue(undefined)).toBe("");
  });

  it("plainLines 空行以空格占位", () => {
    const lines = plainLines("a\n\nb");
    expect(lines.map((l) => l.text)).toEqual(["a", "", "b"]);
    expect(lines[1].tokens[0].text).toBe(" ");
  });
});

describe("format 工具", () => {
  it("时长、字节、时间类格式", () => {
    expect(formatDuration(null)).toBe("—");
    expect(formatDuration(45000)).toBe("45s");
    expect(formatDuration(125000)).toBe("2m 05s");
    expect(formatDuration(3725000)).toBe("1h 2m");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(1048576)).toBe("1.0 MB");
    expect(approxSize(1500)).toBe("约 2 KB");
    expect(formatShortTime("2026-03-05T08:07:00")).toBe("03-05 08:07");
    expect(formatDateTime("2026-03-05T08:07:00")).toBe("2026-03-05 08:07");
    expect(formatClock("2026-03-05T08:07:09")).toBe("08:07:09");
    expect(formatShortTime(null)).toBe("—");
    expect(formatClock(undefined)).toBe("—");
  });

  it("相对时间按注入的 now 计算", () => {
    const now = Date.parse("2026-03-10T12:00:00Z");
    expect(formatRelativeTime("2026-03-10T11:59:40Z", now)).toBe("刚刚");
    expect(formatRelativeTime("2026-03-10T11:30:00Z", now)).toBe("30 分钟前");
    expect(formatRelativeTime("2026-03-10T09:00:00Z", now)).toBe("3 小时前");
    expect(formatRelativeTime("2026-03-05T12:00:00Z", now)).toBe("5 天前");
  });

  it("哈希短值、路径与角色", () => {
    expect(shortSha("0123456789abcdef0123456789abcdef")).toBe("01234567…89abcdef");
    expect(shortSha("short")).toBe("short");
    expect(shortHash4("0123456789abcdef")).toBe("0123…cdef");
    expect(truncateMiddle("abcdefghij", 5)).toBe("ab…ij");
    expect(fileNameOf("C:\\ws\\src\\a.ts")).toBe("a.ts");
    expect(dirOf("C:\\ws\\src\\a.ts")).toBe("C:/ws/src");
    expect(roleLabel("output")).toBe("输出");
    expect(roleLabel("input")).toBe("输入");
  });

  it("问候语按小时分段", () => {
    expect(greeting(new Date(2026, 0, 1, 8, 0))).toBe("早上好");
    expect(greeting(new Date(2026, 0, 1, 14, 0))).toBe("下午好");
    expect(greeting(new Date(2026, 0, 1, 21, 0))).toBe("晚上好");
  });
});
