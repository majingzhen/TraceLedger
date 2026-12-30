// 轨迹列表行：把时间线节点压成单行摘要，并提供轮次、筛选与缩略图所需数据。
import type { Step } from "../api/types";
import type { TimelineNode } from "./timeline";

export type RowType = "user" | "system" | "assistant" | "think" | "tool" | "unknown";

export interface TimelineRow {
  id: string;
  type: RowType;
  node: TimelineNode;
  /** 单行摘要；工具行为参数摘要 */
  preview: string;
  /** 工具行：工具名与结果摘要 */
  tool?: string;
  result?: string;
  failed: boolean;
  /** 本行开启的轮次序号（仅用户消息） */
  turn?: number;
  ts?: string | null;
}

export const ROW_LABELS: Record<RowType, string> = {
  user: "用户",
  system: "系统",
  assistant: "助手",
  think: "思考",
  tool: "工具",
  unknown: "未知",
};

const PREVIEW_CHARS = 300;

function valueText(value: unknown): string {
  if (value === undefined || value === null) return "";
  return typeof value === "string" ? value : JSON.stringify(value);
}

function oneLine(value: unknown): string {
  return valueText(value).slice(0, PREVIEW_CHARS * 2).replace(/\s+/g, " ").trim().slice(0, PREVIEW_CHARS);
}

function toolName(step: Step): string {
  return (step.tool_name ?? "").trim() || "未知工具";
}

export function buildRows(nodes: TimelineNode[]): TimelineRow[] {
  let turn = 0;
  return nodes.map((node): TimelineRow => {
    const base = { id: node.id, node, ts: node.ts, failed: false };
    if (node.kind === "tool") {
      return {
        ...base,
        type: "tool",
        tool: toolName(node.call),
        preview: oneLine(node.call.args),
        result: node.result ? oneLine(node.result.result) : "未返回",
        failed: node.result?.is_error === true,
      };
    }
    if (node.kind === "orphanResult") {
      return {
        ...base,
        type: "tool",
        tool: toolName(node.step),
        preview: "",
        result: oneLine(node.step.result),
        failed: node.step.is_error === true,
      };
    }
    if (node.kind === "reasoning") {
      const preview = oneLine(node.step.text?.trimStart()) || "源记录未保存思考正文";
      return { ...base, type: "think", preview };
    }
    if (node.stepKind === "unknown") {
      return { ...base, type: "unknown", preview: `未知事件 · ${node.step.raw_type ?? "unknown"}` };
    }
    const row: TimelineRow = { ...base, type: node.stepKind, preview: oneLine(node.step.text) };
    if (node.stepKind === "user") row.turn = ++turn;
    return row;
  });
}

/** 搜索用全文（小写），覆盖摘要之外被截断的内容。 */
export function rowSearchText(row: TimelineRow): string {
  const node = row.node;
  const parts =
    node.kind === "tool"
      ? [row.tool, valueText(node.call.args), valueText(node.result?.result)]
      : [row.tool, row.preview, valueText(node.step.text), valueText(node.step.result), valueText(node.step.extensions?.raw)];
  return parts.join("\n").toLowerCase();
}

const LANES: Record<RowType, number> = { user: 0, system: 0, unknown: 0, assistant: 1, think: 1, tool: 2 };

export const MAP_CELL = 10;
export const MAP_HEIGHT = 30;

/** 缩略图路径：同色方块合并为一条 path，避免上千个 DOM 节点；`turn` 为轮次分隔线。 */
export function buildMinimap(rows: TimelineRow[]): { cls: string; d: string }[] {
  const paths = new Map<string, string>();
  const add = (cls: string, d: string): void => {
    paths.set(cls, (paths.get(cls) ?? "") + d);
  };
  rows.forEach((row, i) => {
    const x = i * MAP_CELL;
    if (row.turn) add("turn", `M${x} 0V${MAP_HEIGHT}`);
    add(row.failed ? "fail" : row.type, `M${x + 1} ${LANES[row.type] * MAP_CELL + 2}h8v6h-8z`);
  });
  return [...paths].map(([cls, d]) => ({ cls, d }));
}
