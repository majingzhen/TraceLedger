//! 工作包的清单写入及回读。所有目的路径均相对新建的暂存目录。

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use crate::is_safe_rel_path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSpec {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

pub enum Source {
    Text(Vec<u8>),
    ReviewedFile(PathBuf),
    Native { original: PathBuf, archive: PathBuf },
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn safe_name(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    is_safe_rel_path(name)
        && !name.contains(['/', '<', '>', '"', '|', '?', '*', ':'])
        && !name.ends_with([' ', '.'])
        && !name.chars().any(char::is_control)
        && !matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        )
        && !device.is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
}

pub fn validate_manifest(specs: &[FileSpec]) -> io::Result<()> {
    let mut names = HashSet::new();
    let mut dirs = HashSet::new();
    for spec in specs {
        if !is_safe_rel_path(&spec.path) || !spec.path.split('/').all(safe_name) {
            return Err(invalid("交付文件名无效，请检查路径、保留名与末尾空格"));
        }
        let folded = spec.path.to_uppercase();
        if !names.insert(folded.clone()) {
            return Err(invalid("交付文件名重复，请修改同名材料的出包名"));
        }
        for (i, _) in folded.match_indices('/') {
            dirs.insert(folded[..i].to_string());
        }
        // 采集变更须保留创建或清空文件的语义，普通办公材料仍在复核时要求非空。
        if spec.size == 0
            && !((spec.path.starts_with("input/") || spec.path.starts_with("output/"))
                && specs.iter().any(|f| {
                    f.path.starts_with("native/") && f.path.ends_with(".jsonl") && f.size > 0
                }))
        {
            return Err(invalid("交付文件为空，请重新核对"));
        }
    }
    if specs.is_empty() || !names.is_disjoint(&dirs) {
        return Err(invalid("文件清单为空或包含目录冲突"));
    }
    Ok(())
}

fn check_node(path: &Path, directory: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid("交付路径包含重解析点"));
        }
    }
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(invalid("交付路径包含链接或特殊文件"));
    }
    Ok(())
}

fn checked_path(root: &Path, rel: &str, create: bool) -> io::Result<PathBuf> {
    let mut dir = root.to_path_buf();
    check_node(&dir, true)?;
    let mut pieces = rel.split('/').peekable();
    while let Some(part) = pieces.next() {
        dir.push(part);
        if pieces.peek().is_none() {
            break;
        }
        if create && !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        check_node(&dir, true)?;
    }
    if !create {
        check_node(&dir, false)?;
    }
    Ok(dir)
}

fn transfer(
    mut reader: impl Read,
    mut writer: impl Write,
    spec: &FileSpec,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    let mut buffer = [0; 64 * 1024];
    let mut hash = Sha256::new();
    let mut length = 0u64;
    loop {
        if cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消交付"));
        }
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        length += read as u64;
        if length > spec.size {
            return Err(invalid("交付文件超出核准大小"));
        }
        hash.update(&buffer[..read]);
        writer.write_all(&buffer[..read])?;
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if length != spec.size || digest != spec.sha256 {
        return Err(invalid("交付文件与复核版本的大小或摘要不一致"));
    }
    Ok(())
}

/// 原生 JSONL 除了摘要还必须逐块相等。对短读使用 read_exact，末尾另查多余字节。
fn compare_reader(
    original: &Path,
    mut copy: impl Read,
    spec: &FileSpec,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    check_node(original, false)?;
    if original.file_name().and_then(|s| s.to_str()) != spec.path.rsplit('/').next()
        || !spec.path.ends_with(".jsonl")
    {
        return Err(invalid("原生会话必须按原名交付"));
    }
    let mut reader = File::open(original)?;
    let mut hash = Sha256::new();
    let mut expected = [0; 64 * 1024];
    let mut actual = [0; 64 * 1024];
    let mut size = 0u64;
    loop {
        if cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消交付"));
        }
        let n = reader.read(&mut expected)?;
        if n == 0 {
            break;
        }
        copy.read_exact(&mut actual[..n])?;
        if actual[..n] != expected[..n] {
            return Err(invalid("原件与交付副本的字节不一致"));
        }
        hash.update(&expected[..n]);
        size += n as u64;
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if size != spec.size || digest != spec.sha256 || copy.read(&mut actual[..1])? != 0 {
        return Err(invalid("原生会话长度或摘要变化"));
    }
    Ok(())
}

pub fn compare_native(
    original: &Path,
    copy: &Path,
    spec: &FileSpec,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    check_node(copy, false)?;
    compare_reader(original, File::open(copy)?, spec, cancelled)
}

pub fn compare_native_zip(
    original: &Path,
    zip: &Path,
    name: &str,
    spec: &FileSpec,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    let mut archive = ZipArchive::new(File::open(zip)?)?;
    let entry = archive.by_name(&format!("{name}/{}", spec.path))?;
    compare_reader(original, entry, spec, cancelled)
}

pub fn stage_files(
    root: &Path,
    specs: &[FileSpec],
    sources: &[Source],
    cancelled: &dyn Fn() -> bool,
    mut progress: impl FnMut(usize),
) -> io::Result<()> {
    validate_manifest(specs)?;
    if sources.len() != specs.len() {
        return Err(invalid("材料数量与清单不一致"));
    }
    fs::create_dir(root)?;
    for (index, (spec, source)) in specs.iter().zip(sources).enumerate() {
        let path = checked_path(root, &spec.path, true)?;
        let target = File::create_new(&path)?;
        match source {
            Source::Text(bytes) => transfer(bytes.as_slice(), &target, spec, cancelled)?,
            Source::ReviewedFile(path) => {
                check_node(path, false)?;
                transfer(File::open(path)?, &target, spec, cancelled)?;
            }
            Source::Native { original, archive } => {
                compare_native(original, archive, spec, cancelled)?;
                transfer(File::open(archive)?, &target, spec, cancelled)?;
                compare_native(original, &path, spec, cancelled)?;
            }
        }
        target.sync_all()?;
        progress(index + 1);
    }
    verify_directory(root, specs, cancelled)
}

pub fn verify_directory(
    root: &Path,
    specs: &[FileSpec],
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    validate_manifest(specs)?;
    check_node(root, true)?;
    let mut expected = HashSet::new();
    for spec in specs {
        let path = checked_path(root, &spec.path, false)?;
        transfer(File::open(&path)?, io::sink(), spec, cancelled)?;
        expected.extend(
            path.ancestors()
                .take_while(|p| *p != root)
                .map(Path::to_path_buf),
        );
    }
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(dir)? {
            let item = item?;
            if !expected.remove(&item.path()) {
                return Err(invalid("暂存目录出现清单外文件"));
            }
            let directory = item.file_type()?.is_dir();
            check_node(&item.path(), directory)?;
            if directory {
                dirs.push(item.path());
            }
        }
    }
    if !expected.is_empty() {
        return Err(invalid("暂存目录缺少文件"));
    }
    Ok(())
}

pub fn write_zip(
    root: &Path,
    name: &str,
    specs: &[FileSpec],
    target: &Path,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    validate_manifest(specs)?;
    if !safe_name(name) {
        return Err(invalid("请修改包名"));
    }
    let mut zip = ZipWriter::new(File::create_new(target)?);
    for spec in specs {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(spec.size >= u32::MAX as u64);
        zip.start_file(format!("{name}/{}", spec.path), options)?;
        let file = File::open(checked_path(root, &spec.path, false)?)?;
        transfer(file, &mut zip, spec, cancelled)?;
    }
    zip.finish()?.sync_all()?;
    verify_zip(target, name, specs, cancelled)
}

pub fn verify_zip(
    path: &Path,
    name: &str,
    specs: &[FileSpec],
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    check_node(path, false)?;
    validate_manifest(specs)?;
    let mut archive = ZipArchive::new(File::open(path)?)?;
    archive.validate_header_consistency()?;
    if !safe_name(name) || archive.len() != specs.len() {
        return Err(invalid("ZIP 清单不一致"));
    }
    for (index, spec) in specs.iter().enumerate() {
        let entry = archive.by_index(index)?;
        if entry.name()? != format!("{name}/{}", spec.path)
            || !entry.is_file()
            || entry.size() != spec.size
        {
            return Err(invalid("ZIP 路径或大小与预览不一致"));
        }
        transfer(entry, io::sink(), spec, cancelled)?;
    }
    Ok(())
}

/// 只检查 OOXML 容器、目录和主部件。应用仍要求逐份人工核对内容。
pub fn check_office_container(path: &Path, ext: &str) -> io::Result<()> {
    let main = match ext {
        "xlsx" => "xl/workbook.xml",
        "docx" => "word/document.xml",
        "pptx" => "ppt/presentation.xml",
        _ => return Err(invalid("无法识别文档格式")),
    };
    let mut archive = ZipArchive::new(File::open(path)?)?;
    archive.validate_header_consistency()?;
    for part in ["[Content_Types].xml", main] {
        let index = archive
            .index_for_name(part)
            .ok_or_else(|| invalid("缺少文档主部件"))?;
        let entry = archive.by_index_raw(index)?;
        if !entry.is_file() || entry.size() == 0 {
            return Err(invalid("文档主部件无效"));
        }
    }
    Ok(())
}
