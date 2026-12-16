//! ACP 首批 3+1 预设定义、跨平台二进制/CLI 探测与启动参数组装。

use crate::providers::ProviderProfile;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

use super::protocol::AcpPermissionMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcpPresetId {
    Codex,
    Antigravity,
    Claude,
    Custom,
}

impl AcpPresetId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Claude => "claude",
            Self::Custom => "custom",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "codex" => Some(Self::Codex),
            "antigravity" | "agy" => Some(Self::Antigravity),
            "claude" | "claude-code" | "claude_code" => Some(Self::Claude),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::Codex => "acp:codex",
            Self::Antigravity => "acp:antigravity",
            Self::Claude => "acp:claude",
            Self::Custom => "acp:custom",
        }
    }

    pub fn default_display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Claude => "Claude Code",
            Self::Custom => crate::i18n::tr3("自定义 Agent", "自訂 Agent", "Custom Agent"),
        }
    }
}

pub fn is_acp_provider_kind(kind: &str) -> bool {
    kind.starts_with("acp:")
}

pub fn is_acp_provider(profile: &ProviderProfile) -> bool {
    is_acp_provider_kind(&profile.kind)
}

pub fn acp_preset_from_kind(kind: &str) -> Option<AcpPresetId> {
    kind.strip_prefix("acp:").and_then(AcpPresetId::from_str)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpPresetStatus {
    pub id: String,
    pub name: String,
    pub detected: bool,
    pub runtime_label: String,
    pub missing_hint: String,
    pub needs_node: bool,
    pub compliance_warning: bool,
    pub compliance_note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedLaunch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub runtime_label: String,
}

/// 生成供子进程使用的扩充 `PATH`（macOS GUI 进程默认不继承 Homebrew/nvm 等路径）。
pub fn augmented_path_entries() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|raw| std::env::split_paths(&raw).collect())
        .unwrap_or_default();

    #[cfg(target_os = "macos")]
    {
        for extra in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/Applications/Antigravity.app/Contents/Resources/app/bin",
        ] {
            dirs.push(PathBuf::from(extra));
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".local/bin"));
            dirs.push(home.join(".npm-global/bin"));
            dirs.push(home.join(".volta/bin"));
            dirs.push(home.join(".antigravity/antigravity/bin"));
            dirs.push(home.join(".antigravity/bin"));
            dirs.push(home.join(".bun/bin"));
            dirs.push(home.join(".cargo/bin"));
            dirs.push(home.join("Library/pnpm"));
            dirs.push(home.join(".asdf/shims"));
            dirs.push(home.join(".local/share/mise/shims"));
            dirs.push(home.join(".local/share/fnm/aliases/default/bin"));
            dirs.push(home.join("Library/Application Support/fnm/aliases/default/bin"));
            let nvm = home.join(".nvm/versions/node");
            if let Ok(entries) = std::fs::read_dir(nvm) {
                let mut versions: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path().join("bin"))
                    .collect();
                versions.sort();
                versions.reverse();
                dirs.extend(versions);
            }
        }
    }

    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            dirs.push(appdata.join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Programs").join("Antigravity").join("bin"));
            dirs.push(local.join("Programs").join("nodejs"));
            dirs.push(local.join("Volta").join("bin"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            dirs.push(profile.join(".local").join("bin"));
            dirs.push(profile.join(".antigravity").join("bin"));
        }
        dirs.push(PathBuf::from(r"C:\Program Files\nodejs"));
    }

    let mut unique = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if !dir.as_os_str().is_empty() && !unique.contains(&dir) {
            unique.push(dir);
        }
    }
    unique
}

pub fn resolve_executable(name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = Path::new(trimmed);
    if direct.components().count() > 1 {
        if direct.is_file() {
            return Some(direct.to_path_buf());
        }
        #[cfg(windows)]
        {
            if direct.extension().is_none() {
                for ext in ["exe", "cmd", "bat"] {
                    let candidate = direct.with_extension(ext);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        return None;
    }

    let dirs = augmented_path_entries();
    #[cfg(windows)]
    let candidates: Vec<String> = if Path::new(trimmed).extension().is_some() {
        vec![trimmed.to_string()]
    } else {
        vec![
            format!("{trimmed}.exe"),
            format!("{trimmed}.cmd"),
            format!("{trimmed}.bat"),
            trimmed.to_string(),
        ]
    };
    #[cfg(not(windows))]
    let candidates: Vec<String> = vec![trimmed.to_string()];

    for dir in dirs {
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn extra_args_from_config(config: &Value) -> Vec<String> {
    if let Some(arr) = config.get("args").and_then(Value::as_array) {
        return arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
    }
    Vec::new()
}

pub fn resolve_launch_for_profile(
    profile: &ProviderProfile,
    permission_mode: AcpPermissionMode,
) -> Result<ResolvedLaunch, String> {
    let preset = acp_preset_from_kind(&profile.kind)
        .ok_or_else(|| format!("无效的 ACP 供应商类型：{}", profile.kind))?;
    let custom_cmd = profile
        .config
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let custom_args = extra_args_from_config(&profile.config);

    if !custom_cmd.is_empty() {
        let program = resolve_executable(custom_cmd)
            .ok_or_else(|| format!("找不到自定义命令：{custom_cmd}"))?;
        let mut args = if custom_args.is_empty() && preset == AcpPresetId::Antigravity {
            vec!["acp".to_string(), "--process-per-session".to_string()]
        } else {
            custom_args
        };
        if preset == AcpPresetId::Antigravity
            && permission_mode == AcpPermissionMode::Bypass
            && !args.iter().any(|a| a == "--dangerously-skip-permissions")
        {
            args.push("--dangerously-skip-permissions".into());
        }
        return Ok(ResolvedLaunch {
            runtime_label: format!("{custom_cmd} {}", args.join(" ")).trim().to_string(),
            program,
            args,
        });
    }

    match preset {
        AcpPresetId::Antigravity => {
            let program = resolve_executable("agy").ok_or_else(|| {
                crate::i18n::tr3(
                    "未检测到本机 agy（Antigravity CLI），请先安装 Antigravity CLI 或在高级设置中指定路径",
                    "未偵測到本機 agy（Antigravity CLI），請先安裝 Antigravity CLI 或在進階設定中指定路徑",
                    "Antigravity CLI (agy) not found. Install it or specify its path in Advanced settings.",
                )
                .to_string()
            })?;
            let mut args = vec!["acp".to_string(), "--process-per-session".to_string()];
            if permission_mode == AcpPermissionMode::Bypass {
                args.push("--dangerously-skip-permissions".to_string());
            }
            Ok(ResolvedLaunch {
                runtime_label: crate::i18n::tr3(
                    "agy acp（原生二进制）",
                    "agy acp（原生二進位檔）",
                    "agy acp (native binary)",
                )
                .into(),
                program,
                args,
            })
        }
        AcpPresetId::Codex => {
            if let Some(program) = resolve_executable("codex-acp") {
                return Ok(ResolvedLaunch {
                    runtime_label: crate::i18n::tr3(
                        "codex-acp（本机已安装）",
                        "codex-acp（本機已安裝）",
                        "codex-acp (installed locally)",
                    )
                    .into(),
                    program,
                    args: Vec::new(),
                });
            }
            let npx = resolve_executable("npx").ok_or_else(|| {
                crate::i18n::tr3(
                    "未检测到 codex-acp 或 Node.js（npx），请先安装 Node.js 或全局安装 @agentclientprotocol/codex-acp",
                    "未偵測到 codex-acp 或 Node.js（npx），請先安裝 Node.js 或全域安裝 @agentclientprotocol/codex-acp",
                    "Neither codex-acp nor Node.js (npx) found. Install Node.js or @agentclientprotocol/codex-acp.",
                )
                .to_string()
            })?;
            Ok(ResolvedLaunch {
                runtime_label: "npx @agentclientprotocol/codex-acp".into(),
                program: npx,
                args: vec!["-y".into(), "@agentclientprotocol/codex-acp".into()],
            })
        }
        AcpPresetId::Claude => {
            if let Some(program) = resolve_executable("claude-agent-acp") {
                return Ok(ResolvedLaunch {
                    runtime_label: crate::i18n::tr3(
                        "claude-agent-acp（本机已安装）",
                        "claude-agent-acp（本機已安裝）",
                        "claude-agent-acp (installed locally)",
                    )
                    .into(),
                    program,
                    args: Vec::new(),
                });
            }
            let npx = resolve_executable("npx").ok_or_else(|| {
                crate::i18n::tr3(
                    "未检测到 claude-agent-acp 或 Node.js（npx），请先安装 Node.js 及 Claude Code CLI",
                    "未偵測到 claude-agent-acp 或 Node.js（npx），請先安裝 Node.js 及 Claude Code CLI",
                    "Neither claude-agent-acp nor Node.js (npx) found. Install Node.js and Claude Code CLI.",
                )
                .to_string()
            })?;
            Ok(ResolvedLaunch {
                runtime_label: "npx @agentclientprotocol/claude-agent-acp".into(),
                program: npx,
                args: vec!["-y".into(), "@agentclientprotocol/claude-agent-acp".into()],
            })
        }
        AcpPresetId::Custom => Err(crate::i18n::tr3(
            "请先填写自定义 ACP Agent 的启动命令",
            "請先填寫自訂 ACP Agent 的啟動命令",
            "Enter a command to launch the custom ACP Agent.",
        )
        .to_string()),
    }
}

pub fn detect_acp_presets() -> Vec<AcpPresetStatus> {
    let has_npx = resolve_executable("npx").is_some();
    let has_codex_bin = resolve_executable("codex-acp").is_some();
    let has_codex_cli = resolve_executable("codex").is_some();
    let has_agy = resolve_executable("agy").is_some();
    let has_claude_bin = resolve_executable("claude-agent-acp").is_some();
    let has_claude_cli = resolve_executable("claude").is_some();

    vec![
        AcpPresetStatus {
            id: AcpPresetId::Codex.as_str().into(),
            name: AcpPresetId::Codex.default_display_name().into(),
            detected: has_codex_bin || has_npx,
            runtime_label: if has_codex_bin {
                "codex-acp".into()
            } else if has_npx && has_codex_cli {
                "Codex CLI + npx".into()
            } else if has_npx {
                "npx @agentclientprotocol/codex-acp".into()
            } else {
                crate::i18n::tr3(
                    "未检测到 codex-acp 或 Node.js",
                    "未偵測到 codex-acp 或 Node.js",
                    "codex-acp or Node.js not found",
                )
                .into()
            },
            missing_hint: crate::i18n::tr3(
                "需安装 Node.js（npx）或全局安装 codex-acp",
                "需安裝 Node.js（npx）或全域安裝 codex-acp",
                "Requires Node.js (npx) or codex-acp",
            )
            .into(),
            needs_node: !has_codex_bin,
            compliance_warning: false,
            compliance_note: String::new(),
        },
        AcpPresetStatus {
            id: AcpPresetId::Antigravity.as_str().into(),
            name: AcpPresetId::Antigravity.default_display_name().into(),
            detected: has_agy,
            runtime_label: if has_agy {
                crate::i18n::tr3(
                    "agy acp（原生二进制）",
                    "agy acp（原生二進位檔）",
                    "agy acp (native binary)",
                )
                .into()
            } else {
                crate::i18n::tr3(
                    "未检测到本机 agy",
                    "未偵測到本機 agy",
                    "Antigravity CLI (agy) not found",
                )
                .into()
            },
            missing_hint: crate::i18n::tr3(
                "需安装 Antigravity CLI（agy）并完成登录",
                "需安裝 Antigravity CLI（agy）並完成登入",
                "Requires Antigravity CLI (agy)",
            )
            .into(),
            needs_node: false,
            compliance_warning: false,
            compliance_note: String::new(),
        },
        AcpPresetStatus {
            id: AcpPresetId::Claude.as_str().into(),
            name: AcpPresetId::Claude.default_display_name().into(),
            detected: has_claude_bin || (has_npx && has_claude_cli),
            runtime_label: if has_claude_bin {
                "claude-agent-acp".into()
            } else if has_npx && has_claude_cli {
                "Claude CLI + npx".into()
            } else if has_npx {
                crate::i18n::tr3(
                    "已检测到 npx（缺少 Claude CLI）",
                    "已偵測到 npx（缺少 Claude CLI）",
                    "npx found (missing Claude CLI)",
                )
                .into()
            } else {
                crate::i18n::tr3(
                    "未检测到 Claude CLI 或 Node.js",
                    "未偵測到 Claude CLI 或 Node.js",
                    "Claude CLI or Node.js not found",
                )
                .into()
            },
            missing_hint: crate::i18n::tr3(
                "需安装官方 Claude Code CLI 与 Node.js",
                "需安裝官方 Claude Code CLI 與 Node.js",
                "Requires Claude Code CLI and Node.js",
            )
            .into(),
            needs_node: !has_claude_bin,
            compliance_warning: true,
            compliance_note: crate::i18n::tr3(
                "Anthropic 对第三方客户端走个人订阅风控较严；本通道仅直连未修改官方适配器，如受限建议改用 API Key。",
                "Anthropic 對第三方用戶端使用個人訂閱風控較嚴；本通道僅直連未修改官方轉接器，如受限建議改用 API Key。",
                "Anthropic applies strict policies to third-party clients using personal subscriptions. This connects only to the unmodified official adapter; use an API key if restricted.",
            )
            .into(),
        },
        AcpPresetStatus {
            id: AcpPresetId::Custom.as_str().into(),
            name: AcpPresetId::Custom.default_display_name().into(),
            detected: true,
            runtime_label: "ACP v1 stdio".into(),
            missing_hint: String::new(),
            needs_node: false,
            compliance_warning: false,
            compliance_note: String::new(),
        },
    ]
}

fn validate_login_token(raw: &str) -> Result<(), String> {
    if raw.contains('\r') || raw.contains('\n') || raw.contains('\0') {
        return Err("启动命令包含非法换行或控制字符".into());
    }
    Ok(())
}

fn quote_cmd_token(raw: &str) -> Result<String, String> {
    validate_login_token(raw)?;
    if raw.contains('"') {
        return Err("启动命令路径不得包含双引号".into());
    }
    let needs_quote = raw.is_empty()
        || raw.chars().any(|c| {
            c.is_whitespace()
                || matches!(c, '&' | '|' | '<' | '>' | '^' | '(' | ')' | '%' | '!' | ';' | ',' | '=')
        });
    if needs_quote {
        Ok(format!("\"{raw}\""))
    } else {
        Ok(raw.to_string())
    }
}

fn build_windows_cmd_k_arg(bin: &str, args: &[&str]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(1 + args.len());
    parts.push(quote_cmd_token(bin)?);
    for &arg in args {
        parts.push(quote_cmd_token(arg)?);
    }
    // `cmd.exe /K` 在参数首尾有引号且内部含引号时剥离最外层一对引号，直接执行内层命令行，
    // 兼容 `C:\Program Files\nodejs\npx.cmd` 等含空格路径而不受 Rust argv `\"` 转义破坏。
    Ok(format!("\"{}\"", parts.join(" ")))
}

fn quote_posix_single(raw: &str) -> Result<String, String> {
    validate_login_token(raw)?;
    Ok(format!("'{}'", raw.replace('\'', "'\\''")))
}

fn build_posix_login_command(path_value: Option<&str>, bin: &str, args: &[&str]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(1 + args.len());
    parts.push(quote_posix_single(bin)?);
    for &arg in args {
        parts.push(quote_posix_single(arg)?);
    }
    let cmd = parts.join(" ");
    if let Some(joined) = path_value.filter(|v| !v.is_empty()) {
        Ok(format!("export PATH={}; {cmd}", quote_posix_single(joined)?))
    } else {
        Ok(cmd)
    }
}

/// 打开系统终端让用户在官方 CLI 流程中完成登录，说吧！不经手任何 OAuth 令牌。
pub fn launch_acp_login(profile: &ProviderProfile) -> Result<String, String> {
    let preset = acp_preset_from_kind(&profile.kind)
        .ok_or_else(|| format!("{} 不是 ACP Agent 供应商", profile.display_name))?;
    let custom_cmd = profile
        .config
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let (bin, args): (String, Vec<&'static str>) = match preset {
        AcpPresetId::Antigravity => {
            let bin = if !custom_cmd.is_empty() {
                resolve_executable(custom_cmd)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| custom_cmd.to_string())
            } else {
                resolve_executable("agy")
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "agy".to_string())
            };
            (bin, vec!["acp", "--login"])
        }
        AcpPresetId::Codex => {
            if let Some(codex) = resolve_executable("codex") {
                (codex.to_string_lossy().into_owned(), vec!["login"])
            } else if let Some(npx) = resolve_executable("npx") {
                (
                    npx.to_string_lossy().into_owned(),
                    vec!["-y", "@openai/codex", "login"],
                )
            } else {
                ("codex".to_string(), vec!["login"])
            }
        }
        AcpPresetId::Claude => {
            let bin = resolve_executable("claude")
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "claude".to_string());
            (bin, vec!["auth", "login"])
        }
        AcpPresetId::Custom => {
            return Err(crate::i18n::tr3(
                "自定义 Agent 请直接在其官方终端中完成登录，完成后点击「检测连接」",
                "自訂 Agent 請直接在其官方終端中完成登入，完成後點擊「偵測連線」",
                "Sign in using your custom Agent's own CLI, then click Check Connection.",
            )
            .into());
        }
    };

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let cmd_k_arg = build_windows_cmd_k_arg(&bin, &args)?;
        let mut command = std::process::Command::new("cmd.exe");
        command
            .creation_flags(CREATE_NEW_CONSOLE)
            .raw_arg("/K")
            .raw_arg(&cmd_k_arg);
        if let Ok(joined) = std::env::join_paths(augmented_path_entries()) {
            command.env("PATH", joined);
        }
        command
            .spawn()
            .map_err(|error| format!("打开终端登录窗口失败：{error}"))?;
        Ok(crate::i18n::tr3(
            "已打开终端窗口，完成登录后返回点击「检测连接」",
            "已開啟終端機視窗，完成登入後返回點擊「偵測連線」",
            "Terminal opened. Finish signing in, then return and click Check Connection.",
        )
        .into())
    }

    #[cfg(target_os = "macos")]
    {
        let joined_path = std::env::join_paths(augmented_path_entries())
            .ok()
            .and_then(|raw| raw.into_string().ok());
        let full_cmd = build_posix_login_command(joined_path.as_deref(), &bin, &args)?;
        std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "tell application \"Terminal\"",
                "-e",
                "activate",
                "-e",
                "do script (item 1 of argv)",
                "-e",
                "end tell",
                "-e",
                "end run",
                "--",
                &full_cmd,
            ])
            .spawn()
            .map_err(|error| format!("打开终端登录窗口失败：{error}"))?;
        Ok(crate::i18n::tr3(
            "已打开 Terminal，完成登录后返回点击「检测连接」",
            "已開啟 Terminal，完成登入後返回點擊「偵測連線」",
            "Terminal opened. Finish signing in, then return and click Check Connection.",
        )
        .into())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let fallback = build_posix_login_command(None, &bin, &args)?;
        Err(format!("请在终端运行 `{fallback}` 完成登录"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_kind_round_trips() {
        for preset in [
            AcpPresetId::Codex,
            AcpPresetId::Antigravity,
            AcpPresetId::Claude,
            AcpPresetId::Custom,
        ] {
            assert_eq!(acp_preset_from_kind(preset.kind()), Some(preset));
            assert!(is_acp_provider_kind(preset.kind()));
        }
        assert!(!is_acp_provider_kind("llm:openai"));
    }

    #[test]
    fn custom_command_for_antigravity_preserves_default_acp_args_when_args_empty() {
        let Some(node) = resolve_executable("node") else {
            return;
        };
        let profile = ProviderProfile {
            id: "acp-agy-test".into(),
            kind: "acp:antigravity".into(),
            display_name: "Antigravity".into(),
            auth_kind: "external".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: true,
            config: serde_json::json!({
                "command": node.to_string_lossy().to_string(),
                "args": []
            }),
            config_fields: vec![],
            actions: vec![],
        };
        let launch = resolve_launch_for_profile(&profile, AcpPermissionMode::Conservative).unwrap();
        assert_eq!(launch.args, vec!["acp", "--process-per-session"]);
        let bypass = resolve_launch_for_profile(&profile, AcpPermissionMode::Bypass).unwrap();
        assert_eq!(
            bypass.args,
            vec!["acp", "--process-per-session", "--dangerously-skip-permissions"]
        );
    }

    #[test]
    fn login_command_builders_quote_spaces_and_reject_newlines() {
        let win = build_windows_cmd_k_arg(
            r"C:\Program Files\nodejs\npx.cmd",
            &["-y", "@openai/codex", "login"],
        )
        .unwrap();
        assert_eq!(
            win,
            r#"""C:\Program Files\nodejs\npx.cmd" -y @openai/codex login""#
        );
        assert!(build_windows_cmd_k_arg("agy\nwhoami", &["acp"]).is_err());

        let mac = build_posix_login_command(
            Some("/usr/local/bin:/tmp/it's $PATH"),
            "/Applications/My Agent/agy",
            &["acp", "--login"],
        )
        .unwrap();
        assert_eq!(
            mac,
            "export PATH='/usr/local/bin:/tmp/it'\\''s $PATH'; '/Applications/My Agent/agy' 'acp' '--login'"
        );
        assert!(build_posix_login_command(None, "agy\rcmd", &[]).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_augmented_path_includes_antigravity_and_common_tool_dirs() {
        let entries = augmented_path_entries();
        assert!(entries
            .iter()
            .any(|p| p == Path::new("/Applications/Antigravity.app/Contents/Resources/app/bin")));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            assert!(entries.contains(&home.join(".antigravity/antigravity/bin")));
            assert!(entries.contains(&home.join(".local/bin")));
            assert!(entries.contains(&home.join(".bun/bin")));
        }
    }
}
