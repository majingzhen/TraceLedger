//! GitAlign：把会话时间窗内的 Git 提交与关联文件做只读对齐，产出 `RunIR.git`。
//!
//! 约束：
//! - 只读调用本机 `git` CLI（`-C <top> -c core.quotepath=false`，环境 `GIT_OPTIONAL_LOCKS=0`、`LC_ALL=C`）；
//!   不执行任何会写入仓库的命令（commit / checkout / add / reset 等），不解析 git 对象二进制。
//! - 单次 git 命令超时 5 秒；失败 / 无 git / 超时均以 `Err(GitError)` 返回原因码，不使导出失败。
//! - 产出的 `GitInfo` 是**未脱敏**原文，由导出引擎在 redact 阶段统一走 `redact_text` / `redact_path_str` / `redact_diff`。
//!
//! 原因码（写入 `run.extensions.git_reason`，供详情页降级提示）：
//! - `missing_time_window`：`started_at` 与 `ended_at` 均缺失；
//! - `missing_cwd`：`cwd` 缺失或不是目录；
//! - `not_a_git_repo`：`cwd` 向上找不到 `.git`（目录或 worktree / submodule 文件）；
//! - `no_commits_matched`：时间窗内没有「变更文件 ∩ 关联文件」非空的提交（或无关联文件）；
//! - `git_unavailable`：本机找不到可执行的 `git`；
//! - `git_timeout`：单条 git 命令超过 5 秒；
//! - `git_failed`：git 命令返回非零或输出不可解析。

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::Value;
use tl_ir::{GitCommit, GitDiffRef, GitInfo, RunIR};

use crate::collector::CollectedFile;

/// 单条 git 命令超时。
pub const GIT_TIMEOUT: Duration = Duration::from_secs(5);
/// 单文件 patch 最大字节数，超出即截断并追加 `[DIFF_TRUNCATED]`。
pub const DIFF_PATCH_MAX_BYTES: usize = 1024 * 1024;
/// 单条 `git diff` 携带的文件数上限（避免命令行过长）。
const DIFF_BATCH: usize = 50;
/// 截断标记。
pub const DIFF_TRUNCATED_MARK: &str = "[DIFF_TRUNCATED]";

/// 对齐失败原因（`reason` 为稳定原因码，`detail` 为可读说明，仅用于日志/测试，不写入 run）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    pub reason: &'static str,
    pub detail: String,
}

impl GitError {
    fn new(reason: &'static str, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for GitError {}

struct GitOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

fn base_env(cmd: &mut Command) {
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("GIT_TERMINAL_PROMPT", "0");
    // 桌面端无控制台：不加此标志时每个 git 子进程都会弹出 cmd 窗口
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// 执行一条只读 git 命令，带 5 秒超时。返回进程退出状态与 stdout/stderr（调用方判断 success）。
fn run_git(program: &str, args: &[String], timeout: Duration) -> Result<GitOutput, GitError> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    base_env(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            GitError::new("git_unavailable", format!("找不到可执行的 git：{}", e))
        } else {
            GitError::new("git_failed", format!("启动 git 失败：{}", e))
        }
    })?;
    let mut stdout_pipe = child.stdout.take().expect("stdout piped");
    let mut stderr_pipe = child.stderr.take().expect("stderr piped");
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout_pipe, &mut buf);
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stderr_pipe, &mut buf);
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(GitError::new(
                        "git_timeout",
                        format!("git 命令超过 {} 毫秒未返回", timeout.as_millis()),
                    ));
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(GitError::new("git_failed", format!("等待 git 进程失败：{}", e)));
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(GitOutput {
        success: status.success(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

/// 统一的 git 调用前缀：`git -C <top> -c core.quotepath=false --no-pager <sub...>`。
fn git_args(top: &Path, rest: &[String]) -> Vec<String> {
    let mut args = vec![
        "-C".to_string(),
        top.to_string_lossy().into_owned(),
        "-c".to_string(),
        "core.quotepath=false".to_string(),
        "--no-pager".to_string(),
    ];
    args.extend(rest.iter().cloned());
    args
}

fn run_git_checked(program: &str, top: &Path, rest: &[String]) -> Result<String, GitError> {
    let out = run_git(program, &git_args(top, rest), GIT_TIMEOUT)?;
    if !out.success {
        return Err(GitError::new(
            "git_failed",
            format!("git {} 失败：{}", rest.first().map(String::as_str).unwrap_or(""), out.stderr.trim()),
        ));
    }
    Ok(out.stdout)
}

fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{}", rest))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

/// 从 `cwd` 向上查找 `.git`（目录或 worktree/submodule 文件）得到仓库顶层目录。
fn find_git_top(cwd: &Path) -> Option<PathBuf> {
    let mut cur = Some(cwd);
    while let Some(dir) = cur {
        if fs::symlink_metadata(dir.join(".git")).is_ok() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

/// 关联文件路径的比较键：Windows 大小写不敏感，其余平台精确比较。
fn path_key(p: &str) -> String {
    let norm = p.replace('\\', "/");
    let norm = norm.trim_start_matches("./").to_string();
    if cfg!(windows) {
        norm.to_lowercase()
    } else {
        norm
    }
}

/// 收集会话关联文件相对 git 顶层的规范路径（仅存在的文件；工作区外忽略）。
fn related_paths(top: &Path, collected: &[CollectedFile]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in collected {
        if !f.exists {
            continue;
        }
        let Ok(canon) = fs::canonicalize(&f.path) else { continue };
        let canon = strip_verbatim(&canon);
        let Ok(rel) = canon.strip_prefix(top) else { continue };
        let mut parts: Vec<String> = Vec::new();
        let mut ok = true;
        for comp in rel.components() {
            match comp {
                std::path::Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || parts.is_empty() {
            continue;
        }
        out.push(parts.join("/"));
    }
    out.sort();
    out.dedup();
    out
}

fn git_time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// 解析 commit 行号统计与 patch 文本中的 `+`/`-` 行数（跳过 `+++`/`---` 文件头）。
fn count_patch_lines(patch: &str) -> (u32, u32) {
    let mut additions = 0u32;
    let mut deletions = 0u32;
    let mut in_hunk = false;
    for raw in patch.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("diff --git ") {
            in_hunk = false;
            continue;
        }
        if line.starts_with("@@") {
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        if line.starts_with('+') {
            additions += 1;
        } else if line.starts_with('-') {
            deletions += 1;
        }
    }
    (additions, deletions)
}

/// 把多文件 diff 拆成单文件 patch；内容行总有 ` `/`+`/`-`/`\` 前缀，行首 `diff --git ` 只会是文件头。
fn split_patches(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            out.push(String::new());
        }
        if let Some(cur) = out.last_mut() {
            cur.push_str(line);
        }
    }
    out
}

/// 二进制文件只有文件头与 `Binary files ... differ`，没有可展示的 patch。
fn is_binary_patch(patch: &str) -> bool {
    patch.lines().any(|l| l.starts_with("Binary files ") && l.ends_with(" differ"))
}

/// 超 1MB 的 patch 截断并追加 `[DIFF_TRUNCATED]`。
fn truncate_patch(patch: String) -> String {
    if patch.len() <= DIFF_PATCH_MAX_BYTES {
        return patch;
    }
    let mut cut = DIFF_PATCH_MAX_BYTES;
    while cut > 0 && !patch.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut out = patch[..cut].to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(DIFF_TRUNCATED_MARK);
    out.push('\n');
    out
}

fn parse_time(iso: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

struct ParsedCommit {
    sha: String,
    short_sha: String,
    time: Option<DateTime<Utc>>,
    message: String,
    files: Vec<String>,
}

/// 解析 `git log --format=%H%x00%h%x00%aI%x00%s%x00 --name-only --no-renames` 的输出。
///
/// 实际输出为：`<sha>\0<short>\0<iso>\0<subject>\0\n\n<file1>\n<file2>\n<next sha>\0<short2>...`
/// 即「下一提交的 sha」紧贴在上一提交的文件列表末尾（无 NUL 分隔），因此按记录推进解析。
fn parse_git_log(stdout: &str) -> Vec<ParsedCommit> {
    let parts: Vec<&str> = stdout.split('\0').collect();
    let mut out: Vec<ParsedCommit> = Vec::new();
    if parts.len() < 4 {
        return out;
    }
    let mut sha = parts[0].trim().to_string();
    let mut idx = 1usize;
    while idx + 2 < parts.len() && !sha.is_empty() {
        let short_sha = parts[idx].trim().to_string();
        let iso = parts[idx + 1].trim().to_string();
        let message = parts[idx + 2].trim_end_matches('\r').to_string();
        let tail = parts.get(idx + 3).copied().unwrap_or("");
        let mut lines: Vec<&str> = tail.split('\n').collect();
        let next_sha = lines.pop().unwrap_or("").trim().to_string();
        let files: Vec<String> = lines
            .into_iter()
            .map(|l| l.trim_end_matches('\r'))
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.to_string())
            .collect();
        if !sha.is_empty() && !short_sha.is_empty() {
            out.push(ParsedCommit {
                sha: sha.clone(),
                short_sha,
                time: parse_time(&iso),
                message,
                files,
            });
        }
        sha = next_sha;
        idx += 4;
    }
    out
}

struct Aligned {
    git: GitInfo,
}

fn align_inner(
    program: &str,
    run: &RunIR,
    collected: &[CollectedFile],
    padding_minutes: u8,
    _now: DateTime<Utc>,
) -> Result<Aligned, GitError> {
    // 1. 工作目录必须存在且为目录
    let cwd = run
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| GitError::new("missing_cwd", "会话未记录工作目录"))?;
    let cwd_path = Path::new(cwd);
    if !cwd_path.is_dir() {
        return Err(GitError::new("missing_cwd", format!("工作目录不存在或不是目录：{}", cwd)));
    }
    let cwd_canon = strip_verbatim(&fs::canonicalize(cwd_path).map_err(|e| {
        GitError::new("missing_cwd", format!("无法解析工作目录：{}", e))
    })?);

    // 2. 时间窗（缺失一端时以另一端代替；两端都缺 → missing_time_window）
    let (start, end) = match (run.started_at, run.ended_at) {
        (Some(s), Some(e)) => (s, e),
        (Some(s), None) => (s, s),
        (None, Some(e)) => (e, e),
        (None, None) => return Err(GitError::new("missing_time_window", "会话缺少起止时间")),
    };
    let (win_start, win_end) = if end < start { (end, start) } else { (start, end) };
    let pad = ChronoDuration::minutes(i64::from(padding_minutes.min(30)));
    let since = win_start - pad;
    let until = win_end + pad;

    // 3. 仓库顶层
    let top = find_git_top(&cwd_canon)
        .ok_or_else(|| GitError::new("not_a_git_repo", "会话工作目录不在 Git 仓库内"))?;
    let top = strip_verbatim(&fs::canonicalize(&top).unwrap_or(top));

    // 4. 关联文件（相对顶层规范路径）→ 比较键集合
    let related = related_paths(&top, collected);
    if related.is_empty() {
        return Err(GitError::new(
            "no_commits_matched",
            "会话未涉及 Git 工作区内的已有文件",
        ));
    }
    let related_keys: std::collections::BTreeSet<String> = related.iter().map(|p| path_key(p)).collect();

    // 5. 时间窗内的提交
    let log_args = vec![
        "log".to_string(),
        format!("--since={}", git_time(since)),
        format!("--until={}", git_time(until)),
        "--format=%H%x00%h%x00%aI%x00%s%x00".to_string(),
        "--name-only".to_string(),
        "--no-renames".to_string(),
    ];
    let log_out = run_git_checked(program, &top, &log_args)?;
    let mut commits: Vec<ParsedCommit> = parse_git_log(&log_out)
        .into_iter()
        .filter(|c| c.files.iter().any(|f| related_keys.contains(&path_key(f))))
        .collect();
    if commits.is_empty() {
        return Err(GitError::new(
            "no_commits_matched",
            "会话时间窗内没有涉及关联文件的提交",
        ));
    }
    // 时间升序（时间缺失排最前），同时间按 sha 稳定排序
    commits.sort_by(|a, b| match (a.time, b.time) {
        (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.sha.cmp(&b.sha)),
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, None) => a.sha.cmp(&b.sha),
    });

    let earliest = &commits[0];
    let latest = commits.last().expect("commits 非空");
    let head_sha = latest.sha.clone();

    // 6. base_sha：最早提交的父提交（根提交 → None）
    let parent_out = run_git(
        program,
        &git_args(
            &top,
            &[
                "rev-parse".to_string(),
                "--verify".to_string(),
                format!("{}^", earliest.sha),
            ],
        ),
        GIT_TIMEOUT,
    )?;
    let base_sha: Option<String> = if parent_out.success {
        let s = parent_out.stdout.trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    } else {
        // 非零退出即视为无父提交（根提交）；超时/找不到 git 已在上方以 Err 返回
        None
    };

    // 7. diff_refs：base..head 间变更且属于关联集合的文本文件
    let range = match &base_sha {
        Some(base) => format!("{}..{}", base, head_sha),
        None => {
            // 根提交（无 base）：用空树 diff 覆盖「空树 → head」的全部变更。
            // 空树对象哈希按仓库的哈希算法动态取得（sha1 → 4b825dc6...，sha256 同样正确）。
            let empty_tree = empty_tree_hash(program, &top)?;
            format!("{}..{}", empty_tree, head_sha)
        }
    };
    let changed_args = vec![
        "diff".to_string(),
        "--name-only".to_string(),
        "--no-renames".to_string(),
        range.clone(),
    ];
    let changed_out = run_git_checked(program, &top, &changed_args)?;
    let changed: Vec<String> = changed_out
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .filter(|rel| !rel.trim().is_empty() && related_keys.contains(&path_key(rel)))
        .map(str::to_string)
        .collect();
    let mut diff_refs: Vec<GitDiffRef> = Vec::new();
    for batch in changed.chunks(DIFF_BATCH) {
        let mut patch_args: Vec<String> = [
            "--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-renames", range.as_str(), "--",
        ]
        .map(str::to_string)
        .to_vec();
        patch_args.extend(batch.iter().cloned());
        let patches = split_patches(&run_git_checked(program, &top, &patch_args)?);
        // git 按路径顺序输出，与 `--name-only` 一一对应
        if patches.len() != batch.len() {
            return Err(GitError::new("git_failed", "git diff 输出与变更文件数量不一致"));
        }
        for (rel, patch) in batch.iter().zip(patches) {
            if is_binary_patch(&patch) {
                continue;
            }
            let (additions, deletions) = count_patch_lines(&patch);
            diff_refs.push(GitDiffRef {
                path: rel.replace('\\', "/"),
                additions,
                deletions,
                patch: Some(truncate_patch(patch)),
            });
        }
    }

    let out_commits: Vec<GitCommit> = commits
        .into_iter()
        .map(|c| GitCommit {
            sha: c.sha,
            short_sha: c.short_sha,
            time: c.time,
            message: c.message,
        })
        .collect();

    Ok(Aligned {
        git: GitInfo {
            base_sha,
            head_sha,
            commits: out_commits,
            diff_refs,
        },
    })
}

/// 取得仓库空树对象哈希（`git hash-object -t tree --stdin`，空 stdin）。
fn empty_tree_hash(program: &str, top: &Path) -> Result<String, GitError> {
    let args = git_args(top, &["hash-object".to_string(), "-t".to_string(), "tree".to_string(), "--stdin".to_string()]);
    let out = run_git(program, &args, GIT_TIMEOUT)?;
    let s = out.stdout.trim().to_string();
    if !out.success || s.is_empty() {
        return Err(GitError::new(
            "git_failed",
            format!("计算空树哈希失败：{}", out.stderr.trim()),
        ));
    }
    Ok(s)
}

/// 对齐 Git 提交（只读）。成功返回 `Some(GitInfo)`；不满足条件或 git 失败返回 `Err(GitError)` 原因。
pub fn align_git(
    run: &RunIR,
    collected: &[CollectedFile],
    padding_minutes: u8,
    now: DateTime<Utc>,
) -> Result<Option<GitInfo>, GitError> {
    align_git_with_program("git", run, collected, padding_minutes, now).map(Some)
}

/// 与 [`align_git`] 相同，但可指定 git 可执行文件名（供测试模拟「本机无 git」）。
pub fn align_git_with_program(
    program: &str,
    run: &RunIR,
    collected: &[CollectedFile],
    padding_minutes: u8,
    now: DateTime<Utc>,
) -> Result<GitInfo, GitError> {
    align_inner(program, run, collected, padding_minutes, now).map(|a| a.git)
}

/// 把对齐结果写回 `run`：已有 `run.git`（外部注入）时优先保留；
/// 失败时把原因码写入 `run.extensions.git_reason`，不影响导出。
pub fn attach_alignment(run: &mut RunIR, outcome: Result<Option<GitInfo>, GitError>) {
    if run.git.is_some() {
        return;
    }
    match outcome {
        Ok(Some(git)) => {
            run.git = Some(git);
            run.extensions.remove("git_reason");
        }
        Ok(None) => {
            run.extensions
                .insert("git_reason".to_string(), Value::String("no_git_info".to_string()));
        }
        Err(e) => {
            run.extensions
                .insert("git_reason".to_string(), Value::String(e.reason.to_string()));
        }
    }
}

/// 导出 / 预检 / 详情 Git Tab 共用的对齐入口（GitAligner hook）：对 `run` 执行对齐并写回 `git` / `extensions.git_reason`。
pub fn align_and_attach(
    run: &mut RunIR,
    collected: &[CollectedFile],
    padding_minutes: u8,
    now: DateTime<Utc>,
) {
    if run.git.is_some() {
        return;
    }
    let outcome = align_git(run, collected, padding_minutes, now);
    attach_alignment(run, outcome);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use tl_ir::{FileRole, ParseStatus, SourceMeta};

    struct Repo {
        dir: tempfile::TempDir,
    }

    impl Repo {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            Self { dir }
        }
        fn path(&self) -> &Path {
            self.dir.path()
        }
        fn git(&self, args: &[&str], date: Option<&str>) -> String {
            let mut cmd = Command::new("git");
            cmd.arg("-C").arg(self.path()).args(args);
            cmd.env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0");
            if let Some(d) = date {
                cmd.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d);
            }
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} 失败：{}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim_end().to_string()
        }
        fn init(&self) {
            self.git(&["init", "-q"], None);
            self.git(&["config", "core.autocrlf", "false"], None);
            self.git(&["config", "commit.gpgsign", "false"], None);
            self.git(&["config", "user.name", "Test"], None);
            self.git(&["config", "user.email", "test@example.com"], None);
        }
        fn write(&self, rel: &str, content: &str) {
            let p = self.path().join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(p, content).unwrap();
        }
        fn commit(&self, msg: &str, date: &str) -> String {
            self.git(&["add", "-A"], Some(date));
            self.git(&["commit", "-q", "-m", msg], Some(date));
            self.git(&["rev-parse", "HEAD"], None)
        }
    }

    fn collected_of(repo: &Repo, rels: &[&str]) -> Vec<CollectedFile> {
        rels.iter()
            .map(|rel| CollectedFile {
                path: repo.path().join(rel).to_string_lossy().into_owned(),
                rel_path: Some((*rel).to_string()),
                role: FileRole::Output,
                exists: repo.path().join(rel).exists(),
                size: None,
                mtime_ms: None,
                sha256: None,
                mime: None,
                read_error: None,
            })
            .collect()
    }

    fn run_at(cwd: Option<String>, start: Option<DateTime<Utc>>, end: Option<DateTime<Utc>>) -> RunIR {
        RunIR {
            schema_version: 1,
            id: "run_git_test".into(),
            harness: "dsh".into(),
            adapter_id: "dsh".into(),
            adapter_version: "1.0.0".into(),
            model: None,
            started_at: start,
            ended_at: end,
            cwd,
            source: SourceMeta {
                path: "/tmp/session.jsonl".into(),
                adapter_version: "1.0.0".into(),
                status: ParseStatus::Parsed,
                error: None,
            },
            steps: Vec::new(),
            files: Vec::new(),
            git: None,
            extensions: Default::default(),
        }
    }

    fn ts(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn selects_only_window_commits_touching_related_files_and_padding_matters() {
        let repo = Repo::new();
        repo.init();
        repo.write("src/related.ts", "line1\n");
        repo.write("src/other.ts", "other\n");
        let c_e = repo.commit("before window far", "2026-01-01T09:00:00Z");
        repo.write("src/related.ts", "line1\nline2\n");
        let c_a = repo.commit("just before window", "2026-01-01T09:57:00Z");
        repo.write("src/related.ts", "line1\nline2\nline3\n");
        let c_b = repo.commit("inside window related", "2026-01-01T10:10:00Z");
        repo.write("src/other.ts", "other changed\n");
        repo.commit("inside window unrelated", "2026-01-01T10:20:00Z");
        repo.write("src/related.ts", "line1\nline2\nline3\nline4\n");
        repo.commit("just after window", "2026-01-01T10:40:00Z");

        let cwd = Some(repo.path().to_string_lossy().into_owned());
        let started = Some(ts("2026-01-01T10:00:00Z"));
        let ended = Some(ts("2026-01-01T10:30:00Z"));
        let collected = collected_of(&repo, &["src/related.ts"]);
        let now = ts("2026-01-02T00:00:00Z");

        // padding = 0：仅窗口内的相关文件提交 c_b
        let run0 = run_at(cwd.clone(), started, ended);
        let git0 = align_git(&run0, &collected, 0, now).unwrap().expect("应命中提交");
        assert_eq!(git0.commits.len(), 1);
        assert_eq!(git0.commits[0].sha, c_b);
        assert_eq!(git0.commits[0].message, "inside window related");
        assert_eq!(git0.commits[0].short_sha.len(), 7);
        assert_eq!(git0.base_sha.as_deref(), Some(c_a.as_str()));
        assert_eq!(git0.head_sha, c_b);

        // padding = 10：窗口扩为 [09:50, 10:40]，命中 c_a、c_b、c_d（不含 09:00 的 c_e 与无关文件提交）
        let run10 = run_at(cwd.clone(), started, ended);
        let git10 = align_git(&run10, &collected, 10, now).unwrap().unwrap();
        let shas: Vec<&str> = git10.commits.iter().map(|c| c.sha.as_str()).collect();
        assert_eq!(shas.len(), 3, "padding=10 应多纳入窗口前后的两条相关提交: {:?}", git10.commits);
        assert_eq!(shas[0], c_a);
        assert_eq!(shas[1], c_b);
        assert_ne!(shas[0], c_e);
        // 时间升序
        let times: Vec<_> = git10.commits.iter().map(|c| c.time.unwrap()).collect();
        let mut sorted = times.clone();
        sorted.sort();
        assert_eq!(times, sorted, "commits 应按时间升序");
        // base = 最早提交的父（c_e，即 c_a 的父）
        assert_eq!(git10.base_sha.as_deref(), Some(c_e.as_str()));
        assert_eq!(git10.head_sha, shas[2]);
        assert_eq!(git10.diff_refs.len(), 1);
        assert_eq!(git10.diff_refs[0].path, "src/related.ts");
        assert!(git10.diff_refs[0].additions >= 1);
        assert_eq!(git10.diff_refs[0].deletions, 0);
    }

    #[test]
    fn root_commit_has_none_base_and_line_counts_match_numstat() {
        let repo = Repo::new();
        repo.init();
        repo.write(
            "src/app.ts",
            "const a = 1;\nconst b = 2;\nconst c = 3;\n",
        );
        repo.write("src/keep.ts", "keep\n");
        let c_root = repo.commit("root: 初始提交", "2026-01-01T10:05:00Z");
        // 第二次提交：改一行、删一行
        repo.write(
            "src/app.ts",
            "const a = 1;\nconst b = 20;\nconst d = 4;\nconst e = 5;\n",
        );
        let c2 = repo.commit("second", "2026-01-01T10:15:00Z");

        let cwd = Some(repo.path().to_string_lossy().into_owned());
        let collected = collected_of(&repo, &["src/app.ts", "src/keep.ts"]);
        let now = ts("2026-01-02T00:00:00Z");

        // 仅根提交在窗口内
        let run_root = run_at(
            cwd.clone(),
            Some(ts("2026-01-01T10:00:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let git_root = align_git(&run_root, &collected, 0, now).unwrap().unwrap();
        assert_eq!(git_root.commits.len(), 1);
        assert_eq!(git_root.commits[0].sha, c_root);
        assert!(git_root.base_sha.is_none(), "根提交 base_sha 应为 None");
        assert_eq!(git_root.head_sha, c_root);
        let d_root = git_root
            .diff_refs
            .iter()
            .find(|d| d.path == "src/app.ts")
            .expect("根提交应有 app.ts 的 diff");
        // 根提交：空树 → 根提交，3 行新增 0 行删除
        assert_eq!((d_root.additions, d_root.deletions), (3, 0));
        assert!(d_root.patch.as_deref().unwrap().contains("+const a = 1;"));

        // 窗口覆盖两次提交：base=None，head=c2，app.ts 全量（空树→c2）为 5 新增
        let run_all = run_at(
            cwd.clone(),
            Some(ts("2026-01-01T10:00:00Z")),
            Some(ts("2026-01-01T10:30:00Z")),
        );
        let git_all = align_git(&run_all, &collected, 0, now).unwrap().unwrap();
        assert!(git_all.base_sha.is_none());
        assert_eq!(git_all.head_sha, c2);
        let d_app = git_all.diff_refs.iter().find(|d| d.path == "src/app.ts").unwrap();
        let numstat = repo.git(&["diff", "--numstat", &format!("{}..{}", "4b825dc642cb6eb9a060e54bf8d69288fbee4904", c2), "--", "src/app.ts"], None);
        let mut cols = numstat.split('\t');
        let ns_add: u32 = cols.next().unwrap().parse().unwrap();
        let ns_del: u32 = cols.next().unwrap().parse().unwrap();
        assert_eq!((d_app.additions, d_app.deletions), (ns_add, ns_del));
        assert_eq!((d_app.additions, d_app.deletions), (4, 0));

        // 非根窗口：base=c_root，仅 c2 的变更（+3 / -2）
        let run_c2 = run_at(
            cwd.clone(),
            Some(ts("2026-01-01T10:12:00Z")),
            Some(ts("2026-01-01T10:20:00Z")),
        );
        let git_c2 = align_git(&run_c2, &collected, 0, now).unwrap().unwrap();
        assert_eq!(git_c2.base_sha.as_deref(), Some(c_root.as_str()));
        assert_eq!(git_c2.head_sha, c2);
        let d2 = git_c2.diff_refs.iter().find(|d| d.path == "src/app.ts").unwrap();
        assert_eq!((d2.additions, d2.deletions), (3, 2));
        let numstat2 = repo.git(&["diff", "--numstat", &format!("{}..{}", c_root, c2), "--", "src/app.ts"], None);
        let mut cols2 = numstat2.split('\t');
        assert_eq!(d2.additions, cols2.next().unwrap().parse::<u32>().unwrap());
        assert_eq!(d2.deletions, cols2.next().unwrap().parse::<u32>().unwrap());
        // 未变更的关联文件不应产生 diff_ref
        assert!(git_c2.diff_refs.iter().all(|d| d.path != "src/keep.ts"));
    }

    #[test]
    fn no_matching_commit_not_a_repo_and_missing_time_return_reasons() {
        let repo = Repo::new();
        repo.init();
        repo.write("src/related.ts", "x\n");
        repo.write("src/unrelated.ts", "y\n");
        repo.commit("init", "2026-01-01T10:00:00Z");
        repo.write("src/unrelated.ts", "y2\n");
        repo.commit("unrelated change", "2026-01-01T10:05:00Z");
        let cwd = Some(repo.path().to_string_lossy().into_owned());
        let collected = collected_of(&repo, &["src/related.ts"]);
        let now = ts("2026-01-02T00:00:00Z");

        // 窗口内只有无关文件变更 → no_commits_matched
        let run = run_at(
            cwd.clone(),
            Some(ts("2026-01-01T10:02:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let err = align_git(&run, &collected, 0, now).unwrap_err();
        assert_eq!(err.reason, "no_commits_matched");

        // 都缺时间 → missing_time_window
        let run = run_at(cwd.clone(), None, None);
        let err = align_git(&run, &collected, 0, now).unwrap_err();
        assert_eq!(err.reason, "missing_time_window");
        // 仅一端有值：以另一端补齐（单点时间窗 [10:05, 10:05] 仍能命中 10:00 的提交需 padding；此处用 10:05 命中无提交）
        let run = run_at(cwd.clone(), Some(ts("2026-01-01T10:05:00Z")), None);
        let err = align_git(&run, &collected, 0, now).unwrap_err();
        assert_eq!(err.reason, "no_commits_matched", "仅一端时间时另一侧按同值补齐，不报 missing_time_window");
        let run = run_at(cwd.clone(), Some(ts("2026-01-01T10:06:00Z")), None);
        let git = align_git(&run, &collected, 10, now).unwrap().unwrap();
        assert_eq!(git.commits.len(), 1, "单点时间窗 + padding 应命中 10:00 的提交");

        // 非 git 目录 → not_a_git_repo
        let plain = tempfile::tempdir().unwrap();
        let run = run_at(
            Some(plain.path().to_string_lossy().into_owned()),
            Some(ts("2026-01-01T10:00:00Z")),
            Some(ts("2026-01-01T10:30:00Z")),
        );
        let err = align_git(&run, &collected, 10, now).unwrap_err();
        assert_eq!(err.reason, "not_a_git_repo");

        // cwd 缺失 / 不存在 → missing_cwd
        let err = align_git(&run_at(None, Some(ts("2026-01-01T10:00:00Z")), None), &collected, 10, now).unwrap_err();
        assert_eq!(err.reason, "missing_cwd");
    }

    #[test]
    fn find_git_top_supports_worktree_git_file_and_subdirectory_cwd() {
        let repo = Repo::new();
        repo.init();
        repo.write("packages/app/src/a.ts", "a\n");
        repo.commit("init", "2026-01-01T10:00:00Z");
        // 子目录 cwd：仍能向上找到顶层，且文件路径相对顶层
        let sub = repo.path().join("packages/app");
        let collected = collected_of(&repo, &["packages/app/src/a.ts"]);
        let run = run_at(
            Some(sub.to_string_lossy().into_owned()),
            Some(ts("2026-01-01T09:59:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let git = align_git(&run, &collected, 0, ts("2026-01-02T00:00:00Z")).unwrap().unwrap();
        assert_eq!(git.diff_refs.len(), 1);
        assert_eq!(git.diff_refs[0].path, "packages/app/src/a.ts");

        // worktree：.git 为文件
        let wt = tempfile::tempdir().unwrap();
        let wt_child = wt.path().join("wt");
        repo.git(&["worktree", "add", "-q", "--detach", wt_child.to_string_lossy().as_ref()], None);
        let rel = "packages/app/src/a.ts";
        let existing = wt_child.join(rel);
        assert!(existing.exists());
        let collected = vec![CollectedFile {
            path: existing.to_string_lossy().into_owned(),
            rel_path: Some(rel.to_string()),
            role: FileRole::Output,
            exists: true,
            size: None,
            mtime_ms: None,
            sha256: None,
            mime: None,
            read_error: None,
        }];
        let run = run_at(
            Some(wt_child.to_string_lossy().into_owned()),
            Some(ts("2026-01-01T09:59:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let git = align_git(&run, &collected, 0, ts("2026-01-02T00:00:00Z")).unwrap().unwrap();
        assert_eq!(git.commits.len(), 1);
        assert_eq!(git.diff_refs[0].path, "packages/app/src/a.ts");
    }

    #[test]
    fn binary_files_are_skipped_in_diff_refs() {
        let repo = Repo::new();
        repo.init();
        let bin = b"\x00\x01\x02\x03binary\x00payload\xff";
        fs::create_dir_all(repo.path().join("assets")).unwrap();
        fs::write(repo.path().join("assets/logo.bin"), bin).unwrap();
        repo.write("src/a.txt", "text\n");
        repo.commit("init", "2026-01-01T10:00:00Z");
        let mut bytes = bin.to_vec();
        bytes.extend_from_slice(b"\x00more");
        fs::write(repo.path().join("assets/logo.bin"), bytes).unwrap();
        repo.commit("change binary", "2026-01-01T10:05:00Z");
        repo.write("src/a.txt", "text changed\n");
        repo.commit("change text", "2026-01-01T10:06:00Z");

        let collected = collected_of(&repo, &["assets/logo.bin", "src/a.txt"]);
        let run = run_at(
            Some(repo.path().to_string_lossy().into_owned()),
            Some(ts("2026-01-01T09:59:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let git = align_git(&run, &collected, 0, ts("2026-01-02T00:00:00Z")).unwrap().unwrap();
        assert_eq!(git.commits.len(), 3);
        assert!(git.diff_refs.iter().all(|d| d.path != "assets/logo.bin"), "二进制文件不应产生 diff_ref");
        assert_eq!(git.diff_refs.len(), 1);
        assert_eq!(git.diff_refs[0].path, "src/a.txt");
    }

    #[test]
    fn read_only_operations_leave_repo_status_and_mtimes_unchanged() {
        let repo = Repo::new();
        repo.init();
        repo.write("src/a.ts", "a\n");
        repo.commit("init", "2026-01-01T10:00:00Z");
        // 制造脏工作区：修改已跟踪文件 + 未跟踪文件
        repo.write("src/a.ts", "a dirty\n");
        repo.write("scratch.tmp", "untracked\n");
        let status_before = repo.git(&["status", "--porcelain"], None);
        let mtime_before = fs::metadata(repo.path().join("src/a.ts")).unwrap().modified().unwrap();

        let collected = collected_of(&repo, &["src/a.ts"]);
        let run = run_at(
            Some(repo.path().to_string_lossy().into_owned()),
            Some(ts("2026-01-01T09:59:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let git = align_git(&run, &collected, 10, ts("2026-01-02T00:00:00Z")).unwrap().unwrap();
        assert!(!git.commits.is_empty());

        let status_after = repo.git(&["status", "--porcelain"], None);
        assert_eq!(status_before, status_after, "对齐不得改变 git status");
        let mtime_after = fs::metadata(repo.path().join("src/a.ts")).unwrap().modified().unwrap();
        assert_eq!(mtime_before, mtime_after, "对齐不得改动工作区文件 mtime");
        let _ = BTreeMap::<String, String>::new();
    }

    #[test]
    fn missing_git_binary_returns_git_unavailable_and_attach_writes_reason() {
        let repo = Repo::new();
        repo.init();
        repo.write("src/a.ts", "a\n");
        repo.commit("init", "2026-01-01T10:00:00Z");
        let collected = collected_of(&repo, &["src/a.ts"]);
        let mut run = run_at(
            Some(repo.path().to_string_lossy().into_owned()),
            Some(ts("2026-01-01T09:59:00Z")),
            Some(ts("2026-01-01T10:10:00Z")),
        );
        let err = align_git_with_program("definitely-no-such-git-binary-xyz", &run, &collected, 10, Utc::now())
            .unwrap_err();
        assert_eq!(err.reason, "git_unavailable");
        attach_alignment(&mut run, Err(err));
        assert!(run.git.is_none());
        assert_eq!(
            run.extensions.get("git_reason").and_then(|v| v.as_str()),
            Some("git_unavailable")
        );
        // 外部已注入 git 时优先保留，不被覆盖
        let injected = GitInfo {
            base_sha: None,
            head_sha: "f".repeat(40),
            commits: vec![],
            diff_refs: vec![],
        };
        run.git = Some(injected.clone());
        align_and_attach(&mut run, &collected, 10, Utc::now());
        assert_eq!(run.git, Some(injected));
    }

    #[test]
    fn oversized_patch_is_truncated_with_marker() {
        let big = "x".repeat(DIFF_PATCH_MAX_BYTES + 2048);
        let out = truncate_patch(big);
        assert!(out.len() < DIFF_PATCH_MAX_BYTES + 128);
        assert!(out.ends_with("[DIFF_TRUNCATED]\n"));
        let small = "diff --git a b\n".to_string();
        assert_eq!(truncate_patch(small.clone()), small);
    }

    #[test]
    fn parse_git_log_handles_records_and_trailing_sha() {
        let raw = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\u{0}aaaaaaa\u{0}2026-01-01T10:10:00Z\u{0}second: fix\u{0}\n\nf1.txt\nf2.txt\nbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\u{0}bbbbbbb\u{0}2026-01-01T10:00:00Z\u{0}first\u{0}\n\nf1.txt\n";
        let parsed = parse_git_log(raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].sha, "a".repeat(40));
        assert_eq!(parsed[0].short_sha, "aaaaaaa");
        assert_eq!(parsed[0].message, "second: fix");
        assert_eq!(parsed[0].files, vec!["f1.txt", "f2.txt"]);
        assert_eq!(parsed[1].sha, "b".repeat(40));
        assert_eq!(parsed[1].files, vec!["f1.txt"]);
        let t = parsed[0].time.unwrap();
        assert_eq!(t, ts("2026-01-01T10:10:00Z"));
    }

    #[test]
    fn attach_records_reason_code_on_failure() {
        let mut run = run_at(None, None, None);
        align_and_attach(&mut run, &[], 10, Utc::now());
        assert!(run.git.is_none());
        assert_eq!(run.extensions["git_reason"], serde_json::json!("missing_cwd"));
        // 合法的 time window 但非 git 仓库
        let mut run = run_at(
            Some("/nonexistent/trace-ledger-dir".into()),
            Some(Utc::now()),
            Some(Utc::now()),
        );
        align_and_attach(&mut run, &[], 10, Utc::now());
        assert_eq!(run.extensions["git_reason"], serde_json::json!("missing_cwd"));
    }
}
