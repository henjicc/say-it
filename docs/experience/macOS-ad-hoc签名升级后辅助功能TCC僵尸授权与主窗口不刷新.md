# macOS ad-hoc 签名升级后辅助功能 TCC 僵尸授权与主窗口不刷新

## 现象

- macOS 正式版用户更新版本（或重新覆盖安装）后，软件反复提示缺少「辅助功能」权限；
- 用户打开「系统设置 → 隐私与安全性 → 辅助功能」检查，列表中已有「说吧!」且开关处于开启状态，但软件内依然持续显示未授权横幅，且无法自动上屏；
- 即使重新授权成功，在系统设置与主窗口并排显示、未重新点击主窗口 WebView 焦点时，主界面的未授权提醒也不会自动消失。

## 根因

1. **ad-hoc 签名升级导致 TCC 僵尸条目**：发布包采用免费 ad-hoc 签名（`codesign -s -`），designated requirement 绑定的是二进制 `cdhash`。每次发版后 `cdhash` 变更，macOS TCC 数据库仍保留旧版本写入的记录（`auth_value = 2`），导致系统设置界面显示“开关已开启”，但运行中的新版本调用 `AXIsProcessTrusted()` 持续返回 `false`；仅来回拨动开关往往不会刷新旧 `cdhash`。
2. **安装包或临时目录运行导致路径错配**：直接从挂载的 `.dmg`（`/Volumes/...`）或未移入 `/Applications` 的下载目录（触发 Gatekeeper App Translocation）启动时，运行路径与用户在系统设置中勾选的副本不一致。
3. **授权成功后的事件断链**：原生贴边授权小窗（`SayItPermissionHelperController`）轮询到 `AXIsProcessTrusted()` 变为 `true` 后仅隐藏自身，未通知 Rust 补启键盘/鼠标监听，也未推送前端事件；前端权限横幅与引导页仅监听 `window.focus`，并排操作时不自动刷新。

## 做法

1. **未授权点击「授予权限」时自动清理失效旧记录**：`open_privacy_settings("accessibility")` 先检查 `AXIsProcessTrusted()`，仅在确认未授权且当前运行于 `.app` 包内并取得合法非空 Bundle ID（防止空参数误清空全机权限）时，先执行带超时的 `/usr/bin/tccutil reset Accessibility <bundle_id>` 清掉旧 `cdhash` 僵尸记录，再调 `AXIsProcessTrustedWithOptions({ kAXTrustedCheckOptionPrompt: YES })` 把当前二进制重新注册进系统设置。
2. **原生授权小窗与前端联动刷新**：小窗检测到授权通过后立即回调 Rust，同步刷新键盘事件监听与鼠标手势监听，并广播 `macos-permissions-changed` 事件；前端抽离 `useMacPermissionAutoRefresh`，监听该事件、`focus`、`visibilitychange`，并在权限仍处阻断态且窗口可见时按 1.5 秒低频刷新，授权一旦就绪立即停表。
3. **补齐界面提示与误运行位置检测**：原生小窗文案明确提示“若开关已开仍无效，先选中点左下角「−」移除再拖入”；若检测到进程位于 `/Volumes/` 或 `/AppTranslocation/`，在权限检查信息中直接提示先拖入「应用程序」文件夹后再打开授权。
4. **根本消除后续发版掉权（免费固定自签名证书）**：CI 打包优先导入 GitHub Secrets（`SAYIT_MAC_SIGNING_P12_BASE64` / `SAYIT_MAC_SIGNING_P12_PASSWORD`）中的长期固定免费自签名 `.p12` 证书由内而外签名（`signAppBundleWithP12`），使 Designated Requirement 绑定稳定的 `identifier "com.henjicc.sayit" and certificate leaf = H"<SHA1>"`（用户端无需信任证书即可通过校验）。老用户仅从早期 ad-hoc 版本跨到固定证书版时需重新授权一次，此后所有版本升级均自动保留 TCC 权限；上述 `tccutil reset` 清理逻辑作为从旧 ad-hoc 版升级与未配置 Secret 时的兜底继续保留。
