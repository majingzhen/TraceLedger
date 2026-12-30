import { describe, expect, it } from "vitest";
import { parseUnifiedDiff, visibleDiffLines } from "./diff";

const NEW_FILE_PATCH = [
  "diff --git a/src/new.ts b/src/new.ts",
  "new file mode 100644",
  "index 0000000..3b18e51",
  "--- /dev/null",
  "+++ b/src/new.ts",
  "@@ -0,0 +1,3 @@",
  "+export const a = 1;",
  "+export const b = 2;",
  "+export const c = 3;",
].join("\n");

const MODIFY_PATCH = [
  "diff --git a/src/app.ts b/src/app.ts",
  "index 3a1f2b4..7c9d0e1 100644",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -10,4 +10,5 @@ function main() {",
  " const x = 1;",
  "-const y = 2;",
  "+const y = 3;",
  "+const z = 4;",
  " return x + y + z;",
  " }",
].join("\n");

describe("parseUnifiedDiff", () => {
  it("空 patch 返回空数组", () => {
    expect(parseUnifiedDiff(undefined)).toEqual([]);
    expect(parseUnifiedDiff(null)).toEqual([]);
    expect(parseUnifiedDiff("")).toEqual([]);
  });

  it("文件头（diff --git / index / --- / +++）不进入正文", () => {
    const lines = parseUnifiedDiff(MODIFY_PATCH);
    expect(lines.length).toBeGreaterThan(0);
    expect(lines[0].kind).toBe("hunk");
    const texts = lines.map((l) => l.text).join("\n");
    expect(texts).not.toContain("diff --git");
    expect(texts).not.toContain("index ");
    expect(texts).not.toContain("--- a/src/app.ts");
    expect(texts).not.toContain("+++ b/src/app.ts");
    expect(lines.some((l) => l.kind === "meta")).toBe(false);
  });

  it("hunk 行号解析：含 `-0,0` 新文件场景", () => {
    const lines = parseUnifiedDiff(NEW_FILE_PATCH);
    expect(lines[0]).toEqual({ kind: "hunk", text: "@@ -0,0 +1,3 @@" });
    const adds = lines.filter((l) => l.kind === "add");
    expect(adds).toHaveLength(3);
    expect(adds.map((l) => l.newNo)).toEqual([1, 2, 3]);
    expect(adds.every((l) => l.oldNo === undefined)).toBe(true);
    expect(adds.map((l) => l.text)).toEqual([
      "export const a = 1;",
      "export const b = 2;",
      "export const c = 3;",
    ]);
  });

  it("ctx / del / add 行号按规则递增", () => {
    const lines = parseUnifiedDiff(MODIFY_PATCH);
    expect(lines.map((l) => [l.kind, l.oldNo, l.newNo])).toEqual([
      ["hunk", undefined, undefined],
      ["ctx", 10, 10],
      ["del", 11, undefined],
      ["add", undefined, 11],
      ["add", undefined, 12],
      ["ctx", 12, 13],
      ["ctx", 13, 14],
    ]);
    expect(lines[2].text).toBe("const y = 2;");
    expect(lines[3].text).toBe("const y = 3;");
    expect(lines[1].text).toBe("const x = 1;");
  });

  it("多个 hunk 重新设定起始行号", () => {
    const patch = [
      "diff --git a/a.txt b/a.txt",
      "@@ -1,2 +1,2 @@",
      " a",
      "-b",
      "+B",
      "@@ -20,2 +20,3 @@",
      " x",
      "+y",
      " z",
    ].join("\n");
    const lines = parseUnifiedDiff(patch);
    const hunks = lines.filter((l) => l.kind === "hunk");
    expect(hunks.map((h) => h.text)).toEqual(["@@ -1,2 +1,2 @@", "@@ -20,2 +20,3 @@"]);
    const after = lines.slice(lines.indexOf(hunks[1]) + 1);
    expect(after.map((l) => [l.kind, l.oldNo, l.newNo])).toEqual([
      ["ctx", 20, 20],
      ["add", undefined, 21],
      ["ctx", 21, 22],
    ]);
  });

  it("`\\ No newline at end of file` 记为 meta，不占行号、不串行", () => {
    const patch = [
      "diff --git a/x.ts b/x.ts",
      "@@ -1,2 +1,3 @@",
      " a",
      "-old",
      "+new1",
      "\\ No newline at end of file",
      "+new2",
    ].join("\n");
    const lines = parseUnifiedDiff(patch);
    expect(lines.map((l) => l.kind)).toEqual(["hunk", "ctx", "del", "add", "meta", "add"]);
    const meta = lines[4];
    expect(meta.text).toBe("\\ No newline at end of file");
    expect(meta.oldNo).toBeUndefined();
    expect(meta.newNo).toBeUndefined();
    // meta 之后的 add 行继续按新行号递增，不串行
    expect(lines[3].newNo).toBe(2);
    expect(lines[5].newNo).toBe(3);
    // visibleDiffLines 过滤 meta
    expect(visibleDiffLines(lines).some((l) => l.kind === "meta")).toBe(false);
    expect(visibleDiffLines(lines)).toHaveLength(5);
  });

  it("`diff --git` 之后的新文件头不会并入前一个 hunk，空上下文行按 ctx 计数", () => {
    const patch = [
      "diff --git a/a.txt b/a.txt",
      "@@ -1,2 +1,2 @@",
      " a",
      "-b",
      "+B",
      "diff --git a/b.txt b/b.txt",
      "index 1111111..2222222 100644",
      "--- a/b.txt",
      "+++ b/b.txt",
      "@@ -5,2 +5,3 @@",
      " x",
      "",
      "+z",
    ].join("\n");
    const lines = parseUnifiedDiff(patch);
    expect(lines.map((l) => l.kind)).toEqual(["hunk", "ctx", "del", "add", "hunk", "ctx", "ctx", "add"]);
    // 第二个 hunk 内空行按上下文空行占行号
    expect(lines[6]).toMatchObject({ kind: "ctx", oldNo: 6, newNo: 6, text: "" });
    expect(lines[7]).toMatchObject({ kind: "add", newNo: 7, text: "z" });
  });

  it("CRLF 行尾与末尾换行不会产生多余正文行", () => {
    const patch = "diff --git a/a.txt b/a.txt\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n";
    const lines = parseUnifiedDiff(patch);
    expect(lines).toEqual([
      { kind: "hunk", text: "@@ -1 +1 @@" },
      { kind: "del", oldNo: 1, newNo: undefined, text: "a" },
      { kind: "add", oldNo: undefined, newNo: 1, text: "b" },
    ]);
  });
});
