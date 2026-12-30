import type { SessionEntry } from "../api/types";
import { fileNameOf } from "./format";

export interface SessionProject {
  key: string;
  path: string;
  name: string;
  count: number;
  order: number;
}

function projectPath(session: SessionEntry): string {
  const path = (session.cwd ?? "").trim().replace(/\\/g, "/").replace(/\/+$/, "");
  if (!path || path === "." || /^[a-z]:$/i.test(path)) return "";
  // WorkBuddy 为独立会话生成的工作目录，例如 WorkBuddy/2026-01-02-03-04-05。
  if (session.harness === "workbuddy" && /(?:^|\/)workbuddy\/\d{4}(?:-\d{2}){5}$/i.test(path)) return "";
  return path;
}

/** 输入按时间倒序，项目按最近会话排序。同名目录保持独立，Windows 路径忽略大小写。 */
export function sessionProjects(sessions: SessionEntry[]) {
  const projects = new Map<string, SessionProject>();
  const rows = sessions.map((session) => {
    const path = projectPath(session);
    const key = /^(?:[a-z]:\/|\/\/)/i.test(path) ? path.toLowerCase() : path;
    let project = projects.get(key);
    if (!project) {
      // 独立会话放在所有具名项目之后。
      project = { key, path, name: fileNameOf(path) || "未分组", count: 0, order: path ? projects.size : sessions.length };
      projects.set(key, project);
    }
    project.count++;
    return { ...session, project };
  });
  return { rows, projects: [...projects.values()].sort((a, b) => a.order - b.order) };
}
