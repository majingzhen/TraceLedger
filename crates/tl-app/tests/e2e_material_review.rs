use std::fs;
use tempfile::tempdir;
use tl_app::{
    material_review::{apply_review, review_materials, ReviewAction},
    materials::import_material,
    tasks::{create_task, save_task},
    MaterialRole, TaskEdit,
};

#[test]
fn one_map_across_fields_and_quoted_csv_with_emoji_and_shortened_url() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let file = home.join("星海银行.csv");
    fs::write(
        &file,
        "客户,备注\r\n星海银行,\"😀https://example.com/a?x=abc 星海银行,\"\"乙\"\"\n行二\"\r\n",
    )
    .unwrap();
    let t = create_task(home).unwrap();
    let t = import_material(home, &t.task_id, t.revision, &file, MaterialRole::Input).unwrap();
    let id = &t.task_id;
    let mut edit = TaskEdit::from(&t);
    edit.title = "😀星海银行".into();
    edit.answer_text = "🎉星海银行，汇总".into();
    let t = save_task(home, id, t.revision, edit).unwrap();
    let r = review_materials(home, id, t.revision).unwrap();
    let hits: Vec<_> = r.documents.iter().flat_map(|d| &d.suggestions).collect();
    let names: Vec<_> = hits.iter().filter(|s| s.original == "星海银行").collect();
    assert_eq!(names.len(), 5);
    assert!(names.iter().all(|s| s.replacement == "[CLIENT_1]"));
    let action = ReviewAction::Replace {
        fragment_ids: hits.iter().map(|s| s.id.clone()).collect(),
        replacement: None,
    };
    let t = apply_review(home, id, t.revision, &r.scope_id, action).unwrap();
    assert_eq!(t.title, "😀星海银行");
    let r = review_materials(home, id, t.revision).unwrap();
    assert!(r.documents.iter().all(|d| d.suggestions.is_empty()));
    let doc = r
        .documents
        .iter()
        .find(|d| d.text.starts_with("😀https"))
        .unwrap();
    assert_eq!(doc.text, "😀https://example.com/a [CLIENT_1],\"乙\"\n行二");
    let manual = |before: &str| ReviewAction::Manual {
        document_id: doc.id.clone(),
        before: before.into(),
        selected: "乙".into(),
        replacement: "甲,😀".into(),
        all: false,
    };
    assert!(apply_review(home, id, t.revision, &r.scope_id, manual("malformed")).is_err());
    let t = apply_review(
        home,
        id,
        t.revision,
        &r.scope_id,
        manual("😀https://example.com/a [CLIENT_1],\""),
    )
    .unwrap();
    let r = review_materials(home, id, t.revision).unwrap();
    assert!(r.documents.iter().any(|d| d.text.contains("甲,😀")));
    let t = apply_review(home, id, t.revision, &r.scope_id, ReviewAction::Undo).unwrap();
    let r = review_materials(home, id, t.revision).unwrap();
    assert!(r.documents.iter().any(|d| d.text == doc.text));
    assert!(r.documents.iter().all(|d| !d.text.contains("甲,😀")));
}

#[test]
fn invalid_csv_is_blocked_and_new_lexicon_invalidates_approval() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let t = create_task(home).unwrap();
    let id = &t.task_id;
    assert!(
        review_materials(home, id, t.revision)
            .unwrap()
            .missing_input
    );
    let file = home.join("表.csv");
    for invalid in [
        b"a,b\n1".as_slice(),
        b"a,b\n1,\"oops",
        b"\xff,\xfe",
        b"a,b\n\n1,2",
    ] {
        fs::write(&file, invalid).unwrap();
        let t = create_task(home).unwrap();
        let t = import_material(home, &t.task_id, t.revision, &file, MaterialRole::Input).unwrap();
        let r = review_materials(home, &t.task_id, t.revision).unwrap();
        assert!(r.attachments[0].problem.is_some());
        assert!(apply_review(
            home,
            &t.task_id,
            t.revision,
            &r.scope_id,
            ReviewAction::Confirm {
                version_ids: vec![t.versions[0].version_id.clone()],
                business_checked: true,
            }
        )
        .is_err());
    }
    let file = home.join("表.xlsx");
    fs::copy("../../fixtures/delivery/sales/订单.xlsx", &file).unwrap();
    let t = import_material(home, id, t.revision, &file, MaterialRole::Input).unwrap();
    let r = review_materials(home, id, t.revision).unwrap();
    assert!(r.attachments[0].manual);
    let confirm = || ReviewAction::Confirm {
        version_ids: vec![t.versions[0].version_id.clone()],
        business_checked: true,
    };
    let t = apply_review(home, id, t.revision, &r.scope_id, confirm()).unwrap();
    assert!(review_materials(home, id, t.revision).unwrap().confirmed);
    tl_app::save_lexicon_entries(home, vec![]).unwrap();
    assert!(!review_materials(home, id, t.revision).unwrap().confirmed);
    assert!(apply_review(home, id, t.revision, &r.scope_id, confirm()).is_err());
}

#[test]
fn new_text_before_an_applied_answer_does_not_renumber_existing_aliases() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let original = create_task(home).unwrap();
    let id = &original.task_id;
    let mut edit = TaskEdit::from(&original);
    edit.answer_text = "13812345678".into();
    let saved = save_task(home, id, original.revision, edit).unwrap();
    let r = review_materials(home, id, saved.revision).unwrap();
    let action = ReviewAction::Replace {
        fragment_ids: vec![r.documents[0].suggestions[0].id.clone()],
        replacement: None,
    };
    let saved = apply_review(home, id, saved.revision, &r.scope_id, action).unwrap();
    let mut edit = TaskEdit::from(&saved);
    edit.title = "13900001111 13812345678".into();
    let saved = save_task(home, id, saved.revision, edit).unwrap();
    let r = review_materials(home, id, saved.revision).unwrap();
    assert_eq!(r.documents[1].text, "[PHONE_1]");
    assert_eq!(r.documents[0].suggestions[0].replacement, "[PHONE_2]");
    assert_eq!(r.documents[0].suggestions[1].replacement, "[PHONE_1]");
}

#[test]
fn detects_local_source_paths_and_rejects_mismatched_or_truncated_office_files() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    let src = fs::read("../../fixtures/delivery/sales/订单.xlsx").unwrap();
    for (name, bytes) in [("损坏.xlsx", &src[..12]), ("类型错误.docx", &src[..])] {
        let path = home.join(name);
        fs::write(&path, bytes).unwrap();
        let task = create_task(home).unwrap();
        let t = import_material(home, &task.task_id, 1, &path, MaterialRole::Input).unwrap();
        let r = review_materials(home, &task.task_id, t.revision).unwrap();
        assert!(r.attachments[0].problem.is_some());
    }
    let task = create_task(home).unwrap();
    let mut edit = TaskEdit::from(&task);
    edit.approach = r"原表在 D:\资料 归档\客户甲\订单.xlsx，数据来自 file:///D:/客户/清单.csv".into();
    let task = save_task(home, &task.task_id, 1, edit).unwrap();
    let report = review_materials(home, &task.task_id, task.revision).unwrap();
    assert_eq!(report.documents[0].suggestions.len(), 2);
    assert_eq!(
        report.documents[0].suggestions[0].original,
        r"D:\资料 归档\客户甲\订单.xlsx"
    );
    assert_eq!(report.documents[0].suggestions[1].original, "file:///D:/客户/清单.csv");
}
