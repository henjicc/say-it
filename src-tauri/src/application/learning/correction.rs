use similar::{ChangeTag, TextDiff};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReplacementCandidate {
    pub(super) before: String,
    pub(super) after: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Classification {
    pub(super) kind: &'static str,
    pub(super) candidates: Vec<ReplacementCandidate>,
}

fn is_format_char(value: char) -> bool {
    value.is_whitespace()
}

fn is_punctuation_char(value: char) -> bool {
    value.is_ascii_punctuation()
        || matches!(
            value as u32,
            0x2000..=0x206f | 0x3000..=0x303f | 0xff00..=0xff65
        )
}

fn ascii_token_tail(value: &str) -> &str {
    let start = value
        .char_indices()
        .rev()
        .take_while(|(_, character)| character.is_ascii_alphanumeric() || *character == '_')
        .map(|(index, _)| index)
        .last()
        .unwrap_or(value.len());
    &value[start..]
}

fn ascii_token_head(value: &str) -> &str {
    let end = value
        .char_indices()
        .take_while(|(_, character)| character.is_ascii_alphanumeric() || *character == '_')
        .map(|(index, character)| index + character.len_utf8())
        .last()
        .unwrap_or(0);
    &value[..end]
}

fn expand_single_ascii_token(before: &str, after: &str, groups: &mut [ReplacementCandidate]) {
    let [candidate] = groups else { return };
    let (Some(before_start), Some(after_start)) =
        (before.find(&candidate.before), after.find(&candidate.after))
    else {
        return;
    };
    let left_before = ascii_token_tail(&before[..before_start]);
    let left_after = ascii_token_tail(&after[..after_start]);
    let before_end = before_start + candidate.before.len();
    let after_end = after_start + candidate.after.len();
    let right_before = ascii_token_head(&before[before_end..]);
    let right_after = ascii_token_head(&after[after_end..]);
    if !left_before.is_empty() && left_before == left_after {
        candidate.before.insert_str(0, left_before);
        candidate.after.insert_str(0, left_after);
    }
    if !right_before.is_empty() && right_before == right_after {
        candidate.before.push_str(right_before);
        candidate.after.push_str(right_after);
    }
}

pub(super) fn has_sensitive_content(value: &str) -> bool {
    let lowered = value.to_ascii_lowercase();
    if lowered.contains("http://")
        || lowered.contains("https://")
        || lowered.contains("www.")
        || lowered.contains("api_key")
        || lowered.contains("apikey")
        || lowered.contains("password")
        || lowered.contains("token=")
    {
        return true;
    }
    if value.split_whitespace().any(|part| {
        let at = part.find('@');
        at.is_some_and(|index| index > 0 && part[index + 1..].contains('.'))
    }) {
        return true;
    }
    let mut digit_run = 0usize;
    for value in value.chars() {
        if value.is_ascii_digit() {
            digit_run += 1;
            if digit_run >= 6 {
                return true;
            }
        } else if !matches!(value, '-' | ' ' | '(' | ')') {
            digit_run = 0;
        }
    }
    false
}

pub(super) fn classify_correction(before: &str, after: &str) -> Classification {
    if before == after || before.trim().is_empty() || after.trim().is_empty() {
        return Classification {
            kind: "unknown",
            candidates: Vec::new(),
        };
    }
    if has_sensitive_content(before) || has_sensitive_content(after) {
        return Classification {
            kind: "sensitive",
            candidates: Vec::new(),
        };
    }
    let mut equal_chars = 0usize;
    let mut groups: Vec<ReplacementCandidate> = Vec::new();
    let mut deleted = String::new();
    let mut inserted = String::new();
    let flush =
        |groups: &mut Vec<ReplacementCandidate>, deleted: &mut String, inserted: &mut String| {
            if !deleted.is_empty() || !inserted.is_empty() {
                groups.push(ReplacementCandidate {
                    before: std::mem::take(deleted),
                    after: std::mem::take(inserted),
                });
            }
        };
    for change in TextDiff::from_chars(before, after).iter_all_changes() {
        match change.tag() {
            ChangeTag::Equal => {
                flush(&mut groups, &mut deleted, &mut inserted);
                equal_chars += change.value().chars().count();
            }
            ChangeTag::Delete => deleted.push_str(change.value()),
            ChangeTag::Insert => inserted.push_str(change.value()),
        }
    }
    flush(&mut groups, &mut deleted, &mut inserted);
    expand_single_ascii_token(before, after, &mut groups);
    let changed = groups
        .iter()
        .flat_map(|group| group.before.chars().chain(group.after.chars()))
        .collect::<Vec<_>>();
    if !changed.is_empty() && changed.iter().all(|value| is_format_char(*value)) {
        return Classification {
            kind: "format",
            candidates: groups,
        };
    }
    if !changed.is_empty()
        && changed
            .iter()
            .all(|value| is_format_char(*value) || is_punctuation_char(*value))
    {
        return Classification {
            kind: "punctuation",
            candidates: groups,
        };
    }
    let total = before.chars().count().max(after.chars().count()).max(1);
    let changed_max = groups
        .iter()
        .map(|group| {
            group
                .before
                .chars()
                .count()
                .max(group.after.chars().count())
        })
        .max()
        .unwrap_or(0);
    let edit_ratio = 1.0 - equal_chars as f64 / total as f64;
    let all_replacements = groups
        .iter()
        .all(|group| !group.before.is_empty() && !group.after.is_empty());
    if groups.len() <= 2
        && all_replacements
        && changed_max <= 48
        && edit_ratio <= 0.30
        && equal_chars as f64 / total as f64 >= 0.70
    {
        return Classification {
            kind: "lexical",
            candidates: groups,
        };
    }
    if groups.len() > 2 || changed_max > 80 || edit_ratio > 0.30 {
        Classification {
            kind: "rewrite",
            candidates: groups,
        }
    } else {
        Classification {
            kind: "style",
            candidates: groups,
        }
    }
}

fn match_is_protected(text: &str, start: usize, end: usize, pattern: &str) -> bool {
    if text[..start]
        .chars()
        .filter(|character| *character == '`')
        .count()
        % 2
        == 1
    {
        return true;
    }
    let bytes = text.as_bytes();
    let token_start = bytes[..start]
        .iter()
        .rposition(|value| value.is_ascii_whitespace())
        .map(|index| index + 1)
        .unwrap_or(0);
    let token_end = bytes[end..]
        .iter()
        .position(|value| value.is_ascii_whitespace())
        .map(|index| end + index)
        .unwrap_or(text.len());
    let token = text.get(token_start..token_end).unwrap_or_default();
    if has_sensitive_content(token) || token.contains('`') {
        return true;
    }
    if pattern
        .chars()
        .next()
        .is_some_and(|value| value.is_ascii_alphanumeric())
    {
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if before.is_some_and(|value| value.is_ascii_alphanumeric() || value == '_')
            || after.is_some_and(|value| value.is_ascii_alphanumeric() || value == '_')
        {
            return true;
        }
    }
    false
}

pub(super) fn replace_once_safe(text: &str, before: &str, after: &str) -> Option<String> {
    for (start, _) in text.match_indices(before) {
        let end = start + before.len();
        if match_is_protected(text, start, end, before) {
            continue;
        }
        let mut output = String::with_capacity(text.len() + after.len());
        output.push_str(&text[..start]);
        output.push_str(after);
        output.push_str(&text[end..]);
        return Some(output);
    }
    None
}
