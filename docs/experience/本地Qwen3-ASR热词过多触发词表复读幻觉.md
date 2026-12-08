# 本地 Qwen3-ASR 热词过多触发词表复读幻觉

## 现象

使用本地小参数自回归识别模型（如 `Qwen3-ASR-0.6B`）进行短句提问、停顿续说或语音助手听写时，若同时注入用户全局热词、屏幕 OCR 动态热词与跨段滚动上文（`rolling_context`），模型偶发完全忽略当前短语音，直接按注入顺序把整串 `vocabulary` 原样复读输出（例如 `AlphaOS Agent 工具箱 Artifacts ...`），甚至在热词串后面紧接着把 80 字的 `rolling_context` 整段背出来。若下游接语音助手或润色模型，后者会误以为这是用户亲口说出的专有名词而原样保留或误读。

## 根因

1. `transcribe.cpp` 将 `RunOptions::vocabulary` 与 `RunOptions::prompt`（含跨段 `rolling_context`）作为解码上下文前置条件注入，0.6B 级自回归解码器在短句、犹豫停顿或静音边沿容易锁死在上下文上并整段照抄输出。
2. 仅靠“热词占整段输出 >= 75%”的单一比例阈值存在漏判：当模型把热词表与紧随其后的大段 `rolling_context` 一并背出时，后面的几十个中文上文字会把热词占比稀释到 ~20%，绕过拦截。
3. `rolling_context` 按固定字符数硬截断时会从词语中间切开（产生残词开头），更容易诱发小模型接着上文续背。
4. 屏幕 OCR 动态热词原先英文上限较高（14 个），且窗口边缘裁切出的双辅音开头残片也会进入词表，进一步放大词表噪声。

## 正确做法

1. **输出侧复合 Prompt 复读检测 + 自动清空上下文重试**（`src-tauri/src/providers/local_asr/transcribe.rs`）：
   - 用 `detect_prompt_echo` 同时检查热词复读与滚动上文复读：
     - **热词复读**（`is_vocabulary_echo`）：除“几乎全由热词组成”和“按序命中 >= 4 个且占比 >= 75%”外，增加**局部高密度按序倾泻规则**——连续按注入顺序命中 `>= 5` 个热词且区间内非词表实词极少（最多 2 个残片/汉字）时直接命中，不受后续文本稀释影响。
     - **滚动上文复读**（`is_rolling_context_echo`）：去除空白与标点后计算与 `rolling_context` 的最长公共子串，若原样照抄 `>= 18` 字，或照抄 `>= 12` 字且占整段输出一半以上，直接判定为上文复读。
   - 命中后记录诊断事件 `localAsr.vocabEchoRetry`（含 `reason`），立即清空 `vocabulary` 与 `prompt` 对同一段音频重跑一次——真实口述可被正常救回，纯静音/噪声则直接归空。
   - 检测规则严格区分正常口语（实词间隔、短名词复用 `< 12` 字）与 Prompt 泄露，避免误伤正常识别；即便极端情况触发重试，也只是无偏置重跑真实音频而非丢弃语音。
2. **滚动上文优先按子句边界截断**（`src-tauri/src/providers/local_asr/mod.rs`）：
   - `append_rolling_context` 截断超长历史时，若前 20 字内存在标点分隔符且剩余长度不低于窗口一半，则推进到分隔符之后，避免以半个残词作为上文开头。
3. **收紧屏幕动态热词配额并过滤边缘 OCR 残片**（`src-tauri/src/providers/local_asr/screen_vocab.rs`）：
   - 降低英文动态热词上限（`MAX_ENGLISH_TERMS = 10`），并在 `is_en_garbage` 中过滤纯小写双辅音开头的 OCR 左边缘截断残片。
