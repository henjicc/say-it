# 阶段交接说明（第二阶段 -> 第三阶段）

## 第二阶段已完成交付

第二阶段（`2.1` 嵌入 `librime` 拼音引擎与雾凇词库托管、`2.2` 基于 `overlay-core` 的原生输入法候选条、`2.3` 语音听写原生流式上屏与双轨自动降级）代码实现与自动化验证已全部完成。

- **组件清单（真实哈希）**：`ime-packs/windows-ime.json` 已全部就绪：
  - `tsfShell`：`henjicc/sayit-weasel@v0.1.1`（x64 / x86）
  - `librime`：`rime/librime@1.18.0`（`rime-1.18.0-Windows-clang-x64.7z`，Commit `1c0a468e7fff2b2763400abe1e892ed66d08b00e`）
  - `dictionary`：`iDvel/rime-ice@2026.06.30`（`full.zip`，Commit `6810e8916d160498620a16fef2135956fecbd485`）
- **Rime 核心引擎与词库托管**：`src-tauri/src/ime/{rime_ffi.rs,rime.rs,dictionary.rs}` 已接入 `ImeRuntime` 与 `SessionManager`，支持全拼/小鹤/自然码/微软双拼、模糊音自动补丁、Shift 中英切换、用户词频持久化与 `data_root.rs` 迁移/重置前优雅释放句柄；默认 `enabled == false` 时零加载 `rime.dll`。
- **原生候选条**：`src-tauri/crates/overlay-core/src/ime_candidate.rs` 与 `src-tauri/src/desktop/native_candidate.rs` 复用共享高优先级 UI 线程与 D2D 渲染，支持亮/暗双主题、多屏混合 DPI 防溢出定位、不抢焦点鼠标点选/翻页、来源微标与灰字 Tab 续写槽位，并与原生语音指示器互斥协调。
- **语音原生流式上屏**：`src-tauri/src/application/dictation/ime_bridge.rs` 接入 `dictation.rs` 与 `delivery.rs`，实现前台激活非密码框说吧输入法时的轨道 A 流式下划线预览 + 原生 Commit（不动剪贴板）以及断连/切窗/关闭输入法时的无缝轨道 B 降级。

## 供第三阶段直接复用的扩展点（严格对齐边界）

1. **任务 3.1（屏幕上下文热词提取与零延迟动态注入）**
   - 直接通过 `state.ime_runtime.active_rime_engine()` 获取 `Arc<RimeEngine>`，调用 `set_session_hotwords(Vec<SessionHotwordEntry>)` / `clear_session_hotwords()` 实时更新内存热词；击键时第 0 页自动零开销合并、带 `CandidateSource::ScreenHotword` 标记并渲染绿色「屏」微标，无需改动 `rime.rs` 或候选条渲染代码。
2. **任务 3.2（`sayit-llm` 低延迟候选打分重排与前缀缓存复用）**
   - `CandidatePayload.source` 已支持 `CandidateSource::AiReranked`，`overlay-core` 原生候选条已内置对应的蓝色「AI」微标样式；重排结果只需更新 `KeyResponseData.candidates` 并触发 `native_candidate::sync_candidate_bar` 即可原地刷新。
3. **任务 3.3（屏幕感知续写与触发式错拼音整句纠错）**
   - `sayit_overlay_core::ime_candidate::AiHintState` 已预留 `CompletionPreview { ghost_text }`（灰字 + `Tab` 键帽）、`CorrectionPending`（“AI 纠错中…”）与 `CorrectionReady { suggestion }` 三种渲染态，直接喂入 `ImeCandidateViewModel.ai_hint` 即可呈现，无需重构 UI。

## 下一阶段注意事项

1. **高风险审查与提交**：本阶段改动涉及 `application/data_root.rs`（迁移/重置前释放引擎）、`Cargo.toml` 新增依赖 `sevenz-rust` 与 `ime/` 远程下载解压逻辑，请主控复核 diff 并统一提交推送。
2. **密码框与资源仲裁红线**：第三阶段接入屏幕上下文热词与 `sayit-llm` 时，务必复用 `SessionManager::focused_session_snapshot()` 的 `is_protected()` 判断，密码框内严禁采集热词或发起推理，且语音润色任务优先抢占 `sayit-llm`。
3. **真机交互验收**：多屏混合 DPI 候选条跟随、点击选词不抢焦点、以及微信/VS Code/Chrome 下语音原生流式上屏不动剪贴板等真机体验项已汇总至 [test-report.md](test-report.md)，建议用户在真机一并确认。
