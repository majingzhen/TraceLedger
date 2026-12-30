//! 整包复扫门禁：`rescan_dir` 与 `run_gate`。
//!
//! - 递归遍历目录（跟随普通文件，不跟随符号链接）；
//! - 文本文件用与 `redact_text` 相同的全量检测器（按 profile）扫描；
//! - 路径本身用 `redact_path_str` 口径检查（防止文件名 / 目录段含原始家目录名或业务词）；
//! - 密钥标记文件内容必须精确等于 `[REDACTED_SECRET_FILE]\n`；
//! - annotation 包内出现 `raw/` 目录、或 `artifacts/` 下出现二进制 / 非 UTF-8 文件 → FAIL。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use tl_ir::Profile;

use crate::detector::DetectCtx;
use crate::engine::{redact_path_like, redact_text};
use crate::files::{is_secret_file, SECRET_FILE_MARKER};
use crate::report::{
    set_rescan, CategoryCounts, RedactReport, ReportSummary, RescanInfo, RescanStatus,
    REPORT_SCHEMA_VERSION,
};
use crate::session_map::SessionMap;
use crate::span::CategoryId;
use crate::util::atomic_write;

/// 复扫结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RescanOutcome {
    pub status: RescanStatus,
    /// 各类别命中计数（仅含非零项）。
    pub hits_by_category: BTreeMap<CategoryId, usize>,
    pub total_hits: usize,
    /// 违规 / 命中文件（相对包根目录，`/` 分隔）。
    pub offending_files: Vec<String>,
    /// 结构化原因码：`forbidden_raw_dir` / `unexpected_secret_file_content` /
    /// `unexpected_binary` / `unreadable:<path>` / `report_rescan_failed` / `raw_secret_found`。
    pub reasons: Vec<String>,
}

impl RescanOutcome {
    fn new() -> Self {
        Self {
            status: RescanStatus::Fail,
            hits_by_category: BTreeMap::new(),
            total_hits: 0,
            offending_files: Vec::new(),
            reasons: Vec::new(),
        }
    }

    fn add_hit(&mut self, category: CategoryId, count: usize) {
        if count == 0 {
            return;
        }
        *self.hits_by_category.entry(category).or_insert(0) += count;
        self.total_hits += count;
    }

    fn push_offending(&mut self, rel: &str) {
        if !self.offending_files.iter().any(|f| f == rel) {
            self.offending_files.push(rel.to_string());
        }
    }

    fn finalize(&mut self) {
        self.status = if self.total_hits == 0 && self.reasons.is_empty() {
            RescanStatus::Pass
        } else {
            RescanStatus::Fail
        };
    }
}

/// 门禁结果：复扫结论 + 回填 `rescan` 后的报告。
#[derive(Debug, Clone, PartialEq)]
pub struct GateResult {
    pub outcome: RescanOutcome,
    pub report: RedactReport,
}

fn collect_files(
    root: &Path,
    rel: &str,
    out: &mut Vec<(String, PathBuf)>,
    raw_dirs: &mut Vec<String>,
) {
    let dir = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let Ok(read_dir) = fs::read_dir(&dir) else {
        return;
    };
    let mut entries: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        entries.push((entry.file_name().to_string_lossy().into_owned(), entry.path(), ft));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, ft) in entries {
        // 不跟随符号链接
        if ft.is_symlink() {
            continue;
        }
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{}/{}", rel, name)
        };
        if ft.is_dir() {
            if rel.is_empty() && name == "raw" {
                raw_dirs.push("raw/".to_string());
            }
            collect_files(root, &child_rel, out, raw_dirs);
        } else if ft.is_file() {
            out.push((child_rel, path));
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// 去掉报告 JSON 的 `rescan` 字段后重新序列化（紧凑），用于“除 rescan 字段外全部内容”扫描。
fn report_without_rescan(text: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(mut value) => {
            if let Some(obj) = value.as_object_mut() {
                obj.remove("rescan");
            }
            serde_json::to_string(&value).unwrap_or_else(|_| text.to_string())
        }
        Err(_) => text.to_string(),
    }
}

fn scan(root: &Path, ctx: &DetectCtx, report_exclude: Option<&Path>) -> RescanOutcome {
    let mut out = RescanOutcome::new();
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut raw_dirs: Vec<String> = Vec::new();
    collect_files(root, "", &mut files, &mut raw_dirs);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    // 禁止目录 raw/（仅 annotation）
    if !raw_dirs.is_empty() && ctx.profile == Profile::Annotation {
        out.reasons.push("forbidden_raw_dir".to_string());
        for dir in raw_dirs {
            out.push_offending(&dir);
        }
    }

    for (rel, abs) in &files {
        let mut file_hit = false;

        // 1. 路径本身（redact_path_str 口径）
        let path_red = redact_path_like(rel, ctx, &mut SessionMap::new());
        for hit in &path_red.hits {
            out.add_hit(hit.category, hit.count);
            file_hit = true;
        }

        // 2. 报告文件：排除 rescan 字段后按文本扫描
        if let Some(excluded) = report_exclude {
            if same_file(abs, excluded) {
                if let Ok(text) = fs::read_to_string(abs) {
                    let content = report_without_rescan(&text);
                    let red = redact_text(&content, ctx, &mut SessionMap::new());
                    for hit in &red.hits {
                        out.add_hit(hit.category, hit.count);
                        file_hit = true;
                    }
                }
                if file_hit {
                    out.push_offending(rel);
                }
                continue;
            }
        }

        let bytes = match fs::read(abs) {
            Ok(b) => b,
            Err(_) => {
                out.reasons.push(format!("unreadable:{}", rel));
                out.push_offending(rel);
                continue;
            }
        };

        // 3. 密钥标记文件：文件名命中密钥规则，或内容以标记开头
        let secret_name = is_secret_file(Path::new(rel));
        let starts_marker = bytes.starts_with(b"[REDACTED_SECRET_FILE]");
        if secret_name || starts_marker {
            if bytes.as_slice() != SECRET_FILE_MARKER.as_bytes() {
                out.reasons
                    .push("unexpected_secret_file_content".to_string());
                out.push_offending(rel);
            } else if file_hit {
                out.push_offending(rel);
            }
            continue;
        }

        // 4. 二进制 / 非 UTF-8 / 含 NUL
        let is_text = !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok();
        if !is_text {
            if rel.starts_with("artifacts/") {
                out.reasons.push("unexpected_binary".to_string());
                out.push_offending(rel);
            } else if file_hit {
                out.push_offending(rel);
            }
            continue;
        }

        // 5. 文本内容全量扫描
        let text = std::str::from_utf8(&bytes).expect("已判定为合法 UTF-8");
        let red = redact_text(text, ctx, &mut SessionMap::new());
        for hit in &red.hits {
            out.add_hit(hit.category, hit.count);
            file_hit = true;
        }
        if file_hit {
            out.push_offending(rel);
        }
    }

    out.finalize();
    out
}

/// 递归复扫目录。PASS 条件：零命中且无任何违规原因。
pub fn rescan_dir(dir: &Path, ctx: &DetectCtx) -> RescanOutcome {
    scan(dir, ctx, None)
}

fn scan_report_only(path: &Path, ctx: &DetectCtx) -> BTreeMap<CategoryId, usize> {
    let mut map: BTreeMap<CategoryId, usize> = BTreeMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    let red = redact_text(&text, ctx, &mut SessionMap::new());
    for hit in &red.hits {
        *map.entry(hit.category).or_insert(0) += hit.count;
    }
    map
}

fn empty_report(ctx: &DetectCtx, clock: DateTime<Utc>) -> RedactReport {
    RedactReport {
        schema_version: REPORT_SCHEMA_VERSION,
        ruleset_version: ctx.ruleset.ruleset_version.clone(),
        lexicon_hash: ctx.lexicon.hash(),
        profile: ctx.profile,
        generated_at: clock,
        summary: ReportSummary {
            total_hits: 0,
            categories: CategoryCounts::default(),
        },
        samples: Vec::new(),
        heuristics: Vec::new(),
        rescan: RescanInfo {
            status: RescanStatus::Pending,
            hits: BTreeMap::new(),
        },
    }
}

fn write_report(path: &Path, report: &RedactReport) {
    let mut text = serde_json::to_string_pretty(report).expect("报告序列化不应失败");
    text.push('\n');
    // 报告写入失败由调用方在后续步骤感知（目录不可写时整体导出失败）
    let _ = atomic_write(path, text.as_bytes());
}

fn report_rel(root: &Path, abs_report: &Path) -> String {
    if let Ok(rel) = abs_report.strip_prefix(root) {
        let s = rel.to_string_lossy().replace('\\', "/");
        if !s.is_empty() {
            return s;
        }
    }
    abs_report
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "redact_report.json".to_string())
}

/// 整包复扫门禁：
/// 1. 报告以 `rescan.status = "pending"` 写入；
/// 2. 扫描整个目录（报告文件除 `rescan` 字段外全部参与扫描，包括其余字段）；
/// 3. 回填 `status` / `hits` 并原子重写报告；
/// 4. 单独复扫更新后的报告文件，仍 PASS 才返回 PASS。
pub fn run_gate(
    staging_dir: &Path,
    report_path: &Path,
    ctx: &DetectCtx,
    clock: DateTime<Utc>,
) -> GateResult {
    let root = fs::canonicalize(staging_dir).unwrap_or_else(|_| staging_dir.to_path_buf());
    let abs_report: PathBuf = if report_path.is_absolute() {
        report_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(report_path))
            .unwrap_or_else(|_| report_path.to_path_buf())
    };

    // 读取已有报告（若存在且可解析），否则构造空报告；强制 pending 后落盘
    let mut report = fs::read_to_string(&abs_report)
        .ok()
        .and_then(|s| serde_json::from_str::<RedactReport>(&s).ok())
        .unwrap_or_else(|| empty_report(ctx, clock));
    set_rescan(&mut report, RescanStatus::Pending, BTreeMap::new());
    write_report(&abs_report, &report);

    // 全目录扫描（报告排除 rescan 字段）
    let mut outcome = scan(&root, ctx, Some(abs_report.as_path()));

    // 回填并原子重写
    set_rescan(
        &mut report,
        outcome.status,
        outcome.hits_by_category.clone(),
    );
    write_report(&abs_report, &report);

    // 再单独复扫更新后的报告文件（包含 rescan 字段）
    let report_hits = scan_report_only(&abs_report, ctx);
    if !report_hits.is_empty() {
        outcome.status = RescanStatus::Fail;
        for (category, count) in report_hits {
            outcome.add_hit(category, count);
        }
        if !outcome.reasons.iter().any(|r| r == "report_rescan_failed") {
            outcome.reasons.push("report_rescan_failed".to_string());
        }
        let rel = report_rel(&root, &abs_report);
        outcome.push_offending(&rel);
        set_rescan(
            &mut report,
            RescanStatus::Fail,
            outcome.hits_by_category.clone(),
        );
        write_report(&abs_report, &report);
    }
    outcome.finalize();

    GateResult { outcome, report }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::Lexicon;
    use crate::report::ReportBuilder;
    use crate::ruleset::RuleSet;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn builtin() -> (RuleSet, Lexicon) {
        (RuleSet::builtin().unwrap(), Lexicon::builtin().unwrap())
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU32 = AtomicU32::new(0);
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "tl_redact_gate_{}_{}_{}",
                tag,
                std::process::id(),
                n
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn write(&self, rel: &str, bytes: &[u8]) {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, bytes).unwrap();
        }

        fn write_text(&self, rel: &str, text: &str) {
            self.write(rel, text.as_bytes());
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn planted_unredacted_text_fails_with_category_and_offender() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let dir = TempDir::new("dirty");
        dir.write_text("artifacts/a.txt", "联系 13812345678 谢谢");
        let out = rescan_dir(&dir.path, &ctx);
        assert_eq!(out.status, RescanStatus::Fail);
        assert_eq!(out.hits_by_category.get(&CategoryId::Pii), Some(&1));
        assert!(out.total_hits >= 1);
        assert!(out.offending_files.contains(&"artifacts/a.txt".to_string()));

        let dir2 = TempDir::new("home");
        dir2.write_text("trajectory/run.json", "cwd /Users/alex/x");
        let out2 = rescan_dir(&dir2.path, &ctx);
        assert_eq!(out2.status, RescanStatus::Fail);
        assert_eq!(out2.hits_by_category.get(&CategoryId::PathIdentity), Some(&1));
    }

    #[test]
    fn business_word_fails_annotation_only() {
        let (rs, lx) = builtin();
        let dir = TempDir::new("biz");
        dir.write_text("docs/notes.md", "客户是星海银行，项目 Project Aurora");
        let ctx_a = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let out_a = rescan_dir(&dir.path, &ctx_a);
        assert_eq!(out_a.status, RescanStatus::Fail);
        assert!(out_a.hits_by_category.get(&CategoryId::Business).copied().unwrap_or(0) >= 2);

        let ctx_i = DetectCtx::new(&rs, &lx, Profile::Internal);
        let out_i = rescan_dir(&dir.path, &ctx_i);
        assert_eq!(out_i.status, RescanStatus::Pass);
        assert_eq!(out_i.total_hits, 0);
    }

    #[test]
    fn forbidden_filename_business_word_detected_via_path_check() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let dir = TempDir::new("pathhit");
        dir.write_text("artifacts/星海银行/readme.txt", "cleaned text");
        let out = rescan_dir(&dir.path, &ctx);
        assert_eq!(out.status, RescanStatus::Fail);
        assert_eq!(out.hits_by_category.get(&CategoryId::Business), Some(&1));
        assert!(out.offending_files.contains(&"artifacts/星海银行/readme.txt".to_string()));
    }

    #[test]
    fn synthetic_pass_package_and_gate_backfill() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let dir = TempDir::new("pass");
        dir.write_text("artifacts/docs/notes.md", "已脱敏：手机 [PHONE_1]，客户 [CLIENT_1]");
        dir.write_text("artifacts/.env", SECRET_FILE_MARKER);
        dir.write_text("manifest.json", r#"{"profile":"annotation","run_id":"run_1","files":[]}"#);
        dir.write_text("RULESET_VERSION", "1.3.0\n");
        dir.write_text("trajectory/run.redacted.json", r#"{"cwd":"/Users/[USER_HOME]/proj"}"#);

        let builder = ReportBuilder::new(&rs, &lx, Profile::Annotation);
        let report = builder.finish(crate::report::fixed_clock());
        let report_path = dir.path.join("redact_report.json");
        dir.write_text(
            "redact_report.json",
            &serde_json::to_string_pretty(&report).unwrap(),
        );

        // pending 报告直接 rescan 也应为 PASS（报告本身不含原文）
        let pre = rescan_dir(&dir.path, &ctx);
        assert_eq!(pre.status, RescanStatus::Pass, "{:?}", pre);

        let result = run_gate(&dir.path, &report_path, &ctx, crate::report::fixed_clock());
        assert_eq!(result.outcome.status, RescanStatus::Pass, "{:?}", result.outcome);
        assert_eq!(result.outcome.total_hits, 0);
        assert!(result.outcome.reasons.is_empty());
        assert_eq!(result.report.rescan.status, RescanStatus::Pass);
        assert!(result.report.rescan.hits.is_empty());

        // 落盘后的报告 rescan 已回填
        let on_disk: RedactReport =
            serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap();
        assert_eq!(on_disk.rescan.status, RescanStatus::Pass);
        // 幂等：对 PASS 包再跑 rescan_dir 仍 PASS
        let again = rescan_dir(&dir.path, &ctx);
        assert_eq!(again.status, RescanStatus::Pass);
        assert_eq!(again.total_hits, 0);
    }

    #[test]
    fn gate_fails_on_binary_under_artifacts_raw_dir_and_tampered_secret_file() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);

        // artifacts 下二进制
        let dir = TempDir::new("bin");
        dir.write("artifacts/x.bin", &[0x00, 0x01, 0x02, 0xFF]);
        dir.write_text("redact_report.json", "{}");
        let res = run_gate(
            &dir.path,
            &dir.path.join("redact_report.json"),
            &ctx,
            crate::report::fixed_clock(),
        );
        assert_eq!(res.outcome.status, RescanStatus::Fail);
        assert!(res.outcome.reasons.contains(&"unexpected_binary".to_string()));
        assert!(res.outcome.offending_files.contains(&"artifacts/x.bin".to_string()));

        // annotation 包内 raw/
        let dir_raw = TempDir::new("rawdir");
        dir_raw.write_text("raw/a.txt", "已脱敏文本");
        dir_raw.write_text("redact_report.json", "{}");
        let res = run_gate(
            &dir_raw.path,
            &dir_raw.path.join("redact_report.json"),
            &ctx,
            crate::report::fixed_clock(),
        );
        assert_eq!(res.outcome.status, RescanStatus::Fail);
        assert!(res.outcome.reasons.contains(&"forbidden_raw_dir".to_string()));

        // internal 档允许 raw/（内容仍须干净）
        let ctx_i = DetectCtx::new(&rs, &lx, Profile::Internal);
        let res_i = run_gate(
            &dir_raw.path,
            &dir_raw.path.join("redact_report.json"),
            &ctx_i,
            crate::report::fixed_clock(),
        );
        assert_eq!(res_i.outcome.status, RescanStatus::Pass, "{:?}", res_i.outcome);

        // 密钥文件内容被篡改
        let dir_sec = TempDir::new("sec");
        dir_sec.write_text("artifacts/.env", "[REDACTED_SECRET_FILE]\nSECRET=leak-value");
        dir_sec.write_text("redact_report.json", "{}");
        let res = run_gate(
            &dir_sec.path,
            &dir_sec.path.join("redact_report.json"),
            &ctx,
            crate::report::fixed_clock(),
        );
        assert_eq!(res.outcome.status, RescanStatus::Fail);
        assert!(res
            .outcome
            .reasons
            .contains(&"unexpected_secret_file_content".to_string()));
        assert!(res.outcome.offending_files.contains(&"artifacts/.env".to_string()));
        // 篡改后的密钥正文不得出现在报告里
        let report_json = serde_json::to_string(&res.report).unwrap();
        assert!(!report_json.contains("leak-value"));
    }

    #[test]
    fn gate_detects_raw_secret_inside_report_body() {
        let (rs, lx) = builtin();
        let ctx = DetectCtx::new(&rs, &lx, Profile::Annotation);
        let dir = TempDir::new("badreport");
        dir.write_text("artifacts/a.txt", "cleaned");
        let mut report = ReportBuilder::new(&rs, &lx, Profile::Annotation)
            .finish(crate::report::fixed_clock());
        report.samples.push(crate::report::ReportSample {
            category: CategoryId::Pii,
            rule_id: "pii.phone_cn".into(),
            placeholder: "[PHONE_1]".into(),
            count: 1,
            excerpt: "原文 13812345678".into(),
        });
        let report_path = dir.path.join("redact_report.json");
        fs::write(&report_path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
        let res = run_gate(&dir.path, &report_path, &ctx, crate::report::fixed_clock());
        assert_eq!(res.outcome.status, RescanStatus::Fail);
        assert!(res.outcome.hits_by_category.get(&CategoryId::Pii).copied().unwrap_or(0) >= 1);
        assert!(res.outcome.offending_files.contains(&"redact_report.json".to_string()));
        // 报告回填 FAIL：全目录扫描与报告单文件复扫各计 1 次
        assert_eq!(res.report.rescan.status, RescanStatus::Fail);
        assert!(res.report.rescan.hits.get(&CategoryId::Pii).copied().unwrap_or(0) >= 1);
    }
}
