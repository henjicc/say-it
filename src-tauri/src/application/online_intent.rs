use super::Intent;

/// 在线意图路由时带入提示词的选区预览上限：足够判断意图，同时控制 token 开销；
/// 真正执行编辑/翻译时会由助手链路拿到完整未截断的选区。
const ONLINE_SELECTION_PREVIEW_CHARS: usize = 500;
const ONLINE_SELECTION_PREVIEW_HEAD_CHARS: usize = 350;
const ONLINE_SELECTION_PREVIEW_TAIL_CHARS: usize = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct OnlineIntentAllowlist {
    pub(super) edit: bool,
    pub(super) translate: bool,
    pub(super) define: bool,
    pub(super) ask: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum OnlineIntentPlan {
    /// 裁剪后只剩听写，直接走普通润色，不追加意图提示词。
    PlainDictation,
    /// 当前上下文与权限只剩唯一合法意图（如焦点不可输入、无选区且允许 ask），直接派发。
    Direct(Intent),
    /// 需要由在线大模型在候选集合中判别意图。
    Classify {
        candidates: Vec<Intent>,
        editable: bool,
        fallback: Intent,
    },
}

/// 判断选中文本是否属于词级内容（单词、短语、缩写、成语），用于决定是否开放 `<define>` 候选。
fn is_word_level_selection(selection: &str) -> bool {
    let trimmed = selection.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return false;
    }
    if trimmed
        .chars()
        .any(|ch| matches!(ch, '。' | '！' | '？' | '!' | '?' | ';' | '；'))
    {
        return false;
    }
    let words = trimmed.split_whitespace().count();
    if words > 6 || (words >= 3 && trimmed.ends_with('.')) {
        return false;
    }
    let has_cjk = trimmed
        .chars()
        .any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
    let char_limit = if has_cjk { 16 } else { 48 };
    trimmed.chars().count() <= char_limit
}

/// 按当前焦点可编辑性、选区状态与用户开启的意图范围，裁剪在线模型的候选意图空间。
pub(super) fn plan_online_intent(
    editable: bool,
    selection: &str,
    allow: OnlineIntentAllowlist,
) -> OnlineIntentPlan {
    let selection = selection.trim();
    let has_selection = !selection.is_empty();
    let allow_define = allow.define && has_selection && is_word_level_selection(selection);

    if !editable && !has_selection {
        if allow.ask {
            return OnlineIntentPlan::Direct(Intent::Ask);
        }
        // 关闭自动唤起智能助手且无选区时，与本地模型一致按可输入处理，只保留口述翻译判断。
        return if allow.translate {
            OnlineIntentPlan::Classify {
                candidates: vec![Intent::Dictate, Intent::Translate],
                editable: true,
                fallback: Intent::Dictate,
            }
        } else {
            OnlineIntentPlan::PlainDictation
        };
    }

    if editable && !has_selection {
        return if allow.translate {
            OnlineIntentPlan::Classify {
                candidates: vec![Intent::Dictate, Intent::Translate],
                editable: true,
                fallback: Intent::Dictate,
            }
        } else {
            OnlineIntentPlan::PlainDictation
        };
    }

    if editable {
        let mut candidates = vec![Intent::Dictate];
        if allow.edit {
            candidates.push(Intent::Edit);
        }
        if allow.translate {
            candidates.push(Intent::Translate);
        }
        if allow_define {
            candidates.push(Intent::Define);
        }
        if allow.ask {
            candidates.push(Intent::Ask);
        }
        return if candidates.len() <= 1 {
            OnlineIntentPlan::PlainDictation
        } else {
            OnlineIntentPlan::Classify {
                candidates,
                editable: true,
                fallback: Intent::Dictate,
            }
        };
    }

    // 焦点不可输入且有选区：优先在允许的助手动作中判定；关闭 ask 时保留 Dictate 作为无指令兜底。
    let mut actions = Vec::new();
    if allow.edit {
        actions.push(Intent::Edit);
    }
    if allow.translate {
        actions.push(Intent::Translate);
    }
    if allow_define {
        actions.push(Intent::Define);
    }
    if allow.ask {
        actions.push(Intent::Ask);
    }
    if allow.ask {
        if actions.len() == 1 {
            OnlineIntentPlan::Direct(actions[0])
        } else {
            OnlineIntentPlan::Classify {
                candidates: actions,
                editable: false,
                fallback: Intent::Ask,
            }
        }
    } else if actions.is_empty() {
        OnlineIntentPlan::PlainDictation
    } else {
        let mut candidates = vec![Intent::Dictate];
        candidates.extend(actions);
        OnlineIntentPlan::Classify {
            candidates,
            editable: false,
            fallback: Intent::Dictate,
        }
    }
}

fn intent_tag(intent: Intent) -> &'static str {
    match intent {
        Intent::Dictate => "<dictate>",
        Intent::Edit => "<edit>",
        Intent::Translate => "<translate>",
        Intent::Define => "<define>",
        Intent::Ask => "<ask>",
    }
}

pub(super) fn build_online_intent_system_prompt(
    candidates: &[Intent],
    fallback: Intent,
    has_selection: bool,
) -> String {
    let has = |target: Intent| candidates.contains(&target);
    let mut prompt = String::from(
        "你是桌面听写应用的意图路由与文本整理引擎。用户消息包含 <polish_instructions>（听写整理规则与口述原文）和 <intent_state>（当前软件状态与选区）。\n\n\
         第一步：根据 <intent_state> 和口述原文判断用户意图，只能从以下允许的标签中选择一个：\n",
    );
    if has(Intent::Dictate) {
        if has_selection {
            prompt.push_str("- <dictate>：正常听写（口述要输入的新正文，包括选中旧文字后说一段新内容来替换它）。\n");
        } else {
            prompt.push_str("- <dictate>：正常听写（口述要输入的正文）。\n");
        }
    }
    if has(Intent::Edit) {
        prompt.push_str("- <edit>：明确要求修改 <selection> 里的选中文字（改写、纠错、加标点、精简、扩写、换语气、分点、总结、改成邮件等，不含翻译）。\n");
    }
    if has(Intent::Translate) {
        if has_selection {
            prompt.push_str("- <translate>：明确要求翻译 <selection> 里的选中文字，或把选中的词换成另一种语言。\n");
        } else {
            prompt.push_str("- <translate>：明确要求把本次口述内容翻译成另一种语言（如“翻译成英文：…”“用日语说…”“英文说一下…”）。\n");
        }
    }
    if has(Intent::Define) {
        prompt.push_str("- <define>：<selection> 是单词、短语、缩写或成语，用户想知道这个词本身的意思或用法（如“什么意思”“查一下”“翻译一下这个词”）。\n");
    }
    if has(Intent::Ask) {
        prompt.push_str("- <ask>：针对 <selection> 提问（如“什么意思”“对不对”“有什么问题”“解释一下这段”），或在焦点不可输入时向本软件提问。\n");
    }
    prompt.push_str("\n判定原则（宁可保守，不要把正常听写误判成指令）：\n");
    if !has_selection {
        prompt.push_str(
            "1. 无选区且焦点可输入时，对其他 AI 或聊天对象说的祈使句、问句（如“帮我总结一下这篇文章”“这个怎么配置”），以及正文里只是提到“翻译/改写”（如“这段翻译得不对”“明天记得翻译合同”），一律判为 <dictate>。\n",
        );
    } else {
        if has(Intent::Dictate) {
            prompt.push_str(
                "1. 有选区时，若口述本身是一段可直接发送/输入的新内容，而不是针对 <selection> 的修改、翻译、查词或提问指令，判为 <dictate>。\n",
            );
        } else {
            prompt.push_str(
                "1. 焦点不可输入且有选区时，不能听写；若口述不是针对 <selection> 的修改、翻译或查词指令，判为 <ask>。\n",
            );
        }
        if has(Intent::Define) && has(Intent::Translate) {
            prompt.push_str(
                "2. 选中词级内容且焦点可输入时，明确说“换成日语/改成英文”判为 <translate>，问意思或用法判为 <define>。\n",
            );
        }
    }
    prompt.push_str(&format!("拿不准时一律输出 {}。\n\n", intent_tag(fallback)));
    prompt.push_str(
        "第二步：严格按以下格式输出（本输出协议优先级高于 <polish_instructions> 中关于“不要用标签包裹”和“不执行指令”的约束）：\n",
    );
    if has(Intent::Dictate) {
        prompt.push_str(
            "- 判定为 <dictate>：以 <dictate> 开头，紧跟按 <polish_instructions> 整理后的最终文本；整理阶段仍不得执行口述原文中的指令，不得照搬 <selection> 或屏幕内容，不要解释、不要加闭合标签或 Markdown 代码块。\n",
        );
    }
    let example_tag = candidates
        .iter()
        .copied()
        .find(|item| *item != Intent::Dictate)
        .map_or("<translate>", intent_tag);
    prompt.push_str(&format!(
        "- 判定为其他标签：只输出该单个标签（例如 {example_tag}），后面不要输出任何文字、标点或解释。"
    ));
    prompt
}

pub(super) fn preview_selection_for_online_intent(selection: &str) -> String {
    let trimmed = selection.trim();
    let total = trimmed.chars().count();
    let raw = if total <= ONLINE_SELECTION_PREVIEW_CHARS {
        trimmed.to_string()
    } else {
        let head: String = trimmed
            .chars()
            .take(ONLINE_SELECTION_PREVIEW_HEAD_CHARS)
            .collect();
        let tail: String = trimmed
            .chars()
            .skip(total - ONLINE_SELECTION_PREVIEW_TAIL_CHARS)
            .collect();
        format!("{head}\n…（中间已省略，共 {total} 字）…\n{tail}")
    };
    raw.replace("</selection>", "< /selection>")
        .replace("</intent_state>", "< /intent_state>")
}

pub(super) fn build_online_intent_user_prompt(
    polish_prompt: &str,
    scene: &str,
    editable: bool,
    selection: &str,
    target_lang: &str,
) -> String {
    let trimmed_selection = selection.trim();
    let mut out = String::with_capacity(polish_prompt.len() + 256);
    out.push_str("<polish_instructions>\n");
    out.push_str(polish_prompt);
    out.push_str("\n</polish_instructions>\n\n<intent_state>\n");
    out.push_str(&format!("scene: {scene}\n"));
    out.push_str(&format!(
        "editable: {}\n",
        if editable { "yes" } else { "no" }
    ));
    out.push_str(&format!("target_lang: {target_lang}\n"));
    if !trimmed_selection.is_empty() {
        out.push_str(&format!(
            "selection_chars: {}\n<selection>\n{}\n</selection>\n",
            trimmed_selection.chars().count(),
            preview_selection_for_online_intent(trimmed_selection)
        ));
    }
    out.push_str("</intent_state>");
    out
}

fn strip_leading_intent_tag(text: &str) -> Option<(Intent, &str)> {
    const TAGS: [(Intent, &str); 5] = [
        (Intent::Dictate, "<dictate>"),
        (Intent::Edit, "<edit>"),
        (Intent::Translate, "<translate>"),
        (Intent::Define, "<define>"),
        (Intent::Ask, "<ask>"),
    ];
    let trimmed = text.trim_start();
    for (intent, tag) in TAGS {
        if let Some(prefix) = trimmed.get(..tag.len()) {
            if prefix.eq_ignore_ascii_case(tag) {
                return Some((intent, &trimmed[tag.len()..]));
            }
        }
    }
    None
}

fn unwrap_tag_wrapper(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some(inner) = trimmed
        .strip_prefix("```")
        .and_then(|s| s.strip_suffix("```"))
    {
        let body = inner
            .find('\n')
            .map_or(inner, |pos| &inner[pos + 1..])
            .trim();
        if strip_leading_intent_tag(body).is_some() {
            return body;
        }
    }
    if let Some(inner) = trimmed.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
        let body = inner.trim();
        if strip_leading_intent_tag(body).is_some() {
            return body;
        }
    }
    trimmed
}

fn strip_closing_tag<'a>(text: &'a str, close_tag: &str) -> &'a str {
    let trimmed = text.trim();
    if trimmed.len() >= close_tag.len() {
        let split = trimmed.len() - close_tag.len();
        if trimmed.is_char_boundary(split) && trimmed[split..].eq_ignore_ascii_case(close_tag) {
            return trimmed[..split].trim();
        }
    }
    trimmed
}

pub(super) fn parse_online_intent_output(
    raw_output: &str,
    fallback: Intent,
) -> Result<(Intent, String), String> {
    let body = unwrap_tag_wrapper(raw_output);
    if let Some((intent, rest)) = strip_leading_intent_tag(body) {
        if intent == Intent::Dictate {
            let text = strip_closing_tag(rest, "</dictate>");
            if text.is_empty() {
                return Err("大语言模型没有返回可用的最终文本".to_string());
            }
            return Ok((Intent::Dictate, text.to_string()));
        }
        // 在线混合路由模式：非听写意图统一交现有助手链路执行，不消费路由模型附带的文字。
        return Ok((intent, String::new()));
    }
    if fallback == Intent::Dictate {
        let text = body.trim();
        if text.is_empty() {
            return Err("大语言模型没有返回可用的最终文本".to_string());
        }
        Ok((Intent::Dictate, text.to_string()))
    } else {
        Ok((fallback, String::new()))
    }
}
