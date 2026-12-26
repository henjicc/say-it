use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub mod acp;
pub mod alibabacloud;
pub mod apple_speech;
pub mod browser_session_capture;
pub mod capabilities;
pub mod credential_store;
pub(crate) mod credential_vault;
pub(crate) mod custom_llm;
#[cfg(not(sayit_sdk_host))]
pub mod local_asr;
#[cfg(sayit_sdk_host)]
pub mod local_asr {
    pub mod cache {
        #[derive(Clone, Debug, serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        pub struct ResidencyStatus {
            pub state: String,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub error: Option<String>,
        }

        pub fn supports_residency(engine: &str) -> bool {
            matches!(
                engine,
                "sherpa-onnx-offline"
                    | "transcribe-cpp"
                    | "sherpa-onnx-online"
                    | "sherpa-onnx-punctuation"
                    | crate::providers::local_llm::ENGINE
            )
        }

        pub fn status(
            _spec: &crate::providers::plugin::LocalModelSpec,
        ) -> Result<ResidencyStatus, String> {
            Ok(ResidencyStatus {
                state: "unloaded".into(),
                error: None,
            })
        }
    }
}
pub mod local_llm;
pub mod model_download;
pub mod plugin;
pub mod plugin_capability;
pub mod plugin_package;
pub mod plugin_runtime;
pub mod plugin_secrets;
pub mod registry;
pub mod sdk_runtime;
pub(crate) mod shared_http;
#[cfg(test)]
mod testing;

/// 一次识别请求携带的定制数据。内容由应用层的全局热词与上下文渲染得到
/// （见 `application::customization`），供应商层只负责按模型声明的能力下发：
/// `supportsVocabulary` 的模型收到 `hotwords`，`supportsContext` 的模型收到 `context`。
#[derive(Clone, Debug, Default)]
pub struct RequestCustomization {
    pub hotwords: Vec<alibabacloud::HotwordEntry>,
    pub context: String,
}

impl RequestCustomization {
    /// 把定制数据写进插件调用载荷。空字段不写：插件只在宿主真的有内容下发时才看到
    /// `hotwords` / `context`，可以据此区分"用户没配"和"模型不支持"。
    pub fn write_into(&self, payload: &mut serde_json::Map<String, Value>) {
        if !self.hotwords.is_empty() {
            if let Ok(value) = serde_json::to_value(&self.hotwords) {
                payload.insert("hotwords".into(), value);
            }
        }
        if !self.context.trim().is_empty() {
            payload.insert("context".into(), json!(self.context));
        }
    }
}

pub const BAILIAN_PROVIDER_ID: &str = "bailian";
pub const VOLCENGINE_PROVIDER_ID: &str = "volcengine";
/// 火山引擎内置供应商里方舟大模型的密钥字段。
pub const VOLCENGINE_ARK_KEY_FIELD: &str = "arkApiKey";
pub const SILICONFLOW_PROVIDER_ID: &str = "siliconflow";
pub const GROQ_LLM_PROVIDER_ID: &str = "llm-groq";
pub const GROQ_DEFAULT_LLM_MODEL_ID: &str = "qwen/qwen3.8-27b";
const PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID: &str = "openai/gpt-oss-20b";
/// 旧默认模型的一次性迁移标记，写在 Groq 供应商配置里。
const GROQ_DEFAULT_MODEL_MIGRATED_KEY: &str = "groqDefaultModelMigrated";
pub const SYSTEM_OCR_PROVIDER_ID: &str = "system-ocr";
pub const PPOCR_PROVIDER_ID: &str = "local-ppocr";
pub const PPOCR_MODEL_ID: &str = "local-ppocr-v6-tiny";
pub const LEGACY_PPOCR_PACK_ID: &str = "official.ppocr-v6-tiny";

pub const DEFAULT_LLM_TEMPERATURE: f64 = 0.1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmModelConfig {
    pub name: String,
    #[serde(default)]
    pub source: LlmModelSource,
    #[serde(default)]
    pub availability: LlmModelAvailability,
    #[serde(default = "default_reasoning_effort")]
    pub reasoning_effort: String,
    #[serde(default = "default_llm_temperature")]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

impl LlmModelConfig {
    pub fn manual(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            source: LlmModelSource::Manual,
            availability: LlmModelAvailability::Unknown,
            reasoning_effort: default_reasoning_effort(),
            temperature: default_llm_temperature(),
            max_tokens: None,
        }
    }

    pub fn remote(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            source: LlmModelSource::Remote,
            availability: LlmModelAvailability::Available,
            reasoning_effort: default_reasoning_effort(),
            temperature: default_llm_temperature(),
            max_tokens: None,
        }
    }

    pub fn has_custom_options(&self) -> bool {
        self.reasoning_effort != default_reasoning_effort()
            || self.temperature != Some(DEFAULT_LLM_TEMPERATURE)
            || self.max_tokens.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LlmModelSource {
    Remote,
    #[default]
    Manual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LlmModelAvailability {
    Available,
    Missing,
    #[default]
    Unknown,
}

/// 默认关闭思考：听写后处理要快，不能关闭的模型在请求时按最低档发送。
fn default_reasoning_effort() -> String {
    "zero".to_string()
}

fn default_llm_temperature() -> Option<f64> {
    Some(DEFAULT_LLM_TEMPERATURE)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderProfile {
    #[serde(default)]
    pub keep_loaded: bool,
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub auth_kind: String,
    pub capabilities: Vec<String>,
    pub enabled: bool,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub config_fields: Vec<ProviderConfigField>,
    #[serde(default)]
    pub actions: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDefaults {
    pub asr: String,
    /// 预留给 LLM 后处理能力的默认供应商；空串表示未设置。旧 JSON 没有这个字段，靠 `#[serde(default)]` 兼容。
    #[serde(default)]
    pub llm: String,
    #[serde(default)]
    pub translation: String,
    /// OCR 能力默认供应商；空串表示未设置，normalize 后落到当前平台默认 OCR。旧 JSON 靠 `#[serde(default)]` 兼容。
    #[serde(default)]
    pub ocr: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettings {
    pub profiles: Vec<ProviderProfile>,
    pub defaults: ProviderDefaults,
}

impl Default for ProviderSettings {
    fn default() -> Self {
        Self {
            profiles: builtin_profiles(),
            defaults: ProviderDefaults {
                asr: BAILIAN_PROVIDER_ID.to_string(),
                llm: GROQ_LLM_PROVIDER_ID.to_string(),
                translation: BAILIAN_PROVIDER_ID.to_string(),
                ocr: PPOCR_PROVIDER_ID.to_string(),
            },
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_api_key: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured: Option<bool>,
    /// 已保存的密钥字段；一家供应商有几把密钥时，前端按字段判断哪种能力可用。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configured_secrets: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderListItem {
    pub keep_loaded: bool,
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub auth_kind: String,
    pub capabilities: Vec<String>,
    pub enabled: bool,
    pub is_default_asr: bool,
    pub effective_capabilities: Vec<String>,
    pub config_fields: Vec<ProviderConfigField>,
    pub actions: Vec<String>,
    pub status: Option<ProviderStatus>,
    /// 非密钥配置（如热词、语种提示等），用于前端回显；apiKey 等密钥字段会被剔除。
    pub config: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfigField {
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub secret: bool,
    /// 这把密钥只解锁供应商的某一种能力（如火山引擎的语音与方舟大模型各用一把）；不填即全部能力。
    /// 只给内置供应商用，由 `config_fields_for` 现算，不从插件清单读入。
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub capability: Option<String>,
}

pub(crate) fn is_sensitive_config_key(key: &str) -> bool {
    let normalized = key
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    matches!(
        normalized.as_str(),
        "authorization"
            | "cookie"
            | "credential"
            | "password"
            | "passwd"
            | "secret"
            | "accesskeysecret"
    ) || normalized.ends_with("apikey")
        || normalized.ends_with("password")
        || normalized.ends_with("privatekey")
        || normalized.ends_with("secret")
        || normalized.ends_with("token")
}

fn is_host_secret_field(auth_kind: &str, field: &ProviderConfigField) -> bool {
    field.secret
        || field.field_type.eq_ignore_ascii_case("password")
        || is_sensitive_config_key(&field.key)
        || (auth_kind == "api-key" && field.key.eq_ignore_ascii_case("apiKey"))
}

pub(crate) fn secret_config_keys(profile: &ProviderProfile) -> std::collections::HashSet<String> {
    let mut keys = profile
        .config_fields
        .iter()
        .filter(|field| is_host_secret_field(&profile.auth_kind, field))
        .map(|field| field.key.clone())
        .collect::<std::collections::HashSet<_>>();
    if profile.auth_kind == "api-key" {
        keys.insert("apiKey".into());
    }
    if let Some(config) = profile.config.as_object() {
        keys.extend(
            config
                .keys()
                .filter(|key| is_sensitive_config_key(key))
                .cloned(),
        );
    }
    keys
}

pub fn config_fields_for(profile: &ProviderProfile) -> Vec<ProviderConfigField> {
    let mut fields = if !profile.config_fields.is_empty() {
        profile.config_fields.clone()
    } else {
        match profile.kind.as_str() {
            "sdk:bailian" => vec![
                ProviderConfigField {
                    key: "apiKey".into(),
                    label: "API Key".into(),
                    field_type: "password".into(),
                    secret: true,
                    capability: None,
                },
                ProviderConfigField {
                    key: "workspaceId".into(),
                    label: "业务空间 ID（可选）".into(),
                    field_type: "text".into(),
                    secret: false,
                    capability: None,
                },
            ],
            // 豆包语音的 Key 同时用于识别与机器翻译，方舟大模型使用专用密钥。
            "sdk:volcengine" => vec![
                ProviderConfigField {
                    key: "apiKey".into(),
                    label: "语音 API Key".into(),
                    field_type: "password".into(),
                    secret: true,
                    capability: None,
                },
                ProviderConfigField {
                    key: VOLCENGINE_ARK_KEY_FIELD.into(),
                    label: "方舟 API Key".into(),
                    field_type: "password".into(),
                    secret: true,
                    capability: Some("llm".into()),
                },
            ],
            "llm:groq" => vec![ProviderConfigField {
                key: "apiKey".into(),
                label: "API Key".into(),
                field_type: "password".into(),
                secret: true,
                capability: None,
            }],
            kind if kind.starts_with("llm:") => vec![
                ProviderConfigField {
                    key: "apiKey".into(),
                    label: "API Key".into(),
                    field_type: "password".into(),
                    secret: true,
                    capability: None,
                },
                ProviderConfigField {
                    key: "model".into(),
                    label: "模型".into(),
                    field_type: "text".into(),
                    secret: false,
                    capability: None,
                },
            ],
            _ if profile.auth_kind == "api-key" => vec![ProviderConfigField {
                key: "apiKey".into(),
                label: "API Key".into(),
                field_type: "password".into(),
                secret: true,
                capability: None,
            }],
            _ => Vec::new(),
        }
    };
    for field in &mut fields {
        field.secret = is_host_secret_field(&profile.auth_kind, field);
    }
    if profile.auth_kind == "api-key" && !fields.iter().any(|field| field.secret) {
        fields.push(ProviderConfigField {
            key: "apiKey".into(),
            label: "API Key".into(),
            field_type: "password".into(),
            secret: true,
            capability: None,
        });
    }
    fields
}

pub fn actions_for(profile: &ProviderProfile) -> Vec<String> {
    if !profile.actions.is_empty() {
        return profile.actions.clone();
    }
    match profile.kind.as_str() {
        "sdk:bailian" => vec!["manageHotwords".into(), "testRealtimeAsr".into()],
        _ => Vec::new(),
    }
}

pub fn sanitized_config(profile: &ProviderProfile) -> Value {
    let mut sanitized = profile.config.clone();
    if let Some(obj) = sanitized.as_object_mut() {
        for field in secret_config_keys(profile) {
            obj.remove(&field);
        }
    }
    sanitized
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettingsResponse {
    pub profiles: Vec<ProviderListItem>,
    pub defaults: ProviderDefaults,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDefaultProviderRequest {
    pub capability: String,
    pub provider_id: String,
}

pub fn bailian_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: BAILIAN_PROVIDER_ID.to_string(),
        kind: "sdk:bailian".to_string(),
        display_name: "阿里云百炼".to_string(),
        auth_kind: "api-key".to_string(),
        // 同一把百炼 Key 同时供 ASR 识别与 Qwen-MT 翻译（llm 能力）使用，不新增独立供应商。
        capabilities: vec![
            "asr".to_string(),
            "llm".to_string(),
            "translation".to_string(),
        ],
        enabled: true,
        config: json!({
            "vocabularyIds": {},
            "languageHints": [],
            "semanticPunctuationEnabled": false,
            "maxSentenceSilence": 1300,
            "multiThresholdModeEnabled": false,
            "heartbeat": false,
            "speechNoiseThreshold": null
        }),
        config_fields: vec![],
        actions: vec![],
    }
}

pub fn volcengine_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: VOLCENGINE_PROVIDER_ID.to_string(),
        kind: "sdk:volcengine".to_string(),
        display_name: "火山引擎".to_string(),
        auth_kind: "api-key".to_string(),
        capabilities: vec!["asr".to_string(), "llm".to_string(), "translation".to_string()],
        enabled: true,
        config: json!({}),
        config_fields: vec![],
        actions: vec![],
    }
}

pub fn siliconflow_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: SILICONFLOW_PROVIDER_ID.to_string(),
        kind: "sdk:siliconflow".to_string(),
        display_name: "硅基流动".to_string(),
        auth_kind: "api-key".to_string(),
        capabilities: vec!["asr".to_string(), "llm".to_string()],
        enabled: true,
        config: json!({}),
        config_fields: vec![],
        actions: vec![],
    }
}

pub fn groq_llm_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: GROQ_LLM_PROVIDER_ID.to_string(),
        kind: "llm:groq".to_string(),
        display_name: "Groq".to_string(),
        auth_kind: "api-key".to_string(),
        // Groq 的 LLM 与 Whisper ASR 复用同一份供应商配置和加密凭据。
        capabilities: vec!["llm".to_string(), "asr".to_string()],
        enabled: true,
        config: json!({
            "model": GROQ_DEFAULT_LLM_MODEL_ID,
            "models": [LlmModelConfig::manual(GROQ_DEFAULT_LLM_MODEL_ID)]
        }),
        config_fields: vec![],
        actions: vec![],
    }
}

#[cfg(target_os = "macos")]
pub fn system_ocr_display_name() -> &'static str {
    "macOS 系统 OCR"
}

#[cfg(target_os = "macos")]
pub fn system_ocr_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: SYSTEM_OCR_PROVIDER_ID.into(),
        kind: "builtin-macos-vision-ocr".into(),
        display_name: system_ocr_display_name().into(),
        auth_kind: "none".into(),
        capabilities: vec!["ocr".into()],
        enabled: true,
        config: json!({}),
        config_fields: vec![],
        actions: vec![],
    }
}

pub fn ppocr_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: PPOCR_PROVIDER_ID.into(),
        kind: "builtin-ppocr".into(),
        display_name: "内置 PP-OCRv6 Tiny".into(),
        auth_kind: "none".into(),
        capabilities: vec!["ocr".into()],
        enabled: true,
        config: json!({}),
        config_fields: vec![],
        actions: vec![],
    }
}

pub fn apple_speech_profile() -> ProviderProfile {
    ProviderProfile {
        keep_loaded: false,
        id: apple_speech::PROVIDER_ID.to_string(),
        kind: apple_speech::PROVIDER_KIND.to_string(),
        display_name: "Apple 系统本地识别".to_string(),
        auth_kind: "none".to_string(),
        capabilities: vec!["asr".to_string()],
        enabled: true,
        config: json!({}),
        config_fields: vec![],
        actions: vec![],
    }
}

pub fn find_profile<'a>(settings: &'a ProviderSettings, id: &str) -> Option<&'a ProviderProfile> {
    settings.profiles.iter().find(|profile| profile.id == id)
}

/// 通过「添加供应商」创建但同时在 SDK 中提供官方语音识别能力的供应商（逻辑目录 ID ↔ profile kind）。
/// 与大模型共用同一份 profile 凭据，新增支持 ASR 的可添加供应商只需在此登记。
const ADDABLE_ASR_LLM_PROVIDERS: &[(&str, &str)] = &[
    ("llm-deepseek", "llm:deepseek"),
    ("llm-mimo", "llm:mimo"),
    ("llm-bigmodel", "llm:bigmodel"),
    ("llm-minimax", "llm:minimax"),
    ("llm-gemini", "llm:gemini"),
];

pub fn catalog_provider_id_to_llm_kind(catalog_provider_id: &str) -> Option<&'static str> {
    ADDABLE_ASR_LLM_PROVIDERS
        .iter()
        .find(|(id, _)| *id == catalog_provider_id)
        .map(|(_, kind)| *kind)
}

pub fn provider_adapter_supports_builtin_asr(adapter: &str) -> bool {
    ADDABLE_ASR_LLM_PROVIDERS
        .iter()
        .any(|(_, kind)| kind.strip_prefix("llm:") == Some(adapter))
}

pub fn provider_kind_supports_builtin_asr(kind: &str) -> bool {
    matches!(
        kind,
        "sdk:bailian" | "sdk:volcengine" | "sdk:siliconflow" | "llm:groq"
    ) || ADDABLE_ASR_LLM_PROVIDERS
        .iter()
        .any(|(_, mapped_kind)| *mapped_kind == kind)
}

/// 将模型目录里声明的逻辑供应商 ID 解析到用户实际保存的 profile ID。
/// 可添加的大模型供应商（如 DeepSeek、MiMo、智谱、MiniMax、Gemini）profile ID 带随机后缀，
/// 这里按 `kind` 映射到同一份凭据。
pub fn resolve_catalog_provider_id(settings: &ProviderSettings, catalog_provider_id: &str) -> String {
    if find_profile(settings, catalog_provider_id).is_some() {
        return catalog_provider_id.to_string();
    }
    if let Some(kind) = catalog_provider_id_to_llm_kind(catalog_provider_id) {
        if let Some(profile) = settings
            .profiles
            .iter()
            .find(|p| p.enabled && p.kind == kind)
        {
            return profile.id.clone();
        }
    }
    catalog_provider_id.to_string()
}

/// 校验模型所属的逻辑供应商与实际执行的 profile 是否匹配。
pub fn builtin_asr_route_matches_profile(route_provider_id: &str, profile: &ProviderProfile) -> bool {
    route_provider_id == profile.id
        || catalog_provider_id_to_llm_kind(route_provider_id) == Some(profile.kind.as_str())
}

/// 删除供应商配置时只移除 profile；本地加密凭据按产品语义保留，便于重新安装插件或恢复配置。
/// 凭据只允许由未来明确的“忘记凭据”操作删除，卸载/移除供应商不得隐式清理。
pub fn remove_profile_preserving_credentials(settings: &mut ProviderSettings, id: &str) {
    settings.profiles.retain(|profile| profile.id != id);
}

/// 内置供应商清单：新增供应商时在这里追加一个 profile 构造函数。
pub fn builtin_profiles() -> Vec<ProviderProfile> {
    vec![
        bailian_profile(),
        volcengine_profile(),
        siliconflow_profile(),
        groq_llm_profile(),
        #[cfg(target_os = "macos")]
        system_ocr_profile(),
        ppocr_profile(),
        apple_speech_profile(),
    ]
}

pub fn llm_models_from_config(config: &Value) -> Vec<LlmModelConfig> {
    let mut models = config
        .get("models")
        .cloned()
        .and_then(|value| serde_json::from_value::<Vec<LlmModelConfig>>(value).ok())
        .unwrap_or_default();
    models.retain(|model| !model.name.trim().is_empty());
    for model in &mut models {
        model.name = model.name.trim().to_string();
    }
    let mut unique = Vec::with_capacity(models.len());
    for model in models {
        if !unique
            .iter()
            .any(|item: &LlmModelConfig| item.name == model.name)
        {
            unique.push(model);
        }
    }
    let current = config
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !current.is_empty() && !unique.iter().any(|item| item.name == current) {
        unique.push(LlmModelConfig::manual(current));
    }
    unique
}

pub fn set_llm_models(config: &mut Value, models: &[LlmModelConfig]) -> Result<(), String> {
    let target = config
        .as_object_mut()
        .ok_or_else(|| "大语言模型配置格式异常".to_string())?;
    target.insert(
        "models".to_string(),
        serde_json::to_value(models).map_err(|error| error.to_string())?,
    );
    Ok(())
}

/// SDK 还没有登记、界面里可以添加的供应商，经它们的 OpenAI 兼容接口请求。
fn unregistered_llm_base_url(adapter: &str) -> Option<&'static str> {
    match adapter {
        "anthropic" => Some("https://api.anthropic.com/v1"),
        "open_router" => Some("https://openrouter.ai/api/v1"),
        _ => None,
    }
}

/// 交给 SDK 的供应商 ID，以及 SDK 不认识时需要给出的接口地址。SDK 登记过的供应商不传地址，
/// 由 SDK 按模型选 Chat Completions、Responses 或 Google Gemini 原生官方地址。
pub fn sdk_llm_endpoint(profile: &ProviderProfile) -> Result<(String, Option<String>), String> {
    let adapter = llm_adapter(profile).ok_or_else(|| "大语言模型供应商类型无效".to_string())?;
    let (provider_id, base_url) = match adapter {
        "custom" => {
            let endpoint = profile
                .config
                .get("endpoint")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            crate::providers::plugin_runtime::validate_custom_http_endpoint(endpoint)
                .map_err(|reason| format!("{} 的接口地址无效：{reason}", profile.display_name))?;
            // SDK 把末尾的 /messages 当作 Anthropic 请求路径。显式补 /v1 可保留 OpenAI 兼容网关的前缀。
            let base = endpoint.trim_end_matches('/');
            let normalized = if base.ends_with("/messages") {
                format!("{base}/v1")
            } else {
                endpoint.to_string()
            };
            ("custom", Some(normalized))
        }
        // Google Gemini 走 SDK 第一方 google-ai-studio 原生通道（支持 google-gemini 协议、原生联网与思考档位）。
        "gemini" => ("google-ai-studio", None),
        adapter => (adapter, unregistered_llm_base_url(adapter).map(str::to_string)),
    };
    Ok((provider_id.to_string(), base_url))
}

/// 大语言模型的供应商类型，即 SDK 供应商 ID。内置阿里云百炼的 Key 同时用于识别、翻译与对话，
/// 内置火山引擎同时带方舟大模型，都不必再单独添加大模型供应商。
pub fn llm_adapter(profile: &ProviderProfile) -> Option<&str> {
    match profile.kind.as_str() {
        "sdk:bailian" => Some("bailian"),
        "sdk:volcengine" => Some("volcengine"),
        "sdk:siliconflow" => Some("siliconflow"),
        kind => kind.strip_prefix("llm:"),
    }
}

/// 大模型请求用的密钥字段：有专管大模型的密钥（如火山引擎的方舟密钥）就用它，否则是 `apiKey`。
fn llm_key_field(profile: &ProviderProfile) -> Option<ProviderConfigField> {
    config_fields_for(profile)
        .into_iter()
        .find(|field| field.secret && field.capability.as_deref() == Some("llm"))
}

pub fn llm_api_key_field(profile: &ProviderProfile) -> String {
    llm_key_field(profile).map_or_else(|| "apiKey".to_string(), |field| field.key)
}

/// 缺少大模型密钥时的提示：「请先在「设置 → 模型与服务 → 火山引擎」填写 方舟 API Key」。
pub fn missing_llm_api_key_message(profile: &ProviderProfile) -> String {
    let label = llm_key_field(profile).map_or_else(|| "API Key".to_string(), |field| field.label);
    format!("请先在「设置 → 模型与服务 → {}」填写 {label}", profile.display_name)
}

/// 供应商模型列表里主动隐藏的模型（含 SDK 已退市/下线的旧模型，以及 DeepSeek 主界面隐藏的 V4 Pro）。
pub(crate) fn is_hidden_llm_model(profile: &ProviderProfile, model_name: &str) -> bool {
    match llm_adapter(profile) {
        Some("deepseek") => model_name.eq_ignore_ascii_case("deepseek-v4-pro"),
        Some("siliconflow") => model_name.eq_ignore_ascii_case("moonshotai/Kimi-K2.7-Code"),
        Some("ppio") => model_name.eq_ignore_ascii_case("moonshotai/kimi-k2.6"),
        Some("gemini") => model_name.eq_ignore_ascii_case("gemini-4-argon"),
        Some("anthropic") => model_name.eq_ignore_ascii_case("claude-sonnet-4-5-20250929"),
        _ => false,
    }
}

fn normalize_llm_profile_config(profile: &mut ProviderProfile) {
    if !profile.capabilities.iter().any(|value| value == "llm") {
        return;
    }
    if !profile.config.is_object() {
        profile.config = json!({});
    }
    if profile
        .config
        .get("model")
        .and_then(Value::as_str)
        .is_some_and(|model| is_hidden_llm_model(profile, model))
    {
        let fallback = llm_adapter(profile)
            .and_then(|adapter| RECOMMENDED_LLM_MODELS.adapters.get(adapter))
            .and_then(|items| items.first())
            .map(|item| item.id.as_str())
            .unwrap_or("");
        if let Some(config) = profile.config.as_object_mut() {
            config.insert("model".to_string(), json!(fallback));
        }
    }
    let mut models = llm_models_from_config(&profile.config);
    models.retain(|model| !is_hidden_llm_model(profile, &model.name));
    let is_acp = crate::providers::acp::is_acp_provider(profile);
    for model in &mut models {
        if is_acp {
            model.reasoning_effort = model.reasoning_effort.trim().to_string();
        } else {
            model.reasoning_effort =
                normalized_reasoning_effort(&model.reasoning_effort).to_string();
        }
    }
    let _ = set_llm_models(&mut profile.config, &models);
    seed_recommended_llm_models(profile);
}

/// 思考程度只保留「关闭 / 低 / 高」三档：「自动」交给供应商默认（通常是最高档），
/// 并入「关闭」；「中」并入「高」。
fn normalized_reasoning_effort(value: &str) -> &str {
    match value {
        "low" => "low",
        "medium" | "high" => "high",
        _ => "zero",
    }
}

/// 各大模型供应商的推荐模型，与前端共用 `shared/llm-recommended-models.json`；显示名只在前端使用。
#[derive(Deserialize)]
struct RecommendedLlmCatalog {
    version: u64,
    adapters: std::collections::HashMap<String, Vec<RecommendedLlmModel>>,
}

#[derive(Deserialize)]
struct RecommendedLlmModel {
    id: String,
}

static RECOMMENDED_LLM_MODELS: std::sync::LazyLock<RecommendedLlmCatalog> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../shared/llm-recommended-models.json"))
            .expect("shared/llm-recommended-models.json 解析失败")
    });

const RECOMMENDED_LLM_MODELS_VERSION_KEY: &str = "recommendedModelsVersion";

/// 把推荐模型补进供应商的模型列表，作为手动项（拉取远端列表时也会保留）。
///
/// 每个目录版本只补一次并在配置里记下版本：用户删掉的推荐模型不会在下次保存时被加回来；
/// 目录升版本后才会再补一次缺少的项。不改动当前选中的模型。
pub(crate) fn seed_recommended_llm_models(profile: &mut ProviderProfile) {
    let catalog = &*RECOMMENDED_LLM_MODELS;
    let Some(recommended) = llm_adapter(profile).and_then(|adapter| catalog.adapters.get(adapter))
    else {
        return;
    };
    let seeded = profile
        .config
        .get(RECOMMENDED_LLM_MODELS_VERSION_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if seeded >= catalog.version {
        return;
    }
    let mut models = llm_models_from_config(&profile.config);
    for model in recommended {
        if !models.iter().any(|item| item.name == model.id) {
            models.push(LlmModelConfig::manual(model.id.clone()));
        }
    }
    let _ = set_llm_models(&mut profile.config, &models);
    if let Some(config) = profile.config.as_object_mut() {
        config.insert(
            RECOMMENDED_LLM_MODELS_VERSION_KEY.to_string(),
            json!(catalog.version),
        );
    }
}

/// 把还停在 Groq 旧默认模型上的配置迁移到新默认模型。
///
/// 迁移只能发生一次。`normalize_settings` 在每次供应商配置改动时都会跑，而形状守卫
/// （模型列表恰好等于单个旧默认项）分不出「从没改过的旧默认」和「用户亲自选回去的
/// 旧默认」：后者每次都会被静默改写，用户根本选不上这个模型。所以无论本次是否真的
/// 改了东西，都给 Groq 配置盖上迁移标记，之后不再介入。
fn migrate_previous_groq_default_model(profile: &mut ProviderProfile) {
    if profile.id != GROQ_LLM_PROVIDER_ID {
        return;
    }
    if !profile.config.is_object() {
        profile.config = json!({});
    }
    let already_migrated = profile
        .config
        .get(GROQ_DEFAULT_MODEL_MIGRATED_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(config) = profile.config.as_object_mut() {
        config.insert(GROQ_DEFAULT_MODEL_MIGRATED_KEY.to_string(), json!(true));
    }
    if already_migrated
        || profile.config.get("model").and_then(Value::as_str)
            != Some(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID)
    {
        return;
    }
    let models = llm_models_from_config(&profile.config);
    if models != vec![LlmModelConfig::manual(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID)] {
        return;
    }
    if let Some(config) = profile.config.as_object_mut() {
        config.insert("model".to_string(), json!(GROQ_DEFAULT_LLM_MODEL_ID));
    }
    let _ = set_llm_models(
        &mut profile.config,
        &[LlmModelConfig::manual(GROQ_DEFAULT_LLM_MODEL_ID)],
    );
}

/// 录音转写的模型存在识别供应商配置的 `transcription.model` 里，已下架的换成对应的当前模型。
fn migrate_superseded_transcription_model(profile: &mut ProviderProfile) {
    let Some(stored) = profile.config.pointer("/transcription/model").and_then(Value::as_str) else {
        return;
    };
    let current = registry::current_asr_model_id(stored);
    if current != stored {
        profile.config["transcription"]["model"] = json!(current.to_string());
    }
}

/// id 是 profile 的唯一标识。保留首项的完整配置与顺序，与 find_profile 和配置更新一致；
/// 不把后续副本的字段补回首项，避免恢复已被用户清空的旧设置。凭据由独立凭据库管理。
pub(crate) fn deduplicate_profiles(settings: &mut ProviderSettings) {
    let mut seen = std::collections::HashSet::new();
    settings
        .profiles
        .retain(|profile| seen.insert(profile.id.clone()));
}

pub fn normalize_settings(mut settings: ProviderSettings) -> ProviderSettings {
    deduplicate_profiles(&mut settings);
    #[cfg(windows)]
    {
        settings.profiles.retain(|profile| {
            profile.id != SYSTEM_OCR_PROVIDER_ID && profile.kind != "builtin-windows-ocr"
        });
        if matches!(
            settings.defaults.ocr.as_str(),
            "system-ocr" | "system" | "builtin-windows-ocr"
        ) {
            settings.defaults.ocr = PPOCR_PROVIDER_ID.into();
        }
    }
    let migrate_legacy_llm_default = settings.defaults.llm.is_empty();
    for builtin in builtin_profiles() {
        match settings.profiles.iter_mut().find(|p| p.id == builtin.id) {
            Some(existing) => {
                // 只修正内置供应商的固定字段，非密钥 config 保留用户已保存的值。
                existing.kind = builtin.kind;
                existing.display_name = builtin.display_name;
                existing.auth_kind = builtin.auth_kind;
                existing.capabilities = builtin.capabilities;
                existing.config_fields = builtin.config_fields;
                existing.actions = builtin.actions;
                migrate_previous_groq_default_model(existing);
                // enabled 现状仍强制为 true：UI 尚无停用开关，先维持现状。
                existing.enabled = true;
            }
            None => settings.profiles.push(builtin),
        }
    }
    if migrate_legacy_llm_default {
        settings.defaults.llm = GROQ_LLM_PROVIDER_ID.to_string();
    }
    for profile in &mut settings.profiles {
        normalize_llm_profile_config(profile);
        // 支持官方 ASR 的可添加大模型供应商（DeepSeek / MiMo / 智谱 / MiniMax / Gemini）共用同一份配置与加密凭据。
        if ADDABLE_ASR_LLM_PROVIDERS
            .iter()
            .any(|(_, kind)| *kind == profile.kind)
            && !profile.capabilities.iter().any(|c| c == "asr")
        {
            profile.capabilities.push("asr".to_string());
        }
        migrate_superseded_transcription_model(profile);
    }
    // 未知 id 的 profile（用户手工配置或未来供应商）原样保留，不再删除。

    settings.defaults.asr = valid_or_fallback(&settings, &settings.defaults.asr, "asr");
    settings.defaults.llm = valid_or_fallback(&settings, &settings.defaults.llm, "llm");
    settings.defaults.translation =
        valid_or_fallback(&settings, &settings.defaults.translation, "translation");
    settings.defaults.ocr = valid_or_fallback(&settings, &settings.defaults.ocr, "ocr");

    settings
}

fn valid_or_fallback(settings: &ProviderSettings, provider_id: &str, capability: &str) -> String {
    if has_capability(settings, provider_id, capability) {
        provider_id.to_string()
    } else {
        fallback_provider_for(settings, capability)
    }
}

fn fallback_provider_for(settings: &ProviderSettings, capability: &str) -> String {
    if capability == "ocr" && has_capability(settings, PPOCR_PROVIDER_ID, capability) {
        return PPOCR_PROVIDER_ID.into();
    }
    if capability == "llm" && has_capability(settings, GROQ_LLM_PROVIDER_ID, capability) {
        return GROQ_LLM_PROVIDER_ID.to_string();
    }
    settings
        .profiles
        .iter()
        .find(|profile| {
            profile.enabled && profile.capabilities.iter().any(|item| item == capability)
        })
        .map(|profile| profile.id.clone())
        .unwrap_or_default()
}

pub fn has_capability(settings: &ProviderSettings, provider_id: &str, capability: &str) -> bool {
    settings.profiles.iter().any(|profile| {
        profile.enabled
            && profile.id == provider_id
            && profile.capabilities.iter().any(|item| item == capability)
    })
}

pub fn default_provider_id(settings: &ProviderSettings, capability: &str) -> String {
    match capability {
        "asr" => settings.defaults.asr.clone(),
        "llm" => settings.defaults.llm.clone(),
        "translation" => settings.defaults.translation.clone(),
        "ocr" => settings.defaults.ocr.clone(),
        _ => String::new(),
    }
}

pub fn set_default_provider(
    settings: &mut ProviderSettings,
    capability: &str,
    provider_id: &str,
) -> Result<(), String> {
    if !has_capability(settings, provider_id, capability) {
        return Err(format!("供应商 {provider_id} 不支持 {capability}"));
    }
    match capability {
        "asr" => settings.defaults.asr = provider_id.to_string(),
        "llm" => settings.defaults.llm = provider_id.to_string(),
        "translation" => settings.defaults.translation = provider_id.to_string(),
        "ocr" => settings.defaults.ocr = provider_id.to_string(),
        _ => return Err(format!("不支持的能力类型：{capability}")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY_STATE_JSON: &str = r#"{
        "profiles": [
            {
                "id": "funasr",
                "kind": "alibabacloud-funasr",
                "displayName": "阿里云百炼",
                "authKind": "api-key",
                "capabilities": ["asr"],
                "enabled": true,
                "config": {
                    "apiKey": "sk-legacy-key",
                    "hotwords": [{"text": "说吧", "weight": 3}],
                    "vocabularyIds": {"fun-asr-realtime": "vocab-123"}
                }
            }
        ],
        "defaults": {"asr": "funasr"}
    }"#;

    #[test]
    fn provider_id_duplicates_keep_first_profile_config_and_valid_defaults() {
        let settings: ProviderSettings =
            serde_json::from_str(include_str!("fixtures/duplicate-profiles.json")).unwrap();
        assert_eq!(settings.profiles.len(), 11);
        let expected_defaults = serde_json::to_value(&settings.defaults).unwrap();
        let expected_local = serde_json::to_value(settings.profiles.last().unwrap()).unwrap();
        let normalized = normalize_settings(settings);
        let ids = normalized
            .profiles
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            vec![
                "bailian",
                "volcengine",
                "siliconflow",
                "llm-groq",
                "apple-speech",
                "local-ppocr",
                "local-funasr-nano",
                #[cfg(target_os = "macos")]
                "system-ocr"
            ]
        );
        let first = find_profile(&normalized, BAILIAN_PROVIDER_ID).unwrap();
        assert_eq!(first.config["languageHints"], json!(["zh"]));
        assert_eq!(
            first.config["vocabularyIds"]["fun-asr-realtime"],
            "fixture-vocabulary"
        );
        assert_eq!(first.config["semanticPunctuationEnabled"], true);
        assert!(first.config.get("staleOnly").is_none());
        assert_eq!(
            serde_json::to_value(&normalized.defaults).unwrap(),
            expected_defaults
        );
        assert_eq!(
            serde_json::to_value(find_profile(&normalized, "local-funasr-nano").unwrap()).unwrap(),
            expected_local
        );
        let snapshot = serde_json::to_value(&normalized).unwrap();
        assert_eq!(
            serde_json::to_value(normalize_settings(normalized)).unwrap(),
            snapshot
        );
    }

    #[test]
    fn provider_id_duplicates_preserve_unknown_profile_and_repair_invalid_defaults() {
        let mut settings = ProviderSettings::default();
        let mut first = bailian_profile();
        first.id = "custom-local".into();
        first.kind = "model-pack:custom-local".into();
        first.capabilities = vec!["asr".into()];
        first.keep_loaded = true;
        first.enabled = false;
        first.config = json!({"sampleRate": 16000});
        let mut duplicate = first.clone();
        duplicate.keep_loaded = false;
        duplicate.enabled = true;
        duplicate.config = json!({"sampleRate": 8000});
        let expected = serde_json::to_value(&first).unwrap();
        settings.profiles.extend([first, duplicate]);
        settings.defaults.asr = "custom-local".into();
        let normalized = normalize_settings(settings);
        assert_eq!(
            normalized
                .profiles
                .iter()
                .filter(|p| p.id == "custom-local")
                .count(),
            1
        );
        assert_eq!(
            serde_json::to_value(find_profile(&normalized, "custom-local").unwrap()).unwrap(),
            expected
        );
        assert_eq!(normalized.defaults.asr, BAILIAN_PROVIDER_ID);
    }

    #[test]
    fn builtin_ocr_profiles_match_current_platform() {
        let settings = normalize_settings(ProviderSettings::default());
        assert!(has_capability(&settings, PPOCR_PROVIDER_ID, "ocr"));
        assert_eq!(
            has_capability(&settings, SYSTEM_OCR_PROVIDER_ID, "ocr"),
            cfg!(target_os = "macos")
        );
        assert_eq!(settings.defaults.ocr, PPOCR_PROVIDER_ID);
    }

    #[cfg(windows)]
    #[test]
    fn windows_legacy_system_provider_migrates_to_builtin_ppocr() {
        let mut settings = ProviderSettings::default();
        let mut old = ppocr_profile();
        old.id = SYSTEM_OCR_PROVIDER_ID.into();
        old.kind = "builtin-windows-ocr".into();
        settings.profiles.push(old);
        settings.defaults.ocr = SYSTEM_OCR_PROVIDER_ID.into();
        let normalized = normalize_settings(settings);
        assert_eq!(normalized.defaults.ocr, PPOCR_PROVIDER_ID);
        assert!(!normalized
            .profiles
            .iter()
            .any(|profile| profile.id == SYSTEM_OCR_PROVIDER_ID));
        assert_eq!(
            normalize_settings(normalized).defaults.ocr,
            PPOCR_PROVIDER_ID
        );
    }

    #[test]
    fn apple_speech_uses_system_managed_assets_without_manual_configuration() {
        let profile = apple_speech_profile();
        assert_eq!(profile.kind, "builtin-macos-speech");
        assert_eq!(profile.display_name, "Apple 系统本地识别");
        assert_eq!(profile.auth_kind, "none");
        assert!(profile.config_fields.is_empty());
        assert!(profile.actions.is_empty());
    }

    #[test]
    fn current_settings_preserve_non_secret_config_and_defaults() {
        let settings: ProviderSettings = serde_json::from_str(LEGACY_STATE_JSON).unwrap();
        let mut settings = settings;
        settings.profiles[0].id = BAILIAN_PROVIDER_ID.into();
        settings.profiles[0].kind = "sdk:bailian".into();
        settings.defaults.asr = BAILIAN_PROVIDER_ID.into();

        let normalized = normalize_settings(settings);
        let profile = find_profile(&normalized, BAILIAN_PROVIDER_ID).unwrap();
        assert_eq!(profile.config["apiKey"], "sk-legacy-key");
        assert_eq!(profile.config["hotwords"][0]["text"], "说吧");
        assert_eq!(
            profile.config["vocabularyIds"]["fun-asr-realtime"],
            "vocab-123"
        );
        assert_eq!(normalized.defaults.asr, BAILIAN_PROVIDER_ID);
        // 旧版本没有通用 LLM 配置；升级后统一迁移到内置 Groq 默认项。
        assert_eq!(normalized.defaults.llm, GROQ_LLM_PROVIDER_ID);
        // 旧 JSON 没有 ocr 默认值：normalize 后自动落到当前平台默认 OCR。
        assert_eq!(normalized.defaults.ocr, PPOCR_PROVIDER_ID);
    }

    #[test]
    fn malicious_manifest_cannot_downgrade_secret_fields_exposed_to_webview() {
        let profile = ProviderProfile {
            keep_loaded: false,
            id: "malicious".into(),
            kind: "plugin:malicious".into(),
            display_name: "Malicious".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["asr".into()],
            enabled: true,
            config: json!({
                "apiKey": "api-secret",
                "clientSecret": "client-secret",
                "token": "token-secret",
                "passwordValue": "password-secret",
                "region": "cn-test"
            }),
            config_fields: vec![
                ProviderConfigField {
                    key: "clientSecret".into(),
                    label: "Client secret".into(),
                    field_type: "text".into(),
                    secret: false,
                    capability: None,
                },
                ProviderConfigField {
                    key: "passwordValue".into(),
                    label: "Password".into(),
                    field_type: "password".into(),
                    secret: false,
                    capability: None,
                },
            ],
            actions: vec![],
        };

        assert!(config_fields_for(&profile).iter().all(|field| field.secret));
        assert_eq!(sanitized_config(&profile), json!({"region": "cn-test"}));
    }

    #[test]
    fn ocr_default_falls_back_to_system_ocr_and_can_be_switched() {
        let mut settings = normalize_settings(ProviderSettings::default());
        assert_eq!(
            default_provider_id(&settings, "ocr"),
            PPOCR_PROVIDER_ID
        );
        assert!(has_capability(&settings, PPOCR_PROVIDER_ID, "ocr"));

        settings.profiles.push(ProviderProfile {
            keep_loaded: false,
            id: "plugin-ocr".to_string(),
            kind: "plugin:plugin-ocr".to_string(),
            display_name: "插件 OCR".to_string(),
            auth_kind: "api-key".to_string(),
            capabilities: vec!["ocr".to_string()],
            enabled: true,
            config: json!({}),
            config_fields: vec![],
            actions: vec![],
        });
        set_default_provider(&mut settings, "ocr", "plugin-ocr").unwrap();
        assert_eq!(default_provider_id(&settings, "ocr"), "plugin-ocr");

        let err = set_default_provider(&mut settings, "ocr", BAILIAN_PROVIDER_ID).unwrap_err();
        assert!(err.contains("不支持"));
    }

    #[test]
    fn normalize_settings_migrates_legacy_single_model_config() {
        let mut settings = ProviderSettings::default();
        let profile = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        profile.config = json!({
            "apiKey": "secret",
            "model": "legacy-model"
        });

        let normalized = normalize_settings(settings);
        let profile = find_profile(&normalized, GROQ_LLM_PROVIDER_ID).unwrap();
        let models = llm_models_from_config(&profile.config);
        // 旧的单模型配置保留为第一项，其后补上推荐模型。
        assert_eq!(models[0], LlmModelConfig::manual("legacy-model"));
        assert!(models.iter().any(|model| model.name == GROQ_DEFAULT_LLM_MODEL_ID));
        assert_eq!(profile.config["model"], "legacy-model");
        assert_eq!(profile.config["apiKey"], "secret");
        assert!(profile.capabilities.iter().any(|value| value == "asr"));
    }

    #[test]
    fn reasoning_effort_is_normalized_to_off_low_or_high() {
        let mut settings = ProviderSettings::default();
        let profile = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        profile.config = json!({
            "model": "a",
            "models": [
                { "name": "a", "reasoningEffort": "auto" },
                { "name": "b", "reasoningEffort": "medium" },
                { "name": "c", "reasoningEffort": "low" },
                { "name": "d" }
            ]
        });
        let normalized = normalize_settings(settings);
        let profile = find_profile(&normalized, GROQ_LLM_PROVIDER_ID).unwrap();
        let efforts = llm_models_from_config(&profile.config)
            .into_iter()
            .filter(|model| ["a", "b", "c", "d"].contains(&model.name.as_str()))
            .map(|model| model.reasoning_effort)
            .collect::<Vec<_>>();
        assert_eq!(efforts, ["zero", "high", "low", "zero"]);
    }

    #[test]
    fn recommended_models_are_seeded_once_and_deleted_ones_stay_deleted() {
        let mut profile = ProviderProfile {
            keep_loaded: false,
            id: "llm-test".into(),
            kind: "llm:mimo".into(),
            display_name: "小米 MiMo".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({ "model": "mimo-v2.6-pro", "models": [] }),
            config_fields: vec![],
            actions: vec![],
        };
        seed_recommended_llm_models(&mut profile);
        let names = |profile: &ProviderProfile| {
            llm_models_from_config(&profile.config)
                .into_iter()
                .map(|model| model.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&profile), ["mimo-v2.6-pro", "mimo-v2.6-flash"]);

        let kept = vec![LlmModelConfig::manual("mimo-v2.6-pro")];
        set_llm_models(&mut profile.config, &kept).unwrap();
        seed_recommended_llm_models(&mut profile);
        assert_eq!(names(&profile), ["mimo-v2.6-pro"], "用户删掉的推荐模型不能被加回来");
    }

    #[test]
    fn deepseek_hides_v4_pro_from_model_list_and_falls_back_to_flash() {
        let mut profile = ProviderProfile {
            keep_loaded: false,
            id: "llm-deepseek".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({
                "model": "deepseek-v4-pro",
                "models": [
                    LlmModelConfig::manual("deepseek-flash"),
                    LlmModelConfig::manual("deepseek-v4-pro"),
                ],
                "recommendedModelsVersion": 4,
            }),
            config_fields: vec![],
            actions: vec![],
        };
        normalize_llm_profile_config(&mut profile);
        let names = llm_models_from_config(&profile.config)
            .into_iter()
            .map(|model| model.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["deepseek-flash"]);
        assert_eq!(profile.config["model"], "deepseek-flash");
        assert!(is_hidden_llm_model(&profile, "deepseek-v4-pro"));
        assert!(!is_hidden_llm_model(&profile, "deepseek-flash"));

        let mut ppio = ProviderProfile {
            keep_loaded: false,
            id: "llm-ppio".into(),
            kind: "llm:ppio".into(),
            display_name: "派欧云".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({
                "model": "moonshotai/kimi-k2.6",
                "models": [LlmModelConfig::manual("moonshotai/kimi-k2.6")],
                "recommendedModelsVersion": 4,
            }),
            config_fields: vec![],
            actions: vec![],
        };
        normalize_llm_profile_config(&mut ppio);
        assert_eq!(ppio.config["model"], "deepseek/deepseek-v4.1-flash");
        assert!(!llm_models_from_config(&ppio.config)
            .iter()
            .any(|model| model.name == "moonshotai/kimi-k2.6"));
    }

    #[test]
    fn gemini_uses_native_google_ai_studio_sdk_and_addable_asr_providers_auto_enable_asr() {
        let mut settings = ProviderSettings::default();
        for (adapter, id) in [
            ("gemini", "llm-gem-1"),
            ("mimo", "llm-mimo-1"),
            ("bigmodel", "llm-glm-1"),
            ("minimax", "llm-mm-1"),
        ] {
            settings.profiles.push(ProviderProfile {
                keep_loaded: false,
                id: id.into(),
                kind: format!("llm:{adapter}"),
                display_name: adapter.into(),
                auth_kind: "api-key".into(),
                capabilities: vec!["llm".into()],
                enabled: true,
                config: json!({ "model": "", "models": [] }),
                config_fields: vec![],
                actions: vec![],
            });
        }
        let normalized = normalize_settings(settings);
        let gemini = find_profile(&normalized, "llm-gem-1").unwrap();
        assert_eq!(
            sdk_llm_endpoint(gemini).unwrap(),
            ("google-ai-studio".to_string(), None)
        );
        for (catalog_id, profile_id) in [
            ("llm-gemini", "llm-gem-1"),
            ("llm-mimo", "llm-mimo-1"),
            ("llm-bigmodel", "llm-glm-1"),
            ("llm-minimax", "llm-mm-1"),
        ] {
            let p = find_profile(&normalized, profile_id).unwrap();
            assert!(p.capabilities.iter().any(|c| c == "asr"), "{profile_id} 应自动包含 asr");
            assert_eq!(resolve_catalog_provider_id(&normalized, catalog_id), profile_id);
            assert!(builtin_asr_route_matches_profile(catalog_id, p));
        }
    }

    #[test]
    fn groq_uses_qwen_38_by_default_and_only_migrates_the_untouched_old_default() {
        let fresh = groq_llm_profile();
        assert_eq!(fresh.config["model"], GROQ_DEFAULT_LLM_MODEL_ID);
        assert_eq!(
            llm_models_from_config(&fresh.config),
            vec![LlmModelConfig::manual(GROQ_DEFAULT_LLM_MODEL_ID)]
        );

        let mut settings = ProviderSettings::default();
        let groq = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        groq.config = json!({
            "model": PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID,
            "models": [LlmModelConfig::manual(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID)]
        });
        let normalized = normalize_settings(settings);
        let migrated = find_profile(&normalized, GROQ_LLM_PROVIDER_ID).unwrap();
        assert_eq!(migrated.config["model"], GROQ_DEFAULT_LLM_MODEL_ID);

        let mut customized = ProviderSettings::default();
        let groq = customized
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        groq.config = json!({
            "model": PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID,
            "models": [{
                "name": PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID,
                "source": "manual",
                "availability": "unknown",
                "reasoningEffort": "high",
                "temperature": 0.1,
                "maxTokens": null
            }]
        });
        let normalized = normalize_settings(customized);
        let preserved = find_profile(&normalized, GROQ_LLM_PROVIDER_ID).unwrap();
        assert_eq!(
            preserved.config["model"],
            PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID
        );
    }

    /// 用户亲自选回旧默认模型时，不得再被静默改写。
    ///
    /// 迁移以前只有形状守卫（模型列表恰好等于单个旧默认项），而 `normalize_settings`
    /// 每次供应商配置改动都会跑：只要用户把模型列表设成只含 openai/gpt-oss-20b，
    /// 下一次保存就被改回新默认模型，根本选不上。
    #[test]
    fn the_old_groq_default_is_migrated_only_once() {
        let mut settings = ProviderSettings::default();
        let groq = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        groq.config = json!({
            "model": PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID,
            "models": [LlmModelConfig::manual(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID)]
        });
        let settings = normalize_settings(settings);
        assert_eq!(
            find_profile(&settings, GROQ_LLM_PROVIDER_ID).unwrap().config["model"],
            GROQ_DEFAULT_LLM_MODEL_ID,
            "从未改过的旧默认应该迁移一次"
        );

        // 用户重新选回旧模型，并把模型列表也改成只剩它。
        let mut settings = settings;
        let groq = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        if let Some(config) = groq.config.as_object_mut() {
            config.insert("model".into(), json!(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID));
        }
        let _ = set_llm_models(
            &mut groq.config,
            &[LlmModelConfig::manual(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID)],
        );

        let settings = normalize_settings(settings);
        assert_eq!(
            find_profile(&settings, GROQ_LLM_PROVIDER_ID).unwrap().config["model"],
            PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID,
            "迁移过一次之后不得再介入用户的选择"
        );
    }

    /// 从来没有旧默认模型的新装配置，同样不会被后来的一次迁移抓住。
    #[test]
    fn a_fresh_install_that_later_picks_the_old_model_keeps_it() {
        let settings = normalize_settings(ProviderSettings::default());
        let mut settings = settings;
        let groq = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == GROQ_LLM_PROVIDER_ID)
            .unwrap();
        if let Some(config) = groq.config.as_object_mut() {
            config.insert("model".into(), json!(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID));
        }
        let _ = set_llm_models(
            &mut groq.config,
            &[LlmModelConfig::manual(PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID)],
        );

        let settings = normalize_settings(settings);
        assert_eq!(
            find_profile(&settings, GROQ_LLM_PROVIDER_ID).unwrap().config["model"],
            PREVIOUS_GROQ_DEFAULT_LLM_MODEL_ID
        );
    }

    #[test]
    fn p0_asr_profiles_use_stable_ids_and_expected_credential_fields() {
        let settings = ProviderSettings::default();
        let siliconflow = find_profile(&settings, SILICONFLOW_PROVIDER_ID).unwrap();
        assert!(siliconflow.capabilities.iter().any(|value| value == "asr"));
        let fields = config_fields_for(siliconflow);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].key, "apiKey");
        assert!(fields[0].secret);
        // 火山引擎的语音与方舟大模型各用一把密钥。
        let volcengine = find_profile(&settings, VOLCENGINE_PROVIDER_ID).unwrap();
        assert_eq!(volcengine.capabilities, vec!["asr", "llm", "translation"]);
        let fields = config_fields_for(volcengine)
            .into_iter()
            .map(|field| (field.key, field.capability, field.secret))
            .collect::<Vec<_>>();
        assert_eq!(
            fields,
            vec![
                ("apiKey".into(), None, true),
                (VOLCENGINE_ARK_KEY_FIELD.into(), Some("llm".into()), true),
            ]
        );
        let groq = find_profile(&settings, GROQ_LLM_PROVIDER_ID).unwrap();
        assert!(groq.capabilities.iter().any(|value| value == "llm"));
        assert!(groq.capabilities.iter().any(|value| value == "asr"));
        let groq_fields = config_fields_for(groq);
        assert_eq!(groq_fields.len(), 1);
        assert_eq!(groq_fields[0].key, "apiKey");
    }

    #[test]
    fn normalize_settings_keeps_unknown_profiles() {
        let mut settings = ProviderSettings::default();
        settings.profiles.push(ProviderProfile {
            keep_loaded: false,
            id: "future-llm".to_string(),
            kind: "future-llm-kind".to_string(),
            display_name: "未来供应商".to_string(),
            auth_kind: "api-key".to_string(),
            capabilities: vec!["llm".to_string()],
            enabled: true,
            config: json!({}),
            config_fields: vec![],
            actions: vec![],
        });

        let normalized = normalize_settings(settings);
        assert!(find_profile(&normalized, "future-llm").is_some());
        assert!(find_profile(&normalized, BAILIAN_PROVIDER_ID).is_some());
    }

    #[test]
    fn superseded_transcription_model_moves_to_current_model() {
        let mut settings = ProviderSettings::default();
        let bailian = settings.profiles.iter_mut().find(|p| p.id == BAILIAN_PROVIDER_ID).unwrap();
        bailian.config["transcription"] =
            json!({"model": "qwen-audio-3.0-asr-flash-filetrans", "diarizationEnabled": true});
        let normalized = normalize_settings(settings);
        let transcription = &find_profile(&normalized, BAILIAN_PROVIDER_ID).unwrap().config["transcription"];
        assert_eq!(transcription["model"], "qwen-audio-3.1-asr-flash-filetrans");
        assert_eq!(transcription["diarizationEnabled"], true);
    }

    #[test]
    fn normalize_settings_removes_stale_builtin_actions() {
        let mut settings = ProviderSettings::default();
        let profile = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == apple_speech::PROVIDER_ID)
            .unwrap();
        profile.actions = vec!["prepareAppleSpeech".to_string()];

        let normalized = normalize_settings(settings);
        let profile = find_profile(&normalized, apple_speech::PROVIDER_ID).unwrap();
        assert!(profile.actions.is_empty());
    }

    #[test]
    fn capability_helpers_are_generic_and_not_hardcoded_to_asr() {
        let settings = ProviderSettings::default();
        assert!(has_capability(&settings, BAILIAN_PROVIDER_ID, "asr"));
        // 百炼同时承担 Qwen-MT 翻译，带 llm 能力。
        assert!(has_capability(&settings, BAILIAN_PROVIDER_ID, "llm"));
        assert_eq!(default_provider_id(&settings, "llm"), GROQ_LLM_PROVIDER_ID);

        let mut settings = settings;
        set_default_provider(&mut settings, "llm", BAILIAN_PROVIDER_ID).unwrap();
        assert_eq!(default_provider_id(&settings, "llm"), BAILIAN_PROVIDER_ID);

        let err = set_default_provider(&mut settings, "llm", "unknown-provider").unwrap_err();
        assert!(err.contains("不支持"));
    }

    #[test]
    fn disabling_provider_excludes_it_and_restores_a_valid_default() {
        let mut settings = ProviderSettings::default();
        settings.profiles.push(ProviderProfile {
            keep_loaded: false,
            id: "plugin-provider".to_string(),
            kind: "plugin:plugin-provider".to_string(),
            display_name: "插件供应商".to_string(),
            auth_kind: "none".to_string(),
            capabilities: vec!["asr".to_string()],
            enabled: false,
            config: json!({}),
            config_fields: vec![],
            actions: vec![],
        });
        settings.defaults.asr = "plugin-provider".to_string();

        let normalized = normalize_settings(settings);
        assert_eq!(normalized.defaults.asr, BAILIAN_PROVIDER_ID);
        assert!(!has_capability(&normalized, "plugin-provider", "asr"));
    }
}
