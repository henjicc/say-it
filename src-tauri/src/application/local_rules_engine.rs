//! 统一的本地规则执行引擎（查找替换 + 正则表达式 + 上下文黑名单）。
//!
//! 供「语音输入本地规则」与「实时字幕过滤」共用同一套底层引擎，但各自维护独立规则表与执行选项：
//! - 听写本地规则：精确查找替换 + 预置标点归一化 + 正则替换 + 输出 trim；
//! - 实时字幕过滤：在相同 `LocalRule` 管道上开启词内分隔符/全半角宽容查找、默认遮挡兜底与流式防闪烁（holdback）。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use fancy_regex::{Captures, RegexBuilder};
use serde::Deserialize;

pub(crate) use crate::application::local_rules_schema::{
    is_ignorable_separator, to_halfwidth, validate_rule_flags, LocalRule,
};

#[derive(Clone, Debug)]
pub(crate) enum DefaultFindMask {
    Stars,
    Custom(String),
}

#[derive(Clone, Debug)]
pub(crate) struct ApplyOptions {
    pub(crate) trim_output: bool,
    pub(crate) fuzzy_find: bool,
    pub(crate) default_find_mask: Option<DefaultFindMask>,
    pub(crate) holdback: bool,
    pub(crate) builtin_punctuation_merge: bool,
    /// 为 true 时，单条正则编译或执行报错会跳过该条而不是中断整段文本（适合实时字幕流）。
    pub(crate) skip_broken_regex: bool,
}

impl ApplyOptions {
    pub(crate) fn dictation() -> Self {
        Self {
            trim_output: true,
            fuzzy_find: false,
            default_find_mask: None,
            holdback: false,
            builtin_punctuation_merge: true,
            skip_broken_regex: false,
        }
    }

    pub(crate) fn subtitle_filter(
        mask_mode: &str,
        custom_mask: &str,
        is_partial: bool,
        holdback_enabled: bool,
    ) -> Self {
        let default_mask = if mask_mode == "custom" {
            DefaultFindMask::Custom(custom_mask.to_string())
        } else {
            DefaultFindMask::Stars
        };
        Self {
            trim_output: false,
            fuzzy_find: true,
            default_find_mask: Some(default_mask),
            holdback: is_partial && holdback_enabled,
            builtin_punctuation_merge: false,
            skip_broken_regex: true,
        }
    }
}

pub(crate) fn validate_local_rule(rule: &LocalRule) -> Result<(), String> {
    if rule.is_find_mode() {
        validate_rule_flags(rule)?;
        return Ok(());
    }
    if rule.pattern.is_empty() {
        return Ok(());
    }
    compile_rule(rule).map(|_| ())
}

pub(crate) fn compile_rule(rule: &LocalRule) -> Result<Arc<fancy_regex::Regex>, String> {
    static REGEX_CACHE: OnceLock<Mutex<HashMap<(String, String, String), Arc<fancy_regex::Regex>>>> =
        OnceLock::new();
    let raw = &rule.pattern;
    let key = (rule.mode.clone(), raw.clone(), rule.flags.clone());
    let cache = REGEX_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&key) {
            return Ok(cached.clone());
        }
    }
    let prefix = validate_rule_flags(rule)?;
    let compiled = Arc::new(
        RegexBuilder::new(&(prefix + raw))
            .backtrack_limit(1_000_000)
            .build()
            .map_err(|e| format!("规则 {} 不兼容：{e}", rule.id))?,
    );
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 2048 {
            guard.clear();
        }
        guard.insert(key, compiled.clone());
    }
    Ok(compiled)
}

fn is_ascii_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn first_char_lower(s: &str) -> Option<char> {
    s.chars().next().map(|c| c.to_lowercase().next().unwrap_or(c))
}

#[derive(Clone, Debug)]
struct ContextTerm {
    raw: String,
    lower_chars: Vec<char>,
    ascii_only: bool,
    starts_word: bool,
    ends_word: bool,
}

impl ContextTerm {
    fn new(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let first = trimmed.chars().next()?;
        let last = trimmed.chars().last()?;
        let ascii_only = trimmed.is_ascii();
        let lower_chars = if ascii_only {
            Vec::new()
        } else {
            trimmed.to_lowercase().chars().collect()
        };
        Some(Self {
            raw: trimmed.to_string(),
            lower_chars,
            ascii_only,
            starts_word: is_ascii_word_char(first),
            ends_word: is_ascii_word_char(last),
        })
    }

    fn matches_at(&self, text: &str, byte_idx: usize, ignore_case: bool) -> Option<usize> {
        if self.starts_word {
            if let Some(prev) = text[..byte_idx].chars().next_back() {
                if is_ascii_word_char(prev) {
                    return None;
                }
            }
        }
        let rest = &text[byte_idx..];
        let matched_len = if !ignore_case {
            if rest.starts_with(&self.raw) {
                self.raw.len()
            } else {
                return None;
            }
        } else if self.ascii_only {
            let need = self.raw.len();
            if rest.len() < need || !rest.is_char_boundary(need) {
                return None;
            }
            if !rest[..need].eq_ignore_ascii_case(&self.raw) {
                return None;
            }
            need
        } else {
            let mut rest_iter = rest.char_indices();
            let mut matched = 0usize;
            let mut target_idx = 0usize;
            while target_idx < self.lower_chars.len() {
                let (offset, ch) = rest_iter.next()?;
                for lc in ch.to_lowercase() {
                    if target_idx >= self.lower_chars.len() || lc != self.lower_chars[target_idx] {
                        return None;
                    }
                    target_idx += 1;
                }
                matched = offset + ch.len_utf8();
            }
            matched
        };
        let end_idx = byte_idx + matched_len;
        if self.ends_word {
            if let Some(next) = text[end_idx..].chars().next() {
                if is_ascii_word_char(next) {
                    return None;
                }
            }
        }
        Some(end_idx)
    }

    fn exists_in(&self, text: &str) -> bool {
        let Some(first_lower) = first_char_lower(&self.raw) else {
            return false;
        };
        for (byte_idx, ch) in text.char_indices() {
            let ch_lower = ch.to_lowercase().next().unwrap_or(ch);
            if ch_lower == first_lower && self.matches_at(text, byte_idx, true).is_some() {
                return true;
            }
        }
        false
    }
}

struct CompiledFindRule {
    replacement: String,
    blacklist: Vec<ContextTerm>,
}

struct CompiledFindTerm {
    matcher: ContextTerm,
    ignore_case: bool,
    rule_idx: usize,
    char_len: usize,
    order: usize,
}

struct CompiledFindBatch {
    rules: Vec<CompiledFindRule>,
    buckets: HashMap<char, Vec<CompiledFindTerm>>,
}

impl CompiledFindBatch {
    fn compile(rules: &[&LocalRule]) -> Self {
        let mut compiled_rules = Vec::with_capacity(rules.len());
        let mut buckets: HashMap<char, Vec<CompiledFindTerm>> = HashMap::new();
        let mut order = 0usize;
        for rule in rules {
            let rule_idx = compiled_rules.len();
            let ignore_case = rule.flags.contains('i');
            let blacklist = rule
                .blacklist
                .iter()
                .filter_map(|item| ContextTerm::new(item))
                .collect();
            compiled_rules.push(CompiledFindRule {
                replacement: rule.replacement.clone(),
                blacklist,
            });
            let mut terms = Vec::with_capacity(1 + rule.aliases.len());
            if !rule.find.is_empty() {
                terms.push(rule.find.as_str());
            }
            for alias in &rule.aliases {
                let trimmed = alias.trim();
                if !trimmed.is_empty() {
                    terms.push(trimmed);
                }
            }
            for raw in terms {
                let Some(matcher) = ContextTerm::new(raw) else {
                    continue;
                };
                let Some(key) = first_char_lower(&matcher.raw) else {
                    continue;
                };
                let char_len = matcher.raw.chars().count();
                buckets.entry(key).or_default().push(CompiledFindTerm {
                    matcher,
                    ignore_case,
                    rule_idx,
                    char_len,
                    order,
                });
                order += 1;
            }
        }
        for terms in buckets.values_mut() {
            terms.sort_by(|a, b| b.char_len.cmp(&a.char_len).then_with(|| a.order.cmp(&b.order)));
        }
        Self {
            rules: compiled_rules,
            buckets,
        }
    }

    fn apply(&self, text: &str) -> String {
        if self.buckets.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let mut blacklist_cache: Vec<Option<bool>> = vec![None; self.rules.len()];
        let mut out: Option<String> = None;
        let mut last = 0usize;
        let mut iter = text.char_indices().peekable();
        while let Some((byte_idx, ch)) = iter.next() {
            let key = ch.to_lowercase().next().unwrap_or(ch);
            let Some(candidates) = self.buckets.get(&key) else {
                continue;
            };
            let mut matched: Option<(usize, usize)> = None;
            for candidate in candidates {
                let Some(end_idx) =
                    candidate
                        .matcher
                        .matches_at(text, byte_idx, candidate.ignore_case)
                else {
                    continue;
                };
                let rule_idx = candidate.rule_idx;
                let blocked = *blacklist_cache[rule_idx].get_or_insert_with(|| {
                    self.rules[rule_idx]
                        .blacklist
                        .iter()
                        .any(|term| term.exists_in(text))
                });
                if blocked {
                    continue;
                }
                matched = Some((end_idx, rule_idx));
                break;
            }
            if let Some((end_idx, rule_idx)) = matched {
                let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
                buf.push_str(&text[last..byte_idx]);
                buf.push_str(&self.rules[rule_idx].replacement);
                last = end_idx;
                while iter.peek().is_some_and(|&(next_idx, _)| next_idx < end_idx) {
                    iter.next();
                }
            }
        }
        match out {
            Some(mut buf) => {
                buf.push_str(&text[last..]);
                buf
            }
            None => text.to_string(),
        }
    }
}

fn find_batch_fingerprint(rules: &[&LocalRule]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    rules.len().hash(&mut hasher);
    for rule in rules {
        rule.find.hash(&mut hasher);
        rule.aliases.hash(&mut hasher);
        rule.blacklist.hash(&mut hasher);
        rule.flags.hash(&mut hasher);
        rule.replacement.hash(&mut hasher);
    }
    hasher.finish()
}

fn compiled_find_batch(rules: &[&LocalRule]) -> Arc<CompiledFindBatch> {
    static FIND_BATCH_CACHE: OnceLock<Mutex<HashMap<u64, Arc<CompiledFindBatch>>>> =
        OnceLock::new();
    let fingerprint = find_batch_fingerprint(rules);
    let cache = FIND_BATCH_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&fingerprint) {
            return cached.clone();
        }
    }
    let compiled = Arc::new(CompiledFindBatch::compile(rules));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 16 {
            guard.clear();
        }
        guard.insert(fingerprint, compiled.clone());
    }
    compiled
}

// ---- 模糊分隔符 / 全半角宽容查找 + 流式防闪烁（供实时字幕过滤使用）----

#[derive(Clone, Copy, Debug)]
struct NormChar {
    ch: char,
    raw_hw: char,
    byte_start: usize,
    byte_end: usize,
}

fn normalize_stream(text: &str) -> Vec<NormChar> {
    let mut out = Vec::with_capacity(text.len());
    for (byte_start, raw) in text.char_indices() {
        let byte_end = byte_start + raw.len_utf8();
        let hw = to_halfwidth(raw);
        if hw == '\n' || hw == '\r' {
            out.push(NormChar {
                ch: '\n',
                raw_hw: '\n',
                byte_start,
                byte_end,
            });
            continue;
        }
        if is_ignorable_separator(hw) {
            continue;
        }
        for lower in hw.to_lowercase() {
            out.push(NormChar {
                ch: lower,
                raw_hw: hw,
                byte_start,
                byte_end,
            });
        }
    }
    out
}

fn left_ascii_boundary_ok(text: &str, byte_start: usize, starts_ascii_alnum: bool) -> bool {
    if !starts_ascii_alnum || byte_start == 0 {
        return true;
    }
    let Some(prev) = text[..byte_start].chars().next_back() else {
        return true;
    };
    !to_halfwidth(prev).is_ascii_alphanumeric()
}

fn right_ascii_boundary_ok(text: &str, byte_end: usize, ends_ascii_alnum: bool) -> bool {
    if !ends_ascii_alnum || byte_end >= text.len() {
        return true;
    }
    let Some(next) = text[byte_end..].chars().next() else {
        return true;
    };
    !to_halfwidth(next).is_ascii_alphanumeric()
}

struct FuzzyFindPattern {
    lower_chars: Vec<char>,
    raw_hw_chars: Vec<char>,
    ignore_case: bool,
    starts_ascii_alnum: bool,
    ends_ascii_alnum: bool,
    rule_idx: usize,
}

struct CompiledFuzzyFindBatch {
    rules: Vec<CompiledFindRule>,
    patterns: Vec<FuzzyFindPattern>,
    max_pattern_len: usize,
}

impl CompiledFuzzyFindBatch {
    fn compile(rules: &[&LocalRule]) -> Self {
        let mut compiled_rules = Vec::with_capacity(rules.len());
        let mut patterns = Vec::new();
        for rule in rules {
            let rule_idx = compiled_rules.len();
            let ignore_case = rule.flags.contains('i');
            let blacklist = rule
                .blacklist
                .iter()
                .filter_map(|item| ContextTerm::new(item))
                .collect();
            compiled_rules.push(CompiledFindRule {
                replacement: rule.replacement.clone(),
                blacklist,
            });
            let mut terms = Vec::with_capacity(1 + rule.aliases.len());
            if !rule.find.is_empty() {
                terms.push(rule.find.as_str());
            }
            for alias in &rule.aliases {
                let trimmed = alias.trim();
                if !trimmed.is_empty() {
                    terms.push(trimmed);
                }
            }
            for phrase in terms {
                let items: Vec<NormChar> = normalize_stream(phrase)
                    .into_iter()
                    .filter(|item| item.ch != '\n')
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let lower_chars: Vec<char> = items.iter().map(|i| i.ch).collect();
                let raw_hw_chars: Vec<char> = items.iter().map(|i| i.raw_hw).collect();
                let starts_ascii_alnum = lower_chars[0].is_ascii_alphanumeric();
                let ends_ascii_alnum = lower_chars
                    .last()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
                patterns.push(FuzzyFindPattern {
                    lower_chars,
                    raw_hw_chars,
                    ignore_case,
                    starts_ascii_alnum,
                    ends_ascii_alnum,
                    rule_idx,
                });
            }
        }
        patterns.sort_by(|a, b| b.lower_chars.len().cmp(&a.lower_chars.len()));
        let max_pattern_len = patterns.first().map_or(0, |p| p.lower_chars.len());
        Self {
            rules: compiled_rules,
            patterns,
            max_pattern_len,
        }
    }

    fn replacement_for(&self, pattern: &FuzzyFindPattern, default_mask: Option<&DefaultFindMask>) -> String {
        let explicit = &self.rules[pattern.rule_idx].replacement;
        if !explicit.is_empty() {
            return explicit.clone();
        }
        match default_mask {
            Some(DefaultFindMask::Custom(mask)) => mask.clone(),
            Some(DefaultFindMask::Stars) => "*".repeat(pattern.lower_chars.len().clamp(3, 6)),
            None => String::new(),
        }
    }

    fn apply(
        &self,
        text: &str,
        default_mask: Option<&DefaultFindMask>,
        holdback: bool,
    ) -> String {
        if self.patterns.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let norm = normalize_stream(text);
        if norm.is_empty() {
            return text.to_string();
        }

        let mut blacklist_cache: Vec<Option<bool>> = vec![None; self.rules.len()];
        let is_blocked = |rule_idx: usize, cache: &mut [Option<bool>]| -> bool {
            *cache[rule_idx].get_or_insert_with(|| {
                self.rules[rule_idx]
                    .blacklist
                    .iter()
                    .any(|term| term.exists_in(text))
            })
        };

        let mut output = String::with_capacity(text.len());
        let mut raw_cursor = 0usize;
        let mut idx = 0usize;
        let mut last_match_norm_end = 0usize;

        while idx < norm.len() {
            if norm[idx].ch == '\n' {
                idx += 1;
                continue;
            }
            let mut matched: Option<(&FuzzyFindPattern, usize)> = None;
            for pattern in &self.patterns {
                let len = pattern.lower_chars.len();
                if idx + len > norm.len() {
                    continue;
                }
                if !left_ascii_boundary_ok(text, norm[idx].byte_start, pattern.starts_ascii_alnum) {
                    continue;
                }
                let mut same = true;
                for offset in 0..len {
                    let hit = if pattern.ignore_case {
                        norm[idx + offset].ch == pattern.lower_chars[offset]
                    } else {
                        norm[idx + offset].raw_hw == pattern.raw_hw_chars[offset]
                    };
                    if !hit {
                        same = false;
                        break;
                    }
                }
                if !same {
                    continue;
                }
                let end_byte = norm[idx + len - 1].byte_end;
                if !right_ascii_boundary_ok(text, end_byte, pattern.ends_ascii_alnum) {
                    continue;
                }
                if is_blocked(pattern.rule_idx, &mut blacklist_cache) {
                    continue;
                }
                matched = Some((pattern, len));
                break;
            }
            if let Some((pattern, len)) = matched {
                let start_byte = norm[idx].byte_start;
                let end_byte = norm[idx + len - 1].byte_end;
                if start_byte > raw_cursor {
                    output.push_str(&text[raw_cursor..start_byte]);
                }
                output.push_str(&self.replacement_for(pattern, default_mask));
                raw_cursor = end_byte;
                idx += len;
                last_match_norm_end = idx;
            } else {
                idx += 1;
            }
        }

        let mut tail_cut_byte = text.len();
        if holdback && self.max_pattern_len > 1 {
            let search_start =
                last_match_norm_end.max(norm.len().saturating_sub(self.max_pattern_len - 1));
            for k in search_start..norm.len() {
                if norm[k].ch == '\n' {
                    continue;
                }
                let tail_slice = &norm[k..];
                if tail_slice.iter().any(|item| item.ch == '\n') {
                    continue;
                }
                let suf_len = tail_slice.len();
                let is_prefix = self.patterns.iter().any(|pattern| {
                    pattern.lower_chars.len() > suf_len
                        && left_ascii_boundary_ok(
                            text,
                            norm[k].byte_start,
                            pattern.starts_ascii_alnum,
                        )
                        && !is_blocked(pattern.rule_idx, &mut blacklist_cache)
                        && tail_slice.iter().enumerate().all(|(i, item)| {
                            if pattern.ignore_case {
                                item.ch == pattern.lower_chars[i]
                            } else {
                                item.raw_hw == pattern.raw_hw_chars[i]
                            }
                        })
                });
                if is_prefix {
                    tail_cut_byte = norm[k].byte_start;
                    break;
                }
            }
        }

        if tail_cut_byte > raw_cursor {
            let slice = &text[raw_cursor..tail_cut_byte];
            if tail_cut_byte < text.len() {
                output.push_str(slice.trim_end_matches(|c: char| c != '\n' && c.is_whitespace()));
            } else {
                output.push_str(slice);
            }
        }
        output
    }
}

fn compiled_fuzzy_find_batch(rules: &[&LocalRule]) -> Arc<CompiledFuzzyFindBatch> {
    static FUZZY_BATCH_CACHE: OnceLock<Mutex<HashMap<u64, Arc<CompiledFuzzyFindBatch>>>> =
        OnceLock::new();
    let fingerprint = find_batch_fingerprint(rules);
    let cache = FUZZY_BATCH_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&fingerprint) {
            return cached.clone();
        }
    }
    let compiled = Arc::new(CompiledFuzzyFindBatch::compile(rules));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 16 {
            guard.clear();
        }
        guard.insert(fingerprint, compiled.clone());
    }
    compiled
}

fn rule_blacklisted_in_text(blacklist: &[String], text: &str) -> bool {
    blacklist
        .iter()
        .filter_map(|item| ContextTerm::new(item))
        .any(|term| term.exists_in(text))
}

/// 内置「合并连续标点」规则的判定依据，与前端共用 `shared/builtin-punctuation-rule.json`。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BuiltinPunctuationRule {
    pub(crate) id: String,
    pub(crate) flags: String,
    pub(crate) replacement: String,
    pub(crate) patterns: Vec<String>,
}

pub(crate) static BUILTIN_PUNCTUATION_RULE: LazyLock<BuiltinPunctuationRule> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../shared/builtin-punctuation-rule.json"
    ))
    .expect("shared/builtin-punctuation-rule.json 解析失败")
});

/// 这条规则是否仍是**未被改写过的**内置标点合并规则。
pub(crate) fn is_builtin_punctuation_merge_rule(rule: &LocalRule) -> bool {
    let builtin = &*BUILTIN_PUNCTUATION_RULE;
    rule.id == builtin.id
        && !rule.is_find_mode()
        && rule.flags == builtin.flags
        && rule.replacement == builtin.replacement
        && builtin.patterns.iter().any(|pattern| *pattern == rule.pattern)
}

/// 统一规则执行管道：连续 `find` 规则合批单趟扫描，`regex` 规则走 `fancy_regex`（支持 `$1` 与黑名单）。
pub(crate) fn apply_local_rules(
    text: &str,
    rules: &[LocalRule],
    options: &ApplyOptions,
) -> Result<String, String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    let mut out = text.to_string();
    let enabled_rules: Vec<&LocalRule> = rules.iter().filter(|r| r.enabled).collect();
    let mut idx = 0usize;
    while idx < enabled_rules.len() {
        if enabled_rules[idx].is_find_mode() {
            let start = idx;
            while idx < enabled_rules.len() && enabled_rules[idx].is_find_mode() {
                if !options.skip_broken_regex {
                    validate_rule_flags(enabled_rules[idx])?;
                }
                idx += 1;
            }
            if options.fuzzy_find {
                let batch = compiled_fuzzy_find_batch(&enabled_rules[start..idx]);
                out = batch.apply(&out, options.default_find_mask.as_ref(), options.holdback);
            } else {
                let batch = compiled_find_batch(&enabled_rules[start..idx]);
                out = batch.apply(&out);
            }
            continue;
        }
        let rule = enabled_rules[idx];
        idx += 1;
        if rule.pattern.is_empty() {
            continue;
        }
        if !rule.blacklist.is_empty() && rule_blacklisted_in_text(&rule.blacklist, &out) {
            continue;
        }
        let regex = match compile_rule(rule) {
            Ok(re) => re,
            Err(err) if options.skip_broken_regex => {
                eprintln!("[local-rules] 跳过无效正则规则：{}", err);
                continue;
            }
            Err(err) => return Err(err),
        };
        let global = rule.flags.contains('g');
        let mut next: Option<String> = None;
        let mut last = 0;
        let mut failed = false;
        for found in regex.captures_iter(&out) {
            let caps = match found {
                Ok(caps) => caps,
                Err(err) if options.skip_broken_regex => {
                    eprintln!("[local-rules] 正则规则 {} 执行跳过：{err}", rule.id);
                    failed = true;
                    break;
                }
                Err(err) => return Err(format!("规则 {} 执行失败：{err}", rule.id)),
            };
            let m = caps.get(0).unwrap();
            let buf = next.get_or_insert_with(|| String::with_capacity(out.len()));
            buf.push_str(&out[last..m.start()]);
            if options.builtin_punctuation_merge && is_builtin_punctuation_merge_rule(rule) {
                buf.push_str(&normalize_punctuation(m.as_str()));
            } else {
                buf.push_str(&expand_replacement(&rule.replacement, &caps, &out));
            }
            last = m.end();
            if !global {
                break;
            }
        }
        if !failed {
            if let Some(mut buf) = next {
                buf.push_str(&out[last..]);
                out = buf;
            }
        }
    }
    Ok(if options.trim_output {
        out.trim().to_string()
    } else {
        out
    })
}

/// 合并一串连续标点，与前端 `normalizePunctuationCluster` 逐条对应。
fn normalize_punctuation(value: &str) -> String {
    let mut tokens: Vec<&str> = Vec::new();
    let mut rest = value;
    while let Some(ch) = rest.chars().next() {
        let len = if rest.starts_with("……") {
            "……".len()
        } else if rest.starts_with("...") {
            3
        } else {
            ch.len_utf8()
        };
        if ch != ' ' && ch != '\t' {
            tokens.push(&rest[..len]);
        }
        rest = &rest[len..];
    }
    if tokens.len() <= 1 {
        return tokens.concat();
    }
    let is_ellipsis = |token: &str| token == "……" || token == "...";
    let is_question = |token: &str| token == "？" || token == "?";
    let is_exclamation = |token: &str| token == "！" || token == "!";
    let has_ellipsis = tokens.iter().any(|token| is_ellipsis(token));
    let mut out = String::new();
    let (mut saw_question, mut saw_exclamation) = (false, false);
    for token in &tokens {
        if has_ellipsis && is_ellipsis(token) {
            out.push_str(token);
        } else if is_question(token) {
            if !saw_question {
                out.push_str(token);
            }
            saw_question = true;
        } else if is_exclamation(token) {
            if !saw_exclamation {
                out.push_str(token);
            }
            saw_exclamation = true;
        }
    }
    if has_ellipsis || !out.is_empty() {
        return out;
    }
    let rank = |token: &str| match token {
        "，" | "," | "、" => 1,
        "；" | ";" | "：" | ":" => 2,
        "。" | "．" | "." => 3,
        _ => -1,
    };
    let mut winner = "";
    let mut best = -1;
    for token in tokens {
        if rank(token) >= best {
            winner = token;
            best = rank(token);
        }
    }
    winner.to_string()
}

fn expand_replacement(replacement: &str, caps: &Captures<'_>, source: &str) -> String {
    let whole = caps.get(0).unwrap();
    let chars: Vec<char> = replacement.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' || i + 1 >= chars.len() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        match chars[i + 1] {
            '$' => {
                out.push('$');
                i += 2
            }
            '&' => {
                out.push_str(whole.as_str());
                i += 2
            }
            '`' => {
                out.push_str(&source[..whole.start()]);
                i += 2
            }
            '\'' => {
                out.push_str(&source[whole.end()..]);
                i += 2
            }
            '<' => {
                if let Some(end) = chars[i + 2..].iter().position(|c| *c == '>') {
                    let end = i + 2 + end;
                    let name: String = chars[i + 2..end].iter().collect();
                    if let Some(m) = caps.name(&name) {
                        out.push_str(m.as_str())
                    }
                    i = end + 1
                } else {
                    out.push('$');
                    i += 1
                }
            }
            c if c.is_ascii_digit() => {
                let mut j = i + 1;
                let mut n = 0usize;
                while j < chars.len() && j < i + 3 && chars[j].is_ascii_digit() {
                    n = n * 10 + chars[j].to_digit(10).unwrap() as usize;
                    j += 1;
                }
                if let Some(m) = caps.get(n) {
                    out.push_str(m.as_str())
                }
                i = j
            }
            _ => {
                out.push('$');
                i += 1
            }
        }
    }
    out
}
