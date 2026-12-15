use serde::Serialize;
use std::collections::HashSet;

use crate::commands::common::{provider_settings_response, read_provider_settings};
use crate::providers::plugin::PluginRegistry;
use crate::providers::registry::{self, FileTranscriptionRoute};
use crate::providers::ProviderSettingsResponse;
use crate::state::RuntimeState;

pub const CATALOG_VERSION: u32 = 5;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogItem {
    pub id: String,
    pub label: String,
    pub provider_id: String,
    pub category: String,
    pub protocol: String,
    pub scenes: Vec<String>,
    pub supports_vocabulary: bool,
    /// 已按「未声明即不支持」解析，前端直接消费。
    pub supports_context: bool,
    pub supports_alignment_timestamps: bool,
    /// 已按 `category` 兜底解析，前端直接消费，不再感知"未声明"状态。
    pub emits_partial_results: bool,
    /// 已按缺省 `true` 解析，前端据此决定该模型默认在界面中显示还是收进「添加模型」。
    pub shown_by_default: bool,
    pub is_default_realtime: bool,
    pub is_default_file: bool,
    pub is_qwen_realtime: bool,
    pub is_qwen_file: bool,
    pub is_qwen_short_audio_file: bool,
    pub is_funasr_flash_file: bool,
    /// SDK 能力模块 ID，界面按它查 `ModelCatalog::pricing`。本地模型没有。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability_id: Option<String>,
    /// 官方扩展插件复用的内置供应商 ID（如 `bailian`），用于归并到该供应商的模型管理页与品牌图标。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_languages: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_recognition_limits: Option<crate::providers::sdk_runtime::FileRecognitionLimits>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub version: u32,
    pub default_realtime_model: String,
    pub default_file_model: String,
    pub models: Vec<ModelCatalogItem>,
    pub providers: ProviderSettingsResponse,
    /// SDK 登记的参考价，见 `sdk_runtime::SDK_PRICING`；界面按模型的 `capabilityId` 或大模型供应商查找。
    pub pricing: serde_json::Value,
}

pub fn build_catalog(
    providers: ProviderSettingsResponse,
    plugins: &PluginRegistry,
) -> ModelCatalog {
    let enabled_provider_ids = providers
        .profiles
        .iter()
        .filter(|provider| provider.enabled)
        .map(|provider| provider.id.as_str())
        .collect::<HashSet<_>>();
    let models = registry::models()
        .iter()
        .chain(plugins.models())
        .filter_map(|model| {
            let effective_provider_id = if enabled_provider_ids.contains(model.provider_id.as_str()) {
                model.provider_id.clone()
            } else if let Some(kind) =
                crate::providers::catalog_provider_id_to_llm_kind(&model.provider_id)
            {
                providers
                    .profiles
                    .iter()
                    .find(|provider| provider.enabled && provider.kind == kind)
                    .map(|provider| provider.id.clone())?
            } else {
                return None;
            };
            Some((model, effective_provider_id))
        })
        .filter(|(model, _)| {
            model.protocol != crate::providers::apple_speech::PROTOCOL
                || crate::providers::apple_speech::runtime_available()
        })
        .map(|(model, effective_provider_id)| {
            let route = registry::file_transcription_route(&model.id);
            let sdk_module = model.sdk_capability_source.as_ref().and(model.capability_id.as_deref());
            ModelCatalogItem {
                id: model.id.clone(),
                label: model.label.clone(),
                provider_id: effective_provider_id,
                category: model.category.clone(),
                protocol: model.protocol.clone(),
                scenes: model.scenes.clone(),
                supports_vocabulary: model.supports_vocabulary,
                supports_context: model.supports_context.unwrap_or(false),
                supports_alignment_timestamps: model.supports_alignment_timestamps,
                emits_partial_results: model.emits_partial_results(),
                shown_by_default: model.shown_by_default.unwrap_or(true),
                is_default_realtime: model.is_default_realtime,
                is_default_file: model.is_default_file,
                is_qwen_realtime: matches!(
                    registry::realtime_asr_family(&model.id),
                    crate::providers::registry::RealtimeAsrFamily::QwenRealtime
                ),
                is_qwen_file: model.id.starts_with("qwen3-asr-flash-filetrans"),
                is_qwen_short_audio_file: route == FileTranscriptionRoute::SyncQwen,
                is_funasr_flash_file: route == FileTranscriptionRoute::SyncFunAsrFlash,
                capability_id: model.capability_id.clone(),
                credential_provider_id: plugins
                    .credential_provider_id_for_provider(&model.provider_id)
                    .map(str::to_string),
                translation_languages: sdk_module
                    .and_then(|id| crate::providers::sdk_runtime::SDK_TRANSLATION_LANGUAGES.get(id))
                    .cloned(),
                file_recognition_limits: sdk_module
                    .and_then(|id| crate::providers::sdk_runtime::SDK_FILE_RECOGNITION_LIMITS.get(id))
                    .cloned(),
            }
        })
        .collect();
    let mut pricing = crate::providers::sdk_runtime::SDK_PRICING.clone();
    if let Some(capabilities) = pricing
        .as_object_mut()
        .and_then(|root| root.get_mut("capabilities"))
        .and_then(|value| value.as_object_mut())
    {
        for (module_id, cap_pricing) in plugins.capability_pricing() {
            capabilities.entry(module_id).or_insert(cap_pricing);
        }
    }
    ModelCatalog {
        version: CATALOG_VERSION,
        default_realtime_model: registry::default_realtime_model().into(),
        default_file_model: registry::default_file_model().into(),
        models,
        providers,
        pricing,
    }
}

#[tauri::command]
pub(crate) fn get_model_catalog(
    state: tauri::State<'_, RuntimeState>,
) -> Result<ModelCatalog, String> {
    let plugins = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败")?;
    Ok(build_catalog(
        provider_settings_response(read_provider_settings(&state)?, Some(&state.credentials)),
        &plugins,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{normalize_settings, ProviderSettings};

    #[test]
    fn catalog_is_complete_and_defaults_exist() {
        let catalog = build_catalog(
            provider_settings_response(normalize_settings(ProviderSettings::default()), None),
            &PluginRegistry::default(),
        );
        // 默认配置启用 4 个内置在线供应商（百炼 10 + 火山 2 + 硅基 4 + Groq 2 = 18）+ 内置 PP-OCR (1) + Apple (macOS 1)。
        let expected = if crate::providers::apple_speech::runtime_available() {
            20
        } else {
            19
        };
        assert_eq!(catalog.models.len(), expected);
        assert!(catalog
            .models
            .iter()
            .any(|m| m.id == catalog.default_realtime_model && m.is_default_realtime));
        assert!(catalog
            .models
            .iter()
            .any(|m| m.id == catalog.default_file_model && m.is_default_file));
        assert!(catalog.models.iter().all(|m| !m.scenes.is_empty()));
    }

    #[test]
    fn emits_partial_results_falls_back_to_category() {
        // 内置模型都没有显式声明，必须按 category 推导出与改动前一致的行为，
        // 否则旧插件清单升级后下拉标注会集体错位。
        let catalog = build_catalog(
            provider_settings_response(normalize_settings(ProviderSettings::default()), None),
            &PluginRegistry::default(),
        );
        for model in &catalog.models {
            assert_eq!(
                model.emits_partial_results,
                model.category == "realtime",
                "模型 {} 的中间结果推导与 category 不一致",
                model.id
            );
        }
    }

    #[test]
    fn explicit_emits_partial_results_overrides_category() {
        // 说完一句才出字的实时模型：category 是 realtime，但必须能声明自己没有中间结果。
        let model: registry::ModelInfo = serde_json::from_value(serde_json::json!({
            "id": "x", "label": "X", "providerId": "p", "category": "realtime",
            "protocol": "plugin-asr", "supportsVocabulary": false,
            "supportsAlignmentTimestamps": false, "emitsPartialResults": false,
            "scenes": ["dictationRealtime"], "isDefaultRealtime": false, "isDefaultFile": false
        }))
        .unwrap();
        assert!(!model.emits_partial_results());
    }

    #[test]
    fn host_driven_sentence_model_previews_whatever_its_manifest_says() {
        // 宿主给整句模型出预览之前打包的清单都写着 false，标注要跟着宿主的实际行为走。
        let model: registry::ModelInfo = serde_json::from_value(serde_json::json!({
            "id": "local-sensevoice-sentence-int8", "label": "SenseVoice", "providerId": "p",
            "category": "realtime", "protocol": "local-sherpa-offline",
            "supportsVocabulary": false, "supportsAlignmentTimestamps": false,
            "emitsPartialResults": false,
            "scenes": ["dictationRealtime"], "isDefaultRealtime": false, "isDefaultFile": false
        }))
        .unwrap();
        assert!(model.emits_partial_results());
    }

    #[test]
    fn disabled_or_missing_default_uses_enabled_capable_provider() {
        let mut settings = ProviderSettings::default();
        settings.profiles[0].enabled = false;
        settings.defaults.asr = "missing".into();
        settings.profiles.push(crate::providers::ProviderProfile {
            keep_loaded: false,
            id: "fallback".into(),
            kind: "test".into(),
            display_name: "Fallback".into(),
            auth_kind: "none".into(),
            capabilities: vec!["asr".into()],
            enabled: true,
            config: serde_json::json!({}),
            config_fields: vec![],
            actions: vec![],
        });
        let catalog = build_catalog(
            provider_settings_response(normalize_settings(settings), None),
            &PluginRegistry::default(),
        );
        let effective = catalog
            .providers
            .profiles
            .iter()
            .find(|p| p.effective_capabilities.iter().any(|c| c == "asr"));
        assert_eq!(effective.map(|p| p.id.as_str()), Some("bailian"));
    }

    #[test]
    fn merges_plugin_speech_translation_model_and_capability_pricing_into_catalog() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-catalog-plugin-pricing-{}",
            uuid::Uuid::new_v4()
        ));
        let plugin_dir = dir.join("demo-livetranslate");
        std::fs::create_dir_all(plugin_dir.join("connector")).unwrap();
        std::fs::write(plugin_dir.join("connector/index.js"), b"export default () => ({})").unwrap();
        std::fs::write(
            plugin_dir.join("sayit-package.json"),
            br#"{"formatVersion":1,"kind":"provider-plugin","entry":"manifest.json"}"#,
        )
        .unwrap();
        std::fs::write(
            plugin_dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": "demo-livetranslate",
                "name": "Demo LiveTranslate",
                "version": "1.0.0",
                "provider": {
                    "id": "demo-livetranslate",
                    "displayName": "Demo LiveTranslate",
                    "authKind": "api-key",
                    "capabilities": ["speech-translation"],
                    "config": {},
                    "configFields": [],
                    "actions": []
                },
                "source": { "namespace": "demo-livetranslate" },
                "capabilities": [{
                    "moduleId": "demo-livetranslate.st.qwen3.8-flash-rt",
                    "kind": "speech-translation",
                    "providerIds": ["demo-livetranslate"],
                    "modelId": "qwen3.8-livetranslate-flash-realtime",
                    "operations": ["speech-translation"],
                    "features": ["voice-clone"],
                    "tags": ["cloud"],
                    "executionModes": ["realtime"],
                    "pricing": {
                        "billing": "tokens",
                        "currency": "CNY",
                        "inputPerMillionTokens": 40,
                        "outputPerMillionTokens": 160,
                        "audioTokenRate": {
                            "inputTokensPerSecond": 12.5,
                            "outputTokensPerSecond": 12.5,
                            "source": "test"
                        }
                    }
                }],
                "models": [{
                    "id": "qwen3.8-livetranslate-flash-realtime",
                    "label": "Qwen3.8-LiveTranslate-Flash-Realtime",
                    "providerId": "demo-livetranslate",
                    "capabilityId": "demo-livetranslate.st.qwen3.8-flash-rt",
                    "isDefaultRealtime": true,
                    "isDefaultFile": false
                }],
                "runtime": {
                    "kind": "javascript",
                    "entrypoint": "connector/index.js",
                    "hostApiVersion": 1,
                    "permissions": ["network"],
                    "network": { "allowedHosts": ["dashscope.aliyuncs.com"] }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let plugins = crate::providers::plugin::load_registry_from(&dir).unwrap();
        assert!(
            !plugins.has_errors(),
            "{:?}",
            plugins.snapshot_with_provider_settings(None).errors
        );
        let mut settings = normalize_settings(ProviderSettings::default());
        plugins.merge_provider_profiles(&mut settings);
        let catalog = build_catalog(provider_settings_response(settings, None), &plugins);
        let model = catalog
            .models
            .iter()
            .find(|item| item.id == "qwen3.8-livetranslate-flash-realtime")
            .expect("live interpret model should appear in unified catalog");
        assert_eq!(model.category, "liveInterpret");
        assert_eq!(
            catalog.pricing["capabilities"]["demo-livetranslate.st.qwen3.8-flash-rt"]["currency"],
            "CNY"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
