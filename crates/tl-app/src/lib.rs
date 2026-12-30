//! 应用服务层：配置、规则词表、扫描索引、预检、导出任务、历史与 IPC DTO。

pub mod archive;
pub mod agent_launch;
pub mod capture;
pub mod native_trace;
pub mod workspace_snapshot;
pub mod collector;
pub mod credentials;
pub mod delivery;
pub mod dto;
pub mod export_job;
pub mod git_align;
pub mod harbor_task;
pub mod harbor_runner;
pub mod history;
pub mod index;
pub mod materials;
pub mod material_review;
pub mod model_settings;
pub mod model_jobs;
mod model_scope;
pub mod paths;
pub mod preflight;
pub mod query;
pub mod registry;
pub mod rules;
pub mod scan;
pub mod service;
pub mod settings;
pub mod tasks;
pub mod task_sources;
pub mod task_analysis;

pub use collector::{collect_artifacts, collect_into_run, CollectedFile, CollectionResult};
pub use dto::{
    AboutDto, ApiError, CategoryDto, ExportBatchResult, ExportHistoryItemDto, ExportHistoryPageDto,
    ExportJobError, ExportJobResult, ExportJobStats, ExportJobStatus, ExportProgress, ExportRequest,
    ExportStage, JobState, MaterialRole, MaterialUse, MaterialVersion, Task, TaskEdit,
    LexiconDto, ParseLexiconResult, PreflightDto, PreflightSession, RiskItem, RulesetSummaryDto,
    ScanDonePayload, SessionGitDto, SessionListDto, SessionRunDto, SessionSourceInfo, SourceProbeDto,
    StageState, StartExportResponse, StartScanResponse, StatusCounts, ValidationIssueDto,
    WillSkipItem, WillWriteItem,
};
pub use export_job::{run_export, ExportManager};
pub use git_align::{
    align_and_attach, align_git, align_git_with_program, attach_alignment, GitError,
    DIFF_PATCH_MAX_BYTES, DIFF_TRUNCATED_MARK,
};
pub use history::{
    append_history, clear_history, find_by_job_id, history_path, latest_for_session, list_history,
    load_history, save_history, ExportHistory, HistoryEntry, HISTORY_MAX_ENTRIES,
    HISTORY_SCHEMA_VERSION,
};
pub use index::{
    cache_dir, compute_cache_key, index_path, load_index, load_run_cache, run_cache_path, runs_dir,
    save_index, write_run_cache, SessionEntry, SessionIndex, SourceEntry, INDEX_SCHEMA_VERSION,
};
pub use paths::{
    atomic_write, default_out_dir, default_tl_home, ensure_home_dirs, resolve_out_dir,
    tl_home_from_env, user_home,
};
pub use preflight::run_preflight;
pub use service::{
    about, latest_report, list_sessions, preflight, probe_sources, read_report_json, session_git,
    session_run, session_source_info, test_source, update_settings_patch,
};
pub use query::{query_sessions, IndexQuery, TimeRange};
pub use registry::{AdapterRegistry, RootProbe, RootProbeStatus};
pub use rules::{
    display_ruleset_version, export_lexicon_yaml_text, lexicon_dto, load_active_lexicon,
    parse_lexicon_yaml_text, read_lexicon_file, ruleset_summary, save_lexicon_entries,
    write_lexicon_file,
};
pub use scan::{load_run_for_entry, refresh_traces, scan, ScanProgress, ScanSummary};
pub use settings::{AppSettings, SettingsStore, Theme};
