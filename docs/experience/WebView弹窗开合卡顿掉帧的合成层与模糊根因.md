# WebView 弹窗开合卡顿掉帧的合成层与模糊根因

## 现象

在桌面端 WebView2 窗口（尤其是高 DPI 缩放、大尺寸弹窗或背景存在持续动画的页面）中，打开和关闭应用内 `Modal` 弹窗时会出现明显卡顿与掉帧，关闭时动画偶尔在播了一两帧后突然消失。

## 根因

在同源 Edge / Chromium（Skia GPU 合成管线，1280×800 @ 1.5x DPI）下做 Tracing 对照实测，确认卡顿由五层叠加因素共同引发：

1. **面板动效逐帧插值 `filter: blur(6px → 0 / 0 → 3px)`**：可变半径高斯模糊无法复用单张 GPU 纹理，每帧都要重算滤波器边界框并对整个弹窗面板执行多 Pass 卷积与重新光栅化（3 轮开合触发 504~701 次 `RasterTask`）。
2. **全屏遮罩 `backdrop-blur-[3px]` + 叠加 `opacity` 动画 + 父子嵌套面板**：对全屏 `inset-0` 遮罩同时施加 `backdrop-filter` 和 `opacity` 动画，且把正在做 `transform/filter` 动画的面板嵌套在其内部，Chromium 必须构建全屏离屏 `RenderSurface` 并每帧回读整屏背景重新模糊；即使去掉 `filter: blur()` 并拆成同级层，仅保留全屏遮罩 `backdrop-blur-[3px]` 在打开瞬间仍会出现约 100ms 峰值掉帧。
3. **`ScrollFade` 挂载首帧触发 320ms `@property` + `mask-image` 主线程重绘**：`useScrollFade` 在挂载后设置 `data-fade-bottom="true"` 时，`.scroll-fade-viewport` 立即触发 `--scroll-fade-bottom` 320ms CSS transition。Chromium 无法将 `mask-image` 的 `@property` 过渡交给合成器线程，只能在主线程每帧 `Paint`（3 轮开合触发 100+ 次主线程 `Paint`），正好与弹窗 180ms 入场动画叠加。
4. **生命周期调度缺陷**：`Modal` 原本经 `useEffect` 晚一帧才 `setRendered(true)`；退场用 180ms 硬编码定时器而非 `onAnimationEnd`，主线程稍忙就会半路硬切卸载；焦点恢复未传 `{ preventScroll: true }`。
5. **系统毛玻璃模式下重复叠加 `backdrop-filter`**：`[data-system-glass="true"] [role="dialog"]` 同时命中了全屏引导 `.ob-shell`，并与 `ModelPicker` 内部的 `[role="listbox"]` 嵌套触发双层 `backdrop-filter: blur(18px)`。

## 做法

1. **纯合成器弹窗动效与同级图层解耦**：
   - `Modal` 拆分为外层定位容器（不做动画、退场时 `pointer-events-none`）、同级独立遮罩 `.modal-scrim`（去掉 `backdrop-blur`，仅用 `--color-scrim` + `will-change: opacity`）与同级独立面板 `.modal-panel`（`will-change: opacity, transform; backface-visibility: hidden`）。
   - `modal-panel-in` / `modal-panel-out` 彻底移除 `filter: blur()`，只动画 `opacity` 与 `transform: translate3d(...) scale(...)`。
   - 打开当帧同步派生渲染，关闭由面板 `onAnimationEnd` 驱动卸载（保留兜底定时器），焦点切换与恢复统一传 `{ preventScroll: true }`。
2. **`ScrollFade` 消除首帧主线程重绘与二次渲染**：
   - `useScrollFade` 改为 `useLayoutEffect` + ref 回调在 commit 阶段直接同步写属性（零额外 `setState` 重渲染），并在双帧 `requestAnimationFrame` 后才写入 `data-fade-ready="true"`。
   - CSS 仅在 `.scroll-fade-shell[data-fade-ready="true"]` 生效后开启 `--scroll-fade-*` 与呼吸箭头过渡，打开弹窗或切页首帧直接一步到位，后续滚动过渡保持不变。
3. **同源弹层与系统毛玻璃清理**：
   - 排除 `.ob-shell` 及嵌套在 `[role="dialog"]` 内部的 `[role="listbox"]`，并将系统毛玻璃浮层模糊半径收敛为 `12px`。
   - `Select` 下拉弹层同步复用 `.dropdown-menu-panel` 独立合成层与当帧挂载。

## 实测对比

在 1280×800 @ 1.5x DPI、背景含持续动画的 Edge GPU Tracing 对照下（3 轮开合汇总）：

- 修复前：打开最大帧间隔 `233.3ms`、关闭 `216.7ms`，`Paint` 103 次 / `RasterTask` 504 次 / `DisplayDraw` `168.0ms`。
- 修复后：打开最大帧间隔 `16.8ms`、关闭 `16.8ms`（0 掉帧），`Paint` 12 次 / `RasterTask` 32 次 / `DisplayDraw` `70.6ms`。
