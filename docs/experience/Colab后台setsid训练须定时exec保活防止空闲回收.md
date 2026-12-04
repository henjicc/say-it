# Colab 后台 setsid 训练须定时 exec 保活防止空闲回收

## 现象

通过 Colab CLI 创建 GPU 会话后，使用 `setsid python3 ... &` 将训练脚本放到后台脱钩运行。虽然 VM 内 GPU 利用率接近 100%、训练日志持续刷新，但在约 25–35 分钟未通过 `colab exec` 与该会话交互后，Colab 服务端仍会直接回收该 VM，本地 `colab status` 显示 `Pruned stale local session` / `No active sessions`。

## 根因

Google Colab 的空闲回收判定依据是 **Jupyter Kernel 的交互活跃状态（`IDLE` 持续时长）**，而非操作系统层面的 GPU/CPU 进程负载。

当通过 `colab exec` 执行 `setsid ... &` 启动后台进程时，该次执行命令在 1–2 秒内即返回，Jupyter Kernel 随即切回 `IDLE`。若此后超过约 30 分钟没有新的 `colab exec` 请求刷新内核活跃时间，即使后台训练仍在满载运行，也会被视作空闲会话强制回收。

## 正确做法

1. **启动后立即挂载定时保活**：每次通过 `setsid` 启动后台长任务后，立即通过定时任务每隔 **8–10 分钟** 对每个运行中的会话执行一次轻量 `colab exec` 巡检（例如读取状态 JSON、GPU 利用率与日志尾部），将内核 `Last Execution` 时间刷新在回收阈值之内。
2. **完结后立即停机**：巡检脚本一旦确认任务 `DONE` 且最终权重/评测产物已同步至远端仓库，立即执行 `colab stop -s <session>` 释放实例，避免训练结束后空耗 compute units。
3. **关键产物增量同步**：训练中按固定步数将进度与最终权重同步至私有仓库，避免突发断连或服务端 `503` 波动导致前期训练进度无法核查。
