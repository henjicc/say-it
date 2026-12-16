# Issue #25 macOS 分屏视图（Split View）浮层与跨空间唤起 — macOS 真机回归检查清单

状态：待真机确认

## 1. Objective-C 与 macOS 原生浮层编译校验

- [ ] `npm run test:rust` 与 macOS 构建在 Apple Silicon 上通过（含 `src-tauri/crates/overlay-macos` 与 `src-tauri/macos/SayItMacBridge.m`）。

## 2. 分屏视图（Split View）与全屏 Space 浮层显示

- [ ] **主窗口保持打开在普通桌面（Dock 图标可见）**，切到任意两个应用组成的 macOS Split View 分屏空间，点击其中一个应用的输入框：
  - [ ] 按下/按住听写快捷键（分别验证 `Fn`、`Caps Lock` 与常规组合键），确认原生听写胶囊直接浮现在当前分屏上方且**不切回普通桌面**，识别文本直接写入分屏输入框。
  - [ ] 开启桌面悬浮球后切入分屏，确认悬浮球随 `NSWorkspaceActiveSpaceDidChangeNotification` 自动保留在分屏上方，不被分屏窗口遮挡。
  - [ ] 唤起智能助手回答窗并打开中文输入法打字追问，确认回答窗位于分屏上方，同时系统输入法候选框仍显示在回答窗上方（不被 `NSStatusWindowLevel` 遮挡）。
- [ ] **关闭主窗口仅留菜单栏运行（Accessory 身份）**，再次在分屏与普通全屏应用中重复上述验证，确认重新打开再关闭主窗口后浮层层级与空间归属不退化。
- [ ] 触发一次 WebView 回退错误提示或实时字幕，确认其位于当前分屏空间上方，不拉回普通桌面。
