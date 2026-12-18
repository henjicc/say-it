//! 屏幕上下文专词与英文标识符抽取、拼音键映射以及全局/学习词库融合。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::active_app_context::redact_sensitive_text;
use crate::application::learning::LearningRule;
use crate::ime::msime::SessionHotwordEntry;
use crate::ime::pinyin_table::is_cjk;
#[cfg(test)]
use crate::ime::pinyin_table::BUILTIN_PINYIN_GROUPS;
pub(crate) use crate::ime::pinyin_table::PinyinTable;
use crate::providers::capabilities::HotwordEntry;

/// 单次屏幕文本最多提取的热词条目数，避免稀释主词库。
pub(crate) const MAX_SCREEN_HOTWORDS: usize = 240;
/// 融合全局热词、学习词库与历史窗口衰减队列后的总会话热词上限。
pub(crate) const MAX_TOTAL_SESSION_HOTWORDS: usize = 300;

/// 中文停用词：高频虚词、代词、连接词，避免被 n-gram 误抽成屏幕专词。
const ZH_STOPWORDS: &[&str] = &[
    "我们", "你们", "他们", "她们", "它们", "自己", "大家", "这个", "那个", "这些", "那些",
    "这里", "那里", "什么", "怎么", "为什么", "因为", "所以", "但是", "可是", "不过", "如果",
    "虽然", "而且", "并且", "或者", "还是", "以及", "已经", "正在", "可以", "应该", "需要",
    "能够", "可能", "必须", "没有", "不是", "就是", "都是", "也是", "只是", "只有",
    "只要", "一下", "一些", "一个", "一样", "一直", "一起", "一般", "非常", "比较", "时候",
    "现在", "今天", "明天", "昨天", "之前", "之后", "里面", "外面", "上面", "下面", "开始",
    "结束", "继续", "完成", "进行", "使用", "通过", "关于", "对于", "根据", "按照", "比如",
    "例如", "包括", "相关", "问题", "情况", "方式", "方法", "内容", "信息", "功能", "系统",
    "支持", "默认", "当前", "确认", "点击", "打开", "关闭", "保存", "取消", "确定",
    "输入", "输出", "返回", "处理", "查看", "显示", "隐藏", "设置", "选项", "状态", "结果",
    "应用", "窗口", "备注", "收到", "还有", "选中", "文本", "文字", "光标", "附近",
    "已脱敏", "脱敏密钥", "脱敏手机", "脱敏证件", "脱敏卡号",
];

/// 常见英文停用词与关键字，避免把普通英文语法词注入拼音候选首位。
const EN_STOPWORDS: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "from", "have", "will", "your", "are", "was",
    "were", "been", "not", "but", "you", "all", "can", "had", "her", "one", "our", "out", "use",
    "get", "set", "let", "var", "const", "pub", "fn", "def", "class", "struct", "enum", "impl",
    "trait", "type", "return", "true", "false", "null", "none", "some", "self", "super", "crate",
    "import", "export", "default", "async", "await", "match", "else", "elif", "while", "loop",
    "break", "continue", "try", "catch", "throw", "new", "void", "int", "str", "bool", "float",
    "string", "number", "object", "array", "public", "private", "protected", "static", "final",
    "http", "https", "www", "com", "org", "net", "html", "json", "yaml", "toml", "txt", "log",
];

impl PinyinTable {
    pub(crate) fn load_from_resources(resources: &Path) -> rusqlite::Result<Self> {
        let mut table = Self::default();
        let mut weights = HashMap::new();
        super::dictionary::visit_pinyin(resources, 1..=1, |code, word, weight| {
            let mut chars = word.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if is_cjk(ch) && weight >= *weights.get(&ch).unwrap_or(&0) {
                    weights.insert(ch, weight);
                    table.insert(ch, code);
                }
            }
        })?;
        Ok(table)
    }
}

fn is_zh_stopword(word: &str) -> bool {
    ZH_STOPWORDS.contains(&word)
}

fn is_en_stopword(lower: &str) -> bool {
    EN_STOPWORDS.contains(&lower)
}

fn is_high_value_ascii_ident(token: &str) -> bool {
    let len = token.len();
    if !(2..=32).contains(&len) {
        return false;
    }
    if token.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    if is_en_stopword(&lower) {
        return false;
    }
    let has_upper = token.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = token.bytes().any(|b| b.is_ascii_lowercase());
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    let has_sep = token.bytes().any(|b| matches!(b, b'_' | b'-'));
    // 驼峰命名（SayIt / useEffect / PostgreSQL）
    if has_upper && has_lower && token.bytes().skip(1).any(|b| b.is_ascii_uppercase()) {
        return true;
    }
    // 首字母大写的专有产品/类名（长度 >= 3，如 Rust / Tauri / Windows）
    if token.as_bytes()[0].is_ascii_uppercase() && has_lower && len >= 3 {
        return true;
    }
    // 全大写缩写（2~8 字符，如 TSF / GPU / IPC / UIA）
    if has_upper && !has_lower && (2..=8).contains(&len) {
        return true;
    }
    // 下划线或连字符标识符（如 screen_context / rime-ice）
    if has_sep && (has_lower || has_upper) && len >= 4 {
        return true;
    }
    // 含数字的产品名或技术标识（如 Qwen3 / Win32 / Direct2D）
    if has_digit && (has_lower || has_upper) && len >= 3 {
        return true;
    }
    false
}

fn is_valid_zh_term(term: &str) -> bool {
    let chars: Vec<char> = term.chars().collect();
    if !(2..=8).contains(&chars.len()) {
        return false;
    }
    if !chars.iter().all(|&c| is_cjk(c)) {
        return false;
    }
    if is_zh_stopword(term) {
        return false;
    }
    // 过滤全相同叠字噪音（如“哈哈哈哈”）
    if chars.iter().all(|&c| c == chars[0]) {
        return false;
    }
    true
}

fn extract_bracketed_zh_terms(text: &str, scores: &mut HashMap<String, i32>) {
    const PAIRS: &[(char, char)] = &[
        ('《', '》'),
        ('「', '」'),
        ('『', '』'),
        ('“', '”'),
        ('【', '】'),
        ('[', ']'),
    ];
    let chars: Vec<char> = text.chars().collect();
    for &(open, close) in PAIRS {
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == open {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == close) {
                    let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                    let trimmed = inner.trim();
                    if is_valid_zh_term(trimmed) {
                        *scores.entry(trimmed.to_string()).or_insert(0) += 60;
                    }
                    i += rel_end + 2;
                    continue;
                }
            }
            i += 1;
        }
    }
}

fn extract_header_and_speaker_terms(text: &str, scores: &mut HashMap<String, i32>) {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 聊天昵称 / 发言人（“张三：…” 或 “产品经理: …”）
        for sep in ['：', ':'] {
            if let Some((head, _)) = trimmed.split_once(sep) {
                let candidate = head.trim();
                let count = candidate.chars().count();
                if (2..=6).contains(&count)
                    && is_valid_zh_term(candidate)
                    && !matches!(
                        candidate,
                        "应用" | "窗口" | "选中文本" | "当前输入区域" | "光标附近内容"
                            | "当前可见文字" | "当前文档文字" | "窗口可见文字"
                    )
                {
                    *scores.entry(candidate.to_string()).or_insert(0) += 45;
                }
            }
        }
        // 窗口标题里的中文短词
        if let Some(title) = trimmed.strip_prefix("窗口：") {
            for seg in title.split(|c: char| !is_cjk(c)) {
                if is_valid_zh_term(seg) {
                    *scores.entry(seg.to_string()).or_insert(0) += 50;
                }
            }
        }
    }
}

fn extract_zh_ngrams(text: &str, scores: &mut HashMap<String, i32>) {
    let mut freq: HashMap<String, usize> = HashMap::new();
    for seg in text.split(|c: char| !is_cjk(c)) {
        let chars: Vec<char> = seg.chars().collect();
        if chars.len() < 2 {
            continue;
        }
        // 独立短中文词（2~6 字，前后由标点/空格/英文切开）直接给予一次出现记分
        if chars.len() <= 6 && is_valid_zh_term(seg) {
            *scores.entry(seg.to_string()).or_insert(0) += 25;
        }
        let max_n = chars.len().min(4);
        for n in 2..=max_n {
            for win in chars.windows(n) {
                let phrase: String = win.iter().collect();
                if !is_zh_stopword(&phrase) && !win.iter().all(|&c| c == win[0]) {
                    *freq.entry(phrase).or_insert(0) += 1;
                }
            }
        }
    }
    for (phrase, count) in freq {
        if count >= 2 && is_valid_zh_term(&phrase) {
            let bonus = ((count.min(10) as i32) * 15) + (phrase.chars().count() as i32 * 4);
            *scores.entry(phrase).or_insert(0) += bonus;
        }
    }
}

fn extract_ascii_identifiers(text: &str, scores: &mut HashMap<String, i32>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-'))
        {
            i += 1;
        }
        let token = text[start..i].trim_matches(|c| c == '_' || c == '-');
        if is_high_value_ascii_ident(token) {
            let entry = scores.entry(token.to_string()).or_insert(0);
            *entry = (*entry + 30).min(180);
        }
    }
}

/// 从原始或脱敏屏幕文本中抽取高价值专词与英文标识符，并生成 `SessionHotwordEntry`。
/// 内部强制执行一次 `redact_sensitive_text` 兜底，防止敏感信息进入热词词表。
pub(crate) fn extract_hotwords_from_text(
    raw_text: &str,
    pinyin: &PinyinTable,
    max_entries: usize,
) -> Vec<SessionHotwordEntry> {
    if raw_text.trim().is_empty() || max_entries == 0 {
        return Vec::new();
    }
    let sanitized = redact_sensitive_text(raw_text);
    // 去掉脱敏占位符本身，防止 `[已脱敏密钥]` 被当作中文热词提取。
    let cleaned = sanitized
        .replace("[已脱敏密钥]", " ")
        .replace("[已脱敏手机号]", " ")
        .replace("[已脱敏证件号]", " ")
        .replace("[已脱敏卡号]", " ");

    let mut scores: HashMap<String, i32> = HashMap::new();
    extract_bracketed_zh_terms(&cleaned, &mut scores);
    extract_header_and_speaker_terms(&cleaned, &mut scores);
    extract_zh_ngrams(&cleaned, &mut scores);
    extract_ascii_identifiers(&cleaned, &mut scores);

    let mut items: Vec<SessionHotwordEntry> = scores
        .into_iter()
        .filter_map(|(text, weight)| {
            let code = pinyin.encode_term(&text)?;
            if code.len() < 2 {
                return None;
            }
            Some(SessionHotwordEntry { text, code, weight })
        })
        .collect();

    items.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| a.text.len().cmp(&b.text.len()))
            .then_with(|| a.text.cmp(&b.text))
    });
    items.truncate(max_entries.min(MAX_SCREEN_HOTWORDS));
    items
}

/// 融合全局热词（`customization.rs`）、已确认学习偏好词（`learning.rs`）与屏幕窗口热词。
/// 同词条保留最高权重，保证结果总数受 `MAX_TOTAL_SESSION_HOTWORDS` 上限约束。
pub(crate) fn merge_with_personal_lexicon(
    screen_entries: Vec<SessionHotwordEntry>,
    global_hotwords: &[HotwordEntry],
    learning_rules: &[LearningRule],
    pinyin: &PinyinTable,
) -> Vec<SessionHotwordEntry> {
    let mut best: HashMap<String, SessionHotwordEntry> = HashMap::new();

    let mut upsert = |entry: SessionHotwordEntry| {
        if entry.text.trim().is_empty() || entry.code.len() < 2 {
            return;
        }
        match best.get_mut(&entry.text) {
            Some(existing) if existing.weight >= entry.weight => {}
            Some(existing) => *existing = entry,
            None => {
                best.insert(entry.text.clone(), entry);
            }
        }
    };

    for item in screen_entries {
        upsert(item);
    }

    for hw in global_hotwords {
        let text = hw.text.trim();
        if text.is_empty() || text.chars().count() > 24 {
            continue;
        }
        if let Some(code) = pinyin.encode_term(text) {
            let weight = 120 + hw.weight.clamp(1, 5) * 20;
            upsert(SessionHotwordEntry {
                text: text.to_string(),
                code,
                weight,
            });
        }
    }

    for rule in learning_rules {
        if rule.status != "active" {
            continue;
        }
        let text = rule.after_text.trim();
        let char_len = text.chars().count();
        if !(2..=16).contains(&char_len) {
            continue;
        }
        if let Some(code) = pinyin.encode_term(text) {
            let weight = 110 + (rule.confirmed_count.min(10) as i32) * 10;
            upsert(SessionHotwordEntry {
                text: text.to_string(),
                code,
                weight,
            });
        }
    }

    let mut out: Vec<SessionHotwordEntry> = best.into_values().collect();
    out.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| a.text.cmp(&b.text))
    });
    out.truncate(MAX_TOTAL_SESSION_HOTWORDS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_chinese_entities_and_code_identifiers_from_screen_text() {
        let pinyin = PinyinTable::default();
        let sample = concat!(
            "应用：Code\n",
            "窗口：说吧架构设计 - Visual Studio Code\n",
            "张明：今天我们先把「雾凇词库」和《星尘引擎》接入 PostgreSQL。\n",
            "李华：收到，我会检查 useEffect 和 screen_context 的延迟，还有 SayIt 与 Win32 接口。\n",
            "备注：星尘引擎在星尘引擎压测中表现稳定。\n",
        );

        let entries = extract_hotwords_from_text(sample, &pinyin, MAX_SCREEN_HOTWORDS);
        let texts: HashSet<&str> = entries.iter().map(|e| e.text.as_str()).collect();

        assert!(texts.contains("星尘引擎"), "应抽取书名号与高频专词：{texts:?}");
        assert!(texts.contains("雾凇词库"), "应抽取中文引号专词：{texts:?}");
        assert!(texts.contains("PostgreSQL"), "应抽取驼峰产品名：{texts:?}");
        assert!(texts.contains("useEffect"), "应抽取驼峰代码标识符：{texts:?}");
        assert!(texts.contains("screen_context"), "应抽取下划线标识符：{texts:?}");
        assert!(texts.contains("SayIt"), "应抽取驼峰品牌词：{texts:?}");
        assert!(texts.contains("Win32"), "应抽取带数字标识符：{texts:?}");
        assert!(texts.contains("张明"), "应抽取聊天发言人昵称：{texts:?}");
        assert!(!texts.contains("我们"), "应过滤中文停用词");
        assert!(!texts.contains("应用"), "应过滤窗口标签停用词");

        let pg = entries.iter().find(|e| e.text == "PostgreSQL").unwrap();
        assert_eq!(pg.code, "postgresql");
        let star = entries.iter().find(|e| e.text == "星尘引擎").unwrap();
        assert_eq!(star.code, "xingchenyinqing");
    }

    #[test]
    fn redacts_sensitive_tokens_and_never_extracts_secrets() {
        let pinyin = PinyinTable::default();
        let raw = concat!(
            "API_KEY=sk-1234567890abcdefghijklmnop\n",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9\n",
            "联系电话 13812345678 身份证 11010119900307123X\n",
            "讨论主题：《云端同步》\n",
        );

        let entries = extract_hotwords_from_text(raw, &pinyin, MAX_SCREEN_HOTWORDS);
        for item in &entries {
            assert!(!item.text.contains("sk-1234"), "不得抽取密钥：{item:?}");
            assert!(!item.text.contains("eyJhbG"), "不得抽取 Bearer token：{item:?}");
            assert!(!item.text.contains("1381234"), "不得抽取手机号：{item:?}");
            assert!(!item.text.contains("已脱敏"), "不得抽取脱敏占位符：{item:?}");
        }
        assert!(entries.iter().any(|e| e.text == "云端同步"));
    }

    #[test]
    fn merges_global_hotwords_and_active_learning_rules_with_screen_terms() {
        let pinyin = PinyinTable::default();
        let screen = vec![SessionHotwordEntry {
            text: "星尘引擎".into(),
            code: "xingchenyinqing".into(),
            weight: 80,
        }];
        let globals = vec![HotwordEntry {
            text: "说吧应用".into(),
            weight: 4,
        }];
        let rules = vec![
            LearningRule {
                id: "r1".into(),
                pair_key: "k1".into(),
                before_text: "声卡".into(),
                after_text: "声码器".into(),
                app_name: String::new(),
                scope: "global".into(),
                origin: "user".into(),
                status: "active".into(),
                evidence_count: 3,
                confirmed_count: 2,
                negative_count: 0,
                last_used_at: None,
                hotword_suggested: false,
            },
            LearningRule {
                id: "r2".into(),
                pair_key: "k2".into(),
                before_text: "旧词".into(),
                after_text: "未确认词".into(),
                app_name: String::new(),
                scope: "global".into(),
                origin: "auto".into(),
                status: "pending".into(),
                evidence_count: 1,
                confirmed_count: 0,
                negative_count: 0,
                last_used_at: None,
                hotword_suggested: false,
            },
        ];

        let merged = merge_with_personal_lexicon(screen, &globals, &rules, &pinyin);
        assert!(merged.iter().any(|e| e.text == "星尘引擎"));
        assert!(merged.iter().any(|e| e.text == "说吧应用" && e.code == "shuobayingyong"));
        assert!(merged.iter().any(|e| e.text == "声码器" && e.code == "shengmaqi"));
        assert!(!merged.iter().any(|e| e.text == "未确认词"));
    }

    #[test]
    fn builtin_tables_have_no_duplicate_keys_and_map_wei_correctly() {
        let mut seen_py = HashSet::new();
        for &(py, _) in BUILTIN_PINYIN_GROUPS {
            assert!(seen_py.insert(py), "内置拼音表存在重复键：{py}");
        }
        let mut seen_stop = HashSet::new();
        for &word in ZH_STOPWORDS {
            assert!(seen_stop.insert(word), "中文停用词存在重复：{word}");
        }
        let pinyin = PinyinTable::default();
        assert_eq!(pinyin.encode_term("尾部").as_deref(), Some("weibu"));
    }
}
