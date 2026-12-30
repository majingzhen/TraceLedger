//! Local Codex and Claude transcripts, including legacy conversation exports.
mod chat;
mod claude;
mod codex;
mod transcript;

use serde_json::Value;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tl_ir::{AdapterError, HarnessAdapter, ParseOutput, SessionRef};
use transcript::Transcript;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Codex,
    ChatGpt,
    ClaudeCode,
    ClaudeDesktop,
}

pub struct AgentAdapter {
    source: Source,
    exports: chat::ExportIndex,
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn desktop_root(name: &str, home: &Path) -> PathBuf {
    if cfg!(windows) {
        env_path("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming"))
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"))
    }
    .join(name)
}

fn unreadable(path: &Path, error: std::io::Error) -> AdapterError {
    AdapterError::Unreadable {
        path: path.display().to_string(),
        reason: error.to_string(),
    }
}

fn parse_error(error: serde_json::Error) -> AdapterError {
    AdapterError::Parse {
        message: error.to_string(),
    }
}

fn collect_logs(
    root: &Path,
    depth: usize,
    audit_only: bool,
    files: &mut Vec<PathBuf>,
) -> Result<(), AdapterError> {
    for item in fs::read_dir(root).map_err(|e| unreadable(root, e))? {
        let item = item.map_err(|e| unreadable(root, e))?;
        let kind = item.file_type().map_err(|e| unreadable(&item.path(), e))?;
        let path = item.path();
        if kind.is_dir() && depth > 0 {
            collect_logs(&path, depth - 1, audit_only, files)?;
        } else if kind.is_file()
            && path.extension().is_some_and(|ext| ext == "jsonl")
            && item.file_name() != "history.jsonl"
            && (!audit_only || item.file_name() == "audit.jsonl")
        {
            files.push(path);
        }
    }
    Ok(())
}

impl AgentAdapter {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            exports: chat::ExportIndex::default(),
        }
    }

    fn files(&self, root: &Path) -> Result<Vec<PathBuf>, AdapterError> {
        if !root.try_exists().map_err(|e| unreadable(root, e))? {
            return Err(AdapterError::NotFound);
        }
        let mut files = Vec::new();
        match self.source {
            Source::Codex => {
                let mut nested = false;
                for dir in ["sessions", "archived_sessions"] {
                    let path = root.join(dir);
                    if path.is_dir() {
                        nested = true;
                        collect_logs(&path, 4, false, &mut files)?;
                    }
                }
                if !nested && !root.ends_with(".codex") {
                    collect_logs(root, 4, false, &mut files)?;
                }
            }
            Source::ClaudeCode => {
                let projects = root.join("projects");
                // Main conversations only. The subagents/ directory contains nested traces.
                if projects.is_dir() {
                    collect_logs(&projects, 1, false, &mut files)?;
                } else if !root.ends_with(".claude") {
                    collect_logs(root, 1, false, &mut files)?;
                }
            }
            Source::ClaudeDesktop => {
                for name in ["claude-code-sessions", "local-agent-mode-sessions"] {
                    let dir = root.join(name);
                    if dir.is_dir() {
                        collect_logs(&dir, 7, name == "local-agent-mode-sessions", &mut files)?;
                    }
                }
                if root.ends_with("claude-code-sessions")
                    || root.ends_with("local-agent-mode-sessions")
                {
                    collect_logs(
                        root,
                        7,
                        root.ends_with("local-agent-mode-sessions"),
                        &mut files,
                    )?;
                } else if root.join("audit.jsonl").is_file() {
                    files.push(root.join("audit.jsonl"));
                }
            }
            Source::ChatGpt => {}
        }
        if matches!(self.source, Source::ChatGpt | Source::ClaudeDesktop) {
            for item in fs::read_dir(root).map_err(|e| unreadable(root, e))? {
                let item = item.map_err(|e| unreadable(root, e))?;
                let name = item.file_name();
                let name = name.to_string_lossy();
                if (name == "conversations.json"
                    || (name.starts_with("conversations-") && name.ends_with(".json")))
                    && item.file_type().is_ok_and(|t| t.is_file())
                {
                    files.push(item.path());
                }
            }
        }
        files.sort();
        Ok(files)
    }
}

impl HarnessAdapter for AgentAdapter {
    fn id(&self) -> &str {
        match self.source {
            Source::Codex => "codex",
            Source::ChatGpt => "chatgpt",
            Source::ClaudeCode => "claude_code",
            Source::ClaudeDesktop => "claude_desktop",
        }
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn default_roots(&self) -> Vec<PathBuf> {
        let Some(home) = env_path("USERPROFILE").or_else(|| env_path("HOME")) else {
            return vec![];
        };
        vec![match self.source {
            Source::Codex => env_path("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            Source::ClaudeCode => {
                env_path("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"))
            }
            Source::ChatGpt => return vec![],
            Source::ClaudeDesktop => desktop_root("Claude", &home),
        }]
    }

    fn monitor_changes(&self) -> bool {
        true
    }

    fn discover(&self, root: &Path) -> Result<Vec<SessionRef>, AdapterError> {
        let mut sessions = Vec::new();
        for path in self.files(root)? {
            if path.extension().is_some_and(|ext| ext == "json") {
                sessions.extend(self.exports.discover(&path, self.id())?);
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            sessions.push(SessionRef {
                id: format!("{}:{}", self.id(), relative),
                harness: self.id().into(),
                source_path: path.display().to_string(),
                title: None,
                started_at: None,
                ended_at: None,
            });
        }
        Ok(sessions)
    }

    fn parse(&self, session: &SessionRef) -> Result<ParseOutput, AdapterError> {
        let path = Path::new(&session.source_path);
        let mut transcript = Transcript::new(session, self.version());
        if path.extension().is_some_and(|ext| ext == "json") {
            let conversation = self.exports.read(path, session)?;
            match self.source {
                Source::ChatGpt => chat::parse_gpt(&mut transcript, &conversation),
                Source::ClaudeDesktop => claude::parse_export(&mut transcript, &conversation),
                _ => return Err(AdapterError::NotFound),
            }
        } else {
            let file = File::open(path).map_err(|e| unreadable(path, e))?;
            let mut events = codex::Events::default();
            let mut seen = std::collections::HashSet::new();
            let mut valid = false;
            let mut invalid = None;
            for line in BufReader::new(file).lines() {
                let line = line.map_err(|e| unreadable(path, e))?;
                let line = line.trim_start_matches('\u{feff}').trim();
                if line.is_empty() {
                    continue;
                }
                // The recorder may still be appending the last line. Keep completed turns.
                let row = match serde_json::from_str::<Value>(line) {
                    Ok(row) => row,
                    Err(e) => {
                        invalid = Some(e);
                        continue;
                    }
                };
                valid = true;
                if self.source == Source::Codex {
                    events.push(&mut transcript, &row);
                } else {
                    claude::parse_row(
                        &mut transcript,
                        &row,
                        self.source == Source::ClaudeDesktop,
                        &mut seen,
                    );
                }
            }
            if !valid {
                if let Some(e) = invalid {
                    return Err(parse_error(e));
                }
            }
            if self.source == Source::Codex {
                events.finish(&mut transcript);
            }
        }
        Ok(ParseOutput::Parsed(transcript.finish()))
    }
}
