//! 本机复核。原文始终取自任务与不可变快照，只持久化交付副本的修改和复核凭据。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tl_ir::Profile;
use tl_redact::{
    engine::{located_changes, LocatedChange},
    files::is_secret_file,
    DetectCtx, RuleSet, SessionMap,
};

use crate::materials::{verify_version, version_path};
use crate::tasks::{lock_for_edit, save_unlocked};
use crate::{load_active_lexicon, ApiError, MaterialRole, MaterialVersion, Task};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewState {
    // 批次内只保存实际变动的字段。键由来源、位置和原文共同确定。
    edits: Vec<HashMap<String, String>>,
    #[serde(default)]
    aliases: SessionMap,
    approval: Option<Approval>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Approval {
    scope_id: String,
    revision: u64,
    rules_version: String,
    manual_versions: Vec<(String, String)>,
}

impl ReviewState {
    pub(crate) fn invalidate(&mut self) {
        self.approval = None;
    }
}

fn manual_versions(attachments: &[ReviewAttachment]) -> Vec<(String, String)> {
    attachments
        .iter()
        .filter(|a| a.manual)
        .map(|a| (a.version_id.clone(), a.sha256.clone()))
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewAction {
    Replace {
        fragment_ids: Vec<String>,
        replacement: Option<String>,
    },
    Manual {
        document_id: String,
        before: String,
        selected: String,
        replacement: String,
        all: bool,
    },
    Undo,
    Confirm {
        version_ids: Vec<String>,
        business_checked: bool,
    },
}

#[derive(Debug, Serialize)]
pub struct Suggestion {
    pub id: String,
    pub original: String,
    pub replacement: String,
    pub rule_id: String,
    pub line: usize,
    #[serde(skip)]
    start: usize,
    #[serde(skip)]
    end: usize,
}

#[derive(Debug, Serialize)]
pub struct ReviewDocument {
    pub id: String,
    pub label: String,
    pub original: String,
    pub text: String,
    pub suggestions: Vec<Suggestion>,
    #[serde(skip)]
    pub(crate) key: String,
}

#[derive(Debug, Serialize)]
pub struct ReviewAttachment {
    pub version_id: String,
    pub file_name: String,
    pub sha256: String,
    pub manual: bool,
    pub problem: Option<String>,
    #[serde(skip)]
    pub(crate) content: Option<Vec<u8>>,
}

#[derive(Debug, Serialize)]
pub struct MaterialReview {
    pub scope_id: String,
    pub rules_version: String,
    pub documents: Vec<ReviewDocument>,
    pub attachments: Vec<ReviewAttachment>,
    pub missing_input: bool,
    pub confirmed: bool,
    pub can_undo: bool,
    #[serde(skip)]
    pub(crate) aliases: SessionMap,
}

impl MaterialReview {
    pub(crate) fn text(&self, key: &str) -> &str {
        self.documents
            .iter()
            .find(|d| d.key == key)
            .map_or("", |d| &d.text)
    }

    pub(crate) fn check_clean(&self) -> Result<(), ApiError> {
        if let Some(message) = self.attachments.iter().find_map(|a| a.problem.as_ref()) {
            return Err(ApiError::new("MATERIAL_INVALID", message));
        }
        if self.documents.iter().any(|d| !d.suggestions.is_empty()) {
            return Err(ApiError::new(
                "REVIEW_PENDING",
                "请处理剩余的敏感信息后重新核对",
            ));
        }
        Ok(())
    }
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn stale() -> ApiError {
    ApiError::new("REVIEW_STALE", "材料、规则或选区已变化，请重新检查")
}

fn required() -> ApiError {
    ApiError::new(
        "REVIEW_REQUIRED",
        "请逐一复核当前版本的办公附件，并核对业务结果",
    )
}

/// 在任务专属字典中先按原文分配代号，避免只采用部分替换后剩余代号前移。
struct Documents<'a> {
    fields: Vec<ReviewDocument>,
    changes: HashMap<&'a str, &'a str>,
}

impl<'a> Documents<'a> {
    fn new(state: Option<&'a ReviewState>) -> Self {
        let changes = state
            .into_iter()
            .flat_map(|s| &s.edits)
            .flatten()
            .map(|(id, text)| (id.as_str(), text.as_str()))
            .collect();
        Self {
            fields: Vec::new(),
            changes,
        }
    }

    fn push(&mut self, key: &str, label: &str, original: &str) -> &str {
        let id = digest(format!("{key}\0{original}").as_bytes());
        let text = self.changes.get(id.as_str()).copied().unwrap_or(original);
        self.fields.push(ReviewDocument {
            id,
            key: key.into(),
            label: label.into(),
            original: original.into(),
            text: text.into(),
            suggestions: Vec::new(),
        });
        &self.fields.last().unwrap().text
    }

    fn detect(&mut self, ctx: &DetectCtx, map: &mut SessionMap) {
        let mut by_text = HashMap::new();
        for doc in &self.fields {
            by_text
                .entry(doc.original.clone())
                .or_insert_with(|| located_changes(&doc.original, ctx, map));
        }
        for doc in &mut self.fields {
            let changes = by_text
                .entry(doc.text.clone())
                .or_insert_with(|| located_changes(&doc.text, ctx, map));
            let mut changes = changes.clone();
            for range in tl_redact::detectors::path_identity::local_paths(&doc.text) {
                changes.retain(|c| c.end <= range.start || c.start >= range.end);
                changes.push(LocatedChange {
                    start: range.start,
                    end: range.end,
                    replacement: "[本机路径]".into(),
                    rule_id: "path.local".into(),
                });
            }
            changes.sort_by_key(|c| c.start);
            let mut line = 1;
            let mut cursor = 0;
            for change in changes.iter() {
                line += doc.text[cursor..change.start].matches('\n').count();
                cursor = change.start;
                doc.suggestions.push(Suggestion {
                    id: format!("{}:{}:{}", doc.id, change.start, change.end),
                    original: doc.text[change.start..change.end].into(),
                    replacement: change.replacement.clone(),
                    rule_id: change.rule_id.clone(),
                    start: change.start,
                    end: change.end,
                    line,
                });
            }
        }
    }
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn office_header(path: &Path, ext: &str) -> bool {
    let mut head = [0u8; 12];
    if fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_err()
    {
        return false;
    }
    match ext {
        "xlsx" | "docx" | "pptx" => tl_pack::delivery::check_office_container(path, ext).is_ok(),
        "pdf" => head.starts_with(b"%PDF-"),
        "jpg" | "jpeg" => head.starts_with(b"\xff\xd8\xff"),
        "png" => head.starts_with(b"\x89PNG\r\n\x1a\n"),
        "gif" => head.starts_with(b"GIF8"),
        "webp" => head.starts_with(b"RIFF") && &head[8..] == b"WEBP",
        "bmp" => head.starts_with(b"BM"),
        "tif" | "tiff" => head.starts_with(b"II*\0") || head.starts_with(b"MM\0*"),
        _ => false,
    }
}

const BAD_TEXT: &str = "请用办公软件打开并换入 UTF-8 文本、规范的逗号分隔 CSV 或办公文件副本";

// csv 的读取器允许不闭合的引号。额外核对边界，防止把多行误并成一个字段。
fn check_quotes(text: &str) -> Result<(), &'static str> {
    let mut chars = text.chars().peekable();
    let mut field_start = true;
    let mut quoted = false;
    let mut new_row = true;
    while let Some(c) = chars.next() {
        if !quoted && matches!(c, '\r' | '\n') {
            // csv-core 会静默丢弃空记录。交回办公软件处理，避免行号前移。
            if new_row {
                return Err(BAD_TEXT);
            }
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            new_row = true;
            field_start = true;
            continue;
        }
        new_row = false;
        if quoted {
            if c == '"' {
                match chars.peek() {
                    Some('"') => {
                        chars.next();
                    }
                    Some(',' | '\r' | '\n') | None => quoted = false,
                    _ => return Err(BAD_TEXT),
                }
            }
        } else if c == '"' {
            if !field_start {
                return Err(BAD_TEXT);
            }
            quoted = true;
            field_start = false;
        } else {
            field_start = matches!(c, ',' | '\r' | '\n');
        }
    }
    if quoted {
        Err(BAD_TEXT)
    } else {
        Ok(())
    }
}

fn review_csv(
    docs: &mut Documents,
    version: &MaterialVersion,
    text: &str,
) -> Result<Vec<u8>, &'static str> {
    let input = text.strip_prefix('\u{feff}').unwrap_or(text);
    check_quotes(input)?;
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(input.as_bytes());
    let mut writer = csv::WriterBuilder::new()
        .terminator(if input.contains("\r\n") {
            csv::Terminator::CRLF
        } else {
            csv::Terminator::Any(b'\n')
        })
        .from_writer(Vec::new());
    let mut changed = false;
    let mut count = 0;
    for row in reader.records() {
        let record = row.map_err(|_| BAD_TEXT)?;
        count += 1;
        if record.len() == 1 && record[0].contains([';', '\t']) {
            return Err(BAD_TEXT);
        }
        for (col, original) in record.iter().enumerate() {
            let key = format!("{}:{count}:{col}", version.version_id);
            let label = format!("{} · 第 {count} 行 第 {} 列", version.file_name, col + 1);
            let value = docs.push(&key, &label, original);
            if original != value && value.trim_start().starts_with(['=', '+', '-', '@']) {
                return Err("修改会产生表格公式，请在工作副本中核对");
            }
            changed |= value != original;
            writer.write_field(value).map_err(|_| BAD_TEXT)?;
        }
        writer.write_record(None::<&[u8]>).map_err(|_| BAD_TEXT)?;
    }
    if count == 0 {
        return Err(BAD_TEXT);
    }
    if !changed {
        return Ok(text.as_bytes().to_vec());
    }
    let mut output = text.as_bytes()[..text.len() - input.len()].to_vec();
    output.extend(writer.into_inner().map_err(|_| BAD_TEXT)?);
    Ok(output)
}

fn inspect_file(
    home: &Path,
    task_id: &str,
    v: &MaterialVersion,
    docs: &mut Documents,
) -> Result<Option<Vec<u8>>, &'static str> {
    if is_secret_file(Path::new(&v.file_name)) {
        return Err("请移除密钥类文件并补充可交付的副本");
    }
    verify_version(home, task_id, v).map_err(|_| "快照缺失或内容已变化，请换入可用副本")?;
    if v.size == 0 {
        return Err("文件为空，请换入有内容的副本");
    }
    let path = version_path(home, task_id, v);
    let ext = extension(&v.file_name);
    match ext.as_str() {
        "csv" | "txt" | "md" | "markdown" => {
            let text = fs::read_to_string(path).map_err(|_| BAD_TEXT)?;
            if text.contains('\0') || digest(text.as_bytes()) != v.sha256 {
                return Err(BAD_TEXT);
            }
            let bytes = if ext == "csv" {
                review_csv(docs, v, &text)?
            } else {
                docs.push(&v.version_id, &v.file_name, &text)
                    .as_bytes()
                    .to_vec()
            };
            Ok(Some(bytes))
        }
        _ if office_header(&path, &ext) => Ok(None),
        _ => Err("文件类型或内容无法核实，请换入可打开的办公文档、PDF、图片或 UTF-8 文本副本"),
    }
}

pub(crate) fn inspect(home: &Path, task: &Task) -> Result<MaterialReview, ApiError> {
    let rules = RuleSet::builtin().map_err(|e| ApiError::new("RULESET_INVALID", e.to_string()))?;
    let lex = load_active_lexicon(home)
        .map_err(|e| ApiError::new("LEXICON_INVALID", e))?
        .lexicon;
    let ctx = DetectCtx::new(&rules, &lex, Profile::Annotation);
    let mut docs = Documents::new(task.review.as_ref());
    for (key, label, text) in [
        ("title", "任务名称", &task.title),
        ("instruction", "任务说明", &task.instruction),
        ("approach", "人工做法", &task.approach),
        ("answer_text", "文字答案", &task.answer_text),
    ] {
        if !text.is_empty() {
            docs.push(key, label, text);
        }
    }
    let mut attachments = Vec::new();
    let mut seen = HashSet::new();
    for usage in &task.uses {
        let v = task
            .versions
            .iter()
            .find(|v| v.version_id == usage.version_id)
            .ok_or_else(stale)?;
        if usage.role == MaterialRole::Answer
            && task
                .uses
                .iter()
                .any(|u| u.role == MaterialRole::Output && u.version_id == v.version_id)
        {
            continue;
        }
        let label = format!("交付文件名 · {}", v.file_name);
        docs.push(&name_key(usage), &label, &usage.file_name);
        if !seen.insert(&v.version_id) {
            continue;
        }
        let before = docs.fields.len();
        let (content, problem) = match inspect_file(home, &task.task_id, v, &mut docs) {
            Ok(bytes) => (bytes, None),
            Err(reason) => {
                docs.fields.truncate(before);
                (None, Some(format!("{}：{reason}", v.file_name)))
            }
        };
        attachments.push(ReviewAttachment {
            version_id: v.version_id.clone(),
            file_name: v.file_name.clone(),
            sha256: v.sha256.clone(),
            manual: content.is_none() && problem.is_none(),
            problem,
            content,
        });
    }
    let mut aliases = task
        .review
        .as_ref()
        .map(|s| s.aliases.clone())
        .unwrap_or_default();
    docs.detect(&ctx, &mut aliases);
    let rules_version = format!("{} / {}", rules.ruleset_version, lex.hash());
    // step、revision 只影响编辑冲突。前后翻页不改变已核对的实际内容。
    let scope = (
        &task.task_id,
        &rules_version,
        &task.uses,
        &attachments,
        &docs.fields,
    );
    let scope_id = digest(&serde_json::to_vec(&scope).map_err(|_| stale())?);
    let approval = task.review.as_ref().and_then(|s| s.approval.as_ref());
    Ok(MaterialReview {
        aliases,
        confirmed: approval.is_some_and(|a| {
            a.scope_id == scope_id
                && a.revision < task.revision
                && a.rules_version == rules_version
                && a.manual_versions == manual_versions(&attachments)
        }),
        can_undo: task.review.as_ref().is_some_and(|s| !s.edits.is_empty()),
        missing_input: !task.uses.iter().any(|u| u.role == MaterialRole::Input),
        scope_id,
        rules_version,
        documents: docs.fields,
        attachments,
    })
}

pub(crate) fn name_key(usage: &crate::MaterialUse) -> String {
    format!("name-{}-{:?}", usage.version_id, usage.role)
}

pub fn review_materials(
    home: &Path,
    id: &str,
    expected_revision: u64,
) -> Result<MaterialReview, ApiError> {
    let (_guard, task) = lock_for_edit(home, id, expected_revision)?;
    inspect(home, &task)
}

fn replace_selected(
    report: &MaterialReview,
    ids: Vec<String>,
    replacement: Option<String>,
) -> Result<HashMap<String, String>, ApiError> {
    let mut requested: HashSet<_> = ids.into_iter().collect();
    let mut edits = HashMap::new();
    for doc in &report.documents {
        let mut text = doc.text.clone();
        for hit in doc
            .suggestions
            .iter()
            .rev()
            .filter(|s| requested.remove(&s.id))
        {
            let range = hit.start..hit.end;
            if text.get(range.clone()) != Some(hit.original.as_str()) {
                return Err(stale());
            }
            text.replace_range(range, replacement.as_deref().unwrap_or(&hit.replacement));
        }
        if text != doc.text {
            edits.insert(doc.id.clone(), text);
        }
    }
    if !requested.is_empty() || edits.is_empty() {
        return Err(stale());
    }
    Ok(edits)
}

/// textarea 对换行做 LF 归一化。逐字符匹配原文，不把 JS UTF-16 偏移量用于切片。
fn prefix_bytes(text: &str, prefix: &str) -> Result<usize, ApiError> {
    let mut rest = text;
    for c in prefix.chars() {
        rest = if c == '\n' {
            rest.strip_prefix("\r\n")
                .or_else(|| rest.strip_prefix(['\r', '\n']))
        } else {
            rest.strip_prefix(c)
        }
        .ok_or_else(stale)?;
    }
    Ok(text.len() - rest.len())
}

fn manual_edits(
    report: &MaterialReview,
    id: &str,
    before: &str,
    selected: &str,
    replacement: &str,
    all: bool,
) -> Result<HashMap<String, String>, ApiError> {
    let doc = report
        .documents
        .iter()
        .find(|d| d.id == id)
        .ok_or_else(stale)?;
    let start = prefix_bytes(&doc.text, before)?;
    let end = start + prefix_bytes(&doc.text[start..], selected)?;
    let original = &doc.text[start..end];
    if original.is_empty() || original == replacement {
        return Err(stale());
    }
    let mut edits = HashMap::new();
    if all {
        for other in &report.documents {
            if other.text.contains(original) {
                edits.insert(other.id.clone(), other.text.replace(original, replacement));
            }
        }
    } else {
        let mut text = doc.text.clone();
        text.replace_range(start..end, replacement);
        edits.insert(doc.id.clone(), text);
    }
    Ok(edits)
}

pub fn apply_review(
    home: &Path,
    id: &str,
    expected_revision: u64,
    scope_id: &str,
    action: ReviewAction,
) -> Result<Task, ApiError> {
    let (_guard, mut task) = lock_for_edit(home, id, expected_revision)?;
    let report = inspect(home, &task)?;
    if scope_id != report.scope_id {
        return Err(stale());
    }
    let state = task.review.get_or_insert_with(ReviewState::default);
    state.approval = None;
    match action {
        ReviewAction::Undo => {
            state.edits.pop().ok_or_else(stale)?;
        }
        ReviewAction::Replace {
            fragment_ids,
            replacement,
        } => {
            state
                .edits
                .push(replace_selected(&report, fragment_ids, replacement)?);
        }
        ReviewAction::Manual {
            document_id,
            before,
            selected,
            replacement,
            all,
        } => {
            state.edits.push(manual_edits(
                &report,
                &document_id,
                &before,
                &selected,
                &replacement,
                all,
            )?);
        }
        ReviewAction::Confirm {
            version_ids,
            business_checked,
        } => {
            report.check_clean()?;
            let manual_versions = manual_versions(&report.attachments);
            if !business_checked
                || manual_versions.len() != version_ids.len()
                || manual_versions
                    .iter()
                    .any(|(id, _)| !version_ids.contains(id))
            {
                return Err(required());
            }
            state.approval = Some(Approval {
                scope_id: report.scope_id,
                revision: expected_revision,
                rules_version: report.rules_version,
                manual_versions,
            });
        }
    }
    if let Some(edits) = state.edits.last() {
        if report.documents.iter().any(|doc| doc.key.contains(':') && edits.get(&doc.id).is_some_and(|value|value.trim_start().starts_with(['=', '+', '-', '@']))) {
            return Err(ApiError::new("CSV_FORMULA", "修改会产生表格公式，请在工作副本中核对"));
        }
    }
    state.aliases = report.aliases;
    save_unlocked(home, &mut task)?;
    Ok(task)
}
