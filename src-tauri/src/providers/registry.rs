use std::sync::LazyLock;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RealtimeAsrFamily {
    DashscopeDuplex,
    QwenRealtime,
}

/// 模型注册表数据，编译期从仓库根的 shared/asr-models.json 内嵌。
static REGISTRY_JSON: &str = include_str!("../../../shared/asr-models.json");

/// 解析后的模型注册表，启动时解析一次，后续查询全部走静态引用。
static REGISTRY: LazyLock<Vec<ModelInfo>> = LazyLock::new(|| {
    serde_json::from_str(REGISTRY_JSON).expect("模型注册表 shared/asr-models.json 解析失败")
});

/// 模型元数据。字段与 `shared/asr-models.json` 及前端 `modelRegistry.ts` 的 `ModelInfo`
/// 一一对应，是前后端共享的数据契约：部分字段（如 `label`、`scenes`）仅前端消费，Rust 侧
/// 只需完整解析以保证注册表可加载，因此整体允许 dead_code。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct ModelInfo {
    pub id: String,
    pub label: String,
    /// 对应 `ProviderProfile.id`（如 `BAILIAN_PROVIDER_ID`），不是 profile 的 `kind`。
    pub provider_id: String,
    pub category: String,
    pub protocol: String,
    /// 内置 SDK 或 Plugin API v5 模型指向的 SDK capability module。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_id: Option<String>,
    /// 内置 SDK 模型按需加载的 capability source；插件和本地模型不声明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk_capability_source: Option<String>,
    pub supports_vocabulary: bool,
    /// 是否支持「上下文增强」：识别请求可以携带一段自然语言/词表文本，模型据此修正专有名词。
    ///
    /// 与 `supports_vocabulary` 相互独立：前者是带权重的词表接口，后者是纯文本上下文接口，
    /// 同一个模型可以两者都支持、都不支持或只支持其一。宿主按声明分别下发全局热词与全局上下文。
    ///
    /// 必须 `skip_serializing_if`，理由同 `emits_partial_results`：签名载荷由本结构体重新
    /// 序列化得到，缺省时若序列化成 `null` 会让既有插件签名集体失效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_context: Option<bool>,
    pub supports_alignment_timestamps: bool,
    /// 识别过程中是否输出可变的中间结果（"边说边出字"）。
    ///
    /// `category` 只区分"实时会话"与"文件批处理"，装不下说完一句才整句出字的实时模型，
    /// 这类模型要显式声明 `false`。省略时按 `category` 推导，保证既有内置模型与旧插件
    /// 清单行为不变。
    /// 必须 `skip_serializing_if`：签名载荷是对本结构体**重新序列化**得到的
    /// （见 `plugin_package::signing_payload`），若缺省时序列化成 `null`，所有在本字段
    /// 之前签名的插件载荷都会改变，签名集体验证失败。新增可选字段一律照此处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emits_partial_results: Option<bool>,
    /// 模型是否默认在界面和用途下拉框中显示；缺省视为 `true`。
    /// 必须 `skip_serializing_if` 以保持既有插件签名载荷稳定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_by_default: Option<bool>,
    pub scenes: Vec<String>,
    pub is_default_realtime: bool,
    pub is_default_file: bool,
}

impl ModelInfo {
    /// `local-sherpa-offline` 由宿主自己驱动：实时会话里宿主会反复识别正在说的这句话给出
    /// 中间结果（见 `local_asr::OfflineVadSession` 的预览）。这是宿主的事实而非插件的声明，
    /// 因此优先于清单里的值，已安装的模型包不必重新打包。其余模型以声明为准，未声明时按
    /// `category` 兜底。
    pub fn emits_partial_results(&self) -> bool {
        if self.protocol == "local-sherpa-offline" {
            return self.category == "realtime";
        }
        self.emits_partial_results
            .unwrap_or(self.category == "realtime")
    }
}

pub fn models() -> &'static [ModelInfo] {
    REGISTRY.as_slice()
}

/// 从注册表查询模型信息；表外模型返回 None。
pub fn model_info(id: &str) -> Option<&'static ModelInfo> {
    let normalized = id.trim();
    REGISTRY.iter().find(|info| info.id == normalized)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuiltinSdkAsrRoute {
    pub provider_id: String,
    pub source: String,
    pub module_id: String,
    pub realtime: bool,
}

/// 内置在线 ASR 的执行坐标完全由共享模型目录声明；没有 source 的插件、本地和系统模型
/// 不会误入内置 SDK 运行时。
pub fn builtin_sdk_asr_route(model: &str) -> Option<BuiltinSdkAsrRoute> {
    let info = model_info(model).filter(|info| matches!(info.category.as_str(), "realtime" | "file"))?;
    Some(BuiltinSdkAsrRoute {
        provider_id: info.provider_id.clone(),
        source: info.sdk_capability_source.as_ref()?.clone(),
        module_id: info.capability_id.as_ref()?.clone(),
        realtime: info.category == "realtime",
    })
}

pub fn builtin_translation_model(model: &str) -> Option<&'static ModelInfo> {
    model_info(model).filter(|info| info.category == "translation")
}

/// 判断模型的实时识别协议族。表内模型直接查表，表外模型按前缀兜底。
pub fn realtime_asr_family(model: &str) -> RealtimeAsrFamily {
    if let Some(info) = model_info(model) {
        match info.protocol.as_str() {
            "qwen-realtime" => RealtimeAsrFamily::QwenRealtime,
            "dashscope-duplex" => RealtimeAsrFamily::DashscopeDuplex,
            _ => RealtimeAsrFamily::DashscopeDuplex, // 文件模型等异常情况兜底
        }
    } else {
        // 表外模型前缀兜底规则（与原 protocol.rs 逻辑一致）
        if model.trim().starts_with("qwen3-asr-flash-realtime") {
            RealtimeAsrFamily::QwenRealtime
        } else {
            RealtimeAsrFamily::DashscopeDuplex
        }
    }
}

/// 判断模型是否支持热词（vocabulary_id）。表内模型查表，表外模型按前缀兜底。
pub fn supports_vocabulary(model: &str) -> bool {
    if let Some(info) = model_info(model) {
        info.supports_vocabulary
    } else {
        // 表外模型前缀兜底规则（与原 protocol.rs 逻辑一致）
        let normalized = model.trim();
        normalized.starts_with("fun-asr") || normalized.starts_with("paraformer")
    }
}

/// 判断模型是否支持上下文增强。未声明按不支持处理：上下文只在明确声明的模型上生效，
/// 避免向不认识该字段的模型塞入无效内容。
/// 运行路径按 `ModelInfo` 直接取值（还要兼顾插件注册表，见 `application::customization`），
/// 这里保留同名查询以保持注册表 API 完整并被单测锁定。
#[allow(dead_code)]
pub fn supports_context(model: &str) -> bool {
    model_info(model)
        .and_then(|info| info.supports_context)
        .unwrap_or(false)
}

/// 判断模型是否支持对齐时间戳（文稿对齐场景需要）。
/// 目前该判断由前端 `modelRegistry.ts` 消费，后端保留同名查询以保持注册表 API 完整并被单测锁定。
#[allow(dead_code)]
pub fn supports_alignment_timestamps(model: &str) -> bool {
    model_info(model)
        .map(|info| info.supports_alignment_timestamps)
        .unwrap_or(false)
}

/// 文件转写模型的通路类型。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileTranscriptionRoute {
    /// 异步 OSS 上传 + 轮询（fun-asr、paraformer、qwen3-asr-flash-filetrans）
    AsyncOss,
    /// 同步短音频 fun-asr-flash SSE 流式
    SyncFunAsrFlash,
    /// 同步短音频 qwen3-asr-flash 非流式
    SyncQwen,
}

/// 判断文件转写模型走哪条通路。表内模型查表，表外模型按前缀兜底。
pub fn file_transcription_route(model: &str) -> FileTranscriptionRoute {
    if let Some(info) = model_info(model) {
        match info.protocol.as_str() {
            "file-async-oss" => FileTranscriptionRoute::AsyncOss,
            "file-sync-funasr-flash" => FileTranscriptionRoute::SyncFunAsrFlash,
            "file-sync-qwen" => FileTranscriptionRoute::SyncQwen,
            _ => FileTranscriptionRoute::AsyncOss, // 实时模型等异常情况兜底
        }
    } else {
        // 表外模型前缀兜底规则（与原 transcription.rs 逻辑一致）
        let normalized = model.trim();
        if normalized.starts_with("qwen3-asr-flash-filetrans") {
            FileTranscriptionRoute::AsyncOss
        } else if normalized == "qwen3-asr-flash" || normalized == "qwen3-asr-flash-2026-02-10" {
            FileTranscriptionRoute::SyncQwen
        } else if normalized == "fun-asr-flash-2026-06-15" {
            FileTranscriptionRoute::SyncFunAsrFlash
        } else if normalized.starts_with("paraformer") {
            FileTranscriptionRoute::AsyncOss
        } else {
            // 默认按 fun-asr 等模型走异步 OSS
            FileTranscriptionRoute::AsyncOss
        }
    }
}

/// 百炼同一模型只提供最新快照；旧设置里选中的稳定版 ID 读入时换成对应的最新快照。
/// Qwen-Audio 3.0 与 3.1 接口相同，3.1 更便宜且多了方言保留与说话人分离，只保留 3.1。
const SUPERSEDED_ASR_MODELS: &[(&str, &str)] = &[
    ("fun-asr-realtime", "fun-asr-realtime-2026-02-28"),
    ("qwen3-asr-flash-realtime", "qwen3-asr-flash-realtime-2026-02-10"),
    ("qwen3-asr-flash", "qwen3-asr-flash-2026-02-10"),
    ("qwen-audio-3.0-asr-flash-streaming", "qwen-audio-3.1-asr-flash-streaming"),
    ("qwen-audio-3.0-asr-flash", "qwen-audio-3.1-asr-flash"),
    ("qwen-audio-3.0-asr-flash-filetrans", "qwen-audio-3.1-asr-flash-filetrans"),
    ("seedasr-2.0-realtime", "seed-asr-realtime-2.0"),
];

/// 已下架模型 ID 对应的当前模型；其他 ID 原样返回。
pub fn current_asr_model_id(model: &str) -> &str {
    SUPERSEDED_ASR_MODELS
        .iter()
        .find(|(old, _)| *old == model.trim())
        .map_or(model, |(_, current)| current)
}

/// 获取默认的实时识别模型 ID。
pub fn default_realtime_model() -> &'static str {
    REGISTRY
        .iter()
        .find(|info| info.is_default_realtime)
        .map(|info| info.id.as_str())
        .unwrap_or("qwen-audio-3.1-asr-flash-streaming")
}

/// 获取默认的文件识别模型 ID。
pub fn default_file_model() -> &'static str {
    REGISTRY
        .iter()
        .find(|info| info.is_default_file)
        .map(|info| info.id.as_str())
        .unwrap_or("qwen-audio-3.1-asr-flash-filetrans")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_parses() {
        // 确保注册表能正常解析
        let _ = &*REGISTRY;
        assert!(!REGISTRY.is_empty(), "注册表不应为空");
    }

    #[test]
    fn builtin_sdk_routes_are_declared_by_model_catalog() {
        let volcengine = builtin_sdk_asr_route("seed-asr-realtime-2.0").unwrap();
        assert_eq!(
            volcengine,
            BuiltinSdkAsrRoute {
                provider_id: "volcengine".into(),
                source: "volcengine-speech-recognition-realtime".into(),
                module_id: "volcengine.speech-recognition.seed-asr-realtime-2.0".into(),
                realtime: true,
            }
        );
        let groq = builtin_sdk_asr_route("whisper-large-v3-turbo").unwrap();
        assert_eq!(groq.source, "groq-speech-recognition");
        assert!(!groq.realtime);
        assert!(builtin_sdk_asr_route("apple-speech-transcriber-live").is_none());
    }

    #[test]
    fn apple_system_model_keeps_one_stable_entry() {
        let model = model_info("apple-speech-transcriber-live").unwrap();
        assert_eq!(model.label, "Apple 系统本地识别");
        assert_eq!(model.protocol, "builtin-macos-speech");
        assert_eq!(
            model
                .scenes
                .iter()
                .filter(|scene| matches!(scene.as_str(), "dictationRealtime" | "subtitles"))
                .count(),
            2
        );
    }

    #[test]
    fn test_model_count() {
        // 10 个百炼、2 个火山（Seed-ASR 实时 + 豆包翻译）、4 个硅基、2 个 Groq、6 个可添加云端 ASR、Apple 本地实时与内置 PP-OCR。
        assert_eq!(REGISTRY.len(), 26, "当前应有 26 个模型");
    }

    #[test]
    fn test_realtime_family_in_table() {
        // 表内模型：fun-asr-realtime 走 DashscopeDuplex
        assert_eq!(
            realtime_asr_family("fun-asr-realtime-2026-02-28"),
            RealtimeAsrFamily::DashscopeDuplex
        );
        // 表内模型：qwen3-asr-flash-realtime 走 QwenRealtime
        assert_eq!(
            realtime_asr_family("qwen3-asr-flash-realtime-2026-02-10"),
            RealtimeAsrFamily::QwenRealtime
        );
    }

    #[test]
    fn test_realtime_family_fallback() {
        // 表外模型：qwen3-asr-flash-realtime-未知版本 按前缀兜底
        assert_eq!(
            realtime_asr_family("qwen3-asr-flash-realtime-9999"),
            RealtimeAsrFamily::QwenRealtime
        );
        // 表外模型：其他模型兜底为 DashscopeDuplex
        assert_eq!(
            realtime_asr_family("unknown-model"),
            RealtimeAsrFamily::DashscopeDuplex
        );
    }

    #[test]
    fn test_supports_vocabulary_in_table() {
        // 表内模型：fun-asr-realtime 支持热词
        assert!(supports_vocabulary("fun-asr-realtime-2026-02-28"));
        // 表内模型：qwen3-asr-flash-realtime 不支持热词
        assert!(!supports_vocabulary("qwen3-asr-flash-realtime-2026-02-10"));
    }

    #[test]
    fn test_supports_vocabulary_fallback() {
        // 表外模型：fun-asr 前缀支持
        assert!(supports_vocabulary("fun-asr-unknown"));
        // 表外模型：paraformer 前缀支持
        assert!(supports_vocabulary("paraformer-unknown"));
        // 表外模型：其他不支持
        assert!(!supports_vocabulary("unknown-model"));
    }

    #[test]
    fn test_supports_context() {
        // 表内声明支持上下文增强的模型
        assert!(supports_context("fun-asr-flash-2026-06-15"));
        // 表内未声明的模型按不支持处理
        assert!(!supports_context("fun-asr-realtime-2026-02-28"));
        // 表外模型不做前缀兜底，一律不支持
        assert!(!supports_context("fun-asr-unknown"));
    }

    #[test]
    fn test_file_transcription_route() {
        // fun-asr 走异步 OSS
        assert_eq!(
            file_transcription_route("fun-asr"),
            FileTranscriptionRoute::AsyncOss
        );
        // fun-asr-flash-2026-06-15 走同步 FunAsrFlash
        assert_eq!(
            file_transcription_route("fun-asr-flash-2026-06-15"),
            FileTranscriptionRoute::SyncFunAsrFlash
        );
        // qwen3-asr-flash 走同步 Qwen
        assert_eq!(
            file_transcription_route("qwen3-asr-flash-2026-02-10"),
            FileTranscriptionRoute::SyncQwen
        );
        // qwen3-asr-flash-filetrans 走异步 OSS
        assert_eq!(
            file_transcription_route("qwen3-asr-flash-filetrans"),
            FileTranscriptionRoute::AsyncOss
        );
    }

    #[test]
    fn test_file_route_fallback() {
        // 表外模型：qwen3-asr-flash-filetrans 前缀
        assert_eq!(
            file_transcription_route("qwen3-asr-flash-filetrans-9999"),
            FileTranscriptionRoute::AsyncOss
        );
        // 表外模型：paraformer 前缀
        assert_eq!(
            file_transcription_route("paraformer-9999"),
            FileTranscriptionRoute::AsyncOss
        );
        // 表外模型：未知模型兜底
        assert_eq!(
            file_transcription_route("unknown-model"),
            FileTranscriptionRoute::AsyncOss
        );
    }

    #[test]
    fn test_supports_alignment_timestamps() {
        // fun-asr 支持对齐时间戳
        assert!(supports_alignment_timestamps("fun-asr"));
        // qwen3-asr-flash-filetrans 支持对齐时间戳
        assert!(supports_alignment_timestamps("qwen3-asr-flash-filetrans"));
        // fun-asr-flash-2026-06-15 支持对齐时间戳
        assert!(supports_alignment_timestamps("fun-asr-flash-2026-06-15"));
        // qwen3-asr-flash 不支持对齐时间戳（无 words 字段）
        assert!(!supports_alignment_timestamps("qwen3-asr-flash-2026-02-10"));
        // 实时模型不支持对齐时间戳
        assert!(!supports_alignment_timestamps("fun-asr-realtime-2026-02-28"));
    }

    #[test]
    fn superseded_stable_models_map_to_latest_snapshot() {
        assert!(model_info("fun-asr-realtime").is_none());
        assert_eq!(
            current_asr_model_id("fun-asr-realtime"),
            "fun-asr-realtime-2026-02-28"
        );
        assert_eq!(current_asr_model_id("fun-asr"), "fun-asr");
        assert!(model_info("qwen-audio-3.0-asr-flash-streaming").is_none());
        assert_eq!(
            current_asr_model_id("qwen-audio-3.0-asr-flash-streaming"),
            "qwen-audio-3.1-asr-flash-streaming"
        );
        assert!(model_info("seedasr-2.0-realtime").is_none());
        assert_eq!(
            current_asr_model_id("seedasr-2.0-realtime"),
            "seed-asr-realtime-2.0"
        );
    }

    #[test]
    fn test_default_models() {
        // 默认实时模型
        assert_eq!(
            default_realtime_model(),
            "qwen-audio-3.1-asr-flash-streaming"
        );
        // 默认文件模型
        assert_eq!(default_file_model(), "qwen-audio-3.1-asr-flash-filetrans");
    }

    #[test]
    fn test_model_info() {
        // 表内模型能查到
        let info = model_info("fun-asr-realtime-2026-02-28");
        assert!(info.is_some());
        assert_eq!(info.unwrap().label, "Fun-ASR-Realtime");
        // 表外模型返回 None
        assert!(model_info("unknown-model").is_none());
    }
}
