export const harnesses = [
  { id: "dsh", label: "DSH", short: "dsh", mark: "D", root: "~/.dsh", desc: "默认读取 $DSH_HOME，否则使用 ~/.dsh" },
  { id: "workbuddy", label: "WorkBuddy", short: "wb", mark: "W", root: "~/.workbuddy", desc: "候选路径逐一探测，可手动覆盖" },
  { id: "codex", label: "Codex", short: "codex", mark: "C", root: "~/.codex", desc: "CLI 和桌面端共用 $CODEX_HOME 或 ~/.codex 下的会话与归档" },
  { id: "claude_code", label: "Claude Code", short: "claude_code", mark: "CC", root: "~/.claude", desc: "CLI 和桌面端的 Code 会话，默认读取 ~/.claude/projects" },
  { id: "claude_desktop", label: "Claude 桌面", short: "claude_desktop", mark: "Cl", root: "~/Claude", desc: "Claude 本地会话日志，或包含 conversations.json 的导出解压目录" },
] as const;

export type HarnessId = (typeof harnesses)[number]["id"];
export function harnessInfo(id?: string | null) {
  return harnesses.find((item) => item.id === id);
}
