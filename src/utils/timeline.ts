// 时间线分组纯函数：tool_result 挂到未配对 tool_call；找不到则成为孤立结果块。
import type { Step } from "../api/types";

export type TextStepKind = "user" | "assistant" | "system" | "unknown";

export interface TextNode {
  kind: "text";
  id: string;
  stepKind: TextStepKind;
  step: Step;
  ts?: string | null;
}

export interface ReasoningNode {
  kind: "reasoning";
  id: string;
  step: Step;
  ts?: string | null;
}

export interface ToolNode {
  kind: "tool";
  id: string;
  call: Step;
  result?: Step;
  ts?: string | null;
}

export interface OrphanResultNode {
  kind: "orphanResult";
  id: string;
  step: Step;
  ts?: string | null;
}

export type TimelineNode = TextNode | ReasoningNode | ToolNode | OrphanResultNode;

function normName(name?: string | null): string {
  return (name ?? "").trim();
}

/** 构建时间线节点列表（保持源步骤顺序）。 */
export function buildTimeline(steps: Step[]): TimelineNode[] {
  const nodes: TimelineNode[] = [];
  const openTools: Array<{ node: ToolNode; order: number }> = [];
  const order = { n: 0 };

  const attach = (toolEntry: { node: ToolNode; order: number }, result: Step) => {
    toolEntry.node.result = result;
    const idx = openTools.indexOf(toolEntry);
    if (idx >= 0) openTools.splice(idx, 1);
  };

  for (let i = 0; i < steps.length; i++) {
    const step = steps[i];
    const baseId = `s${step.index ?? i}-${i}`;
    switch (step.kind) {
      case "user":
      case "assistant":
      case "system":
      case "unknown": {
        nodes.push({
          kind: "text",
          id: baseId,
          stepKind: step.kind,
          step,
          ts: step.ts ?? null,
        });
        break;
      }
      case "reasoning": {
        nodes.push({ kind: "reasoning", id: baseId, step, ts: step.ts ?? null });
        break;
      }
      case "tool_call": {
        const node: ToolNode = { kind: "tool", id: baseId, call: step, ts: step.ts ?? null };
        nodes.push(node);
        openTools.push({ node, order: order.n++ });
        break;
      }
      case "tool_result": {
        let matched: { node: ToolNode; order: number } | undefined;
        const callId = (step.tool_call_id ?? "").trim();
        if (callId) {
          // 按 tool_call_id 匹配最近一个未配对的 tool_call
          for (let k = openTools.length - 1; k >= 0; k--) {
            const entry = openTools[k];
            if ((entry.node.call.tool_call_id ?? "").trim() === callId) {
              matched = entry;
              break;
            }
          }
        }
        if (!matched) {
          // 就近前一个未配对且 tool_name 相同（或都缺省）的 tool_call
          const resName = normName(step.tool_name);
          for (let k = openTools.length - 1; k >= 0; k--) {
            const entry = openTools[k];
            const callName = normName(entry.node.call.tool_name);
            if (callName === resName) {
              matched = entry;
              break;
            }
          }
        }
        if (matched) {
          attach(matched, step);
        } else {
          nodes.push({ kind: "orphanResult", id: baseId, step, ts: step.ts ?? null });
        }
        break;
      }
      default: {
        // 未知 kind 兜底按文本展示
        nodes.push({
          kind: "text",
          id: baseId,
          stepKind: "unknown",
          step,
          ts: step.ts ?? null,
        });
      }
    }
  }
  return nodes;
}

export function toolStatus(result?: Step): "success" | "failed" | "pending" {
  if (!result) return "pending";
  return result.is_error === true ? "failed" : "success";
}
