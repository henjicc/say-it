# Windows 粘贴改用原生 SendInput 并补齐注入前焦点校验

## 现象

听写识别、智能处理与历史写入均成功，悬浮胶囊直接收起且无任何提示，但目标软件输入框里没有出现文字，1.5 秒后剪贴板也被还原为旧内容；诊断日志显示 `dictation.injectionFinished` 为 `succeeded`。

## 根因

1. **注入前只核对顶层窗口句柄与密码框，未校验焦点可编辑性**：说话期间切去其他窗口再切回原应用（或点到非输入区）时，`GetForegroundWindow()` 仍等于原 `HWND`，`prepare_target_for_injection` 直接放行，向按钮/列表/非输入控件发送 `Ctrl+V` 后被静默忽略。
2. **`enigo` 的 `Key::Unicode('v')` 在 Windows 上存在静默失效路径**：`enigo 0.3` 会经 `VkKeyScanExW` 与 `MapVirtualKeyExW` 转换并强制加上 `KEYEVENTF_SCANCODE`；键盘布局或扫描码查询异常时，会静默回退为 `KEYEVENTF_UNICODE` 或发出 `wScan=0` 的空事件并仍返回 `Ok(())`。此外，未等待刚切回窗口时残留按下的 `Alt/Shift/Win` 修饰键。
3. **延迟渲染未区分“按键前被预渲染”与“全程无人读取”**：`OfferedText` 只记按下粘贴键后是否收到 `WM_RENDERFORMAT`，全程无人读取时也会在 1.5 秒后还原旧剪贴板，把未上屏的文字一并清掉。

## 正确做法

- **单次 UIA 注入前校验**：`inspect_target_for_injection` 在同一次 `GetFocusedElement` 中读取密码框标志与焦点可编辑性；仅在明确确认不可输入（`Some(false)`）时拒绝注入并走剪贴板降级提示「已复制，请粘贴」，`None` 或 UIA 超时异常保守放行（`CurrentIsEnabled()` 出错必须向上返回 `Err`，不能 `.unwrap_or(false)` 吞成不可输入；`ComboBox` 不列入 `NON_INPUT_CONTROL_TYPES`，避免误拦 `contenteditable role="combobox"`）。
- **Windows 原生 `SendInput` 发送 `Ctrl+V`**：粘贴前若检测到 `Alt/Shift/Win` 按下最多短暂等待 200ms（粘贴线程内继续泵消息），超时则走剪贴板降级；发送显式 `VK_CONTROL` + `VK_V`（不设 `KEYEVENTF_SCANCODE`）并校验 `SendInput` 返回事件数。
- **未读保底**：区分按键前预渲染、按键后读取与全程未读；全程未读且本窗口仍是剪贴板所有者时，清掉临时排除标记并将文字实体化保留在剪贴板中，记录 `clipboard.pasteUnread`。
