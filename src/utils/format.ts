import { harnessInfo } from "./harnesses";
// 展示格式化纯函数（全部使用本地时区；缺失值统一显示 —）。

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

export function parseDate(iso?: string | null): Date | null {
  if (!iso) return null;
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? null : d;
}

export function formatDuration(ms?: number | null): string {
  if (ms === null || ms === undefined || Number.isNaN(ms)) return "—";
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${pad2(s)}s`;
  return `${s}s`;
}

export function formatShortTime(iso?: string | null): string {
  const d = parseDate(iso);
  if (!d) return "—";
  return `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

export function formatDateTime(iso?: string | null): string {
  const d = parseDate(iso);
  if (!d) return "—";
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

export function formatClock(iso?: string | null): string {
  const d = parseDate(iso);
  if (!d) return "—";
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

export function formatRelativeTime(iso?: string | null, now: number = Date.now()): string {
  const d = parseDate(iso);
  if (!d) return "—";
  const diff = now - d.getTime();
  if (diff < 0) return "刚刚";
  const sec = Math.floor(diff / 1000);
  if (sec < 60) return "刚刚";
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min} 分钟前`;
  const hour = Math.floor(min / 60);
  if (hour < 24) return `${hour} 小时前`;
  const day = Math.floor(hour / 24);
  if (day < 30) return `${day} 天前`;
  return formatDateTime(iso);
}

export function formatListTime(iso?: string | null, now: Date = new Date()): string {
  const d = parseDate(iso);
  if (!d) return "—";
  const same = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  if (same(d, now)) return `今天 ${hm}`;
  const yesterday = new Date(now.getTime() - 24 * 3600 * 1000);
  if (same(d, yesterday)) return `昨天 ${hm}`;
  return `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${hm}`;
}

export function formatBytes(bytes?: number | null): string {
  if (bytes === null || bytes === undefined || Number.isNaN(bytes)) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(1)} GB`;
}

export function approxSize(bytes?: number | null): string {
  if (bytes === null || bytes === undefined) return "约 0 KB";
  if (bytes >= 1024 * 1024) return `约 ${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `约 ${Math.max(1, Math.ceil(bytes / 1024))} KB`;
}

export function formatElapsed(ms?: number | null): string {
  if (ms === null || ms === undefined || Number.isNaN(ms)) return "—";
  if (ms < 1000) return `${Math.max(0, Math.round(ms))} ms`;
  return `${(ms / 1000).toFixed(1)} s`;
}

export function shortSha(full?: string | null): string {
  if (!full) return "—";
  if (full.length <= 16) return full;
  return `${full.slice(0, 8)}…${full.slice(-8)}`;
}

export function shortHash4(full?: string | null): string {
  if (!full) return "—";
  if (full.length <= 8) return full;
  return `${full.slice(0, 4)}…${full.slice(-4)}`;
}

export function copyText(text: string): void {
  try {
    if (navigator?.clipboard?.writeText) {
      void navigator.clipboard.writeText(text);
      return;
    }
  } catch {
    // 忽略剪贴板拒绝，降级到 execCommand
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    document.body.removeChild(ta);
  } catch {
    // 无可用剪贴板
  }
}

export function greeting(now: Date = new Date()): string {
  const h = now.getHours();
  if (h < 12) return "早上好";
  if (h < 18) return "下午好";
  return "晚上好";
}

export function harnessLabel(harness?: string | null): string {
  return harnessInfo(harness)?.label ?? (harness || "—");
}

export function harnessClass(harness?: string | null): string {
  return harnessInfo(harness)?.short ?? "unknown";
}

export function harnessMark(harness?: string | null): string {
  return harnessInfo(harness)?.mark ?? "?";
}

export function statusLabel(status?: string | null): string {
  if (status === "parsed") return "已解析";
  if (status === "archived") return "仅归档";
  if (status === "failed") return "解析失败";
  return status || "—";
}

export function statusTone(status?: string | null): "green" | "gray" | "red" {
  if (status === "parsed") return "green";
  if (status === "failed") return "red";
  return "gray";
}

export function roleLabel(role?: string | null): string {
  switch (role) {
    case "output":
      return "输出";
    case "input":
      return "输入";
    case "attachment":
      return "附件";
    case "workspace":
      return "工作区";
    default:
      return role || "—";
  }
}

export function roleTone(role?: string | null): "blue" | "gray" | "teal" | "orange" {
  switch (role) {
    case "output":
      return "blue";
    case "attachment":
      return "teal";
    case "workspace":
      return "gray";
    default:
      return "gray";
  }
}

export function profileLabel(profile?: string | null): string {
  return profile === "internal" ? "internal" : "annotation";
}

export function fileNameOf(path: string): string {
  const norm = path.replace(/\\/g, "/");
  const idx = norm.lastIndexOf("/");
  return idx >= 0 ? norm.slice(idx + 1) : norm;
}

export function dirOf(path: string): string {
  const norm = path.replace(/\\/g, "/");
  const idx = norm.lastIndexOf("/");
  return idx > 0 ? norm.slice(0, idx) : "";
}

export function truncateMiddle(text: string, max = 48): string {
  if (text.length <= max) return text;
  const head = Math.ceil((max - 1) / 2);
  const tail = Math.floor((max - 1) / 2);
  return `${text.slice(0, head)}…${text.slice(text.length - tail)}`;
}

export function timeRangeLabel(range: string): string {
  switch (range) {
    case "d7":
      return "近 7 天";
    case "d30":
      return "近 30 天";
    case "d90":
      return "近 90 天";
    default:
      return "全部时间";
  }
}
