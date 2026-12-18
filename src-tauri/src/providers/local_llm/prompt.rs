pub(crate) const SYSTEM_PROMPT: &str =
    "你是听写整理引擎：把语音识别的口述原文整理成用户真正想输出的文本，只输出整理结果。";
/// v12 固定零思考协议（强制意图或显式 `<task>` 模式）：闭合空思考后单换行紧接输出标签。
pub(crate) const V12_FORCED_TAIL: &str =
    "</text><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n";
/// v12 `<transcript>` 类显式任务（字幕优化、纪要总结）的零思考收尾。
pub(crate) const V12_TRANSCRIPT_TAIL: &str =
    "\n</transcript><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n";
/// 热词数量上限，训练样本里最多几十个。
pub(crate) const MAX_HOTWORDS: usize = 48;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PolishInput {
    /// 训练时用的场景标签，见 `scene_tag`。
    pub(crate) scene: &'static str,
    /// 整理程度的标记：`light`、`high`；中档为空，提示词里不出现这一行。
    pub(crate) level: &'static str,
    /// 用户的热词，用来还原被听错的词。
    pub(crate) hotwords: Vec<String>,
    /// 用户在「热词与上下文」里写的全局上下文，没有时为空。
    pub(crate) note: String,
    /// 听写时屏幕上的文字，没有时为空。模型只拿它辨认专有名词的写法。
    pub(crate) screen: String,
    /// 模型包支持意图标签时才有，见 `IntentInput`。
    pub(crate) intent: Option<IntentInput>,
    pub(crate) text: String,
}

/// 意图分发要的三项输入（`docs/task/本地模型多任务微调/01-训练数据规范.md`），按下快捷键时就确定。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IntentInput {
    /// 焦点是不是输入框；不是时提示词里写 `<editable>no</editable>`。
    pub(crate) editable: bool,
    /// 选中的文字，没有时为空。
    pub(crate) selection: String,
    /// 中文内容默认译成的语言，用训练时的中文名（英文、日文……）。
    pub(crate) target_lang: &'static str,
    /// 给出时把这个标签接在提示词末尾，模型从标签之后续写，不再自己判断意图。
    /// 没开自动识别意图时固定为听写；快捷键已经指定了要做什么时为对应的意图。
    pub(crate) forced: Option<Intent>,
}

/// 模型在输出开头给出的意图标签。不支持意图的模型包一律是听写。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Intent {
    Dictate,
    Edit,
    Translate,
    Define,
    Ask,
}

pub(crate) const INTENT_TAGS: [(Intent, &str); 5] = [
    (Intent::Dictate, "<dictate>"),
    (Intent::Edit, "<edit>"),
    (Intent::Translate, "<translate>"),
    (Intent::Define, "<define>"),
    (Intent::Ask, "<ask>"),
];

impl Intent {
    pub(crate) fn tag(self) -> &'static str {
        INTENT_TAGS
            .iter()
            .find(|(intent, _)| *intent == self)
            .map(|(_, tag)| *tag)
            .expect("每个意图都有标签")
    }
}

/// 一次整理的结果。`text` 已去掉标签；只给出标签、要交云端执行时为空。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Polished {
    pub(crate) intent: Intent,
    pub(crate) text: String,
}

/// 把客户端常用语言代码映射到 v12 训练时的中文语言名；未知值保持原样。
pub(crate) fn task_lang_name(code: &str) -> &str {
    match code.trim() {
        "" | "auto" => "auto",
        "zh" | "zh-CN" | "zh-TW" | "zh-Hans" | "zh-Hant" => "中文",
        "en" | "en-US" | "en-GB" => "英文",
        "ja" | "ja-JP" => "日文",
        "ko" | "ko-KR" => "韩文",
        "fr" | "fr-FR" => "法文",
        "de" | "de-DE" => "德文",
        "es" | "es-ES" => "西班牙文",
        other => other,
    }
}

pub(crate) fn subtitle_optimize_prompt(
    chunk: &str,
    hotwords: &[String],
    max_width: usize,
    strip_punctuation: bool,
) -> (String, String, String) {
    let mut head = format!(
        "<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n\
         <task>subtitle_optimize</task>\n\
         <max_width>{}</max_width>\n\
         <strip_punctuation>{}</strip_punctuation>\n",
        max_width.clamp(12, 36),
        if strip_punctuation { "yes" } else { "no" },
    );
    let kept: Vec<&str> = hotwords
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .take(MAX_HOTWORDS)
        .collect();
    if !kept.is_empty() {
        head.push_str(&format!("<hotwords>{}</hotwords>\n", plain(&kept.join("、"))));
    }
    head.push_str("<transcript>\n");
    let body = plain(chunk.trim());
    let tail = format!("{V12_TRANSCRIPT_TAIL}<subtitle>");
    (head, body, tail)
}

pub(crate) fn subtitle_translate_prompt(
    text: &str,
    source_lang: &str,
    target_lang: &str,
) -> (String, String, String) {
    let head = format!(
        "<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n\
         <task>subtitle_translate</task>\n\
         <source_lang>{}</source_lang>\n\
         <target_lang>{}</target_lang>\n\
         <text>",
        task_lang_name(source_lang),
        task_lang_name(target_lang),
    );
    let body = plain(text.trim());
    let tail = format!("{V12_FORCED_TAIL}<translate>");
    (head, body, tail)
}

pub(crate) fn summarize_prompt(
    transcript: &str,
    hotwords: &[String],
    style: &str,
) -> (String, String, String) {
    let style = match style.trim() {
        "brief" | "action_items" | "meeting_notes" => style.trim(),
        _ => "meeting_notes",
    };
    let mut head = format!(
        "<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n\
         <task>summarize</task>\n\
         <style>{style}</style>\n",
    );
    let kept: Vec<&str> = hotwords
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .take(MAX_HOTWORDS)
        .collect();
    if !kept.is_empty() {
        head.push_str(&format!(
            "<hotwords>{}</hotwords>\n",
            plain(&kept.join("、"))
        ));
    }
    head.push_str("<transcript>\n");
    let body = plain(transcript.trim());
    let tail = format!("{V12_TRANSCRIPT_TAIL}<summarize>");
    (head, body, tail)
}

/// 模型把 `<|...|>` 当控制符解析，听写文本和屏幕文字里出现的要拆开。
pub(crate) fn plain(text: &str) -> String {
    text.replace("<|", "< |")
}

impl PolishInput {
    /// 提示词分成三段：听写开始时就确定的、随口述增长的、收尾的。推理进程在前两段的末尾各留一个检查点。
    pub(crate) fn prompt(&self) -> (String, String) {
        let mut head = format!(
            "<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n<scene>{}</scene>\n",
            self.scene
        );
        if !self.level.is_empty() {
            head.push_str(&format!("<level>{}</level>\n", self.level));
        }
        if !self.hotwords.is_empty() {
            head.push_str(&format!(
                "<hotwords>{}</hotwords>\n",
                plain(&self.hotwords.join("、"))
            ));
        }
        if !self.note.is_empty() {
            head.push_str(&format!("<context>{}</context>\n", plain(&self.note)));
        }
        if !self.screen.is_empty() {
            head.push_str(&format!("<screen>\n{}\n</screen>\n", plain(&self.screen)));
        }
        if let Some(intent) = &self.intent {
            if !intent.editable {
                head.push_str("<editable>no</editable>\n");
            }
            if !intent.selection.is_empty() {
                head.push_str(&format!(
                    "<selection>{}</selection>\n",
                    plain(&intent.selection)
                ));
            }
            head.push_str(&format!(
                "<target_lang>{}</target_lang>\n",
                intent.target_lang
            ));
        }
        head.push_str("<text>");
        (head, plain(&self.text))
    }
}
