# 执行进度记录

## 当前阶段

- **阶段**：第一阶段：协议迁移、独立 TSF 壳与通信骨架
- **阶段状态**：代码与自动化验证已完成（待主控高风险审查、提交推送及用户真机 UAC/跨软件打字验收）
- **已完成任务**：`1.1`、`1.2`、`1.3`（3 / 11）

## 任务进度明细

| 编号 | 任务名称 | 状态 | 核心产物 / 备注 |
|---|---|---|---|
| 1.1 | 开源协议切换与依赖合规整理 | 已完成 | 主仓库切至 `GPL-3.0-only`，补齐第三方许可与 `ime-packs/windows-ime.json` 骨架 |
| 1.2 | 建立独立 `sayit-weasel` 仓库与极薄 TSF 接入壳 | 已完成（待真机共存验证） | Fork `rime/weasel@78ca35b` 至 `henjicc/sayit-weasel`（`sayit` 分支 `b2d8cd9`），CI 绿灯发布 `v0.1.1` x64/x86 DLL + SHA256，落盘 `IPC协议规范.md` 并回填 `ime-packs/windows-ime.json` |
| 1.3 | 主进程 IME IPC 服务端与一键注册注销管理 | 已完成（待高风险审查与真机 UAC 验收） | 完成 `src-tauri/src/ime/`、`ImeSettings` 持久化兼容、Tauri 命令契约、`--ime-register` / `--ime-unregister` 提权子命令与 `nsis-hooks.nsh` 卸载清理；自动化单测、类型检查与隐私检查全通过 |
| 2.1～4.2 | 第二至第四阶段任务 | 待开始 | 等待第一阶段审查提交并进入第二阶段 |

## 2026-12-07 执行摘要

1. 在独立目录完成 `rime/weasel` Fork 为 `henjicc/sayit-weasel`，建立 `sayit` 分支，保留 `WeaselTSF` 核心兼容逻辑并完成 5 项最小改动（独立 CLSID/Profile/语言栏/显示名/Pipe、纯 Win32+C++17 零 Boost/零 WeaselUI 双架构构建、80ms 超时与 1500ms 断连冷却直通、密码框检测、STA `HWND_MESSAGE` 语音流式推送上屏）。
2. 本地 MSVC 与 GitHub Actions（`windows-latest`）双验证编译通过，`henjicc/sayit-weasel` 成功发布 `v0.1.1` Release（附带 `sayit-tsf-x64.dll`、`sayit-tsf-x86.dll`、`sha256sums.txt`）。
3. 编写 `docs/task/内置AI输入法/IPC协议规范.md` 并回填 `ime-packs/windows-ime.json`。
4. 在主仓库完成 `src-tauri/src/ime/`（`protocol.rs`、`session.rs`、`ipc_windows.rs`、`installer_windows.rs`、`unsupported.rs`、`mod.rs`）、`state.rs`、`persistence.rs`、`commands/ime.rs`、`main.rs`、`nsis-hooks.nsh`、`ui/src/lib/tauri.ts`。
5. 通过全部自动化测试（协议编解码、多会话与密码框拦截、真实 Windows Named Pipe 回环与异步语音推送、清单校验与 CLI 解析、老 JSON 缺失 `ime` 字段兼容、`npm run typecheck`、`npm run check:private`）。
