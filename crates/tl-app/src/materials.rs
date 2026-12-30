//! 任务的材料快照、用途引用和工作副本。

use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::tasks::{
    check_local_path, copies_path, lock_for_edit, save_unlocked, task_dir, valid_name, work_copies,
};
use crate::{ApiError, Task, TaskEdit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialRole {
    Input,
    Output,
    Answer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialUse {
    pub role: MaterialRole,
    pub version_id: String,
    pub file_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialVersion {
    pub version_id: String,
    pub file_name: String,
    pub source_path: String,
    pub size: u64,
    pub sha256: String,
    pub created_at: String,
    pub parent_id: Option<String>,
}

fn material_io(error: io::Error) -> ApiError {
    ApiError::new(
        "MATERIAL_IO",
        format!("读写材料失败，请检查文件和存储空间：{error}"),
    )
}

fn invalid_material() -> ApiError {
    ApiError::new("MATERIAL_INVALID", "请选择本机普通文件或有效的材料版本")
}

fn material_changed() -> ApiError {
    ApiError::new("MATERIAL_CHANGED", "文件内容已变化，请重新导入并核对")
}

fn local_file_name(path: &Path) -> Result<&str, ApiError> {
    if !path.is_absolute() {
        return Err(invalid_material());
    }
    check_local_path(path)?;
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_name(name))
        .ok_or_else(invalid_material)
}

fn regular_file(path: &Path) -> Result<Metadata, ApiError> {
    check_local_path(path)?;
    let metadata = fs::symlink_metadata(path).map_err(material_io)?;
    if !metadata.is_file() {
        return Err(invalid_material());
    }
    Ok(metadata)
}

fn unchanged(before: &Metadata, after: &Metadata) -> Result<bool, ApiError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return Ok(false);
        }
    }
    Ok(before.len() == after.len()
        && before.modified().map_err(material_io)? == after.modified().map_err(material_io)?)
}

/// 摘要取自实际写入的字节。读前、读后分别核对打开的文件和用户选定的路径。
fn copy_and_hash(path: &Path, mut output: impl Write) -> Result<(u64, String), ApiError> {
    let before = regular_file(path)?;
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ：持有源文件期间阻止替换或写入。
        options.share_mode(1);
    }
    let mut file = options.open(path).map_err(material_io)?;
    if !unchanged(&before, &file.metadata().map_err(material_io)?)? {
        return Err(material_changed());
    }
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(material_io)?;
        if n == 0 {
            break;
        }
        output.write_all(&buffer[..n]).map_err(material_io)?;
        hasher.update(&buffer[..n]);
        size += n as u64;
    }
    if size != before.len()
        || !unchanged(&before, &file.metadata().map_err(material_io)?)?
        || !unchanged(&before, &regular_file(path)?)?
    {
        return Err(material_changed());
    }
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((size, digest))
}

pub(crate) fn version_path(home: &Path, task_id: &str, version: &MaterialVersion) -> PathBuf {
    task_dir(home, task_id)
        .join("versions")
        .join(&version.version_id)
        .join(&version.file_name)
}

pub(crate) fn verify_version(
    home: &Path,
    task_id: &str,
    version: &MaterialVersion,
) -> Result<(), ApiError> {
    let (size, sha256) = copy_and_hash(&version_path(home, task_id, version), io::sink())?;
    if size != version.size || sha256 != version.sha256 {
        return Err(material_changed());
    }
    Ok(())
}

pub fn import_material(
    home: &Path,
    task_id: &str,
    expected_revision: u64,
    path: &Path,
    role: MaterialRole,
) -> Result<Task, ApiError> {
    import_version(home, task_id, expected_revision, path, Import::New(role))
}

pub fn create_work_copy(
    home: &Path,
    task_id: &str,
    expected_revision: u64,
    version_id: &str,
) -> Result<PathBuf, ApiError> {
    let (_guard, task) = lock_for_edit(home, task_id, expected_revision)?;
    let version = task
        .versions
        .iter()
        .find(|v| v.version_id == version_id)
        .ok_or_else(invalid_material)?;
    let name = Path::new(&version.file_name);
    let ext = name
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if tl_redact::files::is_secret_file(name)
        || !matches!(
            ext.as_str(),
            "xlsx"
                | "docx"
                | "pptx"
                | "pdf"
                | "jpg"
                | "jpeg"
                | "png"
                | "gif"
                | "webp"
                | "bmp"
                | "tif"
                | "tiff"
                | "csv"
                | "txt"
                | "md"
                | "markdown"
        )
    {
        return Err(invalid_material());
    }
    let working = task_dir(home, task_id).join("working");
    check_local_path(&working)?;
    let mut copies = work_copies(home, task_id)?;
    fs::create_dir_all(&working).map_err(material_io)?;
    let temp = tempfile::TempDir::with_prefix_in("copy-", working).map_err(material_io)?;
    let path = temp.path().join(&version.file_name);
    let file = File::create_new(&path).map_err(material_io)?;
    let (size, sha256) = copy_and_hash(&version_path(home, task_id, version), &file)?;
    if size != version.size || sha256 != version.sha256 {
        return Err(material_changed());
    }
    file.sync_all().map_err(material_io)?;
    let name = temp
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(invalid_material)?;
    copies.insert(name.into(), version_id.into());
    let mut manifest = tempfile::NamedTempFile::new_in(home.join("tasks")).map_err(material_io)?;
    serde_json::to_writer(&mut manifest, &copies).map_err(|_| invalid_material())?;
    manifest.as_file().sync_all().map_err(material_io)?;
    manifest
        .persist(copies_path(home, task_id))
        .map_err(|e| material_io(e.error))?;
    Ok(temp.keep().join(&version.file_name))
}

pub fn import_work_copy(
    home: &Path,
    task_id: &str,
    expected_revision: u64,
    version_id: &str,
    path: &Path,
) -> Result<Task, ApiError> {
    import_version(
        home,
        task_id,
        expected_revision,
        path,
        Import::Replace(version_id),
    )
}

enum Import<'a> {
    New(MaterialRole),
    Replace(&'a str),
}

/// 任务区禁止作为原件来源。只有本任务为该版本创建的工作副本允许换入。
fn check_import_path(
    home: &Path,
    task: &Task,
    path: &Path,
    action: &Import<'_>,
) -> Result<(), ApiError> {
    let selected = fs::canonicalize(path).map_err(material_io)?;
    let tasks = fs::canonicalize(home.join("tasks")).map_err(material_io)?;
    if !selected.starts_with(&tasks) {
        return Ok(());
    }
    if let Import::Replace(id) = action {
        let working = tasks.join(&task.task_id).join("working");
        let version = task
            .versions
            .iter()
            .find(|v| v.version_id == *id)
            .ok_or_else(invalid_material)?;
        let copies = work_copies(home, &task.task_id)?;
        if copies.iter().any(|(name, parent)| {
            parent == id
                && valid_name(name)
                && selected == working.join(name).join(&version.file_name)
        }) {
            return Ok(());
        }
    }
    Err(ApiError::new(
        "MATERIAL_INVALID",
        "请选择任务目录外的原件，或使用「换入处理后的文件」采用工作副本",
    ))
}

fn import_version(
    home: &Path,
    task_id: &str,
    expected_revision: u64,
    path: &Path,
    action: Import<'_>,
) -> Result<Task, ApiError> {
    let (_guard, mut task) = lock_for_edit(home, task_id, expected_revision)?;
    let file_name = local_file_name(path)?;
    check_import_path(home, &task, path, &action)?;
    let version_id = Uuid::new_v4().to_string();
    let mut edit = TaskEdit::from(&task);
    let parent_id = match action {
        Import::New(role) => {
            edit.uses.push(MaterialUse {
                role,
                version_id: version_id.clone(),
                file_name: file_name.into(),
            });
            None
        }
        Import::Replace(id) => {
            if !task.uses.iter().any(|u| u.version_id == id) {
                return Err(invalid_material());
            }
            let is_output = task
                .uses
                .iter()
                .any(|u| u.version_id == id && u.role == MaterialRole::Output);
            for usage in &mut edit.uses {
                // 保留原输出对应的答案引用，交由 apply_edit 统一撤销并提示重选。
                if usage.version_id == id && !(is_output && usage.role == MaterialRole::Answer) {
                    usage.version_id.clone_from(&version_id);
                }
            }
            Some(id.into())
        }
    };
    let versions = task_dir(home, task_id).join("versions");
    check_local_path(&versions)?;
    fs::create_dir_all(&versions).map_err(material_io)?;
    let temp = tempfile::tempdir_in(&versions).map_err(material_io)?;
    let output = File::create_new(temp.path().join(file_name)).map_err(material_io)?;
    let (size, sha256) = copy_and_hash(path, &output)?;
    output.sync_all().map_err(material_io)?;
    drop(output);
    let dir = versions.join(&version_id);
    let version = MaterialVersion {
        version_id,
        file_name: file_name.into(),
        source_path: path.to_string_lossy().into_owned(),
        sha256,
        size,
        created_at: Utc::now().to_rfc3339(),
        parent_id,
    };
    fs::rename(temp.path(), &dir).map_err(material_io)?;
    let result = verify_version(home, task_id, &version).and_then(|_| {
        task.versions.push(version);
        task.apply_edit(edit);
        save_unlocked(home, &mut task)
    });
    if let Err(error) = result {
        fs::remove_dir_all(dir).map_err(material_io)?;
        return Err(error);
    }
    Ok(task)
}
