# scripts/

架构和发布约束校验脚本使用 Node 直接执行。

- `check-arch.mjs`（`npm run check:arch`）：架构依赖守卫。`tl-redact` 直接/传递不依赖 `tl-pack`/`tl-adapter-*`/`tl-app`/`traceledger`；adapter 不依赖 `tl-redact`；`crates/` 下不得声明 `bin` 目标。
- `check-constraints.mjs`（`npm run check:constraints`）：发布约束校验。
  1. 两项检查均用 Cargo metadata 核实真实包名、别名和所属清单。只有 `crates/tl-model/Cargo.toml` 可以直接引入 `reqwest`。仅 `tl-app` 可直接调用模型库。其它 HTTP、遥测和更新依赖仍禁止。运行 `node --test scripts/model-boundary.test.mjs` 验证允许和拒绝场景。
  2. 除 `src-tauri` 外无 `[[bin]]`/`src/bin/`；`src-tauri/src` 仅允许 `main.rs`、`lib.rs`、`commands.rs`；
  3. `src/` 非注释代码不出现 `fetch(` / `XMLHttpRequest` / 外部 URL（`example.com` 测试文本白名单，命中仍列出供人工复核）；
  4. `crates/tl-redact/Cargo.toml` 不含 `adapter`/`pack`/`app` 依赖；
  5. 测试与 `fixtures/` 中用户名路径仅允许 `alex|testuser|example|Public`（大小写不敏感）；列出 `fixtures/` 下全部 `.zstd`（≤64 KiB 视为合成夹具）。
- 两个脚本均已接入 `npm run verify`（`verify` = `check-arch` → `check-constraints` → `cargo test --workspace` → `typecheck` → `test:unit` → `build`）。

## 本机 Harbor 运行器

Windows x64 使用 Docker Desktop 的本机 Linux 引擎。启动 Docker Desktop，在仓库根目录执行以下命令，再到「任务制作 → 构造 Harbor 任务 → 重新检测」。

```powershell
docker build -t traceledger/harbor:0.32.0 scripts/harbor
```

运行器包含 Harbor 0.32.0、Docker CLI、Compose、Buildx、金额互换对照和评测请求转发程序。首次构建需要从镜像仓库和 PyPI 获取依赖。首次验证还需要为工作和评分镜像准备 Python 3.13、openpyxl 3.1.5、et-xmlfile 2.0.0，工作镜像通过 Debian 源安装 tmux。可在本机保留构建缓存。缺少运行器时仍可编辑并导出带「未验证」标记的任务。

编排容器上限 2 CPU、2 GB，使用本机镜像 ID，关闭遥测和外部网络。只有运行试验的受信任编排容器挂载 Docker 套接字和本次作业目录。工作容器和独立评分容器各限 1 CPU、1024 MB，运行时均断网。工作区提供只读订单，评分容器另取订单副本和评分脚本。验证依次执行静态检查、Oracle、NOP 和金额互换对照。

试跑前在「设置」中允许指定模型服务，添加支持 Chat Completions 的 OpenAI 兼容服务和仅限评测的凭据。每次点击运行一个 terminus-2 试验，最多 12 轮。容器仅获得临时回环令牌。应用按已选服务、版本、模型和用途核对请求，再由本机模型库添加评测凭据并转发。运行中可切换页面，关闭应用前请等待作业结束或取消并完成清理。

## 真实客户端与容器回归

在仓库根目录运行。第一项需要 Windows x64 的 Codex CLI 0.180.0，第二项需要上述本地镜像。两项都使用合成材料、独立测试凭据和回环响应服务。

```powershell
cargo test -p tl-app --test e2e_capture real_codex_two_capture_keys_native_delivery -- --ignored --nocapture
cargo test -p tl-app --test e2e_harbor_evaluation real_checks_evaluation_cancellation_and_mutation -- --ignored --nocapture
```
