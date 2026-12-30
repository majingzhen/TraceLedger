//! RunIR、公共类型与 Adapter 契约（无文件 IO，只依赖 serde / serde_json / chrono）。

pub mod adapter;
pub mod model;

pub use adapter::{AdapterError, ArchiveFile, ArchivedSession, HarnessAdapter, ParseOutput};
pub use model::{
    FileRef, FileRole, GitCommit, GitDiffRef, GitInfo, ParseStatus, Profile, RunIR, SessionRef,
    SourceMeta, Step, StepKind,
};
