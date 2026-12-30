#!/usr/bin/env node
// 架构依赖守卫（T1-11，可选封装）：等价于 crates/tl-redact/tests/architecture.rs 的断言，
// 供本地/CI 快速检查；权威门禁仍是 `cargo test -p tl-redact --test architecture`。
//
// 规则：
// 1. tl-redact 的直接与传递依赖（仅看 workspace 内成员）不得含 tl-pack、tl-adapter-*、tl-app、src-tauri(主 crate traceledger)；
// 2. 任何 tl-adapter-* 不得依赖 tl-redact；
// 3. workspace 内所有 crate 不得声明 bin / 命令行入口。

import { execFileSync } from "node:child_process";
import process from "node:process";
import { networkViolations } from "./model-boundary.mjs";

function fail(message) {
  console.error(`[check-arch] FAIL: ${message}`);
  process.exitCode = 1;
}

let metadata;
try {
  const raw = execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], {
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
  });
  metadata = JSON.parse(raw);
} catch (error) {
  console.error("[check-arch] 无法执行 `cargo metadata`：", error?.message ?? error);
  process.exit(2);
}

const packages = metadata.packages ?? [];
for (const violation of networkViolations(packages, process.cwd())) fail(violation);
for (const pkg of packages) {
  if (pkg.name !== "tl-app" && pkg.dependencies.some((dep) => dep.name === "tl-model")) {
    fail(pkg.name + " 不可直接依赖 tl-model");
  }
}
const byId = new Map(packages.map((pkg) => [pkg.id, pkg]));
const workspaceNames = new Set(packages.map((pkg) => pkg.name));
if (workspaceDeps("tl-model").length) fail("模型通信模块不得依赖其它工作区模块");

function workspaceDeps(name) {
  const pkg = packages.find((p) => p.name === name);
  if (!pkg) return [];
  return pkg.dependencies
    .map((dep) => dep.name)
    .filter((dep) => workspaceNames.has(dep))
    .sort();
}

function transitiveWorkspaceDeps(name) {
  const seen = new Set();
  const queue = [...workspaceDeps(name)];
  while (queue.length > 0) {
    const dep = queue.shift();
    if (seen.has(dep)) continue;
    seen.add(dep);
    for (const next of workspaceDeps(dep)) {
      if (!seen.has(next) && next !== name) queue.push(next);
    }
  }
  return [...seen].sort();
}

const forbiddenForRedact = (name) =>
  name === "tl-model" ||
  name === "tl-pack" ||
  name === "tl-app" ||
  name === "traceledger" ||
  name.startsWith("tl-adapter-");

// 1. tl-redact 依赖边界
if (workspaceNames.has("tl-redact")) {
  const deps = workspaceDeps("tl-redact");
  const trans = transitiveWorkspaceDeps("tl-redact");
  const all = [...new Set([...deps, ...trans])];
  const bad = all.filter(forbiddenForRedact);
  if (bad.length > 0) {
    fail(`tl-redact 依赖了禁止的 crate：${bad.join(", ")}`);
  } else {
    console.log(`[check-arch] tl-redact workspace deps = [${deps.join(", ")}]（传递：[${trans.join(", ")}]）`);
  }
} else {
  fail("workspace 缺少 tl-redact");
}

// 2. adapter 不得依赖 tl-redact
for (const pkg of packages) {
  if (!pkg.name.startsWith("tl-adapter-")) continue;
  const all = [...new Set([...workspaceDeps(pkg.name), ...transitiveWorkspaceDeps(pkg.name)])];
  if (all.includes("tl-redact")) {
    fail(`${pkg.name} 不得依赖 tl-redact（实际依赖含 tl-redact）`);
  }
}

// 3. 不得存在命令行入口（仅检查 crates/ 下的库 crate；src-tauri 的桌面 GUI 壳不属于 CLI）
const MANIFEST_SEP = process.platform === "win32" ? "\\" : "/";
for (const pkg of packages) {
  if (!String(pkg.manifest_path ?? "").includes(`${MANIFEST_SEP}crates${MANIFEST_SEP}`)) continue;
  const targets = pkg.targets ?? [];
  const bins = targets.filter((t) => Array.isArray(t.kind) ? t.kind.includes("bin") : t.kind === "bin");
  if (bins.length > 0) {
    fail(`${pkg.name} 声明了 bin 目标：${bins.map((b) => b.name).join(", ")}（MVP 无 CLI）`);
  }
}

if (process.exitCode !== 1) {
  console.log(`[check-arch] PASS（检查 ${packages.length} 个 workspace crate）`);
}
