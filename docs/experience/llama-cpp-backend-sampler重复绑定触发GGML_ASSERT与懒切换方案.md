# llama.cpp backend sampler 重复绑定触发 GGML_ASSERT 与懒切换方案

## 问题背景

在本地推理进程 `sayit-llm` 中，听写润色走 GPU backend sampler 快速采样（`run`），而输入法候选语义重排需要读取完整词表 logits 计算各候选平均 token logprob（`score`）。当开启 backend sampler 时，`llama_get_logits_ith` 无法读取未裁剪词表的完整概率分布，因此进入 `score` 时必须先解绑 backend sampler，切回 `run` 时再重新绑定。

直接复现出两个关键底层约束（见 `llama.cpp` `llama-sampler.cpp` 与 `llama-context.cpp`）：

1. **同一 sampler 重复传入 `llama_set_sampler` 直接触发进程崩溃**：`llama_sampler_chain_backend_init` 内部存在硬断言 `GGML_ASSERT(chain->is_init == false)`。如果把先前已绑定过的 sampler 指针保留并在解绑后再次绑定，必然 abort 崩溃。
2. **每次真正增删 backend sampler 都会触发 `sched_need_reserve = true`**：如果每次 `score` 或每次 `run` 都在单次调用内反复 `attach`/`detach`，会频繁触发计算图重新 reserve，造成显著延迟抖动。
3. **共享前缀检查点被整段 prompt 覆写**：如果 `score` 用包含前文与 `assistant` 尾部的完整 prompt 覆盖窗口级 `ime_prefix_checkpoint`，同窗口下一次重排将失去前缀缓存命中；同理输入法侧 `run`（续写/纠错）若写入听写 `HEAD/BODY` 检查点会污染语音润色缓存。

## 根因与做法

1. **`sampler_attached: bool` 懒切换 + 重建全新 sampler**：
   - 在 `Engine` 中维护 `sampler_attached` 状态，不再在每次 `score` 结束后立刻恢复绑定；
   - `detach_backend_sampler()` 仅在首次进入 `score` 且 `sampler_attached == true` 时解绑并调用 `llama_sampler_free` 彻底释放旧 sampler；
   - `ensure_backend_sampler()` 仅在切回 `run` 且 `sampler_attached == false` 时构造全新未初始化（`is_init == false`）的 greedy sampler 再绑定；
   - 收益：连续听写 `run` 全程保持 `sampler_attached == true`（零切换、零 `sched_reserve`、吞吐零回归）；同窗口连续 `score` 全程保持 `sampler_attached == false`（零重复 `sched_reserve`）；仅在跨模式切换边界发生单次 reserve。
2. **只读共享屏幕前缀检查点 + 显式隔离听写缓存**：
   - `ScoreRequest` 显式拆分 `screenPrefix` 与上下文尾部；命中同窗口 `ime_prefix_checkpoint` 时按引用恢复状态，仅在局部 `eval_state` 增量计算尾部与候选 token，绝不覆写共享屏幕前缀快照；
   - `RunRequest` 增加 `ime: bool` 标记，输入法侧调用显式跳过听写 `HEAD/BODY` 检查点读写。

## 适用范围

所有在同一 `llama.cpp` 上下文中混用 GPU backend sampler（高速生成）与完整词表 logits 读取（打分/重排/受限解码）的本地推理服务。
