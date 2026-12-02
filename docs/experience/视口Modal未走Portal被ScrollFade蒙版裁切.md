# 视口 Modal 未走 Portal 被 ScrollFade 蒙版裁切

## 现象

在「模型与服务 → 本地模型」这类内容溢出可滚动的页面中，点击左侧「模型来源 +」打开 `<AddProviderModal>` 时，弹窗左侧一大半被侧边栏遮挡裁切，遮罩也只覆盖右侧滚动区，且顶部呈现滚动羽化渐变。

## 根因

1. `ui/src/components/ui/Modal.tsx` 在默认 `scope="viewport"` 下直接把 `fixed inset-0` 原地渲染在调用方 DOM 树里，未使用 `createPortal(..., document.body)`。
2. `MasterDetail` 的右侧检查器包裹在 `<ScrollFade as="main">` 内；当内容溢出触发滚动时，`.scroll-fade-viewport` 会启用 `mask-image` 柔雾羽化。按 CSS 规范，`mask-image` 会建立独立层叠上下文并裁剪整个子树（含 `position: fixed` 后代）；简易模式外层的 `CrossSlide` 动画层还带有 `transform`。
3. 所有渲染在 `MasterDetail` / `ScrollFade` / `CrossSlide` 内部的视口弹窗在页面可滚动时都会受此影响。

## 做法

- 底层 `Modal.tsx` 在 `scope === "viewport"`（默认）时统一通过 `createPortal(..., document.body)` 挂载到 `document.body`，仅显式 `scope="container"` 时留在父容器内。
- 在 `Modal.test.tsx` 中固化断言：默认视口弹窗的 DOM 节点必须挂载在 `document.body` 下，而不是留在宿主容器内。
- 同步写入 `DESIGN.md` 弹窗规范。
