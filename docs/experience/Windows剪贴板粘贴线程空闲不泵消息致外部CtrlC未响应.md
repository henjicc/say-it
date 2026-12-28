# Windows 剪贴板粘贴线程空闲不泵消息致外部 Ctrl+C 未响应

## 现象

在 Windows 上完成过一次粘贴模式听写后，用户在其他软件（软件 A）中按 `Ctrl+C` 并快速切到另一软件（软件 B）按 `Ctrl+V`，`Ctrl+V` 毫无反应；切回软件 A 时发现软件 A 已卡死 `(未响应)`。

现场排查验证：

- `GetClipboardOwner()` 指向本进程 `clipboard-paste` 线程创建的隐藏消息窗 `SayItClipboardPaste`；
- `IsHungAppWindow(SayItClipboardPaste)` 返回 `True`，`SendMessageTimeoutW(..., WM_NULL, SMTO_ABORTIFHUNG, 500)` 立即失败。

## 根因

1. **拥有 `HWND` 的后台线程在空闲时阻塞在无消息泵的 `mpsc::Receiver::recv()`**：`windows_native.rs` 的粘贴线程创建 `HWND_MESSAGE` 窗口 `SayItClipboardPaste` 处理延迟渲染（`WM_RENDERFORMAT`），但单次粘贴结束后直接阻塞在 `for job in jobs`，不再调用 `PeekMessageW` / `DispatchMessageW`。
2. **还原与未读实体化后仍长期保留剪贴板所有权**：`restore_if_owned` 与 `materialize_unread_text` 仍以 `OpenClipboard(window)` + `EmptyClipboard()` 写回实体数据，导致粘贴结束后 `SayItClipboardPaste` 一直是系统剪贴板所有者。
3. **跨进程同步 `WM_DESTROYCLIPBOARD` 锁死外部软件**：其他软件 A 执行 `Ctrl+C` 时会先 `OpenClipboard` 拿到全局剪贴板锁，再调用 `EmptyClipboard()`；Windows 内核会向旧剪贴板所有者 `SayItClipboardPaste` 同步发送 `WM_DESTROYCLIPBOARD`。因 `clipboard-paste` 线程不泵消息，软件 A 在持有剪贴板锁状态下永久阻塞未响应，连带导致软件 B `Ctrl+V` 打不开剪贴板而无反应。
4. **快照备份携带不可跨所有者回填的 OLE 内部格式**：`DataObject`、`Ole Private Data`、`CF_OWNERDISPLAY` 与 `CF_PRIVATEFIRST..=CF_PRIVATELAST` 绑定源进程 COM/HWND，不应在通用剪贴板快照中原样复制回填。

## 正确做法

- **粘贴线程空闲期必须持续泵消息**：改用 `CreateEventW` + `MsgWaitForMultipleObjectsEx(..., INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)` 同时等待新粘贴任务与任意 Win32 窗口消息，并配退出守卫在线程异常退出时唤醒等待方并允许重建。
- **实体写回后释放剪贴板所有权**：`restore_if_owned` 与 `materialize_unread_text` 在复核 `GetClipboardOwner() == Some(window)` 后，用 `OpenClipboard(HWND::default())` + `EmptyClipboard()` 写入实体副本，使系统剪贴板所有者归零（`NULL`）。
- **正确处理 `WM_DESTROYCLIPBOARD` 顺序**：窗口过程收到 `WM_DESTROYCLIPBOARD` 时标记 `ownership_lost` 以提前结束等待；`offer_text` 必须先 `OFFERED.set(None)` 再调 `EmptyClipboard()`，成功后再写入本次 `OfferedText`，避免旧所有权同步触发的 `WM_DESTROYCLIPBOARD` 自毒化新任务。
- **快照排除 OLE 内部与所有者私有格式**：备份枚举时跳过 `DataObject`、`Ole Private Data`、`CF_OWNERDISPLAY` 与 `CF_PRIVATEFIRST..=CF_PRIVATELAST`。
