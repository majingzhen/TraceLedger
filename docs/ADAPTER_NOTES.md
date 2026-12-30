# 适配器说明（ADAPTER_NOTES）

> 本文件记录各 Harness 适配器的探测依据、支持的事件/文件形态与字段映射。
> **数据声明**：仓库内所有样例均为合成夹具（`fixtures/`），未复制任何真实会话内容；真实工作区数据只在本机读取，不进入仓库、日志、测试或文档。

## DSH（`dsh`，`adapter_version = "1.1.0"`）

### 1. 探测来源与根候选

- 根候选优先级（`crates/tl-adapter-dsh/src/lib.rs`）：
  1. 调用方显式传入的根（来自设置覆盖 `dsh_root`）；
  2. 环境变量 `DSH_HOME` 非空时取其值；
  3. `~/.dsh`（`USERPROFILE` / `HOME`）。
- 根状态（`RootProbe`）：根不存在 → `NotFound`；根不是目录或不可读 → `Unreadable { reason }`；根存在但 `sessions/` 不存在 → `Empty`（`discover` 返回空列表，不报错）。

### 2. 发现规则（`discover.rs`，严格只读）

- 目录结构：`<root>/sessions/<workspace>/<session>/` 下的一层文件（忽略更深层级、非匹配文件与目录）。
- 文件名匹配：`^session(\.v\d+)?\.jsonl(\.zstd)?$`。
  - `session.jsonl`、`session.v2.jsonl`、`session.jsonl.zstd` 均匹配；`notes.txt`、`session.jsonl.bak`、`other/` 忽略。
  - 同目录多版本文件各自成为一个 `SessionRef`，不擅自挑选。
- `SessionRef`：
  - `id = "dsh:<workspace>/<session>/<filename>"`（统一 `/`，稳定可复现，不含绝对盘符）；
  - `harness = "dsh"`，`source_path = 绝对路径`；
  - `started_at = ended_at = 文件 mtime (UTC)`（粗值，解析后由 `RunIR` 精化）；
  - `title = None`（解析后由索引派生）。
- 发现过程只调用 `read_dir` / `metadata`，不读取正文、不写入、不解压。

### 3. 读取与解压（`parse.rs`、`decompress.rs`）

- `.jsonl`：直接按 UTF-8 读取，统一换行为 `\n` 逐行处理，跳过空行。
- `.jsonl.zstd`：逐帧解压直至输入 EOF（`zstd::stream::read::Decoder::read_to_end`），多帧拼接全部读出；损坏或非 zstd 数据返回可读中文 `Parse` 错误。
- 非 UTF-8 → `Parse("会话文件不是合法 UTF-8 文本")`；空文件（trim 后为空）→ `Parse("空会话文件")`。
- 某行非法 JSON / 不是 JSON 对象 → `Parse("第 N 行 JSON 解析失败: <简短原因>")`；**错误消息不包含整行原文**（不复制敏感内容）。

### 4. 支持的事件类型与字段映射

| 源 `type` | `Step.kind` | 字段映射 |
| --- | --- | --- |
| `session_meta` / `meta` | 不生成 Step（吸收到 `RunIR` 元信息） | `cwd`、`model`、`started_at`、`ended_at` |
| `message` (`role=user`) | `user` | `content`（或 `text`）：字符串 / 内容块数组（取 `text`/`input_text`/`output_text` 文本块以 `\n` 连接）/ 带 `text` 的对象；`role=system` → `system`；其它 role → `unknown`（保留 `raw_type` 与 `extensions.raw`） |
| `reasoning` / `thinking` | `reasoning` | `text` 优先，其次 `content` |
| `tool_call` | `tool_call` | `tool_call_id` ← `tool_call_id` 或 `id`；`tool_name` ← `tool_name` 或 `name`；`args` ← `arguments` 或 `args`（JSON 字符串尝试解析为 Value，失败保留字符串） |
| `tool_result` | `tool_result` | `tool_call_id` ← `tool_call_id` 或 `call_id`；`tool_name` ← `tool_name` 或 `name`；`result` ← `result` / `content` / `output`；`is_error` = `is_error==true` 或 `error` 非空；`duration_ms` 取 `duration_ms`（u64，有则取） |
| `system` | `system` | `text` 优先，其次 `content` |
| 其它任意 `type` | `unknown` | `raw_type = 原始 type`；`extensions.raw` 保留整行 JSON 对象；`text` 取 `text` 字段（若有） |

- 时间戳：`ts` / `timestamp` / `time`，支持 RFC3339 字符串、epoch 秒 / 毫秒（数字或数字字符串）；缺失为 `None`。
- `RunIR` 组装：
  - `id = SessionRef.id`，`harness = adapter_id = "dsh"`，`adapter_version = "1.1.0"`；
  - `started_at = meta.started_at → 首个带时间步骤 → 文件 mtime`；`ended_at = meta.ended_at → 最后带时间步骤 → 文件 mtime`（全部转为 UTC）；
  - `source = { path: 原绝对路径, adapter_version, status: Parsed, error: None }`；
  - `steps[].index` 从 0 连续递增；`files = []`（由文件采集器回填）；`git = None`；`extensions = {}`；
  - **解析层不做任何脱敏**，原始会话会缓存在本机，导出轨迹包时由 RedactEngine 处理。

### 4.1 v4 事件映射（`parse_v4.rs`）

形态：`{"type":"<域>/<事件>","seq":N,"time":<毫秒>,"data":{...}}`；首行 `session` 无 `data`。上表旧形态继续兼容。

| 源 `type` | 产物 |
| --- | --- |
| `session` | 元信息：`cwd`、`createdAt` → `started_at` |
| `user/message` | `source.kind=user` → `user`；其余（运行时上下文、技能目录等注入内容）→ `system` |
| `system/message` | `system` |
| `assistant/message` | 按内容块拆为 `reasoning` / `assistant`（空文本跳过）；`source.model` → `model`；`tool-call` 块由 `tool/call` 表达 |
| `tool/call`、`tool/result` | `tool_call` / `tool_result`，以 `callId` / `toolCallId` 配对；图片块占位为 `[图片]` |
| `tool/ptc-dispatch` | 子工具调用，拆为 `tool_call` + `tool_result` |
| `turn/end` | 仅 `error` / `aborted` 生成 `system` 提示 |
| 簿记事件（`permission/preset`、`sandbox/mode`、`step/*` 等，清单见 `BOOKKEEPING`） | 不生成步骤，也不进入导出 |
| 其它 | `unknown`，保留原文 |

### 5. 未知项处理

- 未知事件不丢弃：保留为 `kind=unknown`，`raw_type` 记录源类型，`extensions.raw` 保存原始对象，供详情页「未知事件 · raw_type」展示与导出时统一脱敏。
- 未知字段不报错、不猜测语义；后续若发现真实格式差异，仅调整 `parse.rs` 映射层并同步更新本节。

### 6. 测试与夹具

- 夹具：`fixtures/dsh/root/`（发现：验证 3 个会话与无关文件忽略）、`fixtures/dsh/parse/`（解析：全部 kind、内容块数组、时间别名、双帧 zstd、坏行、空文件、未知事件、`expected_run.json`）。
- 单测：`cargo test -p tl-adapter-dsh`、`cargo test -p tl-app`（扫描/查询/缓存/取消 + `tests/e2e_dsh_export.rs` 端到端）。

## WorkBuddy（`workbuddy`，`adapter_version = "1.2.1"`）

### 1. 发现规则（`discover.rs`，严格只读）

- 根入口：`discover(root)`；根不存在 → `NotFound`；根存在但为普通文件/不可读 → `Unreadable`；根存在但无 `projects/` → 空列表（不报错）。
- 扫描 `<root>/projects/<project>/` 一层，不跟随符号链接，跳过非 `.jsonl` 的普通文件与无关目录：
  - 普通文件 `<name>.jsonl`（`name` 非空）→ 会话 `id = "workbuddy:projects/<project>/<name>.jsonl"`，`title = <name>`，`source_path` = 绝对路径；
  - 目录 `<dir>`：若同目录存在 `<dir>.jsonl` 则视为该会话的侧车（bundle），**不再单独发现**（避免同一会话既解析又归档）；否则作为目录会话 `id = "workbuddy:projects/<project>/<dir>"`，`title = <dir>`；
  - 符号链接一律跳过。
- `SessionRef`：`harness = "workbuddy"`；`id` 相对根目录、统一 `/` 分隔（不含盘符/反斜杠）；`source_path` 为绝对路径；`started_at = ended_at = mtime (UTC)`（单文件取文件 mtime；目录取内部普通文件递归最新 mtime，不跟随符号链接）；结果按 `id` 升序稳定排序。
- 发现过程只调用 `read_dir` / `metadata`，不读正文、不写入。
- 候选根：`default_roots()` 返回 `~/.workbuddy` → `%USERPROFILE%\.workbuddy` → `~/WorkBuddy`（按规范路径去重、保持顺序；`HOME`/`USERPROFILE` 缺失时跳过）。设置覆盖 `workbuddy_root` 由 `tl-app` 扫描层优先处理；不再读取 `WORKBUDDY_HOME`。

### 2. 归档态（`archive.rs`）

- `parse` 对不可结构化会话返回 `ParseOutput::Archived(ArchivedSession { reason, files })`；`files[]` 元素为 `{ rel_path（相对会话根、`/` 分隔）、size、sha256（64 hex，流式 64 KiB 计算；可读则必有）、reason（不可读原因，可读时省略） }`。
- 会话根：目录会话取会话目录本身；单文件会话（`<uuid>.jsonl`）取所属 `projects/<project>/` 中**同前缀 bundle**：`<uuid>.jsonl`、`<uuid>.acp-session.json`、`<uuid>.file-rollback.ndjson` 与 `<uuid>/**`。
- 规则：递归枚举普通文件并按 `rel_path` 字典序排序；符号链接不跟随并跳过；不可读文件仍列入清单（`sha256=None` + 中文原因）；空目录会话返回 `Archived` 且 `files=[]`；枚举前后源目录内容/mtime 不变。
- `session_index.json`：归档会话 `status="archived"`、`summary="原始归档，未识别到结构化步骤"`、`step_count/tool_call_count=null`、`error=null`，另存 `archived_reason` 与 `archived_file_count`（文件数）；未变化时二次扫描沿用结论不重复解析。

### 3. 结构化解析（`parse.rs`）

| 源 `type` | 产物 | 字段映射 |
| --- | --- | --- |
| `file-history-snapshot` / `acp-terminal-state` / `context-usage` / `model-usage` / `resend-fork-notice` | 簿记事件，不生成 Step | 仅时间戳、`cwd`、`model` 参与元信息 |
| `session-meta` / `ai-title` | 不生成 Step，吸收到 `RunIR` 元信息 | `cwd`（首个非空）、`model`（`providerData.model` 或 `requestModelName`）、时间戳参与 `started_at/ended_at` |
| `message` (`role=user/assistant/system`) | `user` / `assistant` / `system` | `content`（或 `text`）：字符串 / 内容块数组（取 `type` 为 `text`/`input_text`/`output_text` 的文本块以 `\n` 连接；`image_blob_ref` 不产生文本）/ 带 `text` 的对象；其他 `role` → `unknown`。`role=user` 中 `<user_query>` 内文本为 `user`，`<system-reminder>` 等注入内容另生成 `system` |
| `reasoning` / `thinking` | `reasoning` | 按 `rawContent`、`content` 的顺序取首个非空白正文，支持 `reasoning_text`、`text`、`input_text`、`output_text` 和省略类型的文本块。两处均为空时保留步骤，省略 `text` 字段 |
| `function_call` | `tool_call` | `tool_call_id` ← `callId`/`call_id`/`tool_call_id`/`id`；`tool_name` ← `name`/`tool_name`；`args` ← `arguments`/`args`（JSON 字符串尝试解析为对象/数组，解析失败保留原字符串） |
| `function_call_result` | `tool_result` | `tool_call_id` ← `callId`/`call_id`/`tool_call_id`；`tool_name` ← `name`/`tool_name`；`result` ← `output`/`result`/`content` 提取文本（字符串）；`is_error`：`is_error==true` 或 `error` 非空或 `status` 非 `completed` 为 `true`；`duration_ms` 取 `duration_ms`（若有） |
| `system` | `system` | `text` 或 `content` 提取文本 |
| 其它任意 `type` | `unknown` | `raw_type = 原始 type`；`extensions.raw` 保留整行 JSON 对象；`text` 取 `text` 字段（若有） |

- 元信息与 `RunIR`：`id = SessionRef.id`、`harness = adapter_id = "workbuddy"`、`adapter_version = "1.2.1"`、`source.path` 为原绝对路径、`source.status = Parsed`；`started_at / ended_at` 取所有事件时间戳最小/最大（UTC；缺失回退文件 mtime，再回退发现时间）；`steps` 顺序与文件行序一致，`index` 从 0 连续；`files = []`、`git = None`、`extensions = {}`；解析层不做任何脱敏。
- 降级语义（不标 `failed`）：
  - 目录会话 → `Archived`（固定原因「未识别到受支持的结构化消息格式」）；
  - 空文件 / 非 UTF-8 → `Archived`（各自原因常量）；
  - 任意一行非合法 JSON 或非 JSON 对象 → `Archived`，原因含行号（「会话文件格式无法识别：第 N 行不是合法 JSON，按归档处理」），**不包含行内容**；
  - 全文件只有未知事件、没有任何可识别步骤 → `Archived`（固定原因）；
  - 只有文件完全不可读才返回 `Unreadable`，文件不存在返回 `NotFound`。
- 坏文件示例：`fixtures/workbuddy/root/.../0f6c2a10-...-0002.jsonl` 第 2 行截断 → 索引 `status=archived`，导出仍按归档文件级脱敏处理。

### 4. 归档导出（`tl-app::archive` + 预检/导出引擎）

- 归档会话不调用 ArtifactCollector：预检、详情与导出均通过适配器 `parse` 只读重新枚举归档清单（`archive_collected_files` 转成 `CollectedFile`，`rel_path` 为归档相对路径）。
- 预检：不产 `trajectory` 条目；逐文件按文件策略分类并计入 `will_skip`（`secret_file` / `binary` / `missing` / `unreadable` / `oversize`）与 `secret_file_hits`；`will_write` 含 `artifacts/ · N 个脱敏后文件 · 约 X` 与 `manifest · redact_report · RULESET_VERSION`。
- 导出：每个归档文件作为 `FileInput` 交给同一脱敏引擎（`rel_path` 经 `redact_path_str` 后作为 `artifact_rel_path`）；打包 `parse_status="archived"` 且 `archived_reason` 写入 manifest，无 `trajectory/`；`.env`/密钥扩展名 → `Marker`（`[REDACTED_SECRET_FILE]` 标记文件）、二进制按策略 → `metadata_only`（不进 artifacts，但记入 manifest `files[]`）、文本 → `written`；必须经整包复扫 `PASS` 才落最终目录并写 `export_history.json`；文件在枚举后消失/不可读按 skipped 处理不阻断。

### 5. 测试与夹具

- 夹具：
  - `fixtures/workbuddy/root/projects/C-Users-alex-DemoProject/`：`...-0001.jsonl`（可解析，5 步，含合成手机号/假 `AKIAIOSFODNN7EXAMPLE`，用于导出门禁）、`...-0001.acp-session.json`、`...-0001.file-rollback.ndjson`、`...-0001/tool-results/tool_result_1.txt`、`...-0002.jsonl`（第 2 行截断损坏）、`archive-demo/`（`chat.json` 未识别结构、`notes.md` 含合成手机号、`.env` 含假密钥、`logo.png` 二进制 NUL 头、`restricted.log` 测试时置为不可读）、`empty-session/.gitkeep`；
  - `fixtures/workbuddy/parse/`：`sample_session.jsonl`（覆盖全部 kind、工具配对、字符串 JSON 参数、未知事件）、`expected_run.json`（占位 `__SOURCE_PATH__`）、`bad_json.jsonl`、`empty.jsonl`、`unknown_only.jsonl`。
- 测试：
  - `cargo test -p tl-adapter-workbuddy`含 `cargo test -p tl-adapter-workbuddy discover`；
  - `cargo test -p tl-app`：`preflight::tests::archived_preflight_marks_missing_and_unreadable_files_as_skipped` 与 `tests/e2e_workbuddy_archive.rs`（扫描索引 / 归档详情 / 预检密钥计数 / 归档导出无 trajectory + 脱敏 + 复扫 PASS + 全包零命中 + 历史记录 / parsed 导出复扫 PASS）。
- 真实数据未入库：测试只引用 `fixtures/` 与临时目录；测试代码中不出现真实 `C:\Users\` 用户名路径。

## Git 对齐（`tl-app::git_align`）

- **只读 CLI**：通过本机 `git` 命令（`-C <仓库根> -c core.quotepath=false`，环境 `GIT_OPTIONAL_LOCKS=0`、`LC_ALL=C`、`GIT_TERMINAL_PROMPT=0`）读取仓库信息，不执行任何写入命令、不解析 git 对象二进制；单条命令超时 5 秒。
- **时间窗**：`[started_at - padding, ended_at + padding]`（`padding = settings.git_padding_minutes`，0..=30，默认 10）；`started_at`/`ended_at` 缺失时分别回退到另一端，两端都缺失返回 `missing_time_window`。
- **路径交集**：会话 `cwd` 必需且为目录；把 ArtifactCollector 采集到的文件绝对路径转成相对仓库根（`/` 分隔）作为关联文件集合；只有「提交变更文件 ∩ 关联文件」非空的提交才纳入。`cwd` 向上找不到 `.git`（目录或 worktree/submodule 文件）→ `not_a_git_repo`；集合为空或无匹配提交 → `no_commits_matched`。
- **根提交处理**：用 `git hash-object -t tree --stdin`（空 stdin）取得空树哈希作为父提交基准，避免假设固定 SHA；非根提交取第一父 `sha^`。
- **diff**：`git diff --no-color --unified=3 <parent> <sha> -- <path>`；单文件 patch 超过 1 MiB 时截断并追加 `[DIFF_TRUNCATED]`；diff 中的增删行数由实际 patch 行统计（新增 `+` 行 / 删除 `-` 行，不含文件头）。
- **产出**：`RunIR.git: GitInfo { base_sha?, head_sha, commits[], diff_refs[] }` 为**未脱敏**原文；导出管线 redact 阶段统一对 commit message、diff 文本与路径执行 `redact_text` / `redact_path_str` / `redact_diff`，随后打包为 `git/commits.json`（`{ base_sha, head_sha, commits }`）与 `git/diffs/<rel_path>.patch`（已脱敏），并参与整包复扫。
- **降级**：任何失败只写 `RunIR.extensions.git_reason`（`missing_time_window | missing_cwd | not_a_git_repo | no_commits_matched | git_unavailable | git_timeout | git_failed`），不使导出失败；详情页 Git Tab 据此显示原因与「如何关联」说明。
- **测试**：`cargo test -p tl-app git_align`（临时 git 仓库夹具：时间窗、path 交集、根提交、超时/无仓库/无匹配原因码）、`tests/e2e_git_align.rs`（真实导出含 Git：包内 `git/commits.json` 与 diff 已脱敏且复扫 PASS、零敏感串）、`tests/e2e_no_git.rs`（无 git 会话正常导出且无 `git/` 目录）；前端 `src/utils/diff.test.ts` + `src/components/detail/GitPanel.test.ts` + `DetailView.test.ts`。

## Codex 和 Claude

在设置中指定的数据根优先于环境变量和默认目录。桌面应用每 15 秒检查这些来源的会话更新。

| 来源 | 默认目录与读取范围 |
| --- | --- |
| Codex | `CODEX_HOME` 或 `~/.codex` 下的 `sessions` 和 `archived_sessions`。桌面端和 CLI 共用一个来源。旧版导入的对话沿用原始会话 ID，在详情中显示为「历史导入」。 |
| Claude Code | `CLAUDE_CONFIG_DIR` 或 `~/.claude` 下的 `projects`，按项目读取主会话 JSONL。 |
| Claude 桌面 | 系统应用数据目录中的 `Claude` 文件夹，读取 `claude-code-sessions` 和 `local-agent-mode-sessions` 中的日志。也可指定含 `conversations.json` 的导出目录。 |

格式解析见 [tl-adapter-agents](../crates/tl-adapter-agents/src/lib.rs)。运行 `cargo test -p tl-app --test e2e_agent_traces` 可验证会话发现、增量刷新、历史引用和导出。
