//! 只从已确认输入和受控模板生成 Harbor 包。运行、导出都从同一清单重建副本。
use crate::{
    delivery::{move_new, DeliveryFormat},
    material_review::{digest, inspect},
    materials::{verify_version, version_path},
    tasks::{check_local_path, load_unlocked, lock_for_edit, lock_task},
    ApiError, MaterialRole, Task,
};
use calamine::{Data, Reader, SheetVisible, Xlsx};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};
use tl_ir::Profile;
use tl_pack::delivery::{self as pack, FileSpec, Source};
use tl_redact::{redact_text, DetectCtx, RuleSet, SessionMap};

pub(crate) const NAME: &str = "sales-summary";
const INPUT: &str = "environment/input/订单.xlsx";
const TEST_INPUT: &str = "tests/订单.xlsx";
const INSTRUCTION: &str = "instruction.md";
const DEFAULT_OUTPUT: &str = "汇总.xlsx";
const MAX_TEXT: usize = 64 * 1024;
macro_rules! templates {
    ($($path:literal),*) => { &[$(($path, include_str!(concat!("../templates/harbor/sales-summary/", $path)))),*] };
}
const FILES: &[(&str, &str)] = templates!(
    "instruction.md",
    "task.toml",
    "environment/Dockerfile",
    "solution/solve.sh",
    "solution/solve.py",
    "tests/Dockerfile",
    "tests/test.sh",
    "tests/verify.py"
);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HarborBuild {
    pub task_id: String,
    pub revision: u64,
    pub version_id: String,
    pub output_name: String,
    pub requirement: String,
    pub weight: u8,
    pub previous_digest: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct HarborFile {
    #[serde(flatten)]
    pub spec: FileSpec,
    pub content: Option<String>,
    pub editable: bool,
}

#[derive(Debug, Serialize)]
pub struct HarborTask {
    pub task_id: String,
    pub version_id: String,
    pub output_name: String,
    pub requirement: String,
    pub digest: String,
    pub directory: PathBuf,
    pub stale_reason: Option<String>,
    pub files: Vec<HarborFile>,
}

#[derive(Deserialize, Serialize)]
struct Draft {
    #[serde(default)]
    snapshot_id: String,
    version_id: String,
    output_name: String,
    #[serde(default)]
    requirement: String,
    digest: String,
    edits: BTreeMap<String, String>,
}

pub(crate) fn root(home: &Path, id: &str) -> PathBuf {
    home.join("harbor").join(id)
}

pub(crate) fn io_error<E>(_: E) -> ApiError {
    ApiError::new(
        "HARBOR_IO",
        "无法读写 Harbor 文件，请检查路径、同名文件及可用空间",
    )
}

pub(crate) fn changed() -> ApiError {
    ApiError::new(
        "HARBOR_CHANGED",
        "任务文件或初始版本有变化，请重新核对材料、生成并验证",
    )
}

fn invalid() -> ApiError {
    ApiError::new(
        "HARBOR_INPUT",
        "请选已复核的订单 XLSX，保留单张可见表和客户、金额两列，至少两位客户，金额精确到分",
    )
}

fn unsafe_text() -> ApiError {
    ApiError::new(
        "HARBOR_CONTENT",
        "请移除答案、会话、个人信息和凭据，并检查输入与输出约定",
    )
}

fn editable(path: &str) -> bool {
    matches!(
        path,
        INSTRUCTION
            | "solution/solve.sh"
            | "solution/solve.py"
            | "tests/test.sh"
            | "tests/verify.py"
    )
}

fn output_valid(name: &str) -> bool {
    name.strip_suffix(".xlsx").is_some_and(|stem| {
        !stem.is_empty()
            && stem.len() <= 90
            && stem
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
    }) && pack::safe_name(name)
        && name != "订单.xlsx"
}

// 只接收简单表格，排除隐藏工作表、嵌入附件、宏、外部关系和公式。
fn order_totals(bytes: &[u8]) -> Result<BTreeMap<String, i64>, ApiError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    let mut total_bytes = 0;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|_| invalid())?;
        if !matches!(
            file.name().map_err(|_| invalid())?.as_ref(),
            "xl/workbook.xml"
                | "xl/styles.xml"
                | "xl/theme/theme1.xml"
                | "xl/sharedStrings.xml"
                | "xl/worksheets/sheet1.xml"
                | "_rels/.rels"
                | "xl/_rels/workbook.xml.rels"
                | "[Content_Types].xml"
                | "docProps/core.xml"
                | "docProps/app.xml"
        ) {
            return Err(invalid());
        }
        total_bytes += file.size().min(64_000_000);
        if total_bytes > 32_000_000 {
            return Err(invalid());
        }
        let mut xml = String::new();
        (&mut file)
            .take(32_000_001)
            .read_to_string(&mut xml)
            .map_err(|_| invalid())?;
        if xml.len() > 32_000_000
            || [
                "hidden=\"1\"",
                "hidden=\"true\"",
                "TargetMode=\"External\"",
                "<!DOCTYPE",
                ".jsonl",
            ]
            .iter()
            .any(|s| xml.contains(s))
        {
            return Err(invalid());
        }
    }
    let mut book = Xlsx::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    let [sheet] = book.sheets_metadata() else {
        return Err(invalid());
    };
    if sheet.visible != SheetVisible::Visible {
        return Err(invalid());
    }
    let name = sheet.name.clone();
    if !book
        .worksheet_formula(&name)
        .map_err(|_| invalid())?
        .is_empty()
    {
        return Err(invalid());
    }
    let table = book.worksheet_range(&name).map_err(|_| invalid())?;
    if table.start() != Some((0, 0)) || table.width() != 2 || table.height() > 100_001 {
        return Err(invalid());
    }
    let mut rows = table.rows();
    if !matches!(rows.next(), Some([Data::String(a),Data::String(b)]) if a == "客户" && b == "金额")
    {
        return Err(invalid());
    }
    let mut totals = BTreeMap::new();
    for row in rows {
        let [Data::String(customer), value] = row else {
            return Err(invalid());
        };
        if customer.trim().is_empty() || customer.starts_with('=') || customer.len() > 256 {
            return Err(invalid());
        }
        let amount = match value {
            Data::Float(x) => *x,
            Data::Int(n) => *n as f64,
            _ => return Err(invalid()),
        };
        let cents = (amount * 100.0).round();
        if !amount.is_finite() || amount.abs() > 1e10 || cents / 100.0 != amount {
            return Err(invalid());
        }
        let total = totals.entry(customer.clone()).or_insert(0i64);
        *total += cents as i64;
        if total.abs() > 999_999_999_999_999 {
            return Err(invalid());
        }
    }
    if totals.len() < 2 {
        return Err(invalid());
    }
    Ok(totals)
}

fn check_text(
    home: &Path,
    files: &[HarborFile],
    totals: &BTreeMap<String, i64>,
    output: &str,
) -> Result<(), ApiError> {
    let rules = RuleSet::builtin().map_err(|_| unsafe_text())?;
    let lex = crate::load_active_lexicon(home)
        .map_err(|_| unsafe_text())?
        .lexicon;
    let ctx = DetectCtx::new(&rules, &lex, Profile::Annotation);
    for file in files.iter().filter(|f| f.editable) {
        let text = file.content.as_deref().ok_or_else(changed)?;
        if text.len() > MAX_TEXT
            || text.trim().is_empty()
            || text.contains('\0')
            || text.to_lowercase().contains(".jsonl")
            || tl_redact::detectors::path_identity::local_paths(text)
                .next()
                .is_some()
            || !redact_text(text, &ctx, &mut SessionMap::new())
                .hits
                .is_empty()
        {
            return Err(unsafe_text());
        }
        if file.spec.path == INSTRUCTION {
            let amounts: std::collections::HashSet<_> = totals
                .values()
                .copied()
                .chain([totals.values().sum()])
                .collect();
            let visible = text.replace(output, "");
            let leaks = visible
                .split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
                .filter_map(|v| v.trim_matches('.').parse::<f64>().ok())
                .any(|n| amounts.contains(&((n * 100.0).round() as i64)));
            if leaks
                || [
                    "标准答案",
                    "答案：",
                    "原始会话",
                    "session_meta",
                    "access_token",
                ]
                .iter()
                .any(|marker| text.contains(marker))
                || !text.contains("/work/input/订单.xlsx")
                || !text.contains(&format!("/work/output/{output}"))
            {
                return Err(unsafe_text());
            }
        }
    }
    Ok(())
}

impl HarborTask {
    fn specs(&self) -> Vec<FileSpec> {
        self.files.iter().map(|f| f.spec.clone()).collect()
    }

    pub(crate) fn verify(&self, path: &Path) -> Result<(), ApiError> {
        check_local_path(path)?;
        pack::verify_directory(path, &self.specs(), &|| false).map_err(|_| changed())
    }

    pub(crate) fn freeze(&self, target: &Path) -> Result<(), ApiError> {
        self.verify(&self.directory)?;
        let sources = self
            .files
            .iter()
            .map(|f| Source::ReviewedFile(self.directory.join(&f.spec.path)))
            .collect::<Vec<_>>();
        pack::stage_files(target, &self.specs(), &sources, &|| false, |_| {}).map_err(io_error)
    }
}

pub(crate) fn get_digest(home: &Path, id: &str) -> Result<Option<String>, ApiError> {
    Ok(read_draft(home, id)?.map(|d| d.digest))
}

fn read_draft(home: &Path, id: &str) -> Result<Option<Draft>, ApiError> {
    let path = root(home, id).join("draft.json");
    check_local_path(&path)?;
    if !path.try_exists().map_err(io_error)? {
        return Ok(None);
    }
    let data = fs::read(&path).map_err(io_error)?;
    serde_json::from_slice(&data)
        .map(Some)
        .map_err(|_| changed())
}

pub(crate) fn save_record(path: &Path, record: &impl Serialize) -> Result<(), ApiError> {
    check_local_path(path)?;
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(changed)?).map_err(io_error)?;
    serde_json::to_writer(&mut tmp, record).map_err(io_error)?;
    tmp.as_file().sync_all().map_err(io_error)?;
    tmp.persist(path).map_err(io_error)?;
    Ok(())
}

fn assemble(
    home: &Path,
    task: &Task,
    draft: &Draft,
    publish: bool,
) -> Result<HarborTask, ApiError> {
    if !output_valid(&draft.output_name) || draft.edits.keys().any(|p| !editable(p)) {
        return Err(ApiError::new(
            "HARBOR_FORMAT",
            "请为结果选择新的 XLSX 文件名，只使用中英文、数字、短横线和下划线",
        ));
    }
    let id = &task.task_id;
    if !task
        .uses
        .iter()
        .any(|u| u.role == MaterialRole::Input && u.version_id == draft.version_id)
    {
        return Err(invalid());
    }
    let version = task
        .versions
        .iter()
        .find(|v| {
            v.version_id == draft.version_id
                && v.file_name.to_lowercase().ends_with(".xlsx")
                && v.size <= 8_388_608
        })
        .ok_or_else(invalid)?;
    if task
        .uses
        .iter()
        .filter(|u| u.role != MaterialRole::Input)
        .any(|u| {
            task.versions
                .iter()
                .any(|v| v.version_id == u.version_id && v.sha256 == version.sha256)
        })
    {
        return Err(ApiError::new(
            "HARBOR_INPUT",
            "初始材料与成果或答案内容相同，请选择处理前的订单",
        ));
    }
    let review = inspect(home, task)?;
    review.check_clean()?;
    if !review.confirmed {
        return Err(ApiError::new(
            "REVIEW_REQUIRED",
            "请先打开材料复核，确认订单原件和业务内容",
        ));
    }
    verify_version(home, id, version)?;
    let input = version_path(home, id, version);
    let bytes = fs::read(&input).map_err(io_error)?;
    if digest(&bytes) != version.sha256 {
        return Err(changed());
    }
    let totals = order_totals(&bytes)?;
    let mut files = Vec::new();
    let mut sources = Vec::new();
    for &(path, template) in FILES {
        let content = draft
            .edits
            .get(path)
            .cloned()
            .unwrap_or_else(|| template.replace(DEFAULT_OUTPUT, &draft.output_name));
        let spec = FileSpec {
            path: path.into(),
            sha256: digest(content.as_bytes()),
            size: content.len() as u64,
        };
        sources.push(Source::Text(content.as_bytes().to_vec()));
        files.push(HarborFile {
            spec,
            content: Some(content),
            editable: editable(path),
        });
    }
    check_text(home, &files, &totals, &draft.output_name)?;
    for path in [INPUT, TEST_INPUT] {
        let spec = FileSpec {
            path: path.into(),
            size: version.size,
            sha256: version.sha256.clone(),
        };
        sources.push(Source::ReviewedFile(input.clone()));
        files.push(HarborFile {
            spec,
            content: None,
            editable: false,
        });
    }
    let specs: Vec<_> = files.iter().map(|f| &f.spec).collect();
    let fingerprint = digest(&serde_json::to_vec(&specs).map_err(io_error)?);
    let base = root(home, id);
    // 重新生成时保留外部改动过的旧目录。内容摘要只由交付文件决定。
    let snapshot = if draft.snapshot_id.is_empty() {
        base.join(&fingerprint)
    } else if uuid::Uuid::try_parse(&draft.snapshot_id)
        .is_ok_and(|value| value.to_string() == draft.snapshot_id)
    {
        base.join(&draft.snapshot_id)
    } else {
        return Err(changed());
    };
    let directory = snapshot.join(NAME);
    check_local_path(&directory)?;
    if publish && !directory.try_exists().map_err(io_error)? {
        fs::create_dir_all(&base).map_err(io_error)?;
        let temp = tempfile::tempdir_in(&base).map_err(io_error)?;
        let specs = specs.into_iter().cloned().collect::<Vec<_>>();
        pack::stage_files(&temp.path().join(NAME), &specs, &sources, &|| false, |_| {})
            .map_err(io_error)?;
        move_new(temp.path(), &snapshot).map_err(io_error)?;
    }
    let result = HarborTask {
        task_id: id.clone(),
        version_id: draft.version_id.clone(),
        output_name: draft.output_name.clone(),
        requirement: draft.requirement.clone(),
        digest: fingerprint,
        directory,
        files,
        stale_reason: None,
    };
    result.verify(&result.directory)?;
    Ok(result)
}

fn publish(home: &Path, task: &Task, mut draft: Draft) -> Result<HarborTask, ApiError> {
    draft.snapshot_id = uuid::Uuid::new_v4().to_string();
    let result = assemble(home, task, &draft, true)?;
    draft.digest = result.digest.clone();
    save_record(&root(home, &task.task_id).join("draft.json"), &draft)?;
    Ok(result)
}

pub fn build_harbor_task(home: &Path, request: HarborBuild) -> Result<HarborTask, ApiError> {
    let (_guard, task) = lock_for_edit(home, &request.task_id, request.revision)?;
    if request.weight != 100 {
        return Err(ApiError::new(
            "HARBOR_WEIGHT",
            "销售汇总使用一项二元评分，权重为 100%",
        ));
    }
    if read_draft(home, &request.task_id)?.map(|d| d.digest) != request.previous_digest {
        return Err(changed());
    }
    let mut edits = BTreeMap::new();
    if !request.requirement.trim().is_empty() {
        let base = FILES[0].1.replace(DEFAULT_OUTPUT, &request.output_name);
        edits.insert(
            INSTRUCTION.into(),
            format!("{base}\n{}\n", request.requirement.trim()),
        );
    }
    publish(
        home,
        &task,
        Draft {
            snapshot_id: String::new(),
            version_id: request.version_id,
            output_name: request.output_name,
            requirement: request.requirement,
            edits,
            digest: String::new(),
        },
    )
}

pub fn save_harbor_file(
    home: &Path,
    id: &str,
    digest: &str,
    path: &str,
    content: &str,
) -> Result<HarborTask, ApiError> {
    let _guard = lock_task(home, id)?;
    let task = load_unlocked(home, id)?;
    let mut draft = read_draft(home, id)?.ok_or_else(changed)?;
    if task.read_only || !editable(path) || draft.digest != digest {
        return Err(changed());
    }
    let original = assemble(home, &task, &draft, false)?;
    if original.digest != digest {
        return Err(changed());
    }
    draft
        .edits
        .insert(path.into(), content.replace("\r\n", "\n"));
    publish(home, &task, draft)
}

pub(crate) fn current(home: &Path, task: &Task, expected: &str) -> Result<HarborTask, ApiError> {
    let draft = read_draft(home, &task.task_id)?.ok_or_else(changed)?;
    if task.read_only || draft.digest != expected {
        return Err(changed());
    }
    let result = assemble(home, task, &draft, false)?;
    if result.digest != expected {
        return Err(changed());
    }
    Ok(result)
}

pub fn get_harbor_task(home: &Path, id: &str) -> Result<Option<HarborTask>, ApiError> {
    let _guard = lock_task(home, id)?;
    let task = load_unlocked(home, id)?;
    let Some(draft) = read_draft(home, id)? else {
        return Ok(None);
    };
    let result = current(home, &task, &draft.digest).unwrap_or_else(|err| HarborTask {
        task_id: id.into(),
        version_id: draft.version_id,
        output_name: draft.output_name,
        requirement: draft.requirement,
        digest: draft.digest,
        directory: PathBuf::new(),
        files: Vec::new(),
        stale_reason: Some(err.message),
    });
    Ok(Some(result))
}

pub fn export_harbor_task(
    home: &Path,
    id: &str,
    digest: &str,
    out: &Path,
    format: DeliveryFormat,
) -> Result<PathBuf, ApiError> {
    let _guard = lock_task(home, id)?;
    let task = load_unlocked(home, id)?;
    let draft = current(home, &task, digest)?;
    check_local_path(out)?;
    let parent = fs::canonicalize(out).map_err(io_error)?;
    let managed = fs::canonicalize(home).map_err(io_error)?;
    if !out.is_absolute()
        || !out.is_dir()
        || ["tasks", "captures", "deliveries", "harbor"]
            .iter()
            .any(|name| parent.starts_with(managed.join(name)))
    {
        return Err(io_error(()));
    }
    let name = if super::harbor_runner::validated(home, id, digest)? {
        NAME
    } else {
        "sales-summary-未验证"
    };
    let temp = tempfile::tempdir_in(out).map_err(io_error)?;
    let stage = temp.path().join(NAME);
    draft.freeze(&stage)?;
    let (source, target) = match format {
        DeliveryFormat::Directory => (stage, out.join(name)),
        DeliveryFormat::Zip => {
            let archive = temp.path().join("delivery.zip");
            pack::write_zip(&stage, name, &draft.specs(), &archive, &|| false).map_err(io_error)?;
            (archive, out.join(format!("{name}.zip")))
        }
    };
    check_local_path(&target)?;
    draft.verify(&draft.directory)?;
    move_new(&source, &target).map_err(io_error)?;
    Ok(target)
}
