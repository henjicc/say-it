# macOS 原生 EventTap 重建丢 Fn 松手、NSH 应用菜单与权限边界

## 1. 重建 `CGEventTap` 时必须同步当前 `Fn` 键物理状态

- **触发条件**：监听 `Fn` 键的 `SayItKeyboardTap` 在按住 `Fn` 期间因监听位集合变化被销毁重建（例如快捷键录入捕获 `Fn` 按下后退出录制、或按住 `Fn` 开始听写后开启 `monitor_escape`）。
- **现象**：新建 `SayItKeyboardTap` 的 `fnKeyPressed` 默认为 `NO`，随后手指松开 `Fn` 时命中 `pressed == owner.fnKeyPressed`（`NO == NO`）直接丢弃，导致录制吞尾标志永不清零或按住说话松手丢失。
- **正确做法**：
  - 在 `SayItKeyboardTap` 启用 `CGEventTapEnable(self.tap, true)` 前，先按系统当前修饰键状态初始化：`self.fnKeyPressed = (CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState) & kCGEventFlagMaskSecondaryFn) != 0;`。
  - 在 EventTap 所属 `CFRunLoop` 挂接低频健康检查定时器，并用 `<stdatomic.h>` 的 `atomic_bool` 标记停机，避免 `stop` 与定时器并发重启用。

## 2. `nsh-platform-macos` 菜单栏、`app.json` 身份与 `ActivationPolicy` 切换边界

- **应用菜单项**：`nsh-platform-macos` 中带 `MenuRole` 的 `MenuItem` 固定走 AppKit 默认 action 而忽略 `on_select`。凡需走应用自定义逻辑的项（「关于…」「退出…」）必须使用 `MenuItem::new(...).on_select(...)`，仅系统标准项（`Hide` / `Edit` / `Window`）保留 `MenuRole` 并显式附带本地化 `.label(...)`。
- **正式产品身份**：`.app` 包必须落盘 `Contents/Resources/nsh/app.json`（含 `"id": "com.henjicc.sayit"` 与 `"name"`），否则 `nsh-macos-app` 会静默退化到默认测试宿主目录导致既有用户数据不可见；打包校验脚本与发布流水线必须强制断言该文件。
- **隐藏/恢复 Dock**：主窗口关闭切换为 `NSApplicationActivationPolicyAccessory`、重新打开切回 `Regular` 后，必须在主线程顺序调用 `[NSApp activate]` / `[NSApp activateIgnoringOtherApps:YES]` 强制前置应用，并在每次切换后异步触发 `sayit_overlay_macos::raise_visible_panels()`，防止 Split View / 全屏空间中的非激活浮层层级退化。

## 3. macOS 权限真实边界与 Objective-C `objc_msgSend` 严格原型

- **权限边界**：仅 `Caps Lock`（`IOHIDManager`）硬性依赖「输入监控（ListenEvent）」；`Fn`、鼠标侧键与媒体键走 `CGEventTapOptionDefault` 仅需「辅助功能」；鼠标手势走 `CGEventTapOptionListenOnly` 在「辅助功能」或「输入监控」任一授权下即可生效。UI 权限横幅与环境检查不得将已授辅助功能的手势/Fn/侧键误判为缺少输入监控。
- **严禁后台偷弹与主线程同步请求权限**：
  - 后台监听启动（`SayItKeyboardTap`、`refresh_tap`）只能调用 `IOHIDCheckAccess` 静默预检且在 `!input_monitoring_granted()` 时固定 `monitor_caps = false`，绝不能调用 `IOHIDRequestAccess`，否则刚授完辅助功能或启动时就会自动偷弹输入监控系统框。
  - `CGRequestScreenCaptureAccess()` 与 `IOHIDRequestAccess()` 在未决态会阻塞调用线程等待系统询问框响应，必须放到 GCD 全局后台队列异步触发，不能在主线程同步执行，否则会卡死系统设置跳转与贴边拖拽小窗；同时 `SayItPermissionHelperController` 在收到 `NSApplicationDidBecomeActiveNotification` 时只要系统设置窗口仍在屏且权限未就绪就不得自动隐藏，避免关闭系统询问框焦点短暂回落误关小窗。
  - 本机实测需重启生效的权限（如屏幕录制）时，若 `/Applications/<App>.app` 已装有同 `CFBundleIdentifier` 的旧版，系统设置「退出并重新打开」会经 LaunchServices 优先拉起 `/Applications/<App>.app`，实机验收前须同步更新该副本避免重启切回旧版。
- **Clang 新版严格检查**：`SayItMacBridge.m` 调用 `objc_msgSend` 必须 `#import <objc/message.h>`，强转函数指针前先转 `(void *)objc_msgSend`，避免 Clang 21 报 `-Wimplicit-function-declaration` 编译错误与 `-Wcast-function-type-mismatch` 告警。
