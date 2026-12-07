# 内置 AI 输入法选项 B：0.6B 输入法专精轻量模型方案

> **定位**：面向「说吧！」内置 AI 输入法 L2 语义增强层的专用超轻量本地模型（命名建议：`SayIt-IME-v1-0.6B`），严格聚焦**错拼音整句纠错**与**上下文同音词消歧 / 候选打分**两项高价值刚需，不做句末灰字续写；目标是在 ~400 MB 磁盘体积、~600 MB 显存占用与 `< 15 ms` GPU 重排延迟内，提供显著超越通用大尺寸润色模型的输入法打字体验。

---

## 一、背景与设计动机

首版输入法（见 [重要记录.md](重要记录.md) 记录 006）采用复用已常驻的 `SayIt-Polish` 润色模型（1.7B / 4B / 9B）驱动 L2 候选重排与 `Ctrl+Enter` 纠错，跑通了工程闭环，但也暴露出两类结构性瓶颈：

1. **吞吐与常驻门槛**：4B / 9B 模型单次重排或纠错耗时在几十到数百毫秒，且在核显或 4 GB 显存笔记本上难以长期常驻；
2. **任务分布错位**：
   - `SayIt-Polish` 是为听写口语整理和 7 大意图路由训练的，对键盘输入特有的**邻键误触（如 `shiuo→shuo`）、手速换位（如 `gne→eng`）、漏键/多键粘连**缺乏专门训练；
   - 在 `score()` 候选打分时，通用指令微调模型的输出分布偏尖锐或期望协议标签，导致真实同音难例（如「通过微调」+「变好 / 编号」、「预测」+「怪怪的 / 乖乖的」）的 logprob 区分度不稳定，有时难以跨过防抖重排阈值（`MIN_TOTAL_SCORE_MARGIN = 2.0 + 0.5 * slot`、`MIN_PER_CHAR_SCORE_MARGIN = 0.65`）。

因此，**选项 B** 规划一颗独立微调的 `0.6B` 输入法专精轻量模型，与现有 `sayit-llm` 推理引擎和输入法提示词协议无缝对齐。

---

## 二、基座模型选型与 `sayit-llm` 兼容性结论

### 2.1 候选基座对比

| 评估维度 | **`Qwen/Qwen3-0.6B`（主选推荐）** | `Qwen/Qwen2.5-0.5B-Instruct`（备选） |
| --- | --- | --- |
| 开源协议 | Apache-2.0（允许衍生微调与商用分发） | Apache-2.0 |
| 模型架构 | `Qwen3ForCausalLM`（`general.architecture = qwen3`，28 层，hidden 1024，16Q / 8KV GQA，词表 151,936） | `Qwen2ForCausalLM`（`qwen2`，24 层，hidden 896，14Q / 2KV GQA，词表 151,936） |
| `sayit-llm` 兼容性 | **100% 原生兼容**：`sayit-llm` 绑定 `llama-cpp-sys-2 0.1.161`，现网 `SayIt-Polish-v2.2-1.7B` 已采用同族 `qwen3` 架构实测稳定运行；标准 `convert_hf_to_gguf.py` 直转，**无 Qwen3.5 张量融合/MTP 兼容坑** | 兼容 `qwen2` 架构 |
| Prompt 模板兼容性 | **逐字节原生一致**：原生支持 `<|im_start|>` / `<|im_end|>` 与 `<think>\n\n</think>\n`，零适配摩擦 | 原生无 `<think>` 模板，直连现行 `ai_correction` / `ai_rerank` 模板存在轻微分布偏移 |
| 中文与拼音先验 | 36T 语料预训练，现代中文词汇、中英混排、代码术语与拼音感知明显更强 | 语料规模与现代中文长尾覆盖弱于 Qwen3 |
| 量化体积（imatrix） | **`Q4_K_M` ~400–430 MB**；`Q5_K_M` ~470–500 MB | `Q4_K_M` ~360–390 MB |
| 运行显存（ctx=2048） | ~550–680 MB VRAM | ~480–600 MB VRAM |
| 目标 GPU 延迟（Vulkan） | 单 token 前向 ~1.0–1.5 ms；命中前缀快照后 Top-5 `score()` **8–14 ms（P95 < 15 ms）**；整句纠错 **20–45 ms** | 单 token 前向 ~0.9–1.3 ms |

### 2.2 选型结论

- **正式选定 `Qwen/Qwen3-0.6B`** 作为【选项 B】唯一主攻基座；
- 量化主档采用 **领域分层 `imatrix` + `Q4_K_M`**（预计 ~410 MB），同步产出 `imatrix Q5_K_M`（预计 ~480 MB）做精度对照；若 `Q4_K_M` 与 `Q5_K_M` 在独立评测集上的核心指标差距 `< 0.5%`，则以 `Q4_K_M` 作为最终发布档，否则选用 `Q5_K_M`；
- 公开发布前必须执行 GGUF 元数据脱敏清洗（移除 `quantize.imatrix.file` / `quantize.imatrix.dataset` 并覆写 `general.name = SayIt-IME-v1-0.6B`），并经二进制扫描确认零本机路径泄露。

---

## 三、任务定义与生产协议对齐

严格聚焦两项高价值任务（不做句末灰字续写），并 **100% 对齐** 现有 `src-tauri/src/ime/ai_correction.rs`、`ai_rerank.rs` 与 `screen_context.rs` 的精确 prompt 构造格式，确保模型产出后可直接挂入 `sayit-llm` 验证，无需重构推理协议。

### 3.1 任务①：错拼音整句纠错（Correction）

#### 输入格式（与 `ai_correction.rs::build_correction_prompt` 逐字节一致）

- **有屏幕上下文（约占 55%）**：
  ```text
  <|im_start|>system
  你是中文输入法上下文语言模型，参考屏幕内容精准预测用户输入。<|im_end|>
  <|im_start|>user
  <screen>
  {脱敏屏幕摘要}
  </screen>
  请结合屏幕内容修正下面输入法候选词中的同音字或错拼（只输出修正后的中文，不要扩写）：
  上文：{光标前已上屏文本}          （可选，非空时出现）
  候选：{Rime Top-3 候选，以 " / " 连接}  （可选，非空时出现）
  拼音：{原始带错拼音串}
  <|im_end|>
  <|im_start|>assistant
  <think>

  </think>
  ```
- **无屏幕上下文（约占 45%）**：
  ```text
  <|im_start|>system
  你是中文输入法错拼与同音字纠错助手，只输出纠正后的最终中文整句，不要解释。<|im_end|>
  <|im_start|>user
  请结合屏幕内容修正下面输入法候选词中的同音字或错拼（只输出修正后的中文，不要扩写）：
  上文：{光标前已上屏文本}
  候选：{Rime Top-3 候选，以 " / " 连接}
  拼音：{原始带错拼音串}
  <|im_end|>
  <|im_start|>assistant
  <think>

  </think>
  ```

#### 输出约束（铁律）

- 紧跟 `<think>\n\n</think>\n` 后直接输出最终中文词句并立即 `<|im_end|>`；
- **严格等长**：输出汉字（及合理中英混排短词）必须与用户原本想输入的拼音音节逐一对应，**绝不扩写、绝不补后半句、绝不改口语为书面语、绝不输出解释或引号、绝不回显原始拼音**；
- 无 `<dictate>` 等语音意图标签（仅纯中文结果）。

#### 错拼类型覆盖（6 大子类）

| 子类 | 占比 | 典型示例 | 核心学习目标 |
| --- | ---: | --- | --- |
| `typo_neighbor`（邻键误触） | 22% | `shiuo→说`, `wio→我`, `xiexir→谢谢`, `zhegr→这个` | 学会 QWERTY 键盘相邻键容错还原 |
| `typo_transpose`（手速字母换位） | 20% | `gne→eng`, `shne→shen`, `xain→xian`, `jsui→jiushi` | 还原快打时的字母前后颠倒 |
| `typo_drop_dup`（漏键/多键/连打粘连） | 20% | `woxang→我想`, `shii→是`, `bueyi→不可以`, `zhemee→这么` | 处理吞字母、双击粘键与不规则切分 |
| `typo_fuzzy_dialect`（模糊音/前后鼻音/平翘舌） | 12% | `renzhen→renzheng`, `shijian→sijian`, `nuli→luli` | 结合语境纠正平翘舌、前后鼻音、`n/l` 混拼 |
| `typo_homophone_ctx`（同音歧义与屏幕专词） | 18% | 拼音基本合法但 Rime 首位错成同音词，需结合上文或 `<screen>` 纠正（专词/人名/术语） | 学会结合 `<screen>` 与上文替换错同音字 |
| `typo_clean_identity`（反过度纠错对照） | 8% | 拼音无错且 Rime 首选已准确（或仅轻度口语表达） | 原样确认正确候选，防止模型“为了改而改” |

### 3.2 任务②：上下文同音词消歧 / 候选打分（Rerank / Scoring）

#### 前缀格式（与 `ai_rerank.rs::build_rerank_prefix` 逐字节一致）

- **有前文 `prev`（约占 75%）**：
  ```text
  {head}已输入前文：{prev}<|im_end|>
  <|im_start|>assistant
  <think>

  </think>
  {prev}
  ```
- **句首无前文（约占 25%，依托 `<screen>` 或通用高频先验）**：
  - 兼容现行客户端格式（带 `<dictate>` 标记，占 15%）：
    ```text
    {head}请续写用户正在输入的词语。<|im_end|>
    <|im_start|>assistant
    <think>

    </think>
    <dictate>
    ```
  - 精简无标签句首格式（面向未来专用 IME 模型分支，占 10%）：
    ```text
    {head}请续写用户正在输入的词语。<|im_end|>
    <|im_start|>assistant
    <think>

    </think>
    ```
  其中 `{head}` 有屏幕时复用 `format_llm_screen_prefix(&summary)`，无屏幕时使用 `你是中文输入法上下文语言模型，参考上下文精准预测用户输入。` 系统提示。

#### 训练目标：SFT + 显式同音 Contrastive Logprob Margin Loss

`sayit-llm` 的 `score()` 精确计算候选词完整串的对数概率：

$$S(c \mid x) = \sum_{t=1}^{|c|} \log P_\theta(c_t \mid x, c_{<t})$$

并在 `ai_rerank.rs` 中要求胜出候选满足：
- 总分差 $\Delta S = S(c^+) - S(c_{\text{base}}) \ge 2.0 + 0.5 \times \text{slot}$；
- 字均分差 $\Delta S / L \ge 0.65$。

若仅做常规 Next-Token SFT，0.6B 小模型虽然往往能把正例排在负例前，但 logprob 差值可能停留在 `0.8 ~ 1.8`，无法有效触发客户端重排。因此我们在任务②引入**双目标联合训练**：

$$\mathcal{L} = \mathcal{L}_{\text{SFT}} + \lambda \cdot \mathcal{L}_{\text{margin}}$$

其中对每条同音对比样本 $(x, c^+, \{c^-_j\})$，对比损失定义为：

$$\mathcal{L}_{\text{margin}} = \frac{1}{K}\sum_{j=1}^{K} \max\!\Big(0,\; m(c^+) - \big(S(c^+ \mid x) - S(c^-_j \mid x)\big)\Big)$$

- 动态边距 $m(c^+) = \max(3.5,\; 0.9 \times \text{chars}(c^+))$：为客户端 `2.5~3.5` 的重排门槛留出合理裕度，同时通过上界截断（hinge loss）避免把概率推向病态极端；
- 叠加 35% **自然语境连续打字样本（`rerank_natural_lm`）** 与 **中性先验样本（`rerank_neutral_prior`）**，保护 0.6B 模型对普通汉语文本的平滑语言概率分布，防止在无歧义短词上发生过度偏移。

---

## 四、数据规模、配比与合成质检流水线

### 4.1 合规红线与合成架构

- **永久红线**：严格遵守项目合规规范，**严禁调用 Google Cloud / Vertex AI / AI Studio（Gemini API）或让 Antigravity 自身/子代理直接合成训练数据**；
- **合成与质检通道**：100% 通过本机 **Codex CLI** 执行：
  - **主力合成模型**：`gpt-6.2-sol`（`reasoning_effort="low"`，JSON Schema 强约束输出，单批 6~8 条，并发 4~5 路，内置限流与 30 分钟额度自动探测恢复）；
  - **跨代异构质检模型**：`gpt-6.1-terra`（`reasoning_effort="low"`），严禁“生成模型给自己把关”；
  - **确定性程序硬校验（先于 LLM 质检）**：
    1. 隐私扫描（零本机路径、零真实手机号/邮箱、零私有词库命中）；
    2. 纠错任务：基于 `pypinyin` 校验 `target` 的无调拼音与 `raw_pinyin` 的音节长度及归一化编辑距离（自动拦截幻觉扩写、截断丢字、完全不相关改写、拼音原样回显、Markdown/客套前缀）；
    3. 打分任务：校验 `positive` 与所有 `negatives` 互异、同字数且拼音同音/近音（确保负例是真实输入法竞争候选，而非无关随机词），并校验 `prev` 结尾不含 `positive` 泄漏。

### 4.2 全量数据配比规划（净目标 ~16,000 训 + ~1,000 独立评测）

| 模块 | 任务归属 | 净训练目标 | 独立评测目标 | 说明 |
| --- | --- | ---: | ---: | --- |
| `c1_typo_keyboard` | ① 纠错 | 4,000 | 200 | 邻键误触 + 换位 + 漏键/多键（覆盖短词与 5~20 字整句） |
| `c2_typo_fuzzy_ctx` | ① 纠错 | 2,500 | 150 | 模糊音混拼 + Rime 首位同音错词 + `<screen>` 专词纠错 |
| `c3_clean_identity` | ① 纠错 | 1,000 | 50 | 反过度纠错对照（确保不乱改、不扩写） |
| `r1_ctx_homophone` | ② 打分/对比 | 3,500 | 250 | 强上文同音难例（含高频生活/职场/技术/口语歧义对，如 变好/编号、怪怪的/乖乖的 等） |
| `r2_screen_disambig` | ② 打分/对比 | 2,000 | 150 | 依赖 `<screen>` 屏幕语境消歧（含句首 `prev=""` 与句中 `prev!=""`） |
| `r3_long_phrase_homophone` | ② 打分/对比 | 1,000 | 100 | 4~10 字同音整句/词组歧义对比 |
| `r4_natural_lm` | ② 打分 SFT | 2,000 | 100 | 多领域自然打字连续语料（保底语言模型校准，防遗忘与过度跳动） |
| **合计** | — | **16,000** | **1,000** | 按 `group` 严格隔离切分，零泄漏 |

> **分阶段执行策略**：
> - **Phase 0（试产验证）**：每类跑 1~2 批（总计 ~60–100 条），走完「Codex 合成 → 程序硬校验 → `gpt-6.1-terra` 跨代质检 → 数据打包 → 人工/脚本抽查」，确认保留率、格式与质量达标后再放量；
> - **Phase 1（MVP 4K 快验）**：先合成 ~4,000 训 + ~400 测跑通一次 Colab 全参 SFT + Contrastive Margin 微调 → 量化 GGUF → 在 `sayit-llm` 上实测准确率与延迟基线，验证收益后再扩至 16K 全量版。

---

## 五、Colab 微调、量化与离线验收方案

### 5.1 Colab 训练配置（复用成熟无头流水线）

- **工作目录**：所有脚本、中间数据、日志与权重一律位于 `.local-data/ime-ft/`（已 gitignore），不污染受跟踪源码目录；
- **训练方式**：`Qwen/Qwen3-0.6B` 仅 0.6B 参数，在 Colab 单张 L4 / A100 / H100 上即可轻松**全参数 BF16 微调**（无需 QLoRA），预计 4K 样本耗时 ~8–15 分钟，16K 样本耗时 ~25–45 分钟：
  - 优化器：`adamw_torch_fused`（或 `adamw_8bit`），`lr = 3e-5`，cosine 衰减，warmup 5%，`effective_batch = 32`，`max_len = 1024`，`epochs = 2.0 ~ 2.5`；
  - 联合损失：`loss = sft_loss + 0.35 * contrastive_margin_loss`（同一 batch 内对带 `negatives` 的打分样本计算正负候选条件 logprob 边距损失）；
- **无头防回收与存储护栏**：
  - 严格沿用 `setsid` 启动 + **每 8 分钟 `colab exec` 巡检保活**，防止 Colab 空闲回收；
  - 训练完成的 BF16 权重与评测报告自动通过私有 HuggingFace 仓库或 `rclone` 免交互直写 Google Drive，校验完整性后立即 `colab stop` 释放 GPU 算力。

### 5.2 GGUF 转换、分层 `imatrix` 量化与脱敏

1. `convert_hf_to_gguf.py` 导出 BF16 GGUF（`general.architecture = qwen3`）；
2. 从训练集按模块分层抽样 ~240 条（纠错 120 + 打分 120）生成 `ime_imatrix_calib.txt`，运行 `llama-imatrix`（64 chunks，ctx=2048）；
3. `llama-quantize --imatrix` 生成 `SayIt-IME-v1-0.6B-Q4_K_M.gguf` 与 `Q5_K_M.gguf`；
4. `gguf_new_metadata.py` 清除 `quantize.imatrix.file` / `quantize.imatrix.dataset`，覆写 `general.name = SayIt-IME-v1-0.6B`，二进制审计确认零本机路径泄露。

### 5.3 独立评测基准与验收门槛（在 `sayit-llm` 实测）

所有指标在微调前（基座 `Qwen3-0.6B` 裸量化）与微调后（`SayIt-IME-v1-0.6B`）同机同 `sayit-llm` 实测对比：

| 评测维度 | 核心指标 | MVP (4K) 门槛 | 正式版 (16K) 门槛 |
| --- | --- | ---: | ---: |
| 错拼纠错（Eval Correction） | 整句精确匹配率（Exact Match） | ≥ 82% | ≥ 90% |
| 错拼纠错 | 字符级准确度（Char Acc） | ≥ 93% | ≥ 97% |
| 错拼纠错 | 严守边界（零扩写、零回显拼音、零解释前缀） | ≥ 99% | ≥ 99.5% |
| 错拼纠错 | 反过度纠错保留率（`c3_clean_identity`） | ≥ 95% | ≥ 98% |
| 同音消歧（Eval Rerank） | `score()` Top-1 准确率 | ≥ 88% | ≥ 94% |
| 同音消歧 | 有效触发重排率（跨越客户端 `>= 2.5` & 字均 `>= 0.65` 阈值） | ≥ 75% | ≥ 86% |
| 通用稳定性 | 中性/常规候选误翻转率（False Flip Rate） | ≤ 3% | ≤ 1.5% |
| 运行性能（Vulkan GPU） | 命中前缀快照 Top-5 `score()` P95 延迟 | < 18 ms | **< 15 ms** |
| 运行性能（Vulkan GPU） | 错拼整句纠错 P95 延迟（8~15 字） | < 60 ms | **< 45 ms** |
| 模型体积与显存 | GGUF 文件大小 / 常驻显存 | ≤ 500 MB / ≤ 800 MB | **~410 MB / ≤ 700 MB** |

---

## 六、工作目录与脚本清单（本地不入库）

全部数据、脚本与训练产物统一落在 `.local-data/ime-ft/`：

```text
.local-data/ime-ft/
├── scripts/
│   ├── ime_common.py           # Codex CLI 封装、隐私扫描、pypinyin 硬校验、生产协议 prompt 构造
│   ├── synth_ime_data.py       # 7 大模块 Codex (gpt-6.2-sol) 断点续跑数据合成器
│   ├── qc_ime_data.py          # gpt-6.1-terra 跨代异构独立质检器
│   ├── build_ime_dataset.py    # 按 group 零泄漏划分训练/独立评测集 + 生成 imatrix 校准语料
│   ├── colab_train_ime.py      # Colab BF16 全参微调（SFT + 同音 Contrastive Margin Loss）
│   ├── run_colab_ime.py        # 打包校验、私有仓库同步、Colab GPU 拉起与 setsid 启动
│   ├── watch_colab_ime.py      # 8 分钟 exec 保活巡检、结果拉回与完结自动 stop
│   ├── quant_ime.py            # GGUF 转换、分层 imatrix 量化与隐私元数据脱敏审计
│   └── eval_sayit_llm_ime.py   # 真实 sayit-llm sidecar 纠错 + score() 重排与 P95 延迟基准评测
├── schemas/                    # Codex CLI JSON Output Schemas
├── raw/                        # 各模块原始合成 JSONL
├── qc/                         # 跨代质检结果 JSONL
├── data/                       # 打包后的 train / eval / calib 文件与质检报告
├── models/                     # 拉回的 BF16 模型目录
├── gguf/                       # 量化脱敏后的 GGUF 与 SHA256SUMS
└── results/                    # 评测报告与延迟对比明细
```
