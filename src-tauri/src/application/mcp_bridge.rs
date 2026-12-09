//! 本地 MCP 服务桥接：读写 `<data_root>/mcp-config.json` 与外部 AI 提交的 `<data_root>/persona-proposal.json`。

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

const MCP_CONFIG_FILE: &str = "mcp-config.json";
const PROPOSAL_FILE: &str = "persona-proposal.json";

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct McpConfig {
    enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProposedReplaceRule {
    pub(crate) find: String,
    pub(crate) replacement: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PersonaProposal {
    pub(crate) id: String,
    pub(crate) created_at: u64,
    pub(crate) source: String,
    pub(crate) summary: String,
    pub(crate) add_hotwords: Vec<String>,
    pub(crate) context_template: Option<String>,
    pub(crate) add_replace_rules: Vec<ProposedReplaceRule>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpStatus {
    pub(crate) enabled: bool,
    pub(crate) binary_path: String,
    pub(crate) binary_ready: bool,
    pub(crate) data_dir: String,
    pub(crate) config_json: String,
    pub(crate) pending_proposal: Option<PersonaProposal>,
}

fn resolve_mcp_binary() -> (PathBuf, bool) {
    let suffix = std::env::consts::EXE_SUFFIX;
    let bin_name = format!("sayit-mcp{suffix}");
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let sibling = parent.join(&bin_name);
            if sibling.is_file() {
                return (sibling, true);
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        let dev_bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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

const MAX_PROPOSAL_FILE_BYTES: u64 = 64 * 1024;
const MAX_PROPOSAL_HOTWORDS: usize = 50;
const MAX_PROPOSAL_RULES: usize = 50;
const MAX_PROPOSAL_CONTEXT_CHARS: usize = 2000;
const MAX_PROPOSAL_SUMMARY_CHARS: usize = 500;

fn read_config(data_dir: &Path) -> McpConfig {
    std::fs::read_to_string(data_dir.join(MCP_CONFIG_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<McpConfig>(&text).ok())
        .unwrap_or_default()
}

fn read_proposal(data_dir: &Path) -> Option<PersonaProposal> {
    let path = data_dir.join(PROPOSAL_FILE);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_PROPOSAL_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let mut proposal = serde_json::from_str::<PersonaProposal>(&text).ok()?;
    proposal.summary = proposal
        .summary
        .trim()
        .chars()
        .take(MAX_PROPOSAL_SUMMARY_CHARS)
        .collect();
    proposal.add_hotwords.truncate(MAX_PROPOSAL_HOTWORDS);
    proposal
        .add_hotwords
        .retain(|word| !word.trim().is_empty() && word.chars().count() <= 64);
    proposal.add_replace_rules.truncate(MAX_PROPOSAL_RULES);
    proposal.add_replace_rules.retain(|rule| {
        !rule.find.trim().is_empty()
            && rule.find.chars().count() <= 128
            && rule.replacement.chars().count() <= 128
    });
    if let Some(template) = proposal.context_template.as_mut() {
        *template = template
            .trim()
            .chars()
            .take(MAX_PROPOSAL_CONTEXT_CHARS)
            .collect();
    }
    Some(proposal)
}

fn build_status(data_dir: &Path) -> McpStatus {
    let cfg = read_config(data_dir);
    let (binary_path, binary_ready) = resolve_mcp_binary();
    let binary_str = binary_path.to_string_lossy().into_owned();
    let data_str = data_dir.to_string_lossy().into_owned();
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
        enabled: cfg.enabled,
        binary_path: binary_str,
        binary_ready,
        data_dir: data_str,
        config_json,
        pending_proposal: read_proposal(data_dir),
    }
}

#[tauri::command]
pub(crate) fn get_mcp_status(app: tauri::AppHandle) -> Result<McpStatus, String> {
    let data_dir = crate::application::data_root::data_root(&app)?;
    Ok(build_status(&data_dir))
}

#[tauri::command]
pub(crate) fn set_mcp_enabled(app: tauri::AppHandle, enabled: bool) -> Result<McpStatus, String> {
    let data_dir = crate::application::data_root::data_root(&app)?;
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let payload = serde_json::to_vec_pretty(&McpConfig { enabled }).map_err(|e| e.to_string())?;
    crate::providers::credential_vault::write_private_file_atomically(
        &data_dir.join(MCP_CONFIG_FILE),
        &payload,
    )
    .map_err(|e| format!("保存 MCP 配置失败：{e}"))?;
    Ok(build_status(&data_dir))
}

#[tauri::command]
pub(crate) fn get_persona_proposal(app: tauri::AppHandle) -> Result<Option<PersonaProposal>, String> {
    let data_dir = crate::application::data_root::data_root(&app)?;
    Ok(read_proposal(&data_dir))
}

#[tauri::command]
pub(crate) fn dismiss_persona_proposal(app: tauri::AppHandle) -> Result<(), String> {
    let data_dir = crate::application::data_root::data_root(&app)?;
    let path = data_dir.join(PROPOSAL_FILE);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("清理提案失败：{e}"))?;
    }
    Ok(())
}
