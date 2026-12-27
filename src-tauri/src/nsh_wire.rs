//! 独立原生窗口和无界面识别进程之间的单次请求协议。密钥仅在匿名管道内传递。
use serde::{Deserialize, Serialize};
pub(crate) const ARG: &str = "--nsh-sdk-stdio-v2";
pub(crate) const MAX_HEADER: u64 = 16 * 1024 * 1024;
pub(crate) const PRODUCT_ID_PRODUCTION: &str = "com.henjicc.sayit";
pub(crate) const NSH_PRODUCT_ID: &str = "com.henjicc.sayit.nshbeta";
pub(crate) const NSH_UPDATER_CHANNEL: &str = "nsh-beta";
pub(crate) const NSH_UPDATER_INSTALL_SUPPORTED: bool = false;
pub(crate) const NSH_UPDATER_DISABLED_REASON: &str =
    "原生测试版尚未建立独立发布通道，已禁用应用内下载与安装，防止误覆盖正式版。";
pub(crate) const NSH_UPDATER_ASSET_PREFIXES: &[&str] =
    &["SayIt-NSH-Beta_", "SayItNshBeta_", "sayit-nsh-beta_"];
pub(crate) const NSH_IME_ISOLATION_BLOCK_REASON: &str = "当前 Windows TSF 输入法组件（sayit-tsf v0.1.9）硬编码了正式版 CLSID、ProgramData\\SayItIME 与通信管道，尚不具备独立测试版隔离身份。为避免覆盖或卸载正式版输入法及抢占管道，原生测试版已禁用系统注册与后台输入法服务，仅保留本地偏好配置。";

/// 原生测试版专属阿里云百炼云端热词前缀（与正式版 deskhwrl / deskhwfa 严格隔离，≤10 位小写字母/数字）。
pub(crate) const NSH_BETA_VOCABULARY_TARGETS: &[(&str, &str)] = &[
    ("fun-asr-realtime-2026-02-28", "nshbhwrl"),
    ("fun-asr", "nshbhwfa"),
];

pub(crate) fn is_nsh_beta_vocab_id_for(model: &str, vocabulary_id: &str) -> bool {
    let id = vocabulary_id.trim();
    if id.is_empty() {
        return false;
    }
    let Some((_, prefix)) = NSH_BETA_VOCABULARY_TARGETS
        .iter()
        .find(|(m, _)| *m == model)
    else {
        return false;
    };
    id.starts_with(&format!("vocab-{prefix}-")) || id.starts_with(&format!("{prefix}-"))
}

pub(crate) fn filter_nsh_beta_vocab_ids(
    ids: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    ids.iter()
        .filter(|(model, id)| is_nsh_beta_vocab_id_for(model, id))
        .map(|(model, id)| (model.clone(), id.trim().to_owned()))
        .collect()
}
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
    #[serde(default)]
    pub display_name: String,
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
    #[serde(default)]
    pub browser_auto_sync: bool,
    #[serde(default)]
    pub supports_customization: bool,
    pub models: Vec<ExtensionModel>,
    #[serde(default)]
    pub llm_models: Vec<ExtensionLlmModel>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ExtensionLlmModel {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub model_discovery: bool,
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
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Packages {
    Scan,
    Catalog,
    Inspect(std::path::PathBuf),
    Install {
        file: std::path::PathBuf,
        digest: String,
        trust: String,
        #[serde(default)]
        expected_id: Option<String>,
    },
    Official {
        id: String,
        version: String,
    },
    OfficialModelManifest {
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
        #[serde(default)]
        browser_session: Option<String>,
    },
    ClearAllBrowserData,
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
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub notes: String,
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
    ModelPack {
        id: String,
        #[serde(default)]
        name: String,
        version: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        trust: String,
        #[serde(default)]
        official_signed: bool,
        #[serde(default)]
        signer: Option<String>,
        #[serde(default)]
        digest: String,
        #[serde(default)]
        has_embedded_weights: bool,
        #[serde(default)]
        missing_weight_bytes: u64,
        files: std::collections::BTreeMap<String, (u64, String)>,
        #[serde(default)]
        manifest_json: Option<String>,
    },
    ModelInstalled {
        id: String,
        name: String,
        version: String,
        missing_download: bool,
        #[serde(default)]
        manifest_json: Option<String>,
    },
    OfficialModelManifestJson(String),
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
    #[serde(default)]
    pub acp_snapshot: Option<serde_json::Value>,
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

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub(crate) struct AcpPromptRequest {
    #[serde(default)]
    pub request_id: String,
    pub profile: AcpWireProfile,
    pub system_prompt: String,
    pub user_prompt: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub history_prefix: String,
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub permission_mode: String,
    #[serde(default)]
    pub allow_web: bool,
    #[serde(default)]
    pub workspace_dir: Option<String>,
    #[serde(default)]
    pub resume_session_id: Option<String>,
    #[serde(default)]
    pub resume_cwd: Option<String>,
    #[serde(default)]
    pub resume_permission_mode: Option<String>,
    #[serde(default)]
    pub resume_allow_web: Option<bool>,
    #[serde(default)]
    pub reuse_session_key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct AcpPermissionDecision {
    pub request_id: String,
    pub allow: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum AcpDaemonInput {
    Prompt(AcpPromptRequest),
    Permission(AcpPermissionDecision),
    Cancel {
        #[serde(default)]
        request_id: String,
    },
    CloseSession(String),
    SetKeepLoaded { id: String, keep_loaded: bool },
    Invalidate(String),
}

#[derive(Serialize, Deserialize)]
pub(crate) enum AcpRequest {
    DetectPresets,
    Probe(AcpWireProfile),
    LaunchLogin(AcpWireProfile),
    Daemon,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SdkLlmRequest {
    pub sdk_llm: bool,
    pub adapter: String,
    pub model: String,
    pub key: String,
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub system: String,
    pub user: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub non_stream: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum DiscoverLlmRequest {
    DiscoverBuiltinLlm {
        adapter: String,
        key: SecretString,
        #[serde(default)]
        endpoint: Option<String>,
        #[serde(default)]
        workspace_id: Option<String>,
    },
    DiscoverPluginLlm {
        plugin_id: String,
        digest: String,
        provider: String,
        model: String,
        key: SecretString,
        #[serde(default)]
        extra_secrets: std::collections::BTreeMap<String, SecretString>,
        #[serde(default)]
        browser_session: Option<SecretString>,
        #[serde(default)]
        provider_config: serde_json::Map<String, serde_json::Value>,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PluginLlmRequest {
    pub plugin_id: String,
    pub digest: String,
    pub provider: String,
    pub model: String,
    pub key: SecretString,
    #[serde(default)]
    pub extra_secrets: std::collections::BTreeMap<String, SecretString>,
    #[serde(default)]
    pub browser_session: Option<SecretString>,
    #[serde(default)]
    pub provider_config: serde_json::Map<String, serde_json::Value>,
    pub system_prompt: String,
    pub user_prompt: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub non_stream: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum PluginLlmWire {
    PluginLlm(PluginLlmRequest),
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
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Translation {
    pub source: String,
    pub target: String,
}

#[derive(Clone, Serialize, Deserialize)]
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
    #[serde(default)]
    pub product_id: String,
    pub provider: String,
    pub key: String,
    #[serde(default)]
    pub extension: Option<(String, String)>,
    #[serde(default)]
    pub extra_secrets: std::collections::BTreeMap<String, SecretString>,
    #[serde(default)]
    pub browser_session: Option<SecretString>,
    #[serde(default)]
    pub provider_config: serde_json::Map<String, serde_json::Value>,
    pub op: CustomizationOp,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct CustomizationResult {
    pub ok: bool,
    pub vocabulary_ids: std::collections::BTreeMap<String, String>,
    pub hotwords: Option<Vec<(String, i32)>>,
    pub message: String,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ImeWireSettings {
    pub enabled: bool,
    pub shuangpin_schema: Option<String>,
    pub page_size: u8,
    pub fuzzy_pinyin: bool,
    pub shift_toggle_en: bool,
    pub learning_enabled: bool,
    pub autocorrect_enabled: bool,
    pub screen_hotwords_enabled: bool,
    pub ranking_mode: String,
    pub ai_correction_enabled: bool,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ImeWireSnippet {
    pub trigger: String,
    pub aliases: Vec<String>,
    pub shortcut_code: String,
    pub content: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum ImeRequest {
    Register {
        #[serde(default)]
        product_id: String,
        data_root: std::path::PathBuf,
    },
    Unregister {
        #[serde(default)]
        product_id: String,
    },
    Serve {
        #[serde(default)]
        product_id: String,
        data_root: std::path::PathBuf,
        settings: ImeWireSettings,
        #[serde(default)]
        snippets: Vec<ImeWireSnippet>,
        dark: bool,
        accent: u32,
        bg: u32,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) enum ImeControl {
    UpdateSettings(ImeWireSettings),
    UpdateSnippets(Vec<ImeWireSnippet>),
    SetLook { dark: bool, accent: u32, bg: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ImeEvent {
    Progress {
        phase: String,
        filename: String,
        downloaded: u64,
        total: u64,
    },
    Ready {
        pipe_name: String,
    },
    NeuralStatus {
        tier: Option<String>,
        error: Option<String>,
    },
    Done {
        registered: bool,
    },
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WireAvailableUpdate {
    #[serde(default)]
    pub product_id: String,
    #[serde(default)]
    pub channel: String,
    pub version: String,
    pub tag: String,
    pub pub_date: String,
    pub prerelease: bool,
    pub notes: String,
    pub release_url: String,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub urls: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum UpdaterRequest {
    Check {
        #[serde(default)]
        product_id: String,
        current_version: String,
        channel: Option<String>,
        updates_dir: std::path::PathBuf,
    },
    Download {
        #[serde(default)]
        product_id: String,
        available: WireAvailableUpdate,
        updates_dir: std::path::PathBuf,
    },
    Install {
        #[serde(default)]
        product_id: String,
        updates_dir: std::path::PathBuf,
        filename: String,
        size_bytes: u64,
        sha256: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum UpdaterReply {
    Disabled {
        reason: String,
    },
    UpToDate {
        source: Option<String>,
    },
    Available {
        source: String,
        available: WireAvailableUpdate,
        ready_path: Option<std::path::PathBuf>,
    },
    Progress {
        downloaded: u64,
        total: u64,
    },
    Ready {
        path: std::path::PathBuf,
    },
    Launched,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct BrowserLoginRequest {
    pub browser_login: bool,
    pub id: String,
    pub digest: String,
    pub provider: String,
    #[serde(default)]
    pub silent_refresh: bool,
}

#[derive(Clone, Default)]
pub(crate) struct SecretString(pub zeroize::Zeroizing<String>);
impl SecretString {
    pub(crate) fn new(s: String) -> Self {
        Self(zeroize::Zeroizing::new(s))
    }
    pub(crate) fn into_zeroizing(self) -> zeroize::Zeroizing<String> {
        self.0
    }
}
impl From<String> for SecretString {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}
impl std::ops::Deref for SecretString {
    type Target = str;
    fn deref(&self) -> &str {
        self.0.as_str()
    }
}
impl Serialize for SecretString {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.0.as_str())
    }
}
impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::new)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Request {
    #[serde(default)]
    pub interpret: Option<Interpret>,
    #[serde(default)]
    pub extension: Option<(String, String)>,
    #[serde(default)]
    pub translation: Option<Translation>,
    pub model: String,
    pub provider: String,
    pub key: SecretString,
    #[serde(default)]
    pub extra_secrets: std::collections::BTreeMap<String, SecretString>,
    #[serde(default)]
    pub browser_session: Option<SecretString>,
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct WireOcrBlock {
    pub text: String,
    pub confidence: f32,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum OcrRequest {
    OcrRecognize {
        plugin_id: String,
        digest: String,
        provider: String,
        model: String,
        key: SecretString,
        #[serde(default)]
        extra_secrets: std::collections::BTreeMap<String, SecretString>,
        #[serde(default)]
        browser_session: Option<SecretString>,
        #[serde(default)]
        provider_config: serde_json::Map<String, serde_json::Value>,
        image_bytes: u32,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Packages(PackageResult),
    PackageProgress {
        percent: u8,
        message: String,
    },
    DiscoveredModels(Vec<String>),
    Customization(CustomizationResult),
    Acp(AcpReply),
    Ime(ImeEvent),
    Updater(UpdaterReply),
    OcrBlocks(Vec<WireOcrBlock>),
    BrowserSession {
        cookie_count: usize,
        session_json: SecretString,
    },
    LlmDelta {
        #[serde(default)]
        text: String,
        #[serde(default)]
        reasoning: String,
    },
    LlmDone {
        output: String,
        #[serde(default)]
        reasoning: String,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        prompt_tokens: Option<u64>,
        #[serde(default)]
        output_tokens: Option<u64>,
        #[serde(default)]
        reasoning_tokens: Option<u64>,
        #[serde(default)]
        runtime_start_ms: Option<u64>,
        #[serde(default)]
        http_ms: Option<u64>,
    },
    AcpToolStep {
        id: String,
        title: String,
        status: String,
    },
    AcpPermissionRequest {
        request_id: String,
        title: String,
        detail: String,
    },
    AcpEvent {
        request_id: String,
        inner: Box<Reply>,
    },
    Ready,
    Interpreted(Interpreted),
    Partial(String),
    Final(String),
    Transcript(Vec<Segment>),
    Translated(String),
    TranslationDelta(String),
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
