//! 快捷短语（定型文）：
//! - 语音听写侧在智能处理之前做「整句拦截」：命中后直接展开原文并渲染动态变量，
//!   跳过大模型润色与本地规则，既零延迟又完整保留多行格式与标点；
//! - 触发词自动并入热词下发，从源头降低 ASR 听错概率；
//! - 内置输入法侧复用同一份短语库，支持自定义打字短码（首位候选）与触发词全拼/简拼。

use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ime::hotword_extractor::PinyinTable;
use crate::state::RuntimeState;

pub(crate) const MAX_SNIPPETS: usize = 500;
pub(crate) const MAX_ALIASES_PER_SNIPPET: usize = 20;
pub(crate) const MAX_TRIGGER_CHARS: usize = 64;
pub(crate) const MAX_SHORTCUT_CODE_CHARS: usize = 24;
pub(crate) const MAX_CONTENT_CHARS: usize = 20_000;
const MAX_HOTWORD_ALIAS_CHARS: usize = 16;

/// 仅用于首尾剥离的孤立中文语气词（不删正文中间字符）。
const EDGE_FILLER_CHARS: &[char] = &[
    '嗯', '呃', '额', '啊', '哦', '呀', '呢', '吧', '啦', '嘛', '唉', '哎', '噢', '喔', '唔',
];

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct QuickSnippet {
    pub(crate) id: String,
    #[serde(default = "default_true")]
    pub(crate) enabled: bool,
    pub(crate) trigger: String,
    #[serde(default)]
    pub(crate) aliases: Vec<String>,
    #[serde(default)]
    pub(crate) shortcut_code: String,
    pub(crate) content: String,
}

impl Default for QuickSnippet {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            trigger: String::new(),
            aliases: Vec::new(),
            shortcut_code: String::new(),
            content: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SnippetsSettingsView {
    #[serde(default = "default_true")]
    pub(crate) snippets_enabled: bool,
    #[serde(default = "default_true")]
    pub(crate) snippets_homophone_match: bool,
    #[serde(default)]
    pub(crate) snippets: Vec<QuickSnippet>,
}

impl Default for SnippetsSettingsView {
    fn default() -> Self {
        Self {
            snippets_enabled: true,
            snippets_homophone_match: true,
            snippets: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SnippetMatchResult {
    pub(crate) matched: bool,
    pub(crate) snippet_id: Option<String>,
    pub(crate) trigger: Option<String>,
    pub(crate) match_kind: Option<String>,
    pub(crate) output: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VoiceMatchKind {
    Exact,
    Homophone,
}

impl VoiceMatchKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Homophone => "homophone",
        }
    }
}

/// 进程级共享拼音表（内置常用字表；加载输入法时用水杉单字读音补全）。
static SHARED_PINYIN_TABLE: OnceLock<RwLock<PinyinTable>> = OnceLock::new();

pub(crate) fn shared_pinyin_table() -> &'static RwLock<PinyinTable> {
    SHARED_PINYIN_TABLE.get_or_init(|| RwLock::new(PinyinTable::default()))
}

pub(crate) fn refresh_shared_pinyin(loaded: PinyinTable) {
    if let Ok(mut guard) = shared_pinyin_table().write() {
        *guard = loaded;
    }
}

pub(crate) fn parse_snippets_from_dictation_prefs(value: &Value) -> SnippetsSettingsView {
    serde_json::from_value::<SnippetsSettingsView>(value.clone()).unwrap_or_default()
}

pub(crate) fn validate_snippets(snippets: &[QuickSnippet]) -> Result<(), String> {
    if snippets.len() > MAX_SNIPPETS {
        return Err(format!("快捷短语不能超过 {MAX_SNIPPETS} 条"));
    }
    for snippet in snippets {
        if snippet.trigger.chars().count() > MAX_TRIGGER_CHARS {
            return Err(format!("快捷短语触发词不能超过 {MAX_TRIGGER_CHARS} 个字符"));
        }
        if snippet.aliases.len() > MAX_ALIASES_PER_SNIPPET {
            return Err(format!(
                "单条快捷短语别名不能超过 {MAX_ALIASES_PER_SNIPPET} 个"
            ));
        }
        for alias in &snippet.aliases {
            if alias.chars().count() > MAX_TRIGGER_CHARS {
                return Err(format!("快捷短语别名不能超过 {MAX_TRIGGER_CHARS} 个字符"));
            }
        }
        let code = snippet.shortcut_code.trim();
        if code.chars().count() > MAX_SHORTCUT_CODE_CHARS {
            return Err(format!(
                "快捷短语打字短码不能超过 {MAX_SHORTCUT_CODE_CHARS} 个字符"
            ));
        }
        if !code.is_empty() && !code.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err("快捷短语打字短码只能包含英文字母（a-z）".into());
        }
        if snippet.content.chars().count() > MAX_CONTENT_CHARS {
            return Err(format!(
                "单条快捷短语正文不能超过 {MAX_CONTENT_CHARS} 个字符"
            ));
        }
    }
    Ok(())
}

/// 校验并清理外部传入的打字短码：中文拼音态下仅字母会进入组合编码，因此只保留纯 ASCII 小写字母。
pub(crate) fn normalize_shortcut_code(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|ch| ch.is_ascii_alphabetic())
        .take(MAX_SHORTCUT_CODE_CHARS)
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

/// 把语音或触发词规范化为用于整句比对的字符串：
/// 全角字母数字转半角、ASCII 转小写，并剥离空白与标点符号。
pub(crate) fn normalize_voice_core(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let mapped = match ch as u32 {
            0xFF10..=0xFF19 => char::from_u32(ch as u32 - 0xFF10 + '0' as u32).unwrap_or(ch),
            0xFF21..=0xFF3A => char::from_u32(ch as u32 - 0xFF21 + 'a' as u32).unwrap_or(ch),
            0xFF41..=0xFF5A => char::from_u32(ch as u32 - 0xFF41 + 'a' as u32).unwrap_or(ch),
            _ => ch,
        };
        if mapped.is_whitespace() || is_strip_punctuation(mapped) {
            continue;
        }
        if mapped.is_ascii_alphabetic() {
            out.push(mapped.to_ascii_lowercase());
        } else {
            out.push(mapped);
        }
    }
    out
}

/// 在去标点基础上进一步剥离首尾孤立语气词（如「呃公司地址啊」→「公司地址」）。
pub(crate) fn strip_edge_fillers(core: &str) -> String {
    let chars: Vec<char> = core.chars().collect();
    let mut start = 0;
    let mut end = chars.len();
    while start < end && EDGE_FILLER_CHARS.contains(&chars[start]) {
        start += 1;
    }
    while end > start && EDGE_FILLER_CHARS.contains(&chars[end - 1]) {
        end -= 1;
    }
    if start >= end {
        return core.to_string();
    }
    chars[start..end].iter().collect()
}

fn is_strip_punctuation(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '，' | '。'
                | '！'
                | '？'
                | '、'
                | '；'
                | '：'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '（'
                | '）'
                | '【'
                | '】'
                | '《'
                | '》'
                | '〈'
                | '〉'
                | '「'
                | '」'
                | '『'
                | '』'
                | '…'
                | '—'
                | '～'
                | '·'
                | '．'
                | '　'
        )
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|ch| matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF))
}

fn snippet_triggers<'a>(snippet: &'a QuickSnippet) -> impl Iterator<Item = &'a str> {
    std::iter::once(snippet.trigger.as_str())
        .chain(snippet.aliases.iter().map(String::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 语音整句匹配：
/// 1. 先做精确字面归一化匹配（原样去标点优先，其次去首尾语气词）；
/// 2. 未命中且开启同音容错时，对 ≥ 2 字含中文的整句做完整拼音比对；若两条不同短语同音冲突，
///    宁可放弃也不盲目误触。
pub(crate) fn match_voice_snippet<'a>(
    raw_text: &str,
    snippets: &'a [QuickSnippet],
    homophone_enabled: bool,
    pinyin: &PinyinTable,
) -> Option<(&'a QuickSnippet, VoiceMatchKind)> {
    let input_core = normalize_voice_core(raw_text);
    if input_core.is_empty() {
        return None;
    }
    let input_trimmed = strip_edge_fillers(&input_core);

    // 1a. 先尝试去标点精确匹配
    for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
        for candidate in snippet_triggers(snippet) {
            let cand_core = normalize_voice_core(candidate);
            if !cand_core.is_empty() && cand_core == input_core {
                return Some((snippet, VoiceMatchKind::Exact));
            }
        }
    }

    // 1b. 再尝试去首尾语气词匹配
    if input_trimmed != input_core {
        for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
            for candidate in snippet_triggers(snippet) {
                let cand_core = normalize_voice_core(candidate);
                let cand_trimmed = strip_edge_fillers(&cand_core);
                if !cand_trimmed.is_empty()
                    && (cand_core == input_trimmed || cand_trimmed == input_trimmed)
                {
                    return Some((snippet, VoiceMatchKind::Exact));
                }
            }
        }
    }

    // 2. 整句同音拼音容错（仅对 ≥ 2 字符且含中文的整句生效，按逐字音节序列比对防止跨音节误撞）
    if !homophone_enabled || !has_cjk(&input_trimmed) || input_trimmed.chars().count() < 2 {
        return None;
    }
    let input_py = pinyin.encode_syllables(&input_trimmed)?;
    let input_len = input_trimmed.chars().count();

    let mut matched: Option<&QuickSnippet> = None;
    for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
        let mut this_hit = false;
        for candidate in snippet_triggers(snippet) {
            let cand_trimmed = strip_edge_fillers(&normalize_voice_core(candidate));
            if cand_trimmed.chars().count() != input_len || !has_cjk(&cand_trimmed) {
                continue;
            }
            if pinyin.encode_syllables(&cand_trimmed).as_ref() == Some(&input_py) {
                this_hit = true;
                break;
            }
        }
        if this_hit {
            if matched.is_some() {
                // 多条短语同音碰撞时放弃同音兜底，避免发错内容。
                return None;
            }
            matched = Some(snippet);
        }
    }

    matched.map(|snippet| (snippet, VoiceMatchKind::Homophone))
}

#[derive(Clone, Copy, Debug)]
struct LocalDateTimeParts {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    /// 0 = 星期日, 1 = 星期一, ..., 6 = 星期六
    weekday: u8,
}

#[cfg(windows)]
fn current_local_datetime() -> LocalDateTimeParts {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    LocalDateTimeParts {
        year: st.wYear,
        month: st.wMonth as u8,
        day: st.wDay as u8,
        hour: st.wHour as u8,
        minute: st.wMinute as u8,
        weekday: (st.wDayOfWeek % 7) as u8,
    }
}

#[cfg(not(windows))]
fn current_local_datetime() -> LocalDateTimeParts {
    use std::ffi::{c_char, c_int, c_long};
    #[repr(C)]
    struct Tm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        tm_gmtoff: c_long,
        tm_zone: *const c_char,
    }
    extern "C" {
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut out = std::mem::MaybeUninit::<Tm>::zeroed();
    let ptr = unsafe { localtime_r(&secs, out.as_mut_ptr()) };
    if ptr.is_null() {
        return LocalDateTimeParts {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            weekday: 4,
        };
    }
    let tm = unsafe { out.assume_init() };
    LocalDateTimeParts {
        year: (tm.tm_year + 1900).max(0) as u16,
        month: (tm.tm_mon + 1).clamp(1, 12) as u8,
        day: tm.tm_mday.clamp(1, 31) as u8,
        hour: tm.tm_hour.clamp(0, 23) as u8,
        minute: tm.tm_min.clamp(0, 59) as u8,
        weekday: (tm.tm_wday.rem_euclid(7)) as u8,
    }
}

fn weekday_zh(weekday: u8) -> &'static str {
    match weekday % 7 {
        0 => "星期日",
        1 => "星期一",
        2 => "星期二",
        3 => "星期三",
        4 => "星期四",
        5 => "星期五",
        _ => "星期六",
    }
}

fn read_clipboard_text_best_effort() -> String {
    #[cfg(windows)]
    crate::windows_native::wait_clipboard_restored();
    #[cfg(target_os = "macos")]
    crate::macos_native::wait_clipboard_restored();
    #[cfg(target_os = "linux")]
    {
        return crate::linux_native::clipboard::read_text()
            .ok()
            .flatten()
            .unwrap_or_default();
    }
    #[cfg(not(target_os = "linux"))]
    {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.get_text())
            .unwrap_or_default()
    }
}

/// 渲染快捷短语中的动态变量（单次扫描，避免剪贴板内容触发二次展开）。
/// 支持：`{{date}}`、`{{time}}`、`{{datetime}}`、`{{weekday}}`、`{{clipboard}}`（大小写不敏感）。
pub(crate) fn render_snippet_content(template: &str) -> String {
    if !template.contains("{{") {
        return template.to_string();
    }
    let now = current_local_datetime();
    render_snippet_content_with(template, now, read_clipboard_text_best_effort)
}

fn render_snippet_content_with<F>(
    template: &str,
    now: LocalDateTimeParts,
    read_clipboard: F,
) -> String
where
    F: FnOnce() -> String,
{
    let mut clipboard_reader = Some(read_clipboard);
    let mut clipboard_cache: Option<String> = None;

    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open_idx) = rest.find("{{") {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 2..];
        let Some(close_idx) = after_open.find("}}") else {
            out.push_str(&rest[open_idx..]);
            return out;
        };
        let raw_token = &after_open[..close_idx];
        let token = raw_token.trim().to_ascii_lowercase();
        match token.as_str() {
            "date" => {
                out.push_str(&format!("{:04}-{:02}-{:02}", now.year, now.month, now.day));
            }
            "time" => {
                out.push_str(&format!("{:02}:{:02}", now.hour, now.minute));
            }
            "datetime" => {
                out.push_str(&format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}",
                    now.year, now.month, now.day, now.hour, now.minute
                ));
            }
            "weekday" => {
                out.push_str(weekday_zh(now.weekday));
            }
            "clipboard" => {
                let text = clipboard_cache.get_or_insert_with(|| {
                    clipboard_reader
                        .take()
                        .map(|reader| reader())
                        .unwrap_or_default()
                });
                out.push_str(text);
            }
            _ => {
                // 未知占位符原样保留，不破坏用户正文中的模板语法（如代码里的 {{var}}）。
                out.push_str(&rest[open_idx..open_idx + 2 + close_idx + 2]);
            }
        }
        rest = &after_open[close_idx + 2..];
    }
    out.push_str(rest);
    out
}

/// 纯内存语音整句匹配（不触碰剪贴板，可在异步热路径及切态之前安全同步调用）。
/// 返回 `(原始模板正文, 命中的主触发词, 匹配类型)`。
pub(crate) fn match_voice_snippet_template(
    raw_text: &str,
    snippets: &[QuickSnippet],
    snippets_enabled: bool,
    homophone_enabled: bool,
) -> Option<(String, String, VoiceMatchKind)> {
    if !snippets_enabled || snippets.is_empty() {
        return None;
    }
    let guard = shared_pinyin_table().read().ok()?;
    let (matched, kind) = match_voice_snippet(raw_text, snippets, homophone_enabled, &guard)?;
    Some((matched.content.clone(), matched.trigger.clone(), kind))
}

/// 收集已启用快捷短语的触发词与较短别名，供全局热词下发时自动合并，提升触发词识别命中率。
pub(crate) fn collect_snippet_hotwords(dictation_prefs: &Value) -> Vec<String> {
    let settings = parse_snippets_from_dictation_prefs(dictation_prefs);
    if !settings.snippets_enabled || settings.snippets.is_empty() {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for snippet in settings.snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
        for candidate in snippet_triggers(snippet) {
            if candidate.chars().count() > MAX_HOTWORD_ALIAS_CHARS {
                continue;
            }
            if seen.insert(candidate.to_string()) {
                result.push(candidate.to_string());
            }
        }
    }
    result
}

/// 供界面「试一试」使用：与实际听写共享完全一致的匹配和动态变量渲染逻辑。
#[tauri::command]
pub(crate) fn test_quick_snippet_match(
    input: String,
    snippets: Vec<QuickSnippet>,
    homophone_enabled: bool,
    _state: tauri::State<'_, RuntimeState>,
) -> Result<SnippetMatchResult, String> {
    let guard = shared_pinyin_table()
        .read()
        .map_err(|_| "拼音表锁失败".to_string())?;
    if let Some((matched, kind)) =
        match_voice_snippet(&input, &snippets, homophone_enabled, &guard)
    {
        return Ok(SnippetMatchResult {
            matched: true,
            snippet_id: Some(matched.id.clone()),
            trigger: Some(matched.trigger.clone()),
            match_kind: Some(kind.as_str().to_string()),
            output: render_snippet_content(&matched.content),
        });
    }
    // 同步支持在试一试里直接输入打字短码测试预览
    let code = normalize_shortcut_code(&input);
    if !code.is_empty() {
        if let Some(matched) = snippets
            .iter()
            .filter(|s| s.enabled && !s.content.is_empty())
            .find(|s| normalize_shortcut_code(&s.shortcut_code) == code)
        {
            return Ok(SnippetMatchResult {
                matched: true,
                snippet_id: Some(matched.id.clone()),
                trigger: Some(matched.trigger.clone()),
                match_kind: Some("shortcutCode".to_string()),
                output: render_snippet_content(&matched.content),
            });
        }
    }
    Ok(SnippetMatchResult {
        matched: false,
        snippet_id: None,
        trigger: None,
        match_kind: None,
        output: input,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snippet(id: &str, trigger: &str, aliases: &[&str], code: &str, content: &str) -> QuickSnippet {
        QuickSnippet {
            id: id.into(),
            enabled: true,
            trigger: trigger.into(),
            aliases: aliases.iter().map(|s| (*s).into()).collect(),
            shortcut_code: code.into(),
            content: content.into(),
        }
    }

    #[test]
    fn voice_match_handles_punctuation_fillers_aliases_and_avoids_substrings() {
        let table = PinyinTable::default();
        let list = vec![sample_snippet(
            "1",
            "我的邮箱",
            &["常用邮箱", "my email"],
            "yx",
            "user@example.com",
        )];

        // 标点与语气词归一化
        let (hit, kind) = match_voice_snippet("呃，我的邮箱啊。", &list, true, &table).unwrap();
        assert_eq!(hit.id, "1");
        assert_eq!(kind, VoiceMatchKind::Exact);

        // 别名与英文大小写/空格归一化
        let (hit, _) = match_voice_snippet("MyEmail!", &list, true, &table).unwrap();
        assert_eq!(hit.id, "1");

        // 句中出现绝不误触
        assert!(match_voice_snippet("你把我的邮箱发给客户一下", &list, true, &table).is_none());
        assert!(match_voice_snippet("别发我的邮箱", &list, true, &table).is_none());
    }

    #[test]
    fn homophone_match_tolerates_asr_typos_and_rejects_ambiguous_collisions() {
        let table = PinyinTable::default();
        let list = vec![sample_snippet("1", "我的地址", &[], "dz", "某某路 1 号")];

        // 同音错别字（「地」与「第」同音 di，「址」与「纸」在内置表若同音；用内置表里确认有的同音字「公私」vs「公司」）
        let list2 = vec![sample_snippet("2", "公司地址", &[], "gsdz", "某某科技园")];
        let (hit, kind) = match_voice_snippet("公私第止。", &list2, true, &table).unwrap();
        assert_eq!(hit.id, "2");
        assert_eq!(kind, VoiceMatchKind::Homophone);

        // 关掉同音开关则不命中
        assert!(match_voice_snippet("公私第止。", &list2, false, &table).is_none());

        // 跨音节切分不同的词绝不误判同音（「方案」fang+an vs「反感」fan+gan）
        let boundary = vec![sample_snippet("f", "方案", &[], "", "方案正文")];
        assert!(match_voice_snippet("反感", &boundary, true, &table).is_none());

        // 两条不同短语同音碰撞时拒绝盲选
        let colliding = vec![
            sample_snippet("a", "公司", &[], "", "A"),
            sample_snippet("b", "公私", &[], "", "B"),
        ];
        assert!(match_voice_snippet("攻丝", &colliding, true, &table).is_none());
        // 但字面精确命中依然有效
        let (exact, kind) = match_voice_snippet("公司。", &colliding, true, &table).unwrap();
        assert_eq!(exact.id, "a");
        assert_eq!(kind, VoiceMatchKind::Exact);
        let _ = list;
    }

    #[test]
    fn renders_dynamic_variables_in_single_pass_without_reexpanding_clipboard() {
        let now = LocalDateTimeParts {
            year: 2026,
            month: 12,
            day: 14,
            hour: 17,
            minute: 5,
            weekday: 1,
        };
        let rendered = render_snippet_content_with(
            "日期：{{date}} {{TIME}}（{{weekday}}）\n完整：{{DateTime}}\n剪贴板：{{clipboard}}\n保留：{{unknown}}",
            now,
            || "含变量原文{{date}}".to_string(),
        );
        assert_eq!(
            rendered,
            "日期：2026-12-14 17:05（星期一）\n完整：2026-12-14 17:05\n剪贴板：含变量原文{{date}}\n保留：{{unknown}}"
        );
    }

    #[test]
    fn collects_hotwords_from_enabled_snippets_only() {
        let prefs = serde_json::json!({
            "snippetsEnabled": true,
            "snippets": [
                { "id": "1", "enabled": true, "trigger": "开票信息", "aliases": ["开发票", "超过十六个字符的超长别名不应该进热词表"], "content": "税号..." },
                { "id": "2", "enabled": false, "trigger": "已禁用", "aliases": [], "content": "x" },
                { "id": "3", "enabled": true, "trigger": "空正文", "aliases": [], "content": "" }
            ]
        });
        let terms = collect_snippet_hotwords(&prefs);
        assert_eq!(terms, vec!["开票信息", "开发票"]);
    }
}
