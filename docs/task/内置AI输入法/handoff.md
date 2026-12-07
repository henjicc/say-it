# 最终阶段交接说明（第四阶段收口 -> 主控审查与真机验收）

## 第四阶段已完成交付

第四阶段（`4.1` 前端输入法设置页、引导可选入口与状态联动、`4.2` Windows 兼容性回归验收与发版构建接入）已全部完成，至此「内置 AI 输入法」全部 4 个阶段 / 11 个任务编码与自动化验证均已闭环。

- **4.1 前端设置页与引导可选入口**：
  - `ui/src/store/useImeStore.ts`：完整对接 `get_ime_status`、`enable_ime`、`disable_ime`、`update_ime_settings` 与 `ime-status-changed`（无需改动后端契约）；引用计数订阅事件，UAC 取消错误友好转换且刷新不擦除当前报错。
  - `ui/src/views/ime/ImeSettingsPanel.tsx`：遵循 `DESIGN.md` 纯留白无线 `Group`/`Row`/`Reveal` 体系，默认关闭清爽零干扰，开启后平滑展开「输入方案」「屏幕与 AI 增强」「状态与维护」，非 Windows 优雅提示；同时挂载在专业模式「输入 → 输入法」、简单模式「设置 → 通用与外观」与设置搜索索引。
  - `ui/src/components/onboarding/TriggerStep.tsx`：最后一步嵌入仅 Windows 展示、默认关闭的可选输入法体验卡，点击「立即启用」内联展示下载进度与 UAC 授权说明，取消或失败可退回且绝不阻塞完成引导。
  - Vitest + RTL 覆盖 `ImeSettingsPanel.test.tsx`（4 项）与 `OnboardingWizard.test.tsx`（11 项）。
- **4.2 发版构建校验、许可溯源与经验沉淀**：
  - `scripts/fetch-ime-assets.mjs` & `scripts/fetch-ime-assets.test.mjs`：校验 `ime-packs/windows-ime.json` 结构/SHA256/40 位 Commit 与 `LICENSE` / `GPL-3.0.txt` / `LIBRIME_BSD-3-Clause.txt` / `WEASEL_AND_IME_NOTICES.txt` 双向绑定，支持 `--verify-manifest` 离线校验与按需安全缓存拉取至 `.local/ime-assets/`。
  - 已接入 `package.json`（`test:scripts`、`verify:ime`）、`scripts/verify-release-version.mjs` 与 `.github/workflows/ci.yml`。
  - 已沉淀两篇脱敏工程经验至 `docs/experience/`：《Windows TSF 输入法 AppContainer 沙盒权限与 Named Pipe 防抢注》与《llama.cpp backend sampler 重复绑定触发 GGML_ASSERT 与懒切换方案》。
  - 已在 `docs/task/内置AI输入法/test-report.md` 汇总完整的 Windows 真机全场景兼容性总验收清单。

## 后续收口注意事项

1. **主控提交前高风险审查**：本阶段修改涉及 `.github/workflows/ci.yml`、`scripts/verify-release-version.mjs` 与发版许可溯源校验，命中 `AGENTS.md` 发版类高风险必审范围，请主控按规范复核 diff 并审查后统一执行 `git commit` 与 `git push`（本 sub agent 未执行任何提交或推送）。
2. **Windows 真机手动总验收**：请按 [test-report.md](test-report.md) 第二节清单在 Windows 真机完成 UAC 提权、主流宿主软件打字、多屏混合 DPI、原版小狼毫共存、主进程强杀英文直通、语音流式上屏剪贴板保护、真实 GGUF 精度/延迟及 NSIS 完整生命周期实测。
3. **后续规划（独立专题）**：macOS 端 `Squirrel`（IMK）与 `overlay-macos` 候选条适配按方案留待后续专题立项，Rust `ime` 模块与前端平台降级界面均已预留干净边界。
