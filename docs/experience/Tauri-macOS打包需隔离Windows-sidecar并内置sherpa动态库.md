# Tauri macOS 打包需隔离 Windows sidecar 并内置 sherpa 动态库

## 现象

- 公共 `tauri.conf.json` 声明 Windows 专用 `externalBin` 后，macOS 构建会查找不存在的 `*-aarch64-apple-darwin` sidecar，并在 Rust 编译前失败。
- macOS 即使成功生成 `.app`，主程序仍可能依赖 `@rpath/libsherpa-onnx-c-api.dylib` 和 `@rpath/libonnxruntime.*.dylib`；如果包内没有这些文件，应用离开 `target/release` 后无法启动。

## 正确做法

1. Windows 专用 sidecar 只放在 `tauri.windows.conf.json`，不要放在公共配置。
2. 在 `tauri.macos.conf.json` 的 `bundle.macOS.frameworks` 中声明 sherpa-onnx 与 ONNX Runtime 动态库。Tauri 会复制到 `Contents/Frameworks`，并为主程序补充 `@executable_path/../Frameworks` 的 `LC_RPATH`。
3. 打包后不能只看 `.app`/DMG 是否生成；还要用 `otool -L`、`otool -l` 确认依赖与 RPATH，并检查 `Contents/Frameworks` 的实际内容。
4. `ogg-opus` 在 macOS 构建时需要可链接的静态 Opus。项目的 npm Tauri 启动脚本会自动识别 Apple Silicon Homebrew 的 `/opt/homebrew/lib/libopus.a`；其他布局需显式设置 `OPUS_LIB_DIR`。
5. macOS 仅支持 Apple Silicon（`arm64`），已彻底放弃 Intel（`x64` / `x86_64`）。发布流水线仅使用 `macos-15`（`arm64`）runner 生成 DMG，并检查主程序架构（默认强制 `arm64`）、动态库架构、代码签名和最低系统版本。
6. macOS 发布包永久采用免费 ad-hoc 签名（不接入付费 Apple Developer 证书与公证）：由 `scripts/run-tauri.mjs` 在 `build` 时固定注入 `APPLE_SIGNING_IDENTITY="-"`，保证包内主程序与动态库签名一致；本地非 CI 构建完成后再由 `signLocalAppBundle` 使用本机自签名证书重签以保留开发机权限，用户安装说明中提供 macOS 15.5+ 首次打开指引（`xattr -cr /Applications/说吧！.app`）。

## 验证

- `npm run tauri:build -- --bundles app dmg`
- `codesign --verify --deep --strict "说吧！.app"`
- `otool -L "说吧！.app/Contents/MacOS/SayIt"`
- `otool -l "说吧！.app/Contents/MacOS/SayIt" | grep -A2 LC_RPATH`
- `find "说吧！.app/Contents/Frameworks" -maxdepth 1 -type f`
