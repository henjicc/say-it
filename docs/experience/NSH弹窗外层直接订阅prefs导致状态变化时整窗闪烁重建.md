# NSH 弹窗外层直接订阅 `prefs` 导致状态变化时整窗闪烁重建

## 现象

在原生版（`native` / NSH）中，打开「检查更新」弹窗更新插件（或其他在弹窗内修改设置的场景）时，更新完成后窗口从更新列表切到「全部已是最新版本」的瞬间，整个弹窗会突然消失再重新淡入弹出，出现明显闪烁。

## 根因

`s.prefs` 是一个包含全部设置的单一 `Signal<Prefs>`。主工作区已经通过 `computed` Memo 拆出了 `locale` / `palette` / `glass`，但挂载在主树之外的弹窗与角标层（`dialog`、`system_alert_modal`、`shortcut_conflict_overlay`、`pro_mode_tip`、`corner_static_cards`、`corner_toast_overlay`）仍在外层 `dynamic(move || ...)` 中直接调用 `s.prefs.with(|p| ...)` 读取语言、配色与毛玻璃开关。

当任意业务字段写入 `s.prefs`（例如插件更新落盘、忽略更新、开关切换）时，外层 `dynamic` 会把整层 overlay 销毁并重建，导致：

1. 弹窗内部的 `scrim` / `phase` / `scale` / `offset` 动画值重新从 `0.0` 初始化并重放 180ms 淡入动画，视觉上表现为「消失一下再闪出来」；
2. 弹窗内部局部变量（如滚动位置、临时 `signal`）被一并清空。

同源问题还包括 `dialog` 外层直接读取 `s.plugins.pending.with(...)` 判定插件弹窗类型，而非按布尔结果 `computed` 去重。

## 正确做法

1. 凡是放在外层 `dynamic` 里的外观/显示条件，必须先在 `dynamic` 外部用 `computed` 提取最小可比较快照（如 `overlay_appearance(s)` 返回 `(Locale, Colors, dark, glass)`），只让实际外观变化触发重建，绝不在外层 `dynamic` 直接 `s.prefs.with(...)`。
2. 对带入场动画的弹窗层，同时用 `stored` 记录上一次已打开的弹窗标识；当仅因主题/语言切换导致同弹窗重建时，将动画初值直接设为 `1.0`，避免重放淡入动画。
