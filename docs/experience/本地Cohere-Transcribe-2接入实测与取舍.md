# 本地 Cohere Transcribe 2 接入实测与取舍

2026-12 在 RTX 4090 + Ryzen 9 5900X 上，沿用与 `本地语音识别模型横向实测与取舍.md` 相同的 41 条真实听写录音（共 1290 秒，中文为主夹英文术语；24 条有云端 `seedasr` 参考，去标点逐字比较）对 `CohereLabs/cohere-transcribe-2.0`（2.1B `Q5_K_M`）与 `cohere-transcribe-2.0-nano`（456M `Q8_0`）进行实测，运行库为 `transcribe-cpp 0.6.0`（Vulkan / CPU）。

## 横向数据

| 模型 | 运行方式 | 字错率 | 速度（倍实时） | 5 秒 / 30 秒耗时 | 占用 | 标点 / 去口水词 | 10ms 词级时间 |
| --- | --- | ---: | ---: | --- | --- | --- | --- |
| Cohere 2.0 (2B Q5_K_M) | 显卡 Vulkan (`zh`) | 2.83% | 47.5～56.8 | 0.12～0.19 / 0.49～0.68 秒 | 显存 1.65 GB | 自带 + `clean` | 支持（开启 40.8×） |
| Cohere 2.0 (2B Q5_K_M) | 处理器 12 线程 | 2.86% | 9.1 | 0.59 / 3.34 秒 | 内存 1.88 GB | 自带 + `clean` | 支持 |
| Cohere 2.0 Nano (Q8_0) | 显卡 Vulkan (`zh`) | 4.17% | 75.3 | 0.06 / 0.32 秒 | 显存 552 MB | 自带 + `clean` | 支持（开启 56.0×） |
| Cohere 2.0 Nano (Q8_0) | 处理器 12 / 4 线程 | 4.14% | 18.4 / 14.0 | 0.36～0.39 / 1.73～2.32 秒 | 内存 800 MB | 自带 + `clean` | 支持 |
| Qwen3-ASR-1.7B Q5（参照） | 显卡 Vulkan / CPU 12 线程 | 3.02% | 78 / 4.4 | 0.13 / 0.4 秒（卡） | 显存 1.8 GB | 自带，无 `clean` | 不支持 |
| Qwen3-ASR-0.6B Q5（参照） | 显卡 Vulkan / CPU 12 线程 | 4.21% | 93 / 7.7 | — | 显存 1.0 GB / 内存 1.6 GB | 自带，无 `clean` | 不支持 |

- 2B `Q5_K_M` 在无热词加持下总字错率微弱反超 `Qwen3-ASR-1.7B`（2.83% 对 3.02%），纯处理器速度为后者的 2.1 倍；但**不支持热词与屏幕上下文 prompt**，因此与 `Qwen3-ASR-1.7B` 互补而非取代。
- Nano `Q8_0` 体积仅 503 MB，纯处理器 4 线程仍达 14.0× 实时、内存峰值 800 MB，自带标点、去口水词与 10ms 词级时间戳，在轻薄本与低显存档位全面优于 `Qwen3-ASR-0.6B`。

## 踩到的点与实现约束

- **`language=auto` 下中文/日文词级时间戳会粘连成整句。** Cohere 的对齐器仅在显式指定 `zh` / `ja` 时按 token 拆分无空格文本；传 `auto` 时按空格切词，整句中文会被合为 1 个超长 `Word`，无法支撑字幕拆句与文稿对齐。解决方式：实时听写保持 `auto`（省开销且全 14 语通用）；文件模式若在 `auto` 下检出含 ≥6 个连续汉字/假名的单个 `Word`，按文字语种自动以 `zh` 或 `ja` 补跑一次该句段，既保留 14 语种自动识别又稳定输出 10ms 逐字时间。
- **中文词级时间条目不含标点。** `cohere_v2` 在 `zh` 模式下 `Word.text` 不携带标点（标点仅在 `Transcript.text` 中）。`local_asr::words::words_from_timed_words` 需线性扫描完整文本将紧随其后的标点回挂到对应 `LocalWord.punctuation`，以与云端/sherpa 格式一致。
- **Nano 在显式 `zh` + 纯零静音下会产生复读幻觉。** 5 秒纯静音实测：`2B` 在 `zh` 与 `auto` 下均为空串；`Nano` 在 `auto` 下为空串，但在显式 `zh` 下会反复输出重复词直至触及 512 token 上限。因此加载期静音预热必须固定走 `language=None`（`auto`），模型包默认语言亦设为 `auto`，正常听写与文件转写由前置 Silero VAD 过滤纯静音。
- **默认风格取舍。** 2B 开启 `transcript_style=clean` 实测全部删减均命中口水词与卡壳重复，零误删正常实词。模型包默认：`realtimeTranscriptStyle = "clean"`（听写更干净），`fileTranscriptStyle = "verbatim"`（文件转写保留逐字稿便于与文稿对齐）。
- **引擎能力透传。** `plugin.rs` 投射 `supportsAlignmentTimestamps` 时，对 `transcribe-cpp` 引擎按 `modelPack.params.wordTimestamps == true` 放行，避免误放行不产出词级时间的 `Qwen3-ASR` 清单；运行时再由 `model.capabilities()` 与 `model.supports(Feature::...)` 精确探测。
