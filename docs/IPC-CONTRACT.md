# IPC 契约（IPC-CONTRACT）

> 权威实现：Rust `crates/tl-app/src/dto.rs`（序列化结构）与 `src-tauri/src/commands.rs`（命令注册）；
> 前端 TS 镜像：`src/api/types.ts`；唯一 `invoke` 出口：`src/api/index.ts`（`VITE_USE_MOCK=true` 时走 `src/api/mock.ts`，行为与本契约一致）。
>
> 约定：
> - 命令名与所有参数键均为 `snake_case`（Tauri 命令使用 `rename_all = "snake_case"`）。
> - 时间字段为 RFC3339 UTC 字符串；可空字段在 JSON 中为 `null` 或省略（`skip_serializing_if`）。
> - 所有命令错误统一为 `ApiError`：`{ "code": string, "message": string, "detail"?: string, "issues"?: ValidationIssue[] }`，`message` 为中文可读文案；`detail` 仅用于诊断，不含敏感原文；`issues` 仅在词表校验失败（`LEXICON_INVALID`）时提供，逐条定位 `index`/`field`/`code`。
> - 轨迹扫描、复核与导出默认在本机完成。模型辅助、指定 Agent 采集和评测由用户主动发起，相关服务与授权范围见下文。

## 1. 错误码

| code | 含义 | 典型触发 |
| --- | --- | --- |
| `EMPTY_SELECTION` | 导出请求未选择会话 | `preflight` / `start_export` 的 `session_ids` 为空 |
| `SESSION_NOT_FOUND` | 索引中不存在该会话 | `get_session_run`、`get_session_source_info`、`preflight` |
| `SESSION_FAILED` | 会话解析失败，不可导出 | `start_export` 选中 `status=failed` 的会话 |
| `INDEX_NOT_FOUND` | 尚无扫描索引 | 导出/读取需要索引时 |
| `SCAN_BUSY` | 已有扫描任务运行中 | 并发 `start_scan` |
| `EXPORT_BUSY` | 已有导出批次运行中 | 并发 `start_export` |
| `LEXICON_INVALID` | 业务词表校验失败 | `preflight` / `start_export`（列入阻断或直接报错） |
| `RULESET_INVALID` | 内置规则集异常 | 读取规则摘要/导出前校验 |
| `INVALID_SETTINGS` | 设置值非法 | `update_settings` |
| `INVALID_ARGUMENT` | 参数非法（如空路径） | `open_local_path`、`save_lexicon` |
| `REPORT_NOT_FOUND` | 产物目录或报告不存在 | `read_report_json`（文案固定：「产物目录已不存在，仅显示历史摘要」） |
| `REPORT_INVALID` | 报告 JSON 损坏 | `read_report_json` |
| `OPEN_FAILED` | 系统打开本地路径失败 | `open_local_path` |
| `LOAD_RUN_FAILED` | 读取/解析会话 RunIR 失败 | `get_session_run` |
| `LEXICON_SAVE_FAILED` / `LEXICON_EXPORT_FAILED` | 词表写入/导出失败 | `save_lexicon` / `export_lexicon_yaml` |
| `LEXICON_READ_FAILED` | 读取待导入词表文件失败（非 `.yaml/.yml`、非文件、过大 >2 MB、不可读） | `read_lexicon_file` |
| `LEXICON_WRITE_FAILED` | 导出词表文件失败（目标目录不存在/不可写） | `write_lexicon_file` |
| `HISTORY_CLEAR_FAILED` | 清空导出历史失败（写 `export_history.json` 失败） | `clear_export_history` |
| `IO` / `INTERNAL` | 文件系统或内部状态异常 | 兜底 |

> 说明：`scan` 内部对单源/单会话错误做降级记录（`sources[].status`、`sessions[].status=failed`），不抛到顶层；`start_scan` 本身只可能返回 `SCAN_BUSY`。

## 2. 命令一览（注册顺序同 `main.rs`）

| # | 命令 | 参数 | 返回 | 说明 |
| --- | --- | --- | --- | --- |
| 1 | `get_settings` | — | `AppSettings` | 读取 `<home>/config.json`（缺失/损坏回退默认） |
| 2 | `update_settings` | `{ patch: object }` | `AppSettings` | 仅合并白名单字段并校验 |
| 3 | `test_source` | `{ harness, path }` | `TestSourceResult` | 探测指定根（只读） |
| 4 | `get_about` | — | `AboutDto` | 版本、规则集版本、词表哈希与离线说明 |
| 5 | `probe_sources` | — | `SourceProbeDto[]` | 探测内置数据源根（含索引计数，只读） |
| 6 | `start_scan` | — | `{ job_id }` | 后台线程扫描；立即返回 |
| 6a | `refresh_traces` | — | `string[] \| null` | 刷新 Codex 和 Claude 的会话索引，返回新增或更新的会话 ID。无变化或扫描忙时返回 `null` |
| 7 | `cancel_scan` | `{ job_id }` | `boolean` | 置取消标志；取消时不写索引 |
| 8 | `list_sessions` | `{ query: IndexQuery }` | `SessionListDto` | 按索引查询（AND 条件） |
| 9 | `get_session_run` | `{ session_id }` | `SessionRunDto` | 详情：索引条目 + RunIR（仅 parsed，不含 Git 对齐）+ 采集文件 |
| 9a | `get_session_git` | `{ session_id }` | `{ git: GitInfo \| null, reason: string \| null }` | Git 对齐（启动 git 子进程，详情页后台加载） |
| 10 | `get_session_source_info` | `{ session_id }` | `SessionSourceInfo` | 源目录/cwd/打开目录 |
| 11 | `preflight` | `{ req: ExportRequest }` | `PreflightDto` | 零副作用预检 |
| 12 | `start_export` | `{ req: ExportRequest }` | `{ batch_id, job_ids }` | 后台线程导出；立即返回 |
| 13 | `cancel_export` | `{ job_id }`（可为 `batch_id` 或 job id） | `boolean` | 置取消标志；清理 staging |
| 14 | `get_export_result` | `{ batch_id }` | `ExportBatchResult \| null` | 批次完成后可取回结果 |
| 15 | `get_latest_report` | `{ session_id }` | `HistoryEntry \| null` | 最近一条导出历史（不论成败） |
| 16 | `read_report_json` | `{ job_id }` | `string` | 读取 `job_dir/redact_report.json` 原文 |
| 17 | `list_export_history` | `{ limit?: number, offset?: number }` | `ExportHistoryPageDto` | 导出历史分页（时间倒序，默认 limit=20，上限 100），每项附 `dir_exists` |
| 18 | `clear_export_history` | — | `boolean` | 清空 `export_history.json`（不删除产物目录） |
| 19 | `open_local_path` | `{ path }` | `void` | 用系统默认程序打开文件/目录 |
| 20 | `get_lexicon` | — | `LexiconDto` | 读取用户业务词表 |
| 21 | `save_lexicon` | `{ entries: LexiconEntry[] }` | `LexiconDto` | 校验并原子保存词表（失败抛 `LEXICON_INVALID` + `issues`） |
| 22 | `parse_lexicon_yaml` | `{ yaml_text }` | `ParseLexiconResult` | 仅解析校验，不落盘；失败时返回 `issues[]` |
| 23 | `export_lexicon_yaml` | — | `string` | 导出当前词表 YAML 文本 |
| 24 | `get_ruleset_summary` | — | `RulesetSummaryDto` | 规则版本、六类规则与词表摘要 |
| 25 | `read_lexicon_file` | `{ path }` | `string` | 读取用户选择的 `.yaml/.yml` 词表文件文本（只读，≤2 MB） |
| 26 | `write_lexicon_file` | `{ path }` | `string` | 将当前生效词表导出为 YAML 写入用户选择路径 |

> 前端文件选择框走 `@tauri-apps/plugin-dialog`（`pick_lexicon_file` / `pick_save_path` / `pick_directory` 仅封装系统对话框，不产生业务 IPC）。

## 3. 关键类型（字段名与顺序以 `dto.rs` 为准）

### 3.1 设置 / 关于 / 来源

```jsonc
// AppSettings
{
  "schema_version": 1, "theme": "system",            // system | light | dark
  "dsh_root": null, "workbuddy_root": null,          // 可空字符串，设置覆盖优先
  "codex_root": null, "claude_code_root": null, "claude_desktop_root": null,
  "big_file_threshold": "10MB",                      // 2MB | 10MB | unlimited
  "binary_policy": "metadata_only",                  // metadata_only | truncate_hash
  "git_padding_minutes": 10, "default_profile": "annotation",
  "out_dir": null
}
// AboutDto
{ "app_version": "0.1.1", "product_name": "轨迹账本", "ruleset_version": "v1.3.0",
  "lexicon_hash": "<64hex>", "lexicon_hash_short": "abcd…wxyz",
  "lexicon_entries": 6, "lexicon_enabled": 5, "offline_note": "无账号 · 无云同步 · 无遥测 · 默认本地处理，使用外部模型前按次确认。" }
// SourceProbeDto
{ "harness": "dsh", "root": "/path/.dsh", "roots": ["/path/.dsh"], "root_source": "default",
  "status": "found",                                 // found | empty | not_found | unreadable
  "session_count": 3, "archived_count": 0, "failed_count": 0, "reason": null, "from_index": true }
// TestSourceResult
{ "probe": { "harness": "dsh", "root": "/path", "status": { "status": "found", "session_count": 3 } },
  "session_count": 3 }
```

`RootProbe.status` 为带 tag 的枚举：`{"status":"found","session_count":N}` / `{"status":"empty"}` / `{"status":"not_found"}` / `{"status":"unreadable","reason":"..."}`。

### 3.2 扫描与索引

```jsonc
// start_scan → { "job_id": "uuid" }
// cancel_scan → true | false
// IndexQuery（list_sessions.query，全部可省略）
{ "status": "parsed", "harness": "dsh", "time_range": "d30", "keyword": "qwen" }
// status: parsed|archived|failed；harness: dsh|workbuddy|codex|claude_code|claude_desktop
// time_range: all|d7|d30|d90；keyword 对 title+summary 大小写不敏感
// SessionListDto
{
  "scanned_at": "2026-12-25T10:00:00Z",              // 未扫描时省略
  "total": 9,
  "counts": { "all": 9, "parsed": 6, "archived": 2, "failed": 1 },
  "sessions": [ { /* SessionEntry */ } ]             // 默认 started_at 降序（缺失排最后），同时间按 id
}
// SessionEntry
{ "id": "dsh:ws/sess/session.jsonl", "harness": "dsh", "source_path": "/abs/session.jsonl",
  "cwd": "/abs/ws",                                  // 会话工作目录，供项目分组使用，未知时省略
  "title": "…", "summary": "…", "started_at": "…", "ended_at": "…", "duration_ms": 120000,
  "step_count": 18, "tool_call_count": 6, "status": "parsed", "error": null, "cache_key": "<32hex>",
  "archived_reason": null, "archived_file_count": null }
// archived 会话：status="archived"、summary="原始归档，未识别到结构化步骤"、step_count/tool_call_count=null、
// error=null；原因在 archived_reason，归档清单摘要（文件数）在 archived_file_count（两字段仅 archived 时出现）。
```

索引位于 `<home>/cache/session_index.json`（`schema_version: 6`）。版本不符时重新扫描，空文件和没有步骤的会话会被跳过。运行缓存位于 `<home>/cache/runs/<cache_key>.json`。缓存键取源文件路径、修改时间、大小和适配器版本的 SHA-256 前 32 个十六进制字符。支持持续监测的来源还会计入会话 ID。

**事件 `scan://progress`**（后端主线程外逐条 emit）：

```json
{
  "job_id": "uuid", "harness": "dsh", "root": "/path/.dsh",
  "done": 3, "total": 8, "current_label": "dsh 会话 3"
}
```

**事件 `scan://done`**：

```json
{
  "job_id": "uuid",
  "summary": { "added": 9, "updated": 0, "unchanged": 0, "failed": 1, "total": 9, "cancelled": false }
}
```

取消时 `summary.cancelled=true`，索引文件保持扫描前字节不变，不残留临时文件。

### 3.3 会话详情

```jsonc
// get_session_run → SessionRunDto
{
  "session": { /* SessionEntry */ },
  "run": { /* RunIR（仅 status=parsed 时存在；归档/失败时省略） */ },
  "collected_files": [
    { "path": "/abs/ws/src/a.ts", "rel_path": "src/a.ts", "role": "output",   // output|input|attachment|workspace
      "exists": true, "size": 8600, "mtime_ms": 1766600000000, "sha256": "<64hex>",
      "mime": "text/plain", "read_error": null }
  ],
  "unresolved": ["相对路径（cwd 为空无法解析）"]
}
// archived 会话：run 省略（无时间线）；collected_files 为归档文件清单
// （path 为绝对路径、rel_path 相对会话根并统一 /、role=attachment、不可读时 sha256=null 且 read_error 为原因）
// get_session_source_info → SessionSourceInfo
{ "session_id": "…", "source_path": "/abs/session.jsonl", "source_dir": "/abs",
  "cwd": "/abs/ws", "exists": true, "harness": "dsh", "open_dir": "/abs/ws" }
// 错误：SESSION_NOT_FOUND（文案「会话不存在：<id>」）、LOAD_RUN_FAILED
```

### 3.4 预检（零副作用）

请求体 `ExportRequest`：

```json
{ "session_ids": ["dsh:ws/sess/session.jsonl"], "profile": "annotation", "out_dir": "/abs/exports", "retry_of": null }
```

`profile`：`annotation | internal`；`out_dir` 省略时使用设置默认值；`retry_of` 仅 `start_export` 使用。
归档会话不产 `trajectory/run.redacted.jsonl` 条目；`will_write` 含 `artifacts/ · N 个脱敏后文件 · 约 …`（有可写归档文件时）与 `manifest · redact_report · RULESET_VERSION`，`.env` 等密钥文件计入 `secret_file_hits` 并在 `will_skip` 记 `secret_file`。

响应 `PreflightDto`：

```json
{
  "profile": "annotation",
  "ruleset_version": "v1.3.0",
  "lexicon_hash": "<64hex>",
  "lexicon_hash_short": "abcd…wxyz",
  "lexicon_entries": 6,
  "lexicon_enabled": 5,
  "out_dir": "/abs/exports",
  "job_names": ["job_1a2b3c4d"],
  "estimated_files": 7,
  "estimated_bytes": 134217,
  "will_write": [
    { "label": "trajectory/run.redacted.jsonl", "detail": "会话标题", "size_bytes": 7324 },
    { "label": "artifacts/ · 2 个脱敏后文件 · 约 15 KB", "size_bytes": 15360 },
    { "label": "manifest · redact_report · RULESET_VERSION", "size_bytes": 3072 }
  ],
  "will_skip": [
    { "name": "assets/logo.png", "reason_kind": "binary", "policy_label": "仅元数据 + sha256" },
    { "name": "notes.md", "reason_kind": "unreadable", "policy_label": "文件不可读，已跳过" }
  ],
  "risks": [
    { "kind": "long_base64", "message": "检测到超长 base64 片段，未命中任何规则，建议人工复核后再对外交付",
      "location": "steps[10].result", "length": 156 }
  ],
  "secret_file_hits": 0,
  "blocking_errors": [],
  "notices": ["「…」为归档会话，将按文件级脱敏导出归档文件，不包含结构化轨迹"],
  "sessions": [{ "id": "…", "title": "…", "status": "parsed" }]
}
```

- `will_skip[].reason_kind`：`binary | oversize | secret_file | missing | unreadable | unresolved`。
- `risks[]`、`blocking_errors[]`、`notices[]` 中不包含任何敏感原文（仅位置/长度/通用说明）。
- 错误：`EMPTY_SELECTION`；会话不存在或 `failed`、词表校验失败、输出目录不可写等列入 `blocking_errors`（`200` 返回，由前端禁用「开始导出」）。

### 3.5 导出执行与结果

```jsonc
// start_export → { "batch_id": "uuid", "job_ids": ["uuid", "..."] }（顺序对应 session_ids）
// 并发错误：EXPORT_BUSY；空选择：EMPTY_SELECTION；失败会话：SESSION_FAILED；词表非法：LEXICON_INVALID
// cancel_export(job_id) → boolean（接受 batch_id 或任一 job_id；命中活动批次返回 true）

// 事件 export://progress（每个阶段状态变化都会 emit）
{
  "job_id": "uuid", "session_id": "dsh:ws/sess/session.jsonl",
  "session_index": 0, "session_total": 1,
  "stage": "rescan",                                 // align | redact | pack | rescan
  "stage_state": "done",                             // pending | running | done | failed
  "stage_detail": "PASS",                            // 如 "3 files"、"30 hits"、"6 files"、"PASS"/"FAIL"；可省略
  "job_state": "succeeded",                          // queued | running | succeeded | failed | cancelled
  "percent": 100
}

// get_export_result → ExportBatchResult | null（全部 job 完成并写历史后才有值）
{
  "batch_id": "uuid", "profile": "annotation", "out_dir": "/abs/exports",
  "started_at": "2026-12-25T10:00:00Z", "elapsed_ms": 1000,
  "jobs": [
    {
      "job_id": "uuid", "session_id": "dsh:…", "session_title": "…", "job_name": "job_1a2b3c4d",
      "status": "succeeded",                         // succeeded | failed | cancelled
      "job_dir": "/abs/exports/job_1a2b3c4d",        // 失败/取消时省略
      "error": null,                                 // 失败：{ "stage": "rescan", "code": "RESCAN_FAILED", "message": "整包复扫未通过，产物已清理", "retryable": true }
      "report_summary": { /* RedactReport（失败时也保留内存摘要，不含原文） */ },
      "stats": { "files_written": 6, "total_hits": 30, "package_bytes": 114688, "elapsed_ms": 4200 }
    }
  ]
}
```

- 单 Job 四阶段：`align` → `redact` → `pack` → `rescan`（`run_gate`）；PASS 才把 `.staging_<uuid>` 重命名为 final `job_xxx`（命名冲突追加 `-2`、`-3`…）；FAIL/取消清理 staging，`out_root` 无残留。
- **Git 对齐**（T4-01）：`align` 阶段只读调用本机 `git` CLI（超时 5 秒、不写仓库），把匹配到的提交与 diff 挂到 `RunIR.git`（未脱敏），redact 阶段统一脱敏；包内写 `git/commits.json`（`{ base_sha, head_sha, commits }`）与 `git/diffs/<path>.patch`（单文件 patch 上限 1 MiB，超出截断并附 `[DIFF_TRUNCATED]`）。无 Git / 无匹配时 `RunIR.extensions.git_reason` 写入原因码（`missing_time_window | missing_cwd | not_a_git_repo | no_commits_matched | git_unavailable | git_timeout | git_failed`），不阻断导出。
- 历史 `<home>/export_history.json`：`{ "schema_version": 1, "entries": [HistoryEntry] }`，仅成功/失败写入，最多保留 100 条，原子写；`list_export_history` 按时间倒序返回（同时间按写入顺序倒序）。

### 3.6 历史 / 报告 / 本地打开

```jsonc
// get_latest_report(session_id) → HistoryEntry | null（该会话最新一条，不论成败）
{
  "time": "2026-12-25T10:00:00Z", "session_id": "dsh:…", "session_title": "…",
  "job_id": "uuid", "job_dir": "/abs/exports/job_xxx",   // 失败时为 null
  "profile": "annotation", "status": "succeeded",        // succeeded | failed
  "ruleset_version": "v1.3.0", "lexicon_hash": "<64hex>",
  "report": { /* RedactReport：schema_version/ruleset_version/lexicon_hash/profile/generated_at/summary/samples/heuristics/rescan */ },
  "error": null
}
// read_report_json(job_id) → string（磁盘上的 redact_report.json 原文；校验为合法 JSON）
//   错误：REPORT_NOT_FOUND「产物目录已不存在，仅显示历史摘要」/ REPORT_INVALID
// open_local_path(path) → null；空路径 INVALID_ARGUMENT，失败 OPEN_FAILED

// list_export_history(limit=20, offset=0) → ExportHistoryPageDto（不含报告原文）
{
  "total": 3, "limit": 20, "offset": 0,
  "entries": [
    {
      "time": "2026-12-25T10:00:00Z", "session_id": "dsh:…", "session_title": "…",
      "job_id": "uuid", "job_dir": "/abs/exports/job_xxx",  // 失败时为 null
      "profile": "annotation", "status": "succeeded",       // succeeded | failed（已取消不落库）
      "ruleset_version": "v1.3.0", "lexicon_hash": "<64hex>",
      "dir_exists": true,                                   // 后端顺带探测 job_dir 是否存在（不读内容）
      "error": null                                         // 失败原因（可读中文）
    }
  ]
}
// clear_export_history() → true；失败 HISTORY_CLEAR_FAILED
```

`ExportHistoryItemDto` 与 `HistoryEntry` 的差异：不含 `report`，新增 `dir_exists`；`time` 为秒精度 RFC3339 UTC。

`RedactReport.rescan`：`{ "status": "PASS" | "FAIL" | "PENDING", "hits": { ... } }`；`heuristics[]` 仅含 `kind/location/length`（不含原文）。

### 3.7 规则与词表

```jsonc
// get_ruleset_summary → RulesetSummaryDto
{ "ruleset_version": "v1.3.0", "ruleset_raw_version": "1.3.0",
  "categories": [ { "id": "pii", "name": "PII", "description": "…", "examples": ["[PHONE_1]"] } ],
  "rules_count": 14, "lexicon_hash": "<64hex>", "lexicon_hash_short": "abcd…wxyz",
  "lexicon_entries": 6, "lexicon_enabled": 5, "lexicon_valid": true,
  "lexicon_error": null, "lexicon_mtime": "2026-12-23 18:20" }
// get_lexicon → { "path": "…/business_lexicon.yaml", "exists": true, "valid": true, "error": null,
//   "hash": "<64hex>", "hash_short": "abcd…wxyz", "entries": [{ "type": "exact", "content": "…", "label": "CLIENT", "enabled": true }],
//   "total": 6, "enabled": 5, "mtime": "2026-12-23 18:20" }
// save_lexicon({ entries }) → LexiconDto（校验失败抛 LEXICON_INVALID，message 中文可读，并附 issues[]）
// parse_lexicon_yaml({ yaml_text }) → { "valid": true, "entries": [...], "error": null, "issues": [] }
//   issues 为结构化校验问题列表（见下）；语法错误时 valid=false、error 为中文说明
// export_lexicon_yaml → string（YAML 文本）
// read_lexicon_file({ path }) → string（仅接受 .yaml/.yml 普通文件，≤2 MB，只读）
// write_lexicon_file({ path }) → string（写入的绝对路径；目标目录不存在 / 不可写抛 LEXICON_WRITE_FAILED）
// ValidationIssueDto（ApiError.issues[] 与 ParseLexiconResult.issues[] 的统一结构）
{ "index": 6,                     // 词条下标；整体错误时为 null/省略
  "field": "content",             // content | type | label | enabled | ""
  "code": "invalid_regex",        // empty_content | invalid_regex | duplicate_entry
  "message": "第 7 条词条：正则无法编译：…" }
```

## 4. 前端调用约定

- 页面与组件只通过 `src/api`（`index.ts`）访问后端，禁止在组件内直接调用 `invoke`。
- 事件订阅：`onScanProgress`（`scan://progress`）、`onScanDone`（`scan://done`）、`onExportProgress`（`export://progress`），返回取消函数；在非 Tauri 环境（或 mock 模式）下自动降级为空操作 / mock 定时器。
- `VITE_USE_MOCK=true` 时所有方法路由到 `src/api/mock.ts`，返回结构与上述契约一致，用于离线视觉与交互验证；真实后端接通后需复测。

## 5. 离线工作任务（M1）

所有字段使用 snake_case。以下 `base` 表示在命令顶层展开 `{task_id: string, expected_revision: number}`。任务写入通过后使用返回的新修订继续。并发或过期提交返回 `TASK_CONFLICT`，保留当前编辑内容供用户核对。

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| create_task | 无 | Task，初始 revision 为 1 |
| list_tasks | 无 | Task[] |
| get_task | task_id | Task |
| save_task | base、edit: TaskEdit | Task |
| delete_task | base | void，仅移除应用内任务数据 |
| import_material | base、path、role | Task |
| create_work_copy | base、version_id | string，working 下的独立路径 |
| import_work_copy | base、version_id、path | Task，采用为新版本 |

TaskEdit 含 title、instruction、approach、answer_text 四段人工原文、step（1–5）和 uses 数组。用途项含 role（input、output、answer）、version_id、file_name。同版本输出与答案共用一个附件。Task 另含 schema_version、task_id、revision、target（work）、versions、trace_links、read_only 和 answer_stale。版本的 version_id、file_name、source_path、size、sha256、created_at、parent_id 来自后端快照。较新格式只读，需升级应用继续编辑。

### 5.1 材料复核

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| review_materials | base | MaterialReview |
| apply_review | base、scope_id、action | Task（使用返回的修订重新检查） |

MaterialReview 返回 scope_id、rules_version、confirmed、missing_input、can_undo、documents 和 attachments。文档含 id、label、original、text 和建议数组 suggestions（id、line、rule_id、original、replacement）。附件含 version_id、file_name、sha256、manual 和 problem。manual 表示内容需由用户核对。problem 非空需换入副本或移除此项。

操作使用 kind 区分。replace 提交 fragment_ids 与可空 replacement，空值采用各自建议。manual 提交 document_id、before（选区前完整文字）、selected、replacement、all。undo 撤销上次操作。confirm 提交已逐份核对的二进制 version_ids 和 business_checked。后端重新计算片段边界、规则版本与复核范围。REVIEW_STALE 需重新检查，REVIEW_PENDING 提示处理残留，REVIEW_REQUIRED 提示补齐复核。

### 5.2 工作包交付

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| preview_delivery | base、package_name、format（directory 或 zip） | DeliveryPreview |
| start_delivery | job_id、out_dir（本机已有绝对目录） | DeliveryResult |
| cancel_delivery | job_id | boolean，表示是否受理取消 |
| get_delivery_result | job_id | DeliveryResult |

DeliveryPreview 含 job_id、task_id、revision、package_name、format、scope_id、entries。每项含相对 path、字节 size、sha256、可空 version_id、manual 和可空 text。文本为最终交付内容。复核、材料或规则变化后需重新预览。应用重启后需重新生成未使用的预览。

DeliveryResult 含 job_id、status（running、succeeded、failed、cancelled）、done、total、可空 path 和 error。按 job_id 查询进度或重取结果。相同作业重复启动返回已有状态，新的尝试需重新预览。目标重名返回 DELIVERY_EXISTS。残留明文返回 DELIVERY_RESIDUAL。材料或规则改变需重新复核。成功后如出现 HISTORY_IO，请以返回的实际交付路径为准。本机 deliveries 目录保存结果和清单摘要。

## 6. 模型设置与按次授权（M2）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| list_model_services | 无 | ModelSettings |
| set_model_policy | policy | ModelSettings |
| save_model_service | service | ModelSettings |
| store_credential | credential、key | ModelSettings |
| delete_credential | credential_id | ModelSettings |
| set_task_policy | base、policy、manual_fields | Task |

ModelSettings 包含 policy、revision、services、credentials。策略 manual、local、allowed 依次放宽，全局默认 manual，任务默认 allowed，实际使用两者中较严者。manual_fields 为只允许人工填写的 title、instruction、approach、answer_text 子集。

服务编辑含 service_id（新建传 null）、version（新建传 0）、name、protocol（openai 或 ollama）、base_url、model、purposes，返回另含 destination 和 local_verified。服务变更会撤销其旧凭据。凭据编辑含 credential_id（新建传 null）、service_id、service_version、alias、purposes、session_only。替换产生新的随机引用。用途可选 redact、analyze、compose、capture、evaluate，capture 独占。key 只在存入命令传一次。系统库不可用返回 VAULT_UNAVAILABLE，可另选仅本次使用。

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| verify_local_model | service_id、service_version | ModelSettings |
| get_model_scope | base、purpose、pasted | ModelScope |
| prepare_model_review | base、selection | ModelPreview |
| confirm_model_send | preview_id | ModelResult |
| cancel_model_review | preview_id | bool |
| get_model_result | job_id | ModelResult |

base 表示 task_id、expected_revision。模型设置中的 pending_removals 为系统凭据库尚待清理的已撤销凭据数量。主动核验本机 Ollama 会读取回环地址下的 /api/status 与 /api/tags，核验结果在当前进程有效五分钟。仅本机模式在每个请求前重新核实，无法确认则终止。

ModelScope 包含 scope_id、segments。每项提供 segment_id、label、role、本机预遮盖的 text、可空 document_id、可空粘贴行下标 row。source_text 与 UTF-16 偏移 source_start 只用于本机定位，无法确定原文边界时 source_text 为空。selection 含 purpose、service_id、service_version、model、credential_id、scope_id、pasted 和有序 segments，每项只传 segment_id 和编辑后文字 text。pasted 仅在脱敏用途使用。本机重验范围时沿用材料、粘贴行和历史消息的代号表。

ModelPreview 含 preview_id、expires_at（UTC 毫秒）、destination、model、credential_alias、local_checks、requests（逐段完整 JSON 字符串）。同任务同用途重新预览使前次预览失效。第二步只接收一次性 preview_id。结果含 job_id、status、sent、unknown、total、error、suggestions、candidates、drafts，未发段数等于 total 减 sent 和 unknown。状态为 running、succeeded、failed、cancelled、stale。PREVIEW_INVALID 表示预览不可再用，PREVIEW_STALE 表示范围或配置变化，MODEL_USE_DENIED 表示用途或策略受限。模型作业只保留在进程内，成功结果限半小时内核对。

## 7. 历史来源与任务建议（M3）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| find_task_sources | base、session_ids、version_id | SourceSession[] |
| save_trace_links | base、edit | Task |
| accept_model_suggestion | base、job_id、index、可选 additional_indices | Task |
| review_ai_draft | base、index、action、text | Task |

仅检索明确选定的已索引会话。version_id 可空，提供任务材料版本时核对文件路径、名称和可用摘要。SessionRunDto 和 SourceSession 共用 source_digest，绑定会话、来源、缓存版本和解析结果。SourceSession 包含 session_id、title、cache_key、source_digest、problem 和 steps。每步有 turn、kind、用户文字 text、工具名和调用 ID、ts、is_error、link、files。每条文件线索独立保留 path、path_key、write、status、sha256、mtime_ms、matches。current 指本机当前版本，missing 和 unresolved 提醒补交。只读归档不返回可关联步骤。

path_key 为本机统一格式的可解析路径。工具调用按 tool_call_id 关联结果，is_error 为空表示结果待确认。只把明确成功的后续写入作为覆盖证据，同一会话按步骤判断，跨会话还要求两边的时间可比且写入时间更晚。

edit 包含 links、parent_id、dependencies。每条引用含 session_id、step_index、adapter_version、source_digest、step_digest。保存时重验所有引用，来源不符返回 TRACE_STALE，循环返回 TASK_RELATION_CYCLE。被引用的草稿需先解除关联再删除。

### 分析、拟写与人工核对

分析和拟写共用第 6 节的两次确认。脱敏每段单独请求，用户数据为 `{segment_id, text}`。analyze 和 compose 按选择顺序分组，每组最多 32 段、合计 6000 个字符，用户数据为 `{segments: [{segment_id, role, text}]}`。role 由后端按来源确定。模型只能引用本组发送的片段。候选含 title、segment_ids、owner、dependencies、missing、evidence，本机合并同标题、同归属的候选。草稿含 field、text、segment_ids、model，field 支持 instruction、approach、answer_text 和 checklist。模型名由本机填入。

accept_model_suggestion 使用成功作业中的零基下标。分析每次选一个候选，拟写可用 additional_indices 同时采纳多条。通过修订、来源和用途复核后，建议进入 Task.ai_drafts，保存人工原文 original、来源标签 source_labels、引用 source_links 和确认状态 confirmed。TaskEdit 可选 pending_edits 对象以当前修订的下标为键，仅保存待核对文字。已确认和纯人工字段拒绝修改。

review_ai_draft 的 index 对应当前修订的 ai_drafts。discard 丢弃待核对项。confirm 重验规则、材料、引用和人工原文，再将用户核对后的 text 写入对应字段。核对项保存在建议记录中。确认带历史引用的候选标题时，任务只保留该候选引用的步骤。来源和建议记录仅用于本机核对。

## 8. 指定 Agent 与原生采集（M4）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| get_agent_capabilities | 无 | AgentCapability[] |
| preview_capture_source | task_id、source_dir | CaptureSource |
| start_capture | request | CaptureStatus |
| get_capture_status | task_id | CaptureStatus 或 null |
| finish_capture | task_id、attempt_id、action、可空 candidate_id | CaptureStatus |
| preview_capture_delivery | base、attempt_id、package_name、format、template | DeliveryPreview |
| start_delivery | job_id、out_dir、可选 confirmed_paths | DeliveryResult |

AgentCapability 列出 agent_id、name、version、workspace_root、interactive、automatic、full_access、model_address、authentication、new_session、native_jsonl 和不可用原因 reason。Windows x64 首个组合为 Codex CLI 0.180.0、OpenAI 兼容 Responses 服务和 capture 专用凭据。目录预览返回 files、excluded、git_status、digest。

request 含 task_id、revision、attempt_id、agent_id、service_id、service_version、credential_id、model，以及可空的 rerun_from、source_dir、source_digest。每次新运行分配新 UUID，重复请求只接受完全一致的配置。提供目录必须带本次预览摘要。重跑引用最近一次 attempt_id，省略目录时从原始基线建立副本。独立工作区位于 workspace_root 下的任务和运行子目录。

CaptureStatus 含 task_id、revision、attempt_id、agent_id、version、model、destination、workspace、source_dir、git_status、status、error、candidates、trace、diff。轮询推进 preparing、running、collecting、review、ready。失败状态有 failed、blocked，主动取消为 cancelled。collecting 的 candidates 非空时以 collect 选 candidate_id，review 用 confirm 确认本轮原文和清单，cancel 结束活动采集或放弃复核。trace 提供只读 content、name、session_id、model、size、sha256 和 warnings。diff 提供 git、changes、完整 patch 或 null 和 warnings。NATIVE_TRACE_BLOCKED 要求重新采集。

template 通过 include_input、include_instruction、include_output、include_patch 选择交付附项。require_output 与 require_patch 为必填条件。每个采集交付都包含已核实的主 JSONL 和 changes.json。start_delivery 在采集模式核对 confirmed_paths 覆盖此次预览所有 manual 条目的相对路径，之后使用已有进度、取消和结果接口。

## 9. Harbor 任务、验证和试跑（M5）

| 命令 | 参数 | 返回 |
| --- | --- | --- |
| build_harbor_task | request | HarborTask |
| get_harbor_task | task_id | HarborTask 或 null |
| save_harbor_file | task_id、digest、path、content | HarborTask |
| export_harbor_task | task_id、digest、out_dir、format | 绝对路径 |
| probe_harbor | 无 | HarborProbe |
| harbor_active | 无 | boolean，本进程有启动中、运行中或正在清理的作业时暂缓关闭窗口 |
| start_harbor_check | task_id、digest、image | HarborRun |
| start_harbor_evaluation | request | HarborRun |
| cancel_harbor_check | task_id、job_id | HarborRun |
| get_harbor_result | task_id | HarborRun[]，最新在前 |

构建请求含 task_id、revision、version_id、output_name、requirement、weight 和可空 previous_digest。销售汇总采用一项权重 100 的二元评分。仅允许已确认的初始订单。HarborTask 返回 task_id、version_id、output_name、requirement、directory、digest、files 和 stale_reason。每个文件包含 path、size、sha256、可空 content 和 editable。配置、镜像定义和输入由后端模板固定。说明、解法和评分脚本可按路径编辑，保存与重建都比对旧摘要。失效草稿保留摘要供重新构建。导出复用 directory、zip 两种格式，验证未通过或失效时包名包含「未验证」。

HarborProbe 返回 available、version、image、docker、reason。image 为本机运行器镜像 ID。试跑请求含 task_id、digest、image、agent_id、service_id、service_version、model、credential_id。限定 terminus-2 与 evaluate 专用凭据。每次试跑一个 trial，最多 12 轮。运行器的临时授权仅作用于内部回环转发，实际凭据由 tl-model 向指定服务发送。

HarborRun 包含 task_id、job_id、digest、image、version、started_at、directory、duration_ms、stage、status、evaluation、model、destination、error、trials。stage 取 lint、oracle、nop、wrong 或 evaluation。status 取 running、passed、failed、cancelled、stale。试跑的 passed 表示试验完成且分数有效。trials 记录 agent、trial_name、reward、duration_ms 和可核实的 input_tokens、output_tokens。验收要求三组对照依次为 1、0、0。HARBOR_RESULT_INVALID 表示证据不足，HARBOR_CONTROL_FAILED 表示有效得分与预期不符，HARBOR_CHANGED 表示需重新核对版本。
