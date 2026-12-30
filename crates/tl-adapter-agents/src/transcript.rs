use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use tl_ir::{ParseStatus, RunIR, SessionRef, SourceMeta, Step, StepKind};

pub type Time = Option<DateTime<Utc>>;

pub fn timestamp(v: &Value) -> Time {
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s).ok().map(|t| t.to_utc());
    }
    let n = v.as_f64()?;
    let ms = if n.abs() >= 1e11 { n } else { n * 1000.0 };
    DateTime::from_timestamp_millis(ms.round() as i64)
}

pub fn string(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Extract visible content only. Reasoning signatures, encrypted fields and binary media stay in the source.
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(text)
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(_) => match v["type"]
            .as_str()
            .or(v["content_type"].as_str())
            .unwrap_or_default()
        {
            "input_image" | "image" | "image_url" | "image_asset_pointer" => "[图片]".into(),
            "input_audio" | "audio" => "[音频]".into(),
            "redacted_thinking" => String::new(),
            _ => string(&v["text"])
                .or_else(|| string(&v["thinking"]))
                .or_else(|| string(&v["summary_text"]))
                .map(str::to_owned)
                .unwrap_or_else(|| text(&v["parts"])),
        },
        _ => String::new(),
    }
}

pub fn output(v: &Value) -> Value {
    if v["type"] == "redacted_thinking" {
        return Value::Null;
    }
    if v.is_array() || (v.is_object() && v.get("type").is_some()) {
        let s = text(v);
        if !s.is_empty() {
            return Value::String(s);
        }
    }
    // MCP results can wrap media blocks inside a result object alongside structured data.
    match v {
        Value::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), output(v))).collect(),
        Value::Array(items) => Value::Array(items.iter().map(output).collect()),
        _ => v.clone(),
    }
}

pub struct Transcript {
    pub run: RunIR,
    calls: HashMap<String, usize>,
    results: HashSet<String>,
}

impl Transcript {
    pub fn new(session: &SessionRef, version: &str) -> Self {
        let run = RunIR {
            schema_version: 1,
            id: session.id.clone(),
            harness: session.harness.clone(),
            adapter_id: session.harness.clone(),
            adapter_version: version.to_owned(),
            model: None,
            started_at: None,
            ended_at: None,
            cwd: None,
            source: SourceMeta {
                path: session.source_path.clone(),
                adapter_version: version.to_owned(),
                status: ParseStatus::Parsed,
                error: None,
            },
            steps: vec![],
            files: vec![],
            git: None,
            extensions: Default::default(),
        };
        Self {
            run,
            calls: HashMap::new(),
            results: HashSet::new(),
        }
    }

    pub fn client(&mut self, client: &str) {
        self.run.extensions.insert("client".into(), client.into());
    }

    pub fn metadata(&mut self, row: &Value) {
        if self.run.cwd.is_none() {
            self.run.cwd =
                string(&row["cwd"]).map(|s| s.strip_prefix(r"\\?\").unwrap_or(s).to_owned());
        }
        if let Some(model) = string(&row["model"]).filter(|m| *m != "<synthetic>") {
            self.run.model = Some(model.to_owned());
        }
    }

    fn step(&mut self, kind: StepKind, ts: Time) -> &mut Step {
        let index = self.run.steps.len() as u32;
        self.run.steps.push(Step {
            index,
            kind,
            ts,
            text: None,
            tool_call_id: None,
            tool_name: None,
            args: None,
            result: None,
            is_error: None,
            duration_ms: None,
            raw_type: None,
            extensions: Default::default(),
        });
        self.run.steps.last_mut().unwrap()
    }

    pub fn message(&mut self, kind: StepKind, ts: Time, body: &str) {
        if !body.trim().is_empty() {
            self.step(kind, ts).text = Some(body.trim().into());
        }
    }

    pub fn has_call(&self, id: &str) -> bool {
        self.calls.contains_key(id)
    }

    pub fn call(&mut self, ts: Time, id: Option<&str>, name: &str, args: Value) {
        if let Some(id) = id {
            if self.calls.contains_key(id) {
                return;
            }
            self.calls.insert(id.into(), self.run.steps.len());
        }
        let step = self.step(StepKind::ToolCall, ts);
        step.tool_call_id = id.map(str::to_owned);
        step.tool_name = Some(name.to_owned());
        step.args = Some(args);
    }

    pub fn result(&mut self, ts: Time, id: Option<&str>, value: Value, error: Option<bool>) {
        if id.is_some_and(|key| !self.results.insert(key.to_owned())) {
            return;
        }
        let call = id
            .and_then(|key| self.calls.get(key))
            .and_then(|&i| self.run.steps.get(i));
        let name = call.and_then(|s| s.tool_name.clone());
        let duration = call
            .and_then(|s| s.ts)
            .zip(ts)
            .and_then(|(start, end)| (end - start).num_milliseconds().try_into().ok());
        let step = self.step(StepKind::ToolResult, ts);
        step.tool_call_id = id.map(str::to_owned);
        step.tool_name = name;
        step.result = Some(value);
        step.is_error = error;
        step.duration_ms = duration;
    }

    pub fn finish(mut self) -> RunIR {
        let times = self.run.steps.iter().filter_map(|s| s.ts);
        self.run.started_at = self.run.started_at.or_else(|| times.clone().min());
        self.run.ended_at = self.run.ended_at.or_else(|| times.max());
        self.run
    }
}
