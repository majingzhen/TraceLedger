#[path = "support/harbor.rs"]
mod support;
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use tl_app::{
    delivery::DeliveryFormat,
    harbor_runner::*,
    harbor_task::*,
    model_settings::{CredentialEdit, ModelPolicy, ModelStore, Purpose, ServiceEdit},
};
use tl_model::Protocol;

const KEY: &str = "fixture-evaluation-secret-001";
fn configure(
    store: &ModelStore,
    draft: &HarborTask,
    image: &str,
    base_url: &str,
    purpose: Purpose,
    protocol: Protocol,
) -> HarborEvaluation {
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let service = store
        .save_model_service(ServiceEdit {
            service_id: None,
            version: 0,
            name: "测试服务".into(),
            model: "gpt-4o-mini".into(),
            base_url: base_url.into(),
            purposes: vec![purpose],
            protocol,
        })
        .unwrap()
        .services
        .pop()
        .unwrap();
    let credential = store
        .store_credential(
            CredentialEdit {
                credential_id: None,
                service_id: service.service_id.clone(),
                service_version: service.version,
                alias: "测试".into(),
                purposes: vec![purpose],
                session_only: true,
            },
            KEY.into(),
        )
        .unwrap()
        .credentials
        .pop()
        .unwrap();
    HarborEvaluation {
        task_id: draft.task_id.clone(),
        digest: draft.digest.clone(),
        image: image.into(),
        agent_id: "terminus-2".into(),
        model: service.model,
        credential_id: credential.credential_id,
        service_id: service.service_id,
        service_version: service.version,
    }
}

#[test]
fn wrong_scope_and_protocol_are_denied_before_starting_any_job() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let (_, request) = support::sales(home, "订单.xlsx");
    let draft = build_harbor_task(home, request).unwrap();
    let store = ModelStore::new(home);
    for (purpose, protocol) in [
        (Purpose::Capture, Protocol::Openai),
        (Purpose::Evaluate, Protocol::Ollama),
    ] {
        let req = configure(
            &store,
            &draft,
            "image",
            "http://127.0.0.1:15098/v1",
            purpose,
            protocol,
        );
        assert_eq!(
            start_harbor_evaluation(home, &store, req).unwrap_err().code,
            "MODEL_USE_DENIED"
        );
    }
    assert!(get_harbor_result(home, &draft.task_id).unwrap().is_empty());
}

fn wait(home: &Path, id: &str) -> HarborRun {
    let clock = Instant::now();
    loop {
        let job = get_harbor_result(home, id).unwrap().remove(0);
        if job.status != HarborStatus::Running {
            return job;
        }
        assert!(clock.elapsed() < Duration::from_secs(900));
        thread::sleep(Duration::from_millis(600));
    }
}

fn serve(listener: TcpListener) {
    for _ in 0..2 {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut headers).unwrap() > 0);
        }
        assert!(headers.starts_with("POST /v1/chat/completions "));
        assert!(headers.contains(&format!("Bearer {KEY}")));
        let len = headers
            .to_lowercase()
            .lines()
            .find_map(|line| {
                line.strip_prefix("content-length: ")
                    .and_then(|x| x.parse::<usize>().ok())
            })
            .unwrap();
        let mut data = vec![0; len];
        reader.read_exact(&mut data).unwrap();
        let body: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(body["model"], "gpt-4o-mini");
        assert!(!body.to_string().contains("客户01"));
        let action = json!({"analysis":"ready","plan":"finish","commands":[],"task_complete":true})
            .to_string();
        let response=json!({"id":"chatcmpl-fixture","object":"chat.completion","created":1798500000,"model":"gpt-4o-mini","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":action}}],"usage":{"prompt_tokens":16,"completion_tokens":8,"total_tokens":24}}).to_string();
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
    }
}

#[test]
#[ignore = "需要本机 Docker Desktop Linux 与 traceledger/harbor:0.32.0"]
fn real_checks_evaluation_cancellation_and_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let (task, request) = support::sales(home, "订单.xlsx");
    let id = &task.task_id;
    let draft = build_harbor_task(home, request).unwrap();
    let probe = probe_harbor();
    assert!(probe.available, "{probe:?}");
    let check = start_harbor_check(home, id, &draft.digest, &probe.image).unwrap();
    assert!(harbor_active());
    let duplicate = start_harbor_check(home, id, &draft.digest, &probe.image).unwrap_err();
    let first = get_harbor_result(home, id).unwrap();
    assert_eq!(duplicate.code, "HARBOR_ACTIVE");
    assert_eq!(first[0].status, HarborStatus::Running);
    assert_eq!(
        tl_app::tasks::delete_task(home, id, task.revision)
            .unwrap_err()
            .code,
        "HARBOR_ACTIVE"
    );
    let validated = wait(home, id);
    assert!(!harbor_active());
    println!("{validated:?}");
    assert_eq!(validated.status, HarborStatus::Passed);
    assert_eq!(
        validated
            .trials
            .iter()
            .map(|t| t.reward)
            .collect::<Vec<_>>(),
        [1, 0, 0]
    );
    assert_eq!(validated.job_id, check.job_id);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let store = ModelStore::new(home);
    let req = configure(
        &store,
        &draft,
        &probe.image,
        &format!("http://{}/v1", listener.local_addr().unwrap()),
        Purpose::Evaluate,
        Protocol::Openai,
    );
    let server = thread::spawn(move || serve(listener));
    start_harbor_evaluation(home, &store, req.clone()).unwrap();
    let result = wait(home, id);
    println!("{result:?}");
    assert_eq!(result.status, HarborStatus::Passed);
    server.join().unwrap();
    assert_eq!(result.trials[0].reward, 0);
    assert_eq!(result.trials[0].input_tokens, Some(32));
    let zip = export_harbor_task(home, id, &draft.digest, home, DeliveryFormat::Zip).unwrap();
    assert!(zip.ends_with("sales-summary.zip"));
    fn inspect(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                inspect(&entry.unwrap().path());
            }
        } else {
            assert!(!String::from_utf8_lossy(&fs::read(path).unwrap()).contains(KEY));
        }
    }
    inspect(home);
    let job = start_harbor_evaluation(home, &store, req.clone()).unwrap();
    thread::sleep(Duration::from_secs(8));
    cancel_harbor_check(home, id, &job.job_id).unwrap();
    assert_eq!(wait(home, id).status, HarborStatus::Cancelled);
    assert!(!harbor_active());
    start_harbor_evaluation(home, &store, req).unwrap();
    save_harbor_file(
        home,
        id,
        &draft.digest,
        "solution/solve.sh",
        "#!/bin/bash\nexit 1\n",
    )
    .unwrap();
    assert_eq!(wait(home, id).status, HarborStatus::Stale);
    assert_eq!(get_harbor_result(home, id).unwrap().len(), 4);
}
