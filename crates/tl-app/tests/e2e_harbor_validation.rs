use serde_json::{json, Value};
use tl_app::harbor_runner::{check_probe, parse_trial};

#[test]
fn unavailable_or_incompatible_runner_is_distinct_from_docker_offline() {
    assert!(!check_probe("", "", "").available);
    assert!(!check_probe("linux 29", "", "").available);
    assert!(!check_probe("linux 29", "sha256:runner", "0.31.0").available);
    assert!(check_probe("linux 29", "sha256:runner", "0.32.0").available);
    assert!(!check_probe("windows 29", "sha256:runner", "0.32.0").available);
}

fn result() -> (Value, Value) {
    let job = json!({"id":"run1","finished_at":"2026-12-29T05:41:54.642549", "n_total_trials":1,"stats":{"n_completed_trials":1,"n_errored_trials":0,"n_cancelled_trials":0,"n_retries":0}});
    let trial = json!({"task_name":"sales-summary","task_id":{"path":"sales-summary"},"trial_name":"sales-summary__unique", "config":{"job_id":"run1","trial_name":"sales-summary__unique","trials_dir":"/job/jobs/nop","agent":{"name":"nop"}},
        "agent_info":{"name":"nop"},"started_at":"2026-12-29T05:41:31Z","finished_at":"2026-12-29T05:41:54Z","exception_info":null,
        "verifier_environment_mode":"separate","reward_valid":true,"verifier_result":{"rewards":{"reward":0.0}}});
    (job, trial)
}

#[test]
fn only_the_current_completed_trial_with_an_explicit_valid_binary_reward_counts() {
    let (job, trial) = result();
    let parse =
        |job: &Value, trial: &Value| parse_trial(job, trial, "sales-summary__unique", "nop", None);
    assert_eq!(parse(&job, &trial).unwrap().reward, 0);
    assert!(parse(&Value::Null, &trial).is_err());
    assert!(parse(&job, &Value::Null).is_err());
    for (path, bad) in [
        ("/config/job_id", json!("stale")),
        ("/trial_name", json!("wrong")),
        ("/agent_info/name", json!("oracle")),
        ("/verifier_environment_mode", json!("shared")),
        ("/task_name", json!("wrong")),
        ("/finished_at", Value::Null),
        ("/reward_valid", json!(false)),
        ("/verifier_result/rewards/reward", json!(0.5)),
        ("/verifier_result/rewards/reward", Value::Null),
    ] {
        let mut broken = trial.clone();
        *broken.pointer_mut(path).unwrap() = bad;
        assert!(parse(&job, &broken).is_err(), "{path}");
    }
    for exception in [
        "BuildError",
        "AgentTimeoutError",
        "CancelledError",
        "NonZeroAgentExitCodeError",
    ] {
        let mut broken = trial.clone();
        broken["exception_info"] =
            json!({"exception_type":exception,"exception_message":"keep-this-private"});
        let error = parse(&job, &broken).unwrap_err();
        assert!(!error.message.contains("keep-this-private"));
    }
    let mut missing = trial;
    missing.as_object_mut().unwrap().remove("exception_info");
    assert!(parse(&job, &missing).is_err());
}
