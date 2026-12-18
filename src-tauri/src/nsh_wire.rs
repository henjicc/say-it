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
pub(crate) struct Extension {
    pub id: String,
    pub digest: String,
    pub provider: String,
    pub credential_provider: Option<String>,
    pub secret: Option<String>,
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
    pub audio: Option<std::path::PathBuf>,
    pub terms: Vec<String>,
    pub context: String,
    #[serde(default)]
    pub bailian: Bailian,
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Packages(PackageResult),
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
}
