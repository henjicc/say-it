//! 独立原生窗口和无界面识别进程之间的单次请求协议。密钥仅在匿名管道内传递。
use serde::{Deserialize, Serialize};
pub(crate) const ARG: &str = "--nsh-sdk-stdio-v1";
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
#[derive(Serialize, Deserialize)]
pub(crate) struct Request {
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
    Ready,
    Partial(String),
    Final(String),
    Transcript(Vec<Segment>),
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
