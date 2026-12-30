//! 固定 Linux 运行器。只有受信任的编排进程能访问本机 Docker，运行容器无网络。
use crate::{
    harbor_task::{self as tasks, changed, io_error, root, save_record, HarborTask, NAME},
    model_settings::{denied, ModelStore, Purpose},
    tasks::{check_local_path, load_unlocked, lock_task},
    ApiError,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};
use tl_model::{transport::HttpSender, Protocol};
use uuid::Uuid;

const VERSION: &str = "0.32.0";
const IMAGE: &str = "traceledger/harbor:0.32.0";
const SOCKET: &str = "type=bind,source=/var/run/docker.sock,target=/var/run/docker.sock";
const EVALUATOR: &str = "terminus-2";
const WRONG: &str = "negative:WrongAmount";

// 覆盖启动探测、所有阶段及取消清理。切换任务后，窗口仍需等待本进程的作业结束。
static ACTIVE_RUNS: AtomicUsize = AtomicUsize::new(0);

struct ActiveRun;

impl ActiveRun {
    fn begin() -> Self {
        ACTIVE_RUNS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ActiveRun {
    fn drop(&mut self) {
        ACTIVE_RUNS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn harbor_active() -> bool {
    ACTIVE_RUNS.load(Ordering::SeqCst) != 0
}

#[derive(Debug, Serialize)]
pub struct HarborProbe {
    pub available: bool,
    pub version: String,
    pub image: String,
    pub docker: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarborEvaluation {
    pub task_id: String,
    pub digest: String,
    pub image: String,
    pub agent_id: String,
    pub service_id: String,
    pub service_version: u64,
    pub model: String,
    pub credential_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HarborStatus {
    Running,
    Passed,
    Failed,
    Cancelled,
    Stale,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarborTrial {
    pub agent: String,
    pub trial_name: String,
    pub reward: u8,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HarborRun {
    pub task_id: String,
    pub job_id: String,
    pub version: String,
    pub image: String,
    pub digest: String,
    pub started_at: DateTime<Utc>,
    pub duration_ms: u64,
    pub directory: PathBuf,
    pub stage: String,
    pub status: HarborStatus,
    pub evaluation: bool,
    pub model: Option<String>,
    pub destination: Option<String>,
    pub trials: Vec<HarborTrial>,
    pub error: Option<ApiError>,
}

fn unavailable() -> ApiError {
    ApiError::new(
        "HARBOR_UNAVAILABLE",
        "请启动本机 Docker Linux 引擎并按安装说明准备 Harbor 0.32.0 镜像",
    )
}
fn failed() -> ApiError {
    ApiError::new(
        "HARBOR_FAILED",
        "运行失败，请检查镜像构建依赖、容器资源与脚本",
    )
}
fn active() -> ApiError {
    ApiError::new(
        "HARBOR_ACTIVE",
        "本任务已有验证或评测在运行，请等待完成或先取消",
    )
}
fn invalid() -> ApiError {
    ApiError::new(
        "HARBOR_RESULT_INVALID",
        "本次任务、试验结果、完成时间或有效二元评分未能核实",
    )
}
fn cancelled() -> ApiError {
    ApiError::new("CANCELLED", "本次运行已取消")
}
fn timeout() -> ApiError {
    ApiError::new("HARBOR_TIMEOUT", "本次运行超时，已停止本轮容器")
}

fn docker() -> Result<Command, ApiError> {
    let path = env::var_os("PATH").unwrap_or_default();
    let executable = if cfg!(windows) {
        "docker.exe"
    } else {
        "docker"
    };
    let binary = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(executable))
        .find(|p| p.is_file())
        .ok_or_else(unavailable)?;
    let mut cmd = Command::new(binary);
    cmd.env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::null());
    for key in [
        "SystemRoot",
        "WINDIR",
        "ComSpec",
        "SystemDrive",
        "TMP",
        "TEMP",
        "TMPDIR",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000)
            .args(["--host", "npipe:////./pipe/docker_engine"]);
    }
    #[cfg(not(windows))]
    cmd.args(["--host", "unix:///var/run/docker.sock"]);
    Ok(cmd)
}

fn control(args: &[&str]) -> Result<String, ApiError> {
    let dir = tempfile::tempdir().map_err(io_error)?;
    let output = tempfile::tempfile_in(dir.path()).map_err(io_error)?;
    let mut child = docker()?
        .current_dir(dir.path())
        .env("DOCKER_CONFIG", dir.path())
        .args(args)
        .stdout(output.try_clone().map_err(io_error)?)
        .spawn()
        .map_err(|_| unavailable())?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(20) {
        if let Some(status) = child.try_wait().map_err(io_error)? {
            if !status.success() {
                return Err(unavailable());
            }
            use std::io::Seek;
            let mut file = output;
            file.rewind().map_err(io_error)?;
            let mut data = String::new();
            file.take(65536)
                .read_to_string(&mut data)
                .map_err(io_error)?;
            return Ok(data.trim().to_owned());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(timeout())
}

pub fn check_probe(docker: &str, image: &str, version: &str) -> HarborProbe {
    let reason = if !docker.starts_with("linux ") {
        Some("请启动 Docker Desktop 并选择 Linux 容器")
    } else if !image.starts_with("sha256:") {
        Some("请在项目目录运行 docker build -t traceledger/harbor:0.32.0 scripts/harbor 准备本机运行器")
    } else if version != VERSION {
        Some("当前支持 Harbor 0.32.0，请核对运行器版本与 Docker Compose、Buildx")
    } else {
        None
    };
    HarborProbe {
        available: reason.is_none(),
        version: version.into(),
        image: image.into(),
        docker: docker.into(),
        reason: reason.map(str::to_owned),
    }
}

fn installed_image() -> String {
    control(&["image", "inspect", IMAGE, "--format", "{{.Id}}"]).unwrap_or_default()
}

pub fn probe_harbor() -> HarborProbe {
    let engine =
        control(&["version", "--format", "{{.Server.Os}} {{.Server.Version}}"]).unwrap_or_default();
    let image = if engine.starts_with("linux ") {
        installed_image()
    } else {
        String::new()
    };
    let version = if image.starts_with("sha256:") {
        let check = concat!(
            "import subprocess,importlib.metadata,negative,evaluate\n",
            "subprocess.check_output(['docker','buildx','version'])\n",
            "subprocess.check_output(['docker','compose','version'])\n",
            "print(importlib.metadata.version('harbor'))",
        );
        control(&[
            "run",
            "--rm",
            "--pull=never",
            "--network",
            "none",
            "--cpus",
            "1",
            "--memory",
            "1g",
            &image,
            "python",
            "-c",
            check,
        ])
        .unwrap_or_default()
    } else {
        String::new()
    };
    check_probe(&engine, &image, &version)
}

fn trial_error(exception: &Value) -> ApiError {
    let kind = exception["exception_type"].as_str().unwrap_or("");
    if kind.contains("Timeout") {
        return timeout();
    }
    let message = match kind {
        "NonZeroAgentExitCodeError" => "参考解法执行异常，请核对输入、脚本及工作目录权限",
        "RewardFileNotFoundError" | "RewardFileEmptyError" => {
            "评分脚本没有写出有效分数，请核对依赖、结果文件和脚本"
        }
        "BuildError" | "DockerBuildError" => "环境构建失败，请检查依赖下载与 Docker 构建日志",
        "CancelledError" => "容器任务已中断，请重新运行",
        _ => "试验运行异常，请检查容器、依赖、脚本及模型服务",
    };
    ApiError::new("HARBOR_TRIAL_FAILED", message)
}

fn trial_agent(stage: &str) -> Option<&'static str> {
    match stage {
        "oracle" => Some("oracle"),
        "nop" => Some("nop"),
        "wrong" => Some(WRONG),
        "evaluation" => Some(EVALUATOR),
        _ => None,
    }
}

/// Harbor 可能在子进程报错后仍输出 0 分并以成功退出码结束。
pub fn parse_trial(
    job: &Value,
    trial: &Value,
    name: &str,
    stage: &str,
    model: Option<&str>,
) -> Result<HarborTrial, ApiError> {
    let config = &trial["config"];
    let agent = trial_agent(stage).ok_or_else(invalid)?;
    let expected = if agent == WRONG {
        "wrong-amount"
    } else {
        agent
    };
    let stats = &job["stats"];
    if job["id"].as_str().is_none_or(str::is_empty)
        || job["id"] != config["job_id"]
        || job["n_total_trials"] != 1
        || !job["finished_at"].as_str().is_some_and(|s| {
            s.parse::<chrono::NaiveDateTime>().is_ok() || s.parse::<DateTime<Utc>>().is_ok()
        })
        || stats["n_completed_trials"] != 1
        || stats["n_retries"] != 0
        || config["trials_dir"] != format!("/job/jobs/{stage}")
        || config["trial_name"] != name
        || trial["trial_name"] != name
        || trial["task_name"] != NAME
        || trial["task_id"]["path"] != NAME
        || config["agent"]["name"] != agent
        || trial["agent_info"]["name"] != expected
        || trial["verifier_environment_mode"] != "separate"
    {
        return Err(invalid());
    }
    if trial.get("exception_info").ok_or_else(invalid)?.is_object() {
        return Err(trial_error(&trial["exception_info"]));
    }
    if !trial["exception_info"].is_null()
        || stats["n_errored_trials"] != 0
        || stats["n_cancelled_trials"] != 0
        || trial["reward_valid"] != true
    {
        return Err(invalid());
    }
    if let Some(model) = model {
        let info = &trial["agent_info"]["model_info"];
        if info["name"] != model
            || info["provider"] != "openai"
            || config["agent"]["model_name"] != format!("openai/{model}")
            || config["agent"]["model_api_key_name"] != "TL_EVALUATION"
        {
            return Err(invalid());
        }
    }
    let time = |key: &str| {
        trial[key]
            .as_str()
            .and_then(|v| v.parse::<DateTime<Utc>>().ok())
            .ok_or_else(invalid)
    };
    let duration_ms = (time("finished_at")? - time("started_at")?)
        .num_milliseconds()
        .try_into()
        .map_err(|_| invalid())?;
    let reward = match trial["verifier_result"]["rewards"]["reward"].as_f64() {
        Some(0.0) => 0,
        Some(1.0) => 1,
        _ => return Err(invalid()),
    };
    let usage = &trial["agent_result"];
    Ok(HarborTrial {
        agent: expected.into(),
        trial_name: name.into(),
        reward,
        input_tokens: usage["n_input_tokens"].as_u64(),
        output_tokens: usage["n_output_tokens"].as_u64(),
        duration_ms,
    })
}

fn json(path: &Path) -> Result<Value, ApiError> {
    check_local_path(path)?;
    let file = File::open(path).map_err(|_| invalid())?;
    if file.metadata().map_err(io_error)?.len() > 8_388_608 {
        return Err(invalid());
    }
    serde_json::from_reader(file).map_err(|_| invalid())
}

fn trial_dirs(dir: &Path) -> Result<Vec<String>, ApiError> {
    check_local_path(dir)?;
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(|_| invalid())? {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name().into_string().map_err(|_| invalid())?;
        if let Some(suffix) = name.strip_prefix("sales-summary__") {
            if suffix.is_empty()
                || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                || !entry.file_type().map_err(io_error)?.is_dir()
            {
                return Err(invalid());
            }
            names.push(name);
        }
    }
    Ok(names)
}

impl HarborRun {
    fn read_trial(&self) -> Result<HarborTrial, ApiError> {
        let job = self.directory.join("jobs").join(&self.stage);
        let data = json(&job.join("result.json"))?;
        let names = trial_dirs(&job)?;
        let [name] = names.as_slice() else {
            return Err(invalid());
        };
        let trial = json(&job.join(name).join("result.json"))?;
        parse_trial(&data, &trial, name, &self.stage, self.model.as_deref())
    }
    fn save(&self) -> Result<(), ApiError> {
        save_record(&self.directory.join("run.json"), self)
    }
    fn container(&self) -> String {
        format!("traceledger-{}", self.job_id)
    }
    fn check_current(&self, home: &Path) -> Result<(), ApiError> {
        if self.directory.join("cancel").exists() {
            return Err(cancelled());
        }
        let _guard = lock_task(home, &self.task_id)?;
        let task = load_unlocked(home, &self.task_id)?;
        tasks::current(home, &task, &self.digest)
            .map_err(|_| changed())?
            .verify(&self.directory.join(NAME))
    }
    fn cleanup(&self) {
        let name = self.container();
        let _ = control(&["stop", "--signal", "SIGINT", "--timeout", "8", &name]);
        let _ = control(&["rm", "--force", &name]);
        // 只按本次 trial 精确生成的 Compose project 标签清理。
        for trial in trial_dirs(&self.directory.join("jobs").join(&self.stage)).unwrap_or_default()
        {
            for suffix in ["__env", "__verifier__trial"] {
                let label = format!(
                    "label=com.docker.compose.project={}{suffix}",
                    trial.to_lowercase()
                );
                if let Ok(ids) = control(&["ps", "-aq", "--filter", &label]) {
                    for id in ids.lines() {
                        let _ = control(&["rm", "-fv", id]);
                    }
                }
                for resource in ["network", "volume"] {
                    if let Ok(ids) = control(&[resource, "ls", "-q", "--filter", &label]) {
                        for id in ids.lines() {
                            let _ = control(&[resource, "rm", "--", id]);
                        }
                    }
                }
            }
        }
    }
}

fn history(home: &Path, id: &str) -> Result<Vec<HarborRun>, ApiError> {
    let records = root(home, id).join("runs");
    check_local_path(&records)?;
    if !records.try_exists().map_err(io_error)? {
        return Ok(vec![]);
    }
    let mut runs = Vec::new();
    for entry in fs::read_dir(&records).map_err(io_error)? {
        let dir = entry.map_err(io_error)?.path();
        let path = dir.join("run.json");
        check_local_path(&path)?;
        if !path.try_exists().map_err(io_error)? {
            continue;
        }
        let mut run: HarborRun = serde_json::from_value(json(&path)?).map_err(io_error)?;
        if run.task_id != id
            || !Uuid::try_parse(&run.job_id).is_ok_and(|u| u.to_string() == run.job_id)
            || records.join(&run.job_id) != dir
            || (run.stage != "lint" && trial_agent(&run.stage).is_none())
        {
            return Err(invalid());
        }
        run.directory = dir;
        if run.status == HarborStatus::Running {
            // 运行线程持有锁至最终记录落盘。重启可识别遗留作业，不复用旧结果。
            let guard = File::open(run.directory.join("active")).map_err(io_error)?;
            if guard.try_lock().is_ok() {
                run.cleanup();
                run.status = HarborStatus::Failed;
                run.error = Some(ApiError::new(
                    "HARBOR_INTERRUPTED",
                    "上一次运行意外中断，请重新运行",
                ));
                run.save()?;
            }
        }
        runs.push(run);
    }
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_at));
    Ok(runs)
}

pub fn get_harbor_result(home: &Path, task_id: &str) -> Result<Vec<HarborRun>, ApiError> {
    let _guard = lock_task(home, task_id)?;
    let mut runs = history(home, task_id)?;
    if runs.iter().any(|r| r.status == HarborStatus::Passed) {
        let image = installed_image();
        let task = load_unlocked(home, task_id)?;
        let current =
            tasks::get_digest(home, task_id)?.and_then(|d| tasks::current(home, &task, &d).ok());
        for run in &mut runs {
            if run.status == HarborStatus::Passed
                && (run.image != image
                    || run.version != VERSION
                    || current.as_ref().is_none_or(|d| d.digest != run.digest))
            {
                run.status = HarborStatus::Stale;
            }
        }
    }
    Ok(runs)
}

pub(crate) fn check_delete(home: &Path, id: &str) -> Result<(), ApiError> {
    if history(home, id)?
        .iter()
        .any(|r| r.status == HarborStatus::Running)
    {
        return Err(active());
    }
    Ok(())
}

fn passed(runs: &[HarborRun], digest: &str, image: &str) -> bool {
    runs.iter().find(|r| !r.evaluation).is_some_and(|r| {
        r.status == HarborStatus::Passed
            && r.digest == digest
            && r.version == VERSION
            && r.image == image
            && r.trials.iter().map(|t| (t.agent.as_str(), t.reward)).eq([
                ("oracle", 1),
                ("nop", 0),
                ("wrong-amount", 0),
            ])
    })
}

pub(crate) fn validated(home: &Path, id: &str, digest: &str) -> Result<bool, ApiError> {
    let records = history(home, id)?;
    Ok(!records.is_empty() && passed(&records, digest, &installed_image()))
}

pub fn cancel_harbor_check(
    home: &Path,
    task_id: &str,
    job_id: &str,
) -> Result<HarborRun, ApiError> {
    let _guard = lock_task(home, task_id)?;
    let run = history(home, task_id)?
        .into_iter()
        .find(|run| run.job_id == job_id)
        .ok_or_else(invalid)?;
    if run.status == HarborStatus::Running {
        save_record(&run.directory.join("cancel"), &true)?;
    }
    Ok(run)
}

#[derive(Clone)]
struct Evaluation {
    request: HarborEvaluation,
    store: ModelStore,
    destination: String,
}

impl Evaluation {
    fn authorize(
        store: &ModelStore,
        request: &HarborEvaluation,
        task: &crate::Task,
    ) -> Result<String, ApiError> {
        if request.agent_id != EVALUATOR
            || request.model.is_empty()
            || !request
                .model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        {
            return Err(denied());
        }
        store.with_settings(|settings, resolve| {
            let service = settings.authorize(
                &request.service_id,
                request.service_version,
                &request.model,
                Some(&request.credential_id),
                Purpose::Evaluate,
                task.model_policy,
            )?;
            if service.protocol != Protocol::Openai
                || !settings.credentials.iter().any(|c| {
                    c.credential_id == request.credential_id && c.purposes == [Purpose::Evaluate]
                })
            {
                return Err(denied());
            }
            let secret = resolve(service, &request.credential_id)?;
            if service.destination.contains(secret.as_str())
                || request.model.contains(secret.as_str())
            {
                return Err(denied());
            }
            Ok(service.destination.clone())
        })
    }
    fn forward(&self, home: &Path, run: &HarborRun, body: &str) -> Result<Value, ApiError> {
        run.check_current(home)?;
        let req = &self.request;
        let key = {
            let _guard = lock_task(home, &req.task_id)?;
            let task = load_unlocked(home, &req.task_id)?;
            self.store.with_settings(|settings, resolve| {
                let service = settings.authorize(
                    &req.service_id,
                    req.service_version,
                    &req.model,
                    Some(&req.credential_id),
                    Purpose::Evaluate,
                    task.model_policy,
                )?;
                if service.destination != self.destination || service.protocol != Protocol::Openai {
                    return Err(denied());
                }
                resolve(service, &req.credential_id)
            })?
        };
        HttpSender::new(Duration::from_secs(60))
            .evaluation_chat(&self.destination, &req.model, body, key.as_str())
            .map_err(|_| {
                ApiError::new(
                    "HARBOR_MODEL_FAILED",
                    "本次评测服务请求失败或模型返回的标识不符，请核对端点和授权",
                )
            })
    }
}

fn relay(
    home: &Path,
    run: &HarborRun,
    eval: &Evaluation,
    mut output: impl Write,
    input: impl Read,
) -> Result<(), ApiError> {
    let mut reader = BufReader::new(input);
    for turn in 0..=12 {
        let mut line = String::new();
        let len = reader
            .by_ref()
            .take(1_048_577)
            .read_line(&mut line)
            .map_err(io_error)?;
        if len == 0 {
            return if turn > 0 { Ok(()) } else { Err(failed()) };
        }
        if len > 1_048_576 || turn == 12 {
            return Err(denied());
        }
        let response = eval.forward(home, run, &line)?;
        serde_json::to_writer(&mut output, &response).map_err(io_error)?;
        output.write_all(b"\n").map_err(io_error)?;
        output.flush().map_err(io_error)?;
    }
    Err(failed())
}

fn run_stage(
    home: &Path,
    run: &HarborRun,
    draft: &HarborTask,
    eval: Option<&Evaluation>,
) -> Result<(), ApiError> {
    run.check_current(home)?;
    let mut cmd = docker()?;
    let config = tempfile::tempdir().map_err(io_error)?;
    cmd.env("DOCKER_CONFIG", config.path())
        .current_dir(&run.directory);
    let dir = run
        .directory
        .to_str()
        .filter(|p| !p.contains([',', '"']))
        .ok_or_else(|| ApiError::new("HARBOR_PATH", "请将应用数据放在不含逗号的本机路径"))?;
    let mount = format!(
        "type=bind,source={},target=/job",
        dir.replace('\\', "/").trim_start_matches("//?/")
    );
    cmd.args([
        "run",
        "--rm",
        "--pull=never",
        "--name",
        &run.container(),
        "--network",
        "none",
        "--cpus",
        "2",
        "--memory",
        "2g",
        "--pids-limit",
        "256",
        "--mount",
        &mount,
        "--env",
        "HARBOR_TELEMETRY=0",
        "--workdir",
        "/job",
    ]);
    if run.stage != "lint" {
        cmd.args(["--mount", SOCKET]);
    }
    if run.stage == "wrong" {
        cmd.args(["--env", &format!("TL_OUTPUT_NAME={}", draft.output_name)]);
    }
    if eval.is_some() {
        cmd.arg("-i").stdin(Stdio::piped()).stdout(Stdio::piped());
    }
    cmd.arg(&run.image);
    let lint = tempfile::tempfile().map_err(io_error)?;
    if let Some(agent) = trial_agent(&run.stage) {
        if let Some(e) = eval {
            cmd.args([
                "python",
                "/opt/traceledger/evaluate.py",
                "--model",
                &format!("openai/{}", e.request.model),
            ]);
        } else {
            cmd.args(["harbor", "run"]);
        }
        cmd.args([
            "--path",
            "./sales-summary",
            "--agent",
            agent,
            "--env",
            "docker",
            "--jobs-dir",
            "/job/jobs",
            "--job-name",
            &run.stage,
            "--max-retries",
            "0",
        ]);
    } else {
        cmd.args(["harbor", "lint", "./sales-summary", "--json"])
            .stdout(lint.try_clone().map_err(io_error)?);
    }
    let mut child = cmd.spawn().map_err(|_| unavailable())?;
    let mut pipe = if let Some(e) = eval {
        let writer = child.stdin.take().ok_or_else(failed)?;
        let reader = child.stdout.take().ok_or_else(failed)?;
        let home = home.to_owned();
        let run = run.clone();
        let evaluator = e.clone();
        Some(thread::spawn(move || {
            relay(&home, &run, &evaluator, writer, reader)
        }))
    } else {
        None
    };
    let limit = Duration::from_secs(if run.stage == "lint" { 90 } else { 1050 });
    let start = Instant::now();
    let mut last = Instant::now();
    let result = (|| loop {
        if start.elapsed() > limit {
            return Err(timeout());
        }
        if run.directory.join("cancel").exists() {
            return Err(cancelled());
        }
        if last.elapsed() > Duration::from_secs(2) {
            run.check_current(home)?;
            last = Instant::now();
        }
        if pipe.as_ref().is_some_and(|handle| handle.is_finished()) {
            pipe.take().unwrap().join().map_err(|_| failed())??;
        }
        if let Some(status) = child.try_wait().map_err(io_error)? {
            if let Some(pipe) = pipe.take() {
                pipe.join().map_err(|_| failed())??;
            }
            if !status.success() {
                return Err(failed());
            }
            if run.stage == "lint" {
                use std::io::Seek;
                let mut file = lint;
                file.rewind().map_err(io_error)?;
                let issues: Value =
                    serde_json::from_reader(file.take(262144)).map_err(|_| failed())?;
                if !issues.as_array().is_some_and(|a| a.is_empty()) {
                    return Err(ApiError::new(
                        "HARBOR_LINT",
                        "静态检查发现问题，请核对说明、脚本和目录结构",
                    ));
                }
            }
            return run.check_current(home);
        }
        thread::sleep(Duration::from_millis(150));
    })();
    if result.is_err() {
        run.cleanup();
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn execute(
    home: &Path,
    run: &mut HarborRun,
    draft: &HarborTask,
    eval: Option<&Evaluation>,
) -> Result<(), ApiError> {
    let stages: &[&str] = if run.evaluation {
        &["evaluation"]
    } else {
        &["lint", "oracle", "nop", "wrong"]
    };
    for stage in stages {
        run.stage = stage.to_string();
        run.duration_ms = (Utc::now() - run.started_at).num_milliseconds().max(0) as u64;
        {
            let _guard = lock_task(home, &run.task_id)?;
            run.save().map_err(|e| e.with_detail("保存阶段进度"))?;
        }
        run_stage(home, run, draft, eval)?;
        if *stage != "lint" {
            let trial = run.read_trial()?;
            let valid = run.evaluation || trial.reward == u8::from(*stage == "oracle");
            run.trials.push(trial);
            if !valid {
                return Err(ApiError::new(
                    "HARBOR_CONTROL_FAILED",
                    "对照分数未达预期，请核对参考解法和独立评分规则",
                ));
            }
        }
    }
    if installed_image() != run.image {
        return Err(changed());
    }
    Ok(())
}

fn start(
    home: &Path,
    id: &str,
    digest: &str,
    image: &str,
    evaluation: Option<(&ModelStore, HarborEvaluation)>,
) -> Result<HarborRun, ApiError> {
    let activity = ActiveRun::begin();
    let _guard = lock_task(home, id)?;
    let task = load_unlocked(home, id)?;
    let eval = if let Some((store, request)) = evaluation {
        let destination = Evaluation::authorize(store, &request, &task)?;
        Some(Evaluation {
            store: store.clone(),
            request,
            destination,
        })
    } else {
        None
    };
    let records = history(home, id)?;
    if records.iter().any(|r| r.status == HarborStatus::Running) {
        return Err(active());
    }
    let draft = tasks::current(home, &task, digest)?;
    if eval.is_some() && !passed(&records, digest, image) {
        return Err(ApiError::new(
            "HARBOR_UNVERIFIED",
            "请先在当前运行器验证这个版本的任务",
        ));
    }
    let probe = probe_harbor();
    if !probe.available {
        return Err(ApiError::new(
            "HARBOR_UNAVAILABLE",
            probe.reason.unwrap_or_default(),
        ));
    }
    if probe.image != image {
        return Err(changed());
    }
    let job_id = Uuid::new_v4().to_string();
    let runs = root(home, id).join("runs");
    fs::create_dir_all(&runs).map_err(io_error)?;
    let directory = runs.join(&job_id);
    fs::create_dir(&directory).map_err(io_error)?;
    draft.freeze(&directory.join(NAME))?;
    let guard = File::create_new(directory.join("active")).map_err(io_error)?;
    guard.try_lock().map_err(io_error)?;
    let run = HarborRun {
        task_id: id.into(),
        job_id,
        version: probe.version,
        image: probe.image,
        digest: digest.into(),
        started_at: Utc::now(),
        duration_ms: 0,
        directory,
        stage: if eval.is_some() { "evaluation" } else { "lint" }.into(),
        status: HarborStatus::Running,
        evaluation: eval.is_some(),
        model: eval.as_ref().map(|e| e.request.model.clone()),
        destination: eval.as_ref().map(|e| e.destination.clone()),
        trials: vec![],
        error: None,
    };
    run.save()?;
    let mut job = run.clone();
    let home = home.to_owned();
    thread::Builder::new()
        .name("harbor".into())
        .spawn(move || {
            let start = Instant::now();
            let mut outcome = execute(&home, &mut job, &draft, eval.as_ref());
            let Ok(_guard) = lock_task(&home, &job.task_id) else {
                return;
            };
            if job.directory.join("cancel").exists() {
                outcome = Err(cancelled());
            } else if load_unlocked(&home, &job.task_id)
                .and_then(|task| tasks::current(&home, &task, &job.digest))
                .is_err()
            {
                outcome = Err(changed());
            }
            job.duration_ms = start.elapsed().as_millis() as u64;
            job.error = outcome.err();
            job.status = match job.error.as_ref().map(|error| error.code.as_str()) {
                None => HarborStatus::Passed,
                Some("CANCELLED") => HarborStatus::Cancelled,
                Some("HARBOR_CHANGED") => HarborStatus::Stale,
                Some(_) => HarborStatus::Failed,
            };
            let _ = job.save();
            drop(guard);
            drop(activity);
        })
        .map_err(io_error)?;
    Ok(run)
}

pub fn start_harbor_check(
    home: &Path,
    task_id: &str,
    digest: &str,
    image: &str,
) -> Result<HarborRun, ApiError> {
    start(home, task_id, digest, image, None)
}

pub fn start_harbor_evaluation(
    home: &Path,
    models: &ModelStore,
    request: HarborEvaluation,
) -> Result<HarborRun, ApiError> {
    let id = request.task_id.clone();
    let digest = request.digest.clone();
    let image = request.image.clone();
    start(home, &id, &digest, &image, Some((models, request)))
}
