use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use crate::cancellation::CancellationFlag;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::{HostRuntimeRecorder, SdkHostBindings};
use crate::providers::credential_store::{CredentialKey, CredentialStoreHandle};
use crate::providers::plugin::PluginRuntimeSpec;
use crate::providers::plugin_runtime::JsProviderRuntime;
use crate::providers::ProviderProfile;

pub(crate) const BUILTIN_SOURCE: &str = include_str!("../../../../sdk-runtime/builtin-online-entry.js");
pub(crate) const BUILTIN_ENTRYPOINT: &str = "builtin://connector/index.js";
const SDK_ERROR_MARKER: &str = "[sdk_error]";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(45);
const FILE_ASR_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const HOST_TIMEOUT_MARGIN: Duration = Duration::from_secs(5);

/// 一个内置 SDK 运行时能用的密钥与能访问的主机。密钥按供应商配置 ID（`profile_id`）存放。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinSdkScope {
    profile_id: String,
    provider_id: String,
    credential_field: String,
    credential_scope: &'static str,
    allowed_hosts: Vec<String>,
    /// 预连接的地址（协议、主机、端口）；通配主机事先不知道具体域名，不在其中。
    prewarm_origins: Vec<String>,
    /// 用户自己填的本机回环 http 地址（如本地模型服务）。
    local_network: bool,
    /// 用户自己填的私有局域网 IP 自定义地址（HTTP/HTTPS 均直连无代理，HTTP 放行同主机明文）。
    allow_private_lan: bool,
}

impl BuiltinSdkScope {
    fn new(
        profile_id: &str,
        provider_id: &str,
        credential_field: &str,
        credential_scope: &'static str,
        allowed_hosts: &[&str],
    ) -> Self {
        Self {
            profile_id: profile_id.into(),
            provider_id: provider_id.into(),
            credential_field: credential_field.into(),
            credential_scope,
            allowed_hosts: allowed_hosts.iter().map(|host| (*host).into()).collect(),
            prewarm_origins: allowed_hosts
                .iter()
                .filter(|host| !host.contains('*'))
                .map(|host| format!("https://{host}/"))
                .collect(),
            local_network: false,
            allow_private_lan: false,
        }
    }

    fn apply_custom_base_url(&mut self, base_url: &str) -> Result<(), String> {
        let url = crate::providers::plugin_runtime::validate_custom_http_endpoint(base_url)?;
        let host = url.host_str().unwrap_or_default();
        self.allowed_hosts = vec![host.to_string()];
        self.prewarm_origins = vec![format!("{}/", url.origin().ascii_serialization())];
        self.local_network =
            url.scheme() == "http" && crate::providers::plugin_runtime::is_loopback_host(host);
        self.allow_private_lan = crate::providers::plugin_runtime::is_private_lan_ip_host(host);
        Ok(())
    }

    pub fn bailian_translation() -> Self {
        Self::new("bailian", "bailian", "apiKey", "translation", &["*.aliyuncs.com"])
    }

    fn volcengine_speech(credential_scope: &'static str) -> Self {
        Self::new(
            crate::providers::VOLCENGINE_PROVIDER_ID,
            // SDK 用豆包语音 ID 请求凭据，设置中的语音密钥归属火山引擎配置。
            "volcengine-speech",
            "apiKey",
            credential_scope,
            &["openspeech.bytedance.com"],
        )
    }

    pub fn speech_recognition(profile: &ProviderProfile) -> Result<Self, String> {
        match profile.kind.as_str() {
            "sdk:bailian" => Ok(Self::new("bailian", "bailian", "apiKey", "speech-recognition", &["*.aliyuncs.com"])),
            "sdk:volcengine" => Ok(Self::volcengine_speech("speech-recognition")),
            "sdk:siliconflow" => Ok(Self::new(
                "siliconflow",
                "siliconflow",
                "apiKey",
                "speech-recognition",
                &["api.siliconflow.cn"],
            )),
            "llm:groq" => Ok(Self::new(
                crate::providers::GROQ_LLM_PROVIDER_ID,
                "groq",
                "apiKey",
                "speech-recognition",
                &["api.groq.com"],
            )),
            "llm:deepseek" => Ok(Self::new(
                &profile.id,
                "deepseek",
                "apiKey",
                "speech-recognition",
                &["api.deepseek.com"],
            )),
            "llm:mimo" => Ok(Self::new(
                &profile.id,
                "mimo",
                "apiKey",
                "speech-recognition",
                &["api.xiaomimimo.com"],
            )),
            "llm:bigmodel" => Ok(Self::new(
                &profile.id,
                "bigmodel",
                "apiKey",
                "speech-recognition",
                &["open.bigmodel.cn"],
            )),
            "llm:minimax" => Ok(Self::new(
                &profile.id,
                "minimax",
                "apiKey",
                "speech-recognition",
                &["api.minimax.cn"],
            )),
            "llm:gemini" => Ok(Self::new(
                &profile.id,
                "google-ai-studio",
                "apiKey",
                "speech-recognition",
                &["generativelanguage.googleapis.com"],
            )),
            _ => Err(format!(
                "供应商 {} 没有内置 SDK 语音识别运行时",
                profile.display_name
            )),
        }
    }

    /// 轻量语音合成（TTS）运行时作用域。火山引擎复用豆包语音密钥，百炼与 DeepSeek 复用单密钥。
    pub fn speech_synthesis(
        profile: &ProviderProfile,
        custom_base_url: Option<&str>,
    ) -> Result<Self, String> {
        match profile.kind.as_str() {
            "llm:deepseek" => {
                let mut scope = Self::new(
                    &profile.id,
                    "deepseek",
                    "apiKey",
                    "speech-synthesis",
                    &["api.deepseek.com"],
                );
                if let Some(base_url) = custom_base_url {
                    scope.apply_custom_base_url(base_url)?;
                }
                Ok(scope)
            }
            "sdk:bailian" => Ok(Self::new(
                "bailian",
                "bailian",
                "apiKey",
                "speech-synthesis",
                &["*.aliyuncs.com"],
            )),
            "sdk:volcengine" => Ok(Self::new(
                crate::providers::VOLCENGINE_PROVIDER_ID,
                "volcengine-speech",
                "apiKey",
                "speech-synthesis",
                &["openspeech.bytedance.com", "voice.cn-beijing.volces.com"],
            )),
            _ => Err(format!(
                "供应商 {} 没有内置 SDK 语音合成运行时",
                profile.display_name
            )),
        }
    }

    /// 大模型请求：`provider_id` 是 SDK 供应商 ID。SDK 登记过的供应商只能访问 SDK 为它解析出的主机；
    /// 给了地址的（自定义地址等）只能访问这个地址的主机，明文 http 放行本机与私有局域网 IP。
    pub fn llm(
        profile: &ProviderProfile,
        provider_id: &str,
        base_url: Option<&str>,
    ) -> Result<Self, String> {
        let mut scope = Self::new(&profile.id, provider_id, "", "llm", &[]);
        scope.credential_field = crate::providers::llm_api_key_field(profile);
        match (base_url, super::SDK_LLM_HOSTS.get(provider_id)) {
            (Some(base_url), _) => {
                scope.apply_custom_base_url(base_url)?;
            }
            (None, Some(hosts)) => {
                scope.prewarm_origins = hosts.iter().map(|host| format!("https://{host}/")).collect();
                scope.allowed_hosts = hosts.clone();
            }
            (None, None) => return Err(format!("{} 需要填写接口地址", profile.display_name)),
        }
        Ok(scope)
    }

    fn provider_id(&self) -> &str {
        &self.provider_id
    }

    /// 预连接这个运行时会访问的地址，正式请求复用连接。
    pub async fn prewarm(&self) -> Result<(), String> {
        for origin in &self.prewarm_origins {
            crate::providers::plugin_runtime::prewarm_connection(origin).await?;
        }
        Ok(())
    }

    fn allowed_hosts(&self) -> Vec<String> {
        self.allowed_hosts.clone()
    }
}

#[derive(Clone)]
struct StructuredRecorder;

impl HostRuntimeRecorder for StructuredRecorder {
    fn record(&self, event: Value) {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("sdk.runtime");
        crate::development_debug_log("sdk-runtime", format_args!("event={kind} metadata={event}"));
    }
}

pub struct BuiltinSdkRuntime {
    runtime: JsProviderRuntime,
    timeout: Duration,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct SdkFileAsrOptions {
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    vocabulary: std::collections::BTreeMap<String, i32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hotwords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    vocabulary_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diarization_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    special_word_filter: Option<String>,
}

impl SdkFileAsrOptions {
    fn is_empty(&self) -> bool {
        self.vocabulary.is_empty()
            && self.hotwords.is_empty()
            && self.prompt.is_none()
            && self.context.is_none()
            && self.vocabulary_id.is_none()
            && self.diarization_enabled.is_none()
            && self.speaker_count.is_none()
            && self.channel_id.is_none()
            && self.special_word_filter.is_none()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SdkFileAsrInput {
    audio: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hints: Vec<String>,
    timestamps: bool,
    #[serde(skip_serializing_if = "SdkFileAsrOptions::is_empty")]
    options: SdkFileAsrOptions,
}

fn non_empty_string(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// 新模型的即时热词直接使用全局词表；旧模型继续使用已同步的 vocabularyId。
pub(crate) fn sdk_inline_vocabulary(
    model: &str,
    customization: &crate::providers::RequestCustomization,
) -> std::collections::BTreeMap<String, i32> {
    if !matches!(model,
        "qwen-audio-3.1-asr-flash"
        | "qwen-audio-3.1-asr-flash-filetrans"
        | "qwen-audio-3.1-asr-flash-streaming"
        | "qwen-audio-3.1-asr-flash-message"
    ) {
        return Default::default();
    }
    customization.hotwords.iter()
        .filter_map(|word| non_empty_string(&word.text).map(|text| (text, word.weight.clamp(1, 5))))
        .collect()
}

fn sdk_file_asr_input(
    params: &crate::providers::alibabacloud::TranscriptionParams,
    customization: &crate::providers::RequestCustomization,
    vocabulary_id: Option<String>,
) -> Value {
    let hints = params
        .language_hints
        .iter()
        .filter_map(|value| non_empty_string(value))
        .collect::<Vec<_>>();
    let language = (hints.len() == 1).then(|| hints[0].clone());
    let model = params.model_id();
    let bigmodel = model == "glm-asr-2512";
    let google_file = matches!(model.as_str(), "gemini-3.5-transcribe" | "gemini-transcribe-1");
    let google_transcribe_1 = model == "gemini-transcribe-1";
    let timestamps = crate::providers::registry::model_info(&model)
        .is_none_or(|info| info.supports_alignment_timestamps);
    let options = if google_file {
        SdkFileAsrOptions::default()
    } else if bigmodel {
        // 智谱 GLM-ASR-2512 热词最多 100 项，放 options.hotwords；上下文放 options.prompt。
        let mut seen = HashSet::new();
        let hotwords = customization
            .hotwords
            .iter()
            .filter_map(|word| non_empty_string(&word.text))
            .filter(|word| seen.insert(word.clone()))
            .take(100)
            .collect::<Vec<_>>();
        SdkFileAsrOptions {
            hotwords,
            prompt: non_empty_string(&customization.context),
            ..Default::default()
        }
    } else {
        SdkFileAsrOptions {
            vocabulary: sdk_inline_vocabulary(&model, customization),
            context: non_empty_string(&customization.context),
            vocabulary_id,
            diarization_enabled: params.diarization_enabled,
            speaker_count: params.speaker_count,
            channel_id: params
                .channel_id
                .as_ref()
                .filter(|value| !value.is_null())
                .cloned(),
            special_word_filter: non_empty_string(&params.special_word_filter),
            ..Default::default()
        }
    };
    serde_json::to_value(SdkFileAsrInput {
        audio: json!({ "kind": "media-ref", "ref": "input-audio" }),
        language,
        // 火山不收 hints；智谱和 Gemini 把 hints 当作热词/词表，不能混入语种提示。
        // gemini-transcribe-1 支持词表与时间戳同时开启，将全局热词作为 hints 透传。
        hints: if google_transcribe_1 {
            let mut seen = HashSet::new();
            customization
                .hotwords
                .iter()
                .filter_map(|word| non_empty_string(&word.text))
                .filter(|word| seen.insert(word.clone()))
                .take(1000)
                .collect()
        } else if bigmodel || google_file {
            Vec::new()
        } else {
            hints
        },
        timestamps,
        options,
    })
    .expect("SDK 文件识别输入只包含可序列化基础类型")
}

impl BuiltinSdkRuntime {
    pub fn create(
        profile: &ProviderProfile,
        credentials: CredentialStoreHandle,
        scope: BuiltinSdkScope,
        request_id: impl Into<String>,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        Self::create_with_event_sender(
            profile,
            credentials,
            scope,
            request_id,
            cancelled,
            inputs,
            None,
        )
    }

    pub fn create_with_event_sender(
        profile: &ProviderProfile,
        credentials: CredentialStoreHandle,
        scope: BuiltinSdkScope,
        request_id: impl Into<String>,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        event_tx: Option<mpsc::Sender<Value>>,
    ) -> Result<Self, String> {
        Self::create_with_recorder(
            profile,
            credentials,
            scope,
            request_id,
            cancelled,
            inputs,
            event_tx,
            Arc::new(StructuredRecorder),
        )
    }

    fn create_with_recorder(
        profile: &ProviderProfile,
        credentials: CredentialStoreHandle,
        scope: BuiltinSdkScope,
        request_id: impl Into<String>,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        event_tx: Option<mpsc::Sender<Value>>,
        recorder: Arc<dyn HostRuntimeRecorder>,
    ) -> Result<Self, String> {
        if profile.id != scope.profile_id {
            return Err(format!(
                "内置 SDK scope {} 不能绑定供应商配置 {}",
                scope.provider_id, profile.id
            ));
        }
        let request_id = request_id.into();
        let credential_key = CredentialKey::provider(&scope.profile_id, &scope.credential_field)?;
        let bindings = SdkHostBindings {
            owner_id: format!("builtin:{}", scope.provider_id()),
            provider_id: scope.provider_id().into(),
            request_id,
            credential_scopes: HashSet::from([scope.credential_scope.into()]),
            credential_key,
            credentials,
            recorder,
        };
        let runtime = JsProviderRuntime::create_with_sdk_bindings_and_event_sender(
            runtime_spec(&scope)?,
            profile,
            DEFAULT_TIMEOUT,
            cancelled,
            inputs,
            event_tx,
            bindings,
        )?;
        Ok(Self {
            runtime,
            timeout: DEFAULT_TIMEOUT,
        })
    }

    #[cfg(test)]
    pub(super) fn create_for_live_test(
        profile: &ProviderProfile,
        credentials: CredentialStoreHandle,
        scope: BuiltinSdkScope,
        request_id: impl Into<String>,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        recorder: Arc<dyn HostRuntimeRecorder>,
    ) -> Result<Self, String> {
        Self::create_with_recorder(
            profile,
            credentials,
            scope,
            request_id,
            cancelled,
            inputs,
            None,
            recorder,
        )
    }

    pub fn execute_capability(
        &self,
        source: &str,
        module_id: &str,
        input: Value,
        request_id: &str,
    ) -> Result<Value, String> {
        self.execute_capability_with_timeout(source, module_id, input, request_id, self.timeout)
    }

    pub fn execute_capability_with_options(
        &self,
        source: &str,
        module_id: &str,
        input: Value,
        capability_options: Option<Value>,
        request_id: &str,
        timeout: Duration,
        emit_events: bool,
    ) -> Result<Value, String> {
        let mut payload = json!({
            "operation": "capability.execute",
            "source": source,
            "moduleId": module_id,
            "input": input,
            "requestId": request_id,
            "timeoutMs": timeout.as_millis(),
            "emitEvents": emit_events,
        });
        if let Some(opts) = capability_options {
            payload["capabilityOptions"] = opts;
        }
        self.runtime
            .call("invoke", &payload, timeout)
            .map_err(format_sdk_error)
    }

    fn execute_capability_with_timeout(
        &self,
        source: &str,
        module_id: &str,
        input: Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.execute_capability_with_options(source, module_id, input, None, request_id, timeout, true)
    }

    /// 执行一次大模型对话；`request` 是 SDK 的 `LlmChatRequestDto`。`emit_events` 时逐段推送正文与思考。
    /// 超时由 SDK 计时并报错，宿主多等一会儿只兜住 SDK 本身卡住的情况。
    pub fn run_llm(
        &self,
        request: Value,
        request_id: &str,
        emit_events: bool,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.runtime.call(
            "invoke",
            &json!({
                "operation": "llm.run",
                "input": request,
                "requestId": request_id,
                "timeoutMs": timeout.as_millis(),
                "emitEvents": emit_events,
                // SDK 目录里没有的模型（手动添加、自定义地址）能力未知；用户给它选了思考程度，
                // 按支持思考声明，SDK 才会按供应商写法发出开启或关闭。
                "fallbackCapabilities": { "reasoning": true },
            }),
            timeout + HOST_TIMEOUT_MARGIN,
        )
    }

    /// 列出供应商可用模型；`base_url` 为空时按 SDK 预设地址。
    pub fn discover_llm(
        &self,
        provider_id: &str,
        base_url: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let mut request = json!({
            "operation": "llm.discover",
            "providerId": provider_id,
            "timeoutMs": timeout.as_millis(),
        });
        if let Some(base_url) = base_url {
            request["baseUrl"] = json!(base_url);
        }
        self.runtime.call("invoke", &request, timeout + HOST_TIMEOUT_MARGIN)
    }

    pub fn realtime_start(
        &self,
        source: &str,
        module_id: &str,
        input: Value,
        request_id: &str,
    ) -> Result<(), String> {
        self.runtime
            .call(
                "realtimeStart",
                &json!({
                    "source": source,
                    "moduleId": module_id,
                    "input": input,
                    "requestId": request_id,
                    "timeoutMs": self.timeout.as_millis(),
                }),
                self.timeout,
            )
            .map(|_| ())
            .map_err(format_sdk_error)
    }

    pub fn realtime_audio(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.runtime.call_audio(bytes).map_err(format_sdk_error)
    }

    pub fn dispatch_host_events(&self) -> Result<(), String> {
        self.runtime.dispatch_host_events()
    }

    pub fn refresh_deadline(&self, timeout: Duration) -> Result<(), String> {
        self.runtime.refresh_deadline(timeout)
    }

    pub(crate) fn host_events_ready(&self) -> &tokio::sync::Notify {
        self.runtime.host_events_ready()
    }

    pub fn take_events(&self) -> Vec<Value> {
        self.runtime.take_events()
    }

    pub fn realtime_finish(&self) -> Result<Value, String> {
        self.runtime
            .call("realtimeFinish", &Value::Null, self.timeout)
            .map_err(format_sdk_error)
    }

    pub fn realtime_stop(&self) -> Result<(), String> {
        self.runtime
            .call("realtimeStop", &Value::Null, Duration::from_secs(5))
            .map(|_| ())
    }

    #[cfg(test)]
    pub(super) fn resource_counts(&self) -> (usize, usize, usize) {
        self.runtime.sdk_resource_counts()
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SdkStructuredError {
    code: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    provider_code: Option<String>,
    #[serde(default)]
    model_id: Option<String>,
}

fn normalize_error_code_key(code: &str) -> String {
    code.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn format_provider_task_failed(
    model_id: Option<&str>,
    provider_code: Option<&str>,
    raw_message: &str,
) -> String {
    let model = model_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| format!("模型 {value} "))
        .unwrap_or_default();
    let trimmed_code = provider_code.map(str::trim).filter(|value| !value.is_empty());
    if let Some(code) = trimmed_code {
        let normalized = normalize_error_code_key(code);
        if normalized.contains("freetieronly") {
            return format!(
                "{model}免费额度已用完或开启了「仅使用免费额度」，请在服务商控制台关闭该限制、充值或切换其他模型（错误码：{code}）"
            );
        }
        if normalized.contains("arrearage") || normalized.contains("insufficient") {
            return format!("账号余额不足或已欠费，请充值后再试或切换其他模型（错误码：{code}）");
        }
        if normalized.contains("invalidapikey") || normalized.contains("unauthorized") {
            return format!("API Key 无效或与当前地域不匹配，请检查密钥设置（错误码：{code}）");
        }
        if normalized.contains("accessdenied") || normalized.contains("modelnotfound") {
            return format!(
                "API Key 无权访问{model}或尚未开通该模型，请检查控制台模型授权与地域（错误码：{code}）"
            );
        }
        if normalized.contains("invalidparameter") {
            return format!("请求参数被{model}拒绝，请检查模型参数或高级设置（错误码：{code}）");
        }
        if normalized.contains("throttl") || normalized.contains("ratelimit") {
            return format!("请求过于频繁或触发配额限制，请稍后重试（错误码：{code}）");
        }
    }

    let message = raw_message.trim();
    let is_generic_realtime_placeholder =
        message.is_empty() || message.ends_with("Server reported a realtime task failure");
    if !is_generic_realtime_placeholder {
        return match trimmed_code {
            Some(code) if !message.contains(code) => format!("{message}（错误码：{code}）"),
            _ => message.to_string(),
        };
    }

    match trimmed_code {
        Some(code) => format!("{model}服务端返回任务失败（错误码：{code}）"),
        None => format!("{model}服务端返回任务失败，请检查 API Key、账号额度与模型权限后重试"),
    }
}

/// 将内置 SDK 抛出的 `[sdk_error]{...}` 转为面向用户的清晰提示，去掉误导性的
/// 「JavaScript 插件执行失败」前缀与压缩堆栈，并透出脱敏的 `providerCode`。
fn format_sdk_error(raw: String) -> String {
    let Some(start) = raw.find(SDK_ERROR_MARKER) else {
        return raw;
    };
    let json_line = raw[start + SDK_ERROR_MARKER.len()..]
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    let Ok(parsed) = serde_json::from_str::<SdkStructuredError>(json_line) else {
        return raw;
    };
    if parsed.code == "provider_task_failed" {
        return format_provider_task_failed(
            parsed.model_id.as_deref(),
            parsed.provider_code.as_deref(),
            &parsed.message,
        );
    }
    let message = parsed.message.trim();
    let base = if message.is_empty() {
        format!("[{}]", parsed.code)
    } else {
        message.to_string()
    };
    match parsed
        .provider_code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(code) => format!("{base}（错误码：{code}）"),
        None => base,
    }
}

pub async fn recognize_sdk_file(
    profile: ProviderProfile,
    credentials: CredentialStoreHandle,
    path: String,
    params: crate::providers::alibabacloud::TranscriptionParams,
    customization: crate::providers::RequestCustomization,
    cancelled: Option<Arc<CancellationFlag>>,
) -> Result<crate::providers::alibabacloud::TranscriptionResult, String> {
    let model = params.model_id();
    let route = crate::providers::registry::builtin_sdk_asr_route(&model)
        .filter(|route| !route.realtime)
        .ok_or_else(|| format!("模型 {model} 没有内置 SDK 文件识别路由"))?;
    if !crate::providers::builtin_asr_route_matches_profile(&route.provider_id, &profile) {
        return Err(format!(
            "模型 {model} 属于供应商 {}，不能由 {} 执行",
            route.provider_id, profile.id
        ));
    }
    let scope = BuiltinSdkScope::speech_recognition(&profile)?;
    let request_id = format!("{}-asr-{}", scope.provider_id(), uuid::Uuid::new_v4());
    let vocabulary_id = profile
        .config
        .get("vocabularyIds")
        .and_then(|value| value.get(&model))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string);
    let input = sdk_file_asr_input(&params, &customization, vocabulary_id);
    let cancel = cancelled.unwrap_or_else(|| Arc::new(CancellationFlag::new(false)));
    let value = crate::providers::plugin_runtime::spawn_js_worker("builtin-file-asr", move || {
        let runtime = BuiltinSdkRuntime::create(
            &profile,
            credentials,
            scope,
            request_id.clone(),
            cancel,
            HashMap::from([("input-audio".into(), PathBuf::from(path))]),
        )?;
        runtime.execute_capability_with_timeout(
            &route.source,
            &route.module_id,
            input,
            &request_id,
            FILE_ASR_TIMEOUT,
        )
    })?
    .await
    .map_err(|error| format!("内置 SDK 识别工作线程失败：{error}"))??;
    sdk_asr_to_legacy(value)
}

/// 通过 SDK 0.21.0 轻量语音合成能力生成音频字节，返回 `(audio_bytes, media_type)`。
pub async fn synthesize_sdk_speech(
    profile: ProviderProfile,
    credentials: CredentialStoreHandle,
    source: &'static str,
    module_id: &'static str,
    input: Value,
    capability_options: Option<Value>,
    custom_base_url: Option<String>,
    cancellation: CancellationToken,
    timeout: Duration,
) -> Result<(Vec<u8>, String), String> {
    if cancellation.is_cancelled() {
        return Ok((Vec::new(), String::new()));
    }
    let scope = BuiltinSdkScope::speech_synthesis(&profile, custom_base_url.as_deref())?;
    let request_id = format!("{}-tts-{}", scope.provider_id(), uuid::Uuid::new_v4());
    let cancelled = Arc::new(CancellationFlag::new(false));
    let task_cancelled = cancelled.clone();
    let _cancel_on_drop = cancelled.cancel_on_drop();
    let mut task =
        crate::providers::plugin_runtime::spawn_js_worker("builtin-speech-synthesis", move || {
            let runtime = BuiltinSdkRuntime::create(
                &profile,
                credentials,
                scope,
                request_id.clone(),
                task_cancelled,
                HashMap::new(),
            )?;
            runtime.execute_capability_with_options(
                source,
                module_id,
                input,
                capability_options,
                &request_id,
                timeout,
                false,
            )
        })?;
    let value = tokio::select! {
        _ = cancellation.cancelled() => {
            cancelled.store(true, std::sync::atomic::Ordering::Release);
            let _ = task.await;
            return Ok((Vec::new(), String::new()));
        }
        result = &mut task => {
            result.map_err(|error| format!("语音播报 SDK 工作线程失败：{error}"))??
        }
    };
    let encoded = value
        .get("audioBase64")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "语音播报 SDK 未返回音频数据".to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("语音播报音频解码失败：{error}"))?;
    let media_type = value
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or("audio/wav")
        .to_string();
    Ok((bytes, media_type))
}

fn validate_translation_language(languages: &[String], language: &str, label: &str) -> Result<(), String> {
    let normalized = language.trim().to_ascii_lowercase().replace('_', "-");
    let code = match normalized.as_str() {
        "zh-tw" | "zh-hk" => "zh-hant",
        "zh-cn" | "zh-hans" => "zh",
        code => code,
    };
    if languages.iter().any(|supported| supported.eq_ignore_ascii_case(code)) {
        Ok(())
    } else {
        Err(format!("当前翻译模型不支持{label}「{language}」，请重新选择"))
    }
}

pub async fn translate_sdk<F>(
    profile: ProviderProfile,
    credentials: CredentialStoreHandle,
    model: String,
    text: String,
    source_language: String,
    target_language: String,
    cancellation: CancellationToken,
    mut on_delta: F,
) -> Result<String, String>
where
    F: FnMut(&str),
{
    if cancellation.is_cancelled() {
        return Err("翻译请求已取消".into());
    }
    let (scope, source, module_id) = if profile.kind == "sdk:volcengine" {
        let info = crate::providers::registry::builtin_translation_model(&model)
            .filter(|info| info.provider_id == profile.id)
            .ok_or_else(|| format!("火山引擎没有翻译模型 {model}"))?;
        (
            BuiltinSdkScope::volcengine_speech("translation"),
            info.sdk_capability_source.as_deref().expect("内置翻译来源"),
            info.capability_id.clone().expect("内置翻译模块"),
        )
    } else {
        (
            BuiltinSdkScope::bailian_translation(),
            "bailian-translation",
            format!("bailian.translation.{model}"),
        )
    };
    if let Some(languages) = super::SDK_TRANSLATION_LANGUAGES.get(&module_id) {
        let requested_source = source_language.trim();
        if !requested_source.is_empty() && !requested_source.eq_ignore_ascii_case("auto") {
            validate_translation_language(languages, requested_source, "源语言")?;
        }
        validate_translation_language(languages, &target_language, "目标语言")?;
    }
    let mut input = json!({
        "source": text,
        "sourceLanguage": source_language,
        "targetLanguage": target_language,
    });
    if source == "bailian-translation" {
        input["options"] = json!({ "stream": true });
    }
    let request_id = format!("{}-translation-{}", scope.provider_id(), uuid::Uuid::new_v4());
    let (event_tx, mut event_rx) = mpsc::channel(128);
    let cancelled = Arc::new(CancellationFlag::new(false));
    let task_cancelled = cancelled.clone();
    let _cancel_on_drop = cancelled.cancel_on_drop();
    let task_request_id = request_id.clone();
    let mut task =
        crate::providers::plugin_runtime::spawn_js_worker("builtin-translation", move || {
            let runtime = BuiltinSdkRuntime::create_with_event_sender(
                &profile,
                credentials,
                scope,
                task_request_id.clone(),
                task_cancelled,
                HashMap::new(),
                Some(event_tx),
            )?;
            runtime.execute_capability(source, &module_id, input, &task_request_id)
        })?;
    let mut accumulated = String::new();
    loop {
        tokio::select! {
            _ = cancellation.cancelled() => {
                cancelled.store(true, std::sync::atomic::Ordering::Release);
                let _ = task.await;
                return Err("翻译请求已取消".into());
            }
            Some(event) = event_rx.recv() => {
                let event = event.get("event").unwrap_or(&event);
                if event.get("type").and_then(Value::as_str) == Some("delta") {
                    if let Some(value) = event.get("accumulatedText").and_then(Value::as_str) {
                        accumulated.clear();
                        accumulated.push_str(value);
                    } else if let Some(value) = event.get("text").and_then(Value::as_str) {
                        accumulated.push_str(value);
                    }
                    on_delta(&accumulated);
                }
            }
            result = &mut task => {
                let value = result
                    .map_err(|error| format!("翻译 SDK 工作线程失败：{error}"))??;
                let output = value
                    .get("translations")
                    .and_then(Value::as_array)
                    .and_then(|items| items.first())
                    .and_then(|item| item.get("text"))
                    .and_then(Value::as_str)
                    .ok_or("翻译 SDK 未返回译文")?
                    .to_string();
                if accumulated != output {
                    on_delta(&output);
                }
                return Ok(output);
            }
        }
    }
}

/// SDK 的毫秒时间戳契约是 `number`，供应商按秒返回时会得到小数毫秒（例如 Groq 的
/// 25049.99936）；本地契约用整数毫秒，因此统一四舍五入并钳到非负范围。
fn sdk_millis(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => {
            if let Some(value) = number.as_u64() {
                Some(value)
            } else if let Some(value) = number.as_i64() {
                Some(value.max(0) as u64)
            } else {
                let value = number.as_f64()?;
                if value.is_finite() {
                    Some(value.round().max(0.0) as u64)
                } else {
                    None
                }
            }
        }
        _ => None,
    }
}

fn sdk_asr_to_legacy(
    value: Value,
) -> Result<crate::providers::alibabacloud::TranscriptionResult, String> {
    let sentences = value
        .get("segments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|segment| {
            let words = segment
                .get("words")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|word| {
                    json!({
                        "beginTime": sdk_millis(word.get("startMs")).unwrap_or_default(),
                        "endTime": sdk_millis(word.get("endMs")).unwrap_or_default(),
                        "text": word.get("text").and_then(Value::as_str).unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "beginTime": sdk_millis(segment.get("startMs")).unwrap_or_default(),
                "endTime": sdk_millis(segment.get("endMs")).unwrap_or_default(),
                "text": segment.get("text").and_then(Value::as_str).unwrap_or_default(),
                "speakerId": segment.get("speakerId"),
                "words": words,
            })
        })
        .collect::<Vec<_>>();
    serde_json::from_value(json!({
        "durationMs": sdk_millis(value.get("durationMs")),
        "transcripts": [{
            "channelId": Value::Null,
            "text": value.get("text").and_then(Value::as_str).unwrap_or_default(),
            "sentences": sentences,
        }],
    }))
    .map_err(|error| format!("内置 SDK 识别结果映射失败：{error}"))
}

fn runtime_spec(scope: &BuiltinSdkScope) -> Result<PluginRuntimeSpec, String> {
    Ok(PluginRuntimeSpec {
        plugin_id: format!("builtin-sdk-{}", scope.provider_id()),
        source_namespace: "@henjicc/ai-sdk".into(),
        capabilities: vec![],
        secret_fields: vec![scope.credential_field.clone()],
        credentials: None,
        root: PathBuf::from("builtin://sdk-runtime"),
        entrypoint: PathBuf::from(BUILTIN_ENTRYPOINT),
        permissions: if scope.local_network {
            vec!["network".into(), "localNetwork".into()]
        } else {
            vec!["network".into()]
        },
        allowed_hosts: scope.allowed_hosts(),
        browser_session: None,
        data_dir: PathBuf::new(),
        trust: "builtin".into(),
        credential_provider_id: None,
        official_signed: false,
        allow_private_lan: scope.allow_private_lan,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p0_asr_scopes_keep_provider_hosts_and_credential_owners_isolated() {
        let volcengine =
            BuiltinSdkScope::speech_recognition(&crate::providers::volcengine_profile()).unwrap();
        assert_eq!(volcengine.provider_id(), "volcengine-speech");
        assert_eq!(volcengine.profile_id, "volcengine");
        assert_eq!(volcengine.allowed_hosts(), ["openspeech.bytedance.com"]);

        let siliconflow =
            BuiltinSdkScope::speech_recognition(&crate::providers::siliconflow_profile()).unwrap();
        assert_eq!(siliconflow.provider_id(), "siliconflow");
        assert_eq!(siliconflow.allowed_hosts(), ["api.siliconflow.cn"]);

        let groq =
            BuiltinSdkScope::speech_recognition(&crate::providers::groq_llm_profile()).unwrap();
        assert_eq!(groq.provider_id(), "groq");
        assert_eq!(groq.profile_id, crate::providers::GROQ_LLM_PROVIDER_ID);
        assert_eq!(groq.credential_scope, "speech-recognition");
        assert_eq!(groq.allowed_hosts(), ["api.groq.com"]);
    }

    /// 大模型运行时只能访问 SDK 为该供应商解析出的主机；自定义地址只能访问它自己。
    #[test]
    fn llm_scopes_use_sdk_hosts_and_the_llm_key_field() {
        let volcengine = crate::providers::volcengine_profile();
        let scope = BuiltinSdkScope::llm(&volcengine, "volcengine", None).unwrap();
        assert_eq!(scope.allowed_hosts(), ["ark.cn-beijing.volces.com"]);
        assert_eq!(scope.credential_field, crate::providers::llm_api_key_field(&volcengine));
        assert_ne!(scope.credential_field, "apiKey", "火山引擎的大模型用方舟密钥");

        let groq = crate::providers::groq_llm_profile();
        let scope =
            BuiltinSdkScope::llm(&groq, "custom", Some("https://llm.example.com:8443/v1")).unwrap();
        assert_eq!(scope.allowed_hosts(), ["llm.example.com"]);
        assert_eq!(scope.prewarm_origins, ["https://llm.example.com:8443/"]);
        assert!(!scope.local_network);
        assert!(BuiltinSdkScope::llm(&groq, "custom", None).is_err());

        let local = BuiltinSdkScope::llm(&groq, "custom", Some("http://127.0.0.1:11434/v1")).unwrap();
        assert!(local.local_network, "本机模型服务用明文 http");
        assert!(!local.allow_private_lan);

        let lan = BuiltinSdkScope::llm(&groq, "custom", Some("http://192.168.1.20:8317/v1")).unwrap();
        assert!(!lan.local_network);
        assert!(lan.allow_private_lan, "局域网网关放行同主机直连与明文 http");
        assert_eq!(lan.allowed_hosts(), ["192.168.1.20"]);

        let lan_https = BuiltinSdkScope::llm(&groq, "custom", Some("https://192.168.1.20:8443/v1")).unwrap();
        assert!(!lan_https.local_network);
        assert!(lan_https.allow_private_lan, "局域网 HTTPS 同样走直连与同主机重定向");

        assert!(
            BuiltinSdkScope::llm(&groq, "custom", Some("http://api.example.com/v1")).is_err(),
            "公网明文 http 必须被拒绝"
        );
    }

    #[test]
    fn sdk_scope_rejects_a_different_provider_profile_before_runtime_creation() {
        let scope =
            BuiltinSdkScope::speech_recognition(&crate::providers::volcengine_profile()).unwrap();
        let error = BuiltinSdkRuntime::create(
            &crate::providers::bailian_profile(),
            CredentialStoreHandle::default(),
            scope,
            "mismatched-provider",
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .err()
        .expect("不同供应商的 profile 与 SDK scope 必须被拒绝");
        assert!(error.contains("不能绑定供应商配置 bailian"));
    }

    #[tokio::test]
    async fn pre_cancelled_translation_stops_before_credentials_or_network() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let result = translate_sdk(
            crate::providers::bailian_profile(),
            CredentialStoreHandle::default(),
            "qwen-mt-flash".into(),
            "待翻译".into(),
            "zh".into(),
            "en".into(),
            cancellation,
            |_| {},
        )
        .await;
        assert_eq!(result.unwrap_err(), "翻译请求已取消");
    }

    #[test]
    fn google_file_input_sends_a_single_language_and_no_diarization_options() {
        let params = crate::providers::capabilities::TranscriptionParams {
            model: "gemini-3.5-transcribe".into(),
            language_hints: vec!["ja".into()],
            diarization_enabled: Some(true),
            speaker_count: Some(2),
            ..Default::default()
        };
        let input = sdk_file_asr_input(&params, &Default::default(), None);
        assert_eq!(input["language"], "ja");
        assert!(input.get("hints").is_none());
        assert!(input.get("options").is_none());

        let transcribe1_params = crate::providers::capabilities::TranscriptionParams {
            model: "gemini-transcribe-1".into(),
            language_hints: vec!["zh".into()],
            ..Default::default()
        };
        let customization = crate::providers::RequestCustomization {
            hotwords: vec![
                crate::providers::alibabacloud::HotwordEntry { text: " 说吧 ".into(), weight: 4 },
                crate::providers::alibabacloud::HotwordEntry { text: "说吧".into(), weight: 2 },
            ],
            ..Default::default()
        };
        let transcribe1_input = sdk_file_asr_input(&transcribe1_params, &customization, None);
        assert_eq!(transcribe1_input["language"], "zh");
        assert_eq!(transcribe1_input["hints"], json!(["说吧"]));
        assert!(transcribe1_input.get("options").is_none());
    }

    #[test]
    fn maps_sdk_asr_output_to_existing_transcription_contract() {
        let result = sdk_asr_to_legacy(json!({
            "text": "你好",
            "durationMs": 1200,
            "segments": [{
                "text": "你好",
                "startMs": 10,
                "endMs": 900,
                "speakerId": 2,
                "words": [{ "text": "你", "startMs": 10, "endMs": 300 }],
            }],
        }))
        .unwrap();
        assert_eq!(result.duration_ms, Some(1200));
        assert_eq!(result.transcripts[0].text, "你好");
        assert_eq!(result.transcripts[0].sentences[0].begin_time, 10);
        assert_eq!(result.transcripts[0].sentences[0].speaker_id, Some(json!(2)));
        assert_eq!(result.transcripts[0].sentences[0].words[0].text, "你");
    }

    #[test]
    fn maps_fractional_sdk_milliseconds_by_rounding() {
        let result = sdk_asr_to_legacy(json!({
            "text": "hello",
            "durationMs": 25049.99936,
            "segments": [{
                "text": "hello",
                "startMs": 1234.5,
                "endMs": 2000.4,
                "words": [{ "text": "hello", "startMs": -0.2, "endMs": 999.6 }],
            }],
        }))
        .unwrap();
        assert_eq!(result.duration_ms, Some(25050));
        let sentence = &result.transcripts[0].sentences[0];
        assert_eq!(sentence.begin_time, 1235);
        assert_eq!(sentence.end_time, 2000);
        assert_eq!(sentence.words[0].begin_time, 0);
        assert_eq!(sentence.words[0].end_time, 1000);
    }

    #[test]
    fn sdk_file_asr_input_omits_absent_optional_fields_instead_of_serializing_null() {
        let mut params = crate::providers::alibabacloud::TranscriptionParams::default();
        params.channel_id = Some(Value::Null);
        let input = sdk_file_asr_input(
            &params,
            &crate::providers::RequestCustomization::default(),
            None,
        );
        assert_eq!(
            input,
            json!({
                "audio": { "kind": "media-ref", "ref": "input-audio" },
                "timestamps": true,
            })
        );
        assert!(!input.to_string().contains("null"));
    }

    #[test]
    fn qwen_audio_file_receives_inline_hotwords_without_changing_old_models() {
        let customization = crate::providers::RequestCustomization {
            hotwords: vec![crate::providers::alibabacloud::HotwordEntry { text: " 说吧 ".into(), weight: 3 }],
            ..Default::default()
        };
        for model in ["qwen-audio-3.1-asr-flash", "qwen-audio-3.1-asr-flash-filetrans"] {
            let params = crate::providers::alibabacloud::TranscriptionParams { model: model.into(), ..Default::default() };
            let input = sdk_file_asr_input(&params, &customization, None);
            assert_eq!(input["options"]["vocabulary"], json!({"说吧":3}));
            assert!(input["options"].get("vocabularyId").is_none());
        }
        assert!(sdk_inline_vocabulary("fun-asr", &customization).is_empty());
    }

    #[test]
    fn sdk_file_asr_input_keeps_valid_language_hints_and_provider_options() {
        let params = crate::providers::alibabacloud::TranscriptionParams {
            language_hints: vec![" zh ".into(), "en".into()],
            diarization_enabled: Some(true),
            speaker_count: Some(2),
            channel_id: Some(json!(1)),
            special_word_filter: " names ".into(),
            ..Default::default()
        };
        let customization = crate::providers::RequestCustomization {
            context: " product terms ".into(),
            ..Default::default()
        };
        let input = sdk_file_asr_input(&params, &customization, Some("vocabulary-1".into()));
        assert!(input.get("language").is_none());
        assert_eq!(input["hints"], json!(["zh", "en"]));
        assert_eq!(
            input["options"],
            json!({
                "context": "product terms",
                "vocabularyId": "vocabulary-1",
                "diarizationEnabled": true,
                "speakerCount": 2,
                "channelId": 1,
                "specialWordFilter": "names",
            })
        );

        let single_language = sdk_file_asr_input(
            &crate::providers::alibabacloud::TranscriptionParams {
                language_hints: vec![" zh ".into()],
                ..Default::default()
            },
            &crate::providers::RequestCustomization::default(),
            None,
        );
        assert_eq!(single_language["language"], "zh");
        assert_eq!(single_language["hints"], json!(["zh"]));
    }

    /// 回归：SDK 的 `openSession` 把 `timeoutMs` 当作「从 open() 起整段会话的强制
    /// 超时」，内部直接 `setTimeout(abort, timeoutMs)` 且不随 send/finish 续期。
    /// 而 `DEFAULT_TIMEOUT` 是**单次请求**预算（45 秒），一旦转发进去，任何超过
    /// 该时长的实时听写/实时字幕都会被硬切断。插件路径（plugin_runtime.rs 的
    /// `__sayitPluginCapabilityOpen`）早已刻意不转发，内置 SDK 这条路径曾漏掉。
    ///
    /// 这里对 `include_str!` 进来的入口源码做契约检查：非实时路径仍应带
    /// `timeoutMs`（那是正确的单次请求超时），唯独 `realtimeStart` 不得带。
    #[test]
    fn realtime_start_must_not_forward_timeout_into_open_session() {
        let start = BUILTIN_SOURCE
            .find("async realtimeStart(")
            .expect("入口应当定义 realtimeStart");
        let rest = &BUILTIN_SOURCE[start + "async realtimeStart(".len()..];
        let end = rest.find("async realtime").unwrap_or(rest.len());
        let body = &rest[..end];

        assert!(
            body.contains("openSession"),
            "realtimeStart 应当通过 openSession 打开会话"
        );
        // 匹配属性赋值而不是单词本身——realtimeStart 里有一段解释为何不转发的注释，
        // 那段注释提到了 request.timeoutMs，不应被误判成转发。
        assert!(
            !body.contains("timeoutMs:"),
            "realtimeStart 不得把 timeoutMs 转发进 openSession：             那会让实时会话在固定时长后被硬切断"
        );
        assert!(
            BUILTIN_SOURCE.contains("timeoutMs: request.timeoutMs"),
            "非实时路径仍应保留单次请求超时，否则本测试已失去意义"
        );
    }

    #[test]
    fn format_sdk_error_surfaces_provider_code_and_strips_js_plugin_stack() {
        let free_tier = format_sdk_error(
            r#"JavaScript 插件执行失败：Error: [sdk_error]{"code":"provider_task_failed","message":"[provider_task_failed] qwen-audio-3.1-asr-flash-streaming (fun-duplex): Server reported a realtime task failure","providerCode":"AllocationQuota.FreeTierOnly","modelId":"qwen-audio-3.1-asr-flash-streaming"}
    at a (eval_script:1:912)"#
                .into(),
        );
        assert!(free_tier.contains("AllocationQuota.FreeTierOnly"), "{free_tier}");
        assert!(free_tier.contains("仅使用免费额度"), "{free_tier}");
        assert!(!free_tier.contains("JavaScript 插件执行失败"), "{free_tier}");
        assert!(!free_tier.contains("eval_script"), "{free_tier}");

        let invalid_param = format_sdk_error(
            r#"JavaScript 插件执行失败：Error: [sdk_error]{"code":"provider_task_failed","providerCode":"invalid_parameter","modelId":"qwen-audio-3.1-asr-flash-streaming"}"#
                .into(),
        );
        assert!(invalid_param.contains("invalid_parameter"), "{invalid_param}");
        assert!(invalid_param.contains("请求参数"), "{invalid_param}");

        // 非实时能力带具体说明的 provider_task_failed 必须保留原始诊断信息，不得覆盖为泛化提示。
        let truncated = format_sdk_error(
            r#"JavaScript 插件执行失败：Error: [sdk_error]{"code":"provider_task_failed","message":"[provider_task_failed] Bailian Qwen-MT translation was truncated by the output limit"}"#
                .into(),
        );
        assert!(truncated.contains("truncated by the output limit"), "{truncated}");
        assert!(!truncated.contains("JavaScript 插件执行失败"), "{truncated}");

        let missing_key = format_sdk_error(
            r#"JavaScript 插件执行失败：Error: [sdk_error]{"code":"api_key_missing","message":"[api_key_missing] Volcengine speech-recognition API key is not configured"}
    at open (eval_script:1:10)"#
                .into(),
        );
        assert!(missing_key.contains("API key is not configured"), "{missing_key}");
        assert!(!missing_key.contains("JavaScript 插件执行失败"), "{missing_key}");
    }
}
