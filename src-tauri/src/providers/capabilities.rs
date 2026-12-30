use super::{alibabacloud, ProviderProfile, RequestCustomization};
pub use alibabacloud::{HotwordEntry, TranscriptionParams, TranscriptionResult};
use base64::Engine;
use serde::Deserialize;
use serde_json::Value;
use crate::cancellation::CancellationFlag;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use super::plugin::LocalModelSpec;
use super::plugin::PluginRuntimeSpec;
use super::plugin_runtime;
use crate::ocr::{NormalizedRegion, OcrTextBlock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityError {
    pub provider_id: String,
    pub capability: &'static str,
    pub message: String,
}
impl std::fmt::Display for CapabilityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
fn unsupported(profile: &ProviderProfile, capability: &'static str) -> CapabilityError {
    CapabilityError {
        provider_id: profile.id.clone(),
        capability,
        message: format!("供应商 {} 不支持 {capability} 能力", profile.display_name),
    }
}
fn bailian_api_key(
    credentials: &super::credential_store::CredentialStoreHandle,
) -> Result<String, String> {
    let key = super::credential_store::CredentialKey::provider("bailian", "apiKey")?;
    credentials
        .get(&key)?
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "请先在设置中填写阿里云百炼 API Key".into())
}

#[derive(Clone)]
pub enum FileRecognitionProvider {
    BuiltinSdk {
        profile: ProviderProfile,
        credentials: super::credential_store::CredentialStoreHandle,
        customization: RequestCustomization,
    },
    Plugin {
        spec: PluginRuntimeSpec,
        profile: ProviderProfile,
        customization: RequestCustomization,
    },
    Local {
        spec: LocalModelSpec,
        customization: RequestCustomization,
    },
}

#[cfg(test)]
pub fn file_recognition_for(
    profile: &ProviderProfile,
) -> Result<FileRecognitionProvider, CapabilityError> {
    file_recognition_for_with_plugin(profile, None)
}
#[cfg(test)]
pub fn file_recognition_for_with_plugin(
    profile: &ProviderProfile,
    plugin: Option<PluginRuntimeSpec>,
) -> Result<FileRecognitionProvider, CapabilityError> {
    file_recognition_for_with_extensions(
        profile,
        plugin,
        None,
        super::credential_store::CredentialStoreHandle::default(),
        RequestCustomization::default(),
    )
}
pub fn file_recognition_for_with_extensions(
    profile: &ProviderProfile,
    plugin: Option<PluginRuntimeSpec>,
    local: Option<LocalModelSpec>,
    credentials: super::credential_store::CredentialStoreHandle,
    customization: RequestCustomization,
) -> Result<FileRecognitionProvider, CapabilityError> {
    if let Some(spec) = local {
        return Ok(FileRecognitionProvider::Local {
            spec,
            customization,
        });
    }
    if let Some(spec) = plugin {
        return Ok(FileRecognitionProvider::Plugin {
            spec,
            profile: profile.clone(),
            customization,
        });
    }
    if super::provider_kind_supports_builtin_asr(&profile.kind) {
        Ok(FileRecognitionProvider::BuiltinSdk {
            profile: profile.clone(),
            credentials,
            customization,
        })
    } else {
        Err(unsupported(profile, "fileRecognition"))
    }
}

impl FileRecognitionProvider {
    /// 这次识别下发的热词与上下文；它们会改变结果，识别结果缓存要按它区分。
    pub fn customization(&self) -> &RequestCustomization {
        match self {
            Self::BuiltinSdk { customization, .. }
            | Self::Plugin { customization, .. }
            | Self::Local { customization, .. } => customization,
        }
    }

    /// 识别实现的版本：插件或模型包升级后，同一文件的旧结果不再复用。内置供应商随应用版本变化。
    pub fn implementation_revision(&self) -> String {
        match self {
            Self::BuiltinSdk { .. } => String::new(),
            Self::Plugin { spec, .. } => std::fs::metadata(&spec.entrypoint)
                .ok()
                .and_then(|meta| Some(format!("{}:{:?}", meta.len(), meta.modified().ok()?)))
                .unwrap_or_default(),
            Self::Local { spec, .. } => format!(
                "{}:{}",
                spec.manifest_version,
                spec.files.iter().map(|file| file.sha256.as_str()).collect::<Vec<_>>().join(",")
            ),
        }
    }

    pub async fn recognize_short(
        &self,
        path: &str,
        params: &TranscriptionParams,
        cancel: Option<Arc<CancellationFlag>>,
    ) -> Result<TranscriptionResult, String> {
        match self {
            Self::BuiltinSdk {
                profile,
                credentials,
                customization,
            } => {
                super::sdk_runtime::online::recognize_sdk_file(
                    profile.clone(),
                    credentials.clone(),
                    path.to_string(),
                    params.clone(),
                    customization.clone(),
                    cancel,
                )
                .await
            }
            Self::Plugin {
                spec,
                profile,
                customization,
            } => {
                let module_id =
                    spec.capability_id(&params.model_id(), "speech-recognition", false)?;
                let mut payload = serde_json::Map::new();
                payload.insert("filePath".into(), serde_json::json!(path));
                payload.insert(
                    "params".into(),
                    serde_json::to_value(params).map_err(|error| error.to_string())?,
                );
                customization.write_into(&mut payload);
                let value = plugin_runtime::execute_capability_cancellable(
                    spec,
                    profile,
                    module_id,
                    Value::Object(payload),
                    Duration::from_secs(30 * 60),
                    cancel,
                    |_| {},
                )
                .await?;
                serde_json::from_value(value)
                    .map_err(|error| format!("插件文件识别结果格式错误：{error}"))
            }
            Self::Local {
                spec,
                customization,
            } => {
                #[cfg(sayit_sdk_host)]
                {
                    let _ = (spec, customization);
                    Err("本地语音识别由宿主直接提供".into())
                }
                #[cfg(not(sayit_sdk_host))]
                {
                    if cancel
                        .as_ref()
                        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                    {
                        return Err("录音识别已取消".into());
                    }
                    let spec = spec.clone();
                    let customization = customization.clone();
                    let path = path.to_string();
                    let worker_cancel = cancel.clone();
                    let result = crate::async_rt::spawn_blocking(move || {
                        let (segments, duration_ms) = super::local_asr::recognize_audio_file(
                            &spec,
                            &path,
                            &customization,
                            worker_cancel.as_deref(),
                        )?;
                        // 句段是 VAD 切出的一段话；字幕拆句与文稿对齐靠其中的逐字时间。
                        let text = segments
                            .iter()
                            .map(|item| item.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        let sentences = segments
                            .iter()
                            .map(|item| {
                                let words = item
                                    .words
                                    .iter()
                                    .map(|word| {
                                        serde_json::json!({
                                            "beginTime": word.begin_ms,
                                            "endTime": word.end_ms,
                                            "text": word.text,
                                            "punctuation": word.punctuation,
                                        })
                                    })
                                    .collect::<Vec<_>>();
                                serde_json::json!({
                                    "beginTime": item.begin_ms,
                                    "endTime": item.end_ms,
                                    "text": item.text,
                                    "words": words,
                                })
                            })
                            .collect::<Vec<_>>();
                        serde_json::from_value(serde_json::json!({
                            "durationMs": duration_ms,
                            "transcripts": [{ "channelId": null, "text": text, "sentences": sentences }]
                        }))
                        .map_err(|error| error.to_string())
                    })
                    .await
                    .map_err(|error| format!("本地文件识别任务失败：{error}"))??;
                    if cancel
                        .as_ref()
                        .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
                    {
                        return Err("录音识别已取消".into());
                    }
                    Ok(result)
                }
            }
        }
    }
}

/// 插件 OCR 识别的调用上限。图像最大 960px PNG（Base64 后远小于响应上限），
/// 在线 OCR API 往返通常在数秒内；60 秒足够覆盖慢速网络而不至于无限等待。
const PLUGIN_OCR_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub enum OcrProvider {
    /// macOS Vision；Windows 使用内置 PP-OCR。
    #[cfg(target_os = "macos")]
    System,
    PpOcr,
    Plugin {
        spec: PluginRuntimeSpec,
        profile: ProviderProfile,
    },
    Unavailable {
        selection: String,
        reason: String,
    },
}
impl OcrProvider {
    /// 没有选择时使用内置 PP-OCR，各平台一致。
    pub fn default_local() -> Self {
        Self::PpOcr
    }

    /// 选了「系统 OCR」：macOS 用 Vision；Windows 系统 OCR 由内置 PP-OCR 取代。
    pub fn system() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::System
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::PpOcr
        }
    }

    /// 通用 OCR 接口：输入 PNG 字节与用途标识（如 "activeAppContext"），
    /// 输出按 0~1 归一化坐标的文本块列表；排序、去重等收尾由消费方决定。
    pub async fn recognize(
        &self,
        image_png: &[u8],
        purpose: &str,
    ) -> Result<Vec<OcrTextBlock>, String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::System => {
                #[cfg(not(sayit_sdk_host))]
                {
                    let png = image_png.to_vec();
                    tokio::task::spawn_blocking(move || system_ocr_recognize(&png))
                        .await
                        .map_err(|error| format!("系统 OCR 工作线程失败：{error}"))?
                }
                #[cfg(sayit_sdk_host)]
                {
                    Err("本地 OCR 由宿主直接提供".into())
                }
            }
            Self::Plugin { spec, profile } => {
                let value = plugin_runtime::invoke(
                    spec,
                    profile,
                    "recognizeImage",
                    serde_json::json!({
                        "imageBase64":
                            base64::engine::general_purpose::STANDARD.encode(image_png),
                        "purpose": purpose,
                    }),
                    PLUGIN_OCR_TIMEOUT,
                    |_| {},
                )
                .await?;
                parse_plugin_ocr_blocks(&value)
            }
            Self::PpOcr => {
                #[cfg(not(sayit_sdk_host))]
                {
                    let png = image_png.to_vec();
                    tokio::task::spawn_blocking(move || crate::ocr::ppocr::recognize_png(&png))
                        .await
                        .map_err(|error| format!("PP-OCR 工作线程失败：{error}"))?
                }
                #[cfg(sayit_sdk_host)]
                {
                    Err("本地 OCR 由宿主直接提供".into())
                }
            }
            Self::Unavailable { reason, .. } => Err(reason.clone()),
        }
    }

    pub fn description(&self) -> String {
        match self {
            #[cfg(target_os = "macos")]
            Self::System => super::system_ocr_display_name().into(),
            Self::PpOcr => "内置 PP-OCRv6 Tiny".into(),
            Self::Plugin { profile, .. } => profile.display_name.clone(),
            Self::Unavailable { selection, .. } => format!("不可用 OCR 模型 {selection}"),
        }
    }
}

#[cfg(all(target_os = "macos", not(sayit_sdk_host)))]
fn system_ocr_recognize(png: &[u8]) -> Result<Vec<OcrTextBlock>, String> {
    crate::ocr::macos::recognize_png(png)
}

/// v5 插件 `recognizeImage` 返回约定：`{ blocks: [{ text, region: { x, y, width, height }, confidence? }] }`，
/// 坐标为相对图像宽高的 0~1 归一化值；越界值会被收敛到合法区间。
fn parse_plugin_ocr_blocks(value: &Value) -> Result<Vec<OcrTextBlock>, String> {
    #[derive(Deserialize)]
    struct PluginOcrRegion {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    }
    #[derive(Deserialize)]
    struct PluginOcrBlock {
        text: String,
        region: PluginOcrRegion,
        #[serde(default)]
        confidence: Option<f32>,
    }
    let blocks = value
        .get("blocks")
        .cloned()
        .ok_or("插件 OCR 结果缺少 blocks 数组")?;
    let blocks: Vec<PluginOcrBlock> = serde_json::from_value(blocks).map_err(|error| {
        format!("插件 OCR 结果格式错误（期望 blocks[].text 与 region.x/y/width/height）：{error}")
    })?;
    Ok(blocks
        .into_iter()
        .filter_map(|block| {
            let text = crate::ocr::normalize_text(&block.text);
            if text.is_empty() {
                return None;
            }
            let bounds = NormalizedRegion {
                left: block.region.x,
                top: block.region.y,
                right: block.region.x + block.region.width,
                bottom: block.region.y + block.region.height,
            }
            .clamped();
            Some(OcrTextBlock {
                text,
                confidence: block
                    .confidence
                    .filter(|value| value.is_finite())
                    .unwrap_or(1.0),
                bounds,
            })
        })
        .collect())
}

#[derive(Clone)]
pub enum TranslationProvider {
    BuiltinSdk {
        profile: ProviderProfile,
        credentials: super::credential_store::CredentialStoreHandle,
    },
    Plugin {
        spec: PluginRuntimeSpec,
        profile: ProviderProfile,
    },
}
#[cfg(test)]
pub fn translation_for(profile: &ProviderProfile) -> Result<TranslationProvider, CapabilityError> {
    translation_for_with_plugin(
        profile,
        None,
        super::credential_store::CredentialStoreHandle::default(),
    )
}
pub fn translation_for_with_plugin(
    profile: &ProviderProfile,
    plugin: Option<PluginRuntimeSpec>,
    credentials: super::credential_store::CredentialStoreHandle,
) -> Result<TranslationProvider, CapabilityError> {
    if let Some(spec) = plugin {
        return Ok(TranslationProvider::Plugin {
            spec,
            profile: profile.clone(),
        });
    }
    match profile.kind.as_str() {
        "sdk:bailian" | "sdk:volcengine" => Ok(TranslationProvider::BuiltinSdk {
            profile: profile.clone(),
            credentials,
        }),
        _ => Err(unsupported(profile, "translation")),
    }
}
impl TranslationProvider {
    pub async fn translate_streaming<F>(
        &self,
        model: &str,
        text: &str,
        source: &str,
        target: &str,
        cancellation: CancellationToken,
        mut on_delta: F,
    ) -> Result<String, String>
    where
        F: FnMut(&str) + Send,
    {
        match self {
            Self::BuiltinSdk {
                profile,
                credentials,
            } => {
                super::sdk_runtime::online::translate_sdk(
                    profile.clone(),
                    credentials.clone(),
                    model.to_string(),
                    text.to_string(),
                    source.to_string(),
                    target.to_string(),
                    cancellation,
                    on_delta,
                )
                .await
            }
            Self::Plugin { spec, profile } => {
                let module_id = spec.capability_id(model, "translation", false)?;
                let cancelled = Arc::new(CancellationFlag::new(false));
                let operation_cancelled = cancelled.clone();
                let operation = plugin_runtime::execute_capability_cancellable(
                    spec,
                    profile,
                    module_id,
                    serde_json::json!({
                        "model": model, "text": text, "source": source, "target": target
                    }),
                    Duration::from_secs(2 * 60),
                    Some(operation_cancelled),
                    |event| {
                        if let Some(text) = event.get("text").and_then(Value::as_str) {
                            on_delta(text);
                        }
                    },
                );
                tokio::pin!(operation);
                let value = tokio::select! {
                    result = &mut operation => result?,
                    _ = cancellation.cancelled() => {
                        cancelled.store(true, std::sync::atomic::Ordering::Release);
                        let _ = operation.await;
                        return Err("翻译请求已取消".into());
                    }
                };
                value
                    .get("text")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or_else(|| value.as_str().map(ToString::to_string))
                    .ok_or_else(|| "插件翻译结果缺少 text".to_string())
            }
        }
    }
}

#[derive(Clone)]
pub enum CustomizationProvider {
    AlibabaCloud {
        credentials: super::credential_store::CredentialStoreHandle,
    },
    Plugin {
        spec: PluginRuntimeSpec,
        profile: ProviderProfile,
    },
}
#[cfg(test)]
pub fn customization_for(
    profile: &ProviderProfile,
) -> Result<CustomizationProvider, CapabilityError> {
    customization_for_with_plugin(
        profile,
        None,
        super::credential_store::CredentialStoreHandle::default(),
    )
}
pub fn customization_for_with_plugin(
    profile: &ProviderProfile,
    plugin: Option<PluginRuntimeSpec>,
    credentials: super::credential_store::CredentialStoreHandle,
) -> Result<CustomizationProvider, CapabilityError> {
    if let Some(spec) = plugin {
        return Ok(CustomizationProvider::Plugin {
            spec,
            profile: profile.clone(),
        });
    }
    match profile.kind.as_str() {
        "sdk:bailian" => Ok(CustomizationProvider::AlibabaCloud { credentials }),
        _ => Err(unsupported(profile, "customization")),
    }
}
impl CustomizationProvider {
    pub fn ensure_ready(&self) -> Result<(), String> {
        match self {
            Self::AlibabaCloud { credentials } => bailian_api_key(credentials).map(|_| ()),
            Self::Plugin { .. } => Ok(()),
        }
    }
    pub fn targets(&self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::AlibabaCloud { .. } => alibabacloud::VOCABULARY_TARGETS,
            Self::Plugin { .. } => &[],
        }
    }
    pub async fn create(
        &self,
        model: &str,
        prefix: &str,
        words: &[HotwordEntry],
    ) -> Result<String, String> {
        match self {
            Self::AlibabaCloud { credentials } => {
                alibabacloud::create_vocabulary(
                    &bailian_api_key(credentials)?,
                    model,
                    prefix,
                    words,
                )
                .await
            }
            Self::Plugin { .. } => Err("插件热词使用统一 setHotwords 操作".into()),
        }
    }
    pub async fn update(&self, id: &str, words: &[HotwordEntry]) -> Result<(), String> {
        match self {
            Self::AlibabaCloud { credentials } => {
                alibabacloud::update_vocabulary(&bailian_api_key(credentials)?, id, words).await
            }
            Self::Plugin { .. } => Err("插件热词使用统一 setHotwords 操作".into()),
        }
    }
    pub async fn delete(&self, id: &str) -> Result<(), String> {
        match self {
            Self::AlibabaCloud { credentials } => {
                alibabacloud::delete_vocabulary(&bailian_api_key(credentials)?, id).await
            }
            Self::Plugin { .. } => Err("插件热词使用统一 clearHotwords 操作".into()),
        }
    }
    pub async fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        match self {
            Self::AlibabaCloud { credentials } => {
                alibabacloud::list_vocabulary(&bailian_api_key(credentials)?, prefix).await
            }
            Self::Plugin { .. } => Err("插件热词使用统一 getHotwords 操作".into()),
        }
    }
    pub async fn query(&self, id: &str) -> Result<Vec<HotwordEntry>, String> {
        match self {
            Self::AlibabaCloud { credentials } => {
                alibabacloud::query_vocabulary(&bailian_api_key(credentials)?, id).await
            }
            Self::Plugin { .. } => Err("插件热词使用统一 getHotwords 操作".into()),
        }
    }

    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin { .. })
    }

    pub async fn set_hotwords(&self, words: &[HotwordEntry]) -> Result<(), String> {
        let Self::Plugin { spec, profile } = self else {
            return Err("内置供应商不使用插件热词协议".into());
        };
        plugin_runtime::invoke(
            spec,
            profile,
            "setHotwords",
            serde_json::json!({ "hotwords": words }),
            plugin_runtime::DEFAULT_INVOKE_TIMEOUT,
            |_| {},
        )
        .await?;
        Ok(())
    }

    pub async fn get_hotwords(&self) -> Result<Vec<HotwordEntry>, String> {
        let Self::Plugin { spec, profile } = self else {
            return Err("内置供应商不使用插件热词协议".into());
        };
        let value = plugin_runtime::invoke(
            spec,
            profile,
            "getHotwords",
            serde_json::json!({}),
            plugin_runtime::DEFAULT_INVOKE_TIMEOUT,
            |_| {},
        )
        .await?;
        serde_json::from_value(value.get("hotwords").cloned().unwrap_or(value))
            .map_err(|error| format!("插件热词结果格式错误：{error}"))
    }

    pub async fn clear_hotwords(&self) -> Result<(), String> {
        let Self::Plugin { spec, profile } = self else {
            return Err("内置供应商不使用插件热词协议".into());
        };
        plugin_runtime::invoke(
            spec,
            profile,
            "clearHotwords",
            serde_json::json!({}),
            plugin_runtime::DEFAULT_INVOKE_TIMEOUT,
            |_| {},
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fake() -> ProviderProfile {
        ProviderProfile {
            keep_loaded: false,
            id: "fake".into(),
            kind: "fake-kind".into(),
            display_name: "Fake".into(),
            auth_kind: "none".into(),
            capabilities: vec!["asr".into()],
            enabled: true,
            config: json!({}),
            config_fields: vec![],
            actions: vec![],
        }
    }
    #[test]
    fn missing_capability_is_structured() {
        let e = match file_recognition_for(&fake()) {
            Err(e) => e,
            Ok(_) => panic!(),
        };
        assert_eq!(
            (e.provider_id.as_str(), e.capability),
            ("fake", "fileRecognition")
        );
    }
    #[test]
    fn registered_provider_exposes_real_capabilities() {
        let mut p = super::super::bailian_profile();
        p.config["apiKey"] = json!("test");
        assert!(file_recognition_for(&p).is_ok());
        assert!(translation_for(&p).is_ok());
        assert!(customization_for(&p).is_ok());

        assert!(file_recognition_for(&super::super::siliconflow_profile()).is_ok());
        assert!(file_recognition_for(&super::super::groq_llm_profile()).is_ok());
    }

    #[test]
    fn plugin_ocr_blocks_are_normalized_and_clamped() {
        let value = json!({
            "blocks": [
                { "text": "  hello   world ", "region": { "x": 0.1, "y": 0.2, "width": 0.3, "height": 0.1 } },
                { "text": "overflow", "region": { "x": 0.9, "y": 0.9, "width": 0.5, "height": 0.5 }, "confidence": 0.75 },
                { "text": "   ", "region": { "x": 0.0, "y": 0.0, "width": 0.1, "height": 0.1 } }
            ]
        });
        let blocks = parse_plugin_ocr_blocks(&value).unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "hello world");
        assert_eq!(blocks[0].confidence, 1.0);
        assert!((blocks[0].bounds.right - 0.4).abs() < 1e-6);
        assert_eq!(blocks[1].confidence, 0.75);
        assert_eq!(blocks[1].bounds.right, 1.0);
        assert_eq!(blocks[1].bounds.bottom, 1.0);

        assert!(parse_plugin_ocr_blocks(&json!({}))
            .unwrap_err()
            .contains("缺少 blocks"));
        assert!(
            parse_plugin_ocr_blocks(&json!({ "blocks": [{ "text": "x" }] }))
                .unwrap_err()
                .contains("格式错误")
        );
    }

    #[test]
    fn plugin_recognize_image_round_trips_payload_and_blocks() {
        let root = std::env::temp_dir().join(format!("sayit-ocr-plugin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("connector")).unwrap();
        std::fs::write(
            root.join("connector/index.js"),
            concat!(
                "export default host => ({ invoke(request) {\n",
                "  if (request.operation !== 'recognizeImage') throw new Error('未知操作');\n",
                "  const { imageBase64, purpose } = request.payload;\n",
                "  const bytes = host.base64.decode(imageBase64);\n",
                "  return { blocks: [{ text: purpose + ':' + bytes.length, region: { x: 0.25, y: 0.5, width: 0.25, height: 0.1 } }] };\n",
                "} });",
            ),
        )
        .unwrap();
        let spec = PluginRuntimeSpec {
            plugin_id: "ocr-plugin".into(),
            source_namespace: "ocr-plugin".into(),
            capabilities: vec![],
            secret_fields: vec![],
            credentials: None,
            root: root.clone(),
            entrypoint: root.join("connector/index.js"),
            permissions: vec![],
            allowed_hosts: vec![],
            browser_session: None,
            data_dir: root.join("data"),
            trust: "unsigned".into(),
            credential_provider_id: None,
            official_signed: false,
            allow_private_lan: false,
        };
        let mut profile = fake();
        profile.capabilities = vec!["ocr".into()];
        let provider = OcrProvider::Plugin { spec, profile };
        let blocks = crate::async_rt::block_on(
            provider.recognize(&[1_u8, 2, 3, 4], "activeAppContext"),
        )
        .unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "activeAppContext:4");
        assert!((blocks[0].bounds.left - 0.25).abs() < 1e-6);
        assert!((blocks[0].bounds.bottom - 0.6).abs() < 1e-6);
        std::fs::remove_dir_all(root).unwrap();
    }
}
