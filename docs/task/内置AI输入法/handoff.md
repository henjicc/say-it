# 阶段交接说明（第一阶段 -> 第二阶段）

## 第一阶段已完成交付

第一阶段（`1.1` 协议迁移与合规、`1.2` 独立 `henjicc/sayit-weasel` 仓库与极薄 TSF 壳、`1.3` 主进程 IME IPC 服务端与一键注册注销管理）代码实现与自动化测试已全部完成。

- **独立 TSF 壳仓库**：`https://github.com/henjicc/sayit-weasel`（分支 `sayit`，Release `v0.1.1`，Commit `b2d8cd9c134af6fd03231bcf11eaa942d651e5bb`，基于上游 `rime/weasel` Commit `78ca35b4d2bacd8066ac4379b8ba5b2182b5ada7`）。
- **线协议规范**：[IPC协议规范.md](IPC协议规范.md)（`sayit-ime-ipc` v1，长度前缀 UTF-8 JSON，全双工单管道 `\\.\pipe\SayItImePipe_<session_id>`）。
- **组件清单**：`ime-packs/windows-ime.json` 已回填 `tsfShell` `v0.1.1` 的 x64 / x86 下载 URL 与 SHA256。
- **主进程 IME 底座**：`src-tauri/src/ime/`、`state.rs`、`persistence.rs`、`commands/ime.rs`、`main.rs`、`nsis-hooks.nsh`、`ui/src/lib/tauri.ts` 均已就位，默认 `ImeSettings.enabled == false`（零线程、零管道、零注册开销）。

## 供第二阶段直接复用的扩展点（严格对齐边界）

1. **任务 2.1（嵌入 `librime` 拼音引擎与词库包托管）**
   - 直接实现 `src-tauri/src/ime/session.rs` 中的 `ImeEngine` trait（`process_key`、`commit_composition`、`clear_composition`、`select_candidate`、`highlight_candidate`、`change_page`），并通过 `SessionManager::set_engine(...)` 替换当前默认的 `LoopbackEngine`。
   - 词库与 `librime` 产物元数据直接回填至 `ime-packs/windows-ime.json` 的 `components.librime` 与 `components.dictionary`（结构已预留）。
   - `ImeSettings` 已包含 `schema_id`、`shuangpin_scheme`、`fuzzy_pinyin`、`shift_toggle_en`、`page_size`，无需再改持久化 Schema。
2. **任务 2.2（基于 `overlay-core` 的原生输入法候选条）**
   - `SessionManager` 已维护每个焦点会话的最新精确 32 位光标矩形 `caret_rect: Option<InputRect>`、`focused_session_snapshot()` 与完整候选数组 `CandidatePayload`。
   - 建议在 `SessionManager::handle_request` 处理 `key_event` / `update_input_pos` / `focus_out` / `clear_composition` 后发出轻量回调或状态订阅事件，驱动 `overlay-core` + `desktop/native_win` 渲染，严禁阻塞按键 IPC 返回路径。
3. **任务 2.3（语音听写原生流式上屏与双轨自动降级）**
   - `RuntimeState.ime_runtime.commit_bridge()` 已暴露 `Arc<dyn ImeCommitBridge>`：
     - `has_active_ime_session_for_foreground(foreground_hwnd)`：判断前景窗口是否处于已连接、非密码框、非只读的说吧输入法会话；
     - `push_voice_composition(text, cursor)`：流式更新原生下划线预览；
     - `commit_voice_text(text)`：原生提交最终润色文本（不覆写剪贴板）；
     - `cancel_voice_composition()`：取消预览。
   - 若返回 `false` 或推送失败，直接无缝回退至现有剪贴板注入路径。

## 进入第二阶段前需主控/用户确认的事项

1. **主仓库高风险审查与提交**：本阶段改动涉及 `persistence.rs`、`state.rs`（`ImeSettings`）、`installer_windows.rs`（提权/ACL/延迟删除）、`ipc_windows.rs`（Pipe SDDL）与 `nsis-hooks.nsh`，请主控按 `AGENTS.md` 规范执行独立高风险审查后再统一提交与推送。
2. **真机交互与 UAC 验收项**：受自动化终端环境不能交互点选 UAC 弹窗限制，一键提权注册/注销、与原版小狼毫共存、记事本/Edge（AppContainer）回环打字与主进程退出英文直通等真机验证项已列于 [test-report.md](test-report.md)，建议用户在真机按步骤确认。
