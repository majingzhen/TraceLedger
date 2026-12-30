import path from "node:path";

const restricted = /(reqwest|ureq|hyper|curl|sentry|update)/i;

// Cargo metadata 解析 target、workspace 和 package 别名，name 总是真实包名。
export function networkViolations(packages, root) {
  const violations = [];
  for (const pkg of packages) {
    const manifest = path.relative(root, pkg.manifest_path).replaceAll("\\", "/");
    for (const { name, rename } of pkg.dependencies) {
      if (pkg.name === "tl-model" && manifest === "crates/tl-model/Cargo.toml" && name === "reqwest") continue;
      if (restricted.test(name) || restricted.test(rename ?? "")) {
        violations.push([manifest, name, rename].filter(Boolean).join(" → "));
      }
    }
  }
  return violations;
}
