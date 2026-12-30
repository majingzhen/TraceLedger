// JSON 展示辅助：格式化与逐 token 着色（不生成 HTML，组件按文本节点渲染）。

export type JsonTokenClass = "" | "tok-k" | "tok-s" | "tok-n" | "tok-p" | "tok-c";

export interface JsonToken {
  text: string;
  cls: JsonTokenClass;
}

export interface JsonLine {
  tokens: JsonToken[];
  text: string;
}

/** 将任意值转成适合展示的 JSON 文本：字符串尝试解析 JSON，失败则原样返回。 */
export function prettyJsonValue(value: unknown): string {
  if (value === undefined) return "";
  if (value === null) return "null";
  if (typeof value === "string") {
    const trimmed = value.trim();
    if (trimmed && (trimmed.startsWith("{") || trimmed.startsWith("[") || trimmed.startsWith('"'))) {
      try {
        return JSON.stringify(JSON.parse(value), null, 2);
      } catch {
        return value;
      }
    }
    return value;
  }
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function tokenizeLine(line: string): JsonToken[] {
  const tokens: JsonToken[] = [];
  const re = /("(?:\\.|[^"\\])*")(\s*:)?|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)|\b(true|false|null)\b|(\{|\}|\[|\]|,)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  const push = (text: string, cls: JsonTokenClass) => {
    if (text) tokens.push({ text, cls });
  };
  while ((m = re.exec(line)) !== null) {
    if (m.index > last) push(line.slice(last, m.index), "");
    if (m[1] !== undefined) {
      if (m[2] !== undefined) {
        push(m[1], "tok-k");
        push(m[2], "tok-p");
      } else {
        push(m[1], "tok-s");
      }
    } else if (m[3] !== undefined) {
      push(m[3], "tok-n");
    } else if (m[4] !== undefined) {
      push(m[4], m[4] === "null" ? "tok-c" : "tok-n");
    } else if (m[5] !== undefined) {
      push(m[5], "tok-p");
    }
    last = re.lastIndex;
  }
  if (last < line.length) push(line.slice(last), "");
  if (tokens.length === 0) tokens.push({ text: line, cls: "" });
  return tokens;
}

/** 把值格式化为带 token 的行数组（用于参数 / 结果展示）。 */
export function highlightJson(value: unknown): JsonLine[] {
  const text = prettyJsonValue(value);
  return text.split("\n").map((line) => ({
    tokens: tokenizeLine(line),
    text: line,
  }));
}

/** 纯文本按行拆分（不解析 JSON），用于长文本展示。 */
export function plainLines(text: string): JsonLine[] {
  return text.split("\n").map((line) => ({
    tokens: [{ text: line || " ", cls: "" as JsonTokenClass }],
    text: line,
  }));
}
