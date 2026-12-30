//! 脱敏引擎：规则集 / 词表、检测、SessionMap、JSON / Diff / 文件脱敏、报告与整包复扫。
//!
//! 依赖方向约束（T1-11 架构测试强制）：只允许依赖 `tl-ir`，禁止依赖 `tl-pack`、
//! 任何 `tl-adapter-*`、`tl-app`、`src-tauri`。

pub mod detector;
pub mod detectors;
pub mod diff;
pub mod engine;
pub mod files;
pub mod gate;
pub mod heuristics;
pub mod json_redact;
pub mod lexicon;
pub mod path_redact;
pub mod report;
pub mod ruleset;
pub mod session_map;
pub mod span;
pub mod validate;

mod util;

pub use detector::{DetectCtx, Detector};
pub use diff::redact_diff;
pub use engine::{redact_path_like, redact_text, redact_text_with_detectors, Hit, RedactedText};
pub use files::{
    decide_files, preview_file_action, BigFileThreshold, BinaryPolicy, FileAction, FileInput,
    FileOutcome, FilePolicy, PreviewAction, SECRET_FILE_MARKER,
};
pub use gate::{rescan_dir, run_gate, GateResult, RescanOutcome};
pub use heuristics::{scan_heuristics, HeuristicInput, HeuristicItem};
pub use json_redact::{redact_json_text, redact_json_text_with_hits, redact_json_value};
pub use lexicon::{
    lexicon_path, load_lexicon, load_or_init_lexicon, save_lexicon, EntryType, Label, Lexicon,
    LexiconEntry,
};
pub use path_redact::redact_path_str;
pub use report::{
    set_rescan, CategoryCounts, RedactReport, ReportBuilder, ReportSample, RescanInfo,
    RescanStatus,
};
pub use ruleset::{Category, ProfileToggles, ProfilesConfig, Rule, RuleSet};
pub use session_map::SessionMap;
pub use span::{CategoryId, PlaceholderType, RawSpan};
pub use validate::{validate_lexicon, validate_ruleset, ConfigError, ValidationIssue};
