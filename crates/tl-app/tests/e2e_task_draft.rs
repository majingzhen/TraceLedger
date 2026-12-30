//! 只用合成文件，通过应用服务入口验证草稿和受管理版本。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;

use serde_json::json;
use tempfile::tempdir;
use tl_app::materials::{create_work_copy, import_material, import_work_copy};
use tl_app::tasks::{create_task, delete_task, get_task, list_tasks, save_task};
use tl_app::{
    load_index, save_index, MaterialRole, MaterialUse, SessionIndex, SettingsStore, Task, TaskEdit,
};

fn draft_dir(home: &Path, task: &Task) -> PathBuf {
    home.join("tasks").join(&task.task_id)
}

fn snapshot(home: &Path, task: &Task, index: usize) -> PathBuf {
    let version = &task.versions[index];
    draft_dir(home, task)
        .join("versions")
        .join(&version.version_id)
        .join(&version.file_name)
}

#[test]
fn empty_draft_and_manual_fields_survive_restart_with_an_existing_home() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let config = r#"{"theme":"dark","dsh_root":"local"}"#;
    fs::write(home.join("config.json"), config).unwrap();
    let index = SessionIndex::empty(chrono::Utc::now());
    save_index(home, &index).unwrap();
    assert!(!SettingsStore::open_at(home).recovered());
    assert!(list_tasks(home).unwrap().is_empty());

    let initial = create_task(home).unwrap();
    assert_eq!(initial.schema_version, 1);
    assert_eq!(initial.revision, 1);
    assert_eq!(initial.target, "work");
    assert!(initial.trace_links.is_empty());
    assert!(draft_dir(home, &initial).join("task.json").is_file());
    let empty = save_task(home, &initial.task_id, 1, TaskEdit::default()).unwrap();
    assert_eq!(empty.revision, 2);
    assert_eq!(empty.step, 1);
    let edit = TaskEdit {
        title: "按客户汇总订单".into(),
        instruction: "保留两位小数".into(),
        approach: "  按客户分组求和。\n核对总额 30.00 元。".into(),
        answer_text: "20.00 + 10.00".into(),
        step: 3,
        ..Default::default()
    };
    let saved = save_task(home, &empty.task_id, 2, edit.clone()).unwrap();
    assert_eq!(TaskEdit::from(&saved), edit);
    assert_eq!(saved.revision, 3);
    let reopened = SettingsStore::open_at(home);
    assert_eq!(reopened.settings().dsh_root.as_deref(), Some("local"));
    assert_eq!(load_index(home), Some(index));
    assert_eq!(
        fs::read_to_string(home.join("config.json")).unwrap(),
        config
    );
    assert_eq!(get_task(home, &saved.task_id).unwrap(), saved);
    assert_eq!(list_tasks(home).unwrap(), [saved]);
}

#[test]
fn two_editors_compete_for_one_revision_and_stale_writes_cannot_undo_the_winner() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let task = create_task(home).unwrap();
    let id = task.task_id.as_str();
    let start = Barrier::new(2);
    let save = |title: &str| {
        let mut edit = TaskEdit::from(&task);
        edit.title = title.into();
        start.wait();
        save_task(home, id, task.revision, edit)
    };
    let results = std::thread::scope(|scope| {
        let first = scope.spawn(|| save("甲"));
        let second = scope.spawn(|| save("乙"));
        [first.join().unwrap(), second.join().unwrap()]
    });
    let winner = results.iter().find_map(|r| r.as_ref().ok()).unwrap();
    let error = results.iter().find_map(|r| r.as_ref().err()).unwrap();
    assert_eq!(winner.revision, 2);
    assert_eq!(error.code, "TASK_CONFLICT");
    for error in [
        save_task(home, id, 1, TaskEdit::default()).unwrap_err(),
        delete_task(home, id, 1).unwrap_err(),
        import_material(home, id, 1, home, MaterialRole::Input).unwrap_err(),
    ] {
        assert_eq!(error.code, "TASK_CONFLICT");
    }
    assert_eq!(&get_task(home, id).unwrap(), winner);
}

#[test]
fn newer_unknown_task_formats_are_listed_read_only_and_never_overwritten() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let task = create_task(home).unwrap();
    let id = task.task_id.as_str();
    let path = draft_dir(home, &task).join("task.json");
    let mut future = serde_json::to_value(&task).unwrap();
    future["schema_version"] = json!(2);
    future["title"] = json!("新格式");
    future["uses"] = json!([{"role":"future"}]);
    let bytes = serde_json::to_vec(&future).unwrap();
    fs::write(&path, &bytes).unwrap();
    let opened = get_task(home, id).unwrap();
    assert!(opened.read_only);
    assert_eq!(opened.title, "新格式");
    assert_eq!(list_tasks(home).unwrap(), [opened]);
    for error in [
        save_task(home, id, 1, TaskEdit::default()).unwrap_err(),
        delete_task(home, id, 1).unwrap_err(),
        import_material(home, id, 1, home, MaterialRole::Input).unwrap_err(),
    ] {
        assert_eq!(error.code, "TASK_READ_ONLY");
        assert!(error.message.contains("升级"));
    }
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn repeated_imports_preserve_each_snapshot_even_when_the_source_path_is_reused() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let src = home.join("原始 订单.xlsx");
    fs::write(&src, b"abc").unwrap();
    let initial = create_task(home).unwrap();
    let id = initial.task_id.as_str();
    let first = import_material(home, id, 1, &src, MaterialRole::Input).unwrap();
    let second = import_material(home, id, 2, &src, MaterialRole::Input).unwrap();
    assert_eq!(second.versions.len(), 2);
    assert_ne!(second.versions[0].version_id, second.versions[1].version_id);
    assert_eq!(second.versions[0].sha256, second.versions[1].sha256);
    assert_eq!(first.versions[0].size, 3);
    assert_eq!(first.versions[0].source_path, src.to_string_lossy());
    assert_eq!(
        first.versions[0].sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    fs::write(&src, b"xyz").unwrap();
    let result = import_material(home, id, 3, &src, MaterialRole::Output).unwrap();
    assert_eq!(result.revision, 4);
    assert_eq!(result.uses.len(), 3);
    assert_eq!(result.uses[0].role, MaterialRole::Input);
    assert_eq!(result.uses[2].role, MaterialRole::Output);
    assert_ne!(result.versions[0].sha256, result.versions[2].sha256);
    assert_eq!(get_task(home, id).unwrap(), result);
    assert_eq!(fs::read(snapshot(home, &result, 0)).unwrap(), b"abc");
    assert_eq!(fs::read(snapshot(home, &result, 1)).unwrap(), b"abc");
    assert_eq!(fs::read(snapshot(home, &result, 2)).unwrap(), b"xyz");

    delete_task(home, id, 4).unwrap();
    assert!(list_tasks(home).unwrap().is_empty());
    assert_eq!(get_task(home, id).unwrap_err().code, "TASK_NOT_FOUND");
    assert!(!draft_dir(home, &result).exists());
    assert_eq!(fs::read(src).unwrap(), b"xyz");
}

#[test]
fn working_copies_are_isolated_and_replacing_an_output_requires_reselecting_the_answer() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let src = home.join("原始.xlsx");
    fs::write(&src, b"output").unwrap();
    let task = create_task(home).unwrap();
    let id = task.task_id.as_str();
    let output = import_material(home, id, 1, &src, MaterialRole::Output).unwrap();
    let version = &output.versions[0];
    let mut edit = TaskEdit::from(&output);
    edit.uses[0].file_name = "汇总.xlsx".into();
    edit.uses.push(MaterialUse {
        role: MaterialRole::Answer,
        ..edit.uses[0].clone()
    });
    let linked = save_task(home, id, 2, edit).unwrap();
    assert_eq!(linked.versions.len(), 1);
    assert!(!linked.answer_stale);
    let copy = create_work_copy(home, id, 3, &version.version_id).unwrap();
    assert!(copy.starts_with(draft_dir(home, &task).join("working")));
    fs::write(&copy, b"edited").unwrap();
    let another = create_work_copy(home, id, 3, &version.version_id).unwrap();
    assert_ne!(copy, another);
    assert_eq!(fs::read(another).unwrap(), b"output");
    let updated = import_work_copy(home, id, 3, &version.version_id, &copy).unwrap();
    assert_eq!(updated.versions.len(), 2);
    assert_eq!(
        updated.versions[1].parent_id.as_ref(),
        Some(&version.version_id)
    );
    assert_eq!(updated.uses.len(), 1);
    assert_eq!(updated.uses[0].version_id, updated.versions[1].version_id);
    assert_eq!(updated.uses[0].file_name, "汇总.xlsx");
    assert!(updated.answer_stale);
    fs::write(&copy, b"later").unwrap();
    assert_eq!(fs::read(&src).unwrap(), b"output");
    assert_eq!(fs::read(snapshot(home, &updated, 0)).unwrap(), b"output");
    assert_eq!(fs::read(snapshot(home, &updated, 1)).unwrap(), b"edited");

    let step = save_task(home, id, 4, TaskEdit::from(&updated)).unwrap();
    assert!(step.answer_stale);
    let mut edit = TaskEdit::from(&step);
    edit.uses.push(MaterialUse {
        role: MaterialRole::Answer,
        ..edit.uses[0].clone()
    });
    let confirmed = save_task(home, id, 5, edit.clone()).unwrap();
    assert!(!confirmed.answer_stale);
    edit.uses.remove(0);
    let unlinked = save_task(home, id, 6, edit).unwrap();
    assert!(unlinked.answer_stale);
    assert!(unlinked.uses.is_empty());
    let answer = import_material(home, id, 7, &src, MaterialRole::Answer).unwrap();
    assert!(!answer.answer_stale);
    assert_eq!(answer.uses[0].role, MaterialRole::Answer);
}

#[test]
fn invalid_inputs_and_failed_persistence_leave_existing_versions_intact() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let src = home.join("material.txt");
    fs::write(&src, b"source").unwrap();
    let task = create_task(home).unwrap();
    let id = task.task_id.as_str();
    assert!(get_task(home, "..").is_err());
    assert!(delete_task(home, "../cache", 1).is_err());
    for invalid in [
        home,
        Path::new("relative.txt"),
        Path::new("https://example.com/file"),
    ] {
        assert!(import_material(home, id, 1, invalid, MaterialRole::Input).is_err());
    }
    let saved = import_material(home, id, 1, &src, MaterialRole::Input).unwrap();
    let mut bad = TaskEdit::from(&saved);
    bad.uses[0].version_id = "fake".into();
    assert!(save_task(home, id, 2, bad).is_err());
    let mut bad = TaskEdit::from(&saved);
    bad.uses[0].file_name = "../leak".into();
    assert!(save_task(home, id, 2, bad).is_err());
    let mut bad = TaskEdit::from(&saved);
    bad.step = 6;
    assert!(save_task(home, id, 2, bad).is_err());
    let mut forged = serde_json::to_value(TaskEdit::from(&saved)).unwrap();
    forged["review"] = json!({"approved":true});
    assert!(serde_json::from_value::<TaskEdit>(forged).is_err());

    // 阻止原子写临时文件的创建，模拟文件复制成功、草稿提交失败。
    let dir = draft_dir(home, &saved);
    fs::create_dir(dir.join(".task.json.tmp")).unwrap();
    assert!(import_material(home, id, 2, &src, MaterialRole::Output).is_err());
    assert_eq!(fs::read_dir(dir.join("versions")).unwrap().count(), 1);
    assert_eq!(get_task(home, id).unwrap(), saved);
    assert_eq!(fs::read(snapshot(home, &saved, 0)).unwrap(), b"source");
    fs::write(snapshot(home, &saved, 0), b"broken").unwrap();
    assert!(create_work_copy(home, id, 2, &saved.versions[0].version_id).is_err());
}

#[test]
fn a_leftover_temporary_name_cannot_overwrite_a_source_file() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let src = home.join("订单.csv");
    fs::write(&src, b"source").unwrap();
    let task = create_task(home).unwrap();
    fs::hard_link(&src, draft_dir(home, &task).join(".task.json.tmp")).unwrap();
    save_task(home, &task.task_id, task.revision, TaskEdit::default()).unwrap();
    assert_eq!(fs::read(&src).unwrap(), b"source");
}

#[test]
fn independently_corrected_answers_never_replace_the_actual_output() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let output = home.join("输出.xlsx");
    let answer = home.join("答案.xlsx");
    fs::write(&output, b"original").unwrap();
    fs::write(&answer, b"corrected").unwrap();
    let task = create_task(home).unwrap();
    let id = &task.task_id;
    import_material(home, id, 1, &output, MaterialRole::Output).unwrap();
    let task = import_material(home, id, 2, &answer, MaterialRole::Answer).unwrap();
    fs::write(&answer, b"reviewed").unwrap();
    let updated = import_work_copy(home, id, 3, &task.versions[1].version_id, &answer).unwrap();
    assert_eq!(updated.uses[0], task.uses[0]);
    assert_eq!(updated.uses[1].version_id, updated.versions[2].version_id);
    assert_eq!(fs::read(snapshot(home, &updated, 0)).unwrap(), b"original");
    assert_eq!(fs::read(snapshot(home, &updated, 1)).unwrap(), b"corrected");
    assert_eq!(fs::read(snapshot(home, &updated, 2)).unwrap(), b"reviewed");
    assert!(!updated.answer_stale);
}

#[test]
fn deletion_preserves_extra_files_and_only_registered_working_copies_can_be_reimported() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let src = home.join("原件.csv");
    fs::write(&src, b"source").unwrap();
    let task = create_task(home).unwrap();
    let id = &task.task_id;
    let saved = import_material(home, id, 1, &src, MaterialRole::Input).unwrap();
    let version_id = &saved.versions[0].version_id;
    let copy = create_work_copy(home, id, 2, version_id).unwrap();
    let dir = draft_dir(home, &saved);
    for extra in [
        dir.join("笔记.txt"),
        dir.join("working/另存.csv"),
        copy.with_file_name("另存.csv"),
        snapshot(home, &saved, 0).with_file_name("另存.csv"),
    ] {
        fs::write(&extra, b"independent").unwrap();
        let error = delete_task(home, id, 2).unwrap_err();
        assert_eq!(error.code, "TASK_EXTRA_FILES");
        assert!(error.message.contains("移走"));
        assert_eq!(fs::read(&extra).unwrap(), b"independent");
        assert_eq!(get_task(home, id).unwrap(), saved);
        fs::remove_file(extra).unwrap();
    }
    for internal in [
        dir.join("task.json"),
        snapshot(home, &saved, 0),
        copy.clone(),
    ] {
        assert!(import_material(home, id, 2, &internal, MaterialRole::Input).is_err());
    }
    assert!(import_work_copy(home, id, 2, version_id, &snapshot(home, &saved, 0)).is_err());
    let other = create_task(home).unwrap();
    assert!(import_material(home, &other.task_id, 1, &copy, MaterialRole::Input).is_err());
    fs::write(&copy, b"corrected").unwrap();
    let adopted = import_work_copy(home, id, 2, version_id, &copy).unwrap();
    assert_eq!(fs::read(snapshot(home, &adopted, 1)).unwrap(), b"corrected");
    delete_task(home, id, 3).unwrap();
    assert!(!dir.exists());
    assert_eq!(fs::read(src).unwrap(), b"source");
}

#[test]
fn removing_an_answer_and_selecting_another_in_one_save_counts_as_confirmation() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let src = home.join("answer.csv");
    fs::write(&src, b"value").unwrap();
    let task = create_task(home).unwrap();
    let id = &task.task_id;
    for revision in 1..=3 {
        import_material(home, id, revision, &src, MaterialRole::Output).unwrap();
    }
    let mut edit = TaskEdit::from(&get_task(home, id).unwrap());
    for index in [0, 1] {
        edit.uses.push(MaterialUse {
            role: MaterialRole::Answer,
            ..edit.uses[index].clone()
        });
    }
    save_task(home, id, 4, edit.clone()).unwrap();
    edit.uses.remove(0);
    let stale = save_task(home, id, 5, edit).unwrap();
    assert!(stale.answer_stale);
    let mut edit = TaskEdit::from(&stale);
    edit.uses.last_mut().unwrap().file_name = "改名.csv".into();
    assert!(save_task(home, id, 6, edit.clone()).unwrap().answer_stale);
    edit.uses.remove(0);
    edit.uses.push(MaterialUse {
        role: MaterialRole::Answer,
        ..edit.uses[0].clone()
    });
    let confirmed = save_task(home, id, 7, edit).unwrap();
    assert!(!confirmed.answer_stale);
    let mut edit = TaskEdit::from(&confirmed);
    edit.uses.clear();
    edit.answer_text = "已核对".into();
    assert!(!save_task(home, id, 8, edit).unwrap().answer_stale);
}

#[cfg(windows)]
fn link_dir(source: &Path, link: &Path) {
    // Windows 目录联接无需开发者模式或管理员权限。
    let result = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:TL_TEST_DIR_LINK -Target $env:TL_TEST_DIR_SOURCE -ErrorAction Stop"])
        .env("TL_TEST_DIR_LINK", link)
        .env("TL_TEST_DIR_SOURCE", source)
        .output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[cfg(unix)]
fn link_dir(source: &Path, link: &Path) {
    std::os::unix::fs::symlink(source, link).unwrap();
}

#[test]
fn linked_ancestors_cannot_redirect_source_reads_or_managed_writes() {
    let temp = tempdir().unwrap();
    let home = temp.path();
    let external = home.join("external");
    fs::create_dir(&external).unwrap();
    let source = external.join("source.csv");
    fs::write(&source, b"untouched").unwrap();
    let task = create_task(home).unwrap();
    let id = &task.task_id;
    let dir = draft_dir(home, &task);
    let link = dir.join("working");
    link_dir(&external, &link);
    let saved = import_material(home, id, 1, &source, MaterialRole::Input).unwrap();
    assert!(create_work_copy(home, id, 2, &saved.versions[0].version_id).is_err());
    assert!(import_work_copy(
        home,
        id,
        2,
        &saved.versions[0].version_id,
        &link.join("source.csv")
    )
    .is_err());
    assert!(delete_task(home, id, 2).is_err());
    let other = create_task(home).unwrap();
    let linked_versions = draft_dir(home, &other).join("versions");
    fs::rename(&link, &linked_versions).unwrap();
    assert!(import_material(home, &other.task_id, 1, &source, MaterialRole::Input).is_err());
    let alias = home.join("linked");
    fs::rename(&linked_versions, &alias).unwrap();
    assert!(import_material(home, id, 2, &alias.join("source.csv"), MaterialRole::Input).is_err());
    let other_home = home.join("other");
    fs::create_dir(&other_home).unwrap();
    fs::rename(&alias, other_home.join("tasks")).unwrap();
    assert!(create_task(&other_home).is_err());
    assert_eq!(fs::read_dir(&external).unwrap().count(), 1);
    assert_eq!(fs::read(&source).unwrap(), b"untouched");
}

#[test]
fn unsupported_files_never_become_launchable_work_copies() {
    let tmp = tempdir().unwrap();
    let home = tmp.path();
    for name in ["demo.exe", "demo.cmd", ".env.txt"] {
        let src = home.join(name);
        fs::write(&src, b"fake").unwrap();
        let task = create_task(home).unwrap();
        let saved = import_material(home, &task.task_id, 1, &src, MaterialRole::Input).unwrap();
        assert!(create_work_copy(home, &task.task_id, 2, &saved.versions[0].version_id).is_err());
    }
}
