//! 从实际任务服务到落盘清单，不依赖历史、模型、网络或外部办公程序。
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tl_app::{
    delivery::{DeliveryFormat, DeliveryManager, DeliveryPreview, DeliveryResult, DeliveryStatus},
    material_review::{apply_review, review_materials, ReviewAction},
    materials::import_material,
    tasks::{create_task, save_task},
    MaterialRole, MaterialUse, Task, TaskEdit,
};
use tl_pack::delivery::{verify_directory, verify_zip, FileSpec};

fn fixture(name: &str) -> PathBuf {
    fs::canonicalize(Path::new("../../fixtures/delivery/sales").join(name)).unwrap()
}

fn approve(home: &Path, task: &Task) -> Task {
    let report = review_materials(home, &task.task_id, task.revision).unwrap();
    let version_ids = report
        .attachments
        .iter()
        .filter(|a| a.manual)
        .map(|a| a.version_id.clone())
        .collect();
    apply_review(
        home,
        &task.task_id,
        task.revision,
        &report.scope_id,
        ReviewAction::Confirm {
            version_ids,
            business_checked: true,
        },
    )
    .unwrap()
}

fn office_task(home: &Path) -> Task {
    let initial = create_task(home).unwrap();
    let id = &initial.task_id;
    let input = import_material(home, id, 1, &fixture("订单.xlsx"), MaterialRole::Input).unwrap();
    let task = import_material(
        home,
        id,
        input.revision,
        &fixture("汇总.xlsx"),
        MaterialRole::Output,
    )
    .unwrap();
    let mut edit = TaskEdit::from(&task);
    edit.title = "销售汇总".into();
    edit.approach = "按客户分组求和，核对总额为 30.00 元。".into();
    edit.answer_text = "客户01 为 20.00 元，客户02 为 10.00 元，合计 30.00 元。".into();
    edit.uses.push(MaterialUse {
        role: MaterialRole::Answer,
        ..edit.uses[1].clone()
    });
    let saved = save_task(home, id, task.revision, edit).unwrap();
    approve(home, &saved)
}

fn preview(manager: &DeliveryManager, task: &Task, format: DeliveryFormat) -> DeliveryPreview {
    manager
        .preview_delivery(&task.task_id, task.revision, "sales-summary", format)
        .unwrap()
}

fn finish(manager: &DeliveryManager, job_id: &str) -> DeliveryResult {
    let start = Instant::now();
    loop {
        let result = manager.get_delivery_result(job_id).unwrap();
        if result.status != DeliveryStatus::Running {
            return result;
        }
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(15));
    }
}

fn deliver(manager: &DeliveryManager, plan: &DeliveryPreview, out: &Path) -> DeliveryResult {
    manager.start_delivery(&plan.job_id, out).unwrap();
    finish(manager, &plan.job_id)
}

#[test]
fn real_workbooks_zip_and_directory_match_the_four_reviewed_entries_and_history() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let task = office_task(home);
    let manager = DeliveryManager::new(home);
    let out = home.join("交付 目录");
    fs::create_dir(&out).unwrap();
    let plan = preview(&manager, &task, DeliveryFormat::Directory);
    let result = deliver(&manager, &plan, &out);
    assert_eq!(result.status, DeliveryStatus::Succeeded, "{result:?}");
    let dir = out.join("sales-summary");
    let specs: Vec<FileSpec> = plan.entries.iter().map(|e| e.spec.clone()).collect();
    assert_eq!(
        specs.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(),
        [
            "input/订单.xlsx",
            "output/汇总.xlsx",
            "approach.md",
            "answer.md"
        ]
    );
    verify_directory(&dir, &specs, &|| false).unwrap();
    for (path, name) in [
        ("input/订单.xlsx", "订单.xlsx"),
        ("output/汇总.xlsx", "汇总.xlsx"),
    ] {
        assert_eq!(
            fs::read(dir.join(path)).unwrap(),
            fs::read(fixture(name)).unwrap()
        );
    }
    let answer = fs::read_to_string(dir.join("answer.md")).unwrap();
    assert!(answer.contains("output/汇总.xlsx") && answer.contains("30.00"));
    assert_eq!(manager.start_delivery(&plan.job_id, &out).unwrap(), result);
    let restarted = DeliveryManager::new(home);
    let record = fs::read_to_string(
        home.join("deliveries")
            .join(format!("{}.json", plan.job_id)),
    )
    .unwrap();
    let history: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(history["preview"]["entries"][0]["sha256"], specs[0].sha256);
    assert_eq!(
        history["preview"]["entries"][1]["version_id"],
        task.versions[1].version_id
    );
    assert!(!record.contains(&task.approach) && !record.contains("source_path"));
    assert_eq!(restarted.get_delivery_result(&plan.job_id).unwrap(), result);
    assert_eq!(
        restarted.start_delivery(&plan.job_id, &out).unwrap(),
        result
    );
    let zip = preview(&manager, &task, DeliveryFormat::Zip);
    let result = deliver(&manager, &zip, &out);
    assert_eq!(result.status, DeliveryStatus::Succeeded, "{result:?}");
    let archive = out.join("sales-summary.zip");
    verify_zip(&archive, "sales-summary", &specs, &|| false).unwrap();
    let mut mismatched = fs::read(&archive).unwrap();
    mismatched[30] = b'x'; // 仅改变第一个本地文件头的包名，保留中央目录。
    let corrupt = out.join("inconsistent.zip");
    fs::write(&corrupt, mismatched).unwrap();
    assert!(verify_zip(&corrupt, "sales-summary", &specs, &|| false).is_err());
    fs::write(dir.join("extra.txt"), b"extra").unwrap();
    assert!(verify_directory(&dir, &specs, &|| false).is_err());
    fs::remove_file(dir.join("extra.txt")).unwrap();
    fs::write(dir.join("approach.md"), b"short").unwrap();
    assert!(verify_directory(&dir, &specs, &|| false).is_err());
    fs::OpenOptions::new()
        .write(true)
        .open(archive)
        .unwrap()
        .set_len(100)
        .unwrap();
    assert!(verify_zip(
        &out.join("sales-summary.zip"),
        "sales-summary",
        &specs,
        &|| false
    )
    .is_err());
}

#[test]
fn stale_preview_tamper_or_changed_policy_cannot_publish() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let manager = DeliveryManager::new(home);
    let out = home.join("out");
    fs::create_dir(&out).unwrap();
    let task = office_task(home);
    let plan = preview(&manager, &task, DeliveryFormat::Zip);
    let updated = save_task(home, &task.task_id, task.revision, TaskEdit::from(&task)).unwrap();
    assert_eq!(
        deliver(&manager, &plan, &out).status,
        DeliveryStatus::Failed
    );
    let plan = preview(&manager, &updated, DeliveryFormat::Zip);
    tl_app::save_lexicon_entries(home, vec![]).unwrap();
    assert_eq!(
        deliver(&manager, &plan, &out).status,
        DeliveryStatus::Failed
    );
    let updated = approve(home, &updated);
    let plan = preview(&manager, &updated, DeliveryFormat::Zip);
    let version = &task.versions[0];
    let snapshot = home
        .join("tasks")
        .join(&task.task_id)
        .join("versions")
        .join(&version.version_id)
        .join(&version.file_name);
    fs::write(snapshot, "changed after preview").unwrap();
    assert_eq!(
        deliver(&manager, &plan, &out).status,
        DeliveryStatus::Failed
    );
    assert_eq!(fs::read_dir(out).unwrap().count(), 0);
}

#[test]
fn requires_complete_fields_rejects_unsafe_or_duplicate_names_and_residual_plaintext() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let manager = DeliveryManager::new(home);
    let empty = approve(home, &create_task(home).unwrap());
    assert!(manager
        .preview_delivery(&empty.task_id, empty.revision, "empty", DeliveryFormat::Zip)
        .is_err());
    let task = office_task(home);
    for name in [
        "../out",
        "a/b",
        "NUL.xlsx",
        "aux",
        "lpt1",
        "com1 .txt",
        "name.",
        "a:b",
        "a*",
        "星海银行",
        "13812345678",
    ] {
        assert!(
            manager
                .preview_delivery(&task.task_id, task.revision, name, DeliveryFormat::Zip)
                .is_err(),
            "{name}"
        );
    }
    let duplicate = import_material(
        home,
        &task.task_id,
        task.revision,
        &fixture("订单.xlsx"),
        MaterialRole::Input,
    )
    .unwrap();
    let mut edit = TaskEdit::from(&duplicate);
    edit.uses.last_mut().unwrap().file_name = "订单.XLSX".into();
    let duplicate = approve(
        home,
        &save_task(home, &task.task_id, duplicate.revision, edit).unwrap(),
    );
    assert!(manager
        .preview_delivery(
            &task.task_id,
            duplicate.revision,
            "out",
            DeliveryFormat::Directory
        )
        .is_err());
    let mut edit = TaskEdit::from(&duplicate);
    edit.uses.pop();
    edit.approach = "星海银行".into();
    let pending = save_task(home, &task.task_id, duplicate.revision, edit).unwrap();
    assert!(manager
        .preview_delivery(&task.task_id, pending.revision, "out", DeliveryFormat::Zip)
        .is_err());
}

#[test]
fn cancel_or_io_failure_leaves_no_staging_and_new_preview_can_retry() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let task = office_task(home);
    let manager = DeliveryManager::new(home);
    let out = home.join("out");
    fs::create_dir(&out).unwrap();
    let plan = preview(&manager, &task, DeliveryFormat::Zip);
    manager.start_delivery(&plan.job_id, &out).unwrap();
    assert!(manager.cancel_delivery(&plan.job_id));
    assert_eq!(
        finish(&manager, &plan.job_id).status,
        DeliveryStatus::Cancelled
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    let invalid = home.join("file");
    fs::write(&invalid, "existing").unwrap();
    let failed = preview(&manager, &task, DeliveryFormat::Zip);
    assert_eq!(
        deliver(&manager, &failed, &invalid).status,
        DeliveryStatus::Failed
    );
    assert_eq!(fs::read_to_string(invalid).unwrap(), "existing");
    let retry = preview(&manager, &task, DeliveryFormat::Zip);
    assert_eq!(
        deliver(&manager, &retry, &out).status,
        DeliveryStatus::Succeeded
    );
    let occupied = preview(&manager, &task, DeliveryFormat::Zip);
    assert_eq!(
        deliver(&manager, &occupied, &out).status,
        DeliveryStatus::Failed
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
}

#[test]
fn csv_roundtrip_uses_reviewed_bytes_and_preserves_quotes_bom_and_multiline_values() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let task = create_task(home).unwrap();
    let id = &task.task_id;
    let csv = home.join("备注.csv");
    let original = "\u{feff}名称,说明\r\n星海银行,\"星海银行,\"\"甲\"\"\n😀行二\"\r\n";
    fs::write(&csv, original).unwrap();
    let task = import_material(home, id, task.revision, &csv, MaterialRole::Input).unwrap();
    let task = import_material(
        home,
        id,
        task.revision,
        &fixture("summary.csv"),
        MaterialRole::Output,
    )
    .unwrap();
    let mut edit = TaskEdit::from(&task);
    edit.approach = "按客户名汇总".into();
    edit.instruction = "检查星海银行金额".into();
    edit.answer_text = "星海银行的数据已核实".into();
    let task = save_task(home, id, task.revision, edit).unwrap();
    let r = review_materials(home, id, task.revision).unwrap();
    let fragment_ids = r
        .documents
        .iter()
        .flat_map(|d| d.suggestions.iter().map(|s| s.id.clone()))
        .collect();
    let task = apply_review(
        home,
        id,
        task.revision,
        &r.scope_id,
        ReviewAction::Replace {
            fragment_ids,
            replacement: None,
        },
    )
    .unwrap();
    let task = approve(home, &task);
    let manager = DeliveryManager::new(home);
    let plan = preview(&manager, &task, DeliveryFormat::Directory);
    assert_eq!(
        plan.entries[0].text.as_deref(),
        Some(original.replace("星海银行", "[CLIENT_1]").as_str())
    );
    let result = deliver(&manager, &plan, home);
    assert_eq!(result.status, DeliveryStatus::Succeeded, "{result:?}");
    let folder = result.path.unwrap();
    let bytes = fs::read(folder.join("input/备注.csv")).unwrap();
    assert!(bytes.starts_with(b"\xef\xbb\xbf"));
    let mut reader = csv::Reader::from_reader(bytes.as_slice());
    let row = reader.records().next().unwrap().unwrap();
    assert_eq!(&row[0], "[CLIENT_1]");
    assert_eq!(&row[1], "[CLIENT_1],\"甲\"\n😀行二");
    for path in ["instruction.md", "answer.md"] {
        let text = fs::read_to_string(folder.join(path)).unwrap();
        assert!(text.contains("[CLIENT_1]") && !text.contains("星海银行"));
    }
    assert_eq!(fs::read_to_string(csv).unwrap(), original);
}

#[test]
fn linked_answer_follows_renames_and_changing_selection_invalidates_acknowledgement() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let manager = DeliveryManager::new(home);
    let original = office_task(home);
    let id = &original.task_id;
    let mut step = TaskEdit::from(&original);
    step.step = 5;
    let task = save_task(home, id, original.revision, step).unwrap();
    assert!(review_materials(home, id, task.revision).unwrap().confirmed);
    let mut edit = TaskEdit::from(&task);
    edit.uses.pop();
    let edited = save_task(home, id, task.revision, edit).unwrap();
    let restored = save_task(home, id, edited.revision, TaskEdit::from(&task)).unwrap();
    assert!(
        !review_materials(home, id, restored.revision)
            .unwrap()
            .confirmed
    );
    let mut edit = TaskEdit::from(&restored);
    edit.uses[1].file_name = "总表.xlsx".into();
    edit.answer_text.clear();
    let renamed = approve(home, &save_task(home, id, restored.revision, edit).unwrap());
    let plan = preview(&manager, &renamed, DeliveryFormat::Directory);
    assert_eq!(plan.entries[3].text.as_deref(), Some("output/总表.xlsx"));
    let task = import_material(
        home,
        id,
        renamed.revision,
        &fixture("订单.xlsx"),
        MaterialRole::Answer,
    )
    .unwrap();
    let mut edit = TaskEdit::from(&task);
    edit.uses.remove(2);
    edit.uses[2].file_name = "已修正.xlsx".into();
    let corrected = approve(home, &save_task(home, id, task.revision, edit).unwrap());
    let plan = preview(&manager, &corrected, DeliveryFormat::Directory);
    assert_eq!(plan.entries[4].text.as_deref(), Some("answer/已修正.xlsx"));
    let result = deliver(&manager, &plan, home);
    assert_eq!(
        fs::read(result.path.unwrap().join("answer/已修正.xlsx")).unwrap(),
        fs::read(fixture("订单.xlsx")).unwrap()
    );
}

#[test]
fn starting_delivery_pins_versions_until_concurrent_delete_can_safely_run() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let manager = DeliveryManager::new(home);
    let task = office_task(home);
    let plan = preview(&manager, &task, DeliveryFormat::Zip);
    manager.start_delivery(&plan.job_id, home).unwrap();
    tl_app::tasks::delete_task(home, &task.task_id, task.revision).unwrap();
    let result = finish(&manager, &plan.job_id);
    assert_eq!(result.status, DeliveryStatus::Succeeded, "{result:?}");
    assert!(result.path.unwrap().is_file());
}

#[test]
fn history_write_failure_after_staging_leaves_no_delivery_and_protects_managed_paths() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let task = office_task(home);
    let manager = DeliveryManager::new(home);
    let out = home.join("out");
    fs::create_dir(&out).unwrap();
    fs::write(home.join("deliveries"), b"occupied").unwrap();
    let plan = preview(&manager, &task, DeliveryFormat::Zip);
    let failure = deliver(&manager, &plan, &out);
    assert_eq!(failure.status, DeliveryStatus::Failed);
    assert_eq!(failure.done, 4);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    fs::remove_file(home.join("deliveries")).unwrap();
    let plan = preview(&manager, &task, DeliveryFormat::Directory);
    let path = home.join("tasks").join(&task.task_id);
    assert_eq!(
        deliver(&manager, &plan, &path).status,
        DeliveryStatus::Failed
    );
    assert!(!path.join(&plan.package_name).exists());
}

#[test]
fn manual_approval_must_include_the_checked_version_hashes() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let task = office_task(home);
    let manager = DeliveryManager::new(home);
    let path = home.join("tasks").join(&task.task_id).join("task.json");
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["review"]["approval"]["manual_versions"] = serde_json::json!([]);
    fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(manager
        .preview_delivery(
            &task.task_id,
            task.revision,
            "sales-summary",
            DeliveryFormat::Zip
        )
        .is_err());
}
