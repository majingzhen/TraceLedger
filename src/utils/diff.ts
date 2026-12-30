// 统一 diff 解析纯函数：把 unified diff 文本解析为带行号的展示行。
// 仅做文本解析，不执行任何 HTML 渲染（调用方以文本节点渲染，防 XSS）。

export type DiffLineKind = "hunk" | "add" | "del" | "ctx" | "meta";

export interface DiffLine {
  kind: DiffLineKind;
  /** 旧文件行号（del / ctx 有效） */
  oldNo?: number;
  /** 新文件行号（add / ctx 有效） */
  newNo?: number;
  /** 行内容：add/del/ctx 已去掉前缀标记；hunk 保留 `@@ ... @@` 原文 */
  text: string;
}

const HUNK_RE = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;

function stripCR(line: string): string {
  return line.endsWith("\r") ? line.slice(0, -1) : line;
}

/**
 * 解析 unified diff：
 * - 文件头（`diff --git` / `index` / `---` / `+++` / mode / rename 等）丢弃，不进入正文；
 * - `@@ -a,b +c,d @@` 解析旧/新起始行号并作为 hunk 行；
 * - `+` / `-` / 空格 行按 oldNo/newNo 递增；
 * - `\ No newline at end of file` 记为 meta，不递增行号、不串行；
 * - 空 patch 返回空数组。
 */
export function parseUnifiedDiff(patch?: string | null): DiffLine[] {
  if (!patch) return [];
  const rawLines = patch.split("\n");
  // 末尾换行产生的空串不是内容行
  if (rawLines.length > 0 && rawLines[rawLines.length - 1] === "") rawLines.pop();
  const out: DiffLine[] = [];
  let inHunk = false;
  let oldLine = 0;
  let newLine = 0;

  for (const raw of rawLines) {
    const line = stripCR(raw);
    if (!inHunk) {
      const m = HUNK_RE.exec(line);
      if (m) {
        inHunk = true;
        oldLine = Number(m[1] ?? "0");
        newLine = Number(m[3] ?? "0");
        out.push({ kind: "hunk", text: line });
        continue;
      }
      // 文件头 / 元信息：丢弃（不进入正文）
      continue;
    }
    if (HUNK_RE.test(line)) {
      const m = HUNK_RE.exec(line)!;
      oldLine = Number(m[1] ?? "0");
      newLine = Number(m[3] ?? "0");
      out.push({ kind: "hunk", text: line });
      continue;
    }
    if (line.startsWith("diff --git ")) {
      inHunk = false;
      continue;
    }
    if (line.startsWith("\\")) {
      // `\ No newline at end of file`：不占行号，不打断后续行
      out.push({ kind: "meta", text: line });
      continue;
    }
    if (line.startsWith("+")) {
      out.push({ kind: "add", newNo: newLine, text: line.slice(1) });
      newLine += 1;
      continue;
    }
    if (line.startsWith("-")) {
      out.push({ kind: "del", oldNo: oldLine, text: line.slice(1) });
      oldLine += 1;
      continue;
    }
    if (line.startsWith(" ")) {
      out.push({ kind: "ctx", oldNo: oldLine, newNo: newLine, text: line.slice(1) });
      oldLine += 1;
      newLine += 1;
      continue;
    }
    if (line === "") {
      // hunk 内空行按上下文空行处理
      out.push({ kind: "ctx", oldNo: oldLine, newNo: newLine, text: "" });
      oldLine += 1;
      newLine += 1;
      continue;
    }
    // 其余（极少见的结构行）记为 meta，避免误当正文
    out.push({ kind: "meta", text: line });
  }
  return out;
}

/** 过滤出用于展示的行（去掉 meta 行）。 */
export function visibleDiffLines(lines: DiffLine[]): DiffLine[] {
  return lines.filter((l) => l.kind !== "meta");
}
