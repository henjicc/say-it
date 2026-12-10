# 本机目录与 Worktree 规范

本规范定义仓库内不入库目录的三层边界、Git Worktree 生命周期、清理工具与本地 Rust 缓存治理；改动或清理本地目录、开启并行 worktree 前按本规范执行。

## 一、三层本机目录边界

仓库根目录除受工具/框架协议固定的目录（`.git`、`.github`、`.githooks`、`.cargo`、`.claude`、`.codex`、`.impeccable`、`node_modules`）与本机隐私词表 `private-guard.local.json` 外，所有不入库的本机目录统一按「删除代价」收敛到以下三层（均在 `.gitignore` 中忽略），**禁止在仓库根新建其他临时 `.xxx` 或中文临时目录**（`model-packs/files/` 仍留在 `model-packs/` 下供模型包描述文件相对路径引用）：

| 目录 | 定位 | 典型内容 | 清理规则 |
|---|---|---|---|
| `/.worktrees/` | 活工作区 | 所有手动或 Agent 创建的 Git worktree | 任务合并后按第三节流程移除，严禁直接 `rm -rf` |
| `/.local-data/` | 本机持久数据 | `release-keys/`（发布者私钥）、`plugin-work/<插件 ID>/`、`release-packs/`、`native-overlay-snapshots/`、`smart-text-ft/`、`audio-e2e/`、`llama.cpp/`、`intent-data/`、`dev-traces/`、评测集与设计稿（macOS 开发签名钥匙串与 `SayItDev.app` 存在仓库外 `~/.config/sayit-dev-signing/`） | 不可当缓存清空；禁止由脚本或命令批量删除 |
| `/.local/` | 一次性临时产物与缓存 | `tmp/`、`bench/`、`scratch/`、`sdk-runtime-build/` 及截图、日志、草稿、巡检输出 | 随时可通过 `npm run clean:local` 清空 |

补充约束：

- 签名插件时把 `sign_plugin.py --work-root` 指向 `.local-data/`，私钥与插件目录同在其下即可；私钥不在 work-root 内时脚本会跳过签名并只在输出里提示一行。
- 脚本往 `.local/` 等嵌套路径写文件前必须先自动创建父目录（如 `mkdirSync(dir, { recursive: true })`），保证清空 `.local/` 后首次运行不报 `ENOENT`。

## 二、安全清理与防误删

- **清理一次性产物**：统一使用 `npm run clean:local`（实现在 `scripts/clean-local.mjs`）：
  - 预览：`npm run clean:local -- --dry-run`
  - 定向：`npm run clean:local -- --only=tmp,bench`
  - 仅操作 `.local/` 内部，拒绝越界路径，永不触碰 `.local-data/` 与 `.worktrees/`；删除前递归检测符号链接与 Windows 联接点（ReparsePoint），发现即中止。
- **执行前防误删钩子**：`.claude/settings.json` 注册了 `PreToolUse`（`Bash`）钩子 `scripts/claude-guard-local-paths.mjs`，拦截直接删除 `.worktrees/`、`.local-data/` 的命令以及会清空忽略目录的 `git clean -x/-X`。

## 三、Git Worktree 生命周期规范

### 1. 路径与命名

- 所有手动或 Agent 创建的 worktree 一律放在 `/.worktrees/` 下，禁止建在仓库外或 `.claude/worktrees/`。
- 目录名统一全小写 ASCII + `-`：
  - 开发分支：目录 `.worktrees/<type>-<slug>` ↔ 分支 `<type>/<slug>`（如 `.worktrees/feat-tray-icon` ↔ `feat/tray-icon`）。
  - 发版/打包验证：目录 `.worktrees/release-<版本号>`，使用 `--detach` 检出对应提交或 tag。

### 2. 创建前准备与工程约束

- 创建前先执行 `git worktree list` 与 `git status` 检查是否有残留，并基于最新主分支创建。
- **Node 依赖防呆**：嵌套在主仓库下的 `.worktrees/<slug>/` 若无本地 `node_modules/`，Node/Vite/esbuild 会沿父目录静默复用主仓库依赖。只要任务涉及 `package.json`、`package-lock.json` 或 `sdk-runtime/` 改动，禁止依赖父目录 `node_modules`，必须在 worktree 内执行独立 `npm ci`。
- **Rust 构建缓存共享**：worktree 中运行 Rust 构建或测试时，必须先把 `CARGO_TARGET_DIR` 设为主检出 `src-tauri/target` 的绝对路径，与主检出共用产物，不得在 worktree 内生成完整 `target`；worktree 内 `build.rs` 生成的 `src-tauri/target/runtime-libs/` 属预期。共用时构建按 Cargo 锁串行，切换 worktree 会重编 `say-it` 本体；改动 `src-tauri/` 下的 `build.rs`、`tauri*.conf.json`、`capabilities/`、`macos/*.m` 或仓库根 `sdk-runtime/` 的任务合并后须在主检出重跑测试。worktree 首次构建前先 `npm run ui:build`（不与 cargo 并行）；`tauri:dev` 只在主检出运行。`npm run check:mac-overlay` 的产物固定在 `<target>/mac-check`。
- 共享缓存的常见排障（快测误用其他分支二进制、`mac-check` 复用旧 `core` 产物）见 `docs/experience/并行worktree共用Cargo产物时快测误用其他分支测试二进制.md` 与 `docs/experience/并行worktree共享Cargo缓存时Mac检查复用旧core产物.md`。
- Windows 像素快照在 worktree 中需把 `SAYIT_OVERLAY_SNAPSHOT_DIR` 指向主检出的 `.local-data/native-overlay-snapshots`（规则见 `docs/rules/原生悬浮窗开发约定.md`）。

### 3. 合并后强制清理（同一任务内完成）

合并并推送到上游后，必须在同一任务内清理该 worktree，禁止遗留空壳或孤儿分支：

1. 核对 worktree 内无未提交改动、无未合并提交。
2. 递归检查 worktree 内是否存在符号链接或 Windows 联接点（ReparsePoint），若有则逐个断开（如 `cmd /c rmdir <junction>`，不带 `/s`）并确认归零，防止连带删除主仓库依赖或产物。
3. 在主检出执行 `git worktree remove .worktrees/<slug>` 与 `git worktree prune`。
4. 删除已合并的本地与远端临时分支。

## 四、Rust 本地编译缓存治理

- 构建产物固定在 `src-tauri/target`，不得在仓库外（尤其 C 盘）另建 target 或缓存目录。
- **分代回收（`scripts/cargo-exec.mjs`）**：脚本调用 Cargo 的 `build` / `test`（如 `run-rust-tests.mjs`、`build-llm-engine.mjs`、`run-ai-live.mjs`）在本地非 CI 环境且本机安装了 `cargo-gc` 时，自动通过 `cargo gc <build|test>` 执行分代清理；CI、未安装 `cargo-gc` 或设置 `SAYIT_NO_CARGO_GC=1`（或 `CARGO_GC_DISABLE=1`）时自动回退原生 `cargo`。保留代数与上限由本机 `%USERPROFILE%\.cargo\config.toml`（或 `~/.cargo/config.toml`）的 `[gc]` 控制。
- **兜底回收（`scripts/rust-cache-guard.mjs`）**：`tauri:dev`、`test:rust` 在 Rust 工具链变更或 `debug` 超过 20 GiB（每天检查一次）时清理 dev profile（工具链变更时一并删除 `target/mac-check`），并回收旧版本 sherpa 预编译库；`tauri:build` 打包前清空本地 `release`，只保留最新一次。直接运行 `cargo` 不经过这两道脚本。
