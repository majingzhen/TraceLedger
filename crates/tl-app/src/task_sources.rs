//! 历史关联只记录可重验的步骤引用。磁盘上的文件仅代表当前版本。
use crate::{
    collector::{self, PathOccurrence},
    material_review::digest,
    tasks::{self, check_local_path},
    AdapterRegistry, ApiError, MaterialVersion, SessionEntry, SessionIndex, Task,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::Path,
};
use tl_ir::{RunIR, Step, StepKind};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub struct TraceLink {
    pub session_id: String,
    pub step_index: u32,
    pub source_digest: String,
    pub adapter_version: String,
    pub step_digest: String,
}
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkEdit {
    pub links: Vec<TraceLink>,
    pub parent_id: Option<String>,
    pub dependencies: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct SourceSession {
    pub session_id: String,
    pub title: String,
    pub cache_key: String,
    pub source_digest: Option<String>,
    pub problem: Option<String>,
    pub steps: Vec<SourceStep>,
}
#[derive(Debug, Serialize)]
pub struct SourceStep {
    pub link: TraceLink,
    pub turn: usize,
    pub kind: StepKind,
    pub text: Option<String>,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub ts: Option<chrono::DateTime<chrono::Utc>>,
    pub is_error: Option<bool>,
    pub files: Vec<SourceFile>,
}
#[derive(Debug, Clone, Serialize)]
pub struct SourceFile {
    pub path: String,
    pub path_key: Option<String>,
    pub write: bool,
    pub status: &'static str,
    pub sha256: Option<String>,
    pub mtime_ms: Option<i64>,
    pub matches: Vec<String>,
}
fn stale() -> ApiError {
    ApiError::new(
        "TRACE_STALE",
        "来源已更新或不可用，请重新选择历史步骤或手工补充材料",
    )
}
fn relation_error() -> ApiError {
    ApiError::new(
        "TASK_RELATION_INVALID",
        "关联任务已删除、重复或不可用，请重新选择",
    )
}

pub(crate) fn source_digest(entry: &SessionEntry, run: &RunIR) -> String {
    digest(
        &serde_json::to_vec(&(
            &entry.harness,
            &entry.id,
            &entry.cache_key,
            &entry.source_path,
            run,
        ))
        .expect("可序列化的会话"),
    )
}
fn link(entry: &SessionEntry, run: &RunIR, source: &str, step: &Step) -> TraceLink {
    TraceLink {
        session_id: entry.id.clone(),
        step_index: step.index,
        source_digest: source.into(),
        adapter_version: run.adapter_version.clone(),
        step_digest: digest(&serde_json::to_vec(step).expect("可序列化的步骤")),
    }
}
fn unique_entry<'a>(index: &'a SessionIndex, id: &str) -> Option<&'a SessionEntry> {
    let mut matching = index.sessions.iter().filter(|s| s.id == id);
    let entry = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(entry)
}
fn load(home: &Path, entry: &SessionEntry) -> Result<RunIR, ApiError> {
    if entry.status != "parsed" {
        return Err(stale());
    }
    let run =
        crate::load_run_for_entry(home, &AdapterRegistry::builtin(), entry).map_err(|_| stale())?;
    let mut indices = HashSet::new();
    if run.steps.iter().any(|step| !indices.insert(step.index)) {
        return Err(stale());
    }
    Ok(run)
}

// 证据仅检查本机普通文件。不可恢复历史版本时保留路径和名称线索。
fn file_evidence(item: &PathOccurrence, target: Option<&MaterialVersion>) -> SourceFile {
    let path = Path::new(&item.path);
    let resolved = item.resolved && path.is_absolute() && check_local_path(path).is_ok();
    let meta = if resolved {
        fs::metadata(path).ok().filter(|m| m.is_file())
    } else {
        None
    };
    let status = if !resolved {
        "unresolved"
    } else if meta.is_some() {
        "current"
    } else {
        "missing"
    };
    let mtime_ms = meta.as_ref().and_then(collector::mtime_ms);
    let mut matches = Vec::new();
    let mut sha256 = None;
    if let Some(target) = target {
        let key = |s: &str| collector::native_key(&collector::clean_native(s));
        if resolved && key(&item.path) == key(&target.source_path) {
            matches.push("path".into())
        }
        if path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| key(name) == key(&target.file_name))
        {
            matches.push("name".into())
        }
        if meta.is_some_and(|m| m.len() == target.size) && !tl_redact::files::is_secret_file(path) {
            sha256 = collector::sha256_file_stream(path).ok();
            if sha256.as_deref() == Some(&target.sha256) {
                matches.push("sha256".into())
            }
        }
    }
    SourceFile {
        path: item.path.clone(),
        path_key: resolved.then(|| collector::native_key(&item.path)),
        write: item.write,
        status,
        sha256,
        mtime_ms,
        matches,
    }
}

fn source_session(
    home: &Path,
    id: &str,
    entry: Option<&SessionEntry>,
    target: Option<&MaterialVersion>,
) -> SourceSession {
    let mut session = SourceSession {
        session_id: id.into(),
        title: entry.map_or(id, |e| &e.title).into(),
        cache_key: entry.map_or("", |e| &e.cache_key).into(),
        source_digest: None,
        problem: Some(stale().message),
        steps: vec![],
    };
    let Some(entry) = entry else { return session };
    if entry.status == "archived" {
        session.problem = Some("此会话是只读归档，请手工补充所需材料".into());
        return session;
    }
    let Ok(run) = load(home, entry) else {
        return session;
    };
    let source = source_digest(entry, &run);
    session.source_digest = Some(source.clone());
    session.problem = None;
    let mut paths = HashMap::new();
    let mut files: HashMap<u32, Vec<SourceFile>> = HashMap::new();
    for item in collector::path_occurrences(&run) {
        let mut file = paths
            .entry((item.path.clone(), item.resolved))
            .or_insert_with(|| file_evidence(&item, target))
            .clone();
        file.write = item.write;
        files.entry(item.step_index).or_default().push(file);
    }
    let mut turn = 0;
    let mut calls = HashMap::new();
    for step in &run.steps {
        if let Some(call_id) = step.tool_call_id.as_deref() {
            match step.kind {
                StepKind::ToolCall => {
                    calls.insert(call_id, session.steps.len());
                }
                StepKind::ToolResult => {
                    if let Some(pos) = calls.remove(call_id) {
                        let call = &mut session.steps[pos];
                        call.is_error = step.is_error.or(call.is_error);
                    }
                }
                _ => {}
            }
        }
        let text = if step.kind == StepKind::User {
            turn += 1;
            step.text.clone()
        } else {
            None
        };
        session.steps.push(SourceStep {
            link: link(entry, &run, &source, step),
            turn,
            kind: step.kind,
            text,
            tool_name: step.tool_name.clone(),
            tool_call_id: step.tool_call_id.clone(),
            ts: step.ts,
            is_error: step.is_error,
            files: files.remove(&step.index).unwrap_or_default(),
        });
    }
    session
}

pub fn find_task_sources(
    home: &Path,
    id: &str,
    revision: u64,
    session_ids: &[String],
    version_id: Option<&str>,
) -> Result<Vec<SourceSession>, ApiError> {
    let task = tasks::get_task(home, id)?;
    tasks::check_revision(&task, revision)?;
    let target = version_id
        .map(|v| {
            task.versions
                .iter()
                .find(|m| m.version_id == v && task.uses.iter().any(|u| u.version_id == v))
                .ok_or_else(stale)
        })
        .transpose()?;
    let index = crate::load_index(home);
    let mut seen = HashSet::new();
    Ok(session_ids
        .iter()
        .filter(|s| seen.insert(*s))
        .map(|sid| {
            source_session(
                home,
                sid,
                index.as_ref().and_then(|i| unique_entry(i, sid)),
                target,
            )
        })
        .collect())
}

/// 每个会话只载入一次，复核完整来源和选中步骤。保留用户指定顺序。
pub(crate) fn checked_steps(
    home: &Path,
    links: &[TraceLink],
) -> Result<Vec<(usize, Step)>, ApiError> {
    if links.is_empty() {
        return Ok(vec![]);
    }
    let index = crate::load_index(home).ok_or_else(stale)?;
    let mut sessions = HashMap::new();
    let mut selected = HashSet::new();
    let mut steps = Vec::new();
    for reference in links {
        let id = reference.session_id.as_str();
        if !selected.insert((id, reference.step_index)) {
            return Err(stale());
        }
        let entry = unique_entry(&index, id).ok_or_else(stale)?;
        if !sessions.contains_key(id) {
            let run = load(home, entry)?;
            let hash = source_digest(entry, &run);
            let mut turn = 0;
            let positions: HashMap<_, _> = run
                .steps
                .iter()
                .enumerate()
                .map(|(n, s)| {
                    if s.kind == StepKind::User {
                        turn += 1;
                    }
                    (s.index, (n, turn))
                })
                .collect();
            sessions.insert(id, (run, hash, positions));
        }
        let (run, hash, positions) = &sessions[id];
        let &(position, turn) = positions.get(&reference.step_index).ok_or_else(stale)?;
        let step = &run.steps[position];
        if &link(entry, run, hash, step) != reference {
            return Err(stale());
        }
        steps.push((turn, step.clone()));
    }
    Ok(steps)
}

pub(crate) fn lock_relations(home: &Path) -> Result<File, ApiError> {
    let path = home.join(".task-relations.lock");
    check_local_path(&path)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| relation_error())?;
    file.lock().map_err(|_| relation_error())?;
    Ok(file)
}
fn check_relations(home: &Path, id: &str, edit: &LinkEdit) -> Result<(), ApiError> {
    let graph: HashMap<_, _> = tasks::list_tasks(home)?
        .into_iter()
        .map(|t| (t.task_id, (t.parent_id, t.dependencies)))
        .collect();
    let mut visited = HashSet::new();
    if edit.dependencies.iter().collect::<HashSet<_>>().len() != edit.dependencies.len() {
        return Err(relation_error());
    }
    let mut pending: Vec<_> = edit.parent_id.iter().chain(&edit.dependencies).collect();
    while let Some(next) = pending.pop() {
        if next == id {
            return Err(ApiError::new(
                "TASK_RELATION_CYCLE",
                "父子关系或依赖会形成循环，请调整关联任务",
            ));
        }
        if !visited.insert(next) {
            continue;
        }
        let (parent, deps) = graph.get(next).ok_or_else(relation_error)?;
        pending.extend(parent.iter().chain(deps));
    }
    Ok(())
}

pub fn save_trace_links(
    home: &Path,
    id: &str,
    revision: u64,
    edit: LinkEdit,
) -> Result<Task, ApiError> {
    let _graph = lock_relations(home)?;
    let (_guard, mut task) = tasks::lock_for_edit(home, id, revision)?;
    check_relations(home, id, &edit)?;
    checked_steps(home, &edit.links)?;
    task.trace_links = edit.links;
    task.parent_id = edit.parent_id;
    task.dependencies = edit.dependencies;
    tasks::save_unlocked(home, &mut task)?;
    Ok(task)
}
