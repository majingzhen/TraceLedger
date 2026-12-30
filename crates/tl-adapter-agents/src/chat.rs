use crate::{
    parse_error,
    transcript::{string, text, timestamp, Transcript},
    unreadable,
};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use tl_ir::{AdapterError, SessionRef, StepKind};

#[derive(Deserialize)]
struct Header<'a> {
    id: Option<String>,
    conversation_id: Option<String>,
    uuid: Option<String>,
    title: Option<String>,
    name: Option<String>,
    #[serde(borrow)]
    mapping: Option<&'a RawValue>,
    #[serde(borrow)]
    chat_messages: Option<&'a RawValue>,
}

// Keep byte ranges, never a second in-memory copy of an entire chat history. On a cache miss
// only the requested conversation is decoded, even if the export contains thousands of chats.
#[derive(Default)]
pub struct ExportIndex(Mutex<HashMap<PathBuf, FileIndex>>);

struct FileIndex {
    modified: SystemTime,
    size: u64,
    sessions: Vec<SessionRef>,
    ranges: HashMap<String, (u64, u64)>,
}

impl FileIndex {
    fn build(
        path: &Path,
        harness: &str,
        modified: SystemTime,
        size: u64,
    ) -> Result<Self, AdapterError> {
        let bytes = fs::read(path).map_err(|e| unreadable(path, e))?;
        let json = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        let records: Vec<&RawValue> = serde_json::from_slice(json).map_err(parse_error)?;
        let mut sessions = Vec::new();
        let mut ranges = HashMap::new();
        for (i, record) in records.into_iter().enumerate() {
            let raw = record.get();
            let header: Header = serde_json::from_str(raw).map_err(parse_error)?;
            if (harness == "chatgpt" && header.mapping.is_none())
                || (harness == "claude_desktop" && header.chat_messages.is_none())
            {
                continue;
            }
            let key = header
                .conversation_id
                .or(header.uuid)
                .or(header.id)
                .unwrap_or_else(|| i.to_string());
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let id = format!("{harness}:{name}/{key}");
            if ranges.contains_key(&id) {
                continue;
            }
            let start = raw.as_ptr() as usize - bytes.as_ptr() as usize;
            ranges.insert(id.clone(), (start as u64, raw.len() as u64));
            sessions.push(SessionRef {
                id,
                harness: harness.into(),
                source_path: path.display().to_string(),
                title: header
                    .title
                    .or(header.name)
                    .filter(|s| !s.trim().is_empty()),
                started_at: None,
                ended_at: None,
            });
        }
        Ok(Self {
            modified,
            size,
            sessions,
            ranges,
        })
    }
}

impl ExportIndex {
    fn lookup<T>(
        &self,
        path: &Path,
        harness: &str,
        f: impl FnOnce(&FileIndex) -> T,
    ) -> Result<T, AdapterError> {
        let meta = fs::metadata(path).map_err(|e| unreadable(path, e))?;
        let modified = meta.modified().map_err(|e| unreadable(path, e))?;
        let mut files = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = files
            .get(path)
            .filter(|index| index.modified == modified && index.size == meta.len())
        {
            return Ok(f(index));
        }
        let index = FileIndex::build(path, harness, modified, meta.len())?;
        let result = f(&index);
        files.insert(path.to_owned(), index);
        Ok(result)
    }

    pub fn discover(&self, path: &Path, harness: &str) -> Result<Vec<SessionRef>, AdapterError> {
        self.lookup(path, harness, |index| index.sessions.clone())
    }

    pub fn read(&self, path: &Path, session: &SessionRef) -> Result<Value, AdapterError> {
        let (start, size) = self
            .lookup(path, &session.harness, |index| {
                index.ranges.get(&session.id).copied()
            })?
            .ok_or(AdapterError::NotFound)?;
        let mut file = File::open(path).map_err(|e| unreadable(path, e))?;
        file.seek(SeekFrom::Start(start))
            .map_err(|e| unreadable(path, e))?;
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(size)
            .read_to_end(&mut bytes)
            .map_err(|e| unreadable(path, e))?;
        serde_json::from_slice(&bytes).map_err(parse_error)
    }
}

pub fn parse_gpt(t: &mut Transcript, chat: &Value) {
    t.client("ChatGPT 导出");
    t.run.started_at = timestamp(&chat["create_time"]);
    t.run.ended_at = timestamp(&chat["update_time"]);
    t.run.model = string(&chat["default_model_slug"]).map(str::to_owned);
    let Some(nodes) = chat["mapping"].as_object() else {
        return;
    };
    // Regenerated answers are siblings. Follow the active branch back to its root.
    let mut key = string(&chat["current_node"])
        .filter(|key| nodes.contains_key(*key))
        .or_else(|| {
            nodes
                .iter()
                .filter(|(_, n)| n["message"].is_object())
                .max_by_key(|(_, n)| timestamp(&n["message"]["create_time"]))
                .map(|(k, _)| k.as_str())
        });
    let mut seen = HashSet::new();
    let mut messages = Vec::new();
    while let Some(id) = key {
        if !seen.insert(id) {
            break;
        }
        let Some(node) = nodes.get(id) else { break };
        messages.push(&node["message"]);
        key = string(&node["parent"]);
    }
    let mut pending = None;
    for msg in messages.into_iter().rev() {
        let meta = &msg["metadata"];
        if meta["is_visually_hidden_from_conversation"] == true {
            continue;
        }
        let ts = timestamp(&msg["create_time"]);
        let body = text(&msg["content"]);
        let tool = string(&msg["recipient"]).filter(|n| *n != "all");
        let id = string(&meta["tool_call_id"]).or_else(|| string(&meta["invocation_id"]));
        match string(&msg["author"]["role"]) {
            Some("user") => t.message(StepKind::User, ts, &body),
            Some("assistant") => {
                if let Some(model) = string(&meta["model_slug"]) {
                    t.run.model = Some(model.into());
                }
                if let Some(name) = tool {
                    pending = id.or_else(|| string(&msg["id"]));
                    t.call(
                        ts,
                        pending,
                        name,
                        serde_json::from_str(&body).unwrap_or(Value::String(body)),
                    );
                } else if msg["content"]["content_type"] == "reasoning_recap" {
                    t.message(StepKind::Reasoning, ts, &body);
                } else {
                    t.message(StepKind::Assistant, ts, &body);
                }
            }
            Some("tool") => t.result(ts, id.or(pending.take()), body.into(), None),
            _ => {}
        }
    }
}
