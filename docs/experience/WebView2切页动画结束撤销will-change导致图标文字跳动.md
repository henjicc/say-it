# WebView2 切页动画结束撤销 will-change 导致图标与文字跳动

## 现象

在 Windows WebView2（常见 125% / 150% DPI 缩放或居中容器落在小数像素时），页面使用 CSS `transform: translate3d(...)` 左右/上下滑入动画，在动画播完、移除动画类的瞬间，页面里的 SVG 图标、细边框和文字会上下轻微抖动约 1 个物理像素。

## 原因

- 现代 Chromium（CompositeAfterPaint）会把静态的 `transform: translate3d(0, 0, 0)` 优化合并回主图层，并不能持久维持独立 GPU 合成层。
- 动画类（如 `.simple-view-enter-*`、`.cross-slide-in-*`）附带的 `will-change: opacity, transform` 与活动 `transform` 动画会在播放期间强制提升独立合成层；动画结束移除该类时，Chromium 立即销毁合成层并退回主图层重新光栅化。
- 高 DPI 缩放或 `margin-block: auto` 导致的小数偏移下，独立合成层与主图层的物理像素对齐结果不同，重光栅化就会表现为动画结束瞬间的 1px 跳动（Edge 无头在 125% / 150% DPI 下可稳定复现为像素差异）。

## 做法

1. 对高频切页且内部不含非 Portal `position: fixed` 弹窗的过渡面板（如 `.ob-step-pane`），**常驻 `will-change: transform`** 并配合不透明实色背景（保持字体清晰度），使动画前、中、后始终停留在同一合成层，避免降级重光栅化。
2. 切页容器本身固定为 `position: absolute; inset: 0`，避免动画结束时从 `absolute` 切回 `static` 触发重排。
3. 注意不要给包裹了非 Portal `Modal`（`position: fixed`）的整页容器随意常驻 `will-change: transform`，否则会成为 `fixed` 弹窗的包含块；若需统一给站内 `CrossSlide` 根治，应先将 `Modal` 迁移到 `createPortal(..., document.body)`。

## 验证

在 100%、125%、150% 三种缩放倍率下，对比动画结束帧（`100%`）与移除动画类后的渲染快照，常驻 `will-change: transform` 后前后两帧 PNG 逐字节一致（0 像素差异）。
