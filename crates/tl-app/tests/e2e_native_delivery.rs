#[path = "support/capture.rs"]
mod support;

use std::{fs, path::Path, thread, time::Duration};
use support::Case;
use tl_app::{
    capture::{CaptureAction, CaptureState, CaptureTemplate},
    delivery::{DeliveryFormat, DeliveryManager, DeliveryStatus},
};

fn assert_native_copy(source: &Path, exported: &Path) {
    let before = fs::read(source).unwrap();
    let after = fs::read(exported).unwrap();
    assert!(!before.is_empty());
    assert!(before == after, "导出 JSONL 已发生字节变化");
}
fn template() -> CaptureTemplate {
    CaptureTemplate {
        include_input: true,
        include_instruction: true,
        include_output: true,
        include_patch: true,
        require_output: true,
        require_patch: false,
    }
}

#[test]
fn native_artifact_keeps_crlf_unknown_fields_and_no_final_newline() {
    let a = Case::new();
    a.launch("ok");
    let review = a.wait();
    assert_eq!(review.status, CaptureState::Review, "{:?}", review.error);
    let trace = review.trace.unwrap();
    let src = a.dir().join("cli/sessions").join(&trace.name);
    let archive = a.dir().join("archive").join(&trace.name);
    assert!(
        trace.content.starts_with(" \t{")
            && trace.content.contains("\r\n")
            && trace.content.contains("keep me")
            && trace.content.ends_with("  ")
    );
    assert_eq!(trace.content.as_bytes(), fs::read(&src).unwrap());
    assert_native_copy(&src, &archive);
    assert!(fs::metadata(&archive).unwrap().permissions().readonly());
    let dm = DeliveryManager::new(a.home.path());
    let preview = |id: &str| {
        dm.preview_capture_delivery(
            &review.task_id,
            review.revision,
            id,
            "原生交付",
            DeliveryFormat::Directory,
            template(),
        )
    };
    assert!(preview(&review.attempt_id).is_err());
    a.finish(CaptureAction::Confirm, None).unwrap();
    assert!(preview(&trace.session_id).is_err());
    let p = preview(&review.attempt_id).unwrap();
    assert_eq!(
        p.entries
            .iter()
            .filter(|e| e.spec.path.ends_with(".jsonl"))
            .count(),
        1
    );
    let out = tempfile::tempdir().unwrap();
    let mut result = dm
        .start_reviewed_delivery(
            &p.job_id,
            out.path(),
            &p.entries
                .iter()
                .filter(|e| e.manual)
                .map(|e| e.spec.path.clone())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    for _ in 0..100 {
        if result.status != DeliveryStatus::Running {
            break;
        }
        thread::sleep(Duration::from_millis(100));
        result = dm.get_delivery_result(&p.job_id).unwrap();
    }
    assert_eq!(
        result.status,
        DeliveryStatus::Succeeded,
        "{:?}",
        result.error
    );
    let root = result.path.unwrap();
    assert_native_copy(&src, &root.join("native").join(&trace.name));
    assert_eq!(
        fs::read_to_string(root.join("output/codex-answer.md")).unwrap(),
        "甲,15.00"
    );
    assert_eq!(
        fs::read_to_string(root.join("input/订单.csv")).unwrap(),
        support::INPUT
    );
    assert!(root.join("changes.json").is_file());
    let p = preview(&review.attempt_id).unwrap();
    fs::write(&src, trace.content.replace("\r\n", "\n")).unwrap();
    assert_eq!(
        preview(&review.attempt_id).unwrap_err().code,
        "NATIVE_TRACE_BLOCKED"
    );
    let out = tempfile::tempdir().unwrap();
    dm.start_reviewed_delivery(
        &p.job_id,
        out.path(),
        &p.entries
            .iter()
            .filter(|e| e.manual)
            .map(|e| e.spec.path.clone())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for _ in 0..100 {
        result = dm.get_delivery_result(&p.job_id).unwrap();
        if result.status != DeliveryStatus::Running {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(result.status, DeliveryStatus::Failed);
    assert!(fs::read_dir(out.path()).unwrap().next().is_none());
}

#[test]
fn damaged_leaking_mixed_and_unverified_data_never_reaches_review() {
    for mode in [
        "half",
        "mixed",
        "secret",
        "own_key",
        "wrong_model",
        "wrong_cwd",
        "no_complete",
        "pii",
        "escaped",
        "wrong_time",
        "runtime",
        "embedded",
        "foreign_payload",
        "no_task",
        "key_field",
        "missing_policy",
        "wrong_policy",
        "foreign_start",
        "no_reply",
        "extra_user",
    ] {
        let a = Case::new();
        a.launch(mode);
        let status = a.wait();
        assert_eq!(
            status.status,
            CaptureState::Blocked,
            "{mode} {:?}",
            status.error
        );
        assert!(status.trace.is_none());
        assert_eq!(status.error.unwrap().code, "NATIVE_TRACE_BLOCKED", "{mode}");
        assert!(a.finish(CaptureAction::Confirm, None).is_err());
        assert!(!a.dir().join("archive").exists());
    }
}

#[test]
fn multiple_candidates_require_an_explicit_bound_selection() {
    let a = Case::new();
    a.launch("two");
    let pending = a.wait();
    assert_eq!(pending.status, CaptureState::Collecting);
    assert_eq!(pending.candidates.len(), 2);
    assert!(a
        .finish(CaptureAction::Collect, Some("../foreign.jsonl".into()))
        .is_err());
    let chosen = &pending.candidates[1];
    a.finish(CaptureAction::Collect, Some(chosen.candidate_id.clone()))
        .unwrap();
    let review = a.wait();
    assert_eq!(review.trace.unwrap().name, chosen.name);
}

#[test]
fn ongoing_write_resets_stability_and_later_byte_changes_block_confirmation() {
    use std::io::Write;
    let a = Case::new();
    a.launch("ok");
    let src = loop {
        let status = tl_app::capture::get_capture_status(a.home.path(), &a.request.task_id)
            .unwrap()
            .unwrap();
        if status.status == CaptureState::Collecting {
            break fs::read_dir(a.dir().join("cli/sessions"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
        }
        assert_eq!(status.status, CaptureState::Running);
        thread::sleep(Duration::from_millis(50));
    };
    for _ in 0..5 {
        fs::OpenOptions::new()
            .append(true)
            .open(&src)
            .unwrap()
            .write_all(b" ")
            .unwrap();
        thread::sleep(Duration::from_millis(110));
        let state = tl_app::capture::get_capture_status(a.home.path(), &a.request.task_id)
            .unwrap()
            .unwrap();
        assert_eq!(state.status, CaptureState::Collecting);
    }
    let review = a.wait();
    assert_eq!(review.status, CaptureState::Review, "{:?}", review.error);
    let text = fs::read_to_string(&src).unwrap();
    fs::write(&src, text.replace("keep me", "changed")).unwrap();
    let result = a.finish(CaptureAction::Confirm, None).unwrap();
    assert_eq!(result.status, CaptureState::Blocked);
    assert_eq!(result.error.unwrap().code, "NATIVE_TRACE_BLOCKED");
}

#[test]
fn template_gates_final_files_and_patch_even_after_review() {
    let a = Case::new();
    a.launch("none");
    let review = a.wait();
    assert_eq!(review.status, CaptureState::Review);
    a.finish(CaptureAction::Confirm, None).unwrap();
    let dm = DeliveryManager::new(a.home.path());
    let preview = |t| {
        dm.preview_capture_delivery(
            &review.task_id,
            review.revision,
            &review.attempt_id,
            "采集包",
            DeliveryFormat::Directory,
            t,
        )
    };
    assert!(preview(template()).is_err());
    let mut t = CaptureTemplate {
        include_instruction: false,
        include_output: false,
        include_patch: false,
        include_input: false,
        require_output: false,
        require_patch: true,
    };
    assert!(preview(t).is_err());
    t.require_patch = false;
    let p = preview(t).unwrap();
    assert_eq!(p.entries.len(), 2);
    assert!(p
        .entries
        .iter()
        .all(|e| e.spec.path.starts_with("native/") || e.spec.path == "changes.json"));
}

#[test]
fn review_warns_on_patch_risk_binary_and_blocks_tampered_frozen_patch() {
    let a = Case::new();
    a.launch("risky");
    let review = a.wait();
    let diff = review.diff.as_ref().unwrap();
    assert!(diff
        .warnings
        .iter()
        .any(|w| w.contains("脱敏") && w.contains("补丁")));
    a.finish(CaptureAction::Confirm, None).unwrap();
    let dm = DeliveryManager::new(a.home.path());
    assert!(dm
        .preview_capture_delivery(
            &review.task_id,
            review.revision,
            &review.attempt_id,
            "原生",
            DeliveryFormat::Directory,
            template()
        )
        .is_err());
    let b = Case::new();
    b.launch("binary");
    let review = b.wait();
    assert!(review
        .diff
        .as_ref()
        .unwrap()
        .warnings
        .iter()
        .any(|w| w.contains("人工")));
    b.finish(CaptureAction::Confirm, None).unwrap();
    let dm = DeliveryManager::new(b.home.path());
    let preview = || {
        dm.preview_capture_delivery(
            &review.task_id,
            review.revision,
            &review.attempt_id,
            "二进制",
            DeliveryFormat::Directory,
            template(),
        )
    };
    let plan = preview().unwrap();
    assert!(plan
        .entries
        .iter()
        .any(|e| e.spec.path == "output/empty.txt" && e.spec.size == 0));
    assert!(dm.start_delivery(&plan.job_id, b.home.path()).is_err());
    assert!(plan
        .entries
        .iter()
        .any(|e| e.manual && e.spec.path == "output/output.bin"));
    let path = b.dir().join("state.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    state["status"]["diff"]["patch"] = serde_json::json!("rewritten");
    fs::write(path, serde_json::to_vec(&state).unwrap()).unwrap();
    assert!(preview().is_err());
}

#[test]
fn client_credential_in_output_name_blocks_delivery() {
    let case = Case::new();
    case.launch("leak_path");
    let status = case.wait();
    assert_eq!(status.status, CaptureState::Blocked);
    assert_eq!(status.error.unwrap().code, "NATIVE_TRACE_BLOCKED");
}
