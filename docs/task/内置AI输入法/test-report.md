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
