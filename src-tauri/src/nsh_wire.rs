//! 独立原生窗口和无界面识别进程之间的单次请求协议。密钥仅在匿名管道内传递。
use serde::{Deserialize, Serialize};
pub(crate) const ARG: &str = "--nsh-sdk-stdio-v2";
pub(crate) const MAX_HEADER: u64 = 1024 * 1024;
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Bailian {
    pub language_hints: Vec<String>,
    pub semantic_punctuation_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_sentence_silence: Option<u32>,
    pub multi_threshold_mode_enabled: bool,
    pub heartbeat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech_noise_threshold: Option<f64>,
}
#[derive(Deserialize)]
pub(crate) struct Preset {
    pub value: String,
    pub label: String,
}
pub(crate) static QWEN_MT: std::sync::LazyLock<Vec<Preset>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../shared/translation-models.json"))
        .expect("翻译模型目录无效")
});

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ExtensionField {
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub secret: bool,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Extension {
    pub id: String,
    pub digest: String,
    pub provider: String,
    pub credential_provider: Option<String>,
    pub secret: Option<String>,
    #[serde(default)]
    pub secret_fields: Vec<String>,
    #[serde(default)]
    pub config_fields: Vec<ExtensionField>,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub browser_session: bool,
    pub models: Vec<ExtensionModel>,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ExtensionModel {
    pub id: String,
    pub label: String,
    pub category: String,
    pub supports_alignment_timestamps: bool,
    pub scenes: Vec<String>,
}
// 插件操作也使用独立的匿名管道，每个请求只返回一条结果。
#[derive(Serialize, Deserialize)]
pub(crate) enum Packages {
    Scan,
    Catalog,
    Inspect(std::path::PathBuf),
    Install {
        file: std::path::PathBuf,
        digest: String,
        trust: String,
    },
    Official {
        id: String,
        version: String,
    },
    Remove {
        id: String,
        version: String,
    },
    Enable {
        id: String,
        version: String,
        enabled: bool,
    },
    RunAction {
        id: String,
        digest: String,
        provider: String,
        action: String,
        #[serde(default)]
        config: serde_json::Map<String, serde_json::Value>,
        #[serde(default)]
        secrets: std::collections::BTreeMap<String, String>,
    },
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct Connector {
    #[serde(default)]
    pub extension: Option<Extension>,
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub hosts: Vec<String>,
    pub trust: String,
    pub enabled: bool,
    pub bytes: u64,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Inspection {
    pub plugin: Connector,
    pub digest: String,
    pub signer: Option<String>,
    pub previous: Option<String>,
    pub permissions: Vec<String>,
    pub credential_provider: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum PackageResult {
    Catalog(Vec<Connector>),
    Installed(Vec<Connector>, Vec<String>),
    Preview(Inspection),
    Action(serde_json::Value),
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AcpWireProfile {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    #[serde(default)]
    pub keep_loaded: bool,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AcpPresetInfo {
    pub id: String,
    pub name: String,
    pub detected: bool,
    pub runtime_label: String,
    pub missing_hint: String,
    pub needs_node: bool,
    pub compliance_warning: bool,
    pub compliance_note: String,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpModelOption {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpModelInfo {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub default_reasoning: String,
    #[serde(default)]
    pub reasoning_options: Vec<AcpModelOption>,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AcpProbeInfo {
    pub ready: bool,
    pub auth_required: bool,
    pub agent_name: String,
    pub agent_title: String,
    pub agent_version: String,
    pub detected_runtime: String,
    pub supports_image: bool,
    pub auth_hint: String,
    pub last_error: String,
    #[serde(default)]
    pub models: Vec<AcpModelInfo>,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum AcpRequest {
    DetectPresets,
    Probe(AcpWireProfile),
    LaunchLogin(AcpWireProfile),
}

#[derive(Serialize, Deserialize)]
pub(crate) enum AcpReply {
    Presets(Vec<AcpPresetInfo>),
    Probe(AcpProbeInfo),
    Login(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum VoiceProvider {
    DeepSeek,
    Bailian,
    Volcengine,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct ReadAloud {
    pub voice_provider: VoiceProvider,
    pub key: String,
    pub answer: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Translation {
    pub source: String,
    pub target: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Interpret {
    pub target: String,
    pub voice: String,
    pub preset: String,
    pub audio: bool,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub(crate) enum Interpreted {
    Source(String, bool),
    Translation(String, bool),
    Audio { rate: u32, data: String },
}

#[derive(Serialize, Deserialize)]
pub(crate) enum CustomizationOp {
    Push {
        hotwords: Vec<(String, i32)>,
        existing_ids: std::collections::BTreeMap<String, String>,
    },
    Pull,
    Clear {
        existing_ids: std::collections::BTreeMap<String, String>,
    },
}
#[derive(Serialize, Deserialize)]
pub(crate) struct CustomizationRequest {
    pub provider: String,
    pub key: String,
    pub op: CustomizationOp,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct CustomizationResult {
    pub ok: bool,
    pub vocabulary_ids: std::collections::BTreeMap<String, String>,
    pub hotwords: Option<Vec<(String, i32)>>,
    pub message: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Request {
    #[serde(default)]
    pub interpret: Option<Interpret>,
    #[serde(default)]
    pub extension: Option<(String, String)>,
    #[serde(default)]
    pub translation: Option<Translation>,
    pub model: String,
    pub provider: String,
    pub key: String,
    #[serde(default)]
    pub extra_secrets: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub provider_config: serde_json::Map<String, serde_json::Value>,
    pub audio: Option<std::path::PathBuf>,
    #[serde(default)]
    pub weighted_terms: Vec<(String, i32)>,
    pub context: String,
    #[serde(default)]
    pub bailian: Bailian,
    #[serde(default)]
    pub bailian_vocab_ids: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub language_hints: Option<Vec<String>>,
    #[serde(default)]
    pub diarization_enabled: bool,
    #[serde(default)]
    pub speaker_count: Option<u32>,
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Packages(PackageResult),
    Customization(CustomizationResult),
    Acp(AcpReply),
    Ready,
    Interpreted(Interpreted),
    Partial(String),
    Final(String),
    Transcript(Vec<Segment>),
    Translated(String),
    Done,
    Error(String),
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Segment {
    pub start: u64,
    pub end: u64,
    pub text: String,
    pub words: Vec<(u64, u64, String)>,
    #[serde(default)]
    pub speaker_id: Option<String>,
}
