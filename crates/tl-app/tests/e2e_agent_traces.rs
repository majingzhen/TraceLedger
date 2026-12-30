use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use tl_app::{
    list_sessions, load_index, preflight, probe_sources, refresh_traces, run_cache_path,
    run_export, scan, session_run, task_sources::find_task_sources, tasks::create_task,
    AdapterRegistry, AppSettings, ExportJobStatus, ExportRequest, IndexQuery,
};
use tl_ir::{Profile, StepKind};

fn write(root: &Path, name: &str, data: &str) -> PathBuf {
    let file = root.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, data).unwrap();
    file
}

fn isolated(root: &Path) -> AppSettings {
    let path = |dir: &str| Some(root.join(dir).display().to_string());
    AppSettings {
        dsh_root: path("dsh"),
        workbuddy_root: path("wb"),
        codex_root: path("codex"),
        chatgpt_root: path("gpt"),
        claude_code_root: path("code"),
        claude_desktop_root: path("desktop"),
        out_dir: path("exports"),
        ..Default::default()
    }
}

const CODEX: &str = r##"{"type":"session_meta","payload":{"source":"vscode","originator":"Codex Desktop","cwd":"D:/workspace/demo","timestamp":"2026-12-20T06:05:00Z"}}
{"type":"turn_context","payload":{"model":"gpt-test"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>context</environment_context>"}]}}
{"type":"event_msg","payload":{"type":"user_message","message":"duplicate"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# Files mentioned by the user\n## My request:\n检查项目"}]}}
{"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"概要"}],"encrypted_content":"private-data"}}
{"type":"response_item","payload":{"type":"reasoning","summary":[],"encrypted_content":"private-data"}}
{"type":"response_item","timestamp":"2026-12-20T06:05:01Z","payload":{"type":"function_call","call_id":"a","name":"read","arguments":"{\"count\":3}"}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"a","command":["read"]}}}
{"type":"response_item","timestamp":"2026-12-20T06:05:02Z","payload":{"type":"function_call_output","call_id":"a","output":[{"type":"input_image","image_url":"private-data"}]}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"b","input":"preview()"}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"nested","command":["check"],"exit_code":1,"aggregated_output":"failed"}}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"b","output":"done"}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"McpToolCall","id":"mcp1","tool":"preview","result":{"content":[{"type":"image","data":"private-data"}],"isError":false}}}}
"##;

#[test]
fn live_refresh_reads_only_changed_traces_and_keeps_completed_turns() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.join("home");
    let settings = isolated(root);
    let registry = AdapterRegistry::builtin();
    write(
        root,
        "dsh/sessions/ws/demo/session.jsonl",
        r#"{"type":"message","role":"user","content":"已有记录"}"#,
    );
    write(root, "codex/history.jsonl", "ignore");
    let log = write(
        root,
        "codex/sessions/2026/12/20/rollout-demo.jsonl",
        &format!("{CODEX}{{"),
    );
    let stats = scan(&home, &settings, &registry, &mut |_| {}, &|| false);
    assert_eq!((stats.total, stats.failed), (2, 0));
    let index = load_index(&home).unwrap();
    let e = index
        .sessions
        .iter()
        .find(|s| s.harness == "codex")
        .unwrap();
    assert_eq!(e.title, "检查项目");
    assert_eq!(e.cwd.as_deref(), Some("D:/workspace/demo"));
    let run = session_run(&home, &registry, &e.id).unwrap().run.unwrap();
    assert_eq!(run.model.as_deref(), Some("gpt-test"));
    assert_eq!(run.extensions["client"], "桌面端");
    assert_eq!(run.steps.len(), 10);
    assert_eq!(run.steps[1].kind, StepKind::Reasoning);
    assert_eq!(run.steps[2].args.as_ref().unwrap()["count"], 3);
    assert_eq!(run.steps[3].duration_ms, Some(1000));
    assert_eq!(run.steps[3].result, Some(json!("[图片]")));
    assert_eq!(run.steps[6].is_error, Some(true));
    assert_eq!(run.steps[7].tool_name.as_deref(), Some("exec"));
    assert_eq!(
        run.steps[9].result,
        Some(json!({"content":"[图片]", "isError":false}))
    );
    assert!(!serde_json::to_string(&run)
        .unwrap()
        .contains("private-data"));
    assert!(refresh_traces(&home, &settings, &registry).is_none());
    assert_eq!(index, load_index(&home).unwrap());
    let extra = r#"{"type":"response_item","timestamp":"2026-12-20T06:05:08Z","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"完成"}]}}"#;
    fs::write(log, format!("{CODEX}{extra}")).unwrap();
    write(
        root,
        "codex/archived_sessions/old.jsonl",
        r#"{"type":"session_meta","payload":{"source":"cli"}}
{"type":"event_msg","payload":{"type":"user_message","message":"旧会话"}}
{"type":"event_msg","payload":{"type":"agent_message","message":"回答"}}"#,
    );
    let changed = refresh_traces(&home, &settings, &registry).unwrap();
    assert_eq!(changed.len(), 2);
    assert!(changed.contains(&e.id));
    let current = load_index(&home).unwrap();
    assert_eq!(current.sessions.len(), 3);
    assert_eq!(current.find(&e.id).unwrap().summary, "完成");
    assert_eq!(current.find(&e.id).unwrap().duration_ms, Some(8000));
    assert!(!run_cache_path(&home, &e.cache_key).exists());
    assert!(refresh_traces(&home, &settings, &registry).is_none());
}

#[test]
fn shared_conversation_exports_are_independent_and_follow_the_selected_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.join("home");
    let settings = isolated(root);
    let registry = AdapterRegistry::builtin();
    let gpt = json!([
        {"id":"a","title":"分支 A","create_time":1730000000.25,"current_node":"answer","mapping":{
            "ask":{"message":{"author":{"role":"user"},"content":{"parts":["问题A"]}}},
            "old":{"parent":"ask","message":{"author":{"role":"assistant"},"content":{"parts":["旧答案"]}}},
            "answer":{"parent":"ask","message":{"author":{"role":"assistant"},"metadata":{"model_slug":"gpt-test"},"content":{"parts":["当前答案"]}}}
        }},
        {"conversation_id":"b","current_node":"b1","mapping":{"b1":{"parent":"b1","message":{"author":{"role":"user"},"content":{"parts":["问题B"]}}}}}
    ]);
    let file = write(root, "gpt/conversations.json", &gpt.to_string());
    write(
        root,
        "desktop/conversations.json",
        r#"[{"uuid":"c","name":"Claude 记录","chat_messages":[{"sender":"human","text":"问题C"},{"sender":"assistant","content":[{"type":"text","text":"回答C"}]}]}]"#,
    );
    for _ in 0..2 {
        let stats = scan(&home, &settings, &registry, &mut |_| {}, &|| false);
        assert_eq!((stats.total, stats.failed), (3, 0));
        let entries = list_sessions(
            &home,
            &IndexQuery {
                harness: Some("codex".into()),
                ..Default::default()
            },
        )
        .sessions;
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e.harness == "codex"));
        assert_eq!(entries[0].source_path, entries[1].source_path);
        assert_ne!(entries[0].cache_key, entries[1].cache_key);
        assert_eq!(entries[0].title, "分支 A");
        assert_eq!(entries[0].summary, "当前答案");
        assert_eq!(
            entries[0].started_at.unwrap().timestamp_millis(),
            1730000000250
        );
        assert_eq!(entries[1].title, "问题B");
        fs::remove_file(run_cache_path(&home, &entries[1].cache_key)).unwrap();
        let b = session_run(&home, &AdapterRegistry::builtin(), &entries[1].id)
            .unwrap()
            .run
            .unwrap();
        assert_eq!(b.steps[0].text.as_deref(), Some("问题B"));
        assert_eq!(b.extensions["client"], "历史导入");
    }
    let c = session_run(&home, &registry, "claude_desktop:conversations.json/c").unwrap();
    assert_eq!(c.session.title, "Claude 记录");
    assert_eq!(c.session.summary, "回答C");
    fs::write(&file, "[").unwrap();
    assert!(refresh_traces(&home, &settings, &registry).is_none());
    assert_eq!(load_index(&home).unwrap().sessions.len(), 3);
    fs::write(file, json!([gpt[1]]).to_string()).unwrap();
    assert!(refresh_traces(&home, &settings, &registry).is_some());
    assert_eq!(load_index(&home).unwrap().sessions.len(), 2);
}

#[test]
fn legacy_exports_share_one_codex_source_and_keep_task_references() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.join("home");
    let registry = AdapterRegistry::builtin();
    let mut settings = isolated(root);
    write(root, "codex/sessions/desktop.jsonl", CODEX);
    write(
        root,
        "gpt/conversations.json",
        r#"[{"id":"old","mapping":{"a":{"message":{"author":{"role":"user"},"content":{"parts":["历史记录"]}}}}}]"#,
    );
    let old_id = "chatgpt:conversations.json/old";
    let task = create_task(&home).unwrap();
    let mut progress = vec![];
    scan(
        &home,
        &settings,
        &registry,
        &mut |p| progress.push(p.harness),
        &|| false,
    );
    assert_eq!(progress, ["codex", "codex"]);
    let evidence =
        find_task_sources(&home, &task.task_id, task.revision, &[old_id.into()], None).unwrap();
    assert_eq!(evidence[0].steps[0].text.as_deref(), Some("历史记录"));
    // 旧索引来自默认目录时，重扫也要保留已导入的记录和任务引用。
    settings.chatgpt_root = None;
    let stats = scan(&home, &settings, &registry, &mut |_| {}, &|| false);
    assert_eq!((stats.total, stats.unchanged), (2, 2));
    assert!(refresh_traces(&home, &settings, &registry).is_none());
    let probes = probe_sources(&home, &registry, &settings);
    assert!(probes.iter().all(|p| p.harness != "chatgpt"));
    let codex = probes.iter().find(|p| p.harness == "codex").unwrap();
    assert_eq!(codex.session_count, 2);
    assert_eq!(codex.root, settings.codex_root.unwrap());
    let query = IndexQuery {
        harness: Some("codex".into()),
        ..Default::default()
    };
    let sessions = list_sessions(&home, &query).sessions;
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| s.harness == "codex"));
    let old = session_run(&home, &registry, old_id).unwrap();
    assert_eq!(old.session.harness, "codex");
    assert_eq!(old.source_digest, evidence[0].source_digest);
}

#[test]
fn mixed_tools_keep_results_and_export_through_preflight() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.join("home");
    let settings = isolated(root);
    let registry = AdapterRegistry::builtin();
    let log = r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"ignore"}}
{"type":"user","timestamp":"2026-12-20T06:05:00Z","message":{"role":"user","content":"检查结果"}}
{"type":"assistant","message":{"role":"assistant","model":"claude-test","content":[{"type":"thinking","thinking":"计划","signature":"private-data"},{"type":"tool_use","name":"Read","id":"one","input":{"count":1}}]}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"one","is_error":true,"content":[{"type":"text","text":"缺少文件"}]}]}}
{"type":"assistant","timestamp":"2026-12-20T06:05:01Z","message":{"role":"assistant","content":[{"type":"text","text":"检查完成"}]}}"#;
    write(root, "code/projects/demo/a.jsonl", log);
    write(root, "code/projects/demo/a/subagents/agent.jsonl", log);
    write(
        root,
        "desktop/local-agent-mode-sessions/a/b/local_test/audit.jsonl",
        log,
    );
    write(
        root,
        "desktop/claude-code-sessions/a/b/test.jsonl",
        &json!({"event":{"type":"user","message":{"role":"user","content":"桌面会话"}}})
            .to_string(),
    );
    write(root, "codex/sessions/rollout-synthetic.jsonl", CODEX);
    write(root, "gpt/conversations.json", &json!([{
        "id":"example","current_node":"answer","mapping":{
            "ask":{"message":{"author":{"role":"user"},"content":{"parts":["提问"]}}},
            "call":{"parent":"ask","message":{"id":"tool1","author":{"role":"assistant"},"recipient":"lookup","content":{"text":"{}"}}},
            "result":{"parent":"call","message":{"author":{"role":"tool"},"content":{"parts":["结果"]}}},
            "answer":{"parent":"result","message":{"author":{"role":"assistant"},"content":{"parts":["回答"]}}}
        }
    }]).to_string());
    let stats = scan(&home, &settings, &registry, &mut |_| {}, &|| false);
    assert_eq!((stats.total, stats.failed), (5, 0));
    let index = load_index(&home).unwrap();
    let gpt = session_run(&home, &registry, "chatgpt:conversations.json/example")
        .unwrap()
        .run
        .unwrap();
    assert_eq!(gpt.steps[2].tool_name.as_deref(), Some("lookup"));
    assert_eq!(gpt.steps[2].result, Some(json!("结果")));
    assert_eq!(
        index
            .sessions
            .iter()
            .filter(|e| e.title == "检查结果")
            .count(),
        2
    );
    for entry in index.sessions.iter().filter(|e| e.title == "检查结果") {
        let run = session_run(&home, &registry, &entry.id)
            .unwrap()
            .run
            .unwrap();
        assert_eq!(
            run.extensions["client"],
            if entry.harness == "claude_code" {
                "CLI"
            } else {
                "桌面端"
            }
        );
        assert_eq!(run.steps.len(), 5);
        assert_eq!(run.steps[1].text.as_deref(), Some("计划"));
        assert_eq!(run.steps[3].kind, StepKind::ToolResult);
        assert_eq!(run.steps[3].tool_name.as_deref(), Some("Read"));
        assert_eq!(run.steps[3].tool_call_id, run.steps[2].tool_call_id);
        assert_eq!(run.steps[3].is_error, Some(true));
        assert_eq!(run.steps[3].result, Some(json!("缺少文件")));
    }
    let req = ExportRequest {
        session_ids: index.sessions.iter().map(|e| e.id.clone()).collect(),
        profile: Profile::Annotation,
        out_dir: settings.out_dir.clone(),
        retry_of: None,
    };
    let pf = preflight(&home, &registry, &settings, &req).unwrap();
    assert!(pf.blocking_errors.is_empty(), "{:?}", pf.blocking_errors);
    let jobs = [
        "job-codex".into(),
        "job-gpt".into(),
        "job-cli".into(),
        "job-desktop".into(),
        "job-audit".into(),
    ];
    let batch = run_export(
        &home,
        &registry,
        &settings,
        &req,
        "batch-agents",
        &jobs,
        &mut |_| {},
        &|| false,
    );
    assert_eq!(batch.jobs.len(), 5);
    for job in batch.jobs {
        assert_eq!(job.status, ExportJobStatus::Succeeded, "{:?}", job.error);
        let dir = PathBuf::from(job.job_dir.unwrap());
        let report: Value =
            serde_json::from_slice(&fs::read(dir.join("redact_report.json")).unwrap()).unwrap();
        assert_eq!(report["rescan"]["status"], "PASS");
        let run = fs::read_to_string(dir.join("trajectory/run.redacted.jsonl")).unwrap();
        assert!(!run.contains("private-data"));
    }
}
