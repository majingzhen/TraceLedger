//! 工作副本按实际字节比较。Git 只在临时仓库写索引，原工作树只读状态。
use crate::{material_review::digest, tasks::check_local_path, ApiError};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    process::{Command, Stdio},
};
use tl_pack::delivery::{safe_name, FileSpec};
use tl_redact::files::is_secret_file;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub files: BTreeMap<String, FileSpec>,
    pub excluded: Vec<String>,
    pub git_status: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureDiff {
    pub git: bool,
    pub changes: Vec<Change>,
    pub patch: Option<String>,
    pub warnings: Vec<String>,
}

fn changed() -> ApiError {
    ApiError::new(
        "CAPTURE_BASELINE_CHANGED",
        "输入基线缺失或工作副本在核对期间发生变化，请核对并重新采集",
    )
}

fn io_error(_: io::Error) -> ApiError {
    ApiError::new(
        "CAPTURE_IO",
        "无法读取完整的采集目录，请核对文件、权限和磁盘空间",
    )
}

pub(crate) fn excluded(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !safe_name(name)
        || is_secret_file(Path::new(name))
        || lower.ends_with(".jsonl")
        || matches!(
            lower.as_str(),
            ".git"
                | ".codex"
                | ".claude"
                | ".workbuddy"
                | ".agents"
                | "agents.md"
                | "agents.override.md"
                | "node_modules"
                | ".venv"
        )
}

fn inventory(root: &Path, copy_to: Option<&Path>) -> Result<Snapshot, ApiError> {
    check_local_path(root)?;
    let mut result = Snapshot::default();
    let mut pending = vec![root.to_owned()];
    while let Some(parent) = pending.pop() {
        for entry in fs::read_dir(parent).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let path = entry.path();
            let name = entry.file_name().into_string().map_err(|_| changed())?;
            let rel = path
                .strip_prefix(root)
                .map_err(|_| changed())?
                .to_string_lossy()
                .replace('\\', "/");
            if excluded(&name) || check_local_path(&path).is_err() {
                result.excluded.push(rel);
                continue;
            }
            let kind = entry.file_type().map_err(io_error)?;
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if !kind.is_file() {
                result.excluded.push(rel);
                continue;
            }
            let meta = fs::metadata(&path).map_err(io_error)?;
            let bytes = fs::read(&path).map_err(io_error)?;
            if bytes.len() as u64 != meta.len()
                || meta.modified().ok() != fs::metadata(&path).map_err(io_error)?.modified().ok()
            {
                return Err(changed());
            }
            if let Some(dst) = copy_to {
                let file = dst.join(&rel);
                fs::create_dir_all(file.parent().ok_or_else(changed)?).map_err(io_error)?;
                fs::write(file, &bytes).map_err(io_error)?;
            }
            result.files.insert(
                rel.clone(),
                FileSpec {
                    path: rel,
                    size: meta.len(),
                    sha256: digest(&bytes),
                },
            );
        }
    }
    result.excluded.sort();
    Ok(result)
}

fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .stdin(Stdio::null())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .args([
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.quotepath=false",
            "-c",
            "core.fsmonitor=false",
        ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn git_status(root: &Path) -> Option<String> {
    if !root.join(".git").exists() {
        return None;
    }
    let result = git(root)
        .args([
            "status",
            "--porcelain=v1",
            "--branch",
            "--untracked-files=all",
        ])
        .output()
        .ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
}

pub(crate) fn inspect_source(work: &Path) -> Result<Snapshot, ApiError> {
    let mut snapshot = inventory(work, None)?;
    snapshot.git_status = git_status(work);
    Ok(snapshot)
}

pub fn freeze(work: &Path, base: &Path) -> Result<Snapshot, ApiError> {
    check_local_path(base)?;
    if base.starts_with(work) {
        return Err(changed());
    }
    fs::create_dir(base).map_err(io_error)?;
    let mut before = inventory(work, Some(base))?;
    before.git_status = git_status(work);
    if inventory(work, None)?.files != before.files {
        return Err(changed());
    }
    Ok(before)
}

pub(crate) fn verify_base(base: &Path, before: &Snapshot) -> Result<(), ApiError> {
    let current = inventory(base, None).map_err(|_| changed())?;
    if current.files != before.files || !current.excluded.is_empty() {
        return Err(changed());
    }
    Ok(())
}

fn changes(before: &Snapshot, after: &Snapshot) -> Vec<Change> {
    let paths: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let old = before.files.get(path);
            let new = after.files.get(path);
            if old == new {
                return None;
            }
            let kind = match (old, new) {
                (None, _) => ChangeKind::Added,
                (_, None) => ChangeKind::Deleted,
                _ => ChangeKind::Modified,
            };
            Some(Change {
                path: path.clone(),
                kind,
                size: new.map_or(0, |f| f.size),
                sha256: new.map(|f| f.sha256.clone()),
            })
        })
        .collect()
}

// 使用两个独立目录与同一个临时 Git 对象库。对 CRLF 和二进制逐字节保真，
// 两次读取都强制重建临时索引，避免同大小、同时间戳的覆盖写被当作未改。
fn patch(base: &Path, final_dir: &Path, before: &Snapshot, after: &Snapshot) -> Option<String> {
    let repo = tempfile::tempdir().ok()?;
    let dir = repo.path();
    let run = |root: &Path, args: &[&str]| {
        let result = git(dir)
            .env("GIT_DIR", dir.join(".git"))
            .env("GIT_WORK_TREE", root)
            .args(args)
            .output()
            .ok()?;
        result.status.success().then_some(result.stdout)
    };
    run(dir, &["init", "-q"])?;
    let render = |binary: bool| {
        let attrs = if binary {
            "* -text -diff -filter -ident -working-tree-encoding\n"
        } else {
            "* -text !diff -filter -ident -working-tree-encoding\n"
        };
        fs::write(dir.join(".git/info/attributes"), attrs).ok()?;
        let tree = |root: &Path| {
            run(root, &["read-tree", "--empty"])?;
            run(root, &["add", "-f", "-A", "--", ":/"])?;
            String::from_utf8(run(root, &["write-tree"])?).ok()
        };
        let first = tree(base)?;
        let second = tree(final_dir)?;
        run(
            dir,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--binary",
                "--full-index",
                first.trim(),
                second.trim(),
                "--",
            ],
        )
    };
    let bytes = render(false)?;
    let text = String::from_utf8(bytes)
        .or_else(|_| String::from_utf8(render(true).unwrap_or_default()))
        .ok()?;
    if text.is_empty() {
        return None;
    }
    // 在独立副本实际重放后比较全部文件，也覆盖应删除的路径。
    let replay = tempfile::tempdir().ok()?;
    if inventory(base, Some(replay.path())).ok()?.files != before.files {
        return None;
    }
    let diff = dir.join("changes.patch");
    fs::write(&diff, &text).ok()?;
    let result = git(replay.path())
        .args(["apply", "--binary", "--whitespace=nowarn"])
        .arg(diff)
        .output()
        .ok()?;
    if !result.status.success() || inventory(replay.path(), None).ok()?.files != after.files {
        return None;
    }
    Some(text)
}

pub fn compare(work: &Path, base: &Path, before: &Snapshot) -> Result<CaptureDiff, ApiError> {
    collect(work, base, before, true)
}

pub fn compare_without_git(
    work: &Path,
    base: &Path,
    before: &Snapshot,
) -> Result<CaptureDiff, ApiError> {
    collect(work, base, before, false)
}

fn collect(
    work: &Path,
    base: &Path,
    before: &Snapshot,
    use_git: bool,
) -> Result<CaptureDiff, ApiError> {
    verify_base(base, before)?;
    let temp = tempfile::tempdir().map_err(io_error)?;
    let after = inventory(work, Some(temp.path()))?;
    let changes = changes(before, &after);
    let mut warnings = Vec::new();
    let excluded: BTreeSet<_> = before.excluded.iter().chain(&after.excluded).collect();
    for path in excluded {
        warnings.push(format!("已排除 {path}"));
    }
    if before.git_status.is_some() || git_status(work).is_some() {
        warnings.push("已按实际文件比较。请核对预存改动、暂存、提交及并发写入的归属。".into());
    } else if !changes.is_empty() {
        warnings.push("请核对工作副本中并发写入的文件归属。".into());
    }
    let patch = if use_git && !changes.is_empty() {
        patch(base, temp.path(), before, &after)
    } else {
        None
    };
    if patch.is_none() && !changes.is_empty() {
        warnings.push("Git 不可用或完整补丁未能重放。可按模板单独交付最终文件和变更清单。".into());
    }
    if inventory(work, None)? != after {
        return Err(changed());
    }
    Ok(CaptureDiff {
        git: patch.is_some(),
        changes,
        patch,
        warnings,
    })
}

pub(crate) fn verify_work(
    work: &Path,
    base: &Path,
    before: &Snapshot,
    diff: &CaptureDiff,
) -> Result<(), ApiError> {
    verify_base(base, before)?;
    if changes(before, &inventory(work, None)?) != diff.changes {
        return Err(changed());
    }
    Ok(())
}

pub(crate) fn review(
    home: &Path,
    work: &Path,
    diff: &mut CaptureDiff,
    key: &crate::native_trace::KeyCheck,
) -> Result<(), ApiError> {
    use tl_redact::{redact_text, DetectCtx, RuleSet, SessionMap};
    let rules = RuleSet::builtin().map_err(|e| ApiError::new("RULESET_INVALID", e.to_string()))?;
    let lex = crate::load_active_lexicon(home)
        .map_err(|e| ApiError::new("LEXICON_INVALID", e))?
        .lexicon;
    let ctx = DetectCtx::new(&rules, &lex, tl_ir::Profile::Annotation);
    let mut needs_review = false;
    for change in &diff.changes {
        if key.leaked(&change.path) {
            return Err(crate::native_trace::blocked("产物路径中检出本次执行凭据"));
        }
        if change.kind == ChangeKind::Deleted {
            continue;
        }
        let file = work.join(&change.path);
        check_local_path(&file)?;
        let bytes = fs::read(file).map_err(io_error)?;
        let contents = String::from_utf8_lossy(&bytes);
        if key.leaked(&contents) {
            return Err(crate::native_trace::blocked("工作副本中检出本次执行凭据"));
        }
        if matches!(contents, std::borrow::Cow::Owned(_)) || contents.contains('\0') {
            diff.warnings.push(format!(
                "{} 需人工打开核对内容，二进制文件仅检查版本与摘要。",
                change.path
            ));
        } else if !redact_text(&contents, &ctx, &mut SessionMap::new())
            .hits
            .is_empty()
        {
            needs_review = true;
        }
    }
    if needs_review
        || diff.patch.as_deref().is_some_and(|patch| {
            !redact_text(patch, &ctx, &mut SessionMap::new())
                .hits
                .is_empty()
        })
    {
        diff.warnings
            .push("发现敏感内容，请先脱敏并重新采集，再核对补丁可应用性。".into());
    }
    Ok(())
}
