#!/usr/bin/env node
// 发布约束校验（T4-07，无第三方依赖）：
// 1) 唯一模型 HTTP 客户端为 tl-model 的 reqwest，禁遥测 / 自动更新类 crate；
// 2) 除 src-tauri 外壳外无 CLI 入口（[[bin]] / src/bin/）；src-tauri/src 仅允许 main.rs / lib.rs / commands.rs；
// 3) 前端源码（src/）不得出现 fetch( / XMLHttpRequest / 非白名单外部 URL（仅注释与 example.com 测试文本允许，白名单命中仍列出供人工复核）；
// 4) crates/tl-redact/Cargo.toml 不得依赖 adapter / pack / app；
// 5) 测试与 fixtures 不得含真实用户名路径（C:\Users\<name> 与 /Users/<name> 仅允许 alex|testuser|example|Public）；
//    fixtures 下 .zstd 文件逐一列出（≤64 KiB 视为合成夹具，超过则失败待人工复核）。

import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";
import { networkViolations } from "./model-boundary.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SKIP_DIRS = new Set(["node_modules", "target", ".git", "dist", "gen"]);
let failures = 0;

function ok(msg) {
  console.log(`[check-constraints] PASS  ${msg}`);
}
function fail(msg) {
  failures += 1;
  console.error(`[check-constraints] FAIL  ${msg}`);
}
function section(msg) {
  console.log(`\n[check-constraints] == ${msg} ==`);
}

function walkFiles(dir, predicate, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(entry.name)) continue;
      walkFiles(path.join(dir, entry.name), predicate, out);
    } else if (predicate(path.join(dir, entry.name))) {
      out.push(path.join(dir, entry.name));
    }
  }
  return out.sort();
}

function rel(p) {
  return path.relative(ROOT, p).replace(/\\/g, "/");
}

function read(p) {
  return fs.readFileSync(p, "utf8");
}

// ---------- Cargo.toml 依赖解析 ----------
function parseDepNames(text) {
  const names = [];
  let sectionName = "";
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.replace(/#.*$/, "").trim();
    if (!line) continue;
    const sec = line.match(/^\[([^\]]+)\]$/);
    if (sec) {
      sectionName = sec[1].trim();
      const table = sectionName.match(
        /^(?:target\.[^.]+\.)?(?:dependencies|dev-dependencies|build-dependencies)\.([A-Za-z0-9_-]+)$/,
      );
      if (table) names.push(table[1]);
      continue;
    }
    const isDeps = /(^|\.)(dependencies|dev-dependencies|build-dependencies)$/.test(sectionName);
    if (!isDeps) continue;
    const m = line.match(/^([A-Za-z0-9_-]+)\s*=/);
    if (m) names.push(m[1]);
  }
  return names;
}

const manifests = walkFiles(ROOT, (p) => path.basename(p) === "Cargo.toml");
const crateManifests = manifests.filter((p) => rel(p).startsWith("crates/"));
const rootManifest = path.join(ROOT, "Cargo.toml");

// ---------- 1. HTTP / 遥测 / 更新依赖 ----------
section("1. Cargo 模型通信、遥测和更新依赖边界");
{
  const forbidden = /(reqwest|ureq|hyper|curl|sentry|update)/i;
  const { packages } = JSON.parse(execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], { cwd: ROOT, encoding: "utf8" }));
  const bad = networkViolations(packages, ROOT);
  const members = new Set(packages.map((pkg) => rel(pkg.manifest_path)));
  for (const manifest of manifests) {
    if (members.has(rel(manifest))) continue;
    const source = read(manifest);
    const deps = parseDepNames(source);
    for (const match of source.matchAll(/\bpackage\s*=\s*['"]([^'"]+)['"]/g)) deps.push(match[1]);
    for (const dep of deps) {
      if (forbidden.test(dep)) bad.push(`${rel(manifest)} → ${dep}`);
    }
  }
  if (bad.length === 0) {
    ok("仅允许 tl-model 直接依赖 reqwest，已检查 Cargo 包名、别名和清单位置");
  } else {
    fail(`发现被禁止的直接依赖：${bad.join("; ")}`);
  }
}

// ---------- 2. 无 CLI 入口 / src-tauri 薄壳 ----------
section("2. 入口约束（无 CLI；src-tauri/src 仅 main.rs / lib.rs / commands.rs）");
{
  let bad = 0;
  for (const manifest of [...crateManifests, ...(fs.existsSync(rootManifest) ? [rootManifest] : [])]) {
    const dir = path.dirname(manifest);
    const text = read(manifest);
    if (/^\s*\[\[bin\]\]/m.test(text)) {
      fail(`${rel(manifest)} 声明了 [[bin]]（MVP 不提供 CLI）`);
      bad += 1;
    }
    if (fs.existsSync(path.join(dir, "src", "bin"))) {
      fail(`${rel(dir)}/src/bin 存在（MVP 不提供 CLI）`);
      bad += 1;
    }
  }
  const allowed = new Set(["main.rs", "lib.rs", "commands.rs"]);
  const shellDir = path.join(ROOT, "src-tauri", "src");
  const shellFiles = walkFiles(shellDir, (p) => p.endsWith(".rs"));
  const extra = shellFiles.filter((p) => !allowed.has(path.basename(p)));
  if (extra.length > 0) {
    fail(`src-tauri/src 存在业务模块文件：${extra.map(rel).join(", ")}`);
    bad += 1;
  }
  if (bad === 0) {
    ok(`crates/ 下无 [[bin]]/src/bin；src-tauri/src 文件 = [${shellFiles.map((p) => rel(p)).join(", ")}]`);
  }
}

// ---------- 3. 前端网络访问 ----------
section("3. 前端源码（src/）无隐式外发：fetch/XMLHttpRequest/外部 URL");
{
  // 保留行号地去除 JS/TS/CSS/HTML 注释；字符串内容保留（以便识别 URL 文本）
  function stripComments(text) {
    let out = "";
    let state = "normal";
    let quote = "";
    for (let i = 0; i < text.length; i += 1) {
      const ch = text[i];
      const next = text[i + 1] ?? "";
      if (state === "normal") {
        if (ch === "/" && next === "/") {
          state = "line";
          out += "  ";
          i += 1;
          continue;
        }
        if (ch === "/" && next === "*") {
          state = "block";
          out += "  ";
          i += 1;
          continue;
        }
        if (ch === "<" && next === "!" && text[i + 2] === "-" && text[i + 3] === "-") {
          state = "html";
          out += "    ";
          i += 3;
          continue;
        }
        if (ch === '"' || ch === "'" || ch === "`") {
          state = "string";
          quote = ch;
        }
        out += ch;
        continue;
      }
      if (state === "line") {
        if (ch === "\n") {
          state = "normal";
          out += "\n";
        } else {
          out += " ";
        }
        continue;
      }
      if (state === "block") {
        if (ch === "*" && next === "/") {
          state = "normal";
          out += "  ";
          i += 1;
        } else {
          out += ch === "\n" ? "\n" : " ";
        }
        continue;
      }
      if (state === "html") {
        if (ch === "-" && next === "-" && text[i + 2] === ">") {
          state = "normal";
          out += "   ";
          i += 2;
        } else {
          out += ch === "\n" ? "\n" : " ";
        }
        continue;
      }
      // string
      if (ch === "\\") {
        out += ch + (next || "");
        i += 1;
        continue;
      }
      if (ch === quote) {
        state = "normal";
      }
      out += ch;
    }
    return out;
  }

  const webFiles = walkFiles(path.join(ROOT, "src"), (p) => /\.(ts|vue|js|mjs|css|html)$/.test(p) && !p.endsWith(".d.ts"));
  const urlHits = [];
  const badCalls = [];
  for (const file of webFiles) {
    const cleaned = stripComments(read(file));
    const lines = cleaned.split(/\r?\n/);
    lines.forEach((line, idx) => {
      const where = `${rel(file)}:${idx + 1}`;
      if (/\bfetch\s*\(/.test(line) || /\bXMLHttpRequest\b/.test(line)) {
        badCalls.push(`${where} → ${line.trim().slice(0, 120)}`);
      }
      const urlRe = /https?:\/\/[^\s"'`)<>\\)]+/g;
      let m;
      while ((m = urlRe.exec(line)) !== null) {
        const url = m[0];
        let host = "";
        try {
          host = new URL(url.replace(/[[\]()]/g, "")).hostname.toLowerCase();
        } catch {
          host = "";
        }
        const whitelisted = host === "example.com" || host.endsWith(".example.com");
        urlHits.push({ where, url, whitelisted });
      }
    });
  }
  if (badCalls.length > 0) {
    fail(`发现网络调用：\n  ${badCalls.join("\n  ")}`);
  } else {
    ok(`扫描 ${webFiles.length} 个前端源文件：无 fetch( / XMLHttpRequest`);
  }
  if (urlHits.length === 0) {
    ok("非注释代码中无 http(s):// 文本");
  } else {
    const badUrls = urlHits.filter((h) => !h.whitelisted);
    console.log("[check-constraints] 非注释 http(s):// 出现清单（人工复核）：");
    for (const h of urlHits) {
      console.log(`  - ${h.whitelisted ? "[白名单 example.com]" : "[需人工确认]"} ${h.where} → ${h.url}`);
    }
    if (badUrls.length > 0) {
      fail(`存在 ${badUrls.length} 处非 example.com 的外部 URL 文本`);
    } else {
      ok(`共 ${urlHits.length} 处 URL 文本，均为 example.com 测试白名单`);
    }
  }
}

// ---------- 4. tl-redact 依赖边界 ----------
section("4. tl-redact 不依赖 adapter / pack / app");
{
  const manifest = path.join(ROOT, "crates", "tl-redact", "Cargo.toml");
  if (!fs.existsSync(manifest)) {
    fail("缺少 crates/tl-redact/Cargo.toml");
  } else {
    const deps = parseDepNames(read(manifest));
    const bad = deps.filter((d) => /(adapter|pack|app)/i.test(d));
    if (bad.length > 0) {
      fail(`tl-redact 依赖了禁止的 crate：${bad.join(", ")}`);
    } else {
      ok(`tl-redact 直接依赖 = [${deps.join(", ")}]（不含 adapter/pack/app）`);
    }
  }
}

// ---------- 5. 用户名路径 / fixtures .zstd ----------
section("5. 测试与 fixtures 用户名路径白名单；fixtures .zstd 清单");
{
  const scope = [
    ...walkFiles(path.join(ROOT, "fixtures"), () => true),
    ...walkFiles(path.join(ROOT, "crates"), (p) => p.endsWith(".rs")),
    ...walkFiles(path.join(ROOT, "src"), (p) => /\.(ts|vue|js|mjs)$/.test(p)),
    ...walkFiles(path.join(ROOT, "src-tauri"), (p) => p.endsWith(".rs")),
  ];
  const allowed = /^[A-Za-z0-9._-]+$/;
  const whitelist = /^(alex|testuser|example|public)$/i;
  // Windows：C:\Users\<name> 或 JSON/Rust 转义的 C:\\Users\\<name>（排除 [USER_HOME] / <name> 等占位符）
  const winRe = /[A-Za-z]:\\+Users\\+([^\s"'`\\/:;,\[\]<>]+)/gi;
  // Unix：/Users/<name>（排除转义写法中的反斜杠边界不必要，用户名限定为字母数字 . _ -）
  const unixRe = /\/Users\/([\p{L}\p{N}._-]+)/gu;
  const hits = [];
  for (const file of scope) {
    if (/\.(zstd|png|jpe?g|ico|gif|webp|woff2?|exe|dll|bin|zip)$/i.test(file)) continue;
    let text;
    try {
      text = read(file);
    } catch {
      continue;
    }
    if (text.includes("\u0000")) continue;
    const lines = text.split(/\r?\n/);
    lines.forEach((line, idx) => {
      let m;
      winRe.lastIndex = 0;
      while ((m = winRe.exec(line)) !== null) {
        hits.push({ where: `${rel(file)}:${idx + 1}`, kind: "C:\\Users\\", name: m[1] });
      }
      unixRe.lastIndex = 0;
      while ((m = unixRe.exec(line)) !== null) {
        if (!allowed.test(m[1])) continue;
        // 跳过规则源码中的正则定义片段（如 [\\/]Users[\\/]），不构成具体用户名
        hits.push({ where: `${rel(file)}:${idx + 1}`, kind: "/Users/", name: m[1] });
      }
    });
  }
  const badHits = hits.filter((h) => !whitelist.test(h.name));
  if (badHits.length > 0) {
    fail(
      `发现白名单外的用户名路径（共 ${badHits.length} 处）：\n  ${badHits
        .map((h) => `${h.where} → ${h.kind}${h.name}`)
        .join("\n  ")}`,
    );
  } else {
    const names = [...new Set(hits.map((h) => h.name))].sort();
    ok(`扫描 ${scope.length} 个文件：用户名路径命中 ${hits.length} 处，均为白名单 [${names.join(", ")}]`);
  }

  const zstdFiles = walkFiles(path.join(ROOT, "fixtures"), (p) => p.toLowerCase().endsWith(".zstd"));
  console.log("[check-constraints] fixtures .zstd 清单（人工复核：均应≤64 KiB 合成夹具）：");
  const big = [];
  for (const file of zstdFiles) {
    const size = fs.statSync(file).size;
    const small = size <= 64 * 1024;
    if (!small) big.push(file);
    console.log(`  - ${small ? "合成夹具" : "疑似真实会话"} ${rel(file)} (${size} bytes)`);
  }
  if (big.length > 0) {
    fail(`fixtures 下存在超过 64 KiB 的 .zstd 文件：${big.map(rel).join(", ")}`);
  } else {
    ok(`fixtures 下 ${zstdFiles.length} 个 .zstd 文件均为小型合成夹具`);
  }
}

console.log("");
if (failures > 0) {
  console.error(`[check-constraints] 结果：FAIL（${failures} 项未通过）`);
  process.exit(1);
} else {
  console.log("[check-constraints] 结果：PASS（全部约束通过）");
}
