import { test } from "node:test";
import assert from "node:assert/strict";
import path from "node:path";
import { networkViolations } from "./model-boundary.mjs";

function violations(name, file, dependency, rename) {
  return networkViolations([{ name, manifest_path: path.resolve(file), dependencies: [{ name: dependency, rename }] }], process.cwd());
}

test("只有指定的模型 crate 可以引入 reqwest，依赖别名不能绕过检查", () => {
  const file = "crates/tl-model/Cargo.toml";
  assert.deepEqual(violations("tl-model", file, "reqwest"), []);
  assert.deepEqual(violations("tl-model", file, "reqwest", "client"), []);
  assert.equal(violations("tl-model", "other/Cargo.toml", "reqwest").length, 1);
  assert.equal(violations("tl-app", file, "reqwest").length, 1);
  assert.equal(violations("tl-app", "crates/tl-app/Cargo.toml", "reqwest", "client").length, 1);
  for (const dep of ["sentry", "tauri-plugin-updater", "hyper", "curl", "ureq"]) {
    assert.equal(violations("tl-model", file, dep, "reqwest").length, 1);
  }
});
