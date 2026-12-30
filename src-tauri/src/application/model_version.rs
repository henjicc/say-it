/// 按点分数字段比较模型包版本号，只有目录版本更高才算有更新。
pub(crate) fn is_newer_model_version(candidate: &str, installed: &str) -> bool {
    let parse = |raw: &str| {
        raw.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let left = parse(candidate);
    let right = parse(installed);
    for index in 0..left.len().max(right.len()) {
        let diff = left.get(index).copied().unwrap_or(0) as i128
            - right.get(index).copied().unwrap_or(0) as i128;
        if diff != 0 {
            return diff > 0;
        }
    }
    false
}
