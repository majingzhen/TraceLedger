//! P1 黄金测试（G1 硬门禁）：合成夹具 → 逐字节快照、确定性、端到端门禁 PASS 与抽检。

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{TimeZone, Utc};
use regex::Regex;
use serde_json::Value;

use tl_ir::{FileRole, Profile, RunIR};
use tl_redact::{
    decide_files, redact_diff, redact_json_value, redact_path_str, rescan_dir, run_gate,
    scan_heuristics, DetectCtx, FileAction, FileInput, FilePolicy, HeuristicInput, Hit,
    Lexicon, RedactReport, ReportBuilder, RescanStatus, RuleSet, SessionMap,
};

// ---------------------------------------------------------------------------
// 公共工具
// ---------------------------------------------------------------------------

static CWD_LOCK: Mutex<()> = Mutex::new(());

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("仓库根目录应存在")
}

fn fixtures_dir() -> PathBuf {
    repo_root().join("fixtures/redact")
}

fn fixed_clock() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 25, 10, 0, 0).unwrap()
}

fn update_golden() -> bool {
    env::var("UPDATE_GOLDEN").map(|v| v == "1").unwrap_or(false)
}

/// 快照比对：默认严格逐字节比较（缺失即失败）；仅 `UPDATE_GOLDEN=1` 时允许重写。
fn assert_snapshot(name: &str, actual: &str) {
    let path = fixtures_dir().join("expected").join(name);
    if update_golden() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, actual).expect("写入黄金快照失败");
        eprintln!("[UPDATE_GOLDEN] 已重写快照 {}", path.display());
        return;
    }
    let expected = fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "缺少黄金快照 {}（{}）；如需生成请设置 UPDATE_GOLDEN=1 运行",
            path.display(),
            e
        )
    });
    assert_eq!(
        actual, expected,
        "输出与黄金快照 {} 不一致（如为预期变更，请用 UPDATE_GOLDEN=1 重生成并复核）",
        name
    );
}

fn builtin() -> (RuleSet, Lexicon) {
    (RuleSet::builtin().unwrap(), Lexicon::builtin().unwrap())
}

fn redact_run(
    ruleset: &RuleSet,
    lexicon: &Lexicon,
    profile: Profile,
) -> (String, Vec<Hit>, RunIR) {
    let raw = fs::read_to_string(fixtures_dir().join("sample_run.json")).expect("读取 sample_run.json");
    let run: RunIR = serde_json::from_str(&raw).expect("sample_run.json 必须是合法 RunIR");
    let round_trip: RunIR = serde_json::from_str(&serde_json::to_string(&run).unwrap()).unwrap();
    assert_eq!(run, round_trip, "RunIR 序列化往返应一致");

    let mut value = serde_json::to_value(&run).expect("RunIR 转 Value");
    let ctx = DetectCtx::new(ruleset, lexicon, profile);
    let mut map = SessionMap::new();
    let hits = redact_json_value(&mut value, &ctx, &mut map);
    let mut text = serde_json::to_string_pretty(&value).expect("Value 序列化");
    text.push('\n');
    (text, hits, run)
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap(),
    }
}

fn heuristic_inputs(run: &RunIR) -> Vec<HeuristicInput> {
    let mut inputs = Vec::new();
    for (i, step) in run.steps.iter().enumerate() {
        if let Some(text) = &step.text {
            inputs.push(HeuristicInput::new(format!("steps[{i}].text"), text.clone()));
        }
        if let Some(args) = &step.args {
            inputs.push(HeuristicInput::new(format!("steps[{i}].args"), value_text(args)));
        }
        if let Some(result) = &step.result {
            inputs.push(HeuristicInput::new(
                format!("steps[{i}].result"),
                value_text(result),
            ));
        }
    }
    for rel in FIXTURE_TEXT_FILES {
        let content = fs::read_to_string(fixtures_dir().join("files").join(rel))
            .unwrap_or_else(|e| panic!("读取夹具 {} 失败：{}", rel, e));
        inputs.push(HeuristicInput::new(format!("file:{rel}"), content));
    }
    inputs
}

/// 夹具文本文件（相对 `fixtures/redact/files`，按固定顺序处理与扫描）。
const FIXTURE_TEXT_FILES: [&str; 2] = ["src/星海银行/adapter.ts", "docs/notes.md"];
/// 文件管线输入（固定顺序）。
const FIXTURE_FILE_INPUTS: [&str; 4] = [
    "src/星海银行/adapter.ts",
    "docs/notes.md",
    "config/.env",
    "assets/logo.png",
];

fn build_report(ruleset: &RuleSet, lexicon: &Lexicon, ctx: &DetectCtx, hits: &[Hit], run: &RunIR) -> RedactReport {
    let heuristics = scan_heuristics(&heuristic_inputs(run), ctx);
    let mut builder = ReportBuilder::new(ruleset, lexicon, Profile::Annotation);
    builder.add_hits(hits);
    builder.add_samples(hits);
    builder.add_heuristics(heuristics);
    builder.finish(fixed_clock())
}

fn pretty<T: serde::Serialize>(value: &T) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("序列化失败");
    text.push('\n');
    text
}

/// annotation 包内绝不允许出现的原始敏感串（全部为合成假数据）。
const ANN_FORBIDDEN: &[&str] = &[
    "13812345678",
    "13900001111",
    "alice@example.com",
    "bob@example.com",
    "11010519491231002X",
    "4111111111111111",
    "sk-proj-abcdefghijklmnop1234",
    "sk-abcdefghijklmnop1234",
    "AKIAIOSFODNN7EXAMPLE",
    "eyJhbGciOiJIUzI1NiJ9",
    "BEGIN RSA PRIVATE KEY",
    "MIIEpAIBAAKCAQEA",
    "s3cret",
    "alex",
    "bob",
    "星海银行",
    "project aurora",
    "Project Aurora",
    "灵图内部",
    "EMP-12345",
    "青禾计划",
    "token=abc",
    "token=xyz",
    "u:p@",
    "page=2",
    "#frag",
    "#top",
    "192.168.1.10",
    "10.0.0.5",
    "172.16.0.9",
    "8.8.8.8",
    "203.0.113.5",
];

/// 强 PII / 凭据 / 用户名 / URL 敏感段：internal 档同样不得出现。
const INTERNAL_FORBIDDEN: &[&str] = &[
    "13812345678",
    "13900001111",
    "alice@example.com",
    "bob@example.com",
    "11010519491231002X",
    "4111111111111111",
    "sk-proj-abcdefghijklmnop1234",
    "sk-abcdefghijklmnop1234",
    "AKIAIOSFODNN7EXAMPLE",
    "eyJhbGciOiJIUzI1NiJ9",
    "BEGIN RSA PRIVATE KEY",
    "MIIEpAIBAAKCAQEA",
    "s3cret",
    "alex",
    "bob",
    "token=abc",
    "token=xyz",
    "u:p@",
    "8.8.8.8",
    "203.0.113.5",
];

// ---------------------------------------------------------------------------
// 黄金测试：逐字节快照 + 确定性
// ---------------------------------------------------------------------------

#[test]
fn golden_annotation_run_matches_snapshot_and_is_deterministic() {
    let (ruleset, lexicon) = builtin();
    let (text, hits, _) = redact_run(&ruleset, &lexicon, Profile::Annotation);
    let (text_again, hits_again, _) = redact_run(&ruleset, &lexicon, Profile::Annotation);
    assert_eq!(text, text_again, "两次运行应逐字节一致");
    assert_eq!(hits, hits_again, "两次命中记录应一致");
    assert_snapshot("annotation_run.json", &text);

    assert!(!hits.is_empty());
    for raw in ANN_FORBIDDEN {
        assert!(!text.contains(raw), "annotation 快照不应包含原文：{}", raw);
    }
    // 占位符与结构化结果
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["cwd"], "C:\\Users\\[USER_HOME]\\proj\\[CLIENT_1]");
    assert_eq!(v["source"]["path"], "/Users/[USER_HOME]/.dsh/sessions/run-001.jsonl");
    assert_eq!(v["steps"][0]["text"], "帮 [CLIENT_1]APP 登录页加个埋点，结果同步给 [EMAIL_1]，联调手机 [PHONE_1]");
    assert_eq!(v["steps"][2]["args"]["command"], "curl -s -H 'Authorization: Bearer [SECRET_1]' 'https://api.example.com/v1'");
    assert_eq!(v["steps"][3]["result"]["env"]["path"], "/Users/[USER_HOME]/[CLIENT_1]/secret.txt");
    assert_eq!(
        v["steps"][3]["result"]["env"]["workspace"],
        "C:\\Users\\[USER_HOME]\\proj\\[CLIENT_1]"
    );
    assert_eq!(
        v["steps"][3]["result"]["cwd"],
        "C:\\Users\\[USER_HOME]\\proj\\[CLIENT_1]\\a.java"
    );
    assert_eq!(v["files"][0]["path"], "src/[CLIENT_1]/adapter.ts");
    assert_eq!(
        v["files"][1]["path"],
        "C:\\Users\\[USER_HOME]\\proj\\[CLIENT_1]\\docs\\notes.md"
    );
    assert_eq!(v["steps"][6]["kind"], "unknown");
    assert_eq!(v["steps"][6]["raw_type"], "weird_payload");
    // 业务词被拆分的片段、禁用词、默认规则集下的 custom、非法卡号、版本号均保留
    let full = text.as_str();
    assert!(full.contains("[CLIENT_1]上海分行"));
    assert!(full.contains("workmind-internal"));
    assert!(full.contains("CUST-7788"));
    assert!(full.contains("4111111111111112"));
    assert!(full.contains("v1.2.3.4"));
    assert!(full.contains("[IP_2]:8080"));
    assert!(full.contains("127.0.0.1"));
    assert!(full.contains("0.0.0.0"));
    // 私网在 annotation 档被替换
    assert!(full.contains("[IP_3]"));
    assert!(full.contains("[IP_4]"));
    assert!(full.contains("[IP_5]"));
    // 多行 PEM 整段替换为单个占位符
    assert!(full.contains("[SECRET_4]"));
}

#[test]
fn golden_internal_run_matches_snapshot_and_is_deterministic() {
    let (ruleset, lexicon) = builtin();
    let (text, _, _) = redact_run(&ruleset, &lexicon, Profile::Internal);
    let (text_again, _, _) = redact_run(&ruleset, &lexicon, Profile::Internal);
    assert_eq!(text, text_again, "internal 两次运行应逐字节一致");
    assert_snapshot("internal_run.json", &text);

    for raw in INTERNAL_FORBIDDEN {
        assert!(!text.contains(raw), "internal 快照不应包含原文：{}", raw);
    }
    // internal：强 PII / 凭据 / 用户名 / 公网 IP 脱敏，业务词与私网保留
    for kept in [
        "星海银行",
        "project aurora",
        "灵图内部",
        "EMP-12345",
        "青禾计划",
        "workmind-internal",
        "CUST-7788",
        "192.168.1.10",
        "10.0.0.5",
        "172.16.0.9",
        "127.0.0.1",
        "4111111111111112",
        "v1.2.3.4",
    ] {
        assert!(text.contains(kept), "internal 快照应保留：{}", kept);
    }
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["cwd"], "C:\\Users\\[USER_HOME]\\proj\\星海银行");
    assert_eq!(v["steps"][2]["args"]["command"], "curl -s -H 'Authorization: Bearer [SECRET_1]' 'https://api.example.com/v1'");
    assert!(text.contains("[IP_1]"));
    assert!(text.contains("[SECRET_2]"));
}

#[test]
fn golden_report_annotation_matches_snapshot() {
    let (ruleset, lexicon) = builtin();
    let ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);
    let (_, hits, run) = redact_run(&ruleset, &lexicon, Profile::Annotation);
    let report = build_report(&ruleset, &lexicon, &ctx, &hits, &run);
    let text = pretty(&report);
    // 确定性：重建一次字节一致
    let report_again = build_report(&ruleset, &lexicon, &ctx, &hits, &run);
    assert_eq!(text, pretty(&report_again), "报告两次生成应一致");
    assert_snapshot("report_annotation.json", &text);

    // 汇总一致性
    let total_from_hits: usize = hits.iter().map(|h| h.count).sum();
    assert_eq!(report.summary.total_hits, total_from_hits);
    let total_from_categories = report.summary.categories.pii
        + report.summary.categories.credential
        + report.summary.categories.path_identity
        + report.summary.categories.network
        + report.summary.categories.business
        + report.summary.categories.custom;
    assert_eq!(report.summary.total_hits, total_from_categories);
    let total_from_samples: usize = report.samples.iter().map(|s| s.count).sum();
    assert_eq!(report.summary.total_hits, total_from_samples);
    assert_eq!(report.rescan.status, RescanStatus::Pending);
    assert!(report.rescan.hits.is_empty());
    assert_eq!(report.ruleset_version, "1.3.0");
    assert_eq!(report.lexicon_hash, lexicon.hash());
    assert_eq!(report.generated_at, fixed_clock());

    // 各类别计数精确值（与夹具逐项核对）
    let c = &report.summary.categories;
    assert_eq!(c.pii, 8, "phone 4 + email 2 + id 1 + bank 1");
    assert_eq!(c.credential, 6, "bearer 1 + env 2 + pem 1 + akia 1 + sk 1");
    assert_eq!(c.path_identity, 10, "家目录用户名段命中");
    assert_eq!(c.network, 9, "URL 2 + 公网/私网 IP 7");
    assert_eq!(c.business, 16, "[CLIENT_1] 12（含路径目录）+ 星海银行相关 + [BIZ_1..3] 3 + [EMP_1] 1");
    assert_eq!(c.custom, 0, "默认规则集无 custom 规则");

    // 排序：类别顺序 pii→credential→path_identity→network→business→custom，再 rule_id、placeholder
    let mut sorted = report.samples.clone();
    sorted.sort_by(|a, b| {
        a.category
            .sort_order()
            .cmp(&b.category.sort_order())
            .then(a.rule_id.cmp(&b.rule_id))
            .then(a.placeholder.cmp(&b.placeholder))
    });
    assert_eq!(report.samples, sorted, "samples 排序应稳定");

    // 启发项只包含位置与长度，且定位到步骤 5 的系统文本
    assert_eq!(
        report
            .heuristics
            .iter()
            .map(|h| (h.kind.as_str(), h.location.as_str(), h.length))
            .collect::<Vec<_>>(),
        vec![
            ("long_base64", "steps[5].text", 132),
            ("suspected_secret", "steps[5].text", 13),
        ]
    );

    // 报告任何字段都不得出现原始敏感串
    for raw in ANN_FORBIDDEN {
        assert!(!text.contains(raw), "报告不应包含原文：{}", raw);
    }
    // 启发项 JSON 仅 kind / location / length
    let v: Value = serde_json::from_str(&text).unwrap();
    for item in v["heuristics"].as_array().unwrap() {
        let keys: Vec<&String> = item.as_object().unwrap().keys().collect();
        assert_eq!(keys, vec!["kind", "location", "length"]);
    }
}

#[test]
fn golden_files_annotation_matches_snapshot() {
    let _guard = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (ruleset, lexicon) = builtin();
    let ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);
    let files_dir = fixtures_dir().join("files");
    let orig = env::current_dir().unwrap();
    let outputs = {
        env::set_current_dir(&files_dir).unwrap();
        let inputs: Vec<FileInput> = FIXTURE_FILE_INPUTS
            .iter()
            .map(|p| FileInput {
                path: (*p).to_string(),
                role: FileRole::Output,
            })
            .collect();
        let out = decide_files(&inputs, &ctx, &FilePolicy::default(), &mut SessionMap::new());
        env::set_current_dir(&orig).unwrap();
        out
    };
    let text = pretty(&outputs);
    assert_snapshot("files_annotation.json", &text);

    let actions: Vec<FileAction> = outputs.iter().map(|o| o.action).collect();
    assert_eq!(
        actions,
        vec![
            FileAction::Written,
            FileAction::Written,
            FileAction::Marker,
            FileAction::MetadataOnly
        ]
    );
    // adapter.ts：占位符与共享编号
    let adapter = String::from_utf8(outputs[0].content.clone().unwrap()).unwrap();
    assert!(adapter.contains("// [CLIENT_1] 适配层（合成样例）"));
    assert!(adapter.contains("[PHONE_1] / [EMAIL_1]"));
    assert!(adapter.contains("client: \"[CLIENT_1]\", project: \"[BIZ_1]\""));
    assert_eq!(
        outputs[0].artifact_rel_path.as_deref(),
        Some("src/星海银行/adapter.ts"),
        "artifact_rel_path 为安全基线（路径脱敏在打包前由 T2-13 负责）"
    );
    // notes.md：URL 剥离、IP、家目录、业务词共享同一 map
    let notes = String::from_utf8(outputs[1].content.clone().unwrap()).unwrap();
    assert!(notes.contains("https://api.example.com/v1\n"), "{}", notes);
    assert!(notes.contains("[IP_1]") && notes.contains("[IP_2]"));
    assert!(notes.contains("/Users/[USER_HOME]/proj/[CLIENT_1]/config.yaml"));
    assert!(notes.contains("\\[USER_HOME]\\proj\\[BIZ_2]"));
    assert!(notes.contains("[EMP_1]") && notes.contains("[BIZ_3]"));
    assert!(notes.contains("workmind-internal") && notes.contains("CUST-7788"));
    // .env：marker，whole 输出结构无原始正文
    let env = &outputs[2];
    assert_eq!(env.content.as_deref(), Some(&b"[REDACTED_SECRET_FILE]\n"[..]));
    assert_eq!(env.hits_count, 1);
    assert_eq!(env.hits[0].rule_id, "file.secret_file");
    for raw in ["s3cret", "sk-proj-abcdefghijklmnop1234", "DB_PASSWORD", "APP_NAME"] {
        assert!(!text.contains(raw), "files 快照不应泄露 .env 原文：{}", raw);
    }
    // logo.png：metadata_only
    let logo = &outputs[3];
    assert!(logo.content.is_none());
    assert!(logo.written_size.is_none());
    assert!(logo.artifact_rel_path.is_none());
    assert_eq!(logo.sha256, logo.source_sha256);
    // 所有 written/truncated/marker 的 sha256 = 写入内容哈希
    for o in outputs.iter().filter(|o| o.content.is_some()) {
        let content = o.content.as_ref().unwrap();
        assert_eq!(o.written_size, Some(content.len() as u64));
        assert!(o.sha256.is_some());
        assert!(o.source_sha256.is_some());
        assert_ne!(o.sha256, o.source_sha256, "{} 写入内容已变化", o.source_path);
    }
}

#[test]
fn custom_rule_only_hits_in_annotation() {
    let (mut ruleset, lexicon) = builtin();
    ruleset.rules.push(tl_redact::Rule {
        id: "custom.internal_code".into(),
        category: tl_redact::CategoryId::Custom,
        enabled: true,
        profiles: vec![Profile::Annotation, Profile::Internal],
        pattern: Some(r"CUST-[0-9]{4}".into()),
        placeholder_type: tl_redact::PlaceholderType::Custom,
        description: "合成自定义规则".into(),
    });
    assert!(tl_redact::validate_ruleset(&ruleset).is_empty());

    let (ann, hits, _) = redact_run(&ruleset, &lexicon, Profile::Annotation);
    assert!(ann.contains("[CUSTOM_1]"), "annotation 下 custom 规则应命中");
    assert!(!ann.contains("CUST-7788"));
    assert!(hits.iter().any(|h| h.rule_id == "custom.internal_code" && h.category == tl_redact::CategoryId::Custom));

    // internal：profiles 矩阵关闭 custom 类别
    let (internal, _, _) = redact_run(&ruleset, &lexicon, Profile::Internal);
    assert!(internal.contains("CUST-7788"));
    assert!(!internal.contains("[CUSTOM_1]"));
}

#[test]
fn custom_rule_triggers_gate_failure_when_unredacted() {
    // 启用 custom 规则后，未脱敏的 CUST-7788 留在包里必须被复扫拦下
    let (mut ruleset, lexicon) = builtin();
    let mut ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "编号 CUST-7788").unwrap();
    assert_eq!(rescan_dir(dir.path(), &ctx).status, RescanStatus::Pass);

    ruleset.rules.push(tl_redact::Rule {
        id: "custom.internal_code".into(),
        category: tl_redact::CategoryId::Custom,
        enabled: true,
        profiles: vec![Profile::Annotation],
        pattern: Some(r"CUST-[0-9]{4}".into()),
        placeholder_type: tl_redact::PlaceholderType::Custom,
        description: "合成自定义规则".into(),
    });
    ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);
    let out = rescan_dir(dir.path(), &ctx);
    assert_eq!(out.status, RescanStatus::Fail);
    assert_eq!(out.hits_by_category.get(&tl_redact::CategoryId::Custom), Some(&1));
}

// ---------------------------------------------------------------------------
// 端到端：JSON 脱敏 → 报告 → 手工组包 → run_gate PASS → 抽检 grep = 0
// ---------------------------------------------------------------------------

fn write_text(root: &Path, rel: &str, text: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(full, text).unwrap();
}

fn walk_text_files(root: &Path, rel: &str, out: &mut Vec<(String, String)>) {
    let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(rel) };
    let mut entries: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let child_rel = if rel.is_empty() { name } else { format!("{}/{}", rel, name) };
        let ft = entry.file_type().unwrap();
        if ft.is_dir() {
            walk_text_files(root, &child_rel, out);
        } else if ft.is_file() {
            if let Ok(text) = fs::read_to_string(entry.path()) {
                out.push((child_rel, text));
            }
        }
    }
}

#[test]
fn e2e_annotation_package_passes_gate_and_has_zero_raw_leaks() {
    let _guard = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (ruleset, lexicon) = builtin();
    let ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);

    // 1. JSON 脱敏
    let (run_text, hits, run) = redact_run(&ruleset, &lexicon, Profile::Annotation);
    // 2. 报告
    let report = build_report(&ruleset, &lexicon, &ctx, &hits, &run);
    let report_text = pretty(&report);

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_text(root, "trajectory/run.redacted.json", &run_text);
    write_text(root, "redact_report.json", &report_text);
    write_text(root, "RULESET_VERSION", "1.3.0\n");

    // 3. 手工组包：文件管线 → 路径脱敏 → artifacts/
    let files_dir = fixtures_dir().join("files");
    let orig = env::current_dir().unwrap();
    let outcomes = {
        env::set_current_dir(&files_dir).unwrap();
        let inputs: Vec<FileInput> = FIXTURE_FILE_INPUTS
            .iter()
            .map(|p| FileInput {
                path: (*p).to_string(),
                role: FileRole::Output,
            })
            .collect();
        let out = decide_files(&inputs, &ctx, &FilePolicy::default(), &mut SessionMap::new());
        env::set_current_dir(&orig).unwrap();
        out
    };
    let mut path_map = SessionMap::new();
    let mut manifest_files = Vec::new();
    for outcome in &outcomes {
        if let (Some(rel), Some(content)) = (&outcome.artifact_rel_path, &outcome.content) {
            let safe_rel = redact_path_str(rel, &ctx, &mut path_map);
            assert!(!safe_rel.contains("星海银行"), "包内路径不得含业务词：{}", safe_rel);
            write_text(root, &format!("artifacts/{}", safe_rel), &String::from_utf8_lossy(content));
            manifest_files.push(serde_json::json!({
                "path": format!("artifacts/{}", safe_rel),
                "role": outcome.role,
                "sha256": outcome.sha256,
                "size": outcome.written_size,
                "action": outcome.action,
            }));
        }
    }
    let manifest = serde_json::json!({
        "traceledger_version": "0.1.0",
        "run_id": run.id,
        "harness": run.harness,
        "profile": "annotation",
        "ruleset_version": ruleset.ruleset_version,
        "lexicon_hash": lexicon.hash(),
        "created_at": "2026-12-25T10:00:00Z",
        "adapter_id": run.adapter_id,
        "adapter_version": run.adapter_version,
        "source_session_id": run.id,
        "files": manifest_files,
    });
    write_text(root, "manifest.json", &pretty(&manifest));

    // 4. 全包复扫门禁
    let report_path = root.join("redact_report.json");
    let gate = run_gate(root, &report_path, &ctx, fixed_clock());
    assert_eq!(
        gate.outcome.status,
        RescanStatus::Pass,
        "门禁应 PASS：reasons={:?} offending={:?} hits={:?}",
        gate.outcome.reasons,
        gate.outcome.offending_files,
        gate.outcome.hits_by_category
    );
    assert_eq!(gate.outcome.total_hits, 0);
    assert_eq!(gate.report.rescan.status, RescanStatus::Pass);
    assert!(gate.report.rescan.hits.is_empty());

    // 落盘报告已回填 PASS
    let on_disk: RedactReport = serde_json::from_str(
        &fs::read_to_string(&report_path).expect("redact_report.json 应存在"),
    )
    .unwrap();
    assert_eq!(on_disk.rescan.status, RescanStatus::Pass);
    assert!(on_disk.rescan.hits.is_empty());
    assert_eq!(on_disk.summary.total_hits, report.summary.total_hits);

    // 幂等：PASS 包再次复扫仍 PASS
    let again = rescan_dir(root, &ctx);
    assert_eq!(again.status, RescanStatus::Pass, "{:?}", again);

    // 5. 抽检 grep：包内所有文本文件与路径均不含原始敏感串
    let mut texts = Vec::new();
    walk_text_files(root, "", &mut texts);
    assert!(texts.len() >= 6, "包内应有足够的文本产物：{}", texts.len());
    for (rel, content) in &texts {
        for raw in ANN_FORBIDDEN {
            assert!(!rel.contains(raw), "包内路径 {} 命中原文 {}", rel, raw);
            assert!(!content.contains(raw), "包内文件 {} 命中原文 {}", rel, raw);
        }
    }
    // 包内路径集合符合预期：adapter 路径已做路径脱敏，metadata_only 的 logo 不入包
    assert!(root.join("artifacts/src/[CLIENT_1]/adapter.ts").exists());
    assert!(root.join("artifacts/docs/notes.md").exists());
    assert!(root.join("artifacts/config/.env").exists());
    assert!(!root.join("artifacts/assets/logo.png").exists());
    let env_bytes = fs::read(root.join("artifacts/config/.env")).unwrap();
    assert_eq!(env_bytes, b"[REDACTED_SECRET_FILE]\n");

    // manifest 必填字段
    let m: Value = serde_json::from_str(&fs::read_to_string(root.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["profile"], "annotation");
    assert_eq!(m["ruleset_version"], "1.3.0");
    assert_eq!(m["lexicon_hash"], lexicon.hash());
    assert_eq!(m["run_id"], "run_synthetic_001");
    let paths: Vec<&str> = m["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        vec![
            "artifacts/src/[CLIENT_1]/adapter.ts",
            "artifacts/docs/notes.md",
            "artifacts/config/.env",
        ]
    );
}

#[test]
fn e2e_planted_unredacted_file_makes_gate_fail() {
    let (ruleset, lexicon) = builtin();
    let ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_text(root, "artifacts/a.txt", "已脱敏内容");
    write_text(root, "artifacts/leak.txt", "漏网之鱼 13812345678 与 星海银行");
    write_text(root, "redact_report.json", "{}");
    let gate = run_gate(root, &root.join("redact_report.json"), &ctx, fixed_clock());
    assert_eq!(gate.outcome.status, RescanStatus::Fail);
    assert!(gate.outcome.hits_by_category.get(&tl_redact::CategoryId::Pii).copied().unwrap_or(0) >= 1);
    assert!(gate.outcome.hits_by_category.get(&tl_redact::CategoryId::Business).copied().unwrap_or(0) >= 1);
    assert!(gate.outcome.offending_files.contains(&"artifacts/leak.txt".to_string()));
    assert_eq!(gate.report.rescan.status, RescanStatus::Fail);
    let json = serde_json::to_string(&gate.report).unwrap();
    assert!(!json.contains("13812345678"));
    assert!(!json.contains("星海银行"));
}

// ---------------------------------------------------------------------------
// 其它覆盖：diff 脱敏接入文件管线前的独立夹具检查 + 夹具合规
// ---------------------------------------------------------------------------

#[test]
fn diff_from_sample_run_is_redacted_and_idempotent() {
    let (ruleset, lexicon) = builtin();
    let ctx = DetectCtx::new(&ruleset, &lexicon, Profile::Annotation);
    let raw = fs::read_to_string(fixtures_dir().join("sample_run.json")).unwrap();
    let v: Value = serde_json::from_str(&raw).unwrap();
    let patch = v["git"]["diff_refs"][0]["patch"].as_str().unwrap().to_string();
    let mut map = SessionMap::new();
    let first = redact_diff(&patch, &ctx, &mut map);
    let expected = concat!(
        "diff --git a/src/[CLIENT_1]/adapter.ts b/src/[CLIENT_1]/adapter.ts\n",
        "@@ -1 +1 @@\n",
        "-token [PHONE_1]\n",
        "+token [PHONE_2]\n",
    );
    assert_eq!(first.text, expected);
    assert_eq!(first.text.lines().count(), patch.lines().count());
    let second = redact_diff(&first.text, &ctx, &mut map);
    assert_eq!(second.text, first.text, "diff 二次脱敏应幂等");
    assert!(second.hits.is_empty());
}

#[test]
fn fixtures_are_synthetic_and_compliant() {
    let root = fixtures_dir();
    // 仅检查源夹具（sample_run.json 与 files/ 文本），快照内是已脱敏占位符
    let mut contents: Vec<(String, String)> = Vec::new();
    contents.push((
        "sample_run.json".to_string(),
        fs::read_to_string(root.join("sample_run.json")).unwrap(),
    ));
    for rel in ["src/星海银行/adapter.ts", "docs/notes.md", "config/.env"] {
        contents.push((rel.to_string(), fs::read_to_string(root.join("files").join(rel)).unwrap()));
    }
    let win_user_re = regex_lite(r"(?i)C:[\\/]+Users[\\/]+([^\\/:\x22<>|\s]+)");
    let email_re = regex_lite(r"[A-Za-z0-9._%+-]+@([A-Za-z0-9.-]+\.[A-Za-z]{2,})");
    let mut seen_emails = BTreeSet::new();
    for (name, text) in &contents {
        for m in win_user_re.captures_iter(text) {
            let user = m.get(1).unwrap().as_str().to_ascii_lowercase();
            let user = user.split('\\').next().unwrap_or(&user);
            assert!(
                matches!(user, "alex" | "testuser" | "example"),
                "夹具 {} 含非白名单 Windows 用户名：{}",
                name,
                user
            );
        }
        for m in email_re.captures_iter(text) {
            let domain = m.get(1).unwrap().as_str().to_ascii_lowercase();
            assert!(
                domain == "example.com" || domain.ends_with(".example.com"),
                "夹具 {} 含非合成域名：{}",
                name,
                domain
            );
            seen_emails.insert(domain);
        }
    }
    assert!(!seen_emails.is_empty(), "夹具中应包含邮箱样例用于覆盖 pii.email");
    // 夹具目录只允许出现在 fixtures/redact 下这些已知文件
    assert!(root.join("files/assets/logo.png").exists());
}

/// 极简正则封装（集成测试直接使用 regex 依赖）。
fn regex_lite(pattern: &str) -> Regex {
    Regex::new(pattern).expect("测试正则合法")
}
