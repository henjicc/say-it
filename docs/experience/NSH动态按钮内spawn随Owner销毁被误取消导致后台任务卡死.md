# NSH 动态按钮内 `spawn` 随局部 `Owner` 销毁被误取消导致后台任务卡死

## 现象

在原生版（`nsh-core`）中点击位于 `dynamic(...)` 内的操作按钮（例如「生成字幕」「开始转写」「生成会议纪要」「检查更新」「下载/卸载模型」「重新转写」「关闭弹窗并导出」等）：

1. 按钮点击回调同步把状态信号切为进行中（如 `file_busy.set(Some(page))`、`summary_busy.set(true)`、`modal.set(None)`）；
2. 回调内直接调用 `nsh_core::prelude::spawn(async move { ... })` 启动转发协程、异步落盘日志或文件保存对话框；
3. 随后界面一直停在「正在生成字幕…」之类的加载态，后台工作线程已退出或写入失败，诊断日志一条也没落盘。

## 根因

在 `nsh-core` 中：

- 元素的事件处理器（如 `on_press`）是在**渲染该按钮的响应式 `Owner` 作用域**下执行的（`self.owner.scope(...)`）；
- `nsh_core::prelude::spawn(future)` 会将取消清理回调（`removable_cleanup(move || handle.cancel())`）绑定到 `Owner::current()`；
- 当按钮回调修改了让外层 `dynamic(...)` 重建的信号（如「生成字幕」切换为「取消生成」，或关闭弹窗）时，旧按钮对应的子 `Owner` 会在本轮 flush 立即 `dispose()`，从而把该回调里用裸 `spawn(...)` 启动的异步任务一并取消（甚至在首次 poll 之前就被 drop）。

因此，像 `file_rx -> main_tx` 转发协程或 `record_diag` 落盘任务刚创建就被取消：
- 工作线程第一次通过 `file_tx.send(...)` 发送进度或结果时通道接收端已被 drop，结果永久丢失；
- `file_busy` 永远不会清零，页面永久停留在加载动画。

## 解决方案

1. **在长期存活的根状态对象上捕获根 `Owner`**（与 `broadcast::Output` 保持一致）：
   - 在 `Studio::new`、`packs::Manager::new`、`plugins::Manager::new`、`ImeRuntime::new` 中捕获 `owner: nsh_core::element::Owner::current()`；
   - 提供 `Studio::spawn_app(...)` / `Manager::spawn_root(...)`，内部通过 `self.owner.run(|| spawn(future))` 在工作台根作用域下启动异步任务；
   - `nsh-core` 的 `spawn` 会在任务结束时通过 `Release::drop` 自动从 `Owner` 移除清理项，长期根 `Owner` 不会泄漏内存。
2. **区分任务生命周期归属**：
   - **随视图销毁自动取消的任务**（如动画节拍、局部弹窗测量、组件内轮询、局部防抖）继续使用裸 `spawn(...)`；
   - **跨按钮重建/跨弹窗关闭/跨页面切换的业务任务**（文件识别、对齐、纪要、诊断日志、更新下载、模型与插件管理、历史回放与重转、文件选择与导出、数据迁移与重置等）统一使用 `s.spawn_app(...)` 或对应管理器的 `spawn_root(...)`。
3. **补充回归测试**：
   - 在 `state::tests::spawn_app_survives_immediate_disposal_of_nested_dynamic_owner` 中模拟嵌套子 `Owner` 内同时触发 `s.spawn_app(...)` 与裸 `spawn(...)` 并立即 `dispose()` 子 `Owner`，断言 `spawn_app` 任务正常完成而裸 `spawn` 被取消。

## 补充排查要点

- 日后在任何 `on_press` / 弹窗动作 / 状态切换方法里写 `spawn(async move { ... })` 前，先问一句：**“这个回调会不会导致触发它的按钮/弹窗/列表项立刻重建或卸载？”** 只要可能，必须用 `s.spawn_app(...)` 或管理器的 `spawn_root(...)`，禁止裸 `spawn(...)`。
