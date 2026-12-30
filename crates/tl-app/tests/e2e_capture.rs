#[path = "support/capture.rs"]
mod support;

use std::{fs, path::Path};
use support::{Case, KEY_1, KEY_2};
use tl_app::{
    agent_launch::get_agent_capabilities,
    capture::{self, CaptureAction, CaptureState},
    model_settings::{Purpose, ServiceEdit},
};
use uuid::Uuid;

// 由独立的临时父进程加载采集记录，验证应用真正退出后也能接管正在运行的客户端。
#[cfg(windows)]
#[test]
#[ignore = "由重启测试调用"]
fn restart_parent() {
    let Some(root) = std::env::var_os("TL_FIXTURE_HOME") else {
        return;
    };
    let home = Path::new(&root);
    let models = tl_app::model_settings::ModelStore::new(home);
    let request = support::configure(home, &models, "http://127.0.0.1:15392/v1", KEY_1);
    let path = home
        .join("captures")
        .join(&request.task_id)
        .join(&request.attempt_id);
    fs::write(
        home.join("request.json"),
        serde_json::to_vec(&request).unwrap(),
    )
    .unwrap();
    let status = capture::start_capture_with(home, &models, request, |_| {
        fs::write(path.join("mode"), "restart").unwrap();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["--ignored", "--exact", "support::fake_agent", "--nocapture"]);
        Ok(command)
    })
    .unwrap();
    assert_eq!(status.status, CaptureState::Running);
}

#[cfg(windows)]
#[test]
fn restart_while_client_is_running_recovers_same_session_after_parent_exits() {
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let status = std::process::Command::new(exe)
        .env("TL_FIXTURE_HOME", dir.path())
        .args(["--ignored", "--exact", "restart_parent"])
        .status()
        .unwrap();
    assert!(status.success());
    let request: capture::CaptureRequest =
        serde_json::from_slice(&fs::read(dir.path().join("request.json")).unwrap()).unwrap();
    let models = tl_app::model_settings::ModelStore::new(dir.path());
    assert!(models.list_model_services().unwrap().credentials.is_empty());
    let first = capture::start_capture_with(dir.path(), &models, request.clone(), |_| {
        panic!("启动重复进程")
    })
    .unwrap();
    assert_eq!(first.status, CaptureState::Running);
    let result = support::wait(dir.path(), &request.task_id);
    assert_eq!(result.status, CaptureState::Review, "{:?}", result.error);
    assert_eq!(result.attempt_id, request.attempt_id);
    assert!(result.trace.unwrap().content.contains(support::REQUEST));
    no_plaintext(dir.path());
}

fn no_plaintext(root: &Path) {
    for item in fs::read_dir(root).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            no_plaintext(&path);
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        for key in [KEY_1, KEY_2] {
            assert!(
                !bytes.windows(key.len()).any(|part| part == key.as_bytes()),
                "{:?}",
                path.file_name()
            );
        }
    }
}

#[test]
fn independent_configuration_and_matching_session_survive_restart() {
    let mut a = Case::new();
    let other_request =
        support::configure(a.home.path(), &a.store, "http://127.0.0.1:15393/v1", KEY_2);
    let first = a.launch("old");
    let original = std::mem::replace(&mut a.request, other_request);
    let second = a.launch("other");
    assert_ne!(first.workspace, second.workspace);
    assert_eq!(first.status, CaptureState::Running);
    assert_eq!(first.model, second.model);
    assert_ne!(first.destination, second.destination);
    let second = a.wait();
    assert_eq!(second.status, CaptureState::Review, "{:?}", second.error);
    a.request = original;
    let first = a.wait();
    assert_eq!(first.status, CaptureState::Review, "{:?}", first.error);
    assert_ne!(
        first.trace.unwrap().session_id,
        second.trace.unwrap().session_id
    );
    assert_eq!(
        a.finish(CaptureAction::Confirm, None).unwrap().status,
        CaptureState::Ready
    );
    fs::write(first.workspace.join("订单.csv"), "运行后改写").unwrap();
    a.request.rerun_from = Some(first.attempt_id);
    a.request.attempt_id = Uuid::new_v4().to_string();
    a.launch("ok");
    assert_eq!(a.wait().status, CaptureState::Review);
    no_plaintext(a.home.path());
}

#[test]
fn duplicate_click_and_restart_do_not_launch_again_and_cancel_reaps() {
    let a = Case::new();
    let first = a.launch("slow");
    let request = a.request.clone();
    let duplicate = capture::start_capture_with(a.home.path(), &a.store, request.clone(), |_| {
        panic!("duplicate")
    })
    .unwrap();
    assert_eq!(first.attempt_id, duplicate.attempt_id);
    let mut next = request;
    next.attempt_id = Uuid::new_v4().to_string();
    assert_eq!(
        capture::start_capture_with(a.home.path(), &a.store, next, |_| panic!("duplicate"))
            .unwrap_err()
            .code,
        "CAPTURE_ACTIVE"
    );
    assert!(capture::check_delete(a.home.path(), &a.request.task_id).is_err());
    assert_eq!(
        a.finish(CaptureAction::Cancel, None).unwrap().status,
        CaptureState::Cancelled
    );
    assert_eq!(a.wait().status, CaptureState::Cancelled);
    capture::check_delete(a.home.path(), &a.request.task_id).unwrap();
}

#[test]
fn rejects_wrong_assignment_and_reports_launch_and_exit_errors() {
    let mut a = Case::new();
    let run =
        |req| capture::start_capture_with(a.home.path(), &a.store, req, |_| panic!("incompatible"));
    let mut wrong = a.request.clone();
    wrong.model = "not-allowed".into();
    assert!(run(wrong).is_err());
    let service = a
        .store
        .save_model_service(ServiceEdit {
            service_id: None,
            version: 0,
            name: "其它".into(),
            protocol: tl_model::Protocol::Ollama,
            base_url: "http://127.0.0.1:11222".into(),
            model: a.request.model.clone(),
            purposes: vec![Purpose::Capture],
        })
        .unwrap()
        .services
        .pop()
        .unwrap();
    let mut wrong = a.request.clone();
    wrong.service_id = service.service_id;
    assert!(run(wrong).is_err());
    let mut wrong = a.request.clone();
    wrong.agent_id = "workbuddy".into();
    assert!(run(wrong).is_err());
    let caps = get_agent_capabilities(a.home.path());
    assert!(!caps.iter().any(|c| c.agent_id == "chatgpt"));
    assert!(caps
        .iter()
        .any(|c| c.agent_id == "codex" && !c.full_access && !c.interactive));
    assert!(caps
        .iter()
        .any(|c| c.agent_id == "workbuddy" && c.reason.is_some()));
    let failed = capture::start_capture_with(a.home.path(), &a.store, a.request.clone(), |_| {
        Ok(std::process::Command::new(
            a.home.path().join("missing.exe"),
        ))
    })
    .unwrap();
    assert_eq!(failed.status, CaptureState::Failed);
    assert_eq!(a.wait().status, CaptureState::Failed);
    a.request.rerun_from = Some(failed.attempt_id);
    a.request.attempt_id = Uuid::new_v4().to_string();
    a.launch("fail");
    assert_eq!(a.wait().status, CaptureState::Failed);
}

#[cfg(windows)]
#[test]
#[ignore = "需本机 Codex CLI 0.180.0，仅访问合成回环服务"]
fn real_codex_two_capture_keys_native_delivery() {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };
    use tl_app::delivery::{DeliveryFormat, DeliveryManager, DeliveryStatus};

    fn server(key: &'static str) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let join = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut headers = Vec::new();
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line.trim().is_empty() {
                    break;
                }
                headers.push(line.trim().to_owned());
            }
            assert!(headers[0].starts_with("POST /v1/responses "));
            let header = |name: &str| {
                headers
                    .iter()
                    .filter_map(|s| s.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .unwrap()
                    .1
                    .trim()
            };
            assert!(header("authorization") == format!("Bearer {key}"));
            let mut body = vec![0; header("content-length").parse().unwrap()];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "gpt-5.4");
            assert_eq!(
                request["input"].as_array().unwrap().last().unwrap()["content"][0]["text"],
                support::REQUEST
            );
            assert!(!body.windows(key.len()).any(|s| s == key.as_bytes()));
            let message = json!({"id":"msg_1","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"甲,15.00","annotations":[]}]});
            let events = [
                json!({"type":"response.created","response":{"id":"resp_1","object":"response","status":"in_progress"}}),
                json!({"type":"response.output_item.done","output_index":0,"item":message}),
                json!({"type":"response.completed","response":{"id":"resp_1","object":"response","model":"gpt-5.4","status":"completed","output":[message]}}),
            ];
            let data = events
                .into_iter()
                .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
                .collect::<String>();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
        });
        (url, join)
    }
    let home = tempfile::tempdir().unwrap();
    let store = tl_app::model_settings::ModelStore::new(home.path());
    let dm = DeliveryManager::new(home.path());
    let mut executions = Vec::new();
    for key in [KEY_1, KEY_2] {
        let (url, handle) = server(key);
        let req = support::configure(home.path(), &store, &url, key);
        let start = capture::start_capture(home.path(), &store, req).unwrap();
        assert_eq!(start.status, CaptureState::Running, "{:?}", start.error);
        executions.push((start, handle));
    }
    let out = tempfile::tempdir().unwrap();
    for (start, handle) in executions {
        let status = support::wait(home.path(), &start.task_id);
        assert_eq!(status.status, CaptureState::Review, "{:?}", status.error);
        handle.join().unwrap();
        let trace = status.trace.unwrap();
        assert!(trace.content.contains(support::REQUEST));
        assert!(trace.content.contains("甲,15.00"));
        assert_eq!(
            fs::read_to_string(start.workspace.join("codex-answer.md"))
                .unwrap()
                .trim(),
            "甲,15.00"
        );
        capture::finish_capture(
            home.path(),
            &start.task_id,
            &start.attempt_id,
            CaptureAction::Confirm,
            None,
        )
        .unwrap();
        let preview = dm
            .preview_capture_delivery(
                &start.task_id,
                start.revision,
                &start.attempt_id,
                &format!("采集-{}", &start.attempt_id[..8]),
                DeliveryFormat::Zip,
                capture::CaptureTemplate {
                    include_input: true,
                    include_instruction: true,
                    include_output: true,
                    include_patch: true,
                    require_output: true,
                    require_patch: true,
                },
            )
            .unwrap();
        dm.start_reviewed_delivery(
            &preview.job_id,
            out.path(),
            &preview
                .entries
                .iter()
                .filter(|e| e.manual)
                .map(|e| e.spec.path.clone())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for _ in 0..100 {
            if dm.get_delivery_result(&preview.job_id).unwrap().status != DeliveryStatus::Running {
                break;
            }
            thread::sleep(Duration::from_millis(80));
        }
        let result = dm.get_delivery_result(&preview.job_id).unwrap();
        assert_eq!(
            result.status,
            DeliveryStatus::Succeeded,
            "{:?}",
            result.error
        );
        let archive = start
            .workspace
            .parent()
            .unwrap()
            .join("archive")
            .join(trace.name);
        tl_pack::delivery::compare_native_zip(
            &archive,
            &result.path.unwrap(),
            &preview.package_name,
            &preview.entries[0].spec,
            &|| false,
        )
        .unwrap();
    }
    no_plaintext(home.path());
    no_plaintext(out.path());
}

#[test]
fn launch_from_reviewed_tree_rejects_drift_and_replays_original_on_rerun() {
    let mut a = Case::new();
    let source = tempfile::tempdir().unwrap();
    let orders = source.path().join("订单.csv");
    fs::write(&orders, support::INPUT).unwrap();
    fs::create_dir(source.path().join("项目")).unwrap();
    fs::write(source.path().join("项目/note.txt"), "版本一").unwrap();
    fs::write(source.path().join(".env"), "excluded").unwrap();
    fs::write(source.path().join("项目/历史.JSONL"), "other task").unwrap();
    let preview =
        capture::preview_capture_source(a.home.path(), &a.request.task_id, source.path()).unwrap();
    assert!(preview.excluded.contains(&".env".to_owned()));
    assert!(preview.excluded.contains(&"项目/历史.JSONL".to_owned()));
    a.request.source_digest = Some(preview.digest);
    a.request.source_dir = Some(source.path().into());
    fs::write(&orders, "changed").unwrap();
    let error =
        capture::start_capture_with(a.home.path(), &a.store, a.request.clone(), |_| panic!())
            .unwrap_err();
    assert_eq!(error.code, "CAPTURE_SOURCE_CHANGED");
    fs::write(&orders, support::INPUT).unwrap();
    a.launch("ok");
    assert_eq!(a.wait().status, CaptureState::Review);
    let mut different = a.request.clone();
    different.credential_id = Uuid::new_v4().to_string();
    assert!(capture::start_capture_with(a.home.path(), &a.store, different, |_| panic!()).is_err());
    fs::write(&orders, "newer").unwrap();
    a.request.source_dir = None;
    a.request.source_digest = None;
    a.request.rerun_from = Some(a.request.attempt_id.clone());
    a.request.attempt_id = Uuid::new_v4().to_string();
    a.launch("ok");
    assert_eq!(a.wait().status, CaptureState::Review);
    assert_eq!(
        fs::read_to_string(a.dir().join("work/项目/note.txt")).unwrap(),
        "版本一"
    );
    assert!(!a.dir().join("work/.env").exists());
    assert!(!a.dir().join("work/项目/历史.JSONL").exists());
    assert_eq!(fs::read_to_string(orders).unwrap(), "newer");
}
