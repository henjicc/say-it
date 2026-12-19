## 本地模型包（离线识别 / 听写整理 / OCR）

模型包只发布一次，链接长期有效，**不随应用版本更新**。已经装过的用户升级应用后无需重新下载。

| 模型包 | 用途 | 大小 | 下载 |
| --- | --- | --- | --- |
| SenseVoice Small INT8 | 本地语音识别（整句听写、录音转写，多语种） | 227 MB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.sherpa-sensevoice-small/official.sherpa-sensevoice-small-1.0.2-manifest.sayit) |
| Fun-ASR-Nano CTC INT8 | 本地语音识别（整句听写，中文效果好） | 253 MB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.sherpa-funasr-nano-ctc/official.sherpa-funasr-nano-ctc-1.0.2-manifest.sayit) |
| Paraformer Online INT8 | 本地语音识别（实时流式，中英双语） | 226 MB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.sherpa-paraformer-online/official.sherpa-paraformer-online-1.0.1-manifest.sayit) |
| Qwen3-ASR-0.6B | 本地语音识别（整句听写、录音转写，自带标点，有显卡时更快） | 616 MB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.transcribe-qwen3-asr-0.6b/official.transcribe-qwen3-asr-0.6b-1.0.0-manifest.sayit) |
| Qwen3-ASR-1.7B | 本地语音识别（整句听写、录音转写，自带标点，准确率更高，建议有显卡） | 1.41 GB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.transcribe-qwen3-asr-1.7b/official.transcribe-qwen3-asr-1.7b-1.0.0-manifest.sayit) |
| Cohere Transcribe 2 | 本地语音识别（14 语种整句听写与高精度录音转写，自带标点、去口水词与 10ms 逐字时间，支持字幕与文稿对齐） | 1.55 GB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.transcribe-cohere-2.0/official.transcribe-cohere-2.0-1.0.0-manifest.sayit) |
| Cohere Transcribe 2 Nano | 本地轻量语音识别（14 语种，纯处理器也流畅，自带标点、去口水词与 10ms 逐字时间，支持字幕与文稿对齐） | 504 MB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.transcribe-cohere-2.0-nano/official.transcribe-cohere-2.0-nano-1.0.0-manifest.sayit) |
| SayIt-Polish 1.7B（轻量） | 本地听写整理与多任务（去口误、补标点、选区改写/翻译/查词，速度极快，建议 4 GB+ 显存） | 1.17 GB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.llama-polish-1.7b/official.llama-polish-1.7b-2.2.0-manifest.sayit) |
| SayIt-Polish 4B（均衡） | 本地听写整理与多任务（去口误、同音纠错、长段重组与选区改写翻译更稳，推荐首选，建议 6 GB+ 显存） | 2.52 GB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.llama-polish-4b/official.llama-polish-4b-2.2.0-manifest.sayit) |
| SayIt-Polish 9B（旗舰） | 旗舰级本地听写整理与多任务（复杂改口、语境纠错与长文忠实度最高，建议 8 GB+ 显存） | 5.29 GB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.llama-polish-9b/official.llama-polish-9b-2.2.0-manifest.sayit) |
| CT-Transformer 中英标点 INT8 | 给本地语音识别的结果自动加标点 | 72 MB | [下载](https://modelscope.cn/models/henjicc/sayit-models/resolve/master/official.sherpa-ct-punct-zh-en/official.sherpa-ct-punct-zh-en-1.0.1-manifest.sayit) |
| PP-OCRv6 Tiny | 本地 OCR（屏幕取词、上下文识别） | 3 MB | 已随应用内置，无需安装模型包 |

**安装方式**：在「模型 → 本地模型」里直接点「下载」；也可以下载上表的 `-manifest.sayit` 清单包后双击，或在「模型 → 本地模型 → 安装 .sayit 包」中选择，安装后软件会自动按断点续传拉取并校验完整权重。装好后即可在模型下拉中选用；标点模型包不进下拉，装好后本地识别结果自动加标点。

**纯离线（无网络）环境**：上表链接为仅含元数据的 `-manifest.sayit` 清单包，不含模型权重。无法联网的电脑请先在联网电脑上完成模型下载，再将数据目录中的 `plugins` 与 `models` 文件夹拷贝到离线电脑的同路径下，点击「模型 → 本地模型 → 重新扫描」或重启软件即可使用。

权重下载完成后**完全离线运行**，不需要联网也不消耗 API 额度。
