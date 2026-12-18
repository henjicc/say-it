//! 隔离于测试版数据目录的外部 AI 个性设定提案读写。
//!
//! 严格仅访问 `nsh_core::element::data_dir()`（测试版独立数据根），绝不读写正式版目录。

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

const MCP_CONFIG_FILE: &str = "mcp-config.json";
const PROPOSAL_FILE: &str = "persona-proposal.json";

pub const ANALYSIS_PROMPT: &str = "请使用 sayit MCP 工具：先调用 get_recent_dictations（读取我最近 30 天的听写记录）和 get_persona_settings（读取当前个性设定），分析我的高频专有名词、行业/工作背景以及常见口误/听错词，然后调用 propose_persona_update 为我生成一份精炼的「常用词 + 个人背景 + 自动替换规则」优化建议。";

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct McpConfig {
    enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpStatus {
    pub enabled: bool,
    pub binary_path: String,
    pub binary_ready: bool,
    pub data_dir: String,
    pub config_json: String,
    pub pending_proposal: Option<PersonaProposal>,
}

const MAX_PROPOSAL_FILE_BYTES: u64 = 64 * 1024;
const MAX_PROPOSAL_HOTWORDS: usize = 50;
const MAX_PROPOSAL_RULES: usize = 50;
const MAX_PROPOSAL_CONTEXT_CHARS: usize = 2_000;
const MAX_PROPOSAL_SUMMARY_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedReplaceRule {
    pub find: String,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonaProposal {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub add_hotwords: Vec<String>,
    #[serde(default)]
    pub context_template: Option<String>,
    #[serde(default)]
    pub add_replace_rules: Vec<ProposedReplaceRule>,
}

pub fn data_dir() -> Option<PathBuf> {
    crate::settings_ext::effective_data_dir()
}

pub fn sanitize_proposal(mut proposal: PersonaProposal) -> PersonaProposal {
    proposal.summary = proposal
        .summary
        .trim()
        .chars()
        .take(MAX_PROPOSAL_SUMMARY_CHARS)
        .collect();
    proposal.add_hotwords.truncate(MAX_PROPOSAL_HOTWORDS);
    proposal.add_hotwords.retain(|word| {
        let trimmed = word.trim();
        !trimmed.is_empty() && trimmed.chars().count() <= crate::application::MAX_HOTWORD_CHARS
    });
    for word in &mut proposal.add_hotwords {
        *word = word.trim().to_owned();
    }
    proposal.add_replace_rules.truncate(MAX_PROPOSAL_RULES);
    proposal.add_replace_rules.retain(|rule| {
        let find = rule.find.trim();
        !find.is_empty() && find.chars().count() <= 128 && rule.replacement.chars().count() <= 128
    });
    for rule in &mut proposal.add_replace_rules {
        rule.find = rule.find.trim().to_owned();
    }
    if let Some(template) = proposal.context_template.as_mut() {
        let trimmed: String = template
            .trim()
            .chars()
            .take(MAX_PROPOSAL_CONTEXT_CHARS)
            .collect();
        if trimmed.is_empty() {
            proposal.context_template = None;
        } else {
            *template = trimmed;
        }
    }
    proposal
}

pub fn read_proposal(dir: &Path) -> Option<PersonaProposal> {
    let path = dir.join(PROPOSAL_FILE);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_PROPOSAL_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let proposal = serde_json::from_str::<PersonaProposal>(&text).ok()?;
    Some(sanitize_proposal(proposal))
}

pub fn dismiss_proposal(dir: &Path) -> Result<(), String> {
    let path = dir.join(PROPOSAL_FILE);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("清理提案失败：{e}"))?;
    }
    Ok(())
}

fn resolve_mcp_binary() -> (PathBuf, bool) {
    let suffix = std::env::consts::EXE_SUFFIX;
    let bin_name = format!("sayit-mcp{suffix}");
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let sibling = parent.join(&bin_name);
        if sibling.is_file() {
            return (sibling, true);
        }
    }
    #[cfg(debug_assertions)]
    {
        if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
            let from_env = PathBuf::from(target_dir).join("debug").join(&bin_name);
            if from_env.is_file() {
                return (from_env, true);
            }
        }
        let dev_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("src-tauri")
            .join("target")
            .join("debug")
            .join(&bin_name);
        let ready = dev_bin.is_file();
        return (dev_bin, ready);
    }
    #[cfg(not(debug_assertions))]
    {
        (PathBuf::from(bin_name), false)
    }
}

pub fn read_enabled(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(MCP_CONFIG_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<McpConfig>(&text).ok())
        .is_some_and(|cfg| cfg.enabled)
}

pub fn set_enabled(dir: &Path, enabled: bool) -> Result<McpStatus, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let payload = serde_json::to_vec_pretty(&McpConfig { enabled }).map_err(|e| e.to_string())?;
    crate::services::write_private_file_atomically(&dir.join(MCP_CONFIG_FILE), &payload)
        .map_err(|e| format!("保存 MCP 配置失败：{e}"))?;
    Ok(build_status(dir))
}

pub fn build_status(dir: &Path) -> McpStatus {
    let enabled = read_enabled(dir);
    let (binary_path, binary_ready) = resolve_mcp_binary();
    let binary_str = binary_path.to_string_lossy().into_owned();
    let data_str = dir.to_string_lossy().into_owned();
    let config_json = serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "sayit": {
                "command": binary_str,
                "args": ["--data-dir", data_str]
            }
        }
    }))
    .unwrap_or_default();
    McpStatus {
        enabled,
        binary_path: binary_str,
        binary_ready,
        data_dir: data_str,
        config_json,
        pending_proposal: read_proposal(dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposal_sanitizes_limits_and_reads_from_isolated_dir() {
        let dir = std::env::temp_dir().join(format!("sayit-nsh-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = serde_json::json!({
            "id": "p-1",
            "createdAt": 1700000000u64,
            "source": "claude",
            "summary": "  根据近期听写提炼高频词  ",
            "addHotwords": [" Antigravity ", "", "x".repeat(70), "Qwen"],
            "contextTemplate": "  日常开发使用 Rust 和 React  ",
            "addReplaceRules": [
                {"find": " 克劳德 ", "replacement": "Claude"},
                {"find": "   ", "replacement": "bad"}
            ]
        });
        std::fs::write(dir.join(PROPOSAL_FILE), raw.to_string()).unwrap();

        let p = read_proposal(&dir).expect("proposal");
        assert_eq!(p.summary, "根据近期听写提炼高频词");
        assert_eq!(p.add_hotwords, vec!["Antigravity", "Qwen"]);
        assert_eq!(
            p.context_template.as_deref(),
            Some("日常开发使用 Rust 和 React")
        );
        assert_eq!(p.add_replace_rules.len(), 1);
        assert_eq!(p.add_replace_rules[0].find, "克劳德");
        assert_eq!(p.add_replace_rules[0].replacement, "Claude");

        dismiss_proposal(&dir).unwrap();
        assert!(read_proposal(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_config_toggles_atomically_and_generates_client_json() {
        let dir = std::env::temp_dir().join(format!("sayit-nsh-mcpcfg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!read_enabled(&dir));
        let st = set_enabled(&dir, true).unwrap();
        assert!(st.enabled);
        assert!(read_enabled(&dir));
        let parsed: serde_json::Value = serde_json::from_str(&st.config_json).unwrap();
        assert_eq!(parsed["mcpServers"]["sayit"]["args"][0], "--data-dir");
        assert_eq!(
            parsed["mcpServers"]["sayit"]["args"][1],
            dir.to_string_lossy().as_ref()
        );
        let st_off = set_enabled(&dir, false).unwrap();
        assert!(!st_off.enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
