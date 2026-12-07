# 执行进度记录

## 当前阶段

- **阶段**：第三阶段：屏幕上下文赋能与本地 AI 预测纠错
- **阶段状态**：代码与自动化验证已完成（待主控验收提交后进入第四阶段）
- **已完成任务**：`1.1`、`1.2`、`1.3`、`2.1`、`2.2`、`2.3`、`3.1`、`3.2`、`3.3`（9 / 11）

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
| 3.2 | `sayit-llm` 低延迟候选打分重排与前缀缓存复用 | 已完成 | 扩展 `sayit-llm` 新增 `warm_prefix` 与 `score`（临时解绑 backend sampler 读全词表 logprob、支持即时取消与抢占），`local_llm.rs` 实现语音优先仲裁且严禁冷加载，新增 `ai_rerank.rs` 80ms 超时与阈值防跳动重排 |
| 3.3 | 屏幕感知续写与触发式错拼音整句纠错 | 已完成 | 扩展 `sayit-llm` `run` 支持 `stop` 与 `prefixKey` 复用；新增 `ai_completion.rs`（空组合态停顿 300ms 极短灰字 Tab 续写、无续写 100% 放行 Tab）与 `ai_correction.rs`（`Ctrl+Enter` 触发整句纠错与 `CorrectionPending`/`CorrectionReady` 回填） |
| 4.1～4.2 | 第四阶段任务 | 待开始 | 等待第三阶段审查提交后进入第四阶段 |

## 2026-12-07 执行摘要

### 第三阶段
1. 新增 `src-tauri/src/ime/hotword_extractor.rs`（内置常用字拼音表 + 按需加载 `rime-ice` `8105.dict.yaml` 补全 8105 规范汉字、脱敏专词与驼峰/下划线/数字代码标识符抽取上限 240 条、融合 `customization.rs` 全局热词与 `learning.rs` `active` 规则上限 300 条）与 `src-tauri/src/ime/screen_context.rs`（低功耗焦点事件驱动、UIA 优先 + 800ms 防抖/5s 节流本地 OCR、密码框/黑名单/内置密码管理器立即清缓存、2 窗口 180s 衰减队列与 1000 字符脱敏摘要缓存）。
2. 扩展 `src-tauri/llm-engine/src/{main.rs,engine.rs}` 新增 `warm_prefix`、`score` 命令及 `run` 的 `stop` / `prefixKey` 参数：使用独立 `ime_prefix_checkpoint` 槽位避免干扰听写 `HEAD/BODY` 检查点、通过 RAII `SamplerSuspendGuard` 在打分期临时解绑 GPU backend sampler 获取完整词表 logits 并计算数值稳定平均 token logprob；`npm run llm-engine:build` 编译通过。
3. 扩展 `src-tauri/src/providers/local_llm.rs` 实现 `PriorityArbiter`（`DictationFinal` > `DictationSpeculative` > `ImeCorrection` > `ImeCompletion` > `ImeRerank` > `ImeWarmPrefix`）及 `get_ready_link` 严禁冷加载门控；新增 `ai_rerank.rs`、`ai_completion.rs`、`ai_correction.rs` 并接入 `session.rs`、`ime/mod.rs`、`overlay-core/src/ime_candidate.rs` 与 `native_candidate.rs`，确保 AI 重排/纠错覆盖层选词一致、无续写 100% 放行 `Tab`、任意击键/切窗/密码框即时取消。

### 第二阶段
1. 核实并回填 `ime-packs/windows-ime.json`：`rime/librime` 官方 `1.18.0`（Commit `1c0a468e7fff2b2763400abe1e892ed66d08b00e`，`rime-1.18.0-Windows-clang-x64.7z`，仅 1.54 MB，静态链接仅依赖 3 个系统 DLL，内置 Lua/Octagram/Predict 插件）及 `iDvel/rime-ice` 固定版本 `2026.06.30`（Commit `6810e8916d160498620a16fef2135956fecbd485`，`full.zip`）的真实 SHA256 与字节大小。
2. 新增 `src-tauri/src/ime/rime_ffi.rs`（动态加载 `rime.dll`，未启用零加载）、`dictionary.rs`（SHA256 校验下载、`sevenz-rust` 固实 7z 提取 `rime.dll`、`zip` 安全解压、`ImeSettings -> default.custom.yaml` 与模糊音补丁生成）、`rime.rs`（`RimeEngine` 全拼 + 小鹤/自然码/微软双拼 + 模糊音 + Shift 中英切换 + userdb 持久化 + 内存级屏幕热词合并接口与 `CandidateSource` 标记），并在 `data_root.rs` 迁移/重置前接入 `ime::release_engine()`。
3. 在 `overlay-core` 新增 `ime_candidate.rs`（遵循 `DESIGN.md` 亮/暗双主题、`8px/4px` 同心圆角、纯灰阶暗色 `#1F1F1F`、屏幕热词/AI 重排来源微标、灰字 Tab 续写槽位与多屏混合 DPI 防溢出定位），并在 `desktop/native_candidate.rs` 复用共享高优先级 UI 线程与 D2D 渲染（`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` + `WM_MOUSEACTIVATE -> MA_NOACTIVATE`），与语音指示器互斥协调，补齐离屏快照测试。
4. 新增 `src-tauri/src/application/dictation/ime_bridge.rs`，在 `dictation.rs` 与 `delivery.rs` 打通轨道 A（40 ms 节流流式组合串推送、松手润色原地 Commit 不动剪贴板、取消/报错/早退自动清理预览、中途失焦/断连无缝回退轨道 B），输入法关闭时零行为变化。

### 第一阶段
1. 建立独立 Fork `henjicc/sayit-weasel`（`sayit` 分支）并发布 `v0.1.1` 双架构 TSF DLL + SHA256，落盘 `IPC协议规范.md`。
2. 在主仓库完成 `src-tauri/src/ime/` Named Pipe 服务端与一键提权注册注销管理器、默认关闭的 `ImeSettings` 持久化兼容、Tauri 命令契约与 `nsis-hooks.nsh` 卸载清理。
