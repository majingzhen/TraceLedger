//! 只用临时目录、本机进程和合成凭据。模拟客户端复用当前测试二进制。
use serde_json::json;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use tl_app::{
    capture::{self, CaptureAction, CaptureRequest, CaptureState, CaptureStatus},
    materials::import_material,
    model_settings::{CredentialEdit, ModelPolicy, ModelStore, Purpose, ServiceEdit},
    tasks::{create_task, save_task},
    MaterialRole, TaskEdit,
};
use tl_model::Protocol;
use uuid::Uuid;

pub const REQUEST: &str = "按客户汇总订单金额，保留两位小数。";
pub const INPUT: &str = "客户,金额\r\n甲,10\r\n甲,5\r\n";
pub const KEY_1: &str = "local-fixture-credential-001";
pub const KEY_2: &str = "local-fixture-credential-002";

pub struct Case {
    pub home: tempfile::TempDir,
    pub store: ModelStore,
    pub request: CaptureRequest,
}

impl Case {
    pub fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let store = ModelStore::new(home.path());
        let request = configure(home.path(), &store, "http://127.0.0.1:15392/v1", KEY_1);
        Self {
            home,
            store,
            request,
        }
    }
    pub fn dir(&self) -> PathBuf {
        self.home
            .path()
            .join("captures")
            .join(&self.request.task_id)
            .join(&self.request.attempt_id)
    }
    pub fn launch(&self, mode: &str) -> CaptureStatus {
        let root = self.dir();
        capture::start_capture_with(
            self.home.path(),
            &self.store,
            self.request.clone(),
            |args| {
                assert!(args.iter().any(|arg| arg == "--no-read-memories"));
                assert!(!args
                    .iter()
                    .any(|arg| arg == "resume" || arg == KEY_1 || arg == KEY_2));
                fs::write(root.join("mode"), mode).unwrap();
                let mut cmd = Command::new(std::env::current_exe().unwrap());
                cmd.args(["--ignored", "--exact", "support::fake_agent", "--nocapture"]);
                Ok(cmd)
            },
        )
        .unwrap()
    }
    pub fn finish(
        &self,
        action: CaptureAction,
        candidate: Option<String>,
    ) -> Result<CaptureStatus, tl_app::ApiError> {
        capture::finish_capture(
            self.home.path(),
            &self.request.task_id,
            &self.request.attempt_id,
            action,
            candidate,
        )
    }
    pub fn wait(&self) -> CaptureStatus {
        wait(self.home.path(), &self.request.task_id)
    }
}

pub fn configure(home: &Path, store: &ModelStore, url: &str, key: &str) -> CaptureRequest {
    let task = create_task(home).unwrap();
    let path = home.join("订单.csv");
    fs::write(&path, INPUT).unwrap();
    let task = import_material(
        home,
        &task.task_id,
        task.revision,
        &path,
        MaterialRole::Input,
    )
    .unwrap();
    let task = save_task(
        home,
        &task.task_id,
        task.revision,
        TaskEdit {
            instruction: REQUEST.into(),
            ..TaskEdit::from(&task)
        },
    )
    .unwrap();
    store.set_model_policy(ModelPolicy::Allowed).unwrap();
    let service = store
        .save_model_service(ServiceEdit {
            service_id: None,
            version: 0,
            name: "临时服务".into(),
            protocol: Protocol::Openai,
            base_url: url.into(),
            model: "gpt-5.4".into(),
            purposes: vec![Purpose::Capture],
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
                alias: service.service_id.clone(),
                purposes: vec![Purpose::Capture],
                session_only: true,
            },
            key.into(),
        )
        .unwrap()
        .credentials
        .into_iter()
        .find(|c| c.service_id == service.service_id)
        .unwrap();
    CaptureRequest {
        task_id: task.task_id,
        revision: task.revision,
        attempt_id: Uuid::new_v4().to_string(),
        agent_id: "codex".into(),
        service_id: service.service_id,
        service_version: service.version,
        model: service.model,
        credential_id: credential.credential_id,
        rerun_from: None,
        source_dir: None,
        source_digest: None,
    }
}

pub fn wait(home: &Path, task_id: &str) -> CaptureStatus {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = capture::get_capture_status(home, task_id).unwrap().unwrap();
        if !matches!(
            status.status,
            CaptureState::Running | CaptureState::Collecting | CaptureState::Preparing
        ) || !status.candidates.is_empty()
        {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "等待采集超时 {:?}",
            status.status
        );
        thread::sleep(Duration::from_millis(90));
    }
}

#[test]
#[ignore = "由采集进程调用"]
fn fake_agent() {
    if std::env::var_os("TL_CAPTURE_KEY").is_none() {
        return;
    }
    let cwd = std::env::current_dir().unwrap();
    let dir = cwd.parent().unwrap();
    let mode = fs::read_to_string(dir.join("mode")).unwrap();
    let cli = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
    assert_eq!(cli.parent().unwrap(), dir);
    assert!(std::env::var_os("OPENAI_API_KEY").is_none());
    assert!(std::env::var_os("CODEX_THREAD_ID").is_none());
    let key = std::env::var("TL_CAPTURE_KEY").unwrap();
    assert_eq!(key, if mode == "other" { KEY_2 } else { KEY_1 });
    let config = fs::read_to_string(cli.join("config.toml")).unwrap();
    assert!(config.contains(if mode == "other" {
        "15393/v1"
    } else {
        "15392/v1"
    }));
    assert!(!config.contains(&key));
    assert_eq!(fs::read_to_string("订单.csv").unwrap(), INPUT);
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    assert_eq!(input, REQUEST);
    let id = Uuid::new_v4().to_string();
    println!("{}", json!({"type":"thread.started","thread_id":id}));
    let sessions = cli.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    if mode == "slow" {
        thread::sleep(Duration::from_secs(8));
    }
    if mode == "restart" {
        thread::sleep(Duration::from_millis(1700));
    }
    if mode == "fail" {
        std::process::exit(1);
    }
    let timestamp = chrono::Utc::now().to_rfc3339();
    let event = |kind: &str, payload: serde_json::Value| json!({"timestamp":timestamp,"type":kind,"payload":payload,"extra_field":"keep me"});
    let rows = vec![
        event(
            "session_meta",
            json!({"id":id,"cwd":cwd,"timestamp":timestamp,"cli_version":"0.180.0","source":"exec","model_provider":"traceledger"}),
        ),
        event("event_msg", json!({"type":"task_started","turn_id":"one"})),
        event(
            "turn_context",
            json!({"cwd":cwd,"model":"gpt-5.4","turn_id":"one","sandbox_policy":{"type":"workspace-write"},"approval_policy":"never"}),
        ),
        event(
            "response_item",
            json!({"type":"message","role":"user","content":[{"type":"input_text","text":input}]}),
        ),
        event(
            "event_msg",
            json!({"type":"item_completed","thread_id":id,"turn_id":"one","item":{"type":"UserMessage","content":[{"type":"text","text":input}]}}),
        ),
        event(
            "response_item",
            json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"甲,15.00"}]}),
        ),
        event(
            "event_msg",
            json!({"type":"task_complete","turn_id":"one","last_agent_message":"甲,15.00"}),
        ),
    ];
    let mut text = rows
        .iter()
        .map(|r| format!(" \t{r}  "))
        .collect::<Vec<_>>()
        .join("\r\n");
    match mode.as_str() {
        "half" => text.push_str("\r\n{\"type\":"),
        "secret" => text = text.replace("keep me", "AKIAIOSFODNN7EXAMPLE"),
        "pii" => text = text.replace("keep me", "手机号 13800138000"),
        "escaped" => text = text.replace("keep me", r"\u0041KIAIOSFODNN7EXAMPLE"),
        "wrong_time" => text = text.replace(&timestamp, "2022-10-08T00:00:00Z"),
        "runtime" => text = text.replace("traceledger", "unrelated"),
        "embedded" => text = text.replace("keep me", &format!("prefix-{key}-suffix")),
        "foreign_payload" => text = text.replace("\"role\":\"assistant\"", "\"role\":\"user\""),
        "no_task" => text = text.replace("task_started", "other"),
        "key_field" => text = text.replace("extra_field", &key),
        "missing_policy" => text = text.replace("approval_policy", "other_field"),
        "wrong_policy" => text = text.replace("workspace-write", "danger-full-access"),
        "foreign_start" => text = text.replace(&rows[5].to_string(), &format!("{}\r\n{}", event("event_msg",json!({"type":"item_started","item":{"type":"UserMessage","text":"另一项任务"}})),rows[5])),
        "no_reply" => text = text.replace("output_text", "empty_reply"),
        "extra_user" => text = text.replace(&rows[5].to_string(), &format!("{}\r\n{}", event("event_msg",json!({"type":"item_completed","item":{"type":"user_message","text":"其他需求"}})),rows[5])),
        "own_key" => text = text.replace("keep me", &key),
        "wrong_model" => text = text.replace("gpt-5.4", "other-model"),
        "mixed" => {
            text = text.replace(&rows[5].to_string(), &format!("{}\r\n{}", rows[3], rows[5]))
        }
        "no_complete" => text = text.replace("task_complete", "unknown"),
        "wrong_cwd" => text = text.replace("work", "foreign"),
        "two" => fs::write(sessions.join(format!("rollout-second-{id}.jsonl")), &text).unwrap(),
        _ => (),
    }
    if mode == "old" {
        let old = Uuid::new_v4().to_string();
        fs::write(
            sessions.join(format!("rollout-old-{old}.jsonl")),
            text.replace(&id, &old),
        )
        .unwrap();
    }
    fs::write(sessions.join(format!("rollout-test-{id}.jsonl")), &text).unwrap();
    if mode != "none" {
        fs::write("codex-answer.md", "甲,15.00").unwrap();
    }
    if mode == "risky" {
        fs::write("private.txt", "手机号 13800138000").unwrap();
    }
    if mode == "binary" {
        fs::write("output.bin", [0, 1, 0, 255, 0, 2]).unwrap();
        fs::write("empty.txt", []).unwrap();
    }
    if mode == "leak_path" {
        fs::write(&key, "ok").unwrap();
    }
    println!("{}", json!({"type":"turn.completed"}));
}
