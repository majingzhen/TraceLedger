use std::{fs, path::Path, process::Command};
use tl_app::workspace_snapshot::{self as snapshot, ChangeKind};

fn git(work: &Path, args: &[&str]) {
    let result = Command::new("git")
        .current_dir(work)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&result.stderr)
    );
}
fn compare(work: &Path, applied: &Path, paths: &[&str]) {
    for path in paths {
        assert_eq!(
            fs::read(work.join(path)).unwrap(),
            fs::read(applied.join(path)).unwrap(),
            "{path}"
        );
    }
}

#[test]
fn real_worktree_baseline_staged_committed_untracked_binary_and_full_patch() {
    let root = tempfile::tempdir().unwrap();
    let work = root.path().join("work");
    let base = root.path().join("before");
    fs::create_dir(&work).unwrap();
    git(&work, &["init", "-q"]);
    fs::write(work.join("账单.csv"), b"committed\r\n").unwrap();
    fs::write(work.join("delete.md"), b"gone\n").unwrap();
    fs::write(work.join("other.txt"), b"same").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "base"]);
    fs::write(work.join("账单.csv"), b"local edit\r\n").unwrap();
    fs::write(work.join("untracked.txt"), b"before\r\n").unwrap();
    fs::write(work.join(".env"), b"excluded").unwrap();
    let index = fs::read(work.join(".git/index")).unwrap();
    let start = snapshot::freeze(&work, &base).unwrap();
    assert!(start
        .git_status
        .as_ref()
        .is_some_and(|s| s.contains("untracked.txt")));
    assert!(start.excluded.contains(&".env".into()));
    assert!(!base.join(".env").exists());
    assert_eq!(index, fs::read(work.join(".git/index")).unwrap());
    fs::remove_file(work.join("delete.md")).unwrap();
    fs::write(work.join("账单.csv"), b"intermediate\r\n").unwrap();
    git(&work, &["add", "-u"]);
    git(&work, &["commit", "-qm", "during"]);
    fs::write(work.join("账单.csv"), b"after commit\r\n").unwrap();
    fs::write(work.join("untracked.txt"), b"staged\r\n").unwrap();
    git(&work, &["add", "untracked.txt"]);
    fs::write(work.join("新增 税额.bin"), [0, 1, 0, 255, 11, 0]).unwrap();
    fs::write(
        work.join("big.txt"),
        "a populated patch line\n".repeat(50000),
    )
    .unwrap();
    let index = fs::read(work.join(".git/index")).unwrap();
    let diff = snapshot::compare(&work, &base, &start).unwrap();
    assert_eq!(index, fs::read(work.join(".git/index")).unwrap());
    assert!(diff.git);
    assert_eq!(diff.changes.len(), 5);
    assert!(diff
        .changes
        .iter()
        .any(|e| e.path == "delete.md" && e.kind == ChangeKind::Deleted));
    assert!(diff.warnings.iter().any(|w| w.contains("归属")));
    let patch = diff.patch.unwrap();
    assert!(patch.len() > tl_app::DIFF_PATCH_MAX_BYTES);
    assert!(
        patch.contains("local edit")
            && !patch.contains("intermediate")
            && !patch.contains("excluded")
    );
    assert!(patch.contains("GIT binary patch"));
    let patch_file = root.path().join("delivery.patch");
    fs::write(&patch_file, patch).unwrap();
    git(&base, &["apply", "--binary", patch_file.to_str().unwrap()]);
    assert!(!base.join("delete.md").exists());
    compare(
        &work,
        &base,
        &[
            "big.txt",
            "untracked.txt",
            "账单.csv",
            "新增 税额.bin",
            "other.txt",
        ],
    );
}

#[test]
fn ordinary_folder_without_git_and_changed_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let base = dir.path().join("before");
    fs::create_dir(&work).unwrap();
    fs::write(work.join("input.csv"), b"base").unwrap();
    let start = snapshot::freeze(&work, &base).unwrap();
    assert!(start.git_status.is_none());
    fs::write(work.join("output.csv"), b"answer").unwrap();
    let diff = snapshot::compare_without_git(&work, &base, &start).unwrap();
    assert!(!diff.git && diff.patch.is_none());
    assert_eq!(diff.changes[0].kind, ChangeKind::Added);
    fs::write(base.join("input.csv"), b"other").unwrap();
    assert!(snapshot::compare(&work, &base, &start).is_err());
}
