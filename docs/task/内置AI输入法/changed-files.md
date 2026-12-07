# 第一阶段变更文件清单

## 一、主仓库新增文件（`say-it`，尚未提交）

- `docs/task/内置AI输入法/IPC协议规范.md`：`sayit-ime-ipc` v1 完整线协议规范（独立身份、Pipe ACL、帧格式、80ms 超时与断连冷却、密码框保护、请求/响应/主动推送报文与错误码）
- `docs/task/内置AI输入法/progress.md`：阶段进度记录
- `docs/task/内置AI输入法/decisions.md`：第一阶段关键技术决策记录
- `docs/task/内置AI输入法/handoff.md`：向第二阶段交接的接口与注意事项
- `docs/task/内置AI输入法/changed-files.md`：本文件
- `docs/task/内置AI输入法/test-report.md`：自动化验证结果与真机验收步骤清单
- `src-tauri/src/ime/mod.rs`：IME 子系统总入口、`ImeRuntime`、按配置条件启动与退出关闭、命令编排与事件广播
- `src-tauri/src/ime/protocol.rs`：IPC v1 协议数据结构、4 字节长度前缀帧编解码器与单元测试
- `src-tauri/src/ime/session.rs`：平台无关 `ImeEngine` / `ImeSessionState` / `ImeCommitBridge` 抽象、`SessionManager` 多会话焦点管理、语音推送桥接与调试用 `LoopbackEngine`
- `src-tauri/src/ime/ipc_windows.rs`：Windows 全双工 Named Pipe 服务端（显式 Tokio runtime `enter/spawn`、精简权限掩码 `0x0012019B` + `reject_remote_clients` + Low-IL SDDL、同会话 PID 校验、存活标志与同步等待释放的 `stop_async`）及回环/重启/非 Tokio 线程单测
- `src-tauri/src/ime/installer_windows.rs`：TSF 清单解析、带超时与大小上限的流式下载及节流进度、`SHGetKnownFolderPath(FOLDERID_ProgramData)` 目录定位、先锁 ACL 再目标位 SHA256 复验的提权注册、防二次重命名与目录级 `MOVEFILE_DELAY_UNTIL_REBOOT` 卸载清理
- `src-tauri/src/ime/unsupported.rs`：非 Windows 平台占位实现
- `src-tauri/src/commands/ime.rs`：`get_ime_status`、`enable_ime`、`disable_ime`、`update_ime_settings` 命令处理器

## 二、主仓库修改文件（`say-it`，尚未提交）

- `ime-packs/windows-ime.json`：回填 `tsfShell` `v0.1.1` 的 `sourceCommit`、`upstreamCommit`、`releaseUrl` 以及 x64/x86 DLL 下载地址与 SHA256
- `src-tauri/Cargo.toml`：在 Windows 目标下为已有 `windows = "0.58"` 依赖补充 `Win32_Security`、`Win32_Security_Authorization`、`Win32_System_Registry`、`Win32_System_RemoteDesktop`、`Win32_UI_Shell` 特性
- `src-tauri/src/state.rs`：新增默认关闭的 `ImeSettings`（带 `#[serde(default)]` 与 `.normalized()`）及 `RuntimeState.ime` / `ime_runtime`
- `src-tauri/src/persistence.rs`：`PersistedData` 增加 `#[serde(default)] ime: ImeSettings`、持久化保存与老版本 JSON 向后兼容单测
- `src-tauri/src/commands/mod.rs`：导出 `ime` 命令模块
- `src-tauri/src/main.rs`：注册 `ime` 模块、在 `main()` 顶部处理 `--ime-register` / `--ime-unregister`、加载持久化配置并按开关初始化、注册 4 个 Tauri 命令并在 `RunEvent::Exit` 关闭 IPC
- `src-tauri/src/application/data_root.rs`：将 `ime` 目录纳入 `MIGRATABLE_DIRS`，配合下载前 `ensure_writable` 校验
- `src-tauri/nsis-installer.nsi`：将 `Section Uninstall` 中的 `CheckIfAppIsRunning` 调整至 `NSIS_HOOK_PREUNINSTALL` 之前（与 `Section Install` 对齐）
- `src-tauri/nsis-hooks.nsh`：在 `NSIS_HOOK_PREUNINSTALL` 中仅对非升级卸载（`$UpdateMode <> 1`）按 64/32 位视图检测 CLSID 与 `CTF\TIP` 并静默提权执行 `--ime-unregister`
- `ui/src/lib/tauri.ts`：新增 `CMD` 常量、`IME_STATUS_CHANGED_EVENT` 与 `ImeSettings` / `ImeStatus` / `ImeDownloadProgress` 类型定义
- `docs/task/内置AI输入法/00-任务总览.md`：更新第一阶段及任务 `1.2` / `1.3` 状态与最近记录
- `docs/task/内置AI输入法/任务/第一阶段-协议迁移、独立TSF壳与通信骨架/1.2-建立独立sayit-weasel仓库与极薄TSF接入壳.md`：更新任务状态与执行记录
- `docs/task/内置AI输入法/任务/第一阶段-协议迁移、独立TSF壳与通信骨架/1.3-主进程IME-IPC服务端与一键注册注销管理.md`：更新任务状态与执行记录

## 三、独立 Fork 仓库变更（`https://github.com/henjicc/sayit-weasel`，已提交并发布 `v0.1.1`）

- 分支：`sayit`（Commit `b2d8cd9c134af6fd03231bcf11eaa942d651e5bb`，上游基线 `rime/weasel@78ca35b4d2bacd8066ac4379b8ba5b2182b5ada7`）
- 新增：`CMakeLists.txt`、`.github/workflows/build-sayit-tsf.yml`、`include/SayItIPC.h`、`WeaselIPC/SayItClient.cpp`、`SAYIT_README.md`
- 最小修改：`include/WeaselConstants.h`、`include/WeaselUtility.h`、`include/WeaselIPCData.h`、`WeaselTSF/`（独立 CLSID/Profile/语言栏/显示名/Pipe 名、移除 `WeaselUI` 与 `WeaselServer.exe` 拉起、80ms 快速超时与冷却直通、密码框检测、STA `HWND_MESSAGE` 语音推送上屏）、`.gitignore`、`.github/workflows/ci.yml`
