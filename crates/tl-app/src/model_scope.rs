//! 在本机从复核副本建立选区，分段 ID 与文档位置分开，模型只接收前者。
use crate::{
    material_review::{digest, inspect},
    model_settings::{denied, stale, Purpose},
    ApiError, Task,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tl_ir::Profile;
use tl_redact::{
    detectors::path_identity::local_paths, redact_text, DetectCtx, RuleSet, SessionMap,
};

#[derive(Debug, Serialize)]
pub struct ModelScope {
    pub scope_id: String,
    pub segments: Vec<ModelSegment>,
}
#[derive(Debug, Serialize)]
pub struct ModelSegment {
    pub segment_id: String,
    pub label: String,
    pub role: String,
    pub text: String,
    pub document_id: Option<String>,
    pub row: Option<usize>,
    pub source_text: Option<String>,
    pub source_start: usize,
    #[serde(skip)]
    pub(crate) link_index: Option<usize>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedSegment {
    pub segment_id: String,
    pub text: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSelection {
    pub purpose: Purpose,
    pub service_id: String,
    pub service_version: u64,
    pub credential_id: Option<String>,
    pub model: String,
    pub scope_id: String,
    pub pasted: Vec<String>,
    pub segments: Vec<SelectedSegment>,
}

fn mask(text: &str, ctx: &DetectCtx, map: &mut SessionMap) -> String {
    let mut sanitized = String::new();
    let mut cursor = 0;
    for range in local_paths(text) {
        sanitized.push_str(&text[cursor..range.start]);
        sanitized.push_str("[本机路径]");
        cursor = range.end;
    }
    sanitized.push_str(&text[cursor..]);
    redact_text(&sanitized, ctx, map).text
}

fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest.char_indices().nth(6000).map_or(rest.len(), |(i, _)| i);
        let (piece, tail) = rest.split_at(end);
        rest = tail;
        Some(piece)
    })
}

pub(crate) fn scope(
    home: &Path,
    task: &Task,
    purpose: Purpose,
    pasted: &[String],
) -> Result<ModelScope, ApiError> {
    build_scope(home, task, purpose, pasted).map(|(scope, _)| scope)
}

fn build_scope(
    home: &Path,
    task: &Task,
    purpose: Purpose,
    pasted: &[String],
) -> Result<(ModelScope, SessionMap), ApiError> {
    if !matches!(
        purpose,
        Purpose::Redact | Purpose::Analyze | Purpose::Compose
    ) || (purpose != Purpose::Redact && !pasted.is_empty())
    {
        return Err(denied());
    }
    let mut review = inspect(home, task)?;
    let rules = RuleSet::builtin().map_err(|_| stale())?;
    let lexicon = crate::load_active_lexicon(home)
        .map_err(|_| stale())?
        .lexicon;
    let ctx = DetectCtx::new(&rules, &lexicon, Profile::Annotation);
    let mut segments = Vec::new();
    let mut push = |key: &str,
                    label: &str,
                    role: &str,
                    text: &str,
                    document_id: Option<String>,
                    row: Option<usize>,
                    link_index: Option<usize>| {
        let masked = mask(text, &ctx, &mut review.aliases);
        let mut offset = 0;
        for (n, piece) in pieces(&masked).enumerate() {
            let source_start = offset;
            offset += piece.encode_utf16().count();
            if piece.trim().is_empty() {
                continue;
            }
            let segment_id = digest(format!("{}:{key}:{n}", task.task_id).as_bytes());
            segments.push(ModelSegment {
                segment_id,
                role: role.into(),
                label: if piece.len() == masked.len() {
                    label.into()
                } else {
                    format!("{label} · 第 {} 段", n + 1)
                },
                text: piece.into(),
                document_id: document_id.clone(),
                row,
                source_start,
                link_index,
                source_text: if purpose != Purpose::Redact {
                    None
                } else if text == masked {
                    Some(piece.into())
                } else if masked == piece {
                    Some(text.into())
                } else {
                    None
                },
            });
        }
    };
    for doc in &review.documents {
        if doc.key.starts_with("name-") || task.manual_fields.contains(&doc.key) {
            continue;
        }
        if doc.key.contains(':') && doc.text.trim_start().starts_with(['=', '+', '-', '@']) {
            continue;
        }
        let version = doc.key.split(':').next().unwrap_or_default();
        let role = match task
            .uses
            .iter()
            .find(|u| u.version_id == version)
            .map(|u| u.role)
        {
            Some(crate::MaterialRole::Input) => "input",
            Some(crate::MaterialRole::Output) => "output",
            Some(crate::MaterialRole::Answer) => "answer",
            None => doc.key.as_str(),
        };
        push(
            &doc.id,
            &doc.label,
            role,
            &doc.text,
            Some(doc.id.clone()),
            None,
            None,
        );
    }
    for (i, text) in pasted.iter().enumerate() {
        push(
            &format!("paste-{i}"),
            &format!("粘贴内容 · 第 {} 行", i + 1),
            "pasted",
            text,
            None,
            Some(i),
            None,
        );
    }
    if matches!(purpose, Purpose::Analyze | Purpose::Compose) {
        let steps = crate::task_sources::checked_steps(home, &task.trace_links)?;
        for (index, (turn, step)) in steps.iter().enumerate() {
            let (kind, content) = match step.kind {
                tl_ir::StepKind::User => ("消息", step.text.as_deref()),
                tl_ir::StepKind::ToolCall => ("工具名", step.tool_name.as_deref()),
                _ => continue,
            };
            let Some(text) = content else { continue };
            let link = &task.trace_links[index];
            let key = format!("{}:{}", link.source_digest, link.step_digest);
            let label = format!(
                "{} · 第 {turn} 轮 · 步骤 {} · {kind}",
                link.session_id, link.step_index
            );
            let role = if step.kind == tl_ir::StepKind::User {
                "user"
            } else {
                "tool_name"
            };
            push(&key, &label, role, text, None, None, Some(index));
        }
    }
    let binding = (
        &task.task_id,
        task.revision,
        purpose,
        &review.scope_id,
        &task.trace_links,
        &task.manual_fields,
        pasted,
        &segments,
    );
    let scope_id = digest(&serde_json::to_vec(&binding).map_err(|_| stale())?);
    Ok((ModelScope { scope_id, segments }, review.aliases))
}

pub(crate) fn checked_segments(
    home: &Path,
    task: &Task,
    selection: &mut ModelSelection,
) -> Result<Vec<String>, ApiError> {
    // 编辑新增的敏感值与材料、历史消息及粘贴行共用一张本机代号表。
    let (current, mut map) = build_scope(home, task, selection.purpose, &selection.pasted)?;
    if current.scope_id != selection.scope_id {
        return Err(stale());
    }
    let allowed: HashMap<_, _> = current
        .segments
        .iter()
        .map(|s| (s.segment_id.as_str(), s))
        .collect();
    let mut seen = HashSet::new();
    let rules = RuleSet::builtin().map_err(|_| stale())?;
    let lexicon = crate::load_active_lexicon(home)
        .map_err(|_| stale())?
        .lexicon;
    let ctx = DetectCtx::new(&rules, &lexicon, Profile::Annotation);
    if selection.segments.is_empty() {
        return Err(denied());
    }
    let mut roles = Vec::new();
    for segment in &mut selection.segments {
        let id = segment.segment_id.as_str();
        let Some(&local) = allowed.get(id) else {
            return Err(denied());
        };
        if !seen.insert(id) || segment.text.trim().is_empty() || segment.text.chars().count() > 6000
        {
            return Err(denied());
        }
        if local.text != segment.text {
            segment.text = mask(&segment.text, &ctx, &mut map)
        }
        roles.push(local.role.clone());
    }
    Ok(roles)
}
