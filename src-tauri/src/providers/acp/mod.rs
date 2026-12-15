//! Agent Client Protocol (ACP) v1 本地 Agent 供应商运行时。
//!
//! 仅承担纯本地 ACP 客户端职责：通过 `stdio` JSON-RPC 2.0 调用用户本机未修改的官方 CLI/适配器，
//! 不读取、拦截或存储任何第三方 OAuth 凭据。能力严格限定为大模型对话与智能助手，不接入 ASR 与实时字幕。

mod client;
pub mod presets;
pub mod protocol;
mod supervisor;

pub use presets::{
    detect_acp_presets, is_acp_provider, launch_acp_login, resolve_launch_for_profile,
    AcpPresetId, AcpPresetStatus,
};
pub use protocol::{
    AcpAgentSnapshot, AcpImageInput, AcpPermissionMode, AcpProbeResult, AcpStreamEvent, AcpToolStep,
};
pub use supervisor::{AcpPermissionPrompt, AcpPromptInput, AcpRuntime};

use crate::providers::{llm_models_from_config, set_llm_models, ProviderProfile};
use serde_json::{json, Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// 单一真源：ACP Agent 供应商是否已完成连通与登录探测、可投入对话调用。
pub fn acp_profile_ready(profile: &ProviderProfile) -> bool {
    is_acp_provider(profile)
        && profile
            .config
            .pointer("/acpSnapshot/ready")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// 单一真源：ACP Agent 是否声明支持图片/截图输入（未探测前按三家主流默认 `true`）。
pub fn acp_profile_supports_image(profile: &ProviderProfile) -> bool {
    if !is_acp_provider(profile) {
        return false;
    }
    profile
        .config
        .pointer("/acpSnapshot/supportsImage")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

/// 将 ACP 探测结果回写到供应商配置：更新快照、模型显示名映射、模型列表与默认当前模型。
pub fn apply_probe_to_profile(
    profile: &mut ProviderProfile,
    probe: &AcpProbeResult,
) -> Result<(), String> {
    if !profile.config.is_object() {
        profile.config = json!({});
    }
    let snapshot_value = serde_json::to_value(&probe.snapshot)
        .map_err(|error| format!("序列化 ACP 状态快照失败：{error}"))?;
    let current_model = profile
        .config
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    if !probe.models.is_empty() {
        let mut labels = Map::new();
        let mut ids = Vec::with_capacity(probe.models.len());
        for item in &probe.models {
            let id = item.id.trim();
            if id.is_empty() {
                continue;
            }
            ids.push(id.to_string());
            if let Some(label) = item.label.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != id) {
                labels.insert(id.to_string(), Value::String(label.to_string()));
            }
        }
        let merged = crate::application::llm_models::merge_remote_models(
            llm_models_from_config(&profile.config),
            ids,
            &current_model,
        );
        if let Some(target) = profile.config.as_object_mut() {
            target.insert("acpModelLabels".to_string(), Value::Object(labels));
            target.insert("modelsFetchedAt".to_string(), now_millis().into());
            if current_model.is_empty() {
                let preferred = probe
                    .current_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| merged.first().map(|m| m.name.clone()).unwrap_or_default());
                if !preferred.is_empty() {
                    target.insert("model".to_string(), Value::String(preferred));
                }
            }
        }
        set_llm_models(&mut profile.config, &merged)?;
    }

    if let Some(target) = profile.config.as_object_mut() {
        target.insert("acpSnapshot".to_string(), snapshot_value);
    }
    Ok(())
}

/// 当探测发生启动或握手异常时写入失败快照，方便界面展示具体原因与登录入口。
pub fn apply_probe_error_to_profile(profile: &mut ProviderProfile, error: &str) {
    if !profile.config.is_object() {
        profile.config = json!({});
    }
    let auth_required = error.contains("-32000")
        || error.to_ascii_lowercase().contains("authentication required");
    let snapshot = AcpAgentSnapshot {
        ready: false,
        auth_required,
        last_error: error.to_string(),
        ..Default::default()
    };
    if let (Some(target), Ok(value)) = (profile.config.as_object_mut(), serde_json::to_value(snapshot)) {
        target.insert("acpSnapshot".to_string(), value);
    }
}
