# 关键决策记录

本文档记录第一、二阶段（`1.1`～`2.3`）实施过程中落地的架构与实现决策（前置 7 项顶层决策见 `重要记录.md`）。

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


## 决策 201：选用官方 `librime 1.18.0`（Windows clang x64 静态构建）+ `rime-ice 2026.06.30` 固定发行包

- **日期**：2026-12-07
- **背景**：`rime/librime` 官方 `1.18.0` 同时提供 `Windows-msvc-x64.7z`（8.05 MB，内含 53 MB `rime.pdb`）与 `Windows-clang-x64.7z`（1.54 MB，不含 PDB）；`iDvel/rime-ice` 的 `nightly` 标签每晚变动，无法做固定 SHA256 校验。
- **决定**：
  1. `librime` 选用 `1.18.0` 的 `rime-1.18.0-Windows-clang-x64.7z`（Commit `1c0a468e7fff2b2763400abe1e892ed66d08b00e`）：体积仅 1.54 MB，经 PE 导入表核验其 `dist/lib/rime.dll` 仅依赖 `KERNEL32.dll` / `USER32.dll` / `ADVAPI32.dll`（零 VC++ 运行库依赖），且官方已编译内置 `librime-lua`、`librime-octagram`、`librime-predict` 插件；
  2. 词库锁定 `iDvel/rime-ice` 固定日期发行版 `2026.06.30` 的 `full.zip`（Commit `6810e8916d160498620a16fef2135956fecbd485`），确保 SHA256 长期稳定可复现；
  3. 仅在 Windows 目标下引入纯 Rust、Apache-2.0 的 `sevenz-rust = "0.6.1"`（`default-features = false`）用于从官方 `.7z` 固实归档顺序解压 `dist/lib/rime.dll`（跳过前置条目时顺序排空至 `io::sink()` 以满足固实块 CRC 校验）。

## 决策 202：内存级屏幕热词合并策略与 Rime 按键掩码归一化

- **日期**：2026-12-07
- **背景**：第三阶段 `3.1` 需在窗口切换后将当前屏幕专词零延迟呈现在候选首位，若每次切窗重写 userdb 并重部署会引发磁盘抖动与延迟；同时 `librime` 使用 `kReleaseMask = 1 << 30`，而 TSF/协议层同时携带 `is_key_up` 与历史 `1 << 14` 释放位。
- **决定**：
  1. 在 `RimeEngine` 内置 `RwLock<SessionHotwordStore>`（内存级拼音键索引），仅在第 0 页按 `rime_api.get_input` 做零磁盘 I/O 匹配并叠加最多 2 条去重热词（标记 `CandidateSource::ScreenHotword`），同时拦截首页数字选词/空格选词/点击选词完成热词上屏与 Rime 组合串清理；
  2. 在 `rime.rs` 的 `to_rime_mask` 中统一将 `is_key_up`、`1 << 14` 与 `1 << 30` 归一化为 `librime` 的 `kReleaseMask = 1 << 30`，确保 Shift 松手切换中英与实测行为一致；
  3. `data_root.rs` 在 `migrate_blocking` 收集迁移清单前与 `request_data_reset` 重启前先调用 `ime::release_engine()`，彻底关闭 LevelDB `userdb` 文件锁并 `FreeLibrary`。

## 决策 203：原生候选条零抢焦加固与语音听写 RAII 双轨守卫

- **日期**：2026-12-07
- **背景**：候选条允许鼠标点击选词与翻页，但 Windows 下仅靠 `WS_EX_NOACTIVATE` 在部分宿主中仍可能触发激活消息；语音听写 `finalize` 存在多条提前返回分支（取消、超时、助手分流、智能处理失败），需保证绝不残留输入法下划线预览或卡住候选条互斥标志。
- **决定**：
  1. `CandidateWindow` 设 `FOCUSABLE = false`，同时在共享 `desktop/native_win/host.rs` 的 `window_proc` 中对 `!W::FOCUSABLE` 窗口拦截 `WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`；
  2. `SessionManager` 在释放会话锁后通过回调通知 `native_candidate`，并接收候选条点选/翻页回调再以 `ServerPush` 驱动 TSF 上屏，不阻塞按键响应；
  3. 听写 `finalize` 采用 `FinalizeImeGuard` RAII 守卫托管 `VoiceImeController` 与 `native_candidate::end_voice_dictation_suppression(epoch)`，确保任意早退或失败分支自动清理组合串并按 `epoch` 安全恢复候选条显示；轨道 A 任意异常或会话失活立即无缝降级轨道 B（`inject_text_inner`），保证永不丢字。

## 决策 204：高风险复审加固（引擎单例生命周期、会话精准绑定与 UI 线程解耦）

- **日期**：2026-12-07
- **背景**：第二阶段高风险审查指出 6 类边界缺陷：`librime` 为进程级单例（新旧实例并存时旧 `Drop` 会调用 `finalize` 销毁新实例）、数据目录迁移与 IME 启停/设参可能并发或回滚滞留回环引擎、听写失败回退或助手分流前可能残留组合串、过期听写可能清除新轮互斥或误推新聚焦会话、第 0 页热词去重后按简单偏移算错 Rime 索引且空格重置高亮、按键热路径广播 `SetLook` 且候选条点击阻塞共享 Win32 UI 线程。
- **决定**：
  1. `ime/mod.rs` 引入 `replace_engine_slot` 强制先释放旧 `RimeEngine` 再打开新实例；`migrate_data_root` 持有 `ImeRuntime::hold_for_data_root_migration()` 互斥锁，迁移前调用 `suspend_for_migration`，失败时调用 `restore_after_failed_migration` 恢复原数据目录引擎或显式切入 `"error"` 停服态；`update_settings` 校验 `data_root::ensure_writable` 与迁移互斥；
  2. `ImeCommitBridge` 与 `SessionManager::send_push_to_session` 强制绑定轨道 A 启动时锁定的 `session_id`，推/提交要求仍聚焦且非受保护态，取消仅定向发送给原绑定会话；`native_candidate` 听写互斥改用 `ACTIVE_VOICE_EPOCH` 原子 CAS；`dictation.rs` 在全部 `fail_with_raw_fallback` 与 `assistant_processed` 分流前显式 `cancel_preview()`；
  3. `RimeEngine` 第 0 页为每条展示候选维护精确映射 `PageEntrySource::{Hotword, Rime(usize)}` 及合成高亮位 `merged_highlight`，彻底消除去重偏移错选与空格只选首项问题；
  4. `native_candidate` 仅在挂载时同步一次主题，并将鼠标点击/翻页动作通过专用后台工作线程派发，绝不在共享 Win32 UI 线程等待业务锁。

## 决策 301：`sayit-llm` 懒切换新建 backend sampler 与只读共享屏幕前缀检查点

- **日期**：2026-12-07
- **背景**：核查 `llama-cpp-sys-2`（`llama-sampler.cpp:740`）源码确认 `llama_sampler_chain_backend_init` 断言 `GGML_ASSERT(chain->is_init == false)`，将已初始化的同一 sampler 再次传入 `llama_set_sampler` 必触发 abort 崩溃；同时 `llama-context.cpp:1739/1758` 每次真正增删 sampler 均置 `sched_need_reserve = true`；此外 `score()` 不得用含前文与 `assistant` 尾部的整段 prompt 覆写 `ime_prefix_checkpoint`，输入法侧 `run` 亦不得覆写听写 `HEAD/BODY` 检查点。
- **决定**：
  1. 在 `Engine` 中维护 `sampler_attached: bool` 懒切换状态：`detach_backend_sampler()` 仅在首次进入 `score` 时解绑并 `llama_sampler_free` 释放旧 sampler；`ensure_backend_sampler()` 仅在切回 `run` 时构造全新 `is_init == false` 的 greedy sampler 并绑定。
     - **性能影响**：连续听写 `run` 始终处于 `sampler_attached == true`，零切换、零 `sched_reserve`，吞吐 100% 零回归；同窗口连续 `score` 始终处于 `sampler_attached == false`，零重复 `sched_reserve`；仅在 `score`↔`run` 跨模式边界触发单次 `sched_reserve`；
  2. `ScoreRequest` 增加 `screenPrefix`：命中同窗口 `ime_prefix_checkpoint` 时直接按引用恢复（零 `.clone()`）并仅在局部 `eval_state` 增量计算前文与尾部，绝不覆写共享屏幕前缀快照；未命中时仅缓存纯屏幕前缀；
  3. `RunRequest` 新增显式 `ime: bool` 字段：输入法侧请求一律显式设 `ime: true` 跳过听写 `HEAD/BODY` 写入；`main.rs` 引入 `pending` 请求集合过滤迟到 `cancel`，消除 `withdrawn` 累积。

## 决策 302：输入法 AI 资源仲裁严禁冷加载、覆盖层原索引委托与边界防护加固

- **日期**：2026-12-07
- **背景**：审查指出 5 类关键交互与安全边界问题：AI 重排选词直接 `clear_composition` 会丢弃长句剩余拼音并跳过 Rime 词频学习；非组合态 `Ctrl+Enter` 纠错会劫持微信/飞书发送快捷键；`Shift+Tab` 在续写可见时会误上屏；在途 AI 任务未 `abort()` 且 `PriorityArbiter` 存在锁外检查竞态；黑名单校验存在漏检与旧窗口提交竞态。
- **决定**：
  1. `SessionManager` 引入 `CandidateOverrideTarget::{EngineIndex(usize), CommitSynthesized(String)}`：AI 重排项选中时统一委托 `engine.select_candidate(orig_idx)` 保留长句剩余拼音并触发 Rime 词频学习，仅 AI 纠错合成整句走 `clear_composition + commit`；
  2. `Ctrl+Enter` 纠错严格限定在组合态（`composing && !preedit.is_empty()`），非组合态 100% 放行；续写采纳严格校验无 Shift/Ctrl/Alt/Super 修饰键，100% 放行 `Shift+Tab`；
  3. 三个 AI 调度器保存每个 `session_id` 在途 `AbortHandle`，在 `bump_generation`/`clear_session` 时立即 `abort()` 触发 `Withdraw::drop` 发送 `cancel`；`PriorityArbiter` 在持有 `active_ime` 锁内同步复查 `active_dictation` 彻底消除竞态；
  4. `screen_context.rs` 合并用户黑名单与 `BUILTIN_SENSITIVE_APPS` 传入底层探针，复验探针返回的 `process_name`/`app_name`，并以 `commit_lock` + 过期 `gen`/焦点/受保护/黑名单复核兜底；`ime/mod.rs` 在 `KeyActivity` 与 `CorrectionRequested` 前同步校验黑名单。

## 决策 401：前端双模式设置整合、引导非阻塞可选入口与发版许可溯源门禁

- **日期**：2026-12-07
- **背景**：需要让默认关闭的输入法在专业模式、简单模式与新手引导中均可顺畅触达且不打扰纯语音用户；同时必须防止后续升级 TSF / `librime` / 词库版本时清单与发版内置许可文件脱节。
- **决定**：
  1. `useImeStore.ts` 采用引用计数式 `IME_STATUS_CHANGED_EVENT` 订阅与失败刷新保留错误语义（`refresh({ preserveError: true })`），避免开启/保存失败后状态回拉擦除用户可见报错；
  2. `ImeSettingsPanel.tsx` 复用 `DESIGN.md` 纯留白无线 `Group`/`Row`/`Reveal` 结构，零暴露 Rime 术语；挂载于专业模式「输入 → 输入法」、简单模式「设置 → 通用与外观」与设置搜索索引；
  3. 引导最后一步（`TriggerStep.tsx`）仅在 Windows 渲染默认关闭的可选输入法体验卡，点击「立即启用」内联展示下载进度与 UAC 说明，取消/失败可一键退回且绝不阻塞「开始使用」；
  4. 新增 `scripts/fetch-ime-assets.mjs` 并在 `scripts/verify-release-version.mjs` 与 `.github/workflows/ci.yml` 强制执行 `--verify-manifest` 离线校验，把 `ime-packs/windows-ime.json` 的 40 位 Commit / SHA256 与 `LICENSE` / `GPL-3.0.txt` / `LIBRIME_BSD-3-Clause.txt` / `WEASEL_AND_IME_NOTICES.txt` 双向绑定，资产拉取缓存限定落盘 `.local/ime-assets/`。
