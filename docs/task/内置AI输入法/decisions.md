# 关键决策记录（第一阶段）

本文档记录第一阶段（`1.1`～`1.3`）实施过程中落地的架构与实现决策（前置 7 项顶层决策见 `重要记录.md`）。

## 决策 101：`sayit-weasel` 剥离 Boost 与 `WeaselUI`，采用纯 Win32 + C++17 构建极薄 TSF DLL

- **日期**：2026-12-07
- **背景**：上游 `rime/weasel` 的 `WeaselTSF` 通过 `WeaselIPC` 依赖 Boost（`boost::serialization`/`boost::thread`/`boost::interprocess`），且通过 `CandidateList` 直接链接 `WeaselUI`（Direct2D/WTL 弹窗）。本方案由「说吧！」Rust 主进程负责 `librime` 与原生候选条渲染，不需要在每个宿主进程里加载 Boost 或第二套候选 UI。
- **决定**：
  1. 在 `include/WeaselIPCData.h` 用 `#ifdef WEASEL_WITH_BOOST` 隔离 Boost 序列化，新增零外部依赖的 `include/SayItIPC.h` + `WeaselIPC/SayItClient.cpp`；
  2. 将 `WeaselTSF/CandidateList.cpp` 改为无窗口的纯 `ITfCandidateListUIElement` 元数据实现，移除 `WeaselUI` 链接；
  3. 在 `WeaselTSF/stdafx.h` 内置确定性轻量 `CComPtr<T>`，避免依赖本机或 CI 环境中不一定安装的 ATL/MFC 组件；
  4. 新增顶层 `CMakeLists.txt` 与 `.github/workflows/build-sayit-tsf.yml`，静态链接 CRT（`/MT`），仅依赖 5 个 Windows 核心系统 DLL（`KERNEL32`/`USER32`/`ADVAPI32`/`ole32`/`OLEAUT32`），同步产出 `sayit-tsf-x64.dll` 与 `sayit-tsf-x86.dll`。
- **效果**：单架构 DLL 约 520～590 KB，CI 在 `windows-latest` 约 1 分 18 秒即可完成双架构编译、导出符号校验与带 SHA256 的 GitHub Release 发布，且不破坏上游 `WeaselTSF` 核心兼容逻辑，便于后续 `git merge upstream`。

## 决策 102：单全双工 Named Pipe + 长度前缀 UTF-8 JSON 线协议（`sayit-ime-ipc` v1）

- **日期**：2026-12-07
- **背景**：需要同时支持同步低延迟按键请求（`< 80 ms` 硬超时）、准确多屏 32 位光标 `RECT`、密码框/焦点状态上报，以及服务端异步推送语音流式预览（`set_composition`/`commit_text`/`cancel_composition`）到宿主应用的 TSF STA 线程，并兼容 32 位 x86 DLL 与 64 位 Rust 主进程。
- **决定**：
  1. 管道名定为 `\\.\pipe\SayItImePipe_<session_id>`（按 `ProcessIdToSessionId` 隔离会话，避免 AppContainer 下用户名不一致）；
  2. 采用字节流模式 + 4 字节小端长度前缀 + UTF-8 JSON（最大 64 KiB），完全规避 x86/x64 结构体对齐差异，直接对接 `tokio::net::windows::named_pipe` 全双工 `split`；
  3. C++ 侧使用独立重叠 I/O 读线程接收响应与异步 `push` 帧，经 STA 隐藏消息窗（`HWND_MESSAGE` + `WM_SAYIT_PUSH`）在宿主 UI 线程安全执行 TSF EditSession；
  4. 断连与超时立即进入 `1500 ms` 冷却期，击键零系统调用直接放行（英文直通），绝不拉起 `WeaselServer.exe`。

## 决策 103：主进程提权注册采用隐藏子命令 + `%ProgramData%\SayItIME` + AppContainer SDDL

- **日期**：2026-12-07
- **背景**：主安装器维持 NSIS `currentUser` 免提权模式（`$LOCALAPPDATA\say-it` 默认无 `ALL APPLICATION PACKAGES` 读取权限，Edge/UWP 沙盒无法加载其中的 TSF DLL），且不应额外维护独立安装器 exe。
- **决定**：
  1. 复用主程序入口，在 `main()` 最顶部（先于 tokio 与单实例插件）解析 `--ime-register --source-dir <dir>` 与 `--ime-unregister`；
  2. 用户主动开启时经单次 `ShellExecuteExW("runas")` 将 SHA256 校验后的 x64/x86 DLL 部署至 `%ProgramData%\SayItIME`，用 `SetNamedSecurityInfoW` 赋予 `ALL APPLICATION PACKAGES (S-1-15-2-1)` 与 `Users` 读取执行权限，并分别调用 `System32\regsvr32.exe /s` 与 `SysWOW64\regsvr32.exe /s` 完成 64/32 位 COM 与 TSF Profile 注册；
  3. 卸载或升级遇文件占用时，先重命名旧 DLL 并调用 `MoveFileExW(..., MOVEFILE_DELAY_UNTIL_REBOOT)` 标记重启清理；`nsis-hooks.nsh` 的 `NSIS_HOOK_PREUNINSTALL` 检测已注册 CLSID 时触发 `--ime-unregister`。

## 决策 104：Named Pipe 安全描述符与提权安装安全边界加固

- **日期**：2026-12-07
- **决定**：
  1. Rust Named Pipe 服务端动态读取当前进程 `TokenUser` SID，构造 `D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x0012019B;;;{user_sid})(A;;0x0012019B;;;AC)S:(ML;;NW;;;LW)`（显式排除 `FILE_CREATE_PIPE_INSTANCE = 0x0004` 防止沙盒抢注同名管道实例），启用 `reject_remote_clients(true)`，并在每次 `connect()` 后通过 `GetNamedPipeClientProcessId` + `ProcessIdToSessionId` 强制校验客户端归属当前桌面会话；
  2. `install_dir()` 通过 `SHGetKnownFolderPath(FOLDERID_ProgramData)` 获取受信任目录（不读可变环境变量）；`execute_elevated_register` 先建目录并锁紧 ACL，复制到受保护目录后再按内置清单直接重算复验 SHA256（消除 TOCTOU）；
  3. 卸载钩子置于 `nsis-installer.nsi` 的 `CheckIfAppIsRunning` 之后且限定 `$UpdateMode <> 1`，分别检查 64 位与 32 位注册表视图（CLSID 与 `CTF\TIP`），避免覆盖升级误触发 UAC 注销；
  4. `Cargo.toml` 保留 `Win32_System_Registry` 特性：在 `windows = "0.58"` 中，`SHELLEXECUTEINFOW.hkeyClass` 依赖 `HKEY`，移除该特性会导致 `ShellExecuteExW`/`SHELLEXECUTEINFOW` 编译报错 `E0432`。
