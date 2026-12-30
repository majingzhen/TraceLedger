//! M0 验证过的 Codex CLI。只把运行时凭据加入专属子进程环境。
use crate::{AdapterRegistry, ApiError};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
};

pub(crate) const CODEX_VERSION: &str = "0.180.0";
pub(crate) const ANSWER: &str = "codex-answer.md";

#[derive(Debug, Serialize)]
pub struct AgentCapability {
    pub agent_id: String,
    pub name: String,
    pub version: String,
    pub workspace_root: PathBuf,
    pub interactive: bool,
    pub automatic: bool,
    pub full_access: bool,
    pub model_address: bool,
    pub new_session: bool,
    pub native_jsonl: bool,
    pub authentication: String,
    pub reason: Option<String>,
}

fn binary() -> Result<PathBuf, ApiError> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(unavailable(
            "当前已验证的组合是 Windows x64 Codex CLI 0.180.0",
        ));
    }
    let npm = env::var_os("APPDATA").map(|dir| {
        PathBuf::from(dir)
            .join("npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64")
            .join("vendor/x86_64-pc-windows-msvc/bin/codex.exe")
    });
    let path = env::var_os("PATH").unwrap_or_default();
    let exe = npm
        .into_iter()
        .chain(
            env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join("codex.exe")),
        )
        .find(|p| p.is_file())
        .ok_or_else(|| unavailable("未找到 Windows Codex CLI 可执行文件，请检查安装位置"))?;
    let temp = tempfile::tempdir().map_err(|_| launch_error())?;
    let mut command = Command::new(&exe);
    isolate(&mut command, temp.path(), temp.path());
    let output = command
        .arg("--version")
        .output()
        .map_err(|_| launch_error())?;
    if !output.status.success()
        || String::from_utf8_lossy(&output.stdout).trim() != format!("codex-cli {CODEX_VERSION}")
    {
        return Err(unavailable(
            "安装的版本尚未验证，当前支持 Codex CLI 0.180.0",
        ));
    }
    Ok(exe)
}

pub fn get_agent_capabilities(home: &Path) -> Vec<AgentCapability> {
    let available = binary();
    let ids = AdapterRegistry::builtin().ids();
    ids.into_iter()
        .chain(["doubao".into(), "opencode".into()])
        .map(|agent_id| {
            let (name, version, reason) = match agent_id.as_str() {
                "codex" => (
                    "Codex CLI",
                    CODEX_VERSION,
                    available.as_ref().err().map(|e| e.message.as_str()),
                ),
                "claude_code" => (
                    "Claude Code",
                    "2.1.358",
                    Some("仅已验证 Linux CLI，Windows 运行和并发采集待核验"),
                ),
                "claude_desktop" => (
                    "Claude 桌面",
                    "待核实",
                    Some("缺少独立启动、指定模型和完整原生 JSONL 证据"),
                ),
                "workbuddy" => (
                    "WorkBuddy",
                    "5.12.2",
                    Some("独立配置、临时凭据及单次会话原件待核验"),
                ),
                "opencode" => (
                    "OpenCode",
                    "2.5.1",
                    Some("会话存储为数据库，尚无可核实的原生 JSONL"),
                ),
                "doubao" => (
                    "豆包桌面",
                    "2.39.22",
                    Some("暂未验证指定模型启动与客户端原件取回"),
                ),
                _ => (
                    "DSH",
                    "待核实",
                    Some("目前只支持历史来源，缺少独立启动证据"),
                ),
            };
            let codex = agent_id == "codex";
            AgentCapability {
                agent_id,
                name: name.into(),
                version: version.into(),
                workspace_root: home.join("captures"),
                interactive: false,
                automatic: codex && reason.is_none(),
                full_access: false,
                model_address: codex,
                new_session: codex,
                native_jsonl: codex,
                authentication: if codex {
                    "Bearer · 专用环境凭据"
                } else {
                    "待核实"
                }
                .into(),
                reason: reason.map(str::to_string),
            }
        })
        .collect()
}

pub(crate) fn unavailable(message: &str) -> ApiError {
    ApiError::new("AGENT_UNAVAILABLE", message)
}
pub(crate) fn launch_error() -> ApiError {
    ApiError::new(
        "CAPTURE_LAUNCH_FAILED",
        "客户端启动或运行失败，请检查版本、服务及执行权限后重跑",
    )
}

pub(crate) fn codex(args: &[String]) -> Result<Command, ApiError> {
    let mut cmd = Command::new(binary()?);
    cmd.args(args);
    Ok(cmd)
}

fn isolate(cmd: &mut Command, cli: &Path, tmp: &Path) {
    cmd.env_clear()
        .current_dir(cli)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    for key in [
        "SystemRoot",
        "WINDIR",
        "ComSpec",
        "PATH",
        "PATHEXT",
        "SystemDrive",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for key in [
        "CODEX_HOME",
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
    ] {
        cmd.env(key, cli);
    }
    cmd.env("TMP", tmp).env("TEMP", tmp).env("TMPDIR", tmp);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
}

pub(crate) fn configuration(destination: &str) -> Result<String, ApiError> {
    let base = destination
        .strip_suffix("/responses")
        .ok_or_else(launch_error)?;
    let literal = serde_json::to_string(base).map_err(|_| launch_error())?;
    Ok(format!(
        r#"model_provider = "traceledger"
approval_policy = "never"
check_for_update_on_startup = false
[analytics]
enabled = false
[feedback]
enabled = false
[features]
shell_snapshot = false
[shell_environment_policy]
exclude = ["TL_CAPTURE_KEY"]
[model_providers.traceledger]
name = "TraceLedger"
wire_api = "responses"
base_url = {literal}
env_key = "TL_CAPTURE_KEY"
request_max_retries = 0
stream_max_retries = 0
"#
    ))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Process {
    pub pid: u32,
    #[cfg(windows)]
    created: u64,
}

#[derive(PartialEq, Eq)]
pub(crate) enum Exit {
    Running,
    Success,
    Failed,
    Detached,
}

// 常规轮询用真实 Child。程序重启后 Windows 以创建时间和 PID 同时确认身份。
fn children() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Child>> {
    static CHILDREN: OnceLock<Mutex<HashMap<PathBuf, Child>>> = OnceLock::new();
    CHILDREN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn launch(
    dir: &Path,
    model: &str,
    key: &str,
    instruction: &str,
    factory: impl FnOnce(&[String]) -> Result<Command, ApiError>,
    persist: impl FnOnce(Process) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    let cli = dir.join("cli");
    let tmp = dir.join("tmp");
    let work = dir.join("work");
    fs::create_dir(&tmp).map_err(|_| launch_error())?;
    let args = [
        "exec",
        "--json",
        "--skip-git-repo-check",
        "--no-read-memories",
        "--no-subagents",
        "--web-search",
        "disabled",
        "--sandbox",
        "workspace-write",
        "-m",
        model,
        "-C",
        work.to_str().ok_or_else(launch_error)?,
        "--output-last-message",
        ANSWER,
        "--",
        "-",
    ];
    let args = args.map(str::to_owned);
    let mut cmd = factory(&args)?;
    isolate(&mut cmd, &cli, &tmp);
    let events = File::create_new(cli.join("exec.events")).map_err(|_| launch_error())?;
    cmd.current_dir(&work)
        .env("TL_CAPTURE_KEY", key)
        .stdin(Stdio::piped())
        .stdout(events);
    let mut child = cmd.spawn().map_err(|_| launch_error())?;
    drop(cmd);
    // 落盘进程身份后才提交需求。崩溃时不会出现已调用服务却查不到进程的窗口。
    let result = (|| {
        let process = Process {
            pid: child.id(),
            #[cfg(windows)]
            created: windows::created(&child)?,
        };
        persist(process)?;
        let mut stdin = child.stdin.take().ok_or_else(launch_error)?;
        stdin
            .write_all(instruction.as_bytes())
            .map_err(|_| launch_error())
    })();
    if let Err(error) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    children().insert(dir.into(), child);
    Ok(())
}

pub(crate) fn examine(dir: &Path, process: &Process, cancel: bool) -> Result<Exit, ApiError> {
    let mut map = children();
    if let Some(child) = map.get_mut(dir) {
        if child.id() != process.pid {
            return Err(launch_error());
        }
        if cancel {
            child.kill().map_err(|_| launch_error())?;
        }
        let result = if cancel {
            child.wait().map(Some)
        } else {
            child.try_wait()
        }
        .map_err(|_| launch_error())?;
        let Some(status) = result else {
            return Ok(Exit::Running);
        };
        map.remove(dir);
        return Ok(if status.success() {
            Exit::Success
        } else {
            Exit::Failed
        });
    }
    drop(map);
    #[cfg(windows)]
    return windows::inspect(process, cancel);
    #[cfg(not(windows))]
    Ok(Exit::Detached)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            GetProcessTimes, OpenProcess, TerminateProcess, WaitForSingleObject,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        },
    };
    pub(super) fn created(handle: &impl AsRawHandle) -> Result<u64, ApiError> {
        let mut created = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: 调用期间持有句柄，四个 FILETIME 分别可写。
        if unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut created,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } == 0
        {
            return Err(launch_error());
        }
        Ok(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
    }
    pub(super) fn inspect(process: &Process, cancel: bool) -> Result<Exit, ApiError> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION
            | PROCESS_SYNCHRONIZE
            | if cancel { PROCESS_TERMINATE } else { 0 };
        // SAFETY: OpenProcess 成功时返回一个由当前调用者持有的句柄。
        let raw = unsafe { OpenProcess(rights, 0, process.pid) };
        if raw.is_null() {
            if io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                return Ok(Exit::Detached);
            }
            return Err(launch_error());
        }
        // SAFETY: raw 非空，所有权在此转交给 OwnedHandle。
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        if created(&handle)? != process.created {
            return Ok(Exit::Detached);
        }
        // SAFETY: 只操作已校验身份的句柄，检查与取消使用同一内核对象。
        unsafe {
            if cancel && TerminateProcess(raw, 1) == 0 {
                return Err(launch_error());
            }
            match WaitForSingleObject(raw, if cancel { 2000 } else { 0 }) {
                WAIT_OBJECT_0 => Ok(Exit::Detached),
                WAIT_TIMEOUT if !cancel => Ok(Exit::Running),
                _ => Err(launch_error()),
            }
        }
    }
}
