# Windows 无消息循环 STA 探针引发 Electron 目标窗口无响应

## 现象
在 Electron / Chromium 桌面应用中按下语音输入快捷键，并在语音开始后切换焦点到「说吧！」窗口时，目标 Electron 应用偶发完全卡死（Windows 事件日志 `Application Hang` Event ID 1002，出现 `(未响应)` 幽灵窗口与 `WerFault.exe`）。

追踪时间线特征：
1. 听写开始后 100ms 内向目标窗口发起 `NativeText` 读取，800ms 到达硬截止超时并强制终止 `context-probe.exe`；
2. 随后回退 `Ocr` 路径，调用主进程 `focused_target_is_password`（`IUIAutomation::GetFocusedElement`）整整阻塞约 10,000ms（Windows UIA 默认连接/事务超时），期间目标窗口主线程停止响应消息。

## 根因
1. **`context-probe.exe` 在无消息循环的 STA 线程中调用跨进程 UIA**：原实现调用 `OleInitialize(nullptr)` 进入单线程套间（STA），却在同步管道循环里直接调用 `IUIAutomation` / MSAA 跨进程接口且全程不泵 Windows 消息。当目标 Chromium/Electron 窗口正在切换焦点并处理 UIA 树序列化时，极易产生跨进程 COM/UIA 死锁；超时后直接 `TerminateProcess` 强杀探针进一步恶化目标 UI 线程的 RPC 状态。
2. **所有 UIA 客户端均未设置 `IUIAutomation2` 超时**：默认 10～20 秒超时让 `focused_target_is_password` 与 `uia_point` 在目标窗口繁忙时持续挂起并反复堆积跨进程请求。
3. **Electron 应用未全部纳入浏览器分支**：漏列的新 Electron IDE 会走默认分支，甚至在文本不足 30 字时触发 `readClipboardDeep` 模拟 `Ctrl+A` / `Ctrl+C`，干扰焦点切换。
4. **Electron 整页 `TextPattern` 遍历叠加超时强杀直接锁死目标 UI 线程**：即使改回 MTA 并加了 400ms 单次 UIA 超时，`readUiaWithAncestors` 在 Electron 窗口上仍会沿祖先链向上爬到根 `Document` 并调用 `GetVisibleRanges()` / `get_DocumentRange()` 扫描整棵 DOM（实测 591～723ms，且只拿到输入提示词十几个字，最终仍要走 OCR）；一旦切窗导致耗时超过 800ms，`native_probe.rs` 立刻 `TerminateProcess` 强杀 `context-probe.exe`，使正在响应跨进程 RPC 的 Electron UI 线程陷入永久挂起（WER `AppHangB1`, `HangType=0x08000000`）。

## 正确做法
- `context-probe.exe` 改用 `CoInitializeEx(nullptr, COINIT_MULTITHREADED)`（MTA）运行 UIA 客户端，移除主线程上的 `OleInitialize` / `OleFlushClipboard`；
- `context-probe.exe` 与 Rust 侧（`windows.rs`、`uia_point.rs`）统一通过 `CUIAutomation8` / `IUIAutomation2` 设置短超时（`TransactionTimeout = 400ms`、`ConnectionTimeout = 400ms`）；
- 所有跨进程捕获与密码检查入口先校验 `IsHungAppWindow(hwnd)`，对已无响应窗口直接跳过；
- 扩充 `isBrowserOrElectron()` 列表，对 Chromium/Electron 窗口**禁用** `GetVisibleRanges()` / `get_DocumentRange()` 整页扫描、祖先链 UIA 爬树、`OBJID_CLIENT` MSAA 扫描与 `readClipboardDeep` 模拟复制（仅读焦点本身的轻量选区/光标/值，整窗正文交给无侵入的 GDI 截图 OCR）；
- `native_probe.rs` 超时重置时不再立即 `TerminateProcess`，而是关闭管道后放到后台回收线程给 3 秒宽限期让有界 UIA 调用自然收尾退出，仅在软件彻底退出时同步 `terminate_now`。
