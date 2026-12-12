# dmgbuild 对 `.app` 启用 `hide_extensions` 会破坏 `codesign` 签名

## 现象

使用 `dmgbuild` 打包 macOS `.dmg` 时，如果在配置里对 `.app` 启用 `hide_extensions = ["<App>.app"]`，挂载生成的 `.dmg` 后对映像内的 `.app` 执行 `codesign --verify --deep --strict` 会失败：

```text
resource fork, Finder information, or similar detritus not allowed
```

## 根因

`dmgbuild` 实现 `hide_extensions` 的方式是对目标路径执行 `SetFile -a E`，这会在已签名的 `.app` 目录上写入 `com.apple.FinderInfo` 扩展属性（xattr）。macOS 严格签名校验不允许 `.app` 包携带 `FinderInfo` 附加元数据；而仅在打包 `.dmg` 前校验原 `.app` 时无法发现该破坏。

## 正确做法

1. **不对 `.app` 配置 `hide_extensions`**：macOS 访达默认已隐藏 `.app` 扩展名，无需给应用包写 `FinderInfo`。
2. **在 `.dmg` 校验阶段对挂载出的 `.app` 执行 `codesign --verify --deep --strict`**：由 `scripts/validate-macos-bundle.mjs` 统一对 `.dmg` 内应用包做完整签名校验，避免 `dmgbuild` 内部 `ditto` 或后处理破坏包完整性却被放行。
