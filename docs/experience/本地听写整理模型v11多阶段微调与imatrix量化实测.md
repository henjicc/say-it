# 本地听写整理模型 v11 多阶段微调与 imatrix 量化实测

## 背景与目标

为桌面端离线听写整理场景训练一套兼顾**高忠实度（不乱改原意/不凭空造词）**、**强口语纠错（自我修正/重复句/同音错字）**与**低显存高吞吐**的小参数双模模型，覆盖不同显存档位（9B / 4B / 1.7B）。

## 核心训练方法与结论

1. **三阶段训练链路显著优于纯 SFT**：
   - 采用 `Dual-SFT（双模监督微调）→ Rubric-GRPO（规则与多维评分强化学习）→ Hard-Curriculum（高难真实样本课程精修）` 三阶段方案。
   - **双模统一在一个权重内**：通过 prompt / 模板切换 `Think-OFF`（极速零思考直出，适合短句与常规整理）与自适应微 `<think>` `Think-ON`（极简思考后输出，适合复杂自我修正、长段逻辑整理与排版）。
2. **双顶级模型盲评对比（9B / 4B / 1.7B）**：
   - **9B 冠军（`Think-OFF` / `Think-ON`）**：综合分稳居第一档（`Think-OFF` 7.56、`Think-ON` 7.49），在忠实度、纠错与真实长口语场景全面领先；`Think-ON` 在复杂分段排版上最强，`Think-OFF` 在常规中长口语最稳。
   - **4B 冠军（`Think-ON`）**：综合分 7.45，开启微 `<think>` 后大幅缩小与 9B 的差距（在真实高难口语样本上比 `4B Think-OFF` 高约 +0.53 分），适合 4 GB 级显存设备。
   - **1.7B 冠军**：综合分约 6.51，受参数容量限制，定位为核显/低配机器的极速轻量档。

## 领域校准 `imatrix` GGUF 实测（Vulkan GPU）

使用与听写整理同分布的领域校准文本生成 `imatrix` 重要性矩阵后再做量化，同体积下能显著保住纠错与忠实度表现。实测各档位对比：

| 模型与量化档位 | 文件体积 | 实测额外显存占用 | 生成速度 | 定位与结论 |
| --- | ---: | ---: | ---: | --- |
| `9B imatrix Q5_K_M` | 6.02 GB | ~5.97 GB | ~113 tok/s | 质量与 `Q4_K_M` 基本持平，性价比不如 `Q4_K_M` |
| `9B imatrix Q4_K_M` | 5.24 GB | ~5.16 GB | ~117 tok/s | **高配满血冠军**：8 GB+ 显存首选 |
| `9B imatrix Q3_K_M` | 4.31 GB | ~4.31 GB | ~145 tok/s | **黄金甜点档**：显存省近 0.9 GB、提速 ~24%，核心纠错指标几乎无损 |
| `9B imatrix IQ3_M` | 4.11 GB | ~4.16 GB | ~145 tok/s | 与 `Q3_K_M` 接近，可作备选 |
| `9B imatrix IQ3_XXS` | 3.67 GB | ~3.79 GB | ~155 tok/s | **质量断崖下限**：开始出现明显退化，不建议发布 |
| `4B imatrix Q5_K_M` | 2.86 GB | ~3.28 GB | ~177 tok/s | 4B 高精档 |
| `4B imatrix Q4_K_M` | 2.52 GB | ~2.95 GB | ~196 tok/s | **轻显存甜点档**：4 GB 显存/低配独显首选 |

关键经验：
- **领域 `imatrix` 非常关键**：低比特（尤其是 `Q3_K_M` / `IQ3_M`）叠加领域校准矩阵后，9B `Q3_K_M` 的质量可以明显压过 4B 满血档，同时体积仅 4.31 GB。
- **不盲目追 `Q5_K_M` 或压到 `IQ3_XXS`**：`Q4_K_M` 与 `Q3_K_M` 已经覆盖了 9B 最好的两条性价比曲线。

## 模型命名、托管与免重复上传方案

1. **命名规范**：采用「系列 + 版本前置 + 参数量后置」格式（如 `SayIt-Polish-v1-9B` / `4B` / `1.7B`），模型卡中明确注明基于对应开源基座微调并遵守原许可协议（Apache-2.0）。
2. **避免大文件重复上传**：
   - 客户端模型清单仅要求 `catalog.json` 与轻量的 `*-manifest.sayit`（约 3 KB）放在官方目录仓库，清单内的 `download.url` 支持任意 HTTPS 直链。
   - `build_model_pack` 已调整为默认仅产出 `*-manifest.sayit`（仅在显式传 `--embedded` 时才打入大权重生成离线单包），权重文件可直接托管在独立开源模型仓库中由应用与开源社区共用。
3. **云端流转**：将完整 BF16 权重或已验证 GGUF 归档至云端后，后续在云端（如 Colab）完成量化及向 ModelScope / HuggingFace 的跨平台同步，彻底减少本地上行带宽消耗。
4. **GGUF 转换兼容与脱敏硬坑**：
   - **Qwen3.5 张量融合版本不兼容**：`sayit-llm` 当前绑定 `llama-cpp-sys-2 0.1.161`，要求 Qwen3.5 为未融合张量布局（`blk.*.ssm_alpha.weight` + `blk.*.ssm_beta.weight`，共 426 个张量）；更新的 `llama.cpp` 主干已将其融合为 `ssm_beta_alpha` / `attn_qkv_gate`（378 个张量），会导致客户端加载报 `tensor 'blk.0.ssm_beta.weight' not found`。在 `llama-cpp-sys-2` 升级前，云端或本地转换 Qwen3.5 必须固定使用兼容版本 `llama.cpp`（如 `669204e`）并按 `to_gguf.sh` 修正 `qwen35.block_count`、移除 `attention.recurrent_layers` 与 `nextn_predict_layers`，量化后务必用 `sayit-llm` 实测加载一次。
   - **`.imatrix` 路径泄露清洗**：`llama-quantize --imatrix` 会把 `imatrix.dataset` 里的本机绝对路径原样写入 GGUF 头部；公开发布前必须用 `gguf_new_metadata.py` 清除 `quantize.imatrix.file` / `quantize.imatrix.dataset` 并覆写 `general.name`，再用二进制扫描确认前 16 MB 零本机路径。
