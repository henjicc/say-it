/// 识别无选区时明显的口述翻译短指令（如“翻译成英文：今天下雨了”“用日语说谢谢”“英语怎么说你好”），
/// 避免默认最少整理字数门槛把短口述翻译误当普通短句跳过。
pub(super) fn looks_like_spoken_translate_instruction(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    const DIRECT_MARKERS: &[&str] = &["翻译", "翻譯", "译成", "譯成", "译为", "譯為"];
    if DIRECT_MARKERS.iter().any(|marker| trimmed.contains(marker)) {
        return true;
    }
    let ascii_lower = trimmed.to_ascii_lowercase();
    if ascii_lower.contains("translate")
        || ascii_lower.contains("in english")
        || ascii_lower.contains("to english")
    {
        return true;
    }
    const ACTION_MARKERS: &[&str] = &[
        "怎么说", "怎麼說", "用", "换成", "換成", "改成", "转成", "轉成", "转为", "轉為",
    ];
    const LANG_MARKERS: &[&str] = &[
        "英文", "英语", "英語", "日文", "日语", "日語", "韩文", "韩语", "韓文", "韓語",
        "法文", "法语", "法語", "德文", "德语", "德語", "中文", "西班牙文", "西班牙语",
        "西班牙語", "俄文", "俄语", "俄語", "粤语", "粵語",
    ];
    ACTION_MARKERS.iter().any(|marker| trimmed.contains(marker))
        && LANG_MARKERS.iter().any(|lang| trimmed.contains(lang))
}
