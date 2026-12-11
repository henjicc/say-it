# macOS 开发版每次重编都要重新授权，且麦克风被拒绝时只给静音

## 现象

- `npm run tauri:dev` 下测麦克风，电平一直为零，界面没有任何报错。
- 之前已经授权过辅助功能、输入监控，改完 Rust 代码、切换目录或开 worktree 后权限失效（系统设置里开关看着仍是开着的，但运行时一直判为未授权）。
- 本地 `npm run tauri:build` 每次重新打包后，安装版权限也全部失效。

## 根因

- ad-hoc 签名（`codesign -s -`）按代码哈希（`cdhash`）认身份，即使 `Identifier` 字符串不变，每次重编后 `cdhash` 一变，TCC 也会把它当成新程序，已有授权全部作废。
- 隐私授权记在「负责进程」名下，而不是实际调用权限的子进程。从终端或 AI 工具启动时，启动链让终端或 `npm`/`node` 成了负责进程：它们没有用途说明时会被静默拒绝，系统设置列表里也不出现开发版条目。
- 裸二进制 `target/debug/say-it` 缺少 `.app` 包和 `CFBundleIdentifier`，系统 TCC 只能按绝对路径登记（`client_type = 1`）：换 worktree/挪目录即失效，且 `tccutil reset <service> <bundle-id>` 无法精准清理旧条目。
- 自签名钥匙串曾存放在仓库内目录（先后在旧工作目录和 `.local-data/dev-signing/`），目录迁移、重克隆或开 worktree 会导致脚本重新生成新证书指纹，旧 TCC 记录里绑的仍是老指纹，造成“开关开着但实际无效”的僵尸授权。
- 麦克风没有授权时，CoreAudio 打开输入设备不会报错，只送全零数据，应用如果不主动检查，就只能看到静音。

## 做法

- 打开麦克风前（`backend_mic::prepare_backend_mic_input`）先用 `AVCaptureDevice` 查授权：已拒绝时返回可读错误，提示去「系统设置 → 隐私与安全性 → 麦克风」打开；没决定过时弹出系统授权并等待用户作答。检查放在 `start_backend_mic_inner` 取启停锁之前，等待期间不挡其他会话停止麦克风；它也不能在主线程上调用。
- 统一由 `scripts/macos-dev-signing.mjs` 管理本地自签名证书，存放在仓库外的用户固定目录 `~/.config/sayit-dev-signing/dev-signing.keychain-db`（首次发现旧 `.local-data/dev-signing/` 时自动平滑迁移以保留原指纹），仅在执行 `codesign` 期间临时加入用户钥匙串搜索列表并在完成后恢复原列表，不长期修改系统钥匙串列表，也不需要系统信任；签名时以 40 位 SHA-1 指纹指定身份，并配置 `apple-tool:,apple:,codesign:` 分区权限与免自动锁定，兼容无头 CI runner。
- `npm run tauri:dev` 通过 `scripts/macos-dev-runner.sh` 调用 `prepareDevAppBundle`：将编译出的二进制以 APFS 克隆（删除旧 inode 防内核 vnode 签名缓存错乱）装入 `~/.config/sayit-dev-signing/SayItDev.app`（带 `CFBundleIdentifier = com.henjicc.sayit.dev` 的 `Info.plist`、图标、运行库与内置资源），用固定本地证书签名，再经 `scripts/macos-dev-launcher.c`（`responsibility_spawnattrs_setdisclaim`）免责拉起。TCC 按 Bundle ID（`client_type = 0`）+ 证书指纹绑定权限，跨重编与 worktree 持久保留，且支持 `tccutil reset` 精准清理。
- `scripts/build-macos-speech.mjs`（非 CI 本地构建）和 `scripts/run-tauri.mjs`（非 CI 本地 `tauri:build`）也统一复用同一张本地开发证书签名，消除本地打包版和 Apple 语音助手的 ad-hoc 掉权问题；CI 流程固定走 ad-hoc 签名不受影响。
- Rust 侧 `migrate_legacy_macos_autostart` 与 `providers/apple_speech.rs` 以 `cfg!(debug_assertions)` 识别开发态，避免开发版跑在 `SayItDev.app` 中被误判为正式安装版。
- tauri dev 重编时会结束启动器：普通结束信号由启动器转给开发版；启动器被强制结束时，开发版靠 `main.rs` 的 `exit_with_dev_launcher`（仅在 `SAYIT_DEV_LAUNCHER` 已设置时启用）发现父进程变化后自行退出，否则旧实例会占着单实例锁。
- 用 `security create-keychain` 时务必给绝对路径，相对路径会建到 `~/Library/Keychains/` 下。
- 若历史上曾更换过证书指纹，系统设置里旧条目可能呈现“开关开着但实际无效”的僵尸状态；必须选中旧条目点 `-` 彻底删除（Bundle ID 条目也可用 `tccutil reset <服务> <BundleID>`），再重新授权一次。
