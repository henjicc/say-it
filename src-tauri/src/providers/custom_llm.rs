use reqwest::Url;

/// 回环主机按字面精确匹配，不做 DNS 解析，防止自定义域名解析到 127.0.0.1 绕过白名单；
/// `localhost` 是系统保留名，视作唯一例外。IPv6 回环经 Url 解析后带方括号。
const LOOPBACK_HOSTS: &[&str] = &["127.0.0.1", "localhost", "[::1]"];

pub(crate) fn is_loopback_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    LOOPBACK_HOSTS.contains(&lower.as_str())
}

/// 字面私有局域网 IP 判定（不做 DNS 解析）：仅接受 RFC1918 IPv4、CGNAT/Tailscale（100.64.0.0/10）
/// 与 IPv6 ULA（fc00::/7），明确拒绝未指定地址（0.0.0.0）、链路本地（169.254.x.x / fe80::）与公网地址。
pub(crate) fn is_private_lan_ip_host(host: &str) -> bool {
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let Ok(ip) = bare.parse::<std::net::IpAddr>() else {
        return false;
    };
    match ip {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
            v4.is_private() || is_cgnat
        }
        std::net::IpAddr::V6(v6) => {
            if v6.to_ipv4_mapped().is_some() {
                return false;
            }
            (v6.segments()[0] & 0xfe00) == 0xfc00
        }
    }
}

/// 校验用户填写的自定义 OpenAI 兼容接口地址：
/// - `https://` 始终允许；
/// - 明文 `http://` 仅放行本机回环（127.0.0.1 / localhost / [::1]）或私有局域网 IP（10.x / 172.16-31.x / 192.168.x / 100.64-127.x / fc00::/7）。
pub(crate) fn validate_custom_http_endpoint(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed)
        .map_err(|_| "自定义供应商必须填写有效的 http 或 https 接口地址".to_string())?;
    let scheme = url.scheme();
    if scheme != "https" && scheme != "http" {
        return Err("自定义供应商必须填写有效的 http 或 https 接口地址".to_string());
    }
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "自定义供应商接口地址缺少主机名".to_string())?;
    if scheme == "http" && !is_loopback_host(host) && !is_private_lan_ip_host(host) {
        return Err(
            "明文 HTTP 接口地址仅支持本机（127.0.0.1 / localhost）或局域网 IP（如 192.168.x.x、10.x.x.x），公网地址请使用 HTTPS"
                .to_string(),
        );
    }
    Ok(url)
}

const DEFAULT_CUSTOM_LLM_NAMES: &[&str] = &[
    "自定义 OpenAI 兼容接口",
    "自訂 OpenAI 相容介面",
    "Custom OpenAI-Compatible API",
];

/// 仅新建且沿用默认名称时自动编号，编辑既有服务时保留稳定的供应商 ID。
pub(crate) fn resolve_display_name<'a>(
    raw: &str,
    editing: Option<&str>,
    names: impl Iterator<Item = (&'a str, &'a str)> + Clone,
) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("服务名称不能为空".into());
    }
    if name.chars().count() > 80 {
        return Err("服务名称不能超过 80 个字符".into());
    }
    let taken = |candidate: &str| {
        names.clone().any(|(id, current)| {
            Some(id) != editing && current.trim().eq_ignore_ascii_case(candidate)
        })
    };
    if !taken(name) {
        return Ok(name.to_owned());
    }
    if editing.is_none()
        && DEFAULT_CUSTOM_LLM_NAMES
            .iter()
            .any(|preset| preset.eq_ignore_ascii_case(name))
    {
        for index in 2..=999 {
            let candidate = format!("{name} {index}");
            if !taken(&candidate) {
                return Ok(candidate);
            }
        }
    }
    Err(format!("已存在同名服务「{name}」，请换一个名称"))
}
