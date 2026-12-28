//! 快捷短语（定型文）匹配、动态变量渲染、数据规范化与热词收集。

#[path = "../../src-tauri/src/ime/pinyin_table.rs"]
mod pinyin_table;

use std::collections::HashSet;
use std::sync::{OnceLock, RwLock};

use crate::application::Snippet;
use pinyin_table::{PinyinTable, is_cjk};

pub const MAX_SNIPPETS: usize = 500;
pub const MAX_ALIASES: usize = 20;
pub const MAX_TRIGGER_CHARS: usize = 64;
pub const MAX_SHORTCUT_CODE_CHARS: usize = 24;
pub const MAX_CONTENT_CHARS: usize = 20_000;
const MAX_HOTWORD_ALIAS_CHARS: usize = 16;

const EDGE_FILLER_CHARS: &[char] = &[
    '嗯', '呃', '额', '啊', '哦', '呀', '呢', '吧', '啦', '嘛', '唉', '哎', '噢', '喔', '唔',
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchKind {
    Exact,
    Homophone,
    ShortcutCode,
}

impl MatchKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Exact => "整句精确命中",
            Self::Homophone => "整句同音命中",
            Self::ShortcutCode => "输入法短码命中",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchHit<'a> {
    pub snippet: &'a Snippet,
    pub kind: MatchKind,
}

enum SharedPinyinTable {
    Builtin(PinyinTable),
    #[cfg(windows)]
    Loaded(sayit_sdk_host::ime_host::LoadedPinyinTable),
}

impl SharedPinyinTable {
    fn encode_syllables(&self, term: &str) -> Option<Vec<String>> {
        match self {
            Self::Builtin(table) => table.encode_syllables(term),
            #[cfg(windows)]
            Self::Loaded(table) => table.encode_syllables(term),
        }
    }
}

static PINYIN: OnceLock<RwLock<SharedPinyinTable>> = OnceLock::new();

fn pinyin_lock() -> &'static RwLock<SharedPinyinTable> {
    PINYIN.get_or_init(|| RwLock::new(SharedPinyinTable::Builtin(PinyinTable::default())))
}

#[allow(dead_code)]
pub fn refresh_pinyin_table() {
    if let Ok(mut guard) = pinyin_lock().write() {
        *guard = SharedPinyinTable::Builtin(PinyinTable::default());
    }
}

/// 用外部单字拼音读音增量扩展内置常用字表（可用于补全生僻字同音匹配）。
#[allow(dead_code)]
pub fn refresh_pinyin_table_from_readings<I>(readings: I)
where
    I: IntoIterator<Item = (char, String)>,
{
    let mut table = PinyinTable::default();
    for (ch, code) in readings {
        let trimmed = code.trim();
        if is_cjk(ch) && !trimmed.is_empty() {
            table.insert(ch, trimmed.to_ascii_lowercase());
        }
    }
    if let Ok(mut guard) = pinyin_lock().write() {
        *guard = SharedPinyinTable::Builtin(table);
    }
}

/// Windows 进程内输入法加载水杉拼音词库后，直接切换快捷短语同音匹配使用的完整单字读音表。
#[cfg(windows)]
pub fn refresh_pinyin_table_from_ime(table: sayit_sdk_host::ime_host::LoadedPinyinTable) {
    if let Ok(mut guard) = pinyin_lock().write() {
        *guard = SharedPinyinTable::Loaded(table);
    }
}

pub fn normalize_shortcut_code(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|ch| ch.is_ascii_alphabetic())
        .take(MAX_SHORTCUT_CODE_CHARS)
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

pub fn split_aliases(raw: &str, primary_trigger: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in raw.split([',', '，', '、', ';', '；', '\n']) {
        let trimmed: String = part.trim().chars().take(MAX_TRIGGER_CHARS).collect();
        if trimmed.is_empty() || trimmed == primary_trigger {
            continue;
        }
        if seen.insert(trimmed.clone()) {
            out.push(trimmed);
            if out.len() >= MAX_ALIASES {
                break;
            }
        }
    }
    out
}

pub fn normalize_snippets(raw: Vec<Snippet>) -> Vec<Snippet> {
    let mut seen_ids = HashSet::new();
    let mut out = Vec::with_capacity(raw.len().min(MAX_SNIPPETS));
    for (idx, item) in raw.into_iter().enumerate() {
        let mut id = item.id.trim().to_owned();
        if id.is_empty() || seen_ids.contains(&id) {
            let mut candidate = format!("snippet-{}", idx + 1);
            let mut n = 1usize;
            while seen_ids.contains(&candidate) {
                n += 1;
                candidate = format!("snippet-{}-{n}", idx + 1);
            }
            id = candidate;
        }
        seen_ids.insert(id.clone());
        let trigger: String = item.trigger.trim().chars().take(MAX_TRIGGER_CHARS).collect();
        let mut seen_aliases = HashSet::new();
        let mut aliases = Vec::new();
        for a in item.aliases {
            let trimmed: String = a.trim().chars().take(MAX_TRIGGER_CHARS).collect();
            if trimmed.is_empty() || trimmed == trigger {
                continue;
            }
            if seen_aliases.insert(trimmed.clone()) {
                aliases.push(trimmed);
                if aliases.len() >= MAX_ALIASES {
                    break;
                }
            }
        }
        let shortcut_code = normalize_shortcut_code(&item.shortcut_code);
        let content: String = item.content.chars().take(MAX_CONTENT_CHARS).collect();
        out.push(Snippet {
            id,
            enabled: item.enabled,
            trigger,
            aliases,
            shortcut_code,
            content,
        });
        if out.len() >= MAX_SNIPPETS {
            break;
        }
    }
    out
}

pub fn summarize_content(content: &str) -> String {
    let mut lines = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let Some(first) = lines.next() else {
        return crate::i18n::tr3("（空内容）", "（空內容）", "(Empty)").into();
    };
    let extra = lines.count();
    if extra > 0 {
        match crate::i18n::current() {
            crate::i18n::Locale::En => {
                let unit = if extra == 1 { "line" } else { "lines" };
                format!("{first}  (+{extra} {unit})")
            }
            _ => format!("{first}  (+{extra} 行)"),
        }
    } else {
        first.to_owned()
    }
}

pub fn normalize_voice_core(raw: &str) -> String {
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

pub fn strip_edge_fillers(core: &str) -> String {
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
        return core.to_owned();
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
    text.chars().any(is_cjk)
}

fn snippet_triggers<'a>(snippet: &'a Snippet) -> impl Iterator<Item = &'a str> {
    std::iter::once(snippet.trigger.as_str())
        .chain(snippet.aliases.iter().map(String::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub fn match_voice<'a>(
    raw_text: &str,
    snippets: &'a [Snippet],
    homophone_enabled: bool,
) -> Option<MatchHit<'a>> {
    let guard = pinyin_lock().read().unwrap_or_else(|e| e.into_inner());
    match_voice_with_table(raw_text, snippets, homophone_enabled, &guard)
}

fn match_voice_with_table<'a>(
    raw_text: &str,
    snippets: &'a [Snippet],
    homophone_enabled: bool,
    pinyin: &SharedPinyinTable,
) -> Option<MatchHit<'a>> {
    let input_core = normalize_voice_core(raw_text);
    if input_core.is_empty() {
        return None;
    }
    let input_trimmed = strip_edge_fillers(&input_core);

    for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
        for candidate in snippet_triggers(snippet) {
            let cand_core = normalize_voice_core(candidate);
            if !cand_core.is_empty() && cand_core == input_core {
                return Some(MatchHit {
                    snippet,
                    kind: MatchKind::Exact,
                });
            }
        }
    }

    if input_trimmed != input_core {
        for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
            for candidate in snippet_triggers(snippet) {
                let cand_core = normalize_voice_core(candidate);
                let cand_trimmed = strip_edge_fillers(&cand_core);
                if !cand_trimmed.is_empty()
                    && (cand_core == input_trimmed || cand_trimmed == input_trimmed)
                {
                    return Some(MatchHit {
                        snippet,
                        kind: MatchKind::Exact,
                    });
                }
            }
        }
    }

    if !homophone_enabled || !has_cjk(&input_trimmed) || input_trimmed.chars().count() < 2 {
        return None;
    }
    let input_py = pinyin.encode_syllables(&input_trimmed)?;
    let input_len = input_trimmed.chars().count();

    let mut matched: Option<&Snippet> = None;
    for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
        let mut hit = false;
        for candidate in snippet_triggers(snippet) {
            let cand_trimmed = strip_edge_fillers(&normalize_voice_core(candidate));
            if cand_trimmed.chars().count() != input_len || !has_cjk(&cand_trimmed) {
                continue;
            }
            if pinyin.encode_syllables(&cand_trimmed).as_ref() == Some(&input_py) {
                hit = true;
                break;
            }
        }
        if hit {
            if matched.is_some() {
                return None;
            }
            matched = Some(snippet);
        }
    }
    matched.map(|snippet| MatchHit {
        snippet,
        kind: MatchKind::Homophone,
    })
}

/// 供界面「试一试」使用：先按语音整句匹配，未命中时再尝试打字短码匹配。
pub fn test_match<'a>(
    input: &str,
    snippets: &'a [Snippet],
    homophone_enabled: bool,
) -> Option<MatchHit<'a>> {
    if let Some(hit) = match_voice(input, snippets, homophone_enabled) {
        return Some(hit);
    }
    let trimmed = input.trim();
    if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        let code = normalize_shortcut_code(trimmed);
        if let Some(snippet) = snippets
            .iter()
            .filter(|s| s.enabled && !s.content.is_empty())
            .find(|s| normalize_shortcut_code(&s.shortcut_code) == code)
        {
            return Some(MatchHit {
                snippet,
                kind: MatchKind::ShortcutCode,
            });
        }
    }
    None
}

pub fn collect_hotwords(snippets: &[Snippet], enabled: bool) -> Vec<String> {
    if !enabled || snippets.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for snippet in snippets.iter().filter(|s| s.enabled && !s.content.is_empty()) {
        for candidate in snippet_triggers(snippet) {
            if candidate.chars().count() > MAX_HOTWORD_ALIAS_CHARS {
                continue;
            }
            if seen.insert(candidate.to_owned()) {
                out.push(candidate.to_owned());
            }
        }
    }
    out
}

pub fn template_uses_clipboard(template: &str) -> bool {
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            return false;
        };
        if after[..close].trim().eq_ignore_ascii_case("clipboard") {
            return true;
        }
        rest = &after[close + 2..];
    }
    false
}

#[derive(Clone, Copy, Debug)]
pub struct LocalDateTimeParts {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub weekday: u8,
}

/// 获取当前设备本地时区的年月日时分与星期（全平台统一使用 `chrono::Local`，避免移动端回退到 UTC）。
pub fn current_local_datetime() -> LocalDateTimeParts {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    LocalDateTimeParts {
        year: now.year().max(0) as u16,
        month: now.month() as u8,
        day: now.day() as u8,
        hour: now.hour() as u8,
        minute: now.minute() as u8,
        weekday: now.weekday().num_days_from_sunday() as u8,
    }
}

pub fn weekday_for_locale(weekday: u8, locale: crate::i18n::Locale) -> &'static str {
    match locale {
        crate::i18n::Locale::En => match weekday % 7 {
            0 => "Sunday",
            1 => "Monday",
            2 => "Tuesday",
            3 => "Wednesday",
            4 => "Thursday",
            5 => "Friday",
            _ => "Saturday",
        },
        crate::i18n::Locale::ZhHans | crate::i18n::Locale::ZhHant => match weekday % 7 {
            0 => "星期日",
            1 => "星期一",
            2 => "星期二",
            3 => "星期三",
            4 => "星期四",
            5 => "星期五",
            _ => "星期六",
        },
    }
}

/// 剪贴板读取结果：明确区分有效文本、空剪贴板与权限/平台限制，禁止将失败静默替换为空字符串。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardReadResult<'a> {
    Text(&'a str),
    Empty,
    Unavailable(&'a str),
}

/// 将 NSH `clipboard_has_text` + `clipboard_text` 的返回归类为显式状态：
/// - `has_text == true` 但文本为空通常对应 iOS 粘贴权限被拒绝或系统限制；
/// - `has_text == false` 表示剪贴板当前无文本内容。
pub fn classify_nsh_clipboard_read(has_text: bool, text: &str) -> ClipboardReadResult<'_> {
    if !text.is_empty() {
        ClipboardReadResult::Text(text)
    } else if has_text {
        ClipboardReadResult::Unavailable("系统权限被拒绝或平台限制")
    } else {
        ClipboardReadResult::Empty
    }
}

/// 单次扫描渲染动态变量并严格校验 `{{clipboard}}` 可用性：
/// - 剪贴板为空或读取受限时返回明确错误，绝不静默替换为空字符串；
/// - 剪贴板文本不做二次展开，未知占位符原样保留；
/// - `{{weekday}}` 按 `locale` 输出对应语言。
pub fn render_content_checked(
    template: &str,
    now: LocalDateTimeParts,
    locale: crate::i18n::Locale,
    clipboard: ClipboardReadResult<'_>,
) -> Result<String, String> {
    if !template.contains("{{") {
        return Ok(template.to_owned());
    }

    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open_idx) = rest.find("{{") {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 2..];
        let Some(close_idx) = after_open.find("}}") else {
            out.push_str(&rest[open_idx..]);
            return Ok(out);
        };
        let token = after_open[..close_idx].trim().to_ascii_lowercase();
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
                out.push_str(weekday_for_locale(now.weekday, locale));
            }
            "clipboard" => match clipboard {
                ClipboardReadResult::Text(text) if !text.is_empty() => out.push_str(text),
                ClipboardReadResult::Text(_) | ClipboardReadResult::Empty => {
                    return Err(match locale {
                        crate::i18n::Locale::En => {
                            "Clipboard is empty; cannot expand {{clipboard}}. Original text kept."
                                .to_owned()
                        }
                        crate::i18n::Locale::ZhHant => {
                            "剪貼簿為空，無法展開 {{clipboard}}，已保留原文。".to_owned()
                        }
                        crate::i18n::Locale::ZhHans => {
                            "剪贴板为空，无法展开 {{clipboard}}，已保留原文。".to_owned()
                        }
                    });
                }
                ClipboardReadResult::Unavailable(reason) => {
                    return Err(match locale {
                        crate::i18n::Locale::En => format!(
                            "Unable to read system clipboard ({reason}); {{{{clipboard}}}} was not replaced."
                        ),
                        crate::i18n::Locale::ZhHant => format!(
                            "目前無法讀取系統剪貼簿（{reason}），未替換 {{{{clipboard}}}}。"
                        ),
                        crate::i18n::Locale::ZhHans => format!(
                            "当前无法读取系统剪贴板（{reason}），未替换 {{{{clipboard}}}}。"
                        ),
                    });
                }
            },
            _ => {
                out.push_str(&rest[open_idx..open_idx + 2 + close_idx + 2]);
            }
        }
        rest = &after_open[close_idx + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// 单次扫描渲染动态变量（`{{date}}`/`{{time}}`/`{{datetime}}`/`{{weekday}}`/`{{clipboard}}`），
/// 剪贴板文本不做二次展开，未知占位符原样保留。
pub fn render_content_with<F>(
    template: &str,
    now: LocalDateTimeParts,
    read_clipboard: F,
) -> String
where
    F: FnOnce() -> String,
{
    if !template.contains("{{") {
        return template.to_owned();
    }
    let mut clipboard_reader = Some(read_clipboard);
    let mut clipboard_cache: Option<String> = None;
    let locale = crate::i18n::current();

    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open_idx) = rest.find("{{") {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 2..];
        let Some(close_idx) = after_open.find("}}") else {
            out.push_str(&rest[open_idx..]);
            return out;
        };
        let token = after_open[..close_idx].trim().to_ascii_lowercase();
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
                out.push_str(weekday_for_locale(now.weekday, locale));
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
                out.push_str(&rest[open_idx..open_idx + 2 + close_idx + 2]);
            }
        }
        rest = &after_open[close_idx + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(windows)]
fn read_clipboard_sync() -> String {
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    struct LockGuard(HGLOBAL);
    impl Drop for LockGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = GlobalUnlock(self.0);
            }
        }
    }

    crate::windows_native::wait_clipboard_restored();
    unsafe {
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(HWND::default()).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if !opened {
            return String::new();
        }
        let _guard = ClipboardGuard;
        let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
            return String::new();
        };
        if handle.is_invalid() {
            return String::new();
        }
        let hglobal = HGLOBAL(handle.0);
        let ptr = GlobalLock(hglobal) as *const u16;
        if ptr.is_null() {
            return String::new();
        }
        let _lock = LockGuard(hglobal);
        let max_u16 = GlobalSize(hglobal) / std::mem::size_of::<u16>();
        let slice = std::slice::from_raw_parts(ptr, max_u16);
        let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        String::from_utf16_lossy(&slice[..len])
    }
}

#[cfg(target_os = "macos")]
fn read_clipboard_sync() -> String {
    crate::macos_native::wait_clipboard_restored();
    std::process::Command::new("/usr/bin/pbpaste")
        .env("LC_CTYPE", "UTF-8")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

#[cfg(any(windows, target_os = "macos"))]
pub fn render_content(template: &str) -> String {
    if !template.contains("{{") {
        return template.to_owned();
    }
    render_content_with(template, current_local_datetime(), read_clipboard_sync)
}

/// 非桌面平台不支持同步剪贴板读取，若误调同步渲染且模板包含 `{{clipboard}}`，保留原占位符绝不静默清空；
/// 移动端实际入口统一走异步 NSH 剪贴板读取 + `render_content_checked`。
#[cfg(not(any(windows, target_os = "macos")))]
pub fn render_content(template: &str) -> String {
    if !template.contains("{{") {
        return template.to_owned();
    }
    render_content_with(template, current_local_datetime(), || "{{clipboard}}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: &str, trigger: &str, aliases: &[&str], code: &str, content: &str) -> Snippet {
        Snippet {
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
        let list = vec![sample(
            "1",
            "我的邮箱",
            &["常用邮箱", "my email"],
            "yx",
            "user@example.com",
        )];

        let hit = match_voice("呃，我的邮箱啊。", &list, true).unwrap();
        assert_eq!(hit.snippet.id, "1");
        assert_eq!(hit.kind, MatchKind::Exact);

        let hit = match_voice("MyEmail!", &list, true).unwrap();
        assert_eq!(hit.snippet.id, "1");
        assert_eq!(hit.kind, MatchKind::Exact);

        assert!(match_voice("你把我的邮箱发给客户一下", &list, true).is_none());
        assert!(match_voice("别发我的邮箱", &list, true).is_none());

        let code_hit = test_match("YX", &list, true).unwrap();
        assert_eq!(code_hit.snippet.id, "1");
        assert_eq!(code_hit.kind, MatchKind::ShortcutCode);
        assert!(test_match("发 yx 123", &list, true).is_none());
        assert!(test_match("测试yx", &list, true).is_none());
    }

    #[test]
    fn homophone_match_tolerates_asr_typos_and_rejects_ambiguous_collisions() {
        let list = vec![sample("2", "公司地址", &[], "gsdz", "某某科技园")];
        let hit = match_voice("公私第止。", &list, true).unwrap();
        assert_eq!(hit.snippet.id, "2");
        assert_eq!(hit.kind, MatchKind::Homophone);

        assert!(match_voice("公私第止。", &list, false).is_none());

        let boundary = vec![sample("f", "方案", &[], "", "方案正文")];
        assert!(match_voice("反感", &boundary, true).is_none());

        let colliding = vec![
            sample("a", "公司", &[], "", "A"),
            sample("b", "公私", &[], "", "B"),
        ];
        assert!(match_voice("攻丝", &colliding, true).is_none());
        let exact = match_voice("公司。", &colliding, true).unwrap();
        assert_eq!(exact.snippet.id, "a");
        assert_eq!(exact.kind, MatchKind::Exact);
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
        let rendered = render_content_with(
            "日期：{{date}} {{TIME}}（{{weekday}}）\n完整：{{DateTime}}\n剪贴板：{{clipboard}}\n保留：{{unknown}}",
            now,
            || "含变量原文{{date}}".to_owned(),
        );
        assert_eq!(
            rendered,
            "日期：2026-12-14 17:05（星期一）\n完整：2026-12-14 17:05\n剪贴板：含变量原文{{date}}\n保留：{{unknown}}"
        );
        assert!(template_uses_clipboard("hello {{ CLIPBOARD }}"));
        assert!(!template_uses_clipboard("hello {{date}}"));
    }

    #[test]
    fn checked_renderer_handles_locales_and_never_silently_empties_clipboard() {
        let now = LocalDateTimeParts {
            year: 2026,
            month: 12,
            day: 19,
            hour: 9,
            minute: 7,
            weekday: 6,
        };
        assert_eq!(
            render_content_checked(
                "{{date}} {{time}} {{weekday}}",
                now,
                crate::i18n::Locale::En,
                ClipboardReadResult::Empty,
            )
            .unwrap(),
            "2026-12-19 09:07 Saturday"
        );
        assert_eq!(
            render_content_checked(
                "{{datetime}} {{weekday}}",
                now,
                crate::i18n::Locale::ZhHant,
                ClipboardReadResult::Empty,
            )
            .unwrap(),
            "2026-12-19 09:07 星期六"
        );
        assert_eq!(
            render_content_checked(
                "粘贴：{{clipboard}}",
                now,
                crate::i18n::Locale::ZhHans,
                ClipboardReadResult::Text("原始{{date}}"),
            )
            .unwrap(),
            "粘贴：原始{{date}}"
        );
        // 剪贴板为空或受权限限制时必须返回明确错误，绝不静默替换为空字符串
        let empty_err = render_content_checked(
            "粘贴：{{clipboard}}",
            now,
            crate::i18n::Locale::ZhHans,
            ClipboardReadResult::Empty,
        )
        .unwrap_err();
        assert!(empty_err.contains("{{clipboard}}"));

        let denied_err = render_content_checked(
            "Paste: {{clipboard}}",
            now,
            crate::i18n::Locale::En,
            ClipboardReadResult::Unavailable("permission denied"),
        )
        .unwrap_err();
        assert!(denied_err.contains("permission denied"));
        assert!(denied_err.contains("{{clipboard}}"));

        assert_eq!(
            classify_nsh_clipboard_read(false, ""),
            ClipboardReadResult::Empty
        );
        assert!(matches!(
            classify_nsh_clipboard_read(true, ""),
            ClipboardReadResult::Unavailable(_)
        ));
        assert_eq!(
            classify_nsh_clipboard_read(true, "hello"),
            ClipboardReadResult::Text("hello")
        );
        let local_now = current_local_datetime();
        assert!(local_now.year >= 2024);
        assert!((1..=12).contains(&local_now.month));
        assert!((1..=31).contains(&local_now.day));
        assert!(local_now.weekday < 7);
    }

    #[test]
    fn collects_hotwords_and_normalizes_legacy_snippets() {
        let list = normalize_snippets(vec![
            Snippet {
                id: String::new(),
                enabled: true,
                trigger: " 开票信息 ".into(),
                aliases: vec![
                    "开发票".into(),
                    "开票信息".into(),
                    "开发票".into(),
                    "超过十六个字符的超长别名不应该进热词表".into(),
                ],
                shortcut_code: " KP-12 ".into(),
                content: "税号...".into(),
            },
            Snippet {
                id: String::new(),
                enabled: false,
                trigger: "已禁用".into(),
                aliases: vec![],
                shortcut_code: String::new(),
                content: "x".into(),
            },
            Snippet {
                id: "snippet-1".into(),
                enabled: true,
                trigger: "空正文".into(),
                aliases: vec![],
                shortcut_code: String::new(),
                content: String::new(),
            },
        ]);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, "snippet-1");
        assert_eq!(list[0].trigger, "开票信息");
        assert_eq!(list[0].shortcut_code, "kp");
        assert_eq!(list[0].aliases.len(), 2);
        assert_ne!(list[2].id, list[0].id);

        assert_eq!(collect_hotwords(&list, true), vec!["开票信息", "开发票"]);
        assert!(collect_hotwords(&list, false).is_empty());
    }

    #[test]
    fn refresh_pinyin_table_enables_rare_cjk_homophone_matching() {
        let list = vec![sample("rare", "哲昆", &[], "", "展开正文")];
        assert!(match_voice("喆堃", &list, true).is_none());

        refresh_pinyin_table_from_readings([
            ('喆', "zhe".to_string()),
            ('堃', "KUN".to_string()),
        ]);
        let hit = match_voice("喆堃", &list, true).expect("刷新单字读音后应命中生僻字同音短语");
        assert_eq!(hit.snippet.id, "rare");
        assert_eq!(hit.kind, MatchKind::Homophone);

        refresh_pinyin_table();
        assert!(match_voice("喆堃", &list, true).is_none());
    }
}
