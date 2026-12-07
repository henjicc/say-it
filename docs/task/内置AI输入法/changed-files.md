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


---

# 第二阶段变更文件清单

## 一、第二阶段新增文件（`say-it`，待主控验收提交）

- `src-tauri/src/ime/rime_ffi.rs`：`librime` C ABI 结构绑定与 Windows `LoadLibraryW` 按需动态加载（未启用零加载）
- `src-tauri/src/ime/dictionary.rs`：`librime` `.7z` 固实提取、雾凇词库 `.zip` 安全解压、SHA256 校验下载（含 `flush`/`rename` 异常分支 `.part` 清理）、`<data_root>/ime/` 目录布局与 `ImeSettings -> default.custom.yaml` / 模糊音补丁生成
- `src-tauri/src/ime/rime.rs`：`RimeEngine`（实现 `ImeEngine` trait：全拼、小鹤/自然码/微软双拼、模糊音、Shift 中英切换、用户词频持久化、`reconfigure` 同步更新方案元信息、`select_labels` 边界保护、第 0 页内存级屏幕热词精确条目索引映射 `PageEntrySource` 与高亮保持、及真实 `librime` 端到端测试）
- `src-tauri/crates/overlay-core/src/ime_candidate.rs`：原生输入法候选条跨平台模型、点击命中测试（`Update` 清理 `pressed`/越界 `hover`）、亮/暗双主题（暗色高亮文字由 `look.theme.accent` 派生）、`DESIGN.md` 同心圆角视觉（`8px = 4px + 4px`）、屏幕热词/AI 重排微标、灰字 Tab 续写槽位与多屏混合 DPI 防溢出定位纯函数
- `src-tauri/src/desktop/native_candidate.rs`：Windows 原生候选条窗口控制器（`FOCUSABLE = false` 不抢焦点、首次挂载同步主题而不在按键热路径广播 `SetLook`、鼠标动作异步工作线程派发、多屏工作区与 DPI 查询、基于 `epoch` CAS 的原生语音指示器互斥协调）
- `src-tauri/src/desktop/native_win/candidate.rs`：候选条离屏快照测试驱动
- `src-tauri/src/desktop/native_win/snapshot/candidate.rs`：候选条离屏渲染快照场景（亮/暗主题、96/144 DPI、微标、Tab 续写、长候选与边缘定位）
- `src-tauri/src/application/dictation/ime_bridge.rs`：语音听写原生流式上屏与双轨自动降级控制器（绑定轨道 A 启动时锁定的目标 `session_id`、40 ms 节流预览、原地 Commit 不动剪贴板、取消仅清理原绑定会话、断连/失焦无缝回退轨道 B）

## 二、第二阶段修改文件（`say-it`，待主控验收提交）

- `ime-packs/windows-ime.json`：回填官方 `librime 1.18.0`（`rime-1.18.0-Windows-clang-x64.7z`）与 `iDvel/rime-ice 2026.06.30`（`full.zip`）真实下载 URL、Commit、文件大小与 SHA256
- `src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`：Windows 目标下新增纯 Rust `sevenz-rust = "0.6.1"`（`default-features = false`）用于解压官方 `librime` `.7z`
- `src-tauri/src/ime/protocol.rs`：`CandidatePayload` 扩展向后兼容的 `#[serde(default)] source: CandidateSource`
- `src-tauri/src/ime/session.rs`：`ImeEngine` 增加 `sync_mode`（`schema_id`/`schema_name` 返回拥有型 `String`），`SessionManager` 增加轻量 `CandidateUiObserver` 通知回调、精确目标 `session_id` 校验语音推送（`send_push_to_session`）与候选条点击/翻页动作回传（`handle_candidate_bar_action`）
- `src-tauri/src/ime/ipc_windows.rs`：桥接目标会话语音推送（`active_ime_session_for_foreground`、`push/commit/cancel_voice_*` 绑定 `session_id`）
- `src-tauri/src/ime/mod.rs`：接入 `RimeEngine` 先释旧后开新的安全替换（`replace_engine_slot`）、数据目录迁移互斥与失败回滚/显式错误态（`hold_for_data_root_migration`、`suspend_for_migration`、`restore_after_failed_migration`）、`update_settings` 可写性与迁移互斥校验、以及 `native_candidate` 双向绑定
- `src-tauri/src/application/data_root.rs`：在 `migrate_data_root` 全程持有 IME 生命周期互斥锁，迁移前调用 `ime::suspend_for_migration` 释放 IPC 与 LevelDB 句柄，任意失败路径调用 `ime::restore_after_failed_migration` 恢复原目录引擎（`request_data_reset` 重启前同步释放）
- `src-tauri/crates/overlay-core/src/lib.rs`：导出 `ime_candidate` 模块
- `src-tauri/src/desktop/mod.rs`、`src-tauri/src/desktop/native_win/mod.rs`、`src-tauri/src/desktop/native_win/snapshot/mod.rs`：注册 `native_candidate` 与候选条快照模块
- `src-tauri/src/desktop/native_win/host.rs`：对 `!W::FOCUSABLE` 窗口拦截 `WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`，并补充测试期 `set_window_look`
- `src-tauri/src/application/dictation.rs`、`src-tauri/src/application/dictation/delivery.rs`：启动时判定双轨并以听写 `epoch` 抑制候选条、识别结果更新时按绑定 `session_id` 节流推送原生下划线预览、在 `fail_with_raw_fallback` 粘贴回退与意图转助手分流前显式取消组合串、松手提交优先原生 Commit 失败自动降级轨道 B、取消/报错/早退通过 RAII 守卫清空组合串并按 `epoch` 安全释放候选条互斥
- `docs/task/内置AI输入法/` 下总览、进度、决策、交接、变更清单、测试报告及 `2.1`～`2.3` 任务文件


---

# 第三阶段变更文件清单

## 一、第三阶段新增文件（`say-it`，待主控验收提交）

- `src-tauri/src/ime/hotword_extractor.rs`：内置高频单字拼音表（无重复键、`尾 -> wei`）+ 按需加载 `rime-ice` `8105.dict.yaml`、强制脱敏中文专词/实体与英文驼峰/下划线/数字标识符抽取（上限 240 条）、融合 `customization.rs` 全局热词与 `learning.rs` 已确认 `active` 规则（上限 300 条）及单元测试
- `src-tauri/src/ime/screen_context.rs`：面向输入法的低功耗事件驱动屏幕上下文监听（UIA 优先 + 仅开启屏幕热词时 800ms 防抖 / 5s 节流本地 OCR、合并内置密码管理器黑名单传入探针并复验 `process_name`/`app_name`、`commit_lock` + 过期 `gen`/焦点/黑名单锁内复核、最近 2 窗口 180s 衰减队列、1000 字符脱敏摘要缓存与 GPU 前缀预热触发）及单元测试
- `src-tauri/src/ime/ai_rerank.rs`：候选语义打分重排调度器（短/长句防抖、80ms 硬超时、`AbortHandle` 即时中止在途任务、输出原始引擎索引 `orig_indices`、0.65 logprob 显著差值阈值防跳动、首项屏幕热词礼让）及单元测试
- `src-tauri/src/ime/ai_completion.rs`：屏幕感知句末灰字续写控制器（空组合态 + 刚上屏 ≥ 3 字 + 300ms 停顿 + 非代码编辑器门控、≤ 20 token 极短生成、`AbortHandle` 即时取消、标签与重叠前缀清洗过滤）及单元测试
- `src-tauri/src/ime/ai_correction.rs`：触发式错拼音/同音专词整句纠错控制器（严格限定组合态 `Ctrl+Enter` 触发、携带拼音串 + Rime 候选 + 屏幕上下文、1500ms 超时、`AbortHandle` 即时取消、首位合成整句与其余原索引映射）及单元测试

## 二、第三阶段修改文件（`say-it`，待主控验收提交）

- `src-tauri/src/active_app_context/mod.rs`：导出轻量同步采样接口 `capture_for_ime_context`（固定本地 OCR，复用黑名单与密码框拦截，不改变听写链路）
- `src-tauri/llm-engine/src/engine.rs`、`src-tauri/llm-engine/src/main.rs`：新增 `warm_prefix` 与 `score` 命令（独立 `ime_prefix_checkpoint` 槽位、懒切换解绑/重建全新 greedy sampler 避免 `GGML_ASSERT(is_init == false)` 与重复 `sched_reserve`、按引用恢复状态零拷贝且不以整段 prompt 覆写屏幕前缀、显式 `ime: bool` 隔离听写检查点、`pending` 集防迟到 `cancel` 累积），扩展 `run` 支持可选 `stop` 与 `prefixKey` 并补充单测
- `src-tauri/src/providers/local_llm.rs`：新增 `TaskPriority` 与锁内复查竞态消除的 `PriorityArbiter`（语音正式整理 > 边说边整理 > 主动纠错 > 续写 > 自动重排 > 前缀预热）、非冷加载 `get_ready_link` 门控与输入法异步封装（显式传 `ime: true` 与 `screenPrefix`）及单测
- `src-tauri/src/ime/session.rs`：扩展 `SessionManager` 维护 `key_revision`、内存态 `recent_committed`、`CandidateOverrideTarget` 覆盖层选词（重排委托 `select_candidate(orig_idx)` 保留剩余拼音与词频学习，仅纠错合成整句清空提交）、无修饰键 `Tab` 采纳续写（放行 `Shift+Tab`）、严格限定组合态 `Ctrl+Enter` 纠错（非组合态 100% 放行）、`prune_stale_sessions` 同步派发 `SessionRemoved` 及完整回归单测
- `src-tauri/src/ime/mod.rs`：注册第三阶段 5 个新模块，在 `ImeRuntime` 托管屏幕上下文与 AI 调度器，`KeyActivity`/`CorrectionRequested` 强制校验黑名单应用并随输入法启停、设置更新与迁移重置同步加载/清理
- `src-tauri/crates/overlay-core/src/ime_candidate.rs`、`src-tauri/src/desktop/native_candidate.rs`：使 `ImeCandidateViewModel::is_empty()` 与 `sync_candidate_bar` 支持无 `preedit` 时的独立 `AiHintState`（灰字 Tab 续写与非拼音态纠错建议）渲染与布局
- `docs/task/内置AI输入法/` 下总览、进度、决策、交接、变更清单、测试报告及 `3.1`～`3.3` 任务文件


---

# 第四阶段变更文件清单

## 一、第四阶段新增文件（`say-it`，待主控验收提交）

- `ui/src/store/useImeStore.ts`：输入法状态与进度事件 Zustand Store（对接 `get_ime_status`、`enable_ime`、`disable_ime`、`update_ime_settings` 与 `ime-status-changed`，引用计数订阅失败自动重试、单调版本号防乱序回写、静默刷新保错、启停双方向 UAC 取消友好文案及与 Rust `ImeSettings::default()` 对齐的默认值）
- `ui/src/views/ime/ImeSettingsPanel.tsx`：遵循 `DESIGN.md` 的默认关闭输入法设置主面板（总开关与进度/UAC 反馈无空行高占位、全拼及 7 种双拼方案、模糊音、Shift 中英切换、每页候选词数、屏幕动态热词/候选语义重排/Tab 灰字续写/Ctrl+Enter 错拼纠错、GPU 驻留说明、重新部署与反作弊游戏限制提示、非 Windows 优雅提示）
- `ui/src/views/ime/ImeSettingsPanel.test.tsx`：输入法设置面板与 Store Vitest + RTL 单元测试（6 项，含关闭取消 UAC 不被 `ready` 冲掉与异步乱序 `refresh()` 回归）
- `scripts/fetch-ime-assets.mjs`：`ime-packs/windows-ime.json` 清单结构/SHA256/40 位 Commit/安全单段 `filename` 与 `version`/目标子树越界校验及许可溯源核验（统一 `sourceRepo || upstreamRepo`），流式下载支持 `AbortController` 超时与字节上限 `Transform` 即时中止并清理 `.part`
- `scripts/fetch-ime-assets.test.mjs`：清单与许可校验、路径穿越/超限流/超时截断与缓存复用单测（4 项）
- `docs/experience/Windows-TSF输入法AppContainer沙盒权限与NamedPipe防抢注.md`：Windows TSF 沙盒权限、SDDL 防抢注与占用 DLL 延迟清理脱敏经验
- `docs/experience/llama-cpp-backend-sampler重复绑定触发GGML_ASSERT与懒切换方案.md`：`sayit-llm` `sampler_attached` 懒切换防崩溃与只读屏幕前缀检查点脱敏经验

## 二、第四阶段修改文件（`say-it`，待主控验收提交）

- `ui/src/lib/tauri.ts`：`ImePhase` 补齐 `"deploying"`
- `ui/src/store/useUiStore.ts`：`DictationNodeKey` 增加 `"ime"`
- `ui/src/App.tsx`、`ui/src/App.test.tsx`：挂载 `retainImeEventSubscription()` 与启动状态同步并补齐对应单测 mock
- `ui/src/views/dictation/DictationPage.tsx`：专业模式「输入」中栏接入「输入法」节点
- `ui/src/views/simple/SimpleSettings.tsx`：简单模式「设置 → 通用与外观」挂载 `ImeSettingsPanel`
- `ui/src/features/settings/SettingsSearch.tsx`：设置搜索登记「说吧输入法」条目
- `ui/src/components/onboarding/TriggerStep.tsx`：新手引导最后一步嵌入默认关闭的可选输入法体验卡（仅 Windows，不阻塞完成引导）
- `ui/src/components/OnboardingWizard.test.tsx`：补充完成引导零触发输入法断言及 UAC 取消不阻塞引导回归用例
- `src-tauri/resources/licenses/WEASEL_AND_IME_NOTICES.txt`：补齐 `sayit-weasel`、`rime/weasel`、`librime`、`rime-ice` 精确版本、Commit 与 Release 溯源链接
- `package.json`：`test:scripts` 纳入 `scripts/fetch-ime-assets.test.mjs`，新增 `verify:ime` 命令
- `scripts/verify-release-version.mjs`：发版校验同步执行 `verifyImeManifestAndLicenses`
- `.github/workflows/ci.yml`：CI `verify` job 补充 `npm run test:scripts` 与 `npm run verify:ime`
- `docs/task/内置AI输入法/` 下总览、进度、决策、交接、变更清单、测试报告及 `4.1`、`4.2` 任务文件
