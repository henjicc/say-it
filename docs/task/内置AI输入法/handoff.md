# 阶段交接说明（第三阶段 -> 第四阶段）

## 第三阶段已完成交付

第三阶段（`3.1` 屏幕上下文热词提取与零延迟动态注入、`3.2` `sayit-llm` 低延迟候选打分重排与前缀缓存复用、`3.3` 屏幕感知续写与触发式错拼音整句纠错）代码实现、sidecar 编译与自动化验证已全部完成。

- **3.1 屏幕上下文热词提取与动态注入**：
  - 新增 `src-tauri/src/ime/hotword_extractor.rs` 与 `src-tauri/src/ime/screen_context.rs`，并从 `active_app_context/mod.rs` 导出轻量 `capture_for_ime_context`（固定本地 OCR，绝不调用收费云端 OCR）。
  - 仅在 `ImeSettings.enabled` 且存在活跃非受保护会话时事件驱动运行：窗口切换 UIA 优先，UIA 文字不足时防抖 800ms + 5s 节流本地 OCR 补全；命中密码框、只读框、用户黑名单或内置密码管理器名单时立即清空屏幕摘要与会话热词。
  - 支持从 `rime-ice` 共享目录加载 `8105.dict.yaml` 补全单字拼音映射，融合 `customization.rs` 全局热词与 `learning.rs` 已确认 `active` 规则，经 2 窗口 180s 衰减队列零延迟注入 `RimeEngine`。
- **3.2 `sayit-llm` 候选打分重排与前缀快照复用**：
  - 扩展 `src-tauri/llm-engine/src/{main.rs,engine.rs}` 新增 `warm_prefix`、`score` 命令及 `run` 的 `stop`/`prefixKey` 参数，使用独立 `ime_prefix_checkpoint` 槽位与 RAII `SamplerSuspendGuard` 计算平均 token logprob，`npm run llm-engine:build` 编译通过。
  - 扩展 `src-tauri/src/providers/local_llm.rs` 实现 `PriorityArbiter`（语音正式整理 > 边说边整理 > 主动纠错 > 续写 > 自动重排 > 前缀预热）及非冷加载门控（自动重排/预热/续写仅在 GPU/Apple Silicon 就绪驻留时运行）。
  - 新增 `src-tauri/src/ime/ai_rerank.rs`（防抖、80ms 硬超时、击键版本取消、0.65 logprob 差值阈值防跳动、首项屏幕热词礼让），经 `SessionManager` 覆盖层保证选词与候选条展示完全一致。
- **3.3 屏幕感知续写与触发式错拼音整句纠错**：
  - 新增 `src-tauri/src/ime/ai_completion.rs`（组合拼音为空 + 刚上屏前文 ≥ 3 字 + 停顿 300ms + 非代码编辑器 + GPU 就绪时生成 ≤ 20 token 灰字续写；按 `Tab` 原生 Commit，无续写可见时 100% 放行 `Tab`，任意他键或 `Esc` 静默取消）。
  - 新增 `src-tauri/src/ime/ai_correction.rs`（`Ctrl+Enter` 触发错拼音/同音专词整句纠错，立即展示 `CorrectionPending` 不阻塞按键 IPC，就绪后注入首位候选并展示 `CorrectionReady`）。
  - 同步微调 `overlay-core/src/ime_candidate.rs` 与 `desktop/native_candidate.rs`，支持纯 `AiHintState` 态（无 `preedit` 时）独立渲染灰字续写与纠错提示条。

## 供第四阶段直接对接的配置与契约

1. **输入法开关与细分项（已全部持久化并接入后端实时生效）**：
   - `ImeSettings` 现有全部字段（`enabled`、`schemaId`、`shuangpinScheme`、`fuzzyPinyin`、`shiftToggleEn`、`pageSize`、`screenHotwordsEnabled`、`aiRerankEnabled`、`aiCompletionEnabled`、`aiCorrectionEnabled`）均已在 `ime/mod.rs`、`session.rs`、`screen_context.rs`、`ai_rerank.rs`、`ai_completion.rs`、`ai_correction.rs` 中实际生效；
   - 第四阶段 `4.1` 只需在前端设置页与引导页绑定已有 `get_ime_status` / `enable_ime` / `disable_ime` / `update_ime_settings` 命令与 `ime-status-changed` 事件即可，无需改动后端契约。
2. **本地模型驻留提示**：
   - 前端设置页在展示「AI 候选重排 / Tab 句末续写 / Ctrl+Enter 错拼纠错」开关时，建议提示用户：自动重排与续写仅在本地润色模型已启用 GPU 常驻（或驻留期内）时自动生效，不会在后台偷占显存。

## 下一阶段注意事项

1. **主控审查与提交**：本阶段改动涉及 `src-tauri/src/providers/local_llm.rs` 与 `src-tauri/llm-engine/`，请主控复核 diff 后统一提交推送；注意 `npm run llm-engine:build` 已更新 `src-tauri/binaries/sayit-llm-*.exe`（已 gitignore，不入库）。
2. **真机与真实 GGUF 权重实测**：因自动化测试不加载外部 GGUF 权重文件且不模拟跨窗口键鼠操作，30/50 条真实 GGUF 重排/续写/纠错延迟与精度实测、以及多应用真机打字手感验收已沉淀至 [test-report.md](test-report.md)，建议与第四阶段 `4.2` 真机总回归一并完成。
