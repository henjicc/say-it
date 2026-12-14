---
name: "说吧！"
description: "沉稳、精准、零门槛的桌面语音工作台"
colors:
  accent: "#2563EB"
  background-light: "#F8F9FB"
  surface-light: "#FFFFFF"
  background-dark: "#121212"
  surface-dark: "#1B1B1B"
  surface-hover-dark: "#242424"
  surface-strong-dark: "#2E2E2E"
  overlay-dark: "#1F1F1F"
  foreground-light: "#111827"
  foreground-muted-light: "#475569"
  foreground-subtle-light: "#5C6779"
  foreground-faint-light: "#8C96A6"
  foreground-dark: "#F0F0F0"
  foreground-muted-dark: "#B8B8B8"
  foreground-subtle-dark: "#8C8C8C"
  foreground-faint-dark: "#5E5E5E"
  line-light: "rgba(17, 24, 39, 0.085)"
  line-dark: "rgba(255, 255, 255, 0.085)"
  success: "#10B981"
  error: "#EF4444"
  warning: "#F59E0B"
typography:
  page-title:
    fontFamily: "HarmonyOS Sans SC, MiSans, Source Han Sans SC, Noto Sans SC, system-ui, Segoe UI, Microsoft YaHei UI, sans-serif"
    fontSize: "18px"
    fontWeight: 600
  row:
    fontSize: "13.5px"
    fontWeight: 400
  value:
    fontSize: "13px"
    fontWeight: 400
  caption:
    fontSize: "12px"
    fontWeight: 400
rounded:
  xs: "4px"
  sm: "6px"
  md: "8px"
  lg: "10px"
  segmented-outer: "7px"
  segmented-inner: "5px"
spacing:
  group: "20px"
  inspector-x: "32px"
  list-column: "216px"
  rail: "60px"
  titlebar: "38px"
  row: "46px"
components:
  control:
    height: "30px"
    height-sm: "26px"
    rounded: "{rounded.sm}"
---

# Design System: 说吧！

## Overview

**Creative North Star: "沉稳精准、零门槛的桌面语音工作台"**

高频桌面生产力工具，遵循极简平铺、通体一体、同心圆角、无冗余说明的桌面端美学。支持亮暗两套色调，并在标题栏提供一键切换的两种形态：

- **专业模式**（默认宽窗口）：左侧 `60px` 图标导航，每页是「`216px` 中栏列表 + 右侧检查器」，通体共享同一主背景色，区域之间仅用 `1px` 细线分隔，不套圆角外框。macOS 专业模式导航与各栏直通窗口顶部，红绿灯落在导航顶部。
- **简单模式**（与专业模式同等宽裕的完整窗口；窄窗口 `< 720px` 时亦自动回退至此模式）：标题栏中部固定为 `语音输入 · 实时字幕 · 录音转写 · 更多功能 · 设置`（`设置` 固定排在最后一位，右上角只留原生窗口按钮）。语音输入、实时字幕、录音转写、更多功能四页统一采用「**左配置（顶部对齐）+ 右实时预览舞台**」双栏结构：语音输入右侧播同步动画 + 底部试说框（左侧「按键听写」含热词词库弹窗、「智能润色」含本地规则弹窗）；实时字幕右侧提供所见即所得悬浮字幕预览；录音转写右侧实时展示文本或 SRT 字幕结果；更多功能首屏展示可扩展的功能卡片网格（翻译输入 / 选区编辑 / 智能助手 / 同声传译等），点击卡片后进入对应的「左配置 + 右实时预览舞台」详情页并支持一键返回卡片总览。简易模式「设置」提供完整的左目录 + 右配置（含「简易/专业模式」切换、外观与主题色、开机自启与数据目录、完整模型与服务管理、麦克风与提示音、环境检查与新手引导）。

两种模式与 4 步新手引导共用同一套色板、圆角与控件令牌。

## Layers & Surfaces

- **通体一体底色与极简结构线**：标题栏、左侧导航、中栏列表、主画布使用完全统一的背景色（亮色调 `#F8F9FB`，暗色调纯中性深灰 `#121212`，严格无蓝偏），仅在大区边界（标题栏底线、左右分栏/侧栏竖缝）保留 `1px` 极细线；右侧实时预览舞台使用微深一档的 `--color-bg-stage`。
- **纯留白无线分组**：设置分组 `Group` 不包卡片框、不画顶边线、**行与行之间不画横线**；同组选项靠稳定 `42px` 行高与悬停微亮行条（`--color-row-hover`）对齐，分组间靠 `28px` 呼吸留白与小标题区分；父开关展开的从属项通过 `Reveal` 平滑显示/隐藏，与父项同左对齐平铺（不缩进、不画左竖线）。
- **交互面与浮层**：表单输入、按钮与单层面板使用 `--color-surface`（亮 `#FFFFFF` / 暗 `#1B1B1B`）；下拉弹层、提示与对话框使用 `--color-overlay`（亮 `#FFFFFF` / 暗 `#1F1F1F`）配合轻阴影抬起。

## Concentric Radii（同心圆角）

遵循几何同心公式 $R_{\text{outer}} = R_{\text{inner}} + \text{Padding}$：

- `--radius-xs: 4px`：快捷键徽章、状态标签、复选框、下拉菜单项、发送小按钮。
- `--radius-sm: 6px`：按钮、输入框、下拉框、导航与中栏列表项、简单模式顶部页签、引导键帽。
- `--radius-md: 8px`：下拉弹层（`4px + 4px padding`）、单层面板、气泡提示。
- `--radius-lg: 10px`：弹窗与模型选择对话框。
- **分段控制器（`Tabs`）**：外槽 `7px` + `2px` 内边距 + 激活项 `5px`。
- **`9999px` 仅限物理圆形形态**：开关（`Switch`）、状态圆点、进度条、听写胶囊与滚动条。

## Colors & Selection

- **暗色调纯灰沉稳**：全套暗色中性色保持 `R = G = B` 纯灰阶，文字采用 `#F0F0F0` / `#B8B8B8` / `#8C8C8C` / `#5E5E5E`，确保所有可读层级在所有背景与浮层上均满足 WCAG AA（≥ 4.5:1）。
- **无左侧竖条的柔和高亮**：左侧导航栏与中栏列表选中态采用低饱和强调底（`--accent-soft`）+ 同色细描边（`--accent-soft-border`）+ 高亮文字（`--color-accent-text`），不加左侧竖线装饰。
- **主操作与控件**：实心主按钮、开关打开、复选框选中采用 `--color-accent-control`；分段控件激活项采用高对比度实体滑块（`--color-seg-active` + `--color-seg-active-fg`）；开关关闭态采用清晰可见的中灰轨道（`--color-switch-off`）。
- **语义与状态色**：仅用于真实状态（就绪/错误/提醒），不做装饰。

## Components & Interaction

- **检查器**：主内容最宽 `720px`（`--inspector-max-w`），标题 `18px/600` 配底部分割线；中栏标题 `14.5px/600`。
- **Group / Row**：平铺行高 `46px`，左侧 `13.5px` 名称、右侧控件；辅助说明仅放 `hint` 悬停提示或真实必要的行下 `message`，不堆砌常驻小字。
- **渐进式披露**：带总开关的子能力（智能润色、常驻桌面悬浮球、晃动鼠标唤出、双语翻译、系统毛玻璃等），总开关关闭时自动收起其从属选项，开启后按需展开。
- **悬浮球图标**：使用独立定制的「圆环 + 居中麦克风」线性图标（`FloatingOrbIcon`）。
- **控件尺寸与按钮层级**：标准 `30px`、紧凑 `26px`、圆角 `6px`。Row 右侧的值控件（`ui-value-control`）平时无框靠右显示，悬停或聚焦时浮现柔和底色与细边框。实心主操作用 `primary`；工具栏轻按钮（播放、倍速、拆分等）与行内次操作一律用无底无框的 `text`（悬停再浮现轻底）；独立描边次操作（如弹窗「取消」、卡片内「更换」）才用带框的 `ghost`。
- **桌面交互与光标**：全局默认 `user-select: none; cursor: default;`，界面标签与设置行不出现文字输入光标（I-beam）；仅文本输入控件、`pre/code` 与显式 `.select-text` 内容区允许选中与文字光标。
- **弹窗（`Modal`）**：
  - 视口级弹窗（默认 `scope="viewport"`）必须由底层 `Modal` 统一通过 `createPortal(..., document.body)` 挂载到 `document.body`，避免落入 `ScrollFade`（`mask-image`）或 `CrossSlide`（`transform`）的局部层叠上下文与裁剪范围。
  - 遮罩层（`.modal-scrim`）与面板层（`.modal-panel`）拆分为同级独立合成层，进退场动效仅使用纯合成器属性（`opacity` / `transform: translate3d + scale`），**禁止**给全屏遮罩叠加 `backdrop-filter: blur(...)` 或在弹窗动效中插值 `filter: blur(...)`。
  - 标题栏、默认正文区、工具栏与底栏统一 `px-5`（`20px`）水平对齐基准，禁止标题与正文留白错位。
  - **标准留白弹窗（默认 `padded={true}`）**：用于确认、提示、配置表单，由 `Modal` 默认提供 `p-5` 内边距，操作按钮统一传入 `footer` 槽位（`1px` 顶分割线 + `px-5 py-3`），调用方不再手写 `<div className="p-5">` 或散落底栏。
  - **通栏工作台弹窗（显式 `padded={false}`）**：用于工具栏 + 编辑区/列表的多区弹窗（如文稿对齐、模板管理、软件场景名单），区域间仅用 `1px` 细线分隔；大文本编辑区通体铺满透明底，不在弹窗内部再套带边框的灰底输入框。
- **图标优先与克制用字**：凡是图标即可一眼识别的高频操作与状态开关（折叠/挂起、置顶、关闭、复制、插入、朗读、重试、发送、语音、看屏/附带图片、联网、新建、删除等），在悬浮窗、工具栏与紧凑操作区**一律优先使用纯粹的线性图标按钮**（配合悬停 `Tooltip` 与 `aria-label`），不在图标旁重复堆砌中文文字标签；文字只留给图标无法准确表达的内容与核心设置项名称。
- **图标使用**：设置行 `Row` 左侧标签保持纯文字左对齐，不在选项文字前加装饰图标；操作按钮使用线性图标（`1.75px` 线宽），同一工具栏或同一组内的同类操作按钮图标保持成组一致，图标库缺少时在 `ui/src/components/ui/icons.tsx` 自绘同风格 SVG。方向语义统一：**导入用向下箭头（`Download`），导出用向上箭头（`Upload`）**。

## Native Overlays

听写胶囊、悬浮球、智能助手悬浮窗与挂起气泡和主窗口保持同色系、轻盈通透与克制用线：
- **克制分割线与轻盈层次**：悬浮窗内部禁止层层画横线或在卡片内再套带框子盒；顶栏、进度流、正文与输入区优先通过留白间距与极轻的底色差（或半透明毛玻璃层次）区分，避免沉重切割感。
- **纯图标交互**：悬浮窗顶栏操作、回答操作条与输入框能力开关全部采用无底无框的纯线性图标按钮（悬停浮现轻底与提示），不堆砌文字标签与常驻说明。
- **挂起气泡与听写胶囊**：听写胶囊固定宽度，录音只显示波形，处理时只显示「识别 / 处理 / 规则 / 输出」四段进度，完成后直接消失；智能助手挂起气泡保持紧凑单行轻盈胶囊形态，只展示状态指示与极简当前步骤/标题，不堆叠角标文字与冗余框线。

## Do's and Don'ts

### Do

- 保持通体平铺、轻盈留白与克制用线，让真实内容、状态与动画成为视觉主角。
- 高频工具栏与悬浮窗操作坚持「图标能表达就不用字」，用纯线性图标 + 悬停提示代替图文混排堆砌。
- 严格遵守同心圆角阶梯（`4 / 6 / 8 / 10px`），不随意使用 `12px` 以上的大圆角或胶囊按钮（物理圆形/挂起胶囊除外）。
- 保证 WCAG AA 对比度、完整键盘可达性与清晰焦点环。
- 新增弹窗优先直接复用 `Modal` 的默认留白与 `footer` 槽位；需要通栏工作台时显式 `padded={false}` 并对齐 `px-5`。

### Don't

- 不用渐变、发光、拟物、重阴影或卡片套卡片（包括弹窗/浮窗内部再套带框子盒与多层横线）。
- 不在悬浮窗或工具栏里用大段文字替代一目了然的图标按钮。
- 不在导航选中项左侧加竖条指示器，不在设置项 `Row` 标签文字前加装饰图标。
- 不在同类操作按钮中部分加图标、部分不加图标。
- 不在同一页面同时播放多个演示动画，不堆砌无信息增量的长段小字说明。
