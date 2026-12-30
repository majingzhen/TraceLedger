// 工具统计纯函数：与时间线相同的配对规则聚合调用次数、失败次数与最近调用时间。
import type { Step } from "../api/types";
import { buildTimeline } from "./timeline";

export interface ToolStat {
  tool_name: string;
  calls: number;
  failures: number;
  last_ts?: string | null;
}

export function summarizeTools(steps: Step[]): ToolStat[] {
  const map = new Map<string, ToolStat>();
  for (const node of buildTimeline(steps)) {
    if (node.kind !== "tool") continue;
    const name = (node.call.tool_name ?? "").trim() || "未知工具";
    let stat = map.get(name);
    if (!stat) {
      stat = { tool_name: name, calls: 0, failures: 0, last_ts: null };
      map.set(name, stat);
    }
    stat.calls += 1;
    if (node.result && node.result.is_error === true) stat.failures += 1;
    if (node.call.ts) stat.last_ts = node.call.ts;
  }
  return Array.from(map.values()).sort((a, b) => {
    if (b.calls !== a.calls) return b.calls - a.calls;
    return a.tool_name.localeCompare(b.tool_name);
  });
}

export interface ToolTotals {
  calls: number;
  failures: number;
}

export function summarizeToolTotals(steps: Step[]): ToolTotals {
  let calls = 0;
  let failures = 0;
  for (const node of buildTimeline(steps)) {
    if (node.kind !== "tool") continue;
    calls += 1;
    if (node.result && node.result.is_error === true) failures += 1;
  }
  return { calls, failures };
}
