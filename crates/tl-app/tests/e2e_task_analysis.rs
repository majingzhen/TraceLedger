use serde_json::json;
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::tempdir;
use tl_app::{
    delivery::{DeliveryFormat, DeliveryManager, DeliveryStatus},
    index::*,
    material_review::{apply_review, review_materials, ReviewAction},
    materials::import_material,
    model_jobs::*,
    model_settings::*,
    task_analysis::*,
    task_sources::*,
    tasks::*,
    MaterialRole, Task, TaskEdit,
};
use tl_model::{Protocol, SendError, Sender};

struct Simulated {
    purpose: Purpose,
    forge: bool,
    field: &'static str,
}
impl Sender for Simulated {
    fn send(&self, _: Protocol, _: &str, body: &str, _: Option<&str>) -> Result<String, SendError> {
        for excluded in [
            "会话原始内容",
            "未选工具参数",
            "隐藏做法",
            "资料目录",
            "销售成果.txt",
            "13800000000",
        ] {
            assert!(!body.contains(excluded), "发送了未选内容")
        }
        let request: serde_json::Value = serde_json::from_str(body).unwrap();
        let message: serde_json::Value =
            serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
        let segments = message["segments"]
            .as_array()
            .ok_or(SendError::InvalidResponse)?;
        let ids: Vec<_> = segments
            .iter()
            .map(|s| {
                if self.forge {
                    "fake-step"
                } else {
                    s["segment_id"].as_str().unwrap()
                }
            })
            .collect();
        let answer = if self.purpose == Purpose::Analyze {
            let candidates=segments.iter().zip(ids).map(|(s,id)|{
                let title=if s["text"].as_str().unwrap().contains("培训"){"培训计划"}else{"销售汇总"};
                json!({"title":title,"segment_ids":[id],"owner":"运营","dependencies":[],"missing":["验收清单"],"evidence":"用户要求"})
            }).collect::<Vec<_>>();
            json!({"candidates":candidates})
        } else {
            if segments.len() != 2
                || segments[0]["role"] != "input"
                || segments[1]["role"] != "output"
            {
                return Err(SendError::InvalidResponse);
            }
            json!({"drafts":[{"segment_ids":ids,"field":self.field,"text":"按组汇总"},{"segment_ids":ids,"field":"answer_text","text":"数额一致"}]})
        };
        Ok(answer.to_string())
    }
}
fn submit(
    home: &Path,
    t: &Task,
    purpose: Purpose,
    forge: bool,
    field: &'static str,
) -> (ModelJobs, ModelResult) {
    let store = ModelStore::new(home);
    let service = store
        .save_model_service(ServiceEdit {
            service_id: None,
            version: 0,
            name: "合成".into(),
            protocol: Protocol::Openai,
            base_url: "http://127.0.0.1:10001/v1".into(),
            model: "demo-analysis".into(),
            purposes: vec![purpose],
        })
        .unwrap()
        .services
        .pop()
        .unwrap();
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let jobs = ModelJobs::with_sender(
        home,
        store,
        Arc::new(Simulated {
            purpose,
            forge,
            field,
        }),
    );
    let scope = jobs
        .get_model_scope(&t.task_id, t.revision, purpose, &[])
        .unwrap();
    let segments = scope
        .segments
        .into_iter()
        .filter(|s| {
            if purpose == Purpose::Analyze {
                s.document_id.is_none()
            } else {
                s.label.contains(".txt")
            }
        })
        .map(|s| SelectedSegment {
            segment_id: s.segment_id,
            text: s.text,
        })
        .collect::<Vec<_>>();
    assert!(!segments.is_empty());
    let p = jobs
        .prepare_model_review(
            &t.task_id,
            t.revision,
            ModelSelection {
                purpose,
                service_id: service.service_id,
                service_version: 1,
                credential_id: None,
                model: service.model,
                scope_id: scope.scope_id,
                pasted: vec![],
                segments,
            },
        )
        .unwrap();
    if purpose == Purpose::Compose {
        assert!(!p.requests[0].contains("approach"))
    }
    jobs.confirm_model_send(&p.preview_id).unwrap();
    let start = Instant::now();
    loop {
        let r = jobs.get_model_result(&p.preview_id).unwrap();
        if r.status != JobStatus::Running {
            return (jobs, r);
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn history(home: &Path) -> Task {
    let mut index = SessionIndex::empty(chrono::Utc::now());
    for id in ["original", "review"] {
        let mut run: tl_ir::RunIR =
            serde_json::from_str(include_str!("../../../fixtures/runir/sample_run.json")).unwrap();
        run.id = id.into();
        run.steps = serde_json::from_value(if id == "original" {
            json!([
                {"index":0,"kind":"user","text":"销售明细"},
                {"index":1,"kind":"assistant","text":"会话原始内容"},
                {"index":2,"kind":"user","text":"培训计划"},
                {"index":3,"kind":"user","text":"汇总".repeat(3200)},
                {"index":4,"kind":"tool_call","tool_name":"Read","args":{"path":"未选工具参数"}},
                {"index":5,"kind":"user","text":"销售排名 13800000000"}
            ])
        } else {
            json!([{"index":0,"kind":"user","text":"复核销售"}])
        })
        .unwrap();
        write_run_cache(home, id, &run).unwrap();
        index.sessions.push(serde_json::from_value(json!({"id":id,"cache_key":id,"source_path":"资料目录","status":"parsed","harness":"dsh","summary":"","title":id})).unwrap());
    }
    save_index(home, &index).unwrap();
    let t = create_task(home).unwrap();
    let t = save_task(
        home,
        &t.task_id,
        t.revision,
        TaskEdit {
            title: "人工原题".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let links = find_task_sources(
        home,
        &t.task_id,
        t.revision,
        &["original".into(), "review".into()],
        None,
    )
    .unwrap()
    .into_iter()
    .flat_map(|s| s.steps.into_iter().map(|s| s.link))
    .collect();
    save_trace_links(
        home,
        &t.task_id,
        t.revision,
        LinkEdit {
            links,
            ..Default::default()
        },
    )
    .unwrap()
}
#[test]
fn groups_across_long_turns_and_sessions_and_keeps_human_title_until_confirmed() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let t = history(home);
    let (jobs, r) = submit(home, &t, Purpose::Analyze, false, "");
    assert_eq!(r.status, JobStatus::Succeeded);
    assert!(r.total > 1 && r.total < 7);
    assert_eq!(r.candidates.len(), 2);
    assert_eq!(r.candidates[0].segment_ids.len(), 6);
    assert_eq!(r.candidates[1].title, "培训计划");
    assert_eq!(get_task(home, &t.task_id).unwrap(), t);
    let other = create_task(home).unwrap();
    assert_eq!(
        jobs.accept_model_suggestion(&other.task_id, other.revision, &r.job_id, &[0])
            .unwrap_err()
            .code,
        "PREVIEW_INVALID"
    );
    let pending = jobs
        .accept_model_suggestion(&t.task_id, t.revision, &r.job_id, &[0])
        .unwrap();
    assert_eq!(pending.title, t.title);
    assert_eq!(pending.trace_links, t.trace_links);
    assert!(!pending.ai_drafts[0].confirmed);
    assert_eq!(pending.ai_drafts[0].source_labels.len(), 6);
    assert!(pending.ai_drafts[0]
        .source_labels
        .iter()
        .any(|s| s.contains("第 4 轮")));
    let confirmed = review_ai_draft(
        home,
        &t.task_id,
        pending.revision,
        0,
        DraftAction::Confirm,
        "核实后的标题".into(),
    )
    .unwrap();
    assert_eq!(confirmed.title, "核实后的标题");
    assert_eq!(confirmed.trace_links.len(), 5);
    assert!(confirmed.trace_links.iter().all(|l| l.step_index != 2));
    assert_eq!(confirmed.ai_drafts[0].original, "人工原题");
    assert!(confirmed.ai_drafts[0].confirmed);
    assert!(jobs
        .accept_model_suggestion(&t.task_id, confirmed.revision, &r.job_id, &[1])
        .is_err());
}
#[test]
fn rejects_forged_references_and_cycles() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let t = history(home);
    let (_, r) = submit(home, &t, Purpose::Analyze, true, "");
    assert_eq!(r.status, JobStatus::Failed);
    assert!(r.candidates.is_empty());
    let sub = create_task(home).unwrap();
    let _ = save_trace_links(
        home,
        &sub.task_id,
        sub.revision,
        LinkEdit {
            parent_id: Some(t.task_id.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        save_trace_links(
            home,
            &t.task_id,
            t.revision,
            LinkEdit {
                parent_id: Some(sub.task_id),
                ..Default::default()
            }
        )
        .unwrap_err()
        .code,
        "TASK_RELATION_CYCLE"
    );
    assert_eq!(get_task(home, &t.task_id).unwrap(), t);
}
fn materials(home: &Path, mut task: Task, name: &str) -> Task {
    for (role, file) in [
        (MaterialRole::Input, "共享输入.txt".to_string()),
        (MaterialRole::Output, format!("{name}成果.txt")),
    ] {
        let path = home.join(&file);
        fs::write(
            &path,
            if role == MaterialRole::Input {
                "共享输入"
            } else {
                name
            },
        )
        .unwrap();
        task = import_material(home, &task.task_id, task.revision, &path, role).unwrap();
    }
    let mut edit = TaskEdit::from(&task);
    edit.title = name.into();
    edit.approach = "隐藏做法".into();
    edit.answer_text = "已经核对".into();
    edit.instruction = "人工说明".into();
    let saved = save_task(home, &task.task_id, task.revision, edit).unwrap();
    set_task_policy(
        home,
        &saved.task_id,
        saved.revision,
        ModelPolicy::Allowed,
        vec!["approach".into()],
    )
    .unwrap()
}
#[test]
fn compose_without_history_respects_manual_fields_and_pending_drafts_are_optional() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let t = materials(home, create_task(home).unwrap(), "销售");
    let (_, blocked) = submit(home, &t, Purpose::Compose, false, "approach");
    assert_eq!(blocked.status, JobStatus::Failed);
    assert!(blocked.drafts.is_empty());
    let (jobs, r) = submit(home, &t, Purpose::Compose, false, "instruction");
    assert_eq!(r.status, JobStatus::Succeeded);
    assert_eq!(get_task(home, &t.task_id).unwrap(), t);
    let pending = jobs
        .accept_model_suggestion(&t.task_id, t.revision, &r.job_id, &[0])
        .unwrap();
    assert_eq!(pending.instruction, "人工说明");
    let locked = set_task_policy(
        home,
        &pending.task_id,
        pending.revision,
        ModelPolicy::Allowed,
        vec!["instruction".into()],
    )
    .unwrap();
    assert_eq!(
        review_ai_draft(
            home,
            &t.task_id,
            locked.revision,
            0,
            DraftAction::Confirm,
            "应用".into()
        )
        .unwrap_err()
        .code,
        "MODEL_USE_DENIED"
    );
    let cleared = review_ai_draft(
        home,
        &t.task_id,
        locked.revision,
        0,
        DraftAction::Discard,
        String::new(),
    )
    .unwrap();
    assert!(cleared.ai_drafts.is_empty());
    assert_eq!(cleared.instruction, t.instruction);
}
#[test]
fn rejected_suggestions_and_shared_history_never_leak_into_either_delivery() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let sales = history(home);
    let other = create_task(home).unwrap();
    let training = save_trace_links(
        home,
        &other.task_id,
        other.revision,
        LinkEdit {
            links: vec![sales.trace_links[2].clone()],
            ..Default::default()
        },
    )
    .unwrap();
    let sales = save_trace_links(
        home,
        &sales.task_id,
        sales.revision,
        LinkEdit {
            links: sales
                .trace_links
                .iter()
                .filter(|s| s.step_index != 2)
                .cloned()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let out = home.join("packages");
    fs::create_dir(&out).unwrap();
    for (t, name, excluded) in [(sales, "销售", "培训"), (training, "培训", "销售")] {
        let t = materials(home, t, name);
        let (_, r) = submit(home, &t, Purpose::Compose, false, "instruction");
        assert_eq!(r.status, JobStatus::Succeeded);
        let report = review_materials(home, &t.task_id, t.revision).unwrap();
        let approved = apply_review(
            home,
            &t.task_id,
            t.revision,
            &report.scope_id,
            ReviewAction::Confirm {
                version_ids: vec![],
                business_checked: true,
            },
        )
        .unwrap();
        let manager = DeliveryManager::new(home);
        let p = manager
            .preview_delivery(
                &t.task_id,
                approved.revision,
                name,
                DeliveryFormat::Directory,
            )
            .unwrap();
        let specs = p.entries.iter().map(|e| e.spec.clone()).collect::<Vec<_>>();
        let manifest = serde_json::to_string(&p.entries).unwrap();
        assert!(manifest.contains(name) && manifest.contains("共享输入"));
        for item in [
            excluded,
            "trace_links",
            "jsonl",
            "会话原始内容",
            "按组汇总",
            "demo-analysis",
        ] {
            assert!(!manifest.contains(item))
        }
        manager.start_delivery(&p.job_id, &out).unwrap();
        let start = Instant::now();
        loop {
            let status = manager.get_delivery_result(&p.job_id).unwrap().status;
            if status != DeliveryStatus::Running {
                assert_eq!(status, DeliveryStatus::Succeeded);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
        tl_pack::delivery::verify_directory(&out.join(name), &specs, &|| false).unwrap();
    }
}

#[test]
fn one_frozen_input_output_request_can_stage_and_confirm_two_drafts_independently() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let t = materials(h, create_task(h).unwrap(), "销售");
    let (jobs, r) = submit(h, &t, Purpose::Compose, false, "instruction");
    assert_eq!((r.sent, r.drafts.len()), (1, 2));
    assert!(jobs
        .accept_model_suggestion(&t.task_id, t.revision, &r.job_id, &[0, 2])
        .is_err());
    assert_eq!(get_task(h, &t.task_id).unwrap(), t);
    let pending = jobs
        .accept_model_suggestion(&t.task_id, t.revision, &r.job_id, &[0, 1])
        .unwrap();
    assert_eq!(pending.ai_drafts.len(), 2);
    let mut edit = TaskEdit::from(&pending);
    edit.pending_edits.insert(1, "待确认的人工核对结果".into());
    let saved = save_task(h, &pending.task_id, pending.revision, edit).unwrap();
    let pending = get_task(h, &saved.task_id).unwrap();
    assert_eq!(pending.ai_drafts[1].text, "待确认的人工核对结果");
    assert!(!pending.ai_drafts[1].confirmed);
    assert_eq!(pending.answer_text, t.answer_text);
    let first = review_ai_draft(
        h,
        &t.task_id,
        pending.revision,
        0,
        DraftAction::Confirm,
        "说明已核对".into(),
    )
    .unwrap();
    let final_task = review_ai_draft(
        h,
        &t.task_id,
        first.revision,
        1,
        DraftAction::Confirm,
        "答案已核对".into(),
    )
    .unwrap();
    assert_eq!(final_task.instruction, "说明已核对");
    assert_eq!(final_task.answer_text, "答案已核对");
    assert_eq!(final_task.ai_drafts[1].original, "已经核对");
    let mut edit = TaskEdit::from(&final_task);
    edit.pending_edits.insert(1, "重写已确认内容".into());
    assert!(save_task(h, &final_task.task_id, final_task.revision, edit).is_err());
    assert_eq!(get_task(h, &final_task.task_id).unwrap(), final_task);
}
