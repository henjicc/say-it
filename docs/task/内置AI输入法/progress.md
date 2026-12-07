# 执行进度记录

## 当前阶段

- **阶段**：第四阶段：设置集成、引导入口与全场景兼容性验收（最终阶段）
- **阶段状态**：全部 4 阶段（11/11 任务）编码、独立代码审查与全量自动化验证已完成并提交推送（仅余用户 Windows 真机手动验收）
- **已完成任务**：`1.1`、`1.2`、`1.3`、`2.1`、`2.2`、`2.3`、`3.1`、`3.2`、`3.3`、`4.1`、`4.2`（11 / 11）

## 任务进度明细

| 编号 | 任务名称 | 状态 | 核心产物 / 备注 |
|---|---|---|---|
| 1.1 | 开源协议切换与依赖合规整理 | 已完成 | 主仓库切至 `GPL-3.0-only`，补齐第三方许可与 `ime-packs/windows-ime.json` 骨架 |
| 1.2 | 建立独立 `sayit-weasel` 仓库与极薄 TSF 接入壳 | 已完成 | Fork `rime/weasel@78ca35b` 至 `henjicc/sayit-weasel`（`sayit` 分支 `b2d8cd9`），CI 绿灯发布 `v0.1.1` x64/x86 DLL + SHA256，落盘 `IPC协议规范.md` 并回填 `ime-packs/windows-ime.json` |
| 1.3 | 主进程 IME IPC 服务端与一键注册注销管理 | 已完成 | 完成 `src-tauri/src/ime/`、`ImeSettings` 持久化兼容、Tauri 命令契约、`--ime-register` / `--ime-unregister` 提权子命令与 `nsis-hooks.nsh` 卸载清理 |
| 2.1 | 嵌入 `librime` 拼音引擎与词库包托管 | 已完成 | 回填官方 `librime 1.18.0` 与 `rime-ice 2026.06.30` 真实 URL/SHA256；实现 `rime_ffi.rs`、`rime.rs`、`dictionary.rs`、`data_root.rs` 句柄释放及内存热词合并接口；真实 `rime.dll` 端到端与 P95 < 5ms 验证通过 |
| 2.2 | 基于 `overlay-core` 的原生输入法候选条 | 已完成 | 实现 `overlay-core/src/ime_candidate.rs`、`desktop/native_candidate.rs`、`host.rs` `MA_NOACTIVATE`、语音指示器互斥协调与 `native_win/snapshot/candidate.rs` 离屏渲染快照测试 |
| 2.3 | 语音听写原生流式上屏与双轨自动降级 | 已完成 | 新增 `application/dictation/ime_bridge.rs`，接入 `dictation.rs` 与 `delivery.rs` 实现轨道 A 流式下划线预览/原生 Commit/取消清空与断连自动降级轨道 B |
| 3.1 | 屏幕上下文热词提取与零延迟动态注入 | 已完成 | 新增 `hotword_extractor.rs` 与 `screen_context.rs`；UIA 优先 + 800ms 防抖/5s 节流本地 OCR、黑名单/密码框强制清空、最近 2 窗衰减队列零延迟注入 `RimeEngine` 并融合全局热词与已确认学习规则 |
| 3.2 | `sayit-llm` 低延迟候选打分重排与前缀缓存复用 | 已完成 | 扩展 `sayit-llm` 新增 `warm_prefix` 与 `score`（懒切换解绑/重建 backend sampler 读全词表 logprob、支持即时取消与抢占），`local_llm.rs` 实现语音优先仲裁且严禁冷加载，新增 `ai_rerank.rs` 80ms 超时与阈值防跳动重排 |
| 3.3 | 屏幕感知续写与触发式错拼音整句纠错 | 已完成 | 扩展 `sayit-llm` `run` 支持 `stop` 与 `prefixKey` 复用；新增 `ai_completion.rs`（空组合态停顿 300ms 极短灰字 Tab 续写、无续写 100% 放行 Tab）与 `ai_correction.rs`（`Ctrl+Enter` 触发整句纠错与 `CorrectionPending`/`CorrectionReady` 回填） |
| 4.1 | 前端输入法设置页、引导可选入口与状态联动 | 已完成 | 新增 `useImeStore.ts`、`ImeSettingsPanel.tsx` 与单测；挂载至专业模式「输入 → 输入法」、简单模式「设置 → 通用与外观」、设置搜索与引导最后一步默认关闭可选卡片 |
| 4.2 | Windows 兼容性回归验收与发版构建接入 | 已完成 | 新增 `scripts/fetch-ime-assets.mjs` 与单测，接入 `test:scripts`、`verify:ime`、`verify:release` 与 CI；补齐 `WEASEL_AND_IME_NOTICES.txt` 精确 Commit 溯源；沉淀 2 篇脱敏工程经验至 `docs/experience/`；汇总完整真机验收清单至 `test-report.md` |

## 2026-12-07 执行摘要

### 第四阶段
1. 新增 `ui/src/store/useImeStore.ts`、`ui/src/views/ime/ImeSettingsPanel.tsx` 与 `ui/src/views/ime/ImeSettingsPanel.test.tsx`，遵循 `DESIGN.md` 纯留白无线 `Group`/`Row`/`Reveal` 规范实现默认关闭、按需展开的输入法设置面板（全拼/双拼、模糊音、Shift 切中英、候选数、屏幕热词、候选语义重排、Tab 灰字续写、Ctrl+Enter 错拼纠错、GPU 驻留与流式上屏说明、重新部署与反作弊游戏限制提示、非 Windows 优雅提示），接入专业模式 `DictationPage.tsx`、简单模式 `SimpleSettings.tsx`、设置搜索 `SettingsSearch.tsx` 与 `App.tsx` 全局事件同步。
2. 在新手引导最后一步（`TriggerStep.tsx`）嵌入仅 Windows 显示、默认关闭的可选输入法体验卡，点击「立即启用」内联显示下载进度与 UAC 说明，取消/失败可友好退回且绝不阻塞「开始使用」；直接完成引导零触发输入法安装。
3. 新增 `scripts/fetch-ime-assets.mjs` 与 `scripts/fetch-ime-assets.test.mjs`，实现 `ime-packs/windows-ime.json` 结构/SHA256/40 位 Commit 溯源与 `LICENSE`/`GPL-3.0.txt`/`LIBRIME_BSD-3-Clause.txt`/`WEASEL_AND_IME_NOTICES.txt` 双向绑定离线校验及 `.local/ime-assets/` 安全缓存拉取；接入 `package.json`、`scripts/verify-release-version.mjs` 与 `.github/workflows/ci.yml`。
4. 沉淀 2 篇脱敏工程经验至 `docs/experience/`，并在 `test-report.md` 汇总完整 Windows 真机兼容性手动验收总清单；全量 `npm run check`、`npm run check:private`、`npm run verify:ime` 与 `npm run verify:release` 全部通过。

### 第三阶段
1. 新增 `src-tauri/src/ime/hotword_extractor.rs` 与 `src-tauri/src/ime/screen_context.rs`（UIA 优先 + 防抖节流本地 OCR、密码框/黑名单强制清缓存、2 窗衰减队列零延迟注入 `RimeEngine`）。
2. 扩展 `src-tauri/llm-engine/src/{main.rs,engine.rs}` 新增 `warm_prefix`、`score` 及 `run` 的 `stop`/`prefixKey`/`ime` 参数，实现 `sampler_attached` 懒切换与只读屏幕前缀检查点。
3. 扩展 `local_llm.rs` 实现语音优先仲裁与非冷加载门控，新增 `ai_rerank.rs`、`ai_completion.rs`、`ai_correction.rs` 并打通原生候选条。

### 第二阶段
1. 嵌入官方 `librime 1.18.0` 动态加载与 `rime-ice 2026.06.30` 词库托管、`data_root.rs` 迁移互斥与句柄释放。
2. 基于 `overlay-core` 与 `desktop/native_candidate.rs` 实现不抢焦原生候选条与离屏快照测试。
3. 新增 `dictation/ime_bridge.rs` 实现语音流式下划线预览与原生 Commit/剪贴板双轨自动降级。

### 第一阶段
1. 主仓库切至 `GPL-3.0`，建立独立 Fork `henjicc/sayit-weasel` 并发布 `v0.1.1` 双架构 TSF DLL + SHA256。
2. 完成 `src-tauri/src/ime/` Named Pipe 服务端、一键提权注册注销管理器与 `nsis-hooks.nsh` 卸载清理。
