pub(crate) const DEFAULT_MAX_CHARS: usize = 3_000;

/// 内置敏感安全软件兜底名单（即使用户未在黑名单里手动配置也不得采集屏幕上下文或截图）。
pub(crate) const BUILTIN_SENSITIVE_APPS: &[&str] = &[
    "1password",
    "keepass",
    "keepassxc",
    "bitwarden",
    "enpass",
    "lastpass",
    "dashlane",
    "roboform",
    "credentialuibroker",
    "keychain access",
    "passwords",
    "securityagent",
    "localauthenticationuiagent",
    "strongbox",
    "macpass",
    "nordpass",
    "protonpass",
    "proton pass",
];

/// 本地化系统敏感应用显示名（精确匹配，避免短词条误伤其他应用）。
const BUILTIN_SENSITIVE_EXACT_NAMES: &[&str] = &["密码", "钥匙串访问"];

pub(crate) fn normalized_app_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    // 同时按 `/` 与 `\` 取末段，避免非 Windows 平台处理 Windows 路径时把整条路径当成文件名。
    let file_name = trimmed
        .rsplit(['\\', '/'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(trimmed);
    let lower = file_name.trim().to_ascii_lowercase();
    lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".app"))
        .unwrap_or(&lower)
        .trim()
        .to_string()
}

pub(crate) fn is_blocked_app_name(name: &str, blocked_apps: &[String]) -> bool {
    let stem = normalized_app_stem(name);
    if stem.is_empty() {
        return false;
    }
    if BUILTIN_SENSITIVE_EXACT_NAMES.contains(&stem.as_str())
        || BUILTIN_SENSITIVE_APPS
            .iter()
            .any(|builtin| stem == *builtin || stem.contains(builtin))
    {
        return true;
    }
    // 用户自定义名单按规范化应用名精确匹配，避免短词条（如 "qq"、"code"）误拦其他软件。
    blocked_apps.iter().any(|entry| {
        let blocked = normalized_app_stem(entry);
        !blocked.is_empty() && stem == blocked
    })
}