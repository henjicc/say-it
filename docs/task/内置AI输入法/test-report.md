# 第一阶段测试与验收报告

## 一、自动化验证结果（已执行并全部通过）

### 1. 独立仓库 `henjicc/sayit-weasel` 构建与产物验证
- **本地 MSVC 19.44 + CMake Release 编译**：
  - `sayit-tsf-x64.dll`（x64，静态 CRT）：编译链接 0 错误 0 警告。
  - `sayit-tsf-x86.dll`（Win32/x86，静态 CRT）：编译链接 0 错误 0 警告。
- **二进制导出与依赖核验（`dumpbin /EXPORTS /DEPENDENTS`）**：
  - x64 与 x86 均完整导出 `DllCanUnloadNow`、`DllGetClassObject`、`DllRegisterServer`、`DllUnregisterServer`。
  - 动态库依赖仅含 5 个系统核心 DLL（`USER32.dll`、`ADVAPI32.dll`、`ole32.dll`、`OLEAUT32.dll`、`KERNEL32.dll`），无 VC++ 运行库、无 Boost、无 `WeaselUI`。
- **GitHub Actions CI（`windows-latest`，Run `47776153801`，Tag `v0.1.1`）**：
  - 全部步骤绿灯（耗时 1m18s），自动产出并发布 `https://github.com/henjicc/sayit-weasel/releases/tag/v0.1.1`：
    - `sayit-tsf-x64.dll`（`590336` bytes，SHA256: `c45cb916fe743a58af0a216f33beeeec5de90dfaf9cace9c520ce2da3c6365ed`）
    - `sayit-tsf-x86.dll`（`522240` bytes，SHA256: `74f1e5652ebfe738c5565f7dfadacca6c9f43d28602b86cea40980a09fa817db`）
    - `sha256sums.txt`

### 2. 主仓库 Rust 单元测试
- `cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- ime::`（`ime::` 模块全部 **19 项单测全通过**，无新增编译告警）：
  - `ime::protocol::tests::frame_roundtrip_preserves_utf8_and_chinese`（中文与 emoji UTF-8 帧往返）
  - `ime::protocol::tests::decode_rejects_zero_and_oversized_frames`（零长/超长/截断帧拦截）
  - `ime::protocol::tests::request_and_response_schema_matches_tsf_client`（与 C++ 侧 JSON 契约一致）
  - `ime::session::tests::loopback_composes_commits_and_pushes_voice_text`（回环组合上屏与语音推送）
  - `ime::session::tests::password_field_blocks_keys_and_voice_push_and_clears_preedit`（密码框清空残留组合串并拒绝按键与语音注入）
  - `ime::session::tests::cross_connection_session_spoofing_is_rejected`（跨连接伪造 `session_id` 全部拒绝）
  - `ime::session::tests::start_session_replacement_clears_previous_focus`（同连接重建会话同步清理旧焦点）
  - `ime::session::tests::prune_removes_closed_or_stale_sessions`（断开/过期会话自动清理）
  - `ime::ipc_windows::tests::pipe_sddl_excludes_create_pipe_instance_bit`（管道 SDDL 使用 `0x0012019B` 排除 `FILE_CREATE_PIPE_INSTANCE`）
  - `ime::ipc_windows::tests::named_pipe_roundtrip_key_and_voice_push`（真实 Windows Named Pipe + AppContainer/Low-IL SDDL 创建、同会话校验、按键回环与异步推送全链路）
  - `ime::ipc_windows::tests::start_on_pipe_works_from_non_tokio_os_thread`（脱离 Tokio 线程启动 Named Pipe 不 panic）
  - `ime::ipc_windows::tests::stop_and_immediate_restart_succeeds_without_pipe_race`（5 轮连续 `stop_async -> 立即重建首实例` 无竞态）
  - `ime::installer_windows::tests::embedded_manifest_has_valid_x64_and_x86_tsf_entries`（清单元数据完整性校验）
  - `ime::installer_windows::tests::install_dir_resolves_via_known_folder_api`（`SHGetKnownFolderPath` 解析受信任目录）
  - `ime::installer_windows::tests::windows_arg_quoting_handles_trailing_backslash_and_quotes`（`CommandLineToArgvW` 参数转义）
  - `ime::installer_windows::tests::cli_parser_handles_register_unregister_and_normal_launch`（提权 CLI 参数解析）
  - `ime::installer_windows::tests::verify_deployed_dll_hashes_rejects_tampered_file`（目标位 SHA256 复验拦截篡改）
  - `ime::installer_windows::tests::cleanup_historical_old_files_skips_freshly_deferred_entries`（历史 `.old.` 清理不二次重命名本次延迟文件）
  - `ime::installer_windows::tests::remove_or_schedule_deletes_unlocked_file_immediately`（未占用文件立即清理）
- `cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- persistence::tests::`：**23 项全通过**（含 `legacy_state_without_ime_defaults_to_disabled`）。
- `cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- application::data_root::tests::`：**14 项全通过**（验证 `ime` 纳入 `MIGRATABLE_DIRS` 无回归）。

### 3. 前端类型检查与隐私防线
- `npm run typecheck`：**通过（0 错误）**
- `npm run check:private`：**通过（0 违规）**

---

## 二、待用户真机手动验收项（涉及 UAC 弹窗与真实宿主交互）

> 因自动化终端不得弹出交互式 UAC 弹窗或模拟鼠标/跨应用打字操作，以下真机验证项需由用户在 Windows 真机完成确认：

1. **默认关闭零侵入验证**
   - 启动「说吧！」，确认系统语言栏未出现「说吧输入法」，`%ProgramData%\SayItIME` 未创建，且现有语音听写流程无任何变化。
2. **一键提权注册与原版小狼毫共存验证**
   - 在已安装原版小狼毫（如有）的机器上，调用 `enable_ime`（或后续设置页开关）触发 UAC 提权。
   - 验证点：
     - `%ProgramData%\SayItIME` 下部署 `sayit-tsf-x64.dll` 与 `sayit-tsf-x86.dll`，目录权限包含 `ALL APPLICATION PACKAGES` 读取执行；
     - 无需重启即可在 Windows 语言栏看到「说吧输入法」，与原版小狼毫并存互不覆盖。
3. **跨软件回环通信验证（含 AppContainer）**
   - 切到「说吧输入法」，分别在 **记事本**（普通 Win32）与 **Microsoft Edge 地址栏/网页输入框**（AppContainer）输入小写字母 + 空格。
   - 验证点：内联组合串正常显示下划线预览，空格正常提交（联调回环模式），无卡顿或崩溃；在网页密码框输入时直接英文直通且不触发组合串。
4. **主进程退出静默英文直通验证**
   - 保持语言栏停留在「说吧输入法」，退出「说吧！」主进程。
   - 验证点：在记事本/Edge 继续敲击键盘立即英文直通，无卡键、无弹窗、不拉起任何外部进程。
5. **一键注销与 DLL 占用延迟清理验证**
   - 在记事本/Edge 仍打开（可能持有 DLL 句柄）的状态下调用 `disable_ime`。
   - 验证点：注销命令返回成功不报文件占用错误；语言栏中「说吧输入法」消失；若旧 DLL 正被占用，同目录生成 `.old.<timestamp>` 文件并写入 `PendingFileRenameOperations`，重启系统后自动清除。


---

# 第二阶段测试与验收报告

## 一、自动化验证结果（已执行并全部通过）

1. **`overlay-core` 单元测试**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml -p sayit-overlay-core`
   - 结果：**168 项全部通过（0 失败，0 告警）**，新增覆盖 `ime_candidate` 多屏混合 DPI（含负坐标副屏）防溢出定位、高 DPI 命中测试与点击/翻页动作、亮/暗主题含屏幕热词/AI 微标与 Tab 灰字续写绘制，以及复审补充回归 `update_clears_pressed_and_out_of_bounds_hover_and_derives_dark_accent`（`Update` 清理 `pressed`/越界 `hover`、暗色高亮文字由 `look.theme.accent` 派生、`8px = 4px + 4px` 同心圆角）。
2. **`ime::` 模块单元测试 + 真实 `librime 1.18.0` / `rime-ice 2026.06.30` 端到端测试**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- ime::`（共运行 107 项含 `runtime::`，其中 `ime::` 全部 **33 项**全通过，0 失败）
   - 覆盖清单：
     - `ime::tests::replace_engine_releases_old_before_opening_new` & `replace_engine_failure_leaves_slot_empty_after_releasing_old`（复审回归：验证 `librime` 进程单例先释放旧实例再打开新实例，失败时不残留旧实例）
     - `ime::dictionary::tests::manifest_contains_ready_librime_and_dictionary_with_real_hashes`
     - `ime::dictionary::tests::schema_resolution_supports_full_and_shuangpin_schemes`
     - `ime::dictionary::tests::sync_user_patches_generates_default_and_toggles_fuzzy_cleanly`
     - `ime::dictionary::tests::extract_dictionary_zip_unpacks_files_and_writes_version_stamp`
     - `ime::dictionary::tests::extract_rime_dll_from_real_7z_when_env_provided`（验证纯 Rust `sevenz-rust` 从官方固实 `.7z` 完整提取 `dist/lib/rime.dll`，耗时 0.31s）
     - `ime::rime_ffi::tests::rime_structs_initialize_data_size_correctly` & `load_missing_dll_fails_gracefully`
     - `ime::rime::tests::session_hotword_store_matches_exact_and_prefix_sorted_by_priority`
     - `ime::rime::tests::merge_hotwords_preserves_exact_rime_indices_after_deduplication`（复审回归：验证第 0 页热词重名去重后精确条目映射、选中第 3 项普通候选及高亮保持与空格上屏）
     - `ime::rime::tests::key_mask_maps_legacy_and_is_key_up_to_rime_release_bit`
     - `ime::rime::tests::real_librime_end_to_end_when_env_provided`（真实 `rime.dll 1.18.0` + `rime-ice 2026.06.30` 端到端验证）
     - `ime::session::tests::voice_push_bound_to_session_never_affects_newly_focused_session`（复审回归：验证语音推送/取消严格绑定目标 `session_id`，不误清后续新聚焦会话）
     - 既有 19 项第一阶段 `protocol` / `session` / `ipc_windows` / `installer_windows` 单测全部通过。
3. **`dictation::` 模块单元测试**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- dictation::`
   - 结果：**67 项全部通过（0 失败）**，其中 `application::dictation::ime_bridge::tests` 5 项测试覆盖轨道 A 40ms 节流推送 + 原生 Commit、`cancel_clears_only_bound_session_even_after_focus_switches_to_new_session`（复审回归：切焦后仅清理原绑定会话）、断连自动降级轨道 B、Commit 异常自动降级、输入法关闭时零桥接活动。
4. **原生候选条控制器、离屏渲染快照与数据根测试**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- native_candidate`、`native_snapshot_ime_candidate`、`application::data_root::tests`
   - 结果：**18 项全部通过（0 失败）**：
     - `desktop::native_candidate::tests`（3 项）：`view_model_maps_badges_and_pagination_flags`、复审回归 `stale_epoch_end_does_not_clear_newer_voice_suppression`（过期 `epoch` 绝不破坏新听写互斥）、复审回归 `candidate_dispatch_runs_off_caller_thread`（鼠标动作异步派发不阻塞共享 Win32 UI 线程）；
     - `desktop::native_win::snapshot::candidate::native_snapshot_ime_candidate`（1 项，含 Smoke 模式 6 个用例）；
     - `application::data_root::tests`（14 项全部通过）。
5. **隐私防线检查**：
   - 命令：`npm run check:private`
   - 结果：**通过（0 违规）**。

## 二、待用户真机手动 UI/交互验收清单（第二阶段）

1. **多屏混合 DPI 与边缘防溢出定位**
   - 在 100% / 125% / 150% 混合缩放双屏间拖动记事本或 VS Code，在屏幕最底边与最右边连续输入拼音。
   - 验证点：候选条贴近光标下方出现，底边空间不足时自动翻转到光标上方，右边越界时贴边夹紧，无裁切、不错位、不闪烁。
2. **鼠标点击选词与翻页不抢焦点**
   - 在微信、Chrome、VS Code 中输入拼音弹出候选条，用鼠标左键点击第 2 候选词及翻页箭头，再用鼠标滚轮翻页。
   - 验证点：候选词直接上屏且目标输入框光标始终保持激活状态，标题栏不失焦。
3. **语音听写原生流式上屏与双轨自动降级**
   - 准备：先在剪贴板复制一段固定文字（如 `CLIPBOARD_GUARD`）。
   - 场景 A：切换为「说吧输入法」，在记事本/VS Code 发起语音听写并说话、松手润色。验证点：说话期间输入框实时显示下划线预览，候选条自动隐藏不与语音胶囊打架；松手润色后原地提交最终文本，按 `Ctrl+V` 确认剪贴板仍是 `CLIPBOARD_GUARD`。
   - 场景 B：说话中途按 `Esc` 取消听写。验证点：输入框内下划线预览瞬间清空无残留。
   - 场景 C：切回系统微软拼音或搜狗输入法发起听写。验证点：自动回退既有粘贴交付，行为与改动前完全一致。
4. **数据目录迁移无锁验证**
   - 启用说吧输入法并打字选词产生 `rime_ice.userdb` 后，在设置中更改数据目录位置。
   - 验证点：迁移过程顺畅无文件占用报错，旧 `<data_root>/ime/` 清理干净。


---

# 第三阶段测试与验收报告

## 一、自动化验证结果（已执行并全部通过）

1. **`ime::` 模块单元测试（含 3.1 / 3.2 / 3.3 与复审回归共 21 项新增单测）**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- ime::`
   - 结果：**131 passed, 0 failed**（2 ignored，无新增编译告警）
   - 本阶段新增与复审回归覆盖清单：
     - `ime::hotword_extractor::tests`（5 项）：中文实体与英文标识符抽取、敏感信息脱敏、全局热词与 `active` 学习规则融合、`8105.dict.yaml` 增量加载、复审回归 `builtin_tables_have_no_duplicate_keys_and_map_wei_correctly`（无重复拼音/停用词键且 `尾 -> wei`）；
     - `ime::screen_context::tests`（5 项）：最近 2 窗口衰减队列与 180s 超期自动清理、黑名单与内置密码管理器拦截、`clear_all` 立即清空、脱敏截断、复审回归 `effective_blocked_apps_always_includes_builtin_sensitive_apps_and_blocks_stale_gen`（合并内置黑名单与过期 `gen` 拦截）；
     - `ime::ai_rerank::tests`（4 项）：显著 logprob 阈值（`>= 0.65`）与原始索引 `orig_indices`、密码框/短拼音/首项屏幕热词门控、`screen_prefix` 对齐构造、复审回归 `bump_generation_aborts_inflight_rerank_task_immediately`（`bump_generation` 立即 `abort()` 在途异步任务）；
     - `ime::ai_completion::tests`（2 项）：密码框/组合态/短前文/句末标点/代码编辑器门控、思考标签与重叠前缀清洗过滤；
     - `ime::ai_correction::tests`（3 项）：严格限定组合态触发与密码框/英文模式拦截、首位纠错候选注入与其余原索引保留、输出清洗；
     - `ime::session::tests`（5 项新增）：无续写 100% 放行 `Tab` + 有续写 `Tab` 原生 Commit + `Esc`/字母键静默取消、AI 重排覆盖层选词一致、复审回归 `rerank_selection_delegates_to_engine_preserving_remaining_preedit`（长句重排选前缀词保留剩余拼音并委托 `select_candidate(orig_idx)`）、复审回归 `shift_tab_never_commits_completion_and_non_composing_ctrl_enter_passes_through`（放行 `Shift+Tab` 与非组合态 `Ctrl+Enter`）、`Ctrl+Enter` 触发 `CorrectionPending` -> `CorrectionReady` 回填及空格上屏。
2. **`local_llm` 优先级仲裁与非冷加载单测**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- local_llm`
   - 结果：**8 passed, 0 failed**（1 ignored，真实权重手工用例）
   - 新增与复审回归验证：`priority_arbiter_preempts_ime_for_dictation_and_orders_ime_tasks`（含锁内复查 `active_dictation` 竞态验证）、`ime_helpers_never_cold_load_when_model_not_resident`。
3. **`sayit-llm-engine` 单元测试与 Release Sidecar 构建**：
   - 命令：`cargo test --manifest-path src-tauri/Cargo.toml -p sayit-llm-engine`
   - 结果：**8 passed, 0 failed**（新增 `log_softmax_target`、`trim_at_stop_sequence`、`split_prefix_for_scoring` 及复审回归 `plan_score_prefix_reuses_screen_checkpoint_without_overwriting`）；
   - 命令：`npm run llm-engine:build`
   - 结果：**构建成功（1.98s，0 错误 0 告警）**，已产出并同步 release sidecar。
4. **`active_app_context`、`native_candidate` 与 `overlay-core` 回归测试**：
   - `cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- active_app_context`：**63 passed, 0 failed**；
   - `cargo test --manifest-path src-tauri/Cargo.toml --bin say-it -- native_candidate`：**3 passed, 0 failed**（含纯 `CompletionPreview` 非空视图验证）；
   - `cargo test --manifest-path src-tauri/Cargo.toml -p sayit-overlay-core`：**168 passed, 0 failed**。
5. **隐私防线检查**：
   - 命令：`npm run check:private`
   - 结果：**通过（0 违规）**。

## 二、待用户真机与真实 GGUF 模型验收清单（第三阶段）

> 自动化测试不加载外部 GGUF 权重文件且不模拟跨窗口键鼠交互，以下体验与精度项留待真机实测（建议随第四阶段 `4.2` 总回归一并验收）：

1. **屏幕热词零延迟首显与密码框清缓存**
   - 打开含生僻中文专词/人名或驼峰英文标识符（如 `PostgreSQL`、`useEffect`）的文档或聊天窗，切换焦点后直接敲拼音或小写字母，确认候选前两位出现带绿色「屏」微标的对应词条；
   - 切入浏览器密码框或黑名单应用（如密码管理器），确认不弹出屏幕热词且不触发任何截图/OCR；
   - 连续切换 3 个以上窗口，确认旧窗口一次性词条自动衰减清除且未污染持久化个人词库。
2. **GPU 驻留模型下的候选重排延迟与语音抢占**
   - 启用本地 `SayIt-Polish` 1.7B / 4B 常驻（GPU），开启输入法 AI 候选重排，连续输入含同音歧义的长拼音停顿 ~120ms，确认候选条在无明显卡顿下平滑刷新带蓝色「AI」微标的首选词且按空格/1 准确上屏该词；
   - 在输入法触发 AI 任务期间按下语音听写快捷键，确认语音润色立即抢占、延迟无回归；关闭本地常驻模型后打字确认不会在后台冷加载大模型。
3. **停顿 `Tab` 灰字续写与 `Ctrl+Enter` 错拼音整句纠错**
   - 在微信/记事本等非代码编辑器中打完半句话（≥ 3 字）停顿约 300ms，确认光标旁弹出灰字 + `Tab` 键帽预览，按 `Tab` 原生上屏；无续写预览时按 `Tab` 确认 100% 保持原缩进/切焦行为；
   - 故意输入含漏字母/错序的长拼音并按 `Ctrl+Enter`，确认立即显示「AI 纠错中…」且不卡键，就绪后 1 号位显示纠错整句并支持空格一键上屏。
   - 在实机加载本地 GGUF 权重后，补做 30～50 条脱敏同音歧义/错拼音/续写离线准确率与延迟基线记录。



---

# 第四阶段测试与验收报告

## 一、自动化验证结果（全量通过）

1. **全量项目校验（含第四阶段审查回归修复）**：
   - `npm run typecheck`：TypeScript 严格类型检查 **0 错误**；
   - `npm run test:ui`：全部前端单测全通过（含 `ui/src/views/ime/ImeSettingsPanel.test.tsx` 6 项与 `ui/src/components/OnboardingWizard.test.tsx` 11 项，覆盖默认关闭态无空行高、下载进度/UAC 提示与启停双方向 UAC 取消准确文案且不被 `ready` 事件冲掉、异步乱序 `refresh()` 代际丢弃与静默初始化不写错误、与 Rust `ImeSettings::default()` 完全一致的默认 AI 开关、全拼/小鹤双拼与模糊音/AI 开关保存、注销关闭、非 Windows 优雅提示、引导直接完成零触发输入法及 UAC 取消绝不阻塞引导）；
   - `npm run test:scripts`：全部 56 项脚本单测通过（含 `scripts/fetch-ime-assets.test.mjs` 4 项，覆盖真实清单与许可核验、非法 SHA256/短 Commit/`.`/`..`/路径穿越 `filename` 与 `version`/子树越界/缺 x86 架构拦截、缺失精确 Commit 溯源及统一 `sourceRepo || upstreamRepo` 校验、缓存复用、流式字节超限即时中止及超时中止自动清理 `.part`）；
   - `npm run ui:build`：Vite 生产构建成功；
   - `npm run test:rust`：全部 Rust workspace 与主应用单元测试通过。
2. **输入法清单与发版合规校验**：
   - `npm run verify:ime`（`node scripts/fetch-ime-assets.mjs --verify-manifest`）：通过（校验 4 个资产与 `LICENSE` / `GPL-3.0.txt` / `LIBRIME_BSD-3-Clause.txt` / `WEASEL_AND_IME_NOTICES.txt` 精确 Commit 溯源）；
   - `npm run verify:release`（`node scripts/verify-release-version.mjs`）：版本、更新日志与 IME 清单/许可完整性联合校验通过；
   - `npm run check:private`：隐私与私人内容防线检查通过（0 违规）。

---

## 二、Windows 真机全场景兼容性总验收清单（待用户真机手动实测）

> 以下条目涉及真实 UAC 弹窗、鼠标点选、跨软件打字手感、多屏混合 DPI、真实本地 GGUF 模型推理与安装升级卸载生命周期，按规范留由用户在 Windows 真机逐项确认：

### 1. 默认关闭与引导零侵入
- [ ] 全新安装或首次启动「说吧！」进入 6 步新手引导，直通最后一步直接点击「开始使用」。
  - **验证点**：全程不弹 UAC、系统语言栏无「说吧输入法」、`%ProgramData%\SayItIME` 未创建、现有纯语音听写行为 100% 不变。
- [ ] 重新运行新手引导，在最后一步点击输入法卡片的「立即启用」，在 UAC 弹窗中点击「否（取消）」。
  - **验证点**：卡片给出温和的取消授权提示与「稍后再说 / 重试启用」，底部「开始使用」按钮始终可点不阻塞。
- [ ] 分别在专业模式（「输入 → 输入法」）与简单模式（「设置 → 通用与外观」）切换亮/暗主题并缩放窗口，检查未启用时二级配置保持折叠清爽、启用后平滑展开无溢出。

### 2. 主流宿主应用打字与候选条兼容
- [ ] 启用「说吧输入法」并切到该输入法，在以下宿主依次输入全拼与小鹤/自然码/微软双拼并切换模糊音、每页候选数：
  - 微信 PC 版（含 32/64 位聊天输入框）
  - Chrome / Microsoft Edge（地址栏、网页富文本编辑器、AppContainer 沙盒页面）
  - Windows 原生 UWP 应用（系统设置搜索框、开始菜单搜索、新版记事本、Windows Terminal）
  - VS Code / Electron 应用（编辑器与终端）
  - Microsoft Word / WPS 文字
  - 管理员权限运行的 PowerShell / CMD
- **验证点**：基础击键跟手无卡顿，组合串内联下划线正确，候选条跟随光标准确；鼠标点击候选词或翻页箭头/滚轮翻页时目标窗口不失焦。

### 3. 多屏混合 DPI 与屏幕边缘防溢出
- [ ] 在双屏混合缩放环境（如主屏 150% + 副屏 100%，含副屏在主屏左侧负坐标布局）间拖动记事本或 VS Code，分别在屏幕最底边与最右边连续输入拼音。
- **验证点**：候选条尺寸与字号按当前屏 DPI 清晰渲染，底边空间不足自动翻转到光标上方，右边越界贴边夹紧，无裁切、不飘移、不闪烁。

### 4. 共存、强杀退化与已知限制
- [ ] **原版小狼毫 / 微软拼音 / 微信输入法共存**：同时安装原版小狼毫（如有）并在语言栏来回切换。
  - **验证点**：语言栏独立显示「说吧输入法」，与原版小狼毫互不覆盖、互不干扰。
- [ ] **主进程退出 / 强杀英文直通**：保持语言栏停在「说吧输入法」，正常退出或通过任务管理器强杀 `SayIt.exe`。
  - **验证点**：在记事本 / Edge / VS Code 继续按键立刻静默直通英文，零卡键、零弹窗、不拉起任何外部进程。
- [ ] **已知限制确认**：强内核反作弊游戏可能拦截未签名第三方输入法模块，游玩时切换系统默认输入法即可正常游戏。

### 5. 语音原生流式上屏与剪贴板保护
- [ ] 先复制固定文本（如 `CLIPBOARD_GUARD`）到剪贴板，切到「说吧输入法」在记事本/VS Code 发起语音听写：
  - **验证点 A（正常提交）**：说话期间目标输入框实时展示流式下划线预览，原生候选条自动隐藏不与语音胶囊重叠；松手润色后原文位置直接 Commit 最终文本，按 `Ctrl+V` 验证剪贴板仍为 `CLIPBOARD_GUARD`。
  - **验证点 B（中途取消）**：说话中途按 `Esc` 取消听写，输入框内下划线预览立即清空无残留。
  - **验证点 C（双轨自动降级）**：切回微软拼音发起语音听写，自动回退原有粘贴上屏且工作正常。

### 6. 屏幕动态热词、隐私边界与真实 GGUF 精度/延迟
- [ ] 打开包含生僻中文专词、人名或驼峰/下划线代码标识符（如 `PostgreSQL`、`useEffect`）的窗口，切换焦点后直接敲拼音或小写字母。
  - **验证点**：候选前列出现带绿色「屏」微标的词条；连续切换 3 个以上窗口后旧窗口临时热词自动衰减且不污染持久个人词库。
- [ ] 切入浏览器密码框、Windows 凭据框或隐私黑名单应用（如密码管理器）。
  - **验证点**：不采集屏幕热词、不触发 OCR、不触发 AI 重排/续写/纠错、不记录词频。
- [ ] 启用本地 `SayIt-Polish` GPU 常驻模型后，验证：
  - 同音歧义长句停顿 ~120ms 候选平滑刷新蓝色「AI」微标且按空格/数字准确上屏；
  - 非代码编辑器句末停顿 ~300ms 弹出灰字 + `Tab` 续写预览，按 `Tab` 原生上屏，`Shift+Tab` 与无续写时的 `Tab` 100% 保持原软件行为；
  - 组合态按 `Ctrl+Enter` 立即显示「AI 纠错中…」不卡键，就绪后 1 号位上屏整句，非组合态 `Ctrl+Enter` 100% 放行给微信/飞书发送消息；
  - 输入法触发 AI 期间发起语音听写，语音润色立即抢占无延迟回归；关闭本地常驻模型后打字不偷占显存、不冷加载模型；
  - 实机记录 30～50 条脱敏同音歧义/错拼音/续写样本的准确率与延迟基线。

### 7. 安装、升级、数据迁移与卸载全生命周期
- [ ] **全新安装**（NSIS `currentUser`）：免提权安装完成，默认未注册输入法。
- [ ] **一键开启 → 数据目录迁移**：在启用并打字产生用户词库后切换数据目录，验证无 LevelDB 占用报错且词库完整迁移。
- [ ] **覆盖升级安装**：在已启用状态下运行新版安装包覆盖升级，验证 `$UpdateMode = 1` 不误触发卸载注销。
- [ ] **一键关闭与完整卸载**：在记事本/Edge 仍打开状态下关闭开关或卸载软件，验证语言栏清理干净；若 DLL 被宿主占用，同目录生成 `.old.<timestamp>` 并写入 `PendingFileRenameOperations`，重启系统后自动清除。
