//! 屏幕上下文文本的本地基础脱敏（零外部依赖纯扫描实现）。
//!
//! 在用户开启脱敏时（默认开启），于文本送往本地/云端润色或写调试日志前，
//! 遮蔽高置信度的密钥、Token、中国大陆手机号、身份证号与通过 Luhn 校验的银行卡号，
//! 尽量避免误伤普通版本号、端口、时间戳或代码标识符。

const KEY_PREFIXES: &[(&str, usize)] = &[
    ("sk-proj-", 16),
    ("sk-ant-", 16),
    ("sk-", 16),
    ("gsk_", 20),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("AIza", 20),
    ("xoxb-", 16),
    ("xoxa-", 16),
    ("xoxp-", 16),
    ("xoxr-", 16),
    ("xoxs-", 16),
    ("AKIA", 16),
];

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_bearer_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-')
}

fn is_word_boundary_before(bytes: &[u8], i: usize) -> bool {
    i == 0 || !bytes[i - 1].is_ascii_alphanumeric()
}

fn is_digit_boundary_before(bytes: &[u8], i: usize) -> bool {
    i == 0 || !bytes[i - 1].is_ascii_digit()
}

fn is_digit_boundary_after(bytes: &[u8], end: usize) -> bool {
    end >= bytes.len() || !bytes[end].is_ascii_digit()
}

fn luhn_valid(digits: &[u8]) -> bool {
    if !(16..=19).contains(&digits.len()) {
        return false;
    }
    if digits.iter().all(|&d| d == digits[0]) {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for &digit in digits.iter().rev() {
        let mut n = u32::from(digit);
        if double {
            n *= 2;
            if n > 9 {
                n -= 9;
            }
        }
        sum += n;
        double = !double;
    }
    sum % 10 == 0
}

fn match_bearer(bytes: &[u8], i: usize) -> Option<usize> {
    if !is_word_boundary_before(bytes, i) || !bytes[i..].starts_with(b"Bearer") {
        return None;
    }
    let mut j = i + b"Bearer".len();
    let ws_start = j;
    while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    if j == ws_start {
        return None;
    }
    let tok_start = j;
    while j < bytes.len() && is_bearer_char(bytes[j]) {
        j += 1;
    }
    (j - tok_start >= 20).then_some(j)
}

fn match_api_key(bytes: &[u8], i: usize) -> Option<usize> {
    if !is_word_boundary_before(bytes, i) {
        return None;
    }
    for &(prefix, min_tail) in KEY_PREFIXES {
        let pb = prefix.as_bytes();
        if bytes[i..].starts_with(pb) {
            let mut j = i + pb.len();
            while j < bytes.len() && is_token_char(bytes[j]) {
                j += 1;
            }
            if j - (i + pb.len()) >= min_tail {
                return Some(j);
            }
        }
    }
    None
}

fn match_id_card(bytes: &[u8], i: usize) -> Option<usize> {
    if !is_digit_boundary_before(bytes, i) || i + 18 > bytes.len() {
        return None;
    }
    let slice = &bytes[i..i + 18];
    if !(b'1'..=b'9').contains(&slice[0]) {
        return None;
    }
    if !slice[..17].iter().all(u8::is_ascii_digit) {
        return None;
    }
    if !(slice[17].is_ascii_digit() || matches!(slice[17], b'X' | b'x')) {
        return None;
    }
    // 校验出生年份 19xx/20xx、月份 01..12、日期 01..31
    if !matches!(&slice[6..8], b"19" | b"20") {
        return None;
    }
    let month = (slice[10] - b'0') * 10 + (slice[11] - b'0');
    let day = (slice[12] - b'0') * 10 + (slice[13] - b'0');
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if i + 18 < bytes.len() && bytes[i + 18].is_ascii_alphanumeric() {
        return None;
    }
    Some(i + 18)
}

fn match_bank_card(bytes: &[u8], i: usize) -> Option<usize> {
    if !is_digit_boundary_before(bytes, i) || !bytes[i].is_ascii_digit() {
        return None;
    }
    let mut digits = Vec::with_capacity(20);
    let mut j = i;
    let mut last_digit_end = i;
    while j < bytes.len() && digits.len() <= 19 {
        if bytes[j].is_ascii_digit() {
            digits.push(bytes[j] - b'0');
            j += 1;
            last_digit_end = j;
        } else if matches!(bytes[j], b' ' | b'-')
            && j + 1 < bytes.len()
            && bytes[j + 1].is_ascii_digit()
        {
            j += 1;
        } else {
            break;
        }
    }
    if is_digit_boundary_after(bytes, last_digit_end) && luhn_valid(&digits) {
        Some(last_digit_end)
    } else {
        None
    }
}

fn match_mobile(bytes: &[u8], i: usize) -> Option<usize> {
    if !is_digit_boundary_before(bytes, i) || i + 11 > bytes.len() {
        return None;
    }
    if bytes[i] != b'1' || !(b'3'..=b'9').contains(&bytes[i + 1]) || !bytes[i + 2].is_ascii_digit() {
        return None;
    }
    // 支持 13812345678 以及 138-1234-5678 / 138 1234 5678
    let mut j = i + 3;
    let sep = if j < bytes.len() && matches!(bytes[j], b'-' | b' ') {
        let s = bytes[j];
        j += 1;
        Some(s)
    } else {
        None
    };
    if j + 4 > bytes.len() || !bytes[j..j + 4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    j += 4;
    if let Some(s) = sep {
        if j >= bytes.len() || bytes[j] != s {
            return None;
        }
        j += 1;
    }
    if j + 4 > bytes.len() || !bytes[j..j + 4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    j += 4;
    is_digit_boundary_after(bytes, j).then_some(j)
}

pub(crate) fn redact_sensitive_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut plain_start = 0;

    while i < bytes.len() {
        if !bytes[i].is_ascii() {
            let ch = text[i..].chars().next().unwrap();
            i += ch.len_utf8();
            continue;
        }
        let replacement: Option<(usize, &str)> = if let Some(end) = match_bearer(bytes, i) {
            Some((end, "Bearer [已脱敏密钥]"))
        } else if let Some(end) = match_api_key(bytes, i) {
            Some((end, "[已脱敏密钥]"))
        } else if let Some(end) = match_id_card(bytes, i) {
            Some((end, "[已脱敏证件号]"))
        } else if let Some(end) = match_bank_card(bytes, i) {
            Some((end, "[已脱敏卡号]"))
        } else if let Some(end) = match_mobile(bytes, i) {
            Some((end, "[已脱敏手机号]"))
        } else {
            None
        };
        if let Some((end, token)) = replacement {
            out.push_str(&text[plain_start..i]);
            out.push_str(token);
            i = end;
            plain_start = end;
        } else {
            i += 1;
        }
    }
    out.push_str(&text[plain_start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_common_keys_phones_ids_and_luhn_bank_cards() {
        let input = concat!(
            "API_KEY=sk-1234567890abcdefghij\n",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9\n",
            "联系人 13812345678 / 139-8765-4321\n",
            "证件 11010119900307123X\n",
            "卡号 4532 0151 1283 0366",
        );
        let out = redact_sensitive_text(input);
        assert!(out.contains("API_KEY=[已脱敏密钥]"), "{out}");
        assert!(out.contains("Authorization: Bearer [已脱敏密钥]"), "{out}");
        assert!(out.contains("联系人 [已脱敏手机号] / [已脱敏手机号]"), "{out}");
        assert!(out.contains("证件 [已脱敏证件号]"), "{out}");
        assert!(out.contains("卡号 [已脱敏卡号]"), "{out}");
        assert!(!out.contains("sk-1234567890"));
        assert!(!out.contains("13812345678"));
        assert!(!out.contains("11010119900307123X"));
        assert!(!out.contains("4532 0151"));
    }

    #[test]
    fn preserves_normal_versions_timestamps_and_non_luhn_numbers() {
        let input = "版本号 v2.0.0-beta.1，端口 1420，时间戳 1796359334494，订单号 12345678901234567";
        assert_eq!(redact_sensitive_text(input), input);
    }
}
