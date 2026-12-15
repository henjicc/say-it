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
pub use supervisor::{AcpPermissionPrompt, AcpPromptInput, AcpResumeSession, AcpRuntime};

use crate::providers::{
    llm_models_from_config, set_llm_models, LlmModelAvailability, LlmModelConfig, LlmModelSource,
    ProviderProfile,
};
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

/// 判断某个 ACP 模型是否支持调节思考程度（精确到单模型；旧快照无 `modelReasoning` 时回退到全局列表）。
pub fn acp_model_supports_reasoning(profile: &ProviderProfile, model_name: &str) -> bool {
    if !is_acp_provider(profile) {
        return false;
    }
    if let Some(map) = profile
        .config
        .pointer("/acpSnapshot/modelReasoning")
        .and_then(Value::as_object)
    {
        if !map.is_empty() {
            return map
                .get(model_name.trim())
                .and_then(|entry| entry.get("options"))
                .and_then(Value::as_array)
                .is_some_and(|opts| !opts.is_empty());
        }
    }
    profile
        .config
        .pointer("/acpSnapshot/availableReasoningValues")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty())
}

/// 读取某个 ACP 模型的默认思考档位（来自 `modelReasoning[model].defaultValue`）。
pub fn acp_default_reasoning_for_model(profile: &ProviderProfile, model_name: &str) -> String {
    if let Some(entry) = profile
        .config
        .pointer("/acpSnapshot/modelReasoning")
        .and_then(Value::as_object)
        .and_then(|map| map.get(model_name.trim()))
    {
        if let Some(def) = entry
            .get("defaultValue")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return def.to_string();
        }
        if let Some(first) = entry
            .get("options")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|opt| opt.get("value"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return first.to_string();
        }
    }
    String::new()
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

/// 将 ACP 探测结果回写到供应商配置：更新快照、模型显示名映射、模型列表与每模型思考档位。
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
        let existing = llm_models_from_config(&profile.config);
        let mut labels = Map::new();
        let mut merged = Vec::with_capacity(probe.models.len() + 2);
        for item in &probe.models {
            let id = item.id.trim();
            if id.is_empty() || merged.iter().any(|m: &LlmModelConfig| m.name == id) {
                continue;
            }
            if let Some(label) = item
                .label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != id)
            {
                labels.insert(id.to_string(), Value::String(label.to_string()));
            }
            let meta = probe.snapshot.model_reasoning.get(id);
            let allowed_values: Vec<&str> = meta
                .map(|m| m.options.iter().map(|o| o.value.as_str()).collect())
                .unwrap_or_default();
            let default_effort = meta
                .and_then(|m| {
                    m.default_value
                        .as_deref()
                        .filter(|v| !v.is_empty())
                        .or_else(|| m.options.first().map(|o| o.value.as_str()))
                })
                .unwrap_or("")
                .to_string();
            let mut model = existing
                .iter()
                .find(|m| m.name == id)
                .cloned()
                .unwrap_or_else(|| LlmModelConfig::remote(id.to_string()));
            model.name = id.to_string();
            model.source = LlmModelSource::Remote;
            model.availability = LlmModelAvailability::Available;
            if allowed_values.is_empty() {
                if !probe.snapshot.model_reasoning.is_empty() {
                    model.reasoning_effort.clear();
                }
            } else if !allowed_values
                .iter()
                .any(|v| v.eq_ignore_ascii_case(model.reasoning_effort.trim()))
            {
                model.reasoning_effort = default_effort;
            }
            merged.push(model);
        }
        // 保留用户手动添加的条目；旧版远程残余条目（如迁移前的 legacy 笛卡尔组合项）随探测自然清理。
        for manual in existing
            .into_iter()
            .filter(|m| m.source == LlmModelSource::Manual)
        {
            if !merged.iter().any(|m| m.name == manual.name) {
                merged.push(manual);
            }
        }
        merged.sort_by_key(|m| m.name.to_lowercase());

        let current_valid = !current_model.is_empty()
            && merged.iter().any(|m| m.name == current_model);
        if let Some(target) = profile.config.as_object_mut() {
            target.insert("acpModelLabels".to_string(), Value::Object(labels));
            target.insert("modelsFetchedAt".to_string(), now_millis().into());
            if !current_valid {
                let preferred = merged
                    .iter()
                    .find(|m| {
                        current_model.starts_with(&format!("{}-", m.name))
                            || current_model.starts_with(&format!("{}/", m.name))
                    })
                    .map(|m| m.name.clone())
                    .or_else(|| {
                        probe
                            .current_model
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty() && merged.iter().any(|m| m.name == *s))
                            .map(str::to_string)
                    })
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
