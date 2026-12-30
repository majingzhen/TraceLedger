//! 会话关联、原生 JSONL 资格和归档。回读只针对本次 CLI 回报的 thread_id。
use crate::{
    agent_launch::CODEX_VERSION, material_review::digest, tasks::check_local_path, ApiError,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tl_ir::Profile;
use tl_pack::delivery::{self as pack, FileSpec};
use tl_redact::{
    detectors::{BusinessDetector, CredentialDetector, PiiDetector},
    DetectCtx, Detector, RuleSet,
};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub candidate_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeTrace {
    pub name: String,
    pub session_id: String,
    pub model: String,
    pub size: u64,
    pub sha256: String,
    pub warnings: Vec<String>,
    #[serde(skip_deserializing, default)]
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Observation {
    pub relative: PathBuf,
    size: u64,
    sha256: String,
    modified: std::time::SystemTime,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Inventory {
    before: Vec<PathBuf>,
    pub session_id: String,
    after: Vec<Observation>,
    stable_since: Option<DateTime<Utc>>,
    pub selected: Option<PathBuf>,
}

pub(crate) fn blocked(reason: &str) -> ApiError {
    ApiError::new(
        "NATIVE_TRACE_BLOCKED",
        format!("{reason}。请核对正式需求、输入与环境后重新采集完整会话"),
    )
}
fn unavailable() -> ApiError {
    blocked("原生会话缺失或内容已改变")
}
fn invalid() -> ApiError {
    blocked("缺少本次运行的会话、任务或模型证据")
}

fn paths(dir: &Path) -> Result<Vec<PathBuf>, ApiError> {
    let sessions = dir.join("cli/sessions");
    check_local_path(&sessions)?;
    let mut files = Vec::new();
    if !sessions.try_exists().map_err(|_| unavailable())? {
        return Ok(files);
    }
    let mut pending = vec![sessions.clone()];
    while let Some(folder) = pending.pop() {
        for e in fs::read_dir(folder).map_err(|_| unavailable())? {
            let item = e.map_err(|_| unavailable())?;
            let path = item.path();
            check_local_path(&path).map_err(|_| unavailable())?;
            let kind = item.file_type().map_err(|_| unavailable())?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                files.push(
                    path.strip_prefix(&sessions)
                        .map_err(|_| invalid())?
                        .to_owned(),
                );
            }
        }
    }
    files.sort();
    Ok(files)
}

pub(crate) fn thread_id(dir: &Path) -> Result<String, ApiError> {
    let path = dir.join("cli/exec.events");
    check_local_path(&path).map_err(|_| invalid())?;
    let events = fs::read_to_string(path).map_err(|_| invalid())?;
    let mut id = None;
    let mut complete = false;
    for line in events.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match event["type"].as_str() {
            Some("thread.started") if id.is_none() => {
                let text = event["thread_id"].as_str().ok_or_else(invalid)?;
                if !Uuid::try_parse(text).is_ok_and(|u| u.to_string() == text) {
                    return Err(invalid());
                }
                id = Some(text.to_owned());
            }
            Some("turn.completed") if id.is_some() && !complete => complete = true,
            Some("thread.started" | "turn.failed" | "turn.completed" | "error") => {
                return Err(invalid())
            }
            _ => (),
        }
    }
    id.filter(|_| complete).ok_or_else(invalid)
}

fn observe(dir: &Path, relative: PathBuf) -> Result<Observation, ApiError> {
    let path = dir.join("cli/sessions").join(&relative);
    check_local_path(&path).map_err(|_| unavailable())?;
    let metadata = fs::metadata(&path).map_err(|_| unavailable())?;
    let bytes = fs::read(&path).map_err(|_| unavailable())?;
    Ok(Observation {
        relative,
        size: bytes.len() as u64,
        sha256: digest(&bytes),
        modified: metadata.modified().map_err(|_| unavailable())?,
    })
}

impl Inventory {
    pub(crate) fn before(dir: &Path) -> Result<Self, ApiError> {
        Ok(Self {
            before: paths(dir)?,
            ..Self::default()
        })
    }
    fn candidates(&self, dir: &Path) -> Result<Vec<Observation>, ApiError> {
        let suffix = format!("-{}.jsonl", self.session_id);
        paths(dir)?
            .into_iter()
            .filter(|path| {
                !self.before.contains(path)
                    && path
                        .file_name()
                        .and_then(|v| v.to_str())
                        .is_some_and(|name| {
                            name.starts_with("rollout-")
                                && name.ends_with(&suffix)
                                && pack::safe_name(name)
                        })
            })
            .map(|p| observe(dir, p))
            .collect()
    }
    /// 进程结束后跨轮询比较完整文件集合、mtime、字节数和摘要。变化时重新等待。
    pub(crate) fn collect(
        &mut self,
        dir: &Path,
        choose: Option<&str>,
        options: &mut Vec<Candidate>,
    ) -> Result<bool, ApiError> {
        let current = self.candidates(dir)?;
        let now = Utc::now();
        if current != self.after || self.stable_since.is_none() {
            self.stable_since = Some(now);
            self.after = current;
            self.selected = None;
            options.clear();
            return Ok(false);
        }
        let elapsed = now - self.stable_since.ok_or_else(invalid)?;
        if elapsed.num_milliseconds() < 600 {
            return Ok(false);
        }
        if self.after.is_empty() {
            if elapsed.num_seconds() < 2 {
                return Ok(false);
            }
            return Err(unavailable());
        }
        if self.after.len() == 1 {
            self.selected = Some(self.after[0].relative.clone());
        } else {
            if options.is_empty() {
                *options = self
                    .after
                    .iter()
                    .map(|p| Candidate {
                        candidate_id: Uuid::new_v4().to_string(),
                        name: p.relative.to_string_lossy().into_owned(),
                    })
                    .collect();
            }
            let Some(id) = choose else {
                return Ok(false);
            };
            let index = options
                .iter()
                .position(|c| c.candidate_id == id)
                .ok_or_else(invalid)?;
            self.selected = Some(self.after.get(index).ok_or_else(invalid)?.relative.clone());
        }
        options.clear();
        Ok(true)
    }
    fn original(&self, dir: &Path) -> Result<(&Observation, PathBuf), ApiError> {
        let selected = self.selected.as_ref().ok_or_else(invalid)?;
        let original = self
            .after
            .iter()
            .find(|item| &item.relative == selected)
            .ok_or_else(invalid)?;
        if self.candidates(dir)? != self.after || thread_id(dir)? != self.session_id {
            return Err(unavailable());
        }
        Ok((original, dir.join("cli/sessions").join(selected)))
    }
}

// 仅保存本次运行加盐的校验值，以便重启后仍可识别出现在任意字段的执行凭据。
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct KeyCheck {
    salt: String,
    len: usize,
    value: [u8; 32],
}
impl KeyCheck {
    pub(crate) fn new(id: &str, key: &str) -> Self {
        let value = Sha256::new()
            .chain_update(id)
            .chain_update(key)
            .finalize()
            .into();
        Self {
            salt: id.into(),
            len: key.len(),
            value,
        }
    }
    pub(crate) fn leaked(&self, text: &str) -> bool {
        if self.len == 0 {
            return true;
        }
        // M2 只接受可打印 ASCII。解析后的字符串也检查，覆盖 JSON 转义及嵌入式凭据。
        let prefix = Sha256::new().chain_update(&self.salt);
        text.as_bytes()
            .split(|b| !b.is_ascii_graphic())
            .any(|bytes| {
                bytes
                    .windows(self.len)
                    .any(|window| prefix.clone().chain_update(window).finalize()[..] == self.value)
            })
    }
}

fn scan_value(value: &Value, ctx: &DetectCtx, key: &KeyCheck) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(field, v)| {
            let sensitive = matches!(
                field.to_ascii_lowercase().as_str(),
                "api_key"
                    | "apikey"
                    | "password"
                    | "access_token"
                    | "authorization"
                    | "token"
                    | "secret"
                    | "private_key"
                    | "tl_capture_key"
            );
            key.leaked(field)
                || (sensitive && v.as_str().is_some_and(|s| !s.trim().is_empty()))
                || scan_value(v, ctx, key)
        }),
        Value::Array(items) => items.iter().any(|item| scan_value(item, ctx, key)),
        Value::String(text) => {
            key.leaked(text)
                || !CredentialDetector.detect(text, ctx).is_empty()
                || !PiiDetector.detect(text, ctx).is_empty()
                || !BusinessDetector.detect(text, ctx).is_empty()
        }
        _ => false,
    }
}

pub(crate) struct Expected<'a> {
    pub workspace: &'a Path,
    pub model: &'a str,
    pub instruction: &'a str,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub key: &'a KeyCheck,
}

fn matching_cwd(value: &Value, workspace: &Path) -> bool {
    value.as_str().is_some_and(|s| {
        Path::new(s) == workspace || fs::canonicalize(workspace).is_ok_and(|w| Path::new(s) == w)
    })
}
fn text(payload: &Value) -> Option<&str> {
    let blocks = payload["content"].as_array()?;
    if blocks.len() != 1 {
        return None;
    }
    blocks[0]["text"].as_str()
}
pub(crate) fn validate(
    home: &Path,
    content: &str,
    id: &str,
    expected: &Expected<'_>,
) -> Result<Vec<String>, ApiError> {
    let rules = RuleSet::builtin().map_err(|_| invalid())?;
    let lex = crate::load_active_lexicon(home)
        .map_err(|_| invalid())?
        .lexicon;
    let ctx = DetectCtx::new(&rules, &lex, Profile::Annotation);
    let mut meta = false;
    let mut turn = None;
    let mut model = false;
    let mut user = false;
    let mut request = false;
    let mut complete = false;
    let mut assistant = false;
    let mut warnings = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let number = index + 1;
        let fail = |reason: &str| blocked(&format!("第 {number} 行{reason}"));
        let row: Value = serde_json::from_str(line).map_err(|_| fail("格式损坏或写入不完整"))?;
        if !CredentialDetector.detect(line, &ctx).is_empty()
            || !PiiDetector.detect(line, &ctx).is_empty()
            || !BusinessDetector.detect(line, &ctx).is_empty()
            || scan_value(&row, &ctx, expected.key)
        {
            return Err(fail("检出凭据、业务词或个人敏感信息"));
        }
        let kind = row["type"].as_str().ok_or_else(|| fail("缺少原生事件"))?;
        let p = &row["payload"];
        let event = p["type"].as_str().unwrap_or_default();
        if matches!(kind, "user_message" | "UserMessage")
            || event == "UserMessage"
            || p["item"]["type"] == "user_message"
        {
            return Err(fail("夹杂无法核实的用户消息"));
        }
        let timestamp = row["timestamp"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .ok_or_else(|| fail("缺少原生时间"))?;
        if timestamp < expected.start - chrono::Duration::seconds(1)
            || timestamp > expected.end + chrono::Duration::seconds(1)
            || !p.is_object()
            || complete
            || (index == 0 && kind != "session_meta")
        {
            return Err(fail("不属于本次执行或会话已结束"));
        }
        if p.get("thread_id").is_some_and(|s| s != id)
            || p.get("session_id").is_some_and(|s| s != id)
            || p.get("model").is_some_and(|m| m != expected.model)
        {
            return Err(fail("会话或实际模型与指定配置不符"));
        }
        if let Some(prior) = &turn {
            if p.get("turn_id").is_some_and(|t| t != prior) {
                return Err(fail("混入另一轮任务"));
            }
        }
        match (kind, event) {
            ("session_meta", _) => {
                if meta
                    || p["id"] != id
                    || p["source"] != "exec"
                    || p["cli_version"] != CODEX_VERSION
                    || p["model_provider"] != "traceledger"
                    || !matching_cwd(&p["cwd"], expected.workspace)
                {
                    return Err(fail("客户端、工作目录或新会话标识不符"));
                }
                meta = true;
                warnings.push(format!(
                    "第 {number} 行等位置包含运行目录，请核对本机路径与身份信息。"
                ));
            }
            ("event_msg", "task_started") => {
                if turn.is_some() || p["turn_id"].as_str().is_none_or(str::is_empty) {
                    return Err(fail("混入其他任务或缺少轮次标识"));
                }
                turn = Some(p["turn_id"].clone());
            }
            ("turn_context", _) => {
                if !matches!(
                    p["sandbox_policy"]["type"].as_str(),
                    Some("workspace-write" | "read-only")
                ) || p["approval_policy"] != "never"
                    || p["model"] != expected.model
                    || !matching_cwd(&p["cwd"], expected.workspace)
                    || turn.as_ref() != Some(&p["turn_id"])
                {
                    return Err(fail("实际模型、轮次或运行目录不符"));
                }
                if p["sandbox_policy"]["type"] == "read-only" {
                    warnings
                        .push("客户端报告本轮为只读沙箱，请核对最终回复与实际写入文件。".into());
                }
                model = true;
            }
            ("event_msg", "thread_settings_applied") => {
                let settings = &p["thread_settings"];
                if settings["model"] != expected.model
                    || settings["model_provider_id"] != "traceledger"
                    || !matching_cwd(&settings["cwd"], expected.workspace)
                {
                    return Err(fail("会话实际运行配置不符"));
                }
            }
            ("response_item", "message") if p["role"] == "user" => {
                let body = text(p).ok_or_else(|| fail("用户消息内容无法核对"))?;
                let context = body.starts_with("<environment_context>")
                    && body.ends_with("</environment_context>")
                    && p["internal_chat_message_metadata_passthrough"]["content_item_kinds"][0]
                        == "environments.environment_context";
                if !context || request {
                    if request || body != expected.instruction {
                        return Err(fail("包含正式需求之外的用户消息"));
                    }
                    request = true;
                }
            }
            ("event_msg", "item_started") if p["item"]["type"] == "UserMessage" => {
                if user || text(&p["item"]) != Some(expected.instruction) || p["thread_id"] != id {
                    return Err(fail("出现额外用户消息"));
                }
            }
            ("event_msg", "item_completed") if p["item"]["type"] == "UserMessage" => {
                if !request
                    || user
                    || text(&p["item"]) != Some(expected.instruction)
                    || p["thread_id"] != id
                {
                    return Err(fail("正式需求或任务轮次不符"));
                }
                user = true;
            }
            ("response_item", "message") if p["role"] == "assistant" => {
                if !user
                    || !p["content"].as_array().is_some_and(|items| {
                        items.iter().any(|item| {
                            item["type"] == "output_text"
                                && item["text"].as_str().is_some_and(|t| !t.trim().is_empty())
                        })
                    })
                {
                    return Err(fail("助手回复缺失或轮次不符"));
                }
                assistant = true;
            }
            ("event_msg", "task_complete") => {
                if !user || !assistant || turn.as_ref() != Some(&p["turn_id"]) {
                    return Err(fail("缺少对应的执行结果"));
                }
                complete = true;
            }
            ("event_msg", "user_message" | "turn_aborted" | "task_failed") => {
                return Err(fail("出现额外任务或异常终止"))
            }
            _ => (),
        }
    }
    if !meta || !model || !complete {
        return Err(invalid());
    }
    Ok(warnings)
}

pub(crate) fn archive(
    dir: &Path,
    inventory: &Inventory,
    expected: &Expected<'_>,
) -> Result<NativeTrace, ApiError> {
    let (observed, src) = inventory.original(dir)?;
    let content = fs::read_to_string(&src).map_err(|_| unavailable())?;
    if digest(content.as_bytes()) != observed.sha256 {
        return Err(unavailable());
    }
    let warnings = validate(
        dir.ancestors().nth(3).ok_or_else(invalid)?,
        &content,
        &inventory.session_id,
        expected,
    )?;
    let name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)?
        .to_owned();
    let trace = NativeTrace {
        name,
        session_id: inventory.session_id.clone(),
        model: expected.model.to_string(),
        size: observed.size,
        sha256: observed.sha256.clone(),
        warnings,
        content,
    };
    let folder = dir.join("archive");
    check_local_path(&folder)?;
    fs::create_dir_all(&folder).map_err(|_| unavailable())?;
    let path = folder.join(&trace.name);
    check_local_path(&path)?;
    if !path.try_exists().map_err(|_| unavailable())? {
        let mut tmp = tempfile::NamedTempFile::new_in(&folder).map_err(|_| unavailable())?;
        tmp.write_all(trace.content.as_bytes())
            .map_err(|_| unavailable())?;
        tmp.as_file().sync_all().map_err(|_| unavailable())?;
        let file = tmp.persist_noclobber(&path).map_err(|_| unavailable())?;
        let mut permissions = file.metadata().map_err(|_| unavailable())?.permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions)
            .map_err(|_| unavailable())?;
    }
    verify(dir, inventory, &trace)?;
    Ok(trace)
}

pub(crate) fn verify(
    dir: &Path,
    inventory: &Inventory,
    trace: &NativeTrace,
) -> Result<(PathBuf, PathBuf), ApiError> {
    let (observed, src) = inventory.original(dir)?;
    if observed.sha256 != trace.sha256
        || observed.size != trace.size
        || trace.session_id != inventory.session_id
        || src.file_name().and_then(|s| s.to_str()) != Some(&trace.name)
    {
        return Err(unavailable());
    }
    let archive = dir.join("archive").join(&trace.name);
    check_local_path(&archive).map_err(|_| unavailable())?;
    if !fs::metadata(&archive)
        .map_err(|_| unavailable())?
        .permissions()
        .readonly()
    {
        return Err(unavailable());
    }
    let spec = FileSpec {
        path: trace.name.clone(),
        size: trace.size,
        sha256: trace.sha256.clone(),
    };
    pack::compare_native(&src, &archive, &spec, &|| false).map_err(|_: io::Error| unavailable())?;
    Ok((src, archive))
}
