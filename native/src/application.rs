// 两个桌面入口共用规则数据和执行顺序。字幕过滤配置的落盘只由主线入口使用。
#[path = "../../src-tauri/src/providers/local_asr/itn.rs"]
mod itn;
#[path = "../../src-tauri/src/application/local_rules_engine.rs"]
pub mod local_rules_engine;
#[path = "../../src-tauri/src/application/local_rules_schema.rs"]
pub mod local_rules_schema;

use local_rules_engine::{ApplyOptions, apply_local_rules, validate_local_rule};
use local_rules_schema::LocalRule;

#[cfg(windows)]
pub(crate) mod diagnostics {
    pub const STALL_SECONDS: f32 = 0.2;
    pub fn event(level: &str, name: &str, _: serde_json::Value) {
        eprintln!("[{level}] {name}");
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Binding {
    pub key: String,
    pub hold: bool,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<Binding>")]
pub struct Shortcuts(pub Vec<Binding>);
impl Shortcuts {
    pub const LIMIT: usize = 5;
}
impl TryFrom<Vec<Binding>> for Shortcuts {
    type Error = &'static str;
    fn try_from(keys: Vec<Binding>) -> Result<Self, Self::Error> {
        if !(1..=Self::LIMIT).contains(&keys.len()) {
            return Err("听写快捷键数量无效");
        }
        Ok(Self(keys))
    }
}
impl Default for Shortcuts {
    fn default() -> Self {
        Self(vec![Binding {
            key: if cfg!(target_os = "macos") {
                "fn".into()
            } else {
                "capslock".into()
            },
            hold: false,
        }])
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Preferences {
    #[cfg(any(windows, target_os = "macos"))]
    pub needs_setup: bool,
    #[cfg(any(windows, target_os = "macos"))]
    pub comparison: Comparison,
    #[cfg(any(windows, target_os = "macos"))]
    pub dsp: crate::audio_dsp::DspParams,
    #[cfg(any(windows, target_os = "macos"))]
    pub assistant: crate::templates::Assistant,
    #[cfg(any(windows, target_os = "macos"))]
    pub interpret: crate::engine::interpreting::Settings,
    #[cfg(any(windows, target_os = "macos"))]
    pub polish_templates: crate::polish::Catalog,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(skip)]
    pub polish_consent: Option<Service>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub read_context: crate::context::Permission,
    #[serde(default)]
    pub context_blocked_apps: Vec<String>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub allow_unredacted: bool,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub context_online_notice_dismissed: bool,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub developer_mode: bool,
    #[serde(default)]
    pub pro_mode_tip_dismissed: bool,
    #[serde(default)]
    pub pro_mode_tip_pending: bool,
    #[serde(default)]
    pub ignored_model_updates: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub ignored_plugin_updates: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub hidden_builtin_providers: Vec<String>,
    #[serde(default)]
    pub remote_llm_models: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub remote_missing_models: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub models_fetched_at: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub models_attempted_at: std::collections::BTreeMap<String, i64>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(skip)]
    pub active_profile_context_note: Option<String>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(skip)]
    pub force_allow_blocked_context: bool,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub session_vision_consent: Option<crate::templates::VisionConsentScope>,
    #[serde(skip)]
    pub session_ask_text_consent: Option<Service>,
    pub pro: bool,
    pub silent_start: bool,
    pub split_width: Option<u32>,
    pub shortcuts: Shortcuts,
    pub assistant_keys: [String; 3],
    #[serde(default)]
    pub assistant_holds: [bool; 3],
    pub caption_key: String,
    pub theme: usize,
    #[serde(alias = "accent", deserialize_with = "read_colors")]
    pub colors: Colors,
    #[serde(default = "default_true")]
    pub digits: bool,
    pub media_rules: bool,
    pub disable_punctuation: bool,
    pub disable_caption_format: bool,
    pub caption_width: Option<i32>,
    pub keep_caption_punctuation: bool,
    pub rules: bool,
    pub substitutions: String,
    pub rule_table: Vec<LocalRule>,
    #[serde(default, skip_serializing)]
    pub vocabulary: String,
    #[serde(default)]
    pub hotwords: Vec<Hotword>,
    #[serde(default)]
    pub bailian_vocab_ids: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub bailian_vocab_workspace: String,
    pub context: String,
    pub level: usize,
    pub app_levels: Option<[usize; 2]>,
    pub scene_overrides: serde_json::Map<String, serde_json::Value>,
    #[serde(skip)]
    pub dictation_scene: Option<&'static str>,
    pub polish: bool,
    pub polish_min_chars: u32,
    pub auto_intent: bool,
    #[cfg(any(windows, target_os = "macos"))]
    pub intent_scope: crate::engine::intent::Scope,
    pub mute_system_audio: bool,
    #[serde(default = "default_paste")]
    pub paste: bool,
    pub indicator_cursor: bool,
    pub indicator_hide_waveform: bool,
    #[serde(default)]
    pub mouse_gesture: MouseGestureOptions,
    pub cues: CueSettings,
    pub mic_hold: MicHold,
    pub orb: OrbAppearance,
    #[serde(default)]
    pub recorder_position: Option<(i32, i32)>,
    #[cfg(any(windows, target_os = "macos"))]
    pub caption_languages: crate::templates::Languages,
    #[serde(rename = "caption_size", skip_serializing)]
    pub legacy_size: Option<usize>,
    pub style: CaptionStyle,
    #[cfg(any(windows, target_os = "macos"))]
    pub broadcast: crate::broadcast::Settings,
    #[serde(default, skip_serializing)]
    pub filter_captions: bool,
    #[serde(default, skip_serializing)]
    pub filtered_words: String,
    #[serde(default)]
    pub subtitle_filter: local_rules_schema::SubtitleFilterConfig,
    pub summary_style: usize,
    pub transcription_language_hints: Vec<String>,
    pub diarization_enabled: bool,
    pub speaker_count: Option<u32>,
    pub history: bool,
    pub save_history: bool,
    #[serde(default)]
    pub history_prefs: HistoryPrefs,
    #[serde(default)]
    pub ocr_model: String,
    #[serde(default)]
    pub ocr_approved_providers: Vec<String>,
    #[cfg(any(windows, target_os = "macos"))]
    pub expression: String,
    pub mic: String,
    pub caption_output: Option<String>,
    pub models: String,
    /// 本地模型包的启用与驻留策略，键为模型清单 ID。
    #[serde(default)]
    pub local_model_modes: std::collections::BTreeMap<String, LocalModelMode>,
    pub services: Vec<Service>,
    pub execution: ExecutionMode,
    #[cfg(any(windows, target_os = "macos"))]
    pub bailian: crate::engine::cloud::Bailian,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(skip)]
    pub(crate) extensions: Vec<crate::engine::cloud::wire::Extension>,
    pub asr_keys: std::collections::BTreeSet<String>,
    pub asr_visibility: std::collections::BTreeMap<String, bool>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub provider_config:
        std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub custom_providers: Vec<CustomProvider>,
    #[cfg(any(windows, target_os = "macos"))]
    pub model_source_order: Vec<String>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub provider_models: std::collections::BTreeMap<String, Vec<String>>,
    #[cfg(any(windows, target_os = "macos"))]
    #[serde(default)]
    pub llm_thinking: std::collections::BTreeMap<String, String>,
    #[serde(flatten)]
    pub selection: ModelChoices,
    pub saved_choices: std::collections::BTreeMap<ExecutionMode, ModelChoices>,
    pub snippets: Vec<Snippet>,
    #[serde(default = "default_true")]
    pub snippets_enabled: bool,
    #[serde(default = "default_true")]
    pub snippets_homophone_match: bool,
    pub profiles: Vec<Profile>,
    pub caption_bilingual: bool,
    pub ime: ImeSettings,
    pub ui_locale: String,
    pub silence: SilenceDisconnect,
    pub updater: UpdaterPrefs,
    pub diagnostics_verbose: bool,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LocalModelMode {
    Off,
    #[default]
    OnDemand,
    Pinned,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Polish {
    Light,
    #[default]
    Balanced,
    Large,
}

impl Polish {
    pub fn key(self) -> &'static str {
        match self {
            Self::Light => "local:light",
            Self::Balanced => "local:balanced",
            Self::Large => "local:large",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim() {
            "local:light"
            | "local-polish-1.7b"
            | "official.llama-polish-1.7b"
            | "SayIt Polish 1.7B" => Some(Self::Light),
            "local:balanced"
            | "local-polish-4b"
            | "official.llama-polish-4b"
            | "SayIt Polish 4B" => Some(Self::Balanced),
            "local:large"
            | "local-polish-9b"
            | "official.llama-polish-9b"
            | "SayIt Polish 9B" => Some(Self::Large),
            _ => None,
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum ExecutionMode {
    #[default]
    Custom,
    Local,
    Cloud,
}

#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ModelChoices {
    pub online_asr: std::collections::BTreeMap<Recognition, String>,
    pub recognition: std::collections::BTreeMap<Recognition, SpeechModel>,
    #[serde(default)]
    pub extra_local_asr: std::collections::BTreeMap<Recognition, String>,
    pub local_polish: Polish,
    pub assistant_models: std::collections::BTreeMap<String, Polish>,
    #[serde(default)]
    pub extra_local_polish: std::collections::BTreeMap<String, String>,
    pub caption_model: Option<Polish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_route: Option<String>,
    pub shared_translation: bool,
    pub routes: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_choice: Option<String>,
}

impl ModelChoices {
    pub fn extra_local_polish_for(&self, usage: &str) -> Option<&str> {
        self.extra_local_polish
            .get(usage)
            .map(String::as_str)
            .filter(|id| !id.trim().is_empty())
    }
}

impl Polish {
    pub const ALL: [Self; 3] = [Self::Light, Self::Balanced, Self::Large];
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "SayIt Polish 1.7B",
            Self::Balanced => "SayIt Polish 4B",
            Self::Large => "SayIt Polish 9B",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MicHold {
    Off,
    Minute,
    FiveMinutes,
    #[default]
    TenMinutes,
    HalfHour,
    Hour,
    Always,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CueSettings {
    pub enabled: bool,
    pub hold: bool,
    pub minutes: u8,
    pub tones: [String; 2],
}
impl Default for CueSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            hold: true,
            minutes: 10,
            tones: ["beep-up".into(), "beep-down".into()],
        }
    }
}

pub const ACCENTS: [u32; 5] = [0x2563eb, 0x7c3aed, 0x059669, 0xea580c, 0xe11d48];
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Colors {
    pub accent: u32,
    pub background: Option<u32>,
    pub soft: bool,
}
fn read_colors<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Colors, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Preset(usize),
        Palette(Colors),
    }
    Ok(match <Saved as serde::Deserialize>::deserialize(input)? {
        Saved::Preset(i) => Colors {
            accent: ACCENTS[i.min(ACCENTS.len() - 1)],
            ..Default::default()
        },
        Saved::Palette(mut colors) => {
            if colors.accent > 0xffffff {
                colors.accent = ACCENTS[0]
            }
            colors.background = colors.background.filter(|&v| v <= 0xffffff);
            colors
        }
    })
}
#[cfg(test)]
#[test]
fn palette_migrates_a_saved_preset() {
    let mut prefs: Preferences = serde_json::from_str(r#"{"accent":2,"pro":true}"#).unwrap();
    assert_eq!(prefs.colors.accent, ACCENTS[2]);
    prefs.colors.background = Some(0x111017);
    let encoded = serde_json::to_string(&prefs).unwrap();
    assert_eq!(
        serde_json::from_str::<Preferences>(&encoded).unwrap(),
        prefs
    );
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            accent: ACCENTS[0],
            background: None,
            soft: false,
        }
    }
}

/// 悬浮球相对大小刻度范围（15%~100%，非线性等比映射到屏幕短边 2.5%~1/3）。
pub const ORB_SIZE_PERCENT_MIN: i32 = 15;
pub const ORB_SIZE_PERCENT_MAX: i32 = 100;
pub const DEFAULT_ORB_SIZE_PERCENT: i32 = 25;
pub const ORB_SIZE_PX_MIN: f32 = 28.0;
const ORB_SCREEN_RATIO_MIN: f64 = 0.025;
const ORB_SCREEN_RATIO_MAX: f64 = 1.0 / 3.0;
const LEGACY_ORB_SIZE_TENTHS_MIN: i32 = 25;
const LEGACY_ORB_SIZE_TENTHS_MAX: i32 = 80;

/// 将 15..=100 的相对大小刻度按等比指数曲线映射为屏幕短边占比。
pub fn orb_screen_ratio(size_percent: i32) -> f64 {
    let clamped = size_percent.clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX);
    let progress = f64::from(clamped - ORB_SIZE_PERCENT_MIN)
        / f64::from(ORB_SIZE_PERCENT_MAX - ORB_SIZE_PERCENT_MIN);
    ORB_SCREEN_RATIO_MIN * (ORB_SCREEN_RATIO_MAX / ORB_SCREEN_RATIO_MIN).powf(progress)
}

/// 将相对大小换算为当前显示器逻辑像素边长（下限 28 DIP，移除 72px 上限，仅受屏幕短边约束）。
pub fn orb_extent_dip(size_percent: i32, short_side: f32) -> f32 {
    let reference = if short_side.is_finite() && short_side > 0.0 {
        short_side
    } else {
        1080.0
    };
    let max_extent = reference.max(ORB_SIZE_PX_MIN);
    ((f64::from(reference) * orb_screen_ratio(size_percent)) as f32)
        .clamp(ORB_SIZE_PX_MIN, max_extent)
        .round()
}

/// 将旧版十分之一百分比（25..=80，即 2.5%..=8.0%）迁移到 15..=100 非线性刻度。
pub fn migrate_legacy_orb_size_percent(legacy_value: i32) -> i32 {
    let ratio = (f64::from(legacy_value.clamp(LEGACY_ORB_SIZE_TENTHS_MIN, LEGACY_ORB_SIZE_TENTHS_MAX))
        / 1000.0)
        .clamp(ORB_SCREEN_RATIO_MIN, ORB_SCREEN_RATIO_MAX);
    let progress =
        (ratio / ORB_SCREEN_RATIO_MIN).ln() / (ORB_SCREEN_RATIO_MAX / ORB_SCREEN_RATIO_MIN).ln();
    let mapped = f64::from(ORB_SIZE_PERCENT_MIN)
        + progress * f64::from(ORB_SIZE_PERCENT_MAX - ORB_SIZE_PERCENT_MIN);
    (mapped.round() as i32).clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MouseGestureOptions {
    pub shake: bool,
    pub rapid: bool,
    pub count: u8,
    pub input_only: bool,
    pub sensitivity: u8,
    pub direct: bool,
}
impl Default for MouseGestureOptions {
    fn default() -> Self {
        Self {
            shake: false,
            rapid: false,
            count: 4,
            input_only: true,
            sensitivity: 50,
            direct: false,
        }
    }
}
impl MouseGestureOptions {
    pub fn active(self) -> bool {
        self.rapid || self.shake
    }
    pub fn normalize(&mut self) {
        self.count = self.count.clamp(3, 10);
        self.sensitivity = self.sensitivity.min(100);
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct OrbAppearance {
    pub enabled: bool,
    pub auto_enter: bool,
    pub size: i32,
    pub size_v2: bool,
    pub opacity: i32,
    pub glass_enabled: bool,
    pub glass_tint: i32,
    pub glass_border: i32,
    #[serde(default = "default_glass_material")]
    pub glass_material: String,
    pub position: Option<(i32, i32)>,
}
fn default_glass_material() -> String {
    "sidebar".into()
}
impl Default for OrbAppearance {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_enter: false,
            size: DEFAULT_ORB_SIZE_PERCENT,
            size_v2: true,
            opacity: 100,
            glass_enabled: false,
            glass_tint: 8,
            glass_border: 0,
            glass_material: default_glass_material(),
            position: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SilenceDisconnect {
    pub dictation_enabled: bool,
    pub dictation_ms: u32,
    pub dictation_threshold: f32,
    pub subtitle_enabled: bool,
    pub subtitle_ms: u32,
    pub subtitle_threshold: f32,
}

impl Default for SilenceDisconnect {
    fn default() -> Self {
        Self {
            dictation_enabled: true,
            dictation_ms: 5000,
            dictation_threshold: 0.0001,
            subtitle_enabled: true,
            subtitle_ms: 5000,
            subtitle_threshold: 0.0001,
        }
    }
}

impl SilenceDisconnect {
    pub fn normalize(&mut self) {
        self.dictation_ms = self.dictation_ms.clamp(1000, 30_000);
        self.subtitle_ms = self.subtitle_ms.clamp(1000, 30_000);
        if !self.dictation_threshold.is_finite() {
            self.dictation_threshold = 0.0001;
        }
        self.dictation_threshold = self.dictation_threshold.clamp(0.0001, 0.1);
        if !self.subtitle_threshold.is_finite() {
            self.subtitle_threshold = 0.0001;
        }
        self.subtitle_threshold = self.subtitle_threshold.clamp(0.0001, 0.1);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UpdaterPrefs {
    pub channel: String,
    pub auto_check: bool,
    #[serde(default)]
    pub ignored_app_version: String,
    #[serde(default)]
    pub dismissed_update_signature: String,
}

impl Default for UpdaterPrefs {
    fn default() -> Self {
        Self {
            // 未经用户手动指定时保持 "auto"，读回后按安装包版本是否预发布动态决定有效通道。
            channel: "auto".into(),
            auto_check: true,
            ignored_app_version: String::new(),
            dismissed_update_signature: String::new(),
        }
    }
}

impl UpdaterPrefs {
    pub fn normalize(&mut self) {
        let trimmed = self.channel.trim();
        match trimmed {
            "stable" | "beta" | "auto" | "" => {
                if self.channel != trimmed {
                    self.channel = trimmed.to_owned();
                }
            }
            _ => self.channel = Self::default().channel,
        }
    }
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CaptionStyle {
    pub translate: bool,
    pub translation_only: bool,
    pub source_first: bool,
    pub scroll: usize,
    pub lines: i32,
    pub size: i32,
    pub width: i32,
    pub opacity: i32,
    pub radius: i32,
    pub offset: i32,
    pub position: usize,
    #[serde(deserialize_with = "read_font")]
    pub font: String,
    pub motion_curve: usize,
    pub fade_curve: usize,
    pub ink: u32,
    pub back: u32,
    pub motion: bool,
    pub fade: bool,
    pub motion_ms: i32,
    pub fade_ms: i32,
    pub click_through: bool,
}
pub const COMMON_FONTS: [&str; 4] = if cfg!(windows) {
    ["Microsoft YaHei", "SimHei", "KaiTi", "Segoe UI"]
} else {
    [
        "PingFang SC",
        "Hiragino Sans GB",
        "Heiti SC",
        "Helvetica Neue",
    ]
};

fn read_font<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum SavedFont {
        Index(usize),
        Family(String),
    }
    Ok(
        match <SavedFont as serde::Deserialize>::deserialize(input)? {
            SavedFont::Index(i) => COMMON_FONTS[i.min(COMMON_FONTS.len() - 1)].into(),
            SavedFont::Family(v) => v,
        },
    )
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            translate: false,
            translation_only: false,
            source_first: false,
            scroll: 0,
            lines: 1,
            size: 26,
            width: 46,
            opacity: 72,
            radius: 18,
            offset: 12,
            position: 0,
            font: COMMON_FONTS[0].into(),
            motion_curve: 0,
            fade_curve: 0,
            ink: 0xffffff,
            back: 0x05070a,
            motion: false,
            fade: false,
            motion_ms: 120,
            fade_ms: 180,
            click_through: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Service {
    pub id: String,
    pub endpoint: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Service {
    /// 服务身份比对：仅比较目标 ID、端点与模型，调整思考程度或显示名不使已有授权失效。
    pub fn same_target(&self, other: &Self) -> bool {
        self.id == other.id && self.endpoint == other.endpoint && self.model == other.model
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AcpSnapshot {
    pub ready: bool,
    pub auth_required: bool,
    pub agent_name: String,
    pub agent_title: String,
    pub agent_version: String,
    pub detected_runtime: String,
    pub supports_image: bool,
    pub auth_hint: String,
    pub last_error: String,
    pub models: Vec<crate::engine::cloud::wire::AcpModelInfo>,
    pub fetched_at: Option<u64>,
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CustomProvider {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    pub endpoint: String,
    pub keep_loaded: bool,
    pub command: String,
    pub args: Vec<String>,
    pub acp: Option<AcpSnapshot>,
}

#[cfg(any(windows, target_os = "macos"))]
impl CustomProvider {
    pub fn is_acp(&self) -> bool {
        self.kind.starts_with("acp:")
    }
    pub fn adapter(&self) -> &str {
        self.kind
            .strip_prefix("llm:")
            .or_else(|| self.kind.strip_prefix("acp:"))
            .unwrap_or(&self.kind)
    }
}

/// 解析空格分隔的 CLI 启动参数，支持单/双引号与反斜杠转义（与原版 providerModels.ts 一致）。
pub fn parse_cli_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    let mut had_token = false;
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' {
                    if let Some(&next) = chars.peek() {
                        if matches!(next, '"' | '\\') {
                            current.push(chars.next().unwrap());
                        } else {
                            current.push(ch);
                        }
                    } else {
                        current.push(ch);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch.is_whitespace() {
                    if had_token {
                        out.push(std::mem::take(&mut current));
                        had_token = false;
                    }
                } else if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    had_token = true;
                } else {
                    current.push(ch);
                    had_token = true;
                }
            }
        }
    }
    if had_token {
        out.push(current);
    }
    out
}

/// 将 CLI 参数数组格式化为空格分隔的字符串，含空白或引号的参数加双引号包裹。
pub fn format_cli_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || c == '"') {
                format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn default_true() -> bool {
    true
}

fn default_paste() -> bool {
    true
}

pub const MAX_HOTWORDS: usize = 500;
pub const MAX_HOTWORD_CHARS: usize = 64;
pub const MIN_HOTWORD_WEIGHT: i32 = 1;
pub const MAX_HOTWORD_WEIGHT: i32 = 5;
pub const DEFAULT_HOTWORD_WEIGHT: i32 = 4;
pub const MAX_CONTEXT_TEMPLATE_CHARS: usize = 4_000;
pub const MAX_CONTEXT_CHARS: usize = 400;
pub const HOTWORDS_PLACEHOLDER: &str = "{{hotwords}}";

fn default_hotword_weight() -> i32 {
    DEFAULT_HOTWORD_WEIGHT
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hotword {
    pub text: String,
    #[serde(default = "default_hotword_weight")]
    pub weight: i32,
}

impl Hotword {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            weight: DEFAULT_HOTWORD_WEIGHT,
        }
    }
}

pub fn normalize_hotwords(list: Vec<Hotword>) -> Vec<Hotword> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(list.len().min(MAX_HOTWORDS));
    for item in list {
        let trimmed: String = item.text.trim().chars().take(MAX_HOTWORD_CHARS).collect();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        out.push(Hotword {
            text: trimmed,
            weight: item.weight.clamp(MIN_HOTWORD_WEIGHT, MAX_HOTWORD_WEIGHT),
        });
        if out.len() >= MAX_HOTWORDS {
            break;
        }
    }
    out
}

fn default_retention_days() -> u32 {
    30
}

fn default_learning_retention_days() -> u32 {
    180
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HistoryPrefs {
    pub save_audio: bool,
    pub save_smart_input: bool,
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    pub excluded_apps: Vec<String>,
    pub observe_edits: bool,
    pub correction_learning: bool,
    pub cloud_learning: bool,
    #[serde(default = "default_learning_retention_days")]
    pub learning_retention_days: u32,
}

impl Default for HistoryPrefs {
    fn default() -> Self {
        Self {
            save_audio: false,
            save_smart_input: false,
            retention_days: 30,
            excluded_apps: Vec::new(),
            observe_edits: false,
            correction_learning: false,
            cloud_learning: false,
            learning_retention_days: 180,
        }
    }
}

impl HistoryPrefs {
    pub fn normalize(&mut self) {
        self.retention_days = if self.retention_days == 0 {
            30
        } else {
            self.retention_days.clamp(1, 3650)
        };
        self.learning_retention_days = if self.learning_retention_days == 0 {
            180
        } else {
            self.learning_retention_days.clamp(1, 3650)
        };
        if !self.observe_edits {
            self.correction_learning = false;
        }
        if !self.correction_learning {
            self.cloud_learning = false;
        }
        let mut clean = Vec::new();
        for app in &self.excluded_apps {
            let trimmed = app.trim();
            if !trimmed.is_empty()
                && !clean
                    .iter()
                    .any(|item: &String| item.eq_ignore_ascii_case(trimmed))
            {
                clean.push(trimmed.to_owned());
            }
        }
        self.excluded_apps = clean;
    }

    pub fn is_app_excluded(&self, app_name: &str) -> bool {
        fn stem(raw: &str) -> &str {
            let base = raw.trim().rsplit(['\\', '/']).next().unwrap_or("").trim();
            if base.len() > 4
                && (base[base.len() - 4..].eq_ignore_ascii_case(".exe")
                    || base[base.len() - 4..].eq_ignore_ascii_case(".app"))
            {
                &base[..base.len() - 4]
            } else {
                base
            }
        }
        let needle = stem(app_name);
        if needle.is_empty() {
            return false;
        }
        self.excluded_apps.iter().any(|entry| {
            let candidate = stem(entry);
            !candidate.is_empty() && candidate.eq_ignore_ascii_case(needle)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Snippet {
    pub id: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub trigger: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub shortcut_code: String,
    pub content: String,
}

impl Default for Snippet {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            trigger: String::new(),
            aliases: Vec::new(),
            shortcut_code: String::new(),
            content: String::new(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ImeSettings {
    pub enabled: bool,
    pub schema_id: String,
    pub shuangpin_scheme: Option<String>,
    pub learning_enabled: bool,
    pub autocorrect_enabled: bool,
    pub fuzzy_pinyin: bool,
    pub shift_toggle_en: bool,
    pub page_size: u8,
    pub screen_hotwords_enabled: bool,
    pub ranking_mode: String,
    pub ai_correction_enabled: bool,
    pub ai_completion_enabled: bool,
    pub grammar_model_enabled: bool,
}

impl Default for ImeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            schema_id: "rime_ice".into(),
            shuangpin_scheme: None,
            learning_enabled: true,
            autocorrect_enabled: true,
            fuzzy_pinyin: false,
            shift_toggle_en: true,
            page_size: 7,
            screen_hotwords_enabled: true,
            ranking_mode: "msime".into(),
            ai_correction_enabled: true,
            ai_completion_enabled: false,
            grammar_model_enabled: false,
        }
    }
}

impl ImeSettings {
    pub fn scheme_key(&self) -> &'static str {
        let sp = self
            .shuangpin_scheme
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        match sp.as_str() {
            "" => "full",
            "flypy" | "xiaohe" | "double_pinyin_flypy" => "double_pinyin_flypy",
            "zrm" | "natural" | "ziranma" | "double_pinyin" => "double_pinyin",
            "mspy" | "microsoft" | "double_pinyin_mspy" => "double_pinyin_mspy",
            "sogou" | "double_pinyin_sogou" => "double_pinyin_sogou",
            "abc" | "double_pinyin_abc" => "double_pinyin_abc",
            "ziguang" | "double_pinyin_ziguang" => "double_pinyin_ziguang",
            "jiajia" | "double_pinyin_jiajia" => "double_pinyin_jiajia",
            _ => "full",
        }
    }

    pub fn normalize(&mut self) {
        let trimmed = self.schema_id.trim();
        self.schema_id = if trimmed.is_empty() {
            "rime_ice".into()
        } else {
            trimmed.to_owned()
        };
        self.shuangpin_scheme = match self.scheme_key() {
            "full" => None,
            other => Some(other.to_owned()),
        };
        if self.page_size == 0 {
            self.page_size = 7;
        } else {
            self.page_size = self.page_size.clamp(3, 9);
        }
        if !matches!(
            self.ranking_mode.as_str(),
            "basic" | "msime" | "sayit" | "hybrid"
        ) {
            self.ranking_mode = "msime".into();
        }
    }
}

pub const MAX_DICTATION_PROFILES: usize = 100;
pub const MAX_DICTATION_SHORTCUT_PROFILES: usize = 8;
pub const MAX_PROFILE_CONTEXT_NOTE_CHARS: usize = 500;
pub const MAX_PROFILE_MATCHERS: usize = 1000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProfileProcessingMode {
    #[default]
    Inherit,
    Raw,
    LocalOnly,
    SmartOnly,
    SmartAndLocal,
}

impl ProfileProcessingMode {
    pub const ALL: [Self; 5] = [
        Self::Inherit,
        Self::Raw,
        Self::LocalOnly,
        Self::SmartOnly,
        Self::SmartAndLocal,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Inherit => "跟随全局",
            Self::Raw => "原文直出（不润色）",
            Self::LocalOnly => "仅本地规则",
            Self::SmartOnly => "仅智能处理",
            Self::SmartAndLocal => "智能 + 本地规则",
        }
    }
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Inherit => "跟随全局",
            Self::Raw => "原文直出",
            Self::LocalOnly => "仅本地规则",
            Self::SmartOnly => "仅智能处理",
            Self::SmartAndLocal => "智能+本地",
        }
    }
    pub fn skips_smart(self) -> bool {
        matches!(self, Self::Raw | Self::LocalOnly)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub matchers: Vec<String>,
    pub shortcut_key: String,
    pub shortcut_hold: bool,
    pub asr_model: Option<String>,
    pub llm_route: Option<String>,
    pub screen_context: Option<bool>,
    #[serde(default)]
    pub screen_context_approved_service: Option<String>,
    pub redaction: Option<bool>,
    pub context_note: Option<String>,
    pub processing_mode: ProfileProcessingMode,
    /// `None` 跟随全局；`Some(0)` 中、`Some(1)` 轻、`Some(2)` 高（与 `Preferences.level` 编码一致）。
    pub polish_level: Option<usize>,
    pub smart_template_id: Option<String>,
    pub polish_min_chars: Option<u32>,
    pub auto_intent: Option<bool>,
    pub inject_paste: Option<bool>,
    // 旧版快照结构兼容字段：反序列化后一次性迁移至规则字段，不再写回。
    #[serde(default, skip_serializing)]
    pub paste: Option<bool>,
    #[serde(default, skip_serializing)]
    pub polish: Option<bool>,
    #[serde(default, skip_serializing)]
    pub level: Option<usize>,
    #[serde(default, skip_serializing)]
    pub app_levels: Option<[usize; 2]>,
    #[serde(default, skip_serializing)]
    pub digits: Option<bool>,
    #[serde(default, skip_serializing)]
    pub rules: Option<bool>,
    #[serde(default, skip_serializing)]
    pub context: Option<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            matchers: Vec::new(),
            shortcut_key: String::new(),
            shortcut_hold: false,
            asr_model: None,
            llm_route: None,
            screen_context: None,
            screen_context_approved_service: None,
            redaction: None,
            context_note: None,
            processing_mode: ProfileProcessingMode::Inherit,
            polish_level: None,
            smart_template_id: None,
            polish_min_chars: None,
            auto_intent: None,
            inject_paste: None,
            paste: None,
            polish: None,
            level: None,
            app_levels: None,
            digits: None,
            rules: None,
            context: None,
        }
    }
}

impl Profile {
    pub fn has_shortcut(&self) -> bool {
        !self.shortcut_key.trim().is_empty()
    }
    pub fn has_matchers(&self) -> bool {
        self.matchers.iter().any(|m| !m.trim().is_empty())
    }
    pub fn has_trigger(&self) -> bool {
        self.has_shortcut() || self.has_matchers()
    }
    pub fn matches_app(&self, app_name: &str) -> bool {
        self.matches_app_any(&[app_name])
    }
    pub fn matches_app_any(&self, candidates: &[&str]) -> bool {
        fn strip_ext(s: &str) -> &str {
            s.strip_suffix(".exe")
                .or_else(|| s.strip_suffix(".app"))
                .unwrap_or(s)
        }
        candidates.iter().any(|raw_app| {
            let app = raw_app.trim().to_ascii_lowercase();
            if app.is_empty() {
                return false;
            }
            let app_stem = strip_ext(&app);
            self.matchers.iter().any(|raw| {
                let m = raw.trim().to_ascii_lowercase();
                if m.is_empty() {
                    return false;
                }
                let m_stem = strip_ext(&m);
                m == app || m_stem == app_stem
            })
        })
    }
    pub fn preset_raw() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "原文直出".into(),
            enabled: true,
            processing_mode: ProfileProcessingMode::Raw,
            screen_context: Some(false),
            auto_intent: Some(false),
            ..Default::default()
        }
    }
    pub fn preset_private_chat() -> Self {
        Self::preset_private_chat_with(None, None)
    }

    pub fn preset_private_chat_with(
        installed_asr: Option<SpeechModel>,
        installed_polish: Option<Polish>,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "私密聊天".into(),
            enabled: true,
            matchers: if cfg!(target_os = "macos") {
                vec!["WeChat".into(), "QQ".into()]
            } else {
                vec!["Weixin.exe".into(), "QQ.exe".into()]
            },
            asr_model: installed_asr.map(|m| m.key().into()),
            llm_route: installed_polish.map(|m| m.key().into()),
            screen_context: Some(false),
            processing_mode: ProfileProcessingMode::SmartAndLocal,
            polish_level: Some(1),
            auto_intent: Some(false),
            ..Default::default()
        }
    }
    pub fn preset_formal_writing() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "正式文档".into(),
            enabled: true,
            matchers: if cfg!(target_os = "macos") {
                vec!["Pages".into(), "Notion".into()]
            } else {
                vec!["WINWORD.EXE".into(), "Notion.exe".into()]
            },
            screen_context: Some(true),
            redaction: Some(true),
            processing_mode: ProfileProcessingMode::SmartAndLocal,
            polish_level: Some(0),
            polish_min_chars: Some(0),
            context_note: Some(
                "使用专业、清晰的书面表达，保留事实与专有名词，避免口语化重复。".into(),
            ),
            ..Default::default()
        }
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Recognition {
    Dictation,
    Captions,
    Recording,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, serde::Serialize, serde::Deserialize)]
pub enum SpeechModel {
    #[default]
    Paraformer,
    SenseVoice,
    FunAsr,
    Cohere,
    Qwen17,
    CohereNano,
    Qwen06,
}

impl Recognition {
    pub fn uses_file_audio(self) -> bool {
        matches!(self, Self::File | Self::Recording)
    }
    pub fn for_source(page: Page, file: bool) -> Self {
        if file {
            return Self::File;
        }
        match page {
            Page::Captions => Self::Captions,
            Page::Transcript => Self::Recording,
            _ => Self::Dictation,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Dictation => "语音输入",
            Self::Captions => "实时字幕",
            Self::Recording => "会议录音",
            Self::File => "录音转写",
        }
    }
}
fn deserialize_compare_slots<'de, D>(deserializer: D) -> Result<Vec<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = <Vec<Option<String>> as serde::Deserialize>::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .map(|opt| {
            opt.and_then(|s| {
                let t = s.trim();
                if t.is_empty() {
                    return None;
                }
                let mapped = match t {
                    "Paraformer" => SpeechModel::Paraformer.key(),
                    "SenseVoice" => SpeechModel::SenseVoice.key(),
                    "FunAsr" => SpeechModel::FunAsr.key(),
                    "Cohere" => SpeechModel::Cohere.key(),
                    "Qwen17" => SpeechModel::Qwen17.key(),
                    "CohereNano" => SpeechModel::CohereNano.key(),
                    "Qwen06" => SpeechModel::Qwen06.key(),
                    _ => return Some(t.to_owned()),
                };
                Some(mapped.to_owned())
            })
        })
        .collect())
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Comparison {
    pub upload: bool,
    #[serde(deserialize_with = "deserialize_compare_slots")]
    pub slots: Vec<Option<String>>,
}
#[cfg(any(windows, target_os = "macos"))]
impl Default for Comparison {
    fn default() -> Self {
        Self {
            upload: false,
            slots: vec![None; 2],
        }
    }
}
#[cfg(any(windows, target_os = "macos"))]
impl Comparison {
    pub const LIMIT: usize = 8;
    pub fn normalize(&mut self) {
        let count = self.slots.len().clamp(2, Self::LIMIT).next_multiple_of(2);
        self.slots.resize(count, None)
    }
    pub fn usage(&self) -> Recognition {
        if self.upload {
            Recognition::File
        } else {
            Recognition::Dictation
        }
    }
    pub fn models(&self) -> Vec<String> {
        let mut out = Vec::new();
        for key in self.slots.iter().flatten() {
            let trimmed = key.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_owned());
            }
        }
        out
    }
}

impl SpeechModel {
    pub const ALL: [Self; 7] = [
        Self::Paraformer,
        Self::SenseVoice,
        Self::FunAsr,
        Self::Cohere,
        Self::Qwen17,
        Self::CohereNano,
        Self::Qwen06,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Paraformer => "local:paraformer",
            Self::SenseVoice => "local:sensevoice",
            Self::FunAsr => "local:funasr",
            Self::Cohere => "local:cohere",
            Self::Qwen17 => "local:qwen17",
            Self::CohereNano => "local:cohere-nano",
            Self::Qwen06 => "local:qwen06",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim() {
            "local:paraformer" => Some(Self::Paraformer),
            "local:sensevoice" => Some(Self::SenseVoice),
            "local:funasr" | "local-funasr-nano-sentence-int8" => Some(Self::FunAsr),
            "local:cohere" => Some(Self::Cohere),
            "local:qwen17" | "local-qwen3-asr-1.7b-sentence-q5" => Some(Self::Qwen17),
            "local:cohere-nano" => Some(Self::CohereNano),
            "local:qwen06" | "local-qwen3-asr-0.6b-sentence-q5" => Some(Self::Qwen06),
            _ => None,
        }
    }
    pub fn built_in_punctuation(self) -> bool {
        matches!(
            self,
            Self::Cohere | Self::Qwen17 | Self::CohereNano | Self::Qwen06
        )
    }
    pub fn title(self, usage: Recognition) -> &'static str {
        match self {
            Self::Paraformer => "Paraformer Online",
            Self::Cohere if usage.uses_file_audio() => "Cohere Transcribe 2 文件识别",
            Self::Cohere => "Cohere Transcribe 2 整句",
            Self::Qwen17 if usage.uses_file_audio() => "Qwen3-ASR-1.7B 文件识别",
            Self::Qwen17 => "Qwen3-ASR-1.7B 整句",
            Self::CohereNano if usage.uses_file_audio() => "Cohere Transcribe 2 Nano 文件识别",
            Self::CohereNano => "Cohere Transcribe 2 Nano 整句",
            Self::Qwen06 if usage.uses_file_audio() => "Qwen3-ASR-0.6B 文件识别",
            Self::Qwen06 => "Qwen3-ASR-0.6B 整句",
            Self::FunAsr if usage.uses_file_audio() => "Fun-ASR-Nano CTC 文件识别 INT8（无标点）",
            Self::FunAsr => "Fun-ASR-Nano CTC 整句 INT8（无标点）",
            Self::SenseVoice if usage.uses_file_audio() => "SenseVoice Small 文件识别 INT8",
            Self::SenseVoice => "SenseVoice Small 整句 INT8",
        }
    }
}
impl Preferences {
    pub fn select_local_asr(&mut self, usage: Recognition, model: SpeechModel) {
        self.selection.online_asr.remove(&usage);
        self.selection.extra_local_asr.remove(&usage);
        self.selection.recognition.insert(usage, model);
    }
    pub fn select_extra_local_asr(&mut self, usage: Recognition, pack_id: String) {
        self.selection.online_asr.remove(&usage);
        self.selection.extra_local_asr.insert(usage, pack_id);
    }
    pub fn extra_local_polish_key(task: Option<crate::engine::Task>) -> &'static str {
        match task {
            None => crate::services::DICTATION_POLISH,
            Some(t) => t.usage(),
        }
    }
    pub fn extra_local_polish_for(&self, task: Option<crate::engine::Task>) -> Option<&str> {
        let key = Self::extra_local_polish_key(task);
        if let Some(id) = self
            .selection
            .extra_local_polish
            .get(key)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            return Some(id);
        }
        // 其他用途已显式选定内置本地模型时，不回退到「语音输入整理」的扩展本地模型，避免劫持用户选择。
        if task.is_some() && self.selection.assistant_models.contains_key(key) {
            return None;
        }
        task.and_then(|_| {
            self.selection
                .extra_local_polish
                .get(crate::services::DICTATION_POLISH)
                .map(String::as_str)
                .filter(|s| !s.trim().is_empty())
        })
    }
    pub fn speech_model(&self, usage: Recognition) -> SpeechModel {
        self.selection
            .recognition
            .get(&usage)
            .copied()
            .unwrap_or_default()
    }
    /// 当前「文件」识别所选模型是否支持逐字/词级对齐时间戳（统一覆盖云端 ASR、扩展本地模型包与内置本地模型）。
    #[cfg(any(windows, target_os = "macos"))]
    pub fn file_asr_supports_word_timing(&self) -> bool {
        match self.online_asr(Recognition::File) {
            Ok(Some(m)) => return m.supports_alignment_timestamps,
            Err(_) => return false,
            Ok(None) => {}
        }
        if let Some(extra_id) = self
            .selection
            .extra_local_asr
            .get(&Recognition::File)
            .map(String::as_str)
            .filter(|id| !id.trim().is_empty())
        {
            return crate::packs::find_installed_extra_pack(extra_id)
                .filter(|extra| extra.kind() == crate::packs::ExtraPackKind::Asr)
                .is_some_and(|extra| extra.manifest.word_timing());
        }
        crate::packs::Pack::Speech(self.speech_model(Recognition::File))
            .manifest()
            .word_timing()
    }
    pub fn upgrade_subtitle_filter(&mut self, has_config: bool) {
        if !has_config && (self.filter_captions || !self.filtered_words.trim().is_empty()) {
            self.subtitle_filter.enabled = self.filter_captions;
            self.subtitle_filter.rules = self
                .filtered_words
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .enumerate()
                .map(|(i, word)| LocalRule {
                    id: format!("sf-legacy-{i}"),
                    enabled: true,
                    mode: "find".into(),
                    find: word.to_owned(),
                    flags: "gi".into(),
                    ..Default::default()
                })
                .collect();
        }
        self.filter_captions = false;
        self.filtered_words.clear();
        self.subtitle_filter =
            local_rules_schema::sanitize_subtitle_filter_config(std::mem::take(&mut self.subtitle_filter));
    }
    pub fn upgrade_hotwords(&mut self, has_hotwords: bool) {
        if !has_hotwords && self.hotwords.is_empty() && !self.vocabulary.trim().is_empty() {
            self.hotwords = self
                .vocabulary
                .split(['\n', '，', ',', '、'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Hotword::new)
                .collect();
        }
        self.vocabulary.clear();
        self.hotwords = normalize_hotwords(std::mem::take(&mut self.hotwords));
        if self.context.chars().count() > MAX_CONTEXT_TEMPLATE_CHARS {
            self.context = self.context.chars().take(MAX_CONTEXT_TEMPLATE_CHARS).collect();
        }
        self.bailian_vocab_ids
            .retain(|k, v| !k.trim().is_empty() && !v.trim().is_empty());
        self.bailian_vocab_workspace = self.bailian_vocab_workspace.trim().to_owned();
    }
    pub fn bailian_workspace_id(&self) -> Option<&str> {
        self.bailian_workspace_id_for("bailian")
    }
    pub fn clear_bailian_vocab_binding(&mut self) {
        self.bailian_vocab_ids.clear();
        self.bailian_vocab_workspace = self.bailian_workspace_id().unwrap_or_default().to_owned();
    }
    #[cfg(any(windows, target_os = "macos"))]
    pub fn effective_bailian_vocab_ids(&self) -> std::collections::BTreeMap<String, String> {
        if self.bailian_vocab_workspace != self.bailian_workspace_id().unwrap_or_default() {
            return std::collections::BTreeMap::new();
        }
        crate::identity::filter_bailian_vocab_ids(&self.bailian_vocab_ids)
    }
    pub fn normalize_transcription(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.transcription_language_hints.retain(|code| {
            matches!(code.as_str(), "zh" | "en" | "ja") && seen.insert(code.clone())
        });
        self.speaker_count = self.speaker_count.filter(|n| (2..=100).contains(n));
    }
    pub fn normalize_settings_ext(&mut self) {
        if !matches!(
            self.ui_locale.as_str(),
            "system" | "zh-Hans" | "zh-Hant" | "en"
        ) {
            self.ui_locale = "system".into();
        }
        self.orb.size = self
            .orb
            .size
            .clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX);
        self.orb.size_v2 = true;
        self.orb.opacity = self.orb.opacity.clamp(40, 100);
        self.orb.glass_tint = self.orb.glass_tint.clamp(0, 40);
        self.orb.glass_border = self.orb.glass_border.clamp(0, 30);
        self.mouse_gesture.normalize();
        self.silence.normalize();
        self.updater.normalize();
    }
    pub fn upgrade_profiles(&mut self) {
        self.profiles.truncate(MAX_DICTATION_PROFILES);
        let mut seen_ids = std::collections::HashSet::new();
        let mut seen_shortcuts = std::collections::HashSet::new();
        let mut shortcut_count = 0usize;
        for (idx, profile) in self.profiles.iter_mut().enumerate() {
            let legacy = profile.id.trim().is_empty()
                && (profile.polish.is_some()
                    || profile.rules.is_some()
                    || profile.paste.is_some()
                    || profile.level.is_some()
                    || profile.context.is_some());
            if legacy {
                if profile.inject_paste.is_none() {
                    profile.inject_paste = profile.paste;
                }
                if profile.polish_level.is_none() {
                    profile.polish_level = profile.level.map(|v| v.min(2));
                }
                if profile.processing_mode == ProfileProcessingMode::Inherit {
                    profile.processing_mode = match (
                        profile.polish.unwrap_or(false),
                        profile.rules.unwrap_or(false),
                    ) {
                        (true, true) => ProfileProcessingMode::SmartAndLocal,
                        (true, false) => ProfileProcessingMode::SmartOnly,
                        (false, true) => ProfileProcessingMode::LocalOnly,
                        (false, false) => ProfileProcessingMode::Raw,
                    };
                }
                if profile.context_note.is_none()
                    && let Some(ctx) = profile.context.as_deref()
                {
                    let trimmed = ctx.trim();
                    if !trimmed.is_empty() {
                        profile.context_note =
                            Some(trimmed.chars().take(MAX_PROFILE_CONTEXT_NOTE_CHARS).collect());
                    }
                }
                if !profile.has_trigger() {
                    profile.enabled = false;
                }
            }
            profile.paste = None;
            profile.polish = None;
            profile.level = None;
            profile.app_levels = None;
            profile.digits = None;
            profile.rules = None;
            profile.context = None;

            profile.id = profile.id.trim().to_owned();
            if profile.id.is_empty() || !seen_ids.insert(profile.id.clone()) {
                let id = format!("profile-{}", idx + 1);
                let unique = if seen_ids.contains(&id) {
                    uuid::Uuid::new_v4().to_string()
                } else {
                    id
                };
                seen_ids.insert(unique.clone());
                profile.id = unique;
            }
            profile.name = profile.name.trim().chars().take(80).collect();
            let mut seen_matchers = std::collections::HashSet::new();
            let mut clean_matchers = Vec::new();
            for m in &profile.matchers {
                let t = m.trim();
                if t.is_empty() || clean_matchers.len() >= MAX_PROFILE_MATCHERS {
                    continue;
                }
                if seen_matchers.insert(t.to_ascii_lowercase()) {
                    clean_matchers.push(t.to_owned());
                }
            }
            profile.matchers = clean_matchers;
            profile.shortcut_key = profile.shortcut_key.trim().to_ascii_lowercase();
            if !profile.shortcut_key.is_empty() {
                let dedup_key = format!(
                    "{}:{}",
                    profile.shortcut_key,
                    if profile.shortcut_hold { "hold" } else { "tap" }
                );
                if shortcut_count >= MAX_DICTATION_SHORTCUT_PROFILES
                    || !seen_shortcuts.insert(dedup_key)
                {
                    profile.shortcut_key.clear();
                    profile.shortcut_hold = false;
                } else {
                    shortcut_count += 1;
                }
            } else {
                profile.shortcut_hold = false;
            }
            profile.asr_model = profile
                .asr_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            profile.llm_route = profile
                .llm_route
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            profile.screen_context_approved_service = if profile.screen_context == Some(true)
                || (profile.screen_context.is_none() && profile.llm_route.is_some())
            {
                profile
                    .screen_context_approved_service
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .filter(|approved| {
                        profile.screen_context == Some(true)
                            || profile.llm_route.as_deref() == Some(*approved)
                    })
                    .map(str::to_owned)
            } else {
                None
            };
            profile.context_note = profile
                .context_note
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(MAX_PROFILE_CONTEXT_NOTE_CHARS).collect());
            profile.polish_level = profile.polish_level.map(|v| v.min(2));
            profile.smart_template_id = profile
                .smart_template_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            profile.polish_min_chars = profile
                .polish_min_chars
                .map(|v| v.min(Self::MAX_POLISH_MIN));
        }
    }
    /// 按「专属快捷键 > 前台软件匹配（自上而下）> 全局默认」解析本次听写命中的方案。
    pub fn select_dictation_profile(
        &self,
        shortcut_profile_id: Option<&str>,
        app_name: Option<&str>,
    ) -> Option<&Profile> {
        let names: Vec<&str> = app_name.into_iter().collect();
        self.select_dictation_profile_any(shortcut_profile_id, &names)
    }
    /// 同时匹配多个应用身份候选（如 macOS 中文化 `app_name` + 英文 `process_name`）。
    pub fn select_dictation_profile_any(
        &self,
        shortcut_profile_id: Option<&str>,
        app_names: &[&str],
    ) -> Option<&Profile> {
        if let Some(id) = shortcut_profile_id {
            return self.profiles.iter().find(|p| p.enabled && p.id == id);
        }
        if app_names.is_empty() {
            return None;
        }
        self.profiles
            .iter()
            .find(|p| p.enabled && p.matches_app_any(app_names))
    }
    /// 将命中方案的覆写项应用到本次任务的配置副本中（未覆写项保持全局设置，绝不绕过在线读屏授权）。
    #[cfg(any(windows, target_os = "macos"))]
    pub fn apply_dictation_profile(&mut self, profile: &Profile) {
        if let Some(asr) = profile.asr_model.as_deref() {
            if let Some(local) = SpeechModel::from_key(asr) {
                if self.execution != ExecutionMode::Cloud {
                    self.select_local_asr(Recognition::Dictation, local);
                }
            } else if crate::packs::find_installed_extra_pack(asr)
                .is_some_and(|e| e.kind() == crate::packs::ExtraPackKind::Asr)
            {
                if self.execution != ExecutionMode::Cloud {
                    self.select_extra_local_asr(Recognition::Dictation, asr.to_owned());
                }
            } else if crate::engine::cloud::is_apple_speech_id(asr) {
                if self.execution != ExecutionMode::Cloud
                    && crate::engine::cloud::models()
                        .find(|m| m.id == asr)
                        .is_some_and(|m| self.offers_asr(m, Recognition::Dictation))
                {
                    self.selection.extra_local_asr.remove(&Recognition::Dictation);
                    self.selection
                        .online_asr
                        .insert(Recognition::Dictation, asr.to_owned());
                }
            } else if self.execution != ExecutionMode::Local
                && (crate::engine::cloud::models()
                    .find(|m| m.id == asr)
                    .is_some_and(|m| self.offers_asr(m, Recognition::Dictation))
                    || self
                        .custom_asr_choices(Recognition::Dictation)
                        .into_iter()
                        .any(|c| c.id == asr)
                    || self
                        .plugin_choices(Some(Recognition::Dictation))
                        .any(|p| p.id == asr))
            {
                self.selection.extra_local_asr.remove(&Recognition::Dictation);
                self.selection
                    .online_asr
                    .insert(Recognition::Dictation, asr.to_owned());
            }
        }
        let global_context_enabled = self.context_enabled();
        if let Some(route) = profile.llm_route.as_deref() {
            if let Some(local) = Polish::from_key(route) {
                if self.execution != ExecutionMode::Cloud {
                    self.selection.local_polish = local;
                    self.selection
                        .extra_local_polish
                        .remove(crate::services::DICTATION_POLISH);
                    self.selection
                        .routes
                        .remove(crate::services::DICTATION_POLISH);
                }
            } else if crate::packs::find_installed_extra_pack(route)
                .is_some_and(|e| e.kind() == crate::packs::ExtraPackKind::Polish)
            {
                if self.execution != ExecutionMode::Cloud {
                    self.selection
                        .extra_local_polish
                        .insert(crate::services::DICTATION_POLISH.into(), route.to_owned());
                    self.selection
                        .routes
                        .remove(crate::services::DICTATION_POLISH);
                }
            } else if self.execution != ExecutionMode::Local
                && self.services.iter().any(|s| s.id == route)
            {
                self.selection
                    .extra_local_polish
                    .remove(crate::services::DICTATION_POLISH);
                self.selection
                    .routes
                    .insert(crate::services::DICTATION_POLISH.into(), route.to_owned());
            }
        }
        match profile.processing_mode {
            ProfileProcessingMode::Inherit => {}
            ProfileProcessingMode::Raw => {
                self.polish = false;
                self.rules = false;
            }
            ProfileProcessingMode::LocalOnly => {
                self.polish = false;
                self.rules = true;
            }
            ProfileProcessingMode::SmartOnly => {
                self.polish = true;
                self.rules = false;
            }
            ProfileProcessingMode::SmartAndLocal => {
                self.polish = true;
                self.rules = true;
            }
        }
        if let Some(level) = profile.polish_level {
            self.level = level.min(2);
            self.app_levels = None;
        }
        if let Some(tid) = profile.smart_template_id.as_deref()
            && let Some(pos) = self
                .polish_templates
                .items
                .iter()
                .position(|t| t.id == tid)
        {
            self.polish_templates.active = pos;
        }
        if let Some(min_chars) = profile.polish_min_chars {
            self.polish_min_chars = min_chars.min(Self::MAX_POLISH_MIN);
        }
        if let Some(auto_intent) = profile.auto_intent {
            self.auto_intent = auto_intent;
        }
        if let Some(paste) = profile.inject_paste {
            self.paste = paste;
        }
        match profile.screen_context {
            Some(false) => {
                self.clear_context_access();
                self.force_allow_blocked_context = false;
            }
            Some(true) => {
                if let Some(service) = self.dictation_service().cloned() {
                    let online_authorized = self.context_online_notice_dismissed
                        || matches!(
                            &self.read_context,
                            crate::context::Permission::Online(approved) if approved.same_target(&service)
                        )
                        || profile.screen_context_approved_service.as_deref()
                            == Some(service.id.as_str());
                    if online_authorized {
                        self.force_allow_blocked_context = true;
                        self.read_context = crate::context::Permission::Online(service);
                    } else {
                        self.clear_context_access();
                        self.force_allow_blocked_context = false;
                    }
                } else if self.execution != ExecutionMode::Cloud && self.dictation_route().is_none()
                {
                    self.force_allow_blocked_context = true;
                    self.read_context = crate::context::Permission::WindowLocal;
                } else {
                    self.clear_context_access();
                    self.force_allow_blocked_context = false;
                }
            }
            None => {
                if global_context_enabled {
                    if let Some(service) = self.dictation_service().cloned() {
                        let online_authorized = self.context_online_notice_dismissed
                            || matches!(
                                &self.read_context,
                                crate::context::Permission::Online(approved) if approved.same_target(&service)
                            )
                            || profile.screen_context_approved_service.as_deref()
                                == Some(service.id.as_str());
                        if online_authorized {
                            self.read_context = crate::context::Permission::Online(service);
                        } else {
                            self.clear_context_access();
                        }
                    } else if self.execution != ExecutionMode::Cloud
                        && self.dictation_route().is_none()
                    {
                        self.read_context = crate::context::Permission::WindowLocal;
                    } else {
                        self.clear_context_access();
                    }
                }
            }
        }
        match profile.redaction {
            Some(true) => self.allow_unredacted = false,
            Some(false) => {
                self.allow_unredacted = true;
            }
            None => {}
        }
        if let Some(note) = profile.context_note.as_deref()
            && !note.trim().is_empty()
        {
            self.active_profile_context_note = Some(note.trim().to_owned());
        }
    }
    pub fn render_smart_context(&self) -> String {
        let base = self.render_context_preview();
        let Some(note) = self
            .active_profile_context_note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return base;
        };
        if base.is_empty() {
            note.to_owned()
        } else {
            format!("{base}\n{note}")
        }
    }
    pub fn hotword_terms(&self) -> Vec<String> {
        if !self.hotwords.is_empty() {
            return self
                .hotwords
                .iter()
                .map(|h| h.text.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
        }
        self.vocabulary
            .split(['\n', '，', ',', '、'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }
    pub fn render_context_preview(&self) -> String {
        if self.context.trim().is_empty() {
            return String::new();
        }
        let mut seen = std::collections::HashSet::new();
        let mut merged = Vec::new();
        for term in self
            .hotword_terms()
            .into_iter()
            .chain(crate::snippets::collect_hotwords(
                &self.snippets,
                self.snippets_enabled,
            ))
        {
            if merged.len() >= MAX_HOTWORDS {
                break;
            }
            if seen.insert(term.to_lowercase()) {
                merged.push(term);
            }
        }
        let terms = merged.join(" ");
        let replaced = self.context.replace(HOTWORDS_PLACEHOLDER, &terms);
        replaced.trim().chars().take(MAX_CONTEXT_CHARS).collect()
    }
    pub fn set_all_levels(&mut self, level: usize) {
        self.level = level;
        self.app_levels = Some([level; 2]);
    }

    pub const DEFAULT_POLISH_MIN: u32 = 140;
    pub const MAX_POLISH_MIN: u32 = 10_000;

    pub fn should_polish(&self, raw: &str) -> bool {
        let text = raw.trim();
        self.polish && !text.is_empty() && text.chars().count() >= self.polish_min_chars as usize
    }
    pub fn match_snippet<'a>(&'a self, raw: &str) -> Option<crate::snippets::MatchHit<'a>> {
        self.match_snippet_with_itn(raw, true)
    }
    pub fn match_snippet_with_itn<'a>(
        &'a self,
        raw: &str,
        allow_itn_fallback: bool,
    ) -> Option<crate::snippets::MatchHit<'a>> {
        if !self.snippets_enabled {
            return None;
        }
        crate::snippets::match_voice(raw, &self.snippets, self.snippets_homophone_match).or_else(
            || {
                if !allow_itn_fallback || !self.digits {
                    return None;
                }
                let converted = itn::apply_chinese_itn(raw);
                (converted != raw).then(|| {
                    crate::snippets::match_voice(
                        &converted,
                        &self.snippets,
                        self.snippets_homophone_match,
                    )
                })?
            },
        )
    }
    pub fn snippet(&self, raw: &str) -> Option<String> {
        self.snippet_with_itn(raw, true)
    }
    pub fn snippet_with_itn(&self, raw: &str, allow_itn_fallback: bool) -> Option<String> {
        let hit = self.match_snippet_with_itn(raw, allow_itn_fallback)?;
        Some(crate::snippets::render_content(&hit.snippet.content))
    }
    /// 中文数字规范化（ITN）：与主分支一致，仅用于本地 ASR 识别完成后、进入智能润色和规则之前。
    pub fn apply_local_itn(&self, raw: &str) -> String {
        if self.digits {
            itn::apply_chinese_itn(raw)
        } else {
            raw.to_owned()
        }
    }
    pub fn process(&self, raw: &str) -> Result<String, String> {
        if !self.rules {
            return Ok(raw.to_owned());
        }
        let text = raw;
        self.apply_rules(&text)
    }
    pub fn apply_rules(&self, text: &str) -> Result<String, String> {
        if self.substitutions.trim().is_empty() {
            return apply_local_rules(text, &self.rule_table, &ApplyOptions::dictation());
        }
        apply_local_rules(text, &self.text_rules()?, &ApplyOptions::dictation())
    }
    pub(crate) fn text_rules(&self)->Result<Vec<LocalRule>,String>{
        let mut rules = Vec::new();
        for (i, line) in self.substitutions.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let invalid = || format!("第 {} 行需要填写查找内容和 →", i + 1);
            let (from, to) = line.split_once('→').ok_or_else(invalid)?;
            let from = from.trim();
            if from.is_empty() {
                return Err(invalid());
            }
            let mut rule = LocalRule {
                id: i.to_string(),
                replacement: to.trim().to_owned(),
                ..Default::default()
            };
            if let Some(pattern) = from.strip_prefix("正则:") {
                if pattern.is_empty() {
                    return Err(invalid());
                }
                rule.mode = "regex".into();
                rule.pattern = pattern.to_owned();
                let mut chars = pattern.chars();
                let head: String = chars.by_ref().take(24).collect();
                rule.name = if chars.next().is_some() {
                    format!("{head}…")
                } else {
                    head
                };
            } else {
                rule.mode = "find".into();
                rule.find = from.to_owned();
            }
            validate_local_rule(&rule).map_err(|e| format!("第 {} 行　{e}", i + 1))?;
            rules.push(rule);
        }
        Ok(rules)
    }
}

pub fn caption_text(
    text: &str,
    filter: &local_rules_schema::SubtitleFilterConfig,
    original: bool,
    partial: bool,
) -> Result<String, String> {
    if !filter.enabled || filter.rules.is_empty() {
        return Ok(text.to_owned());
    }
    if (original && !filter.filter_original) || (!original && !filter.filter_translation) {
        return Ok(text.to_owned());
    }
    apply_local_rules(
        text,
        &filter.rules,
        &ApplyOptions::subtitle_filter(
            &filter.mask_mode,
            &filter.custom_mask,
            partial,
            filter.holdback_enabled,
        ),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Dictation,
    Captions,
    Transcript,
    Assistant,
    Models,
    Lexicon,
    History,
    Settings,
    Developer,
}

impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Self::Dictation => "语音输入",
            Self::Captions => "字幕工具",
            Self::Transcript => "录音转写",
            Self::Assistant => "智能助手",
            Self::Models => "模型与服务",
            Self::Lexicon => "个人词库",
            Self::History => "历史记录",
            Self::Settings => "设置",
            Self::Developer => "开发者",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Layout {
    Single,
    #[default]
    Split,
    Pro,
}

impl Layout {
    pub fn resolve(self, width: f32, preferred: bool, desktop: bool) -> Self {
        if !desktop || width < 720.0 {
            Self::Single
        } else if preferred && (width >= 800.0 || self == Self::Pro) {
            Self::Pro
        } else {
            Self::Split
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Cue {
    pub start: u64,
    pub end: u64,
    pub text: String,
    pub speaker: Option<String>,
}

pub fn speaker_keys(cues: &[Cue]) -> Vec<String> {
    let mut keys = Vec::new();
    for cue in cues {
        if let Some(key) = cue.speaker.as_deref().map(str::trim).filter(|v| !v.is_empty())
            && !keys.iter().any(|existing| existing == key)
        {
            keys.push(key.to_owned());
        }
    }
    keys
}

pub fn speaker_label(
    key: &str,
    names: &std::collections::BTreeMap<String, String>,
) -> String {
    names
        .get(key)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("说话人 {key}"))
}

pub fn merge_same_speaker_cues(cues: Vec<Cue>) -> Vec<Cue> {
    let mut merged: Vec<Cue> = Vec::with_capacity(cues.len());
    for cue in cues {
        let should_merge = merged.last().is_some_and(|prev| {
            prev.speaker == cue.speaker
                && cue.start.saturating_sub(prev.end) < 3_000
                && prev.text.chars().count() + cue.text.chars().count() < 180
        });
        if should_merge
            && let Some(prev) = merged.last_mut()
        {
            let needs_space = prev.text.chars().last().is_some_and(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']')
            }) && cue
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '(' | '[' | '"'));
            if needs_space {
                prev.text.push(' ');
            }
            prev.text.push_str(&cue.text);
            prev.end = prev.end.max(cue.end);
        } else {
            merged.push(cue);
        }
    }
    merged
}

pub fn transcript_plain_with_speakers(
    cues: &[Cue],
    edited: &str,
    names: &std::collections::BTreeMap<String, String>,
) -> String {
    if speaker_keys(cues).is_empty() {
        return edited.to_owned();
    }
    let Ok(track) = edited_track(cues, edited) else {
        return edited.to_owned();
    };
    merge_same_speaker_cues(track)
        .iter()
        .map(|cue| {
            let body = cue.text.replace('\u{2028}', "\n");
            match cue.speaker.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                Some(key) => format!("{}：{body}", speaker_label(key, names)),
                None => body,
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

// 与转写页的 KNOWN_TERM_CASING 对齐，热词可以覆盖默认拼写。
impl Preferences {
    pub fn line_width(&self) -> i32 {
        self.caption_width.unwrap_or(22).clamp(12, 32)
    }
    pub fn typography(&self) -> Typography {
        let mut fmt = Typography::from_terms(self.hotword_terms());
        fmt.keep_punctuation = self.keep_caption_punctuation;
        fmt
    }
}

pub struct Typography {
    keep_punctuation: bool,
    words: std::collections::HashMap<String, String>,
    phrases: Vec<String>,
}
impl Typography {
    pub fn new(vocabulary: &str) -> Self {
        Self::from_terms(
            vocabulary
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        )
    }
    pub fn from_terms(terms: impl IntoIterator<Item = String>) -> Self {
        let mut words = std::collections::HashMap::new();
        for word in [
            "App",
            "Apps",
            "UI",
            "UX",
            "AI",
            "API",
            "APIs",
            "SDK",
            "IDE",
            "CLI",
            "iOS",
            "macOS",
            "iPhone",
            "iPad",
            "ChatGPT",
            "OpenAI",
            "Codex",
            "Claude",
            "Cursor",
            "GitHub",
            "GitLab",
            "Xcode",
            "Docker",
            "FFmpeg",
            "Figma",
            "TypeScript",
            "JavaScript",
            "Python",
            "Rust",
            "Tauri",
            "React",
            "Vue",
            "Next.js",
            "Node.js",
            "DeepSeek",
            "Qwen",
            "Gemini",
            "vivo",
            "OPPO",
            "Huawei",
            "Xiaomi",
            "SRT",
            "VTT",
            "LRC",
            "PDF",
            "Spec",
            "MCP",
            "LLM",
            "OCR",
            "ASR",
            "GPU",
            "CPU",
            "URL",
            "HTTP",
            "HTTPS",
            "JSON",
            "HTML",
            "CSS",
            "SQL",
            "PPT",
            "Excel",
            "Word",
            "WeChat",
            "Mac",
            "Windows",
            "Linux",
            "Android",
            "OK",
        ] {
            words.insert(word.to_ascii_lowercase(), word.to_owned());
        }
        for (key, name) in [
            ("vscode", "VS Code"),
            ("vs code", "VS Code"),
            ("nodejs", "Node.js"),
            ("nextjs", "Next.js"),
        ] {
            words.insert(key.into(), name.into());
        }
        for word in terms {
            let word = word.trim();
            if word.bytes().any(|b| b.is_ascii_alphabetic()) {
                words.insert(word.to_ascii_lowercase(), word.to_owned());
            }
        }

        let mut phrases: Vec<_> = words
            .iter()
            .filter(|(key, _)| key.contains(' '))
            .map(|(_, name)| name.clone())
            .collect();
        phrases.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self {
            words,
            phrases,
            keep_punctuation: false,
        }
    }
    pub(super) fn trim<'a>(&self, text: &'a str) -> &'a str {
        if self.keep_punctuation {
            return text;
        }
        let trimmed = text
            .trim_end_matches(['，', ',', '。', '．', '、', '；', ';'])
            .trim_end();
        if trimmed.is_empty() { text } else { trimmed }
    }
    pub fn format(&self, text: &str) -> String {
        let cjk = |c| matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}');
        let mut spaced = String::new();
        let mut prev = ' ';
        for c in text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
        {
            if cjk(prev) && c.is_ascii_alphanumeric() || prev.is_ascii_alphanumeric() && cjk(c) {
                spaced.push(' ')
            }
            spaced.push(c);
            prev = c;
        }
        let mut rest = self.trim(&spaced);
        let mut result = String::new();
        let mut boundary = true;
        while let Some(c) = rest.chars().next() {
            let mut len = c.len_utf8();
            let mut token = &rest[..len];
            if boundary
                && let Some(phrase) = self.phrases.iter().find(|s| {
                    rest.get(..s.len())
                        .is_some_and(|part| part.eq_ignore_ascii_case(s))
                        && !rest
                            .as_bytes()
                            .get(s.len())
                            .is_some_and(u8::is_ascii_alphanumeric)
                })
            {
                len = phrase.len();
                token = phrase;
            } else if boundary && c.is_ascii_alphabetic() {
                len = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
                    .count();
                len = rest[..len].trim_end_matches('.').len();
                let word = &rest[..len];
                token = self
                    .words
                    .get(&word.to_ascii_lowercase())
                    .map_or(word, String::as_str);
            }
            result.push_str(token);
            boundary = !rest.as_bytes()[len - 1].is_ascii_alphanumeric();
            rest = &rest[len..];
        }
        result
    }
}

pub fn parse_subtitles(input: &str) -> Result<Vec<Cue>, String> {
    fn stamp(value: &str) -> Option<u64> {
        let (clock, frac) = value.split_once([',', '.'])?;
        if !(1..=3).contains(&frac.len()) {
            return None;
        }
        let mut fields = clock.rsplit(':');
        let sec = fields.next()?.parse::<u64>().ok()?;
        let min = fields.next()?.parse::<u64>().ok()?;
        let hour = fields.next().unwrap_or("0").parse::<u64>().ok()?;
        if sec >= 60 || min >= 60 || hour > 99 || fields.next().is_some() {
            return None;
        }
        Some(
            ((hour * 60 + min) * 60 + sec) * 1000
                + frac.parse::<u64>().ok()? * 10u64.pow(3 - frac.len() as u32),
        )
    }
    let normalized = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    fn parse_block(block: &str) -> Option<Cue> {
        let mut lines = block.trim().lines().map(str::trim);
        let first = lines.next()?;
        let time = if first.contains("-->") {
            first
        } else {
            lines.next()?
        };
        let (start, end) = time.split_once("-->")?;
        let start = stamp(start.trim())?;
        let end = stamp(end.split_whitespace().next()?)?;
        if end <= start {
            return None;
        }
        // 编辑器用换行分隔条目，条目内换行保留为 Unicode 行分隔符。
        let text = lines.collect::<Vec<_>>().join("\u{2028}");
        (!text.is_empty() && !text.contains("-->")).then_some(Cue {
            start,
            end,
            text,
            speaker: None,
        })
    }
    let mut cues = Vec::new();
    for (i, block) in normalized.split("\n\n").map(str::trim).enumerate() {
        if block.is_empty() {
            continue;
        }
        if !block.contains("-->")
            && matches!(
                block.split_whitespace().next(),
                Some("WEBVTT" | "NOTE" | "REGION" | "STYLE")
            )
        {
            continue;
        }
        cues.push(
            parse_block(block)
                .ok_or_else(|| format!("第 {} 个字幕块格式错误，未导入文件", i + 1))?,
        );
    }
    if cues.is_empty() {
        return Err("未在该文件中解析出有效字幕条目，请确认是标准 SRT 或 VTT 格式".into());
    }
    Ok(cues)
}

#[path = "subtitle_lines.rs"]
pub(crate) mod subtitle_lines;
#[path = "../../src-tauri/src/text_align/mod.rs"]
mod text_align;

// 统一限制整轨的位移，避免逐条截断使相邻的短字幕互相覆盖。
pub fn shift_track(cues: &mut [Cue], ms: i64) -> i64 {
    let delta = cues.iter().fold(ms, |n, cue| {
        n.clamp(-(cue.start as i64), 359999999 - cue.end as i64)
    });
    for cue in cues {
        cue.start = cue.start.saturating_add_signed(delta);
        cue.end = cue.end.saturating_add_signed(delta);
    }
    delta
}

pub fn edited_track(track: &[Cue], edited: &str) -> Result<Vec<Cue>, String> {
    let lines: Vec<_> = edited.lines().collect();
    if lines.len() != track.len() || track.is_empty() || lines.iter().any(|v| v.trim().is_empty()) {
        return Err("请保留每个识别片段一行，或导出纯文本".into());
    }
    Ok(track
        .iter()
        .zip(lines)
        .map(|(cue, line)| Cue {
            start: cue.start,
            end: cue.end,
            text: line.into(),
            speaker: cue.speaker.clone(),
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    Save,
    Split { caret: u32, playhead: u64 },
    Join,
    Delete,
}

/// NSH 的光标索引使用 UTF-16，Rust 字符串切片使用字节位置。
fn split_caption(
    text: &str,
    start: u64,
    end: u64,
    caret: u32,
    playhead: u64,
) -> Result<(&str, &str, u64), String> {
    let span = end - start;
    let margin = 100.min(span / 2);
    let at_head = playhead > start + 100 && playhead + 100 < end;
    let at = if at_head {
        (playhead - start) as f64 / span as f64
    } else {
        0.5
    };
    let total = text.encode_utf16().count() as f64;
    let mut units = 0;
    let mut best = None;
    let mut fallback = None;
    let mut score = f64::INFINITY;
    let mut exact = None;
    for (byte, ch) in text.char_indices() {
        if byte != 0 {
            let left = &text[..byte];
            if units == caret {
                exact = Some(byte);
                break;
            }
            let distance = (units as f64 / total - at).abs();
            if fallback.is_none_or(|(_, d)| distance < d) {
                fallback = Some((byte, distance));
            }
            if !left.ends_with(|c: char| c.is_ascii_alphanumeric()) || !ch.is_ascii_alphanumeric() {
                let cost = distance
                    - if ch == '\n' {
                        1.
                    } else if left
                        .ends_with(['。', '，', '！', '？', '；', ',', '.', '!', '?', ';'])
                    {
                        0.1
                    } else {
                        0.
                    };
                if cost < score {
                    best = Some(byte);
                    score = cost;
                }
            }
        }
        units += ch.len_utf16() as u32;
    }
    let byte = exact
        .or(best)
        .or_else(|| fallback.map(|(idx, _)| idx))
        .ok_or("当前字幕过短，无法拆分")?;
    let (left, right) = text.split_at(byte);
    let first = left.trim();
    let rest = right.trim();
    let mid = if exact.is_none() && at_head {
        playhead
    } else {
        let n = first.encode_utf16().count() as u64;
        let k = n + rest.encode_utf16().count() as u64;
        start + (span * n + k / 2) / k
    };
    Ok((first, rest, mid.clamp(start + margin, end - margin)))
}

pub fn close_gaps(track: &mut [Cue], threshold: u64) {
    for i in 1..track.len() {
        let gap = track[i].start.saturating_sub(track[i - 1].end);
        if gap > 0 && gap < threshold {
            track[i - 1].end = track[i].start;
        }
    }
}

pub fn insert_cue(
    mut track: Vec<Cue>,
    i: usize,
    start: &str,
    end: &str,
    value: &str,
) -> Result<Vec<Cue>, String> {
    let (Ok(a), Ok(b)) = (start.trim().parse::<u64>(), end.trim().parse::<u64>()) else {
        return Err("时间应为整数毫秒".into());
    };
    let text = value
        .trim()
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}'], "\n");
    if text.is_empty() {
        return Err("字幕不能为空".into());
    }
    if a >= b
        || b >= 360_000_000
        || (i > 0 && a < track[i - 1].end)
        || (i + 1 < track.len() && b > track[i + 1].start)
    {
        return Err("请检查起止时间及相邻字幕是否重叠".into());
    }
    let speaker = track[i].speaker.clone();
    track[i] = Cue {
        start: a,
        end: b,
        text: text.replace('\n', "\u{2028}"),
        speaker,
    };
    Ok(track)
}

pub fn change_cue(
    mut track: Vec<Cue>,
    i: usize,
    start: &str,
    end: &str,
    value: &str,
    change: Change,
) -> Result<Vec<Cue>, String> {
    let (Ok(a), Ok(b)) = (start.trim().parse::<u64>(), end.trim().parse::<u64>()) else {
        return Err("时间应为整数毫秒".into());
    };
    let text = value
        .trim()
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}'], "\n");
    if text.is_empty() {
        return Err("字幕不能为空".into());
    }
    if a >= b
        || b >= 360000000
        || (i > 0 && a < track[i - 1].end)
        || track.get(i + 1).is_some_and(|c| b > c.start)
    {
        return Err("请检查起止时间及相邻字幕是否重叠".into());
    }
    let speaker = track[i].speaker.clone();
    track[i] = Cue {
        start: a,
        end: b,
        text: text.replace('\n', "\u{2028}"),
        speaker: speaker.clone(),
    };
    match change {
        Change::Save => {}
        Change::Delete => {
            track.remove(i);
        }
        Change::Split { caret, playhead } => {
            if b - a < 2 {
                return Err("时间过短，无法拆分".into());
            }
            let leading = value[..value.len() - value.trim_start().len()]
                .encode_utf16()
                .count() as u32;
            let (first, rest, mid) =
                split_caption(&text, a, b, caret.saturating_sub(leading), playhead)?;
            track[i].end = mid;
            track[i].text = first.replace('\n', "\u{2028}");
            track.insert(
                i + 1,
                Cue {
                    start: mid,
                    end: b,
                    text: rest.replace('\n', "\u{2028}"),
                    speaker,
                },
            );
        }
        Change::Join => {
            if i + 1 == track.len() {
                return Err("没有下一条可合并".into());
            }
            let next = track.remove(i + 1);
            let cue = &mut track[i];
            cue.end = next.end;
            if cue
                .text
                .ends_with(|c: char| c.is_ascii_alphanumeric() || ",.!?;:".contains(c))
                && next.text.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                cue.text.push(' ')
            }
            cue.text.push_str(&next.text);
        }
    }
    Ok(track)
}

pub fn short_clock(ms: u64) -> String {
    let sec = ms / 1000;
    let mmss = format!("{:02}:{:02}", (sec / 60) % 60, sec % 60);
    if sec >= 3600 {
        format!("{}:{mmss}", sec / 3600)
    } else {
        mmss
    }
}

pub fn transcript_text(
    title: &str,
    cues: &[Cue],
    edited: &str,
    markdown: bool,
    timestamps: bool,
    include_speakers: bool,
    speaker_names: &std::collections::BTreeMap<String, String>,
) -> Result<String, String> {
    if edited.trim().is_empty() {
        return Err("请先转写音频".into());
    }
    let mut out = if markdown {
        format!("# {title}\n\n")
    } else {
        String::new()
    };
    let has_speakers = include_speakers && !speaker_keys(cues).is_empty();
    if timestamps || has_speakers {
        let track = merge_same_speaker_cues(edited_track(cues, edited).map_err(|_| {
            match (timestamps, has_speakers) {
                (true, true) => "请保留每个识别片段一行，或取消包含时间戳与说话人",
                (true, false) => "请保留每个识别片段一行，或取消包含时间戳",
                _ => "请保留每个识别片段一行，或取消包含说话人",
            }
        })?);
        for (i, cue) in track.iter().enumerate() {
            if i > 0 {
                out.push_str("\n\n")
            }
            let speaker = has_speakers
                .then(|| cue.speaker.as_deref().map(str::trim).filter(|v| !v.is_empty()))
                .flatten()
                .map(|key| speaker_label(key, speaker_names));
            let at = timestamps.then(|| short_clock(cue.start));
            let body = cue.text.replace('\u{2028}', "\n");
            match (markdown, speaker, at) {
                (true, Some(sp), Some(at)) => out.push_str(&format!("**{sp}** `{at}`\n{body}")),
                (true, Some(sp), None) => out.push_str(&format!("**{sp}**\n{body}")),
                (true, None, Some(at)) => out.push_str(&format!("**[{at}]** {body}")),
                (false, Some(sp), Some(at)) => out.push_str(&format!("{sp} [{at}]：{body}")),
                (false, Some(sp), None) => out.push_str(&format!("{sp}：{body}")),
                (false, None, Some(at)) => out.push_str(&format!("[{at}]：{body}")),
                (_, None, None) => out.push_str(&body),
            }
        }
    } else if !cues.is_empty()
        && let Ok(track) = edited_track(cues, edited)
    {
        let merged = merge_same_speaker_cues(track);
        out.push_str(
            &merged
                .iter()
                .map(|cue| cue.text.replace('\u{2028}', "\n"))
                .collect::<Vec<_>>()
                .join("\n\n"),
        );
    } else {
        out.push_str(
            &edited
                .lines()
                .collect::<Vec<_>>()
                .join("\n\n")
                .replace('\u{2028}', "\n"),
        );
    }
    out.push('\n');
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct AlignMeta {
    pub match_ratio: f32,
    pub interpolated: bool,
    pub asr_replaced: bool,
}

/// 对文件转写/字幕生成的原始句段应用智能排版（先按词级时间戳 DP 分行）与本地规则（后置不清空词级时间戳、安全折叠换行）。
pub fn format_file_cues(
    raw_finals: &[(Cue, Vec<Cue>)],
    page: Page,
    prefs: &Preferences,
) -> Result<Vec<(Cue, Vec<Cue>)>, String> {
    let filter = local_rules_schema::SubtitleFilterConfig::default();
    let typography = (page == Page::Captions && !prefs.disable_caption_format)
        .then(|| prefs.typography());
    let mut out = Vec::with_capacity(raw_finals.len());
    for (cue, words) in raw_finals {
        let formatted = if page == Page::Captions {
            subtitle_lines::format(
                cue.clone(),
                words.clone(),
                &filter,
                typography.as_ref(),
                prefs.line_width(),
            )?
        } else {
            vec![(cue.clone(), words.clone())]
        };
        for (mut c, w) in formatted {
            if prefs.media_rules {
                let applied = prefs.apply_rules(&c.text)?;
                let normalized = if applied.contains(['\n', '\r']) {
                    applied
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    applied
                };
                if normalized.trim().is_empty() {
                    continue;
                }
                c.text = normalized;
            }
            out.push((c, w));
        }
    }
    Ok(out)
}

pub fn align(
    track: &[Cue],
    timing: &[Vec<Cue>],
    text: &str,
    script: &str,
    max_width: i32,
) -> Result<[(Vec<Cue>, Vec<AlignMeta>); 2], String> {
    align_with_typography(track, timing, text, script, max_width, None)
}

pub fn align_with_typography(
    track: &[Cue],
    timing: &[Vec<Cue>],
    text: &str,
    script: &str,
    max_width: i32,
    typography: Option<&Typography>,
) -> Result<[(Vec<Cue>, Vec<AlignMeta>); 2], String> {
    let edited = edited_track(track, text)?;
    let words = edited
        .iter()
        .enumerate()
        .flat_map(|(i, cue)| match timing.get(i) {
            Some(words) if !words.is_empty() && *cue == track[i] => words.as_slice(),
            _ => std::slice::from_ref(cue),
        })
        .flat_map(subtitle_lines::words)
        .collect::<Vec<_>>();
    let lines = script
        .lines()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(String::from)
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err("请先填写文稿".into());
    }
    let output = text_align::align_script(&words, &lines)?;
    let mut exact_pairs: Vec<(Cue, AlignMeta)> = output
        .lines
        .into_iter()
        .map(|v| {
            (
                Cue {
                    start: v.begin_ms,
                    end: v.end_ms,
                    text: v.text,
                    speaker: None,
                },
                AlignMeta {
                    match_ratio: v.match_ratio,
                    interpolated: v.interpolated,
                    asr_replaced: false,
                },
            )
        })
        .collect();
    let mut corrected_pairs: Vec<(Cue, AlignMeta)> = Vec::new();
    for segment in output.optimized_segments {
        match segment {
            text_align::OptimizedSegment::Script {
                text,
                begin_ms,
                end_ms,
                match_ratio,
                ..
            } => {
                corrected_pairs.push((
                    Cue {
                        text,
                        start: begin_ms,
                        end: end_ms,
                        speaker: None,
                    },
                    AlignMeta {
                        match_ratio,
                        interpolated: false,
                        asr_replaced: false,
                    },
                ));
            }
            text_align::OptimizedSegment::Asr {
                word_begin,
                word_end,
            } => {
                let mut split_cues = Vec::new();
                subtitle_lines::split(
                    &words[word_begin..=word_end],
                    max_width as f64,
                    &mut split_cues,
                );
                for mut cue in split_cues {
                    if let Some(typo) = typography {
                        cue.text = typo.format(&cue.text);
                    }
                    corrected_pairs.push((
                        cue,
                        AlignMeta {
                            match_ratio: 1.0,
                            interpolated: false,
                            asr_replaced: true,
                        },
                    ));
                }
            }
        }
    }
    let normalize_with_meta = |pairs: &mut Vec<(Cue, AlignMeta)>| {
        pairs.sort_by_key(|(cue, _)| (cue.start, cue.end));
        let mut end = 0;
        for (cue, _) in pairs.iter_mut() {
            cue.start = cue.start.max(end);
            if cue.end <= cue.start {
                cue.end = cue.start + text_align::MIN_LINE_DURATION_MS;
            }
            end = cue.end;
        }
    };
    normalize_with_meta(&mut exact_pairs);
    normalize_with_meta(&mut corrected_pairs);
    let (exact, exact_meta): (Vec<_>, Vec<_>) = exact_pairs.into_iter().unzip();
    let (corrected, corrected_meta): (Vec<_>, Vec<_>) = corrected_pairs.into_iter().unzip();
    Ok([(exact, exact_meta), (corrected, corrected_meta)])
}

#[derive(Clone, Copy, PartialEq)]
pub enum Export {
    Text,
    Srt,
    Vtt,
    Lrc,
}

pub fn export_text(cues: &[Cue], edited: &str, format: Export) -> Result<String, String> {
    export_text_with_speakers(cues, edited, format, &std::collections::BTreeMap::new())
}

pub fn export_text_with_speakers(
    cues: &[Cue],
    edited: &str,
    format: Export,
    speaker_names: &std::collections::BTreeMap<String, String>,
) -> Result<String, String> {
    if format == Export::Text {
        return Ok(edited.replace('\u{2028}', "\n"));
    }
    let track = edited_track(cues, edited)?;
    let speaker_prefix = |cue: &Cue| {
        cue.speaker
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|key| format!("{}：", speaker_label(key, speaker_names)))
            .unwrap_or_default()
    };
    if format == Export::Lrc {
        return Ok(track
            .iter()
            .map(|cue| {
                format!(
                    "[{:02}:{:02}.{:02}]{}{}",
                    cue.start / 60000,
                    cue.start / 1000 % 60,
                    cue.start / 10 % 100,
                    speaker_prefix(cue),
                    cue.text.replace('\u{2028}', " ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let sep = if format == Export::Vtt { '.' } else { ',' };
    let stamp = |ms: u64| {
        format!(
            "{:02}:{:02}:{:02}{sep}{:03}",
            ms / 3600000,
            ms / 60000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut out = String::new();
    if format == Export::Vtt {
        out.push_str("WEBVTT\r\n\r\n")
    }
    out.extend(track.iter().enumerate().map(|(i, cue)| {
        format!(
            "{}\r\n{} --> {}\r\n{}{}\r\n\r\n",
            i + 1,
            stamp(cue.start),
            stamp(cue.end),
            speaker_prefix(cue),
            cue.text.replace('\u{2028}', "\r\n")
        )
    }));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn only_an_unfinished_setup_reopens_for_saved_preferences() {
        let mut p: Preferences = serde_json::from_str("{}").unwrap();
        assert!(!p.needs_setup);
        p.needs_setup = true;
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(restored.needs_setup);
    }

    #[test]
    fn legacy_model_choices_survive_cloud_provider_settings() {
        let p:Preferences=serde_json::from_str(r#"{"recognition":{"File":"SenseVoice"},"local_polish":"Light","routes":{"test":"mock"}}"#).unwrap();
        assert_eq!(p.speech_model(Recognition::File), SpeechModel::SenseVoice);
        assert_eq!(p.selection.local_polish, Polish::Light);
        assert_eq!(p.selection.routes["test"], "mock");
        let saved = serde_json::to_value(&p).unwrap();
        assert_eq!(saved["recognition"]["File"], "SenseVoice");
    }

    #[test]
    fn speech_models_keep_live_and_file_choices_separate() {
        let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(
            prefs.speech_model(Recognition::Dictation),
            SpeechModel::Paraformer
        );
        prefs
            .selection
            .recognition
            .insert(Recognition::File, SpeechModel::SenseVoice);
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(
            restored.speech_model(Recognition::for_source(Page::Captions, true)),
            SpeechModel::SenseVoice
        );
        assert_eq!(
            restored.speech_model(Recognition::for_source(Page::Captions, false)),
            SpeechModel::Paraformer
        );
    }
    #[test]
    fn caption_typography_respects_terms_and_boundaries() {
        let terms = Typography::new("SayIt\nOpen Studio\nApp");
        assert_eq!(
            terms.format("  使用sayit和vscode测试3次，。"),
            "使用 SayIt 和 VS Code 测试 3 次"
        );
        assert_eq!(
            terms.format("open studio   myapp api？"),
            "Open Studio myapp API？"
        );
        assert_eq!(terms.format("……"), "……");
        assert_eq!(
            Typography::new("vs CODE").format("VS Code 和 github."),
            "vs CODE 和 GitHub."
        );
    }
    #[test]
    fn caption_width_respects_word_times_and_punctuation_setting() {
        let mut p: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(p.line_width(), 22);
        p.caption_width = Some(12);
        p.keep_caption_punctuation = true;
        let text = "这是一段测试字幕，另一段字幕也在这里。";
        let cue = Cue {
            start: 0,
            end: 4000,
            text: text.into(),
            speaker: None,
        };
        let words = text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .enumerate()
            .map(|(i, c)| Cue {
                start: i as u64 * 200,
                end: i as u64 * 200 + 150,
                text: c.to_string(),
                speaker: None,
            })
            .collect();
        let lines = subtitle_lines::layout(cue, words, p.line_width());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].0.start, 1600);
        assert_eq!(
            lines
                .iter()
                .map(|(c, _)| p.typography().format(&c.text))
                .collect::<String>(),
            text
        );
    }
    #[test]
    fn caption_font_names_survive_reordering_the_system_list() {
        let old: CaptionStyle = serde_json::from_str(r#"{"font":1}"#).unwrap();
        assert_eq!(old.font, COMMON_FONTS[1]);
        let new = CaptionStyle {
            font: "示例字体".into(),
            ..old
        };
        assert_eq!(
            serde_json::from_str::<CaptionStyle>(&serde_json::to_string(&new).unwrap()).unwrap(),
            new
        );
    }
    #[test]
    fn split_uses_utf16_caret_then_playhead_and_keeps_short_cues_positive() {
        assert_eq!(
            split_caption("🎤第一句", 0, 1000, 2, 700).unwrap(),
            ("🎤", "第一句", 400)
        );
        assert_eq!(
            split_caption("hello world", 0, 1000, 0, 580).unwrap(),
            ("hello", "world", 580)
        );
        assert_eq!(split_caption("你好", 10, 12, 1, 0).unwrap().2, 11);
    }
    #[test]
    fn splitting_after_embedded_newline_preserves_one_track_entry_per_cue() {
        let cues = vec![Cue {
            start: 0,
            end: 2000,
            text: "甲乙".into(),
            speaker: Some("1".into()),
        }];
        let result = change_cue(
            cues,
            0,
            "0",
            "2000",
            "甲\n乙丙",
            Change::Split {
                caret: 3,
                playhead: 0,
            },
        )
        .unwrap();
        assert_eq!(result[0].text, "甲\u{2028}乙");
        assert_eq!(result[1].text, "丙");
    }
    #[test]
    fn close_only_positive_gaps_below_threshold() {
        let mut track = parse_subtitles("00:01.000 --> 00:02.000\n甲\n\n00:02.499 --> 00:03.000\n乙\n\n00:03.500 --> 00:04.000\n丙").unwrap();
        close_gaps(&mut track, 500);
        assert_eq!(track[0].end, 2499);
        assert_eq!(track[1].end, 3000);
    }
    #[test]
    fn split_and_join_keep_edited_time_and_word_boundaries() {
        let before =
            parse_subtitles("00:01.000 --> 00:03.000\nhello world\n\n00:04.000 --> 00:05.000\nend")
                .unwrap();
        assert!(change_cue(before.clone(), 0, "1000", "4300", "bad", Change::Save).is_err());
        let split = change_cue(
            before,
            0,
            "1200",
            "3200",
            "hello\r\nworld",
            Change::Split {
                caret: 0,
                playhead: 0,
            },
        )
        .unwrap();
        assert_eq!(split[0].end, 2200);
        assert_eq!(split[1].start, 2200);
        let joined = change_cue(split, 0, "1200", "2200", "hello", Change::Join).unwrap();
        assert_eq!(
            joined[0],
            Cue {
                start: 1200,
                end: 3200,
                text: "hello world".into(),
                speaker: None,
            }
        );
    }

    #[test]
    fn transcript_export_uses_the_edited_dialogue_and_optional_clock() {
        let track = parse_subtitles("01:02:03.400 --> 01:02:05.000\n初稿").unwrap();
        let empty = std::collections::BTreeMap::new();
        assert_eq!(
            transcript_text("会议", &track, "校对", true, true, true, &empty).unwrap(),
            "# 会议\n\n**[1:02:03]** 校对\n"
        );
        assert_eq!(
            transcript_text("会议", &track, "校对", false, true, true, &empty).unwrap(),
            "[1:02:03]：校对\n"
        );
        assert!(transcript_text("会议", &track, "校\n对", false, true, true, &empty).is_err());
        assert_eq!(
            transcript_text("会议", &track, "校\n对", false, false, false, &empty).unwrap(),
            "校\n\n对\n"
        );
    }

    #[test]
    fn speaker_labels_and_export_preserve_renames_and_normalize_params() {
        let track = vec![
            Cue {
                start: 1000,
                end: 3000,
                text: "大家好".into(),
                speaker: Some("1".into()),
            },
            Cue {
                start: 4000,
                end: 6000,
                text: "请看方案".into(),
                speaker: Some("2".into()),
            },
        ];
        assert_eq!(speaker_keys(&track), vec!["1", "2"]);
        let mut names = std::collections::BTreeMap::new();
        names.insert("1".into(), "张总".into());
        assert_eq!(speaker_label("1", &names), "张总");
        assert_eq!(speaker_label("2", &names), "说话人 2");
        let plain = transcript_plain_with_speakers(&track, "大家好\n请看方案", &names);
        assert_eq!(plain, "张总：大家好\n\n说话人 2：请看方案");
        let md = transcript_text("例会", &track, "大家好\n请看方案", true, true, true, &names)
            .unwrap();
        assert_eq!(
            md,
            "# 例会\n\n**张总** `00:01`\n大家好\n\n**说话人 2** `00:04`\n请看方案\n"
        );
        let txt = transcript_text("例会", &track, "大家好\n请看方案", false, false, true, &names)
            .unwrap();
        assert_eq!(txt, "张总：大家好\n\n说话人 2：请看方案\n");

        let mut p = Preferences {
            transcription_language_hints: vec!["zh".into(), "bad".into(), "zh".into(), "en".into()],
            diarization_enabled: true,
            speaker_count: Some(1),
            ..Default::default()
        };
        p.normalize_transcription();
        assert_eq!(p.transcription_language_hints, vec!["zh", "en"]);
        assert_eq!(p.speaker_count, None);
        p.speaker_count = Some(8);
        p.normalize_transcription();
        assert_eq!(p.speaker_count, Some(8));
    }
    #[test]
    fn resizing_preserves_preference_without_chatter() {
        use Layout::*;
        let mut mode = Pro;
        for (width, expected) in [(720., Pro), (719., Single), (750., Split), (800., Pro)] {
            mode = mode.resolve(width, true, true);
            assert_eq!(mode, expected);
        }
        assert_eq!(mode.resolve(1024., false, true), Split);
        assert_eq!(mode.resolve(1024., true, false), Single);
    }
    #[test]
    fn shifting_short_cues_preserves_duration_and_spacing_at_zero() {
        let mut track =
            parse_subtitles("00:00.050 --> 00:00.110\n甲\n\n00:00.110 --> 00:00.300\n乙").unwrap();
        let original = track.clone();
        assert_eq!(shift_track(&mut track, -100), -50);
        assert_eq!(track[0].end, 60);
        assert_eq!(track[1].start, 60);
        assert_eq!(shift_track(&mut track, 50), 50);
        assert_eq!(track, original);
    }
    #[test]
    fn import_reports_invalid_blocks_instead_of_silently_losing_subtitles() {
        let text =
            "1\n00:00:01,000 --> 00:00:02,000\n有效\n\n2\n00:00:12,000 --> 00:00:02,000\n错误";
        assert!(parse_subtitles(text).is_err());
    }
    #[test]
    fn imported_cues_preserve_multiline_text_and_short_vtt_timestamps() {
        let cues = parse_subtitles("WEBVTT\n\n00:01.500 --> 00:01.620\n示例甲\n示例乙\n").unwrap();
        let out = export_text(&cues, &cues[0].text, Export::Srt).unwrap();
        assert!(out.contains("00:00:01,500 --> 00:00:01,620\r\n示例甲\r\n示例乙"));
        assert_eq!(parse_subtitles(&out).unwrap(), cues);
        let vtt = export_text(&cues, &cues[0].text, Export::Vtt).unwrap();
        assert!(vtt.starts_with("WEBVTT\r\n\r\n1\r\n00:00:01.500"));
        assert_eq!(parse_subtitles(&vtt).unwrap(), cues);
        assert!(parse_subtitles("无时间码").is_err());
    }
    #[test]
    fn alignment_uses_corrected_subtitles_and_preserves_script_lines() {
        let track = parse_subtitles("1\n00:00:01,000 --> 00:00:03,000\n示例字幕").unwrap();
        let [(result, _), _] = align(&track, &[], "示例文稿", "示例\n文稿", 22).unwrap();
        assert_eq!(
            result.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["示例", "文稿"]
        );
        assert!(result[0].start < result[0].end && result[0].end <= result[1].start);
        assert!(align(&track, &[], "示例\n文稿", "示例文稿", 22).is_err());
        let timing = vec![vec![
            Cue {
                start: 1000,
                end: 1200,
                text: "示例".into(),
                speaker: None,
            },
            Cue {
                start: 2600,
                end: 3000,
                text: "字幕".into(),
                speaker: None,
            },
        ]];
        let [(exact, _), (corrected, _)] = align(&track, &timing, "示例字幕", "示例\n字幕", 22).unwrap();
        assert_eq!(exact[1].start, 2600);
        assert_eq!(corrected[1].start, 2600);
        assert_eq!(
            align(&track, &timing, "示例文稿", "示例\n文稿", 22).unwrap()[0].0,
            result
        );
    }
    #[test]
    fn alignment_keeps_unmatched_words_only_once_and_never_overlaps() {
        for (spoken, script) in [
            ("前言测试正文", "测试正文"),
            ("今天开始插话测试正文", "今天开始测试正文"),
        ] {
            let track = vec![Cue {
                start: 0,
                end: 4000,
                text: spoken.into(),
                speaker: None,
            }];
            let [(exact, _), (corrected, _)] = align(&track, &[], spoken, script, 22).unwrap();
            assert_eq!(
                corrected
                    .iter()
                    .map(|c| c.text.chars().count())
                    .sum::<usize>(),
                spoken.chars().count()
            );
            for cues in [exact, corrected] {
                assert!(cues.iter().all(|c| c.start < c.end));
                assert!(cues.windows(2).all(|w| w[0].end <= w[1].start));
            }
        }
    }
    #[test]
    fn polish_threshold_counts_characters_and_preserves_existing_dictation() {
        let mut p: Preferences = serde_json::from_str(r#"{"polish":true}"#).unwrap();
        assert!(p.should_polish("短"));
        p.polish_min_chars = 3;
        assert!(!p.should_polish(" 文字 "));
        assert!(p.should_polish(" 文 A "));
        p.polish = false;
        assert!(!p.should_polish("文 A"));
    }

    #[test]
    fn snippets_require_the_full_utterance_and_an_enabled_switch() {
        let mut p = Preferences::default();
        p.snippets_homophone_match = true;
        p.digits = true;
        p.snippets.push(Snippet {
            id: "s1".into(),
            trigger: "演示短语".into(),
            aliases: vec!["短语测试".into()],
            content: "示例".into(),
            ..Default::default()
        });
        p.snippets.push(Snippet {
            id: "s2".into(),
            trigger: "地址108号".into(),
            content: "一号楼".into(),
            ..Default::default()
        });
        assert!(p.snippet("演示短语").is_none());
        p.snippets_enabled = true;
        assert_eq!(p.snippet("呃，演示短语啊。").as_deref(), Some("示例"));
        assert_eq!(p.snippet("短语测试！").as_deref(), Some("示例"));
        assert_eq!(p.snippet("地址一百零八号").as_deref(), Some("一号楼"));
        assert!(p.snippet("这是演示短语").is_none());
    }
    #[test]
    fn split_at_word_boundary_and_delete_without_overlapping() {
        let original = vec![Cue {
            start: 0,
            end: 2000,
            text: "字幕 Rust 测试".into(),
            speaker: None,
        }];
        let parts = change_cue(
            original,
            0,
            "0",
            "2000",
            "字幕 Rust 测试",
            Change::Split {
                caret: 0,
                playhead: 0,
            },
        )
        .unwrap();
        assert!(parts.iter().any(|p| p.text.contains("Rust")));
        assert_eq!(parts[0].end, parts[1].start);
        let other = parts[1].clone();
        let text = parts[0].text.clone();
        let end = parts[0].end.to_string();
        assert_eq!(
            change_cue(parts, 0, "0", &end, &text, Change::Delete).unwrap(),
            vec![other]
        );
    }
    #[test]
    fn timed_lyrics_use_total_minutes_and_truncate_centiseconds() {
        let track = vec![Cue {
            start: 3723999,
            end: 3725000,
            text: "示例".into(),
            speaker: None,
        }];
        assert_eq!(
            export_text(&track, "改稿", Export::Lrc).unwrap(),
            "[62:03.99]改稿"
        )
    }
    #[test]
    fn edited_cues_keep_timing() {
        let cues = [Cue {
            start: 3723004,
            end: 3723999,
            text: "示例".into(),
            speaker: None,
        }];
        assert!(
            export_text(&cues, "改稿", Export::Srt)
                .unwrap()
                .contains("01:02:03,004 --> 01:02:03,999\r\n改稿")
        );
        assert!(export_text(&cues, "甲\n乙", Export::Srt).is_err());
    }
    #[test]
    fn pause_markers_only_annotate_the_visible_transcript() {
        let cue = |start, end, text: &str| Cue {
            start,
            end,
            text: text.into(),
            speaker: None,
        };
        let track = [cue(100, 900, "例句")];
        let words = [vec![cue(100, 260, "例"), cue(500, 900, "句")]];
        assert_eq!(
            subtitle_lines::annotated_optional(&track, &words, "例句", &[], 0, 0).unwrap(),
            "例 [停顿] 句"
        );
        assert_eq!(
            subtitle_lines::annotated_optional(&track, &words, "改稿", &[], 0, 0).unwrap(),
            "改稿"
        );
        assert_eq!(
            subtitle_lines::annotated_optional(&track, &[], "例句", &[], 0, 0).unwrap(),
            "例句"
        );
    }
    #[test]
    fn masking_precedes_line_breaks_and_drops_unfiltered_word_times() {
        let mut p = Preferences {
            filter_captions: true,
            filtered_words: "测试词".into(),
            ..Default::default()
        };
        p.upgrade_subtitle_filter(false);
        let cue = Cue {
            text: "甲乙丙丁戊己庚辛壬癸甲测试词乙丙丁戊己庚辛壬癸甲".into(),
            start: 0,
            end: 4000,
            speaker: None,
        };
        let lines = subtitle_lines::format(
            cue.clone(),
            vec![cue],
            &p.subtitle_filter,
            Some(&p.typography()),
            12,
        )
        .unwrap();
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|(_, words)| words.is_empty()));
        assert!(
            lines
                .iter()
                .map(|(c, _)| c.text.as_str())
                .collect::<String>()
                .contains("***")
        );
    }
    #[test]
    fn captions_mask_final_and_in_progress_text() {
        let mut p = Preferences {
            filter_captions: true,
            filtered_words: "测试词".into(),
            ..Default::default()
        };
        p.upgrade_subtitle_filter(false);
        assert_eq!(
            caption_text("示例测试词", &p.subtitle_filter, true, false).unwrap(),
            "示例***"
        );
        assert!(
            !caption_text("示例测试", &p.subtitle_filter, true, true)
                .unwrap()
                .contains("测试")
        );
        // 独立作用域、自定义遮挡与关闭防闪烁
        p.subtitle_filter.filter_translation = false;
        p.subtitle_filter.mask_mode = "custom".into();
        p.subtitle_filter.custom_mask = "[屏蔽]".into();
        p.subtitle_filter.holdback_enabled = false;
        assert_eq!(
            caption_text("示例测试词", &p.subtitle_filter, true, false).unwrap(),
            "示例[屏蔽]"
        );
        assert_eq!(
            caption_text("示例测试词", &p.subtitle_filter, false, false).unwrap(),
            "示例测试词"
        );
        assert_eq!(
            caption_text("示例测试", &p.subtitle_filter, true, true).unwrap(),
            "示例测试"
        );
        assert_eq!(p.process("测试词").unwrap(), "测试词");
    }
    #[test]
    fn find_and_regex_share_the_dictation_pipeline() {
        let p = Preferences {
            rules: true,
            substitutions: "示列 → 示例\n正则:示例(\\d+) → 样本$1".into(),
            ..Default::default()
        };
        assert_eq!(p.process("示列42").unwrap(), "样本42");
    }

    #[test]
    fn dictation_profile_matches_any_localized_or_bundle_app_name() {
        let mut p = Preferences::default();
        let mut profile = Profile::preset_private_chat();
        profile.matchers = vec!["WeChat".into()];
        let id = profile.id.clone();
        p.profiles.push(profile);

        assert!(p.select_dictation_profile(None, Some("微信")).is_none());
        let matched = p
            .select_dictation_profile_any(None, &["微信", "WeChat", "com.tencent.xinWeChat"])
            .expect("should match via non-localized process name");
        assert_eq!(matched.id, id);
    }

    #[test]
    fn explicit_builtin_local_model_is_not_hijacked_by_dictation_extra_polish() {
        let mut p = Preferences::default();
        p.selection
            .extra_local_polish
            .insert(crate::services::DICTATION_POLISH.into(), "extra-polish-v1".into());
        assert_eq!(p.extra_local_polish_for(None), Some("extra-polish-v1"));
        // 未显式指定内置本地模型时，继承语音输入整理所选的扩展本地模型。
        assert_eq!(
            p.extra_local_polish_for(Some(crate::engine::Task::Translate)),
            Some("extra-polish-v1")
        );
        // 显式为翻译选定内置本地模型后，不得再被语音输入整理的扩展模型劫持。
        p.selection
            .assistant_models
            .insert(crate::engine::Task::Translate.usage().into(), Polish::Balanced);
        assert_eq!(p.extra_local_polish_for(Some(crate::engine::Task::Translate)), None);
        // 其他未覆写的用途仍正常继承。
        assert_eq!(
            p.extra_local_polish_for(Some(crate::engine::Task::Summary)),
            Some("extra-polish-v1")
        );
    }

    #[test]
    fn render_context_preview_merges_enabled_snippet_hotwords() {
        let mut p = Preferences {
            hotwords: vec![Hotword {
                text: "SayIt".into(),
                weight: 4,
            }],
            context: "术语：{{hotwords}}。".into(),
            snippets_enabled: false,
            snippets: vec![
                Snippet {
                    id: "s1".into(),
                    enabled: true,
                    trigger: "开票信息".into(),
                    aliases: vec!["开发票".into(), "sayit".into()],
                    shortcut_code: String::new(),
                    content: "抬头：示例公司".into(),
                },
                Snippet {
                    id: "s2".into(),
                    enabled: false,
                    trigger: "停用短语".into(),
                    aliases: vec![],
                    shortcut_code: String::new(),
                    content: "不会并入".into(),
                },
            ],
            ..Default::default()
        };
        assert_eq!(p.render_context_preview(), "术语：SayIt。");

        p.snippets_enabled = true;
        assert_eq!(p.render_context_preview(), "术语：SayIt 开票信息 开发票。");

        p.context = "纯静态上下文".into();
        assert_eq!(p.render_context_preview(), "纯静态上下文");
    }

    #[test]
    fn updater_prefs_preserves_auto_and_empty_channels_and_ime_grammar_defaults_false() {
        assert!(!ImeSettings::default().grammar_model_enabled);

        for valid in ["auto", "", "stable", "beta"] {
            let mut prefs = UpdaterPrefs {
                channel: format!("  {valid}  "),
                ..Default::default()
            };
            prefs.normalize();
            assert_eq!(prefs.channel, valid);
        }
        let mut invalid = UpdaterPrefs {
            channel: "nightly".into(),
            ..Default::default()
        };
        invalid.normalize();
        assert_eq!(invalid.channel, UpdaterPrefs::default().channel);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn dictation_profile_screen_context_enforces_global_online_authorization() {
        let svc_a = Service {
            id: "online-llm-a".into(),
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: "gpt-4o-mini".into(),
            ..Default::default()
        };
        let svc_b = Service {
            id: "online-llm-b".into(),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            model: "deepseek-chat".into(),
            ..Default::default()
        };
        let profile = Profile::preset_formal_writing();
        assert_eq!(profile.screen_context, Some(true));
        assert_eq!(profile.screen_context_approved_service, None);

        // 1. 预设未确认且全局未授权在线读屏时，方案不得静默授予在线读屏权限。
        let mut unauth = Preferences {
            execution: ExecutionMode::Cloud,
            services: vec![svc_a.clone(), svc_b.clone()],
            ..Default::default()
        };
        unauth
            .selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), svc_a.id.clone());
        unauth.apply_dictation_profile(&profile);
        assert_eq!(unauth.read_context, crate::context::Permission::Off);
        assert!(!unauth.force_allow_blocked_context);

        // 2. 用户在 ProfileOnlineSwitch 弹窗确认开启 svc_a 后，方案仅对 svc_a 生效，绝不泄漏给 svc_b。
        let mut approved_a = profile.clone();
        approved_a.screen_context_approved_service = Some(svc_a.id.clone());
        let mut run_a = unauth.clone();
        run_a.apply_dictation_profile(&approved_a);
        assert_eq!(
            run_a.read_context,
            crate::context::Permission::Online(svc_a.clone())
        );
        assert!(run_a.force_allow_blocked_context);

        let mut run_b = unauth.clone();
        run_b
            .selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), svc_b.id.clone());
        run_b.apply_dictation_profile(&approved_a);
        assert_eq!(run_b.read_context, crate::context::Permission::Off);
        assert!(!run_b.force_allow_blocked_context);

        // 3. 全局仅授权 Permission::Online(svc_a) 时，必须严守 same_target，不得泄漏给 svc_b 或改端点的同 ID 服务。
        let mut global_a = unauth.clone();
        global_a.read_context = crate::context::Permission::Online(svc_a.clone());
        let mut global_match = global_a.clone();
        global_match.apply_dictation_profile(&profile);
        assert_eq!(
            global_match.read_context,
            crate::context::Permission::Online(svc_a.clone())
        );
        assert!(global_match.force_allow_blocked_context);

        let mut global_mismatch = global_a.clone();
        let mut profile_to_b = profile.clone();
        profile_to_b.llm_route = Some(svc_b.id.clone());
        global_mismatch.apply_dictation_profile(&profile_to_b);
        assert_eq!(global_mismatch.read_context, crate::context::Permission::Off);
        assert!(!global_mismatch.force_allow_blocked_context);

        // 4. 已勾选“不再提醒”时允许对应在线服务开启读屏。
        let mut dismissed = unauth.clone();
        dismissed.context_online_notice_dismissed = true;
        dismissed.apply_dictation_profile(&profile);
        assert_eq!(
            dismissed.read_context,
            crate::context::Permission::Online(svc_a.clone())
        );
        assert!(dismissed.force_allow_blocked_context);

        // 5. 手动关闭或切回跟随全局时，upgrade_profiles 清空方案级在线授权记录。
        let mut cleanup_prefs = Preferences::default();
        let mut cleared = approved_a.clone();
        cleared.screen_context = None;
        cleanup_prefs.profiles.push(cleared);
        cleanup_prefs.upgrade_profiles();
        assert_eq!(cleanup_prefs.profiles[0].screen_context_approved_service, None);

        // 6. 走本地润色时，方案可独立开启本地读屏。
        let mut local = Preferences {
            execution: ExecutionMode::Local,
            ..Default::default()
        };
        local.apply_dictation_profile(&profile);
        assert_eq!(local.read_context, crate::context::Permission::WindowLocal);
        assert!(local.force_allow_blocked_context);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn file_asr_word_timing_checks_online_extra_pack_and_builtin_models() {
        let mut p = Preferences::default();
        // 默认内置 Paraformer 不支持词级时间戳；SenseVoice / Cohere 支持，Qwen06 不支持。
        assert!(!p.file_asr_supports_word_timing());
        p.select_local_asr(Recognition::File, SpeechModel::SenseVoice);
        assert!(p.file_asr_supports_word_timing());
        p.select_local_asr(Recognition::File, SpeechModel::Cohere);
        assert!(p.file_asr_supports_word_timing());
        p.select_local_asr(Recognition::File, SpeechModel::Qwen06);
        assert!(!p.file_asr_supports_word_timing());

        // 显式指向不存在的扩展包时，不回退误报内置模型能力。
        p.select_local_asr(Recognition::File, SpeechModel::SenseVoice);
        p.select_extra_local_asr(Recognition::File, "missing.extra.asr".into());
        assert!(!p.file_asr_supports_word_timing());

        // 纯云端未配置在线识别模型时返回 false。
        let cloud = Preferences {
            execution: ExecutionMode::Cloud,
            ..Default::default()
        };
        assert!(!cloud.file_asr_supports_word_timing());

        // 扩展包清单统一收口在 Manifest::word_timing：优先 models.supportsAlignmentTimestamps，缺失时按 wordTimestamps 与 engine 推断。
        let with_models_true: crate::packs::Manifest = serde_json::from_str(
            r#"{
                "id": "extra.timed",
                "name": "Extra Timed",
                "version": "1.0.0",
                "models": [{"id": "m1", "supportsAlignmentTimestamps": true}],
                "modelPack": {"engine": "transcribe-cpp", "params": {}, "files": []}
            }"#,
        )
        .unwrap();
        assert!(with_models_true.word_timing());

        let with_models_false: crate::packs::Manifest = serde_json::from_str(
            r#"{
                "id": "extra.untimed",
                "name": "Extra Untimed",
                "version": "1.0.0",
                "models": [{"id": "m1", "supportsAlignmentTimestamps": false}],
                "modelPack": {"engine": "sherpa-onnx-offline", "params": {"wordTimestamps": true}, "files": []}
            }"#,
        )
        .unwrap();
        assert!(!with_models_false.word_timing());

        let param_fallback: crate::packs::Manifest = serde_json::from_str(
            r#"{
                "id": "extra.param",
                "name": "Extra Param",
                "version": "1.0.0",
                "modelPack": {"engine": "transcribe-cpp", "params": {"wordTimestamps": true}, "files": []}
            }"#,
        )
        .unwrap();
        assert!(param_fallback.word_timing());

        let engine_fallback: crate::packs::Manifest = serde_json::from_str(
            r#"{
                "id": "extra.sherpa",
                "name": "Extra Sherpa",
                "version": "1.0.0",
                "modelPack": {"engine": "sherpa-onnx-offline", "params": {}, "files": []}
            }"#,
        )
        .unwrap();
        assert!(engine_fallback.word_timing());
    }

    #[test]
    fn export_text_with_speakers_prefixes_srt_vtt_and_lrc_only_when_speaker_present() {
        let cues = vec![
            Cue {
                start: 1000,
                end: 3000,
                text: "大家好".into(),
                speaker: Some("1".into()),
            },
            Cue {
                start: 3500,
                end: 5000,
                text: "欢迎参加".into(),
                speaker: Some("2".into()),
            },
            Cue {
                start: 5500,
                end: 7000,
                text: "无说话人句".into(),
                speaker: None,
            },
        ];
        let edited = "大家好\n欢迎参加\n无说话人句";
        let mut names = std::collections::BTreeMap::new();
        names.insert("1".into(), "张总".into());

        let srt = export_text_with_speakers(&cues, edited, Export::Srt, &names).unwrap();
        assert!(srt.contains("00:00:01,000 --> 00:00:03,000\r\n张总：大家好"));
        assert!(srt.contains("00:00:03,500 --> 00:00:05,000\r\n说话人 2：欢迎参加"));
        assert!(srt.contains("00:00:05,500 --> 00:00:07,000\r\n无说话人句\r\n"));

        let vtt = export_text_with_speakers(&cues, edited, Export::Vtt, &names).unwrap();
        assert!(vtt.starts_with("WEBVTT\r\n\r\n"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.000\r\n张总：大家好"));
        assert!(vtt.contains("00:00:05.500 --> 00:00:07.000\r\n无说话人句\r\n"));

        let lrc = export_text_with_speakers(&cues, edited, Export::Lrc, &names).unwrap();
        assert_eq!(
            lrc,
            "[00:01.00]张总：大家好\n[00:03.50]说话人 2：欢迎参加\n[00:05.50]无说话人句"
        );
    }

    #[test]
    fn transcript_text_and_plain_merge_adjacent_same_speaker_cues() {
        let cues = vec![
            Cue {
                start: 1000,
                end: 2000,
                text: "第一句".into(),
                speaker: Some("1".into()),
            },
            Cue {
                start: 2800,
                end: 4000,
                text: "紧接第二句".into(),
                speaker: Some("1".into()),
            },
            Cue {
                start: 4500,
                end: 6000,
                text: "换人发言".into(),
                speaker: Some("2".into()),
            },
        ];
        let edited = "第一句\n紧接第二句\n换人发言";
        let mut names = std::collections::BTreeMap::new();
        names.insert("1".into(), "李工".into());

        let md = transcript_text("评审", &cues, edited, true, true, true, &names).unwrap();
        assert_eq!(
            md,
            "# 评审\n\n**李工** `00:01`\n第一句紧接第二句\n\n**说话人 2** `00:04`\n换人发言\n"
        );
        let txt_plain =
            transcript_text("评审", &cues, edited, false, false, false, &names).unwrap();
        assert_eq!(txt_plain, "第一句紧接第二句\n\n换人发言\n");
        assert_eq!(
            transcript_plain_with_speakers(&cues, edited, &names),
            "李工：第一句紧接第二句\n\n说话人 2：换人发言"
        );
    }

    #[test]
    fn preferences_default_digits_and_snippets_enabled_when_missing_in_json() {
        let p: Preferences = serde_json::from_str("{}").unwrap();
        assert!(p.digits);
        assert!(p.snippets_enabled);

        let p_off: Preferences =
            serde_json::from_str(r#"{"digits":false,"snippets_enabled":false}"#).unwrap();
        assert!(!p_off.digits);
        assert!(!p_off.snippets_enabled);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn profile_follow_global_screen_context_keeps_local_and_requires_approval_for_online() {
        let svc_a = Service {
            id: "svc-a".into(),
            endpoint: "https://api.example.invalid/v1/chat/completions".into(),
            model: "model-a".into(),
            ..Default::default()
        };
        let svc_b = Service {
            id: "svc-b".into(),
            endpoint: "https://api.example.invalid/v1/chat/completions".into(),
            model: "model-b".into(),
            ..Default::default()
        };

        // 1. 全局在线模型 A 开看屏 -> 方案跟随全局看屏但覆写本地模型：保持看屏开启
        let mut p1 = Preferences {
            execution: ExecutionMode::Custom,
            services: vec![svc_a.clone(), svc_b.clone()],
            read_context: crate::context::Permission::Online(svc_a.clone()),
            ..Default::default()
        };
        p1.selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), svc_a.id.clone());
        let local_override = Profile {
            id: "prof-local".into(),
            name: "本地".into(),
            llm_route: Some(Polish::Balanced.key().into()),
            screen_context: None,
            ..Default::default()
        };
        p1.apply_dictation_profile(&local_override);
        assert!(p1.context_enabled());
        assert_eq!(p1.read_context, crate::context::Permission::WindowLocal);

        // 2. 全局本地开看屏 -> 方案跟随全局看屏且覆写在线模型 B：已确认批准则生效，upgrade_profiles 不清空
        let mut p2 = Preferences {
            execution: ExecutionMode::Custom,
            services: vec![svc_a.clone(), svc_b.clone()],
            read_context: crate::context::Permission::WindowLocal,
            profiles: vec![Profile {
                id: "prof-online-ok".into(),
                name: "已确认在线".into(),
                llm_route: Some(svc_b.id.clone()),
                screen_context: None,
                screen_context_approved_service: Some(svc_b.id.clone()),
                ..Default::default()
            }],
            ..Default::default()
        };
        p2.upgrade_profiles();
        assert_eq!(
            p2.profiles[0].screen_context_approved_service.as_deref(),
            Some(svc_b.id.as_str())
        );
        let prof_ok = p2.profiles[0].clone();
        p2.apply_dictation_profile(&prof_ok);
        assert!(p2.context_enabled());
        assert_eq!(
            p2.read_context,
            crate::context::Permission::Online(svc_b.clone())
        );

        // 3. 全局本地开看屏 -> 方案跟随全局看屏但覆写未确认的在线模型 B：必须关闭看屏，绝不放宽
        let mut p3 = Preferences {
            execution: ExecutionMode::Custom,
            services: vec![svc_a, svc_b.clone()],
            read_context: crate::context::Permission::WindowLocal,
            ..Default::default()
        };
        let prof_unapproved = Profile {
            id: "prof-online-no".into(),
            name: "未确认在线".into(),
            llm_route: Some(svc_b.id),
            screen_context: None,
            screen_context_approved_service: None,
            ..Default::default()
        };
        p3.apply_dictation_profile(&prof_unapproved);
        assert!(!p3.context_enabled());
        assert_eq!(p3.read_context, crate::context::Permission::Off);
    }
}
