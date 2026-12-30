use serde_json::json;
use std::path::Path;
use tempfile::tempdir;
use tl_app::{
    collect_artifacts, index::*, materials::import_material, task_sources::*, tasks::*,
    MaterialRole,
};
use tl_ir::{FileRole, RunIR};

fn seed(home: &Path) -> RunIR {
    let mut run: RunIR =
        serde_json::from_str(include_str!("../../../fixtures/runir/sample_run.json")).unwrap();
    run.id = "sales".into();
    run.cwd = Some(home.display().to_string());
    run.steps=serde_json::from_value(json!([
        {"index":0,"kind":"user","text":"整理销售表"},
        {"index":1,"kind":"tool_call","tool_name":"Read","tool_call_id":"read-1","args":{"path":"销售.txt"}},
        {"index":2,"kind":"user","text":"安排培训"},
        {"index":3,"kind":"user","text":"销售汇总"},
        {"index":4,"kind":"tool_call","tool_name":"Write","tool_call_id":"write-1","args":{"file_path":"销售.txt"},"ts":"2026-12-29T00:00:00Z"},
        {"index":5,"kind":"tool_result","tool_call_id":"write-1","is_error":false},
        {"index":6,"kind":"user","text":"补全销售排名"},
        {"index":7,"kind":"tool_call","tool_name":"Read","args":{"path":"缺失.txt"}}
    ])).unwrap();
    run.files.clear();
    let mut index = SessionIndex::empty(chrono::Utc::now());
    for name in ["sales", "check", "archive"] {
        let mut session = run.clone();
        session.id = name.into();
        if name == "check" {
            session.steps =
                serde_json::from_value(json!([{"index":0,"kind":"user","text":"复核销售数据"}]))
                    .unwrap()
        }
        write_run_cache(home, name, &session).unwrap();
        index.sessions.push(serde_json::from_value(json!({"id":name,"harness":"dsh","source_path":name,"cache_key":name,"title":name,"summary":"","status":if name=="archive"{"archived"}else{"parsed"}})).unwrap());
    }
    save_index(home, &index).unwrap();
    run
}
fn selection(links: Vec<TraceLink>) -> LinkEdit {
    LinkEdit {
        links,
        ..Default::default()
    }
}
#[test]
fn keeps_read_and_write_before_dedup_and_splits_noncontiguous_turns_across_sessions() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let run = seed(home);
    let file = home.join("销售.txt");
    std::fs::write(&file, "销售明细").unwrap();
    let result = collect_artifacts(&run);
    assert_eq!(result.files.len(), 2);
    assert_eq!(result.files[0].role, FileRole::Output);
    let sales = create_task(home).unwrap();
    let sales = import_material(
        home,
        &sales.task_id,
        sales.revision,
        &file,
        MaterialRole::Output,
    )
    .unwrap();
    let version = &sales.versions[0].version_id;
    let only = find_task_sources(
        home,
        &sales.task_id,
        sales.revision,
        &["sales".into()],
        Some(version),
    )
    .unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].steps[4].is_error, Some(false));
    let evidence = only[0]
        .steps
        .iter()
        .flat_map(|s| &s.files)
        .collect::<Vec<_>>();
    assert_eq!(evidence.len(), 3);
    assert!(!evidence[0].write && evidence[1].write);
    assert_eq!(evidence[0].path_key, evidence[1].path_key);
    assert!(evidence[0].path_key.is_some());
    assert!(evidence[0].matches.contains(&"path".into()));
    assert!(evidence[1].matches.contains(&"sha256".into()));
    assert_eq!(evidence[2].status, "missing");
    assert_eq!(only[0].steps[4].tool_call_id.as_deref(), Some("write-1"));
    assert!(only[0].steps[4].ts.is_some());
    let sessions = find_task_sources(
        home,
        &sales.task_id,
        sales.revision,
        &["sales".into(), "check".into(), "archive".into()],
        None,
    )
    .unwrap();
    assert!(sessions[2].steps.is_empty() && sessions[2].problem.is_some());
    let links = |turns: &[usize]| {
        sessions[0]
            .steps
            .iter()
            .filter(|s| turns.contains(&s.turn))
            .map(|s| s.link.clone())
            .collect::<Vec<_>>()
    };
    let mut sales_links = links(&[1, 3, 4]);
    sales_links.push(sessions[1].steps[0].link.clone());
    let sales =
        save_trace_links(home, &sales.task_id, sales.revision, selection(sales_links)).unwrap();
    assert_eq!(sales.trace_links.len(), 8);
    assert!(sales.trace_links.iter().all(|l| l.step_index != 2));
    let training = create_task(home).unwrap();
    let training = save_trace_links(
        home,
        &training.task_id,
        training.revision,
        selection(links(&[2])),
    )
    .unwrap();
    assert_eq!(training.trace_links.len(), 1);
    let sub = create_task(home).unwrap();
    let sub = save_trace_links(
        home,
        &sub.task_id,
        sub.revision,
        LinkEdit {
            parent_id: Some(sales.task_id.clone()),
            ..selection(links(&[4]))
        },
    )
    .unwrap();
    assert_eq!(sub.trace_links.len(), 2);
    assert_eq!(
        save_trace_links(
            home,
            &sales.task_id,
            sales.revision,
            LinkEdit {
                dependencies: vec![sub.task_id.clone()],
                ..selection(sales.trace_links.clone())
            }
        )
        .unwrap_err()
        .code,
        "TASK_RELATION_CYCLE"
    );
    assert!(delete_task(home, &sales.task_id, sales.revision).is_err());
    assert_eq!(get_task(home, &sales.task_id).unwrap(), sales);
}
#[test]
fn changed_or_forged_steps_must_be_reselected() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let mut run = seed(h);
    let t = create_task(h).unwrap();
    let sources = find_task_sources(h, &t.task_id, t.revision, &["sales".into()], None).unwrap();
    let link = sources[0].steps[0].link.clone();
    let mut forged = link.clone();
    forged.step_index = 2;
    assert!(save_trace_links(h, &t.task_id, t.revision, selection(vec![forged])).is_err());
    let t = save_trace_links(h, &t.task_id, t.revision, selection(vec![link.clone()])).unwrap();
    run.steps[0].text = Some("另一条任务".into());
    write_run_cache(h, "sales", &run).unwrap();
    assert_eq!(
        save_trace_links(h, &t.task_id, t.revision, selection(vec![link]))
            .unwrap_err()
            .code,
        "TRACE_STALE"
    );
    let latest = find_task_sources(h, &t.task_id, t.revision, &["sales".into()], None).unwrap();
    assert_ne!(
        latest[0].steps[0].link.source_digest,
        t.trace_links[0].source_digest
    );
    assert!(
        save_trace_links(h, &t.task_id, t.revision, selection(vec![]))
            .unwrap()
            .trace_links
            .is_empty()
    );
}

#[test]
fn failed_and_missing_tool_results_are_distinct_from_successful_writes() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let mut run = seed(h);
    let t = create_task(h).unwrap();
    for error in [Some(true), None] {
        run.steps[5].is_error = error;
        write_run_cache(h, "sales", &run).unwrap();
        let sessions =
            find_task_sources(h, &t.task_id, t.revision, &["sales".into()], None).unwrap();
        assert_eq!(sessions[0].steps[4].is_error, error);
    }
}
