import { describe, expect, it } from "vitest";
import { mount } from "@vue/test-utils";
import GitPanel from "./GitPanel.vue";
import type { GitInfo } from "../../api/types";

function makeGit(over: Partial<GitInfo> = {}): GitInfo {
  return {
    base_sha: "a".repeat(40),
    head_sha: "b".repeat(40),
    commits: [
      { sha: "old1111111111111111111111111111111111111", short_sha: "old1111", time: "2026-12-24T15:00:00Z", message: "older commit" },
      { sha: "new2222222222222222222222222222222222222", short_sha: "new2222", time: "2026-12-24T16:30:00Z", message: "newer <b>commit</b>" },
    ],
    diff_refs: [
      {
        path: "src/app.ts",
        additions: 2,
        deletions: 1,
        patch: [
          "diff --git a/src/app.ts b/src/app.ts",
          "index 1111111..2222222 100644",
          "--- a/src/app.ts",
          "+++ b/src/app.ts",
          "@@ -1,2 +1,3 @@",
          " const a = 1;",
          "-const b = 2;",
          "+const b = 3;",
          "+const c = 4;",
          "\\ No newline at end of file",
        ].join("\n"),
      },
    ],
    ...over,
  };
}

describe("GitPanel", () => {
  it("commits 倒序（最新在前），短 hash 胶囊带完整 sha title，message 按文本渲染", () => {
    const w = mount(GitPanel, { props: { git: makeGit() } });
    const items = w.findAll('[data-testid="git-commit"]');
    expect(items).toHaveLength(2);
    expect(items[0].get('[data-testid="commit-short"]').text()).toBe("new2222");
    expect(items[0].text()).toContain("newer <b>commit</b>");
    expect(items[0].find("b").exists()).toBe(false);
    expect(items[1].get('[data-testid="commit-short"]').text()).toBe("old1111");
    expect(items[0].get('[data-testid="commit-short"]').attributes("title")).toBe(
      "new2222222222222222222222222222222222222",
    );
    // 时间格式 YYYY-MM-DD HH:mm
    expect(items[0].find(".who").text()).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
  });

  it("diff 卡：文件名、+N −M、hunk/add/del/ctx/meta 行渲染与行号", () => {
    const w = mount(GitPanel, { props: { git: makeGit() } });
    const card = w.get('[data-testid="diff-card"]');
    expect(card.get(".fname").text()).toBe("src/app.ts");
    expect(card.get(".fname").attributes("title")).toBe("src/app.ts");
    expect(card.get(".diff-stat .add").text()).toBe("+2");
    expect(card.get(".diff-stat .del").text()).toBe("−1");
    const rows = card.findAll('[data-testid="diff-row"]');
    expect(rows.map((r) => r.classes().find((c) => ["hunk", "add", "del", "ctx", "meta"].includes(c)))).toEqual([
      "hunk",
      "ctx",
      "del",
      "add",
      "add",
      "meta",
    ]);
    expect(rows[0].text()).toContain("@@ -1,2 +1,3 @@");
    expect(rows[1].text()).toContain("const a = 1;");
    expect(rows[1].findAll(".ln").map((n) => n.text())).toEqual(["1", "1"]);
    expect(rows[2].text()).toContain("−");
    expect(rows[2].text()).toContain("const b = 2;");
    expect(rows[2].findAll(".ln").map((n) => n.text())).toEqual(["2", ""]);
    expect(rows[3].text()).toContain("+");
    expect(rows[3].text()).toContain("const b = 3;");
    expect(rows[3].findAll(".ln").map((n) => n.text())).toEqual(["", "2"]);
    expect(rows[4].findAll(".ln").map((n) => n.text())).toEqual(["", "3"]);
    expect(rows[5].text()).toContain("\\ No newline at end of file");
    // 源 patch 的文件头不进入正文
    expect(card.get(".diff").text()).not.toContain("diff --git");
    expect(card.get(".diff").text()).not.toContain("--- a/src/app.ts");
  });

  it("XSS 文本按纯文本渲染，不产生 img / script 节点", () => {
    const git = makeGit({
      diff_refs: [
        {
          path: "x.md",
          additions: 1,
          deletions: 0,
          patch: "@@ -0,0 +1 @@\n+<img src=x onerror=alert(1)> <script>alert(1)</script>",
        },
      ],
    });
    const w = mount(GitPanel, { props: { git } });
    const diff = w.get(".diff");
    expect(diff.text()).toContain("<img src=x onerror=alert(1)>");
    expect(w.findAll("img").length).toBe(0);
    expect(w.findAll("script").length).toBe(0);
  });

  it("仅提交无文本差异时显示提示；空 diff_refs 不渲染 diff 卡", () => {
    const w = mount(GitPanel, { props: { git: makeGit({ diff_refs: [] }) } });
    expect(w.findAll('[data-testid="git-commit"]')).toHaveLength(2);
    expect(w.get('[data-testid="git-no-diff"]').text()).toBe("该提交未产生文本差异");
    expect(w.findAll('[data-testid="diff-card"]')).toHaveLength(0);
  });

  it("单文件超过 2000 行时只渲染前 2000 行并提示总数", () => {
    const body = Array.from({ length: 2005 }, (_, i) => `+line ${i + 1}`).join("\n");
    const git = makeGit({
      diff_refs: [{ path: "big.txt", additions: 2005, deletions: 0, patch: `@@ -0,0 +1,2005 @@\n${body}` }],
    });
    const w = mount(GitPanel, { props: { git } });
    // 2005 个 add + 1 个 hunk = 2006 行，截到前 2000 行
    expect(w.findAll('[data-testid="diff-row"]')).toHaveLength(2000);
    expect(w.get('[data-testid="diff-truncated"]').text()).toBe("仅显示前 2000 行 · 共 2006 行");
  });

  it.each([
    ["not_a_git_repo", "会话工作目录不在 Git 仓库内"],
    ["no_commits_matched", "会话时间窗内没有涉及关联文件的提交"],
    ["missing_time_window", "会话缺少起止时间，无法匹配提交"],
    ["git_unavailable", "未检测到 Git 命令，无法完成提交对齐"],
  ])("无 git 且原因码 %s → 显示未关联 Git 与原因文案", (code, text) => {
    const w = mount(GitPanel, { props: { git: null, reason: code } });
    expect(w.get('[data-testid="git-empty"]').text()).toContain("未关联 Git");
    expect(w.get('[data-testid="git-empty-reason"]').text()).toBe(text);
    expect(w.get('[data-testid="git-howto"]').text()).toContain("如何关联");
    expect(w.find('[data-testid="diff-card"]').exists()).toBe(false);
  });

  it("无 git 且无原因码时显示默认原因", () => {
    const w = mount(GitPanel, { props: { git: null, reason: null } });
    expect(w.get('[data-testid="git-empty-reason"]').text()).toBe("未找到与本会话关联的 Git 提交");
  });
});
