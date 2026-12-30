use std::{
    path::Path,
    sync::{Arc, Barrier, Mutex},
    time::{Duration, Instant},
};
use tempfile::tempdir;
use tl_app::{model_jobs::*, model_settings::*, tasks::*, Task, TaskEdit};
use tl_model::{Protocol, SendError, Sender};

#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<(String, String)>>,
    gate: Option<Barrier>,
    forged: bool,
}
impl Sender for Recorder {
    fn send(
        &self,
        _: Protocol,
        url: &str,
        body: &str,
        key: Option<&str>,
    ) -> Result<String, SendError> {
        assert_eq!(key, Some("sample-credential-0001"));
        self.calls.lock().unwrap().push((url.into(), body.into()));
        if let Some(gate) = &self.gate {
            gate.wait();
            gate.wait();
        }
        let data: serde_json::Value = serde_json::from_str(body).unwrap();
        let input: serde_json::Value =
            serde_json::from_str(data["messages"][1]["content"].as_str().unwrap()).unwrap();
        let id = if self.forged {
            "forged"
        } else {
            input["segment_id"].as_str().unwrap()
        };
        Ok(serde_json::json!({"suggestions":[{"segment_id":id,"original":"星海","replacement":"公司A","reason":"名称"}]}).to_string())
    }
}
fn setup(home: &Path, sender: Arc<Recorder>) -> (ModelJobs, ModelStore, Task, ModelSelection) {
    let store = ModelStore::new(home);
    let s = store
        .save_model_service(ServiceEdit {
            service_id: None,
            version: 0,
            name: "合成".into(),
            protocol: Protocol::Openai,
            base_url: "https://model.example.com/v1".into(),
            model: "demo-1".into(),
            purposes: vec![Purpose::Redact],
        })
        .unwrap()
        .services
        .remove(0);
    let c = store
        .store_credential(
            CredentialEdit {
                credential_id: None,
                service_id: s.service_id.clone(),
                service_version: 1,
                alias: "演示".into(),
                purposes: s.purposes,
                session_only: true,
            },
            "sample-credential-0001".into(),
        )
        .unwrap()
        .credentials
        .remove(0);
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let task = create_task(home).unwrap();
    let task = save_task(
        home,
        &task.task_id,
        task.revision,
        TaskEdit {
            title: "星海销售".into(),
            instruction: "星海 13800000000".into(),
            approach: "纯人工内容".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let task = set_task_policy(
        home,
        &task.task_id,
        task.revision,
        ModelPolicy::Allowed,
        vec!["approach".into()],
    )
    .unwrap();
    let jobs = ModelJobs::with_sender(home, store.clone(), sender);
    let pasted = vec!["星海".into(), "".into(), "排除行".into()];
    let scope = jobs
        .get_model_scope(&task.task_id, task.revision, Purpose::Redact, &pasted)
        .unwrap();
    assert_eq!(scope.segments.len(), 4);
    assert!(!scope
        .segments
        .iter()
        .any(|x| x.text.contains("13800000000") || x.text.contains("纯人工")));
    let segments = scope
        .segments
        .into_iter()
        .take(3)
        .map(|s| SelectedSegment {
            segment_id: s.segment_id,
            text: s.text + " 13900000000",
        })
        .collect();
    let selection = ModelSelection {
        purpose: Purpose::Redact,
        service_id: s.service_id,
        service_version: 1,
        credential_id: Some(c.credential_id),
        model: s.model,
        scope_id: scope.scope_id,
        pasted,
        segments,
    };
    (jobs, store, task, selection)
}
fn finish(jobs: &ModelJobs, id: &str) -> ModelResult {
    let start = Instant::now();
    loop {
        let result = jobs.get_model_result(id).unwrap();
        if result.status != JobStatus::Running {
            return result;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn added_phones_reuse_the_scope_aliases_without_collisions() {
    let tmp = tempdir().unwrap();
    let (jobs, _, task, mut selection) = setup(tmp.path(), Arc::default());
    selection.pasted = vec!["销售 13812345678".into()];
    let scope = jobs
        .get_model_scope(
            &task.task_id,
            task.revision,
            Purpose::Redact,
            &selection.pasted,
        )
        .unwrap();
    let pasted = scope
        .segments
        .into_iter()
        .find(|s| s.row == Some(0))
        .unwrap();
    selection.scope_id = scope.scope_id;
    selection.segments = vec![SelectedSegment {
        segment_id: pasted.segment_id,
        text: pasted.text + " 13900001111 13812345678",
    }];
    let preview = jobs
        .prepare_model_review(&task.task_id, task.revision, selection)
        .unwrap();
    assert!(preview.requests[0].contains("销售 [PHONE_2] [PHONE_3] [PHONE_2]"));
}

#[test]
fn only_second_confirmation_releases_exact_bytes_once_and_audit_has_no_text() {
    let tmp = tempdir().unwrap();
    let sender = Arc::new(Recorder::default());
    let (jobs, store, t, mut selection) = setup(tmp.path(), sender.clone());
    selection.segments.truncate(1);
    let preview = jobs
        .prepare_model_review(&t.task_id, t.revision, selection.clone())
        .unwrap();
    assert!(jobs.cancel_model_review(&preview.preview_id));
    assert_eq!(
        jobs.confirm_model_send(&preview.preview_id)
            .unwrap_err()
            .code,
        "PREVIEW_INVALID"
    );
    let p = jobs
        .prepare_model_review(&t.task_id, t.revision, selection)
        .unwrap();
    assert_eq!(
        ModelJobs::with_sender(tmp.path(), store, sender.clone())
            .confirm_model_send(&p.preview_id)
            .unwrap_err()
            .code,
        "PREVIEW_INVALID"
    );
    assert!(sender.calls.lock().unwrap().is_empty());
    let json = serde_json::to_string(&p).unwrap();
    for excluded in [
        "13900000000",
        "13800000000",
        "排除行",
        "sample-credential",
        "纯人工",
    ] {
        assert!(!json.contains(excluded))
    }
    let start = Barrier::new(2);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                s.spawn(|| {
                    start.wait();
                    jobs.confirm_model_send(&p.preview_id)
                })
            })
            .collect();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(Result::is_ok)
                .count(),
            1
        );
    });
    let result = finish(&jobs, &p.preview_id);
    assert_eq!(
        (result.status, result.sent, result.suggestions.len()),
        (JobStatus::Succeeded, 1, 1)
    );
    assert_eq!(
        *sender.calls.lock().unwrap(),
        vec![(p.destination, p.requests[0].clone())]
    );
    let audit = std::fs::read_to_string(tmp.path().join("model-audit.jsonl")).unwrap();
    for excluded in [
        "星海",
        "sample-credential",
        "公司A",
        "13800000000",
        "https://",
    ] {
        assert!(!audit.contains(excluded))
    }
    assert_eq!(get_task(tmp.path(), &t.task_id).unwrap(), t);
    save_task(tmp.path(), &t.task_id, t.revision, TaskEdit::default()).unwrap();
    assert_eq!(
        jobs.get_model_result(&p.preview_id).unwrap().status,
        JobStatus::Stale
    );
}
#[test]
fn changing_scope_key_or_policy_rejects_pending_authorization() {
    let tmp = tempdir().unwrap();
    let sender = Arc::new(Recorder::default());
    let (jobs, store, t, mut selection) = setup(tmp.path(), sender.clone());
    let prepare = |s| {
        jobs.prepare_model_review(&t.task_id, t.revision, s)
            .unwrap()
            .preview_id
    };
    let old = prepare(selection.clone());
    selection.segments.pop();
    let next = prepare(selection.clone());
    assert_eq!(
        jobs.confirm_model_send(&old).unwrap_err().code,
        "PREVIEW_STALE"
    );
    store.set_model_policy(ModelPolicy::Local).unwrap();
    assert_eq!(
        jobs.confirm_model_send(&next).unwrap_err().code,
        "MODEL_USE_DENIED"
    );
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let id = prepare(selection.clone());
    store
        .delete_credential(selection.credential_id.as_deref().unwrap())
        .unwrap();
    assert_eq!(
        jobs.confirm_model_send(&id).unwrap_err().code,
        "PREVIEW_STALE"
    );
    assert!(sender.calls.lock().unwrap().is_empty());
}
#[test]
fn cancel_during_first_request_stops_remaining_two_and_forged_ids_are_rejected() {
    for forged in [false, true] {
        let tmp = tempdir().unwrap();
        let sender = Arc::new(Recorder {
            gate: (!forged).then(|| Barrier::new(2)),
            forged,
            ..Default::default()
        });
        let (jobs, _, t, selection) = setup(tmp.path(), sender.clone());
        let p = jobs
            .prepare_model_review(&t.task_id, t.revision, selection)
            .unwrap();
        jobs.confirm_model_send(&p.preview_id).unwrap();
        if let Some(gate) = &sender.gate {
            gate.wait();
            assert!(jobs.cancel_model_review(&p.preview_id));
            gate.wait();
        }
        let result = finish(&jobs, &p.preview_id);
        assert_eq!(
            result.status,
            if forged {
                JobStatus::Failed
            } else {
                JobStatus::Cancelled
            }
        );
        assert_eq!((result.sent, result.unknown, result.total), (1, 0, 3));
        assert!(result.suggestions.is_empty());
        assert_eq!(sender.calls.lock().unwrap().len(), 1);
        assert_eq!(get_task(tmp.path(), &t.task_id).unwrap(), t);
    }
}

#[test]
fn restricts_long_segments_to_utf16_source_offsets_and_csv_cannot_become_a_formula() {
    use tl_app::{
        material_review::{apply_review, review_materials, ReviewAction},
        materials::import_material,
        MaterialRole,
    };
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let (jobs, _, t, _) = setup(h, Arc::new(Recorder::default()));
    let csv = h.join("demo.csv");
    std::fs::write(&csv, "星海=12+3,普通\n").unwrap();
    let t = import_material(h, &t.task_id, t.revision, &csv, MaterialRole::Input).unwrap();
    let report = review_materials(h, &t.task_id, t.revision).unwrap();
    let doc = report
        .documents
        .iter()
        .find(|d| d.text == "星海=12+3")
        .unwrap();
    let action = ReviewAction::Manual {
        document_id: doc.id.clone(),
        before: "".into(),
        selected: "星海".into(),
        replacement: "".into(),
        all: false,
    };
    assert_eq!(
        apply_review(h, &t.task_id, t.revision, &report.scope_id, action)
            .unwrap_err()
            .code,
        "CSV_FORMULA"
    );
    let pasted = vec![
        "🍎".repeat(6000) + "星海",
        "🍎".repeat(6000) + " 13800000000",
    ];
    let scope = jobs
        .get_model_scope(&t.task_id, t.revision, Purpose::Redact, &pasted)
        .unwrap();
    let last = scope
        .segments
        .iter()
        .find(|s| s.row == Some(0) && s.text == "星海")
        .unwrap();
    assert_eq!(last.source_start, 12000);
    assert_eq!(last.source_text.as_deref(), Some("星海"));
    assert!(scope
        .segments
        .iter()
        .filter(|s| s.row == Some(1))
        .all(|s| s.source_text.is_none()));
}

#[test]
fn real_loopback_preview_matches_ipc_bytes_and_only_auth_header_carries_the_key() {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let (mock, store, t, mut selection) = setup(home, Arc::new(Recorder::default()));
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let service = store
        .save_model_service(ServiceEdit {
            base_url: format!("http://{}/v1", socket.local_addr().unwrap()),
            name: "回环测试".into(),
            version: 1,
            service_id: Some(selection.service_id.clone()),
            model: selection.model.clone(),
            purposes: vec![Purpose::Redact],
            protocol: Protocol::Openai,
        })
        .unwrap()
        .services
        .remove(0);
    selection.service_version = service.version;
    let key = "synthetic-loopback-test-001";
    let state = store
        .store_credential(
            CredentialEdit {
                alias: "合成别名".into(),
                session_only: true,
                service_version: service.version,
                service_id: service.service_id,
                credential_id: None,
                purposes: service.purposes,
            },
            key.into(),
        )
        .unwrap();
    selection.credential_id = Some(state.credentials[0].credential_id.clone());
    selection.segments.truncate(1);
    let jobs = ModelJobs::new(home, store);
    let p = jobs
        .prepare_model_review(&t.task_id, t.revision, selection)
        .unwrap();
    let ipc = serde_json::to_value(&p).unwrap();
    assert!(!ipc.to_string().contains(key));
    assert!(mock.confirm_model_send(&p.preview_id).is_err());
    socket.set_nonblocking(true).unwrap();
    assert!(socket.accept().is_err());
    jobs.confirm_model_send(&p.preview_id).unwrap();
    let start = Instant::now();
    let mut stream = loop {
        if let Ok((stream, _)) = socket.accept() {
            break stream;
        }
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(10));
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut reader = BufReader::new(&mut stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut head).unwrap() > 0)
    }
    let size = head
        .to_lowercase()
        .lines()
        .find_map(|line| {
            line.strip_prefix("content-length: ")
                .and_then(|s| s.parse().ok())
        })
        .unwrap();
    let mut body = vec![0; size];
    reader.read_exact(&mut body).unwrap();
    assert_eq!(body, ipc["requests"][0].as_str().unwrap().as_bytes());
    assert!(head.starts_with("POST /v1/chat/completions "));
    assert_eq!(head.matches(key).count(), 1);
    assert!(head
        .to_lowercase()
        .contains(&format!("authorization: bearer {key}\r\n")));
    let response = serde_json::json!({"choices":[{"message":{"content":r#"{"suggestions":[]}"#}}]})
        .to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
    let result = finish(&jobs, &p.preview_id);
    assert_eq!(result.status, JobStatus::Succeeded);
    assert!(!serde_json::to_string(&result).unwrap().contains(key));
    for path in [
        home.join("model-services.json"),
        home.join("model-audit.jsonl"),
        home.join("tasks").join(&t.task_id).join("task.json"),
    ] {
        assert!(!std::fs::read_to_string(path).unwrap().contains(key))
    }
}

#[test]
fn rechecks_rules_snapshot_service_and_task_restrictions_before_send() {
    for change in ["rules", "snapshot", "destination", "model", "task_policy"] {
        let tmp = tempdir().unwrap();
        let h = tmp.path();
        let sender = Arc::new(Recorder::default());
        let (jobs, store, t, mut selection) = setup(h, sender.clone());
        let file = h.join("notes.txt");
        std::fs::write(&file, "业务资料").unwrap();
        let t = tl_app::materials::import_material(
            h,
            &t.task_id,
            t.revision,
            &file,
            tl_app::MaterialRole::Input,
        )
        .unwrap();
        let scope = jobs
            .get_model_scope(&t.task_id, t.revision, Purpose::Redact, &selection.pasted)
            .unwrap();
        selection.scope_id = scope.scope_id;
        selection.segments.truncate(1);
        let p = jobs
            .prepare_model_review(&t.task_id, t.revision, selection.clone())
            .unwrap();
        match change {
            "rules" => {
                tl_app::save_lexicon_entries(h, vec![]).unwrap();
            }
            "snapshot" => {
                let snapshot = h
                    .join("tasks")
                    .join(&t.task_id)
                    .join("versions")
                    .join(&t.versions[0].version_id)
                    .join("notes.txt");
                std::fs::write(snapshot, "其它资料").unwrap();
            }
            "task_policy" => {
                set_task_policy(h, &t.task_id, t.revision, ModelPolicy::Manual, vec![]).unwrap();
            }
            _ => {
                let s = store.list_model_services().unwrap().services.remove(0);
                store
                    .save_model_service(ServiceEdit {
                        service_id: Some(s.service_id),
                        version: 1,
                        name: s.name,
                        protocol: s.protocol,
                        base_url: if change == "destination" {
                            "https://other.example.com/v1".into()
                        } else {
                            s.base_url
                        },
                        model: if change == "model" {
                            "demo-2".into()
                        } else {
                            s.model
                        },
                        purposes: s.purposes,
                    })
                    .unwrap();
            }
        }
        let error = jobs.confirm_model_send(&p.preview_id).unwrap_err();
        assert_eq!(
            error.code,
            if change == "task_policy" {
                "MODEL_USE_DENIED"
            } else {
                "PREVIEW_STALE"
            },
            "{change}"
        );
        assert!(sender.calls.lock().unwrap().is_empty());
        assert_eq!(
            jobs.confirm_model_send(&p.preview_id).unwrap_err().code,
            "PREVIEW_INVALID"
        );
    }
}
