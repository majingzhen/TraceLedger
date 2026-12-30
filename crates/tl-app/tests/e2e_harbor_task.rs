#[path = "support/harbor.rs"]
mod support;
use std::fs;
use tempfile::tempdir;
use tl_app::{delivery::DeliveryFormat, harbor_task::*, tasks::create_task};
use tl_pack::delivery::{verify_directory, verify_zip};

#[test]
fn reviewed_order_is_the_only_material_and_exports_exactly_the_frozen_manifest() {
    let dir = tempdir().unwrap();
    let home = dir.path();
    let (task, req) = support::sales(home, "订单.xlsx");
    let draft = build_harbor_task(home, req.clone()).unwrap();
    assert_eq!(draft.requirement, req.requirement);
    assert_eq!(draft.files.len(), 10);
    assert_eq!(
        draft
            .files
            .iter()
            .filter(|f| f.spec.path.starts_with("environment/"))
            .count(),
        2
    );
    assert!(draft
        .files
        .iter()
        .all(|f| !f.spec.path.contains("汇总.xlsx")));
    assert_eq!(
        fs::read(draft.directory.join("environment/input/订单.xlsx")).unwrap(),
        include_bytes!("../../../fixtures/delivery/sales/订单.xlsx")
    );
    assert_eq!(
        get_harbor_task(home, &task.task_id)
            .unwrap()
            .unwrap()
            .digest,
        draft.digest
    );
    let specs = draft
        .files
        .iter()
        .map(|f| f.spec.clone())
        .collect::<Vec<_>>();
    let folder = export_harbor_task(
        home,
        &task.task_id,
        &draft.digest,
        home,
        DeliveryFormat::Directory,
    )
    .unwrap();
    assert!(folder.ends_with("sales-summary-未验证"));
    verify_directory(&folder, &specs, &|| false).unwrap();
    let zip = export_harbor_task(
        home,
        &task.task_id,
        &draft.digest,
        home,
        DeliveryFormat::Zip,
    )
    .unwrap();
    verify_zip(&zip, "sales-summary-未验证", &specs, &|| false).unwrap();
    assert!(export_harbor_task(
        home,
        &task.task_id,
        &draft.digest,
        home,
        DeliveryFormat::Zip
    )
    .is_err());
}

#[test]
fn require_starting_version_and_reject_hidden_sheets_or_leaked_answer() {
    let dir = tempdir().unwrap();
    let home = dir.path();
    let (_, mut req) = support::sales(home, "订单.xlsx");
    let empty = create_task(home).unwrap();
    let mut missing = req.clone();
    missing.task_id = empty.task_id;
    missing.revision = empty.revision;
    assert!(build_harbor_task(home, missing).is_err());
    for text in [
        "客户01 合计 20.00 元",
        "客户01合计20.00. 客户02合计10.00.",
        "客户甲合计20.00. 客户乙合计10.00.",
        "总金额30元",
        "原始会话 raw.jsonl",
        "答案：客户02 10.00",
    ] {
        req.requirement = text.into();
        assert!(build_harbor_task(home, req.clone()).is_err(), "{text}");
    }
    let (_, hidden) = support::sales(home, "订单-待处理.xlsx");
    assert!(build_harbor_task(home, hidden).is_err());
}

#[test]
fn reject_a_copy_of_the_result_as_initial_material() {
    let dir = tempdir().unwrap();
    let home = dir.path();
    let (task, mut request) = support::sales(home, "汇总.xlsx");
    let result = home.join("成果.xlsx");
    fs::write(
        &result,
        include_bytes!("../../../fixtures/delivery/sales/汇总.xlsx"),
    )
    .unwrap();
    let task = tl_app::materials::import_material(
        home,
        &task.task_id,
        task.revision,
        &result,
        tl_app::MaterialRole::Output,
    )
    .unwrap();
    request.revision = task.revision;
    let err = build_harbor_task(home, request).unwrap_err();
    assert_eq!(err.code, "HARBOR_INPUT");
    assert!(err.message.contains("成果或答案"));
}

#[test]
fn restricted_editor_invalidates_old_preview_and_detects_changes_outside_the_editor() {
    let dir = tempdir().unwrap();
    let home = dir.path();
    let (task, mut req) = support::sales(home, "订单.xlsx");
    req.output_name = "报表.xlsx".into();
    let d = build_harbor_task(home, req.clone()).unwrap();
    let edit =
        |path: &str, content: &str| save_harbor_file(home, &task.task_id, &d.digest, path, content);
    for path in [
        "../test",
        "environment/Dockerfile",
        "environment/input/答案.xlsx",
        "task.toml",
    ] {
        assert!(edit(path, "bad").is_err());
    }
    assert!(edit("instruction.md", "客户01 为20.00元").is_err());
    let text = d
        .files
        .iter()
        .find(|f| f.spec.path == "instruction.md")
        .unwrap()
        .content
        .as_ref()
        .unwrap();
    assert!(text.contains("报表.xlsx"));
    let changed = edit("instruction.md", &format!("{text}\n按元列示。")).unwrap();
    assert_ne!(changed.digest, d.digest);
    assert!(edit("instruction.md", text).is_err());
    assert!(build_harbor_task(home, req.clone()).is_err());
    for name in [
        "environment/原始会话.jsonl",
        "environment/input/汇总.xlsx",
        "tests/答案.txt",
    ] {
        let path = changed.directory.join(name);
        fs::write(&path, "foreign").unwrap();
        assert!(export_harbor_task(
            home,
            &task.task_id,
            &changed.digest,
            home,
            DeliveryFormat::Directory
        )
        .is_err());
        fs::remove_file(path).unwrap();
    }
    fs::write(changed.directory.join("tests/verify.py"), "print(1)").unwrap();
    assert!(get_harbor_task(home, &task.task_id)
        .unwrap()
        .unwrap()
        .stale_reason
        .is_some());
    req.previous_digest = Some(changed.digest);
    let rebuilt = build_harbor_task(home, req).unwrap();
    assert_ne!(changed.directory, rebuilt.directory);
    assert_eq!(
        fs::read_to_string(changed.directory.join("tests/verify.py")).unwrap(),
        "print(1)"
    );
    tl_app::tasks::delete_task(home, &task.task_id, task.revision).unwrap();
    assert!(!rebuilt.directory.exists());
}
