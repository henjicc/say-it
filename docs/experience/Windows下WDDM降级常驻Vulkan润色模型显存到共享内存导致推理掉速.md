# Windows 下 WDDM 降级常驻 Vulkan 润色模型显存到共享内存导致推理掉速

## 现象

24 GB 显存仍有十余 GB 空闲，且 `sayit-llm` 子进程并未退出或重新加载，但本地润色耗时突然从 `< 0.4 秒` 暴跌到 `2 ～ 14 秒`（生成速度从 200+ tok/s 跌至 10 ～ 20 tok/s），并在随后数十分钟内连续十余次听写后才阶梯式慢慢恢复。

## 原因

- `sayit-llm` 作为无窗口后台 Vulkan 子进程常驻，在系统其他进程产生瞬时显存波动或 WDDM 后台整理时，Windows WDDM 显存管理器会将部分 `DEVICE_LOCAL` 显存页降级换出（demote）到系统共享内存（`DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL`）。
- 实测同一进程被换出期间，专用显存从 ~3.6 GB 掉至 ~2.6 GB，共享内存从 ~178 MB 暴涨至 ~1.19 GB（合计不变）；每次推理前向都必须跨 PCIe 读写这 1 GB 权重/状态，且 WDDM 迁回极为保守，需反复访问多次才会重新升回专用显存。
- 仅看主进程的 DXGI `Budget - CurrentUsage` 无法感知子进程已被换出，因为整体空闲显存可能依然很宽裕。

## 做法

1. **进程内预防 + 零开销自检（`src-tauri/llm-engine`）**：
   - 加载完成并确认跑在独显后，在 `sayit-llm` 进程内通过 `IDXGIAdapter3::QueryVideoMemoryInfo` 读取自身 `LOCAL` / `NON_LOCAL` 占用作为基线；当剩余预算充裕（`>= 1 GiB`）时，调用 `SetVideoMemoryReservation` 在 `AvailableForReservation` 限额内申报工作集保留，降低被 WDDM 轻易降级的概率（析构时归零）。
   - 在每次 `run` 响应与新增轻量 `health` 指令中（`< 0.1 ms`，不触发 GPU 计算）检查是否发生换出（运行期 `non_local` 较基线涨 `>= 256 MB` 且 `local` 同步掉 `>= 256 MB`，或加载期即严重溢入共享内存 `>= 768 MB` 且占本地显存 1/4 以上）。
2. **宿主侧空闲防震荡自愈（双端 `model_residency.rs` / `residency.rs`）**：
   - 推理返回 `vramDemoted` 时仅置一次性加急标志并唤醒后台调度器，绝不阻塞当次听写上屏；平时空闲每 30 秒通过非阻塞 `health` 探针复核真实状态（WDDM 已自动迁回时立即清零标志）。
   - 确认换出后，将旧子进程当前仍占用的 `gpuLocalUsedMb` **加回**系统空闲显存再校验 `can_fit`（否则 8 GB / 12 GB 独显即使空闲也会被误拦），并配合 120 秒自愈冷却、`apply_lock` / `generation` / 挂起标志复查，确认安全且无卸载/迁移竞态后再静默结束并重建 `sayit-llm` 子进程。
3. **开发运行脚本同步最新 `sayit-llm.exe`**：
   - `native/run.ps1` 须以当前检出/worktree 根目录运行 `scripts/build-llm-engine.mjs`，并优先从当前检出的 `src-tauri/binaries/` 同步 release 版 `sayit-llm.exe`，避免长期复用 `target/debug` 里的过期二进制而漏掉着色器预热等优化。
