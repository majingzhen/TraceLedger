//! 工作任务的原始人工字段、修订和本地存储。

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::materials::{MaterialRole, MaterialUse, MaterialVersion};
use crate::{atomic_write, ApiError};

const TASK_SCHEMA_VERSION: u32 = 1;

fn first_step() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Task {
    pub schema_version: u32,
    pub task_id: String,
    pub revision: u64,
    pub target: String,
    pub title: String,
    #[serde(default)]
    pub instruction: String,
    pub approach: String,
    pub answer_text: String,
    pub versions: Vec<MaterialVersion>,
    pub uses: Vec<MaterialUse>,
    pub trace_links: Vec<crate::task_sources::TraceLink>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub model_policy: crate::model_settings::ModelPolicy,
    #[serde(default)]
    pub manual_fields: Vec<String>,
    #[serde(default)]
    pub ai_drafts: Vec<crate::task_analysis::AiDraft>,
    #[serde(default = "first_step")]
    pub step: u8,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub answer_stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) review: Option<crate::material_review::ReviewState>,
}

/// 人工草稿可写字段。版本、来源、修订和复核记录只能由相应的后端操作产生。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEdit {
    pub title: String,
    pub instruction: String,
    pub approach: String,
    pub answer_text: String,
    pub uses: Vec<MaterialUse>,
    pub step: u8,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending_edits: BTreeMap<usize, String>,
}

impl Default for TaskEdit {
    fn default() -> Self {
        Self {
            title: String::new(),
            instruction: String::new(),
            approach: String::new(),
            answer_text: String::new(),
            uses: Vec::new(),
            step: first_step(),
            pending_edits: BTreeMap::new(),
        }
    }
}

impl From<&Task> for TaskEdit {
    fn from(task: &Task) -> Self {
        Self {
            title: task.title.clone(),
            instruction: task.instruction.clone(),
            approach: task.approach.clone(),
            answer_text: task.answer_text.clone(),
            uses: task.uses.clone(),
            step: task.step,
            pending_edits: BTreeMap::new(),
        }
    }
}

impl Task {
    /// 外部接口只返回草稿与材料，按需调用 review_materials 读取本次复核结果。
    pub fn for_display(mut self) -> Self {
        self.review = None;
        self
    }

    fn empty(task_id: String) -> Self {
        Self {
            task_id,
            schema_version: TASK_SCHEMA_VERSION,
            target: "work".into(),
            step: first_step(),
            ..Self::default()
        }
    }

    pub(crate) fn apply_edit(&mut self, mut edit: TaskEdit) {
        let is_output = |uses: &[MaterialUse], id: &str| {
            uses.iter()
                .any(|u| u.role == MaterialRole::Output && u.version_id == id)
        };
        let old_answers: HashSet<_> = self
            .uses
            .iter()
            .filter(|u| u.role == MaterialRole::Answer)
            .map(|answer| answer.version_id.as_str())
            .collect();
        let removed: HashSet<_> = old_answers
            .iter()
            .copied()
            .filter(|answer| is_output(&self.uses, answer) && !is_output(&edit.uses, answer))
            .collect();
        if !removed.is_empty() {
            edit.uses.retain(|u| {
                u.role != MaterialRole::Answer || !removed.contains(&u.version_id.as_str())
            });
            self.answer_stale = true;
        }
        if (edit.answer_text != self.answer_text && !edit.answer_text.trim().is_empty())
            || edit.uses.iter().any(|u| {
                u.role == MaterialRole::Answer && !old_answers.contains(u.version_id.as_str())
            })
        {
            self.answer_stale = false;
        }
        if self.title != edit.title
            || self.instruction != edit.instruction
            || self.approach != edit.approach
            || self.answer_text != edit.answer_text
            || self.uses != edit.uses
        {
            if let Some(review) = &mut self.review {
                review.invalidate();
            }
        }
        self.title = edit.title;
        self.instruction = edit.instruction;
        self.approach = edit.approach;
        self.answer_text = edit.answer_text;
        self.uses = edit.uses;
        self.step = edit.step;
    }
}

fn task_io(error: io::Error) -> ApiError {
    if error.kind() == io::ErrorKind::NotFound {
        ApiError::new("TASK_NOT_FOUND", "找不到任务，请刷新任务列表")
    } else {
        ApiError::new("IO", format!("读写本地任务失败：{error}"))
    }
}

fn invalid_task() -> ApiError {
    ApiError::new("TASK_INVALID", "任务信息无效，请核对草稿和材料版本")
}

fn valid_id(id: &str) -> bool {
    Uuid::try_parse(id).is_ok_and(|uuid| uuid.to_string() == id)
}

pub(crate) fn valid_name(name: &str) -> bool {
    tl_pack::delivery::safe_name(name)
}

#[cfg(windows)]
fn local_drive(prefix: std::path::Prefix<'_>) -> bool {
    use std::path::Prefix;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root 是本次调用期间有效的 NUL 结尾 UTF-16 盘符路径。
    // 仅接受可移动盘、本地磁盘、光盘、内存盘。排除映射网络盘和未知卷。
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6)
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT 还覆盖目录联接和挂载点。
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

/// 逐级检查，读写前先拒绝链接和目录联接，包含尚未创建的受管路径。
pub(crate) fn check_local_path(path: &Path) -> Result<(), ApiError> {
    let unsafe_path = || {
        ApiError::new(
            "UNSAFE_PATH",
            "请选择本机普通文件和目录，请移走路径中的链接或目录联接",
        )
    };
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match component {
            #[cfg(windows)]
            Component::Prefix(prefix) if !local_drive(prefix.kind()) => return Err(unsafe_path()),
            Component::ParentDir => return Err(unsafe_path()),
            Component::Normal(_) => match fs::symlink_metadata(&current) {
                Ok(metadata) if is_link(&metadata) => return Err(unsafe_path()),
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(task_io(e)),
                _ => (),
            },
            _ => (),
        }
    }
    Ok(())
}

pub(crate) fn task_dir(home: &Path, task_id: &str) -> PathBuf {
    home.join("tasks").join(task_id)
}

// Windows 无法重命名含打开文件的目录，锁放在待删除目录之外。
fn lock_path(home: &Path, task_id: &str) -> PathBuf {
    home.join("tasks").join(format!(".{task_id}.lock"))
}

/// 所有写操作（包括删除）和交付作业都持有同一把文件锁，直至提交完成。
pub(crate) fn lock_task(home: &Path, task_id: &str) -> Result<File, ApiError> {
    if !valid_id(task_id) {
        return Err(invalid_task());
    }
    let dir = task_dir(home, task_id);
    check_local_path(&dir)?;
    check_local_path(&lock_path(home, task_id))?;
    if !fs::symlink_metadata(&dir).map_err(task_io)?.is_dir() {
        return Err(invalid_task());
    }
    let guard = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path(home, task_id))
        .map_err(task_io)?;
    guard.lock().map_err(task_io)?;
    Ok(guard)
}

pub(crate) fn check_revision(task: &Task, expected_revision: u64) -> Result<(), ApiError> {
    if task.read_only || task.schema_version != TASK_SCHEMA_VERSION || task.target != "work" {
        return Err(ApiError::new(
            "TASK_READ_ONLY",
            "当前版本只读，请升级应用后继续编辑",
        ));
    }
    if task.revision != expected_revision {
        return Err(ApiError::new(
            "TASK_CONFLICT",
            "草稿已更新，请重新打开任务核对最新内容",
        ));
    }
    Ok(())
}

pub(crate) fn lock_for_edit(
    home: &Path,
    task_id: &str,
    expected_revision: u64,
) -> Result<(File, Task), ApiError> {
    let guard = lock_task(home, task_id)?;
    let task = load_unlocked(home, task_id)?;
    check_revision(&task, expected_revision)?;
    Ok((guard, task))
}

pub(crate) fn load_unlocked(home: &Path, task_id: &str) -> Result<Task, ApiError> {
    let path = task_dir(home, task_id).join("task.json");
    check_local_path(&path)?;
    let bytes = fs::read(path).map_err(task_io)?;
    let mut task = match serde_json::from_slice::<Task>(&bytes) {
        Ok(task) => task,
        Err(_) => read_future_header(&bytes)?,
    };
    if task.task_id != task_id {
        return Err(invalid_task());
    }
    if task.schema_version != TASK_SCHEMA_VERSION || task.target != "work" {
        task.read_only = true;
    } else if task
        .versions
        .iter()
        .any(|v| !valid_id(&v.version_id) || !valid_name(&v.file_name))
    {
        return Err(invalid_task());
    }
    Ok(task)
}

/// 新格式的用途或复核等结构可能完全改变。仍可在列表中辨认原草稿。
fn read_future_header(bytes: &[u8]) -> Result<Task, ApiError> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid_task())?;
    let schema = value["schema_version"].as_u64().ok_or_else(invalid_task)?;
    if schema <= u64::from(TASK_SCHEMA_VERSION) {
        return Err(invalid_task());
    }
    let id = value["task_id"].as_str().ok_or_else(invalid_task)?;
    Ok(Task {
        schema_version: schema.try_into().unwrap_or(u32::MAX),
        revision: value["revision"].as_u64().unwrap_or_default(),
        title: value["title"].as_str().unwrap_or_default().into(),
        ..Task::empty(id.into())
    })
}

pub(crate) fn save_unlocked(home: &Path, task: &mut Task) -> Result<(), ApiError> {
    check_revision(task, task.revision)?;
    if !(1..=5).contains(&task.step)
        || task.uses.iter().any(|u| {
            !valid_name(&u.file_name) || !task.versions.iter().any(|v| v.version_id == u.version_id)
        })
    {
        return Err(invalid_task());
    }
    task.revision = task.revision.checked_add(1).ok_or_else(invalid_task)?;
    let bytes = serde_json::to_vec_pretty(task).map_err(|_| invalid_task())?;
    let dir = task_dir(home, &task.task_id);
    check_local_path(&dir.join("task.json"))?;
    // atomic_write 使用固定临时名。锁内先解开旧链接，避免截断其它文件。
    let temp = dir.join(".task.json.tmp");
    if let Err(error) = fs::remove_file(&temp) {
        if error.kind() != io::ErrorKind::NotFound {
            return Err(task_io(error));
        }
    }
    atomic_write(&dir.join("task.json"), &bytes).map_err(|error| {
        let _ = fs::remove_file(temp);
        task_io(error)
    })
}

pub fn create_task(home: &Path) -> Result<Task, ApiError> {
    let mut task = Task::empty(Uuid::new_v4().to_string());
    check_local_path(&home.join("tasks"))?;
    fs::create_dir_all(home.join("tasks")).map_err(task_io)?;
    let dir = task_dir(home, &task.task_id);
    fs::create_dir(&dir).map_err(task_io)?;
    let _guard = lock_task(home, &task.task_id)?;
    save_unlocked(home, &mut task)?;
    Ok(task)
}

pub fn list_tasks(home: &Path) -> Result<Vec<Task>, ApiError> {
    check_local_path(&home.join("tasks"))?;
    let entries = match fs::read_dir(home.join("tasks")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(task_io(e)),
    };
    let mut tasks = Vec::new();
    for entry in entries {
        let entry = entry.map_err(task_io)?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) || !entry.file_type().map_err(task_io)?.is_dir() {
            continue;
        }
        match get_task(home, &id) {
            Ok(task) => tasks.push(task),
            Err(e) if e.code == "TASK_NOT_FOUND" => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(tasks)
}

pub fn get_task(home: &Path, task_id: &str) -> Result<Task, ApiError> {
    // task.json 始终原子替换。只读页面可以在交付持锁时恢复并控制该作业。
    if !valid_id(task_id) {
        return Err(invalid_task());
    }
    load_unlocked(home, task_id)
}

pub fn save_task(
    home: &Path,
    task_id: &str,
    expected_revision: u64,
    mut edit: TaskEdit,
) -> Result<Task, ApiError> {
    let (_guard, mut task) = lock_for_edit(home, task_id, expected_revision)?;
    // 下标属于已锁定的修订。这里只保存待核对文字，写入正式字段由 review_ai_draft 执行。
    for (index, text) in std::mem::take(&mut edit.pending_edits) {
        let draft = task.ai_drafts.get_mut(index).ok_or_else(invalid_task)?;
        if draft.confirmed || task.manual_fields.contains(&draft.field) {
            return Err(invalid_task());
        }
        draft.text = text;
    }
    task.apply_edit(edit);
    save_unlocked(home, &mut task)?;
    Ok(task)
}

// 工作副本只登记目录名和来源版本，实际文件名取自不可变版本。
// 创建副本未改变草稿内容，因此清单与锁同级，独立更新。
pub(crate) fn copies_path(home: &Path, task_id: &str) -> PathBuf {
    home.join("tasks").join(format!(".{task_id}.copies.json"))
}

pub(crate) fn work_copies(
    home: &Path,
    task_id: &str,
) -> Result<BTreeMap<String, String>, ApiError> {
    let path = copies_path(home, task_id);
    check_local_path(&path)?;
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| invalid_task()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(task_io(e)),
    }
}

fn check_owned_files(home: &Path, task: &Task) -> Result<(), ApiError> {
    let dir = task_dir(home, &task.task_id);
    let versions = dir.join("versions");
    let working = dir.join("working");
    let mut files = HashSet::from([dir.join("task.json")]);
    for version in &task.versions {
        files.insert(versions.join(&version.version_id).join(&version.file_name));
    }
    for (name, id) in work_copies(home, &task.task_id)? {
        if !valid_name(&name) || !name.starts_with("copy-") {
            return Err(invalid_task());
        }
        let version = task
            .versions
            .iter()
            .find(|v| v.version_id == id)
            .ok_or_else(invalid_task)?;
        files.insert(working.join(name).join(&version.file_name));
    }
    let mut dirs = HashSet::from([versions, working]);
    dirs.extend(
        files
            .iter()
            .filter_map(|file| file.parent().map(Path::to_owned)),
    );
    let mut pending = vec![dir];
    while let Some(parent) = pending.pop() {
        for entry in fs::read_dir(parent).map_err(task_io)? {
            let path = entry.map_err(task_io)?.path();
            let metadata = fs::symlink_metadata(&path).map_err(task_io)?;
            if !is_link(&metadata) && metadata.is_dir() && dirs.contains(&path) {
                pending.push(path);
            } else if is_link(&metadata) || !metadata.is_file() || !files.contains(&path) {
                return Err(ApiError::new(
                    "TASK_EXTRA_FILES",
                    format!(
                        "发现额外的文件或目录，请移走后再删除任务：{}",
                        path.display()
                    ),
                ));
            }
        }
    }
    Ok(())
}

pub fn delete_task(home: &Path, task_id: &str, expected_revision: u64) -> Result<(), ApiError> {
    let _graph = crate::task_sources::lock_relations(home)?;
    let (guard, task) = lock_for_edit(home, task_id, expected_revision)?;
    if list_tasks(home)?.iter().any(|t| t.parent_id.as_deref() == Some(task_id) || t.dependencies.iter().any(|id| id == task_id)) {
        return Err(ApiError::new("TASK_REFERENCED", "其它任务仍引用此草稿，请先解除父子或依赖关系"));
    }
    check_owned_files(home, &task)?;
    crate::capture::check_delete(home, task_id)?;
    crate::harbor_runner::check_delete(home, task_id)?;
    // 先撤下整个任务，再回收内部文件，避免读到被部分清理的材料。
    let trash = tempfile::tempdir_in(home.join("tasks")).map_err(task_io)?;
    let mut moved = Vec::new();
    for area in ["captures", "harbor", "tasks"] {
        let src = home.join(area).join(task_id);
        let dest = trash.path().join(area);
        let result = check_local_path(&src).and_then(|_| {
            if area == "tasks" || src.try_exists().map_err(task_io)? {
                fs::rename(&src, &dest).map_err(task_io)?;
                moved.push((src, dest));
            }
            Ok(())
        });
        if let Err(error) = result {
            let recovery = trash.keep();
            for (src, dest) in moved.into_iter().rev() {
                fs::rename(dest, src).map_err(task_io)?;
            }
            let _ = fs::remove_dir(recovery);
            return Err(error);
        }
    }
    let _ = fs::remove_file(copies_path(home, task_id));
    drop(guard);
    let _ = fs::remove_file(lock_path(home, task_id));
    trash.close().map_err(task_io)
}
