//! Job 包组装（Packager）：staging 目录、manifest、报告与产物落盘。
//!
//! 会话包与工作任务包使用各自的核准清单。复扫和最终发布由应用层编排。

pub mod delivery;
pub mod manifest;
pub mod package;

pub use manifest::{
    Manifest, ManifestFile, ManifestMeta, PackageAction, PackageParseStatus, PACKAGE_SCHEMA_VERSION,
};
pub use package::{
    create_package, is_safe_rel_path, safe_file_stem, PackError, PackageFile, PackageInput,
    RedactedDiff, RedactedGitPackage, StagedPackage,
};
