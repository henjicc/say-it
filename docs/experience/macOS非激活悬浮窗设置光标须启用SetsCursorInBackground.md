# macOS 非激活悬浮窗设置光标须启用 SetsCursorInBackground

## 现象

macOS 原生悬浮球、听写胶囊等 `NSPanel` 以 `NSWindowStyleMask::NonactivatingPanel` 运行在后台（前台是浏览器、编辑器或聊天软件）。即使 `NSTrackingArea` 开启了 `ActiveAlways` 并正确收到 `mouseEntered:` / `mouseMoved:`，在视图中调用 `NSCursor::pointingHandCursor().set()` 仍然不生效，鼠标指针保持默认箭头或下层窗口光标。

## 根因

macOS WindowServer 默认静默忽略非激活（后台）进程调用的 `NSCursor::set()`；同时，缺少 `NSTrackingAreaOptions::CursorUpdate` 与 `cursorUpdate:` 时，AppKit 也会在事件循环中把光标覆盖回默认箭头。

## 做法

1. 在主线程首次创建原生面板时，通过 `dlsym(RTLD_DEFAULT, ...)` 动态解析 `CGSMainConnectionID` 与 `CGSSetConnectionProperty`，向当前 CoreGraphics 连接设置 `SetsCursorInBackground = kCFBooleanTrue`（见 `src-tauri/crates/overlay-macos/src/panel.rs` 的 `enable_background_cursor`）。
2. 为 `NSTrackingArea` 增加 `NSTrackingAreaOptions::CursorUpdate | NSTrackingAreaOptions::InVisibleRect`，并在 `NSView` 子类实现 `cursorUpdate:` 转发到统一的光标同步逻辑。
3. 指针离开、窗口隐藏或切换为点击穿透时，仅在先前由本视图改过非箭头光标时还原为 `NSCursor::arrowCursor()`，避免覆盖下层应用输入框的工字光标。
