# 执行进度记录

## 当前阶段

- **阶段**：第二阶段：Rime 核心引擎、原生候选条与语音一体上屏
- **阶段状态**：代码与自动化验证已完成（待主控验收、高风险审查提交及用户真机交互验收）
- **已完成任务**：`1.1`、`1.2`、`1.3`、`2.1`、`2.2`、`2.3`（6 / 11）

## 任务进度明细

| 编号 | 任务名称 | 状态 | 核心产物 / 备注 |
|---|---|---|---|
| 1.1 | 开源协议切换与依赖合规整理 | 已完成 | 主仓库切至 `GPL-3.0-only`，补齐第三方许可与 `ime-packs/windows-ime.json` 骨架 |
| 1.2 | 建立独立 `sayit-weasel` 仓库与极薄 TSF 接入壳 | 已完成 | Fork `rime/weasel@78ca35b` 至 `henjicc/sayit-weasel`（`sayit` 分支 `b2d8cd9`），CI 绿灯发布 `v0.1.1` x64/x86 DLL + SHA256，落盘 `IPC协议规范.md` 并回填 `ime-packs/windows-ime.json` |
| 1.3 | 主进程 IME IPC 服务端与一键注册注销管理 | 已完成 | 完成 `src-tauri/src/ime/`、`ImeSettings` 持久化兼容、Tauri 命令契约、`--ime-register` / `--ime-unregister` 提权子命令与 `nsis-hooks.nsh` 卸载清理 |
| 2.1 | 嵌入 `librime` 拼音引擎与词库包托管 | 已完成 | 回填官方 `librime 1.18.0` 与 `rime-ice 2026.06.30` 真实 URL/SHA256；实现 `rime_ffi.rs`、`rime.rs`、`dictionary.rs`、`data_root.rs` 句柄释放及内存热词合并接口；真实 `rime.dll` 端到端与 P95 < 5ms 验证通过 |
| 2.2 | 基于 `overlay-core` 的原生输入法候选条 | 已完成 | 实现 `overlay-core/src/ime_candidate.rs`、`desktop/native_candidate.rs`、`host.rs` `MA_NOACTIVATE`、语音指示器互斥协调与 `native_win/snapshot/candidate.rs` 离屏渲染快照测试 |
| 2.3 | 语音听写原生流式上屏与双轨自动降级 | 已完成 | 新增 `application/dictation/ime_bridge.rs`，接入 `dictation.rs` 与 `delivery.rs` 实现轨道 A 流式下划线预览/原生 Commit/取消清空与断连自动降级轨道 B |
| 3.1～4.2 | 第三至第四阶段任务 | 待开始 | 等待第二阶段审查提交后进入第三阶段 |

## 2026-12-07 执行摘要

### 第二阶段
1. 核实并回填 `ime-packs/windows-ime.json`：`rime/librime` 官方 `1.18.0`（Commit `1c0a468e7fff2b2763400abe1e892ed66d08b00e`，`rime-1.18.0-Windows-clang-x64.7z`，仅 1.54 MB，静态链接仅依赖 3 个系统 DLL，内置 Lua/Octagram/Predict 插件）及 `iDvel/rime-ice` 固定版本 `2026.06.30`（Commit `6810e8916d160498620a16fef2135956fecbd485`，`full.zip`）的真实 SHA256 与字节大小。
2. 新增 `src-tauri/src/ime/rime_ffi.rs`（动态加载 `rime.dll`，未启用零加载）、`dictionary.rs`（SHA256 校验下载、`sevenz-rust` 固实 7z 提取 `rime.dll`、`zip` 安全解压、`ImeSettings -> default.custom.yaml` 与模糊音补丁生成）、`rime.rs`（`RimeEngine` 全拼 + 小鹤/自然码/微软双拼 + 模糊音 + Shift 中英切换 + userdb 持久化 + 内存级屏幕热词合并接口与 `CandidateSource` 标记），并在 `data_root.rs` 迁移/重置前接入 `ime::release_engine()`。
3. 在 `overlay-core` 新增 `ime_candidate.rs`（遵循 `DESIGN.md` 亮/暗双主题、`8px/4px` 同心圆角、纯灰阶暗色 `#1F1F1F`、屏幕热词/AI 重排来源微标、灰字 Tab 续写槽位与多屏混合 DPI 防溢出定位），并在 `desktop/native_candidate.rs` 复用共享高优先级 UI 线程与 D2D 渲染（`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` + `WM_MOUSEACTIVATE -> MA_NOACTIVATE`），与语音指示器互斥协调，补齐离屏快照测试。
4. 新增 `src-tauri/src/application/dictation/ime_bridge.rs`，在 `dictation.rs` 与 `delivery.rs` 打通轨道 A（40 ms 节流流式组合串推送、松手润色原地 Commit 不动剪贴板、取消/报错/早退自动清理预览、中途失焦/断连无缝回退轨道 B），输入法关闭时零行为变化。

### 第一阶段
1. 建立独立 Fork `henjicc/sayit-weasel`（`sayit` 分支）并发布 `v0.1.1` 双架构 TSF DLL + SHA256，落盘 `IPC协议规范.md`。
2. 在主仓库完成 `src-tauri/src/ime/` Named Pipe 服务端与一键提权注册注销管理器、默认关闭的 `ImeSettings` 持久化兼容、Tauri 命令契约与 `nsis-hooks.nsh` 卸载清理。
