//! T1-11 架构约束：通过 `cargo metadata` 解析依赖图并断言依赖方向。

use std::collections::{HashMap, HashSet, VecDeque};
use std::process::Command;

use serde_json::Value;

fn cargo_metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("执行 cargo metadata 失败");
    assert!(
        output.status.success(),
        "cargo metadata 退出码非 0：{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata 输出不是合法 JSON")
}

/// 返回 (包名 -> 依赖包名列表) 与包名集合。
fn dependency_graph(metadata: &Value) -> (HashMap<String, Vec<String>>, HashSet<String>) {
    let packages = metadata["packages"].as_array().expect("metadata.packages 应为数组");
    let mut graph: HashMap<String, Vec<String>> = HashMap::new();
    let mut names: HashSet<String> = HashSet::new();
    for pkg in packages {
        let name = pkg["name"].as_str().expect("package.name").to_string();
        names.insert(name.clone());
        let mut deps = Vec::new();
        if let Some(list) = pkg["dependencies"].as_array() {
            for dep in list {
                if let Some(dep_name) = dep["name"].as_str() {
                    deps.push(dep_name.to_string());
                }
            }
        }
        graph.insert(name, deps);
    }
    (graph, names)
}

/// 前缀/传递可达的全部包名（仅遍历图内节点）。
fn reachable(graph: &HashMap<String, Vec<String>>, start: &str) -> HashSet<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    queue.push_back(start.to_string());
    while let Some(current) = queue.pop_front() {
        if let Some(deps) = graph.get(&current) {
            for dep in deps {
                if seen.insert(dep.clone()) {
                    queue.push_back(dep.clone());
                }
            }
        }
    }
    seen
}

fn is_adapter(name: &str) -> bool {
    name.starts_with("tl-adapter-")
}

fn is_forbidden_for_redact(name: &str) -> bool {
    name == "tl-pack" || name == "tl-app" || name == "traceledger" || is_adapter(name)
}

#[test]
fn tl_redact_never_depends_on_pack_adapters_app_or_shell() {
    let metadata = cargo_metadata();
    let (graph, names) = dependency_graph(&metadata);
    assert!(names.contains("tl-redact"), "依赖图中应存在 tl-redact");
    assert!(names.contains("tl-ir"), "依赖图中应存在 tl-ir");

    // 直接依赖
    let direct = graph.get("tl-redact").expect("tl-redact 节点");
    for dep in direct {
        assert!(
            !is_forbidden_for_redact(dep),
            "tl-redact 不得直接依赖 {}（当前直接依赖：{:?}）",
            dep,
            direct
        );
    }
    // 传递依赖（含 dev 依赖）
    let transitive = reachable(&graph, "tl-redact");
    for dep in &transitive {
        assert!(
            !is_forbidden_for_redact(dep),
            "tl-redact 的传递依赖不得包含 {}（可达集合：{:?}）",
            dep,
            transitive
        );
    }
    // 只允许依赖 tl-ir 这一工作区 crate
    let workspace_deps: Vec<&String> = transitive.iter().filter(|d| names.contains(*d)).collect();
    assert_eq!(
        workspace_deps,
        vec![&"tl-ir".to_string()],
        "tl-redact 的工作区依赖应仅有 tl-ir"
    );
}

#[test]
fn adapters_never_depend_on_tl_redact() {
    let metadata = cargo_metadata();
    let (graph, names) = dependency_graph(&metadata);
    let adapters: Vec<String> = names.iter().filter(|n| is_adapter(n)).cloned().collect();
    assert!(!adapters.is_empty(), "应存在至少一个 tl-adapter-* crate");
    for adapter in &adapters {
        let direct = graph.get(adapter).cloned().unwrap_or_default();
        assert!(
            !direct.iter().any(|d| d == "tl-redact"),
            "{} 不得直接依赖 tl-redact（当前直接依赖：{:?}）",
            adapter,
            direct
        );
        let transitive = reachable(&graph, adapter);
        assert!(
            !transitive.contains("tl-redact"),
            "{} 的传递依赖不得包含 tl-redact（可达集合：{:?}）",
            adapter,
            transitive
        );
    }
}

#[test]
fn workspace_crates_have_no_cli_binaries() {
    let metadata = cargo_metadata();
    let packages = metadata["packages"].as_array().unwrap();
    let workspace_members: HashSet<String> = metadata["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    for pkg in packages {
        let id = pkg["id"].as_str().unwrap();
        if !workspace_members.contains(id) {
            continue;
        }
        let name = pkg["name"].as_str().unwrap();
        let targets = pkg["targets"].as_array().unwrap();
        for target in targets {
            let kinds: Vec<&str> = target["kind"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
            if kinds.iter().any(|k| *k == "bin") {
                assert_eq!(name, "traceledger", "仅 src-tauri 主程序允许 [[bin]]，发现：{}", name);
            }
        }
    }
}
