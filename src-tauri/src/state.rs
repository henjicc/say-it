use crate::obs_overlay::{ObsOverlayRuntime, ObsOverlaySettings};
use crate::prelude::*;
use std::sync::atomic::AtomicU64;

#[derive(Default)]
pub(crate) struct RuntimeState {
    #[cfg(windows)]
    pub(crate) idle_reclaim: crate::application::idle_reclaim::IdleReclaim,
    pub(crate) snapshot_revision: AtomicU64,
    pub(crate) app_settings: Mutex<crate::application::settings::AppSettings>,
    pub(crate) providers: Mutex<ProviderSettings>,
    pub(crate) credentials: crate::providers::credential_store::CredentialStoreHandle,
    pub(crate) plugin_registry: Mutex<crate::providers::plugin::PluginRegistry>,
    pub(crate) acp_runtime: crate::providers::acp::AcpRuntime,
    pub(crate) pending_plugin_imports: Mutex<VecDeque<String>>,
    pub(crate) asr_streams: Arc<Mutex<HashMap<String, AsrStreamHandle>>>,
    pub(crate) transcriptions: Arc<Mutex<HashMap<String, Arc<crate::cancellation::CancellationFlag>>>>,
    pub(crate) dictation: Mutex<DictationSettings>,
    pub(crate) subtitle_shortcut: Mutex<SubtitleShortcutSettings>,
    pub(crate) assistant_shortcuts: Mutex<crate::application::assistant::AssistantShortcutSettings>,
    pub(crate) shortcut_config_operation: Mutex<()>,
    pub(crate) startup: Mutex<StartupSettings>,
    pub(crate) backend_mic: Arc<Mutex<BackendMicState>>,
    /// 麦克风常开开关镜像，在共享释放边界统一拦截非强制释放，避免预览/字幕/失败路径误停常开流。
    pub(crate) mic_always_on: std::sync::atomic::AtomicBool,
    /// 采集设备的启动与释放必须串行：并发启动会各开一条流写进同一份状态，被覆盖的
    /// worker 再也停不掉，所有消费者收到的音频成倍重复（听起来像慢放）。
    pub(crate) backend_mic_lifecycle: Mutex<()>,
    pub(crate) backend_events: crate::application::events::BackendEventHub,
    pub(crate) audio_session: crate::application::audio_session::AudioSessionCoordinator,
    pub(crate) legacy_audio_lease: Mutex<Option<crate::application::audio_session::AudioLease>>,
    pub(crate) dictation_runtime: crate::application::dictation::DictationRuntime,
    pub(crate) final_draft_runtime: crate::application::final_draft::FinalDraftRuntime,
    pub(crate) active_app_context: crate::active_app_context::ContextCaptureService,
    pub(crate) subtitle_runtime: crate::application::subtitles::SubtitleRuntime,
    pub(crate) live_interpret_runtime: crate::application::live_interpret::LiveInterpretRuntime,
    pub(crate) transcription_runtime: crate::application::transcription::TranscriptionRuntime,
    pub(crate) compare_runtime: crate::application::compare::CompareRuntime,
    pub(crate) audio_lab_runtime: crate::application::audio_lab::AudioLabRuntime,
    pub(crate) meeting_runtime: crate::application::meeting::MeetingRuntime,
    pub(crate) assistant_runtime: crate::application::assistant::AssistantRuntime,
    pub(crate) learning_rules: Mutex<Vec<crate::application::learning::LearningRule>>,
    pub(crate) preference_profiles: Mutex<Vec<crate::application::learning::PreferenceProfile>>,
    pub(crate) audio_lab_lease: Mutex<Option<crate::application::audio_session::AudioLease>>,
    pub(crate) main_window_lifecycle:
        Mutex<crate::application::window_lifecycle::MainWindowLifecycle>,
    /// 托盘等窗口外入口要主窗口打开的页面；主窗口可能还没建好，由它加载后取走。
    pub(crate) pending_main_view: Mutex<Option<String>>,
    /// 实时字幕"系统音频"来源用的 loopback 采集状态，和麦克风共用同一套结构体但各自独立。
    pub(crate) backend_system_audio: Arc<Mutex<BackendMicState>>,
    /// 同 `backend_mic_lifecycle`。
    pub(crate) backend_system_audio_lifecycle: Mutex<()>,
    pub(crate) main_window_placement: Mutex<Option<MainWindowPlacement>>,
    pub(crate) floating_orb: Mutex<FloatingOrbSettings>,
    /// 会议录制条被拖到的位置（左上角，物理像素）；没拖过为空。
    pub(crate) meeting_bar_position: Mutex<Option<FloatingOrbPosition>>,
    pub(crate) floating_orb_runtime: FloatingOrbRuntime,
    pub(crate) mouse_gesture: Mutex<MouseGestureSettings>,
    pub(crate) mouse_gesture_runtime: MouseGestureRuntime,
    pub(crate) obs_overlay_settings: Mutex<ObsOverlaySettings>,
    pub(crate) obs_overlay_runtime: ObsOverlayRuntime,
    pub(crate) ime: Mutex<ImeSettings>,
    pub(crate) ime_runtime: crate::ime::ImeRuntime,
    pub(crate) updater_runtime: crate::application::updater::UpdaterRuntime,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FloatingOrbPosition {
    pub(crate) x: i32,
    pub(crate) y: i32,
}

/// 悬浮球相对大小刻度，整数百分比 15..=100（非线性映射到屏幕短边 2.5%..=1/3）。
pub(crate) const DEFAULT_FLOATING_ORB_SIZE_PERCENT: u16 = 25;
pub(crate) const DEFAULT_FLOATING_ORB_OPACITY: u8 = 100;
pub(crate) const DEFAULT_FLOATING_ORB_GLASS_TINT: u8 = 8;
pub(crate) const DEFAULT_FLOATING_ORB_GLASS_BORDER: u8 = 0;
pub(crate) const DEFAULT_MOUSE_GESTURE_SENSITIVITY: u8 = 50;
pub(crate) const DEFAULT_MOUSE_RAPID_CLICK_COUNT: u8 = 4;
pub(crate) const MIN_MOUSE_RAPID_CLICK_COUNT: u8 = 3;
pub(crate) const MAX_MOUSE_RAPID_CLICK_COUNT: u8 = 10;

fn default_floating_orb_size_percent() -> u16 {
    DEFAULT_FLOATING_ORB_SIZE_PERCENT
}

fn default_floating_orb_opacity() -> u8 {
    DEFAULT_FLOATING_ORB_OPACITY
}

fn default_floating_orb_glass_tint() -> u8 {
    DEFAULT_FLOATING_ORB_GLASS_TINT
}

fn default_floating_orb_glass_border() -> u8 {
    DEFAULT_FLOATING_ORB_GLASS_BORDER
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FloatingOrbGlassMaterial {
    UnderWindow,
    Content,
    #[default]
    Sidebar,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FloatingOrbSettings {
    #[serde(default)]
    pub(crate) enabled: bool,
    #[serde(default)]
    pub(crate) position: Option<FloatingOrbPosition>,
    /// 悬浮球相对大小刻度（15..=100 整数百分比），按非线性等比曲线映射到显示器
    /// 参考短边的 2.5%..=1/3，详见 desktop::floating_orb::orb_window_extent。
    #[serde(default = "default_floating_orb_size_percent")]
    pub(crate) size_percent: u16,
    #[serde(default = "default_floating_orb_opacity")]
    pub(crate) opacity: u8,
    #[serde(default)]
    pub(crate) glass_enabled: bool,
    #[serde(default)]
    pub(crate) glass_material: FloatingOrbGlassMaterial,
    #[serde(default = "default_floating_orb_glass_tint")]
    pub(crate) glass_tint: u8,
    #[serde(default = "default_floating_orb_glass_border")]
    pub(crate) glass_border: u8,
    #[serde(default)]
    pub(crate) auto_enter: bool,
}

impl Default for FloatingOrbSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            position: None,
            size_percent: DEFAULT_FLOATING_ORB_SIZE_PERCENT,
            opacity: DEFAULT_FLOATING_ORB_OPACITY,
            glass_enabled: false,
            glass_material: FloatingOrbGlassMaterial::default(),
            glass_tint: DEFAULT_FLOATING_ORB_GLASS_TINT,
            glass_border: DEFAULT_FLOATING_ORB_GLASS_BORDER,
            auto_enter: false,
        }
    }
}

pub(crate) struct FloatingOrbRuntime {
    pub(crate) placement_generation: AtomicU64,
    pub(crate) appearance_generation: AtomicU64,
    pub(crate) transition_generation: AtomicU64,
    pub(crate) suppress_main_reopen_until_ms: AtomicU64,
    pub(crate) transient: std::sync::atomic::AtomicBool,
    /// 这次位置变化是用户亲手拖出来的（而不是回退/夹持/缩放重定位）。
    pub(crate) dragged_by_user: std::sync::atomic::AtomicBool,
    pub(crate) error_visible: std::sync::atomic::AtomicBool,
    pub(crate) armed: std::sync::atomic::AtomicBool,
    pub(crate) armed_generation: AtomicU64,
    pub(crate) armed_target: Mutex<Option<crate::active_app_context::ActivationTarget>>,
    pub(crate) post_injection_action: Mutex<Option<FloatingOrbPostInjectionAction>>,
    /// 最近一次经悬浮球成功注入或发送回车的前台窗口：短期内在同一窗口续录时，
    /// 即使 UIA 可编辑探测超时或受自绘控件影响返回未知，也不再转发模拟点击，避免把光标点到长文本中间。
    pub(crate) recent_injected_target: Mutex<Option<RecentFloatingOrbTarget>>,
}

impl Default for FloatingOrbRuntime {
    fn default() -> Self {
        Self {
            placement_generation: AtomicU64::new(0),
            appearance_generation: AtomicU64::new(0),
            transition_generation: AtomicU64::new(0),
            suppress_main_reopen_until_ms: AtomicU64::new(0),
            transient: std::sync::atomic::AtomicBool::new(false),
            dragged_by_user: std::sync::atomic::AtomicBool::new(false),
            error_visible: std::sync::atomic::AtomicBool::new(false),
            armed: std::sync::atomic::AtomicBool::new(false),
            armed_generation: AtomicU64::new(0),
            armed_target: Mutex::new(None),
            post_injection_action: Mutex::new(None),
            recent_injected_target: Mutex::new(None),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RecentFloatingOrbTarget {
    pub(crate) target: crate::active_app_context::ActivationTarget,
    pub(crate) at: Instant,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FloatingOrbPostInjectionAction {
    pub(crate) target: crate::active_app_context::ActivationTarget,
    pub(crate) expires_at: Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MouseGestureMode {
    #[default]
    Confirm,
    Direct,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MouseGestureSettings {
    #[serde(default)]
    pub(crate) enabled: bool,
    #[serde(default)]
    pub(crate) mode: MouseGestureMode,
    #[serde(default = "default_mouse_gesture_sensitivity")]
    pub(crate) sensitivity: u8,
    #[serde(default)]
    pub(crate) rapid_click_enabled: bool,
    #[serde(default = "default_mouse_rapid_click_count")]
    pub(crate) rapid_click_count: u8,
    #[serde(default = "default_mouse_rapid_click_input_only")]
    pub(crate) rapid_click_input_only: bool,
}

fn default_mouse_gesture_sensitivity() -> u8 {
    DEFAULT_MOUSE_GESTURE_SENSITIVITY
}

fn default_mouse_rapid_click_count() -> u8 {
    DEFAULT_MOUSE_RAPID_CLICK_COUNT
}

fn default_mouse_rapid_click_input_only() -> bool {
    true
}

impl Default for MouseGestureSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: MouseGestureMode::Confirm,
            sensitivity: DEFAULT_MOUSE_GESTURE_SENSITIVITY,
            rapid_click_enabled: false,
            rapid_click_count: DEFAULT_MOUSE_RAPID_CLICK_COUNT,
            rapid_click_input_only: true,
        }
    }
}

impl MouseGestureSettings {
    pub(crate) fn monitoring_enabled(&self) -> bool {
        self.enabled || self.rapid_click_enabled
    }

    pub(crate) fn normalized(mut self) -> Self {
        self.sensitivity = self.sensitivity.min(100);
        self.rapid_click_count = self
            .rapid_click_count
            .clamp(MIN_MOUSE_RAPID_CLICK_COUNT, MAX_MOUSE_RAPID_CLICK_COUNT);
        self
    }
}

#[derive(Default)]
pub(crate) struct MouseGestureRuntime {
    pub(crate) listening: std::sync::atomic::AtomicBool,
    pub(crate) error: Mutex<Option<String>>,
}

pub(crate) const DEFAULT_IME_SCHEMA_ID: &str = "rime_ice";
pub(crate) const DEFAULT_IME_PAGE_SIZE: u8 = 7;
pub(crate) const MIN_IME_PAGE_SIZE: u8 = 3;
pub(crate) const MAX_IME_PAGE_SIZE: u8 = 9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ImeRankingMode {
    Basic,
    #[default]
    Msime,
    Sayit,
    Hybrid,
}

impl ImeRankingMode {
    pub(crate) fn uses_msime(self) -> bool {
        matches!(self, Self::Msime | Self::Hybrid)
    }

    pub(crate) fn uses_sayit(self) -> bool {
        matches!(self, Self::Sayit | Self::Hybrid)
    }
}

// 旧版显式开关保留对应行为，缺省设置交给 ImeSettings::default。
fn deserialize_ime_ranking<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<ImeRankingMode, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Ranking {
        Mode(ImeRankingMode),
        Legacy(bool),
    }
    Ok(match Ranking::deserialize(d)? {
        Ranking::Mode(mode) => mode,
        Ranking::Legacy(true) => ImeRankingMode::Sayit,
        Ranking::Legacy(false) => ImeRankingMode::Basic,
    })
}

/// 内置 AI 输入法持久化设置；默认关闭，不启用时不注册 TSF 也不启动 IPC。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ImeSettings {
    pub(crate) enabled: bool,
    pub(crate) schema_id: String,
    pub(crate) shuangpin_scheme: Option<String>,
    pub(crate) learning_enabled: bool,
    pub(crate) autocorrect_enabled: bool,
    pub(crate) fuzzy_pinyin: bool,
    pub(crate) shift_toggle_en: bool,
    pub(crate) page_size: u8,
    pub(crate) screen_hotwords_enabled: bool,
    #[serde(
        alias = "aiRerankEnabled",
        deserialize_with = "deserialize_ime_ranking"
    )]
    pub(crate) ranking_mode: ImeRankingMode,
    pub(crate) ai_completion_enabled: bool,
    pub(crate) ai_correction_enabled: bool,
    /// 是否启用离线万象语法语言模型（`wanxiang-lts-zh-hans.gram`，按需下载，同步 1~2ms 提升上下文首选）。
    pub(crate) grammar_model_enabled: bool,
}

impl Default for ImeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            schema_id: DEFAULT_IME_SCHEMA_ID.to_string(),
            shuangpin_scheme: None,
            learning_enabled: true,
            autocorrect_enabled: true,
            fuzzy_pinyin: false,
            shift_toggle_en: true,
            page_size: DEFAULT_IME_PAGE_SIZE,
            screen_hotwords_enabled: true,
            ranking_mode: ImeRankingMode::default(),
            ai_completion_enabled: false,
            ai_correction_enabled: true,
            grammar_model_enabled: false,
        }
    }
}

impl ImeSettings {
    pub(crate) fn normalized(mut self) -> Self {
        let is_safe_schema = |value: &str| {
            !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        };
        let trimmed_schema = self.schema_id.trim();
        self.schema_id = if is_safe_schema(trimmed_schema) {
            trimmed_schema.to_string()
        } else {
            DEFAULT_IME_SCHEMA_ID.to_string()
        };
        self.shuangpin_scheme = self
            .shuangpin_scheme
            .as_deref()
            .map(str::trim)
            .filter(|value| is_safe_schema(value))
            .map(ToString::to_string);
        self.page_size = self.page_size.clamp(MIN_IME_PAGE_SIZE, MAX_IME_PAGE_SIZE);
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsrPreroll {
    Enabled,
    Disabled,
}

pub(crate) struct BackendMicRawSubscriber {
    pub(crate) tx: AsrInputSender,
    pub(crate) preroll: AsrPreroll,
}

pub(crate) struct BackendMicProcessedPreview {
    pub(crate) tx: std::sync::mpsc::SyncSender<Vec<f32>>,
    pub(crate) last_polled_at: Arc<Mutex<Instant>>,
    pub(crate) sample_rate: u32,
    pub(crate) params: crate::audio_dsp::DspParams,
}

#[derive(Default)]
pub(crate) struct BackendMicState {
    pub(crate) worker_id: u64,
    pub(crate) worker: Option<std::sync::mpsc::Sender<BackendMicCommand>>,
    pub(crate) sample_rate: u32,
    pub(crate) channels: usize,
    pub(crate) session_id: Option<String>,
    pub(crate) tx: Option<AsrInputSender>,
    pub(crate) raw_txs: Vec<BackendMicRawSubscriber>,
    pub(crate) pending: VecDeque<Vec<f32>>,
    pub(crate) buffer: Vec<f32>,
    /// 麦克风保活空闲期间保留的最近一小段滚动音频，供听写按下瞬间回补首字。
    pub(crate) idle_preroll: VecDeque<f32>,
    pub(crate) chunk_count: u64,
    pub(crate) last_rms: f32,
    pub(crate) processed_rms: f32,
    pub(crate) processed_preview: Option<BackendMicProcessedPreview>,
    /// 采集流意外终止时保留原始错误，供上层在原始音频通道关闭后展示。
    pub(crate) last_error: Option<String>,
    /// 当前 worker 实际打开的设备名；`None` 表示用的是系统默认设备。
    pub(crate) current_device: Option<String>,
}

pub(crate) enum BackendMicCommand {
    Attach {
        session_id: String,
        tx: AsrInputSender,
        reply: std::sync::mpsc::Sender<Result<BackendMicAttachResponse, String>>,
    },
    AttachRaw {
        preroll: AsrPreroll,
        include_idle_preroll: bool,
        tx: AsrInputSender,
        reply: std::sync::mpsc::Sender<Result<BackendMicAttachResponse, String>>,
    },
    Pause {
        reply: std::sync::mpsc::Sender<Result<usize, String>>,
    },
    CaptureError {
        message: String,
    },
    /// `reply` 在设备真正释放、guard 状态清理完成后才会收到信号，
    /// 用于切换设备时确保旧 worker 完全退出后再起新的，避免状态被旧线程的收尾逻辑覆盖。
    Stop {
        reply: Option<std::sync::mpsc::Sender<()>>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackendMicStartResponse {
    pub(crate) sample_rate: u32,
    pub(crate) channels: usize,
    pub(crate) reused: bool,
    /// 实际打开的设备名；`None` 表示默认设备。
    pub(crate) device_name: Option<String>,
    /// 请求的设备没找到（比如已拔出），已回退到默认设备。
    pub(crate) fallback: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackendMicAttachResponse {
    pub(crate) flushed_chunks: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MainWindowPlacement {
    pub(crate) position: tauri::PhysicalPosition<i32>,
    pub(crate) size: tauri::LogicalSize<f64>,
    pub(crate) maximized: bool,
}

pub(crate) fn default_key_code() -> String {
    #[cfg(target_os = "macos")]
    {
        "Fn".to_string()
    }
    // Linux 桌面（KDE Wayland/KGlobalAccel）无法把纯 CapsLock 当全局快捷键，
    // 按下会直接切换大写锁定；默认用不与 fcitx5/Rime 冲突的组合键。
    #[cfg(target_os = "linux")]
    {
        "Space".to_string()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        "CapsLock".to_string()
    }
}

fn default_linux_primary_modifier() -> bool {
    cfg!(target_os = "linux")
}

/// Linux 上 CapsLock 是系统大写锁定键，不能直接作为全局快捷键；
/// 清理已保存的 CapsLock 绑定，主听写快捷键的纯 CapsLock 迁移到平台默认组合键。
#[cfg(target_os = "linux")]
pub(crate) fn migrate_linux_shortcuts(
    dictation: &mut DictationSettings,
    subtitle: &mut SubtitleShortcutSettings,
    assistant: &mut crate::application::assistant::AssistantShortcutSettings,
) {
    if dictation.key_code.eq_ignore_ascii_case("CapsLock") || dictation.caps_lock {
        if dictation.key_code.eq_ignore_ascii_case("CapsLock")
            && !dictation.ctrl
            && !dictation.shift
            && !dictation.alt
            && !dictation.meta
            && !dictation.caps_lock
        {
            dictation.key_code = default_key_code();
            dictation.ctrl = true;
            dictation.shift = true;
        } else {
            dictation.key_code.clear();
            dictation.ctrl = false;
            dictation.shift = false;
            dictation.alt = false;
            dictation.meta = false;
            dictation.caps_lock = false;
        }
    }
    for extra in &mut dictation.extra_shortcuts {
        if extra.key_code.eq_ignore_ascii_case("CapsLock") || extra.caps_lock {
            extra.key_code.clear();
            extra.ctrl = false;
            extra.shift = false;
            extra.alt = false;
            extra.meta = false;
            extra.caps_lock = false;
        }
    }
    for profile in &mut dictation.profiles {
        if profile.key_code.eq_ignore_ascii_case("CapsLock") || profile.caps_lock {
            profile.key_code.clear();
            profile.ctrl = false;
            profile.shift = false;
            profile.alt = false;
            profile.meta = false;
            profile.caps_lock = false;
        }
    }
    if subtitle.key_code.eq_ignore_ascii_case("CapsLock") || subtitle.caps_lock {
        subtitle.key_code.clear();
        subtitle.ctrl = false;
        subtitle.shift = false;
        subtitle.alt = false;
        subtitle.meta = false;
        subtitle.caps_lock = false;
    }
    for shortcut in [
        &mut assistant.translate_speech,
        &mut assistant.edit_selection,
        &mut assistant.ask,
    ] {
        if shortcut.caps_lock || shortcut.key_code.eq_ignore_ascii_case("CapsLock") {
            if shortcut.key_code.eq_ignore_ascii_case("KeyQ") && shortcut.caps_lock {
                shortcut.key_code = "KeyQ".into();
                shortcut.ctrl = true;
                shortcut.shift = false;
                shortcut.alt = true;
                shortcut.meta = false;
                shortcut.caps_lock = false;
            } else {
                shortcut.key_code.clear();
                shortcut.ctrl = false;
                shortcut.shift = false;
                shortcut.alt = false;
                shortcut.meta = false;
                shortcut.caps_lock = false;
            }
        }
    }
}

pub(crate) fn default_inject_method() -> String {
    if cfg!(target_os = "linux") {
        // Linux Wayland 下逐字输入不占用剪贴板，也避免部分应用粘贴快捷键不兼容。
        "type".to_string()
    } else {
        "paste".to_string()
    }
}

pub(crate) const MAX_DICTATION_PROFILES: usize = 100;
pub(crate) const MAX_DICTATION_SHORTCUT_PROFILES: usize = 8;
pub(crate) const MAX_DICTATION_EXTRA_SHORTCUTS: usize = 4;
pub(crate) const MAX_PROFILE_CONTEXT_NOTE_CHARS: usize = 500;

fn default_profile_enabled() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ProfileProcessingMode {
    #[default]
    Inherit,
    Raw,
    LocalOnly,
    SmartOnly,
    SmartAndLocal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ShortcutTriggerMode {
    #[default]
    Toggle,
    PressHold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ProfilePolishLevel {
    Light,
    Medium,
    High,
}

/// 统一的「听写方案」：支持按前台软件自动匹配、专属快捷键主动触发或二者同时启用；
/// 所有覆写项为 `None`（或 `Inherit`）时跟随全局设置。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DictationProfile {
    #[serde(default)]
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default = "default_profile_enabled")]
    pub(crate) enabled: bool,
    /// 按前台软件自动匹配的进程名列表，如 `Weixin.exe`，大小写不敏感。
    #[serde(default)]
    pub(crate) matchers: Vec<String>,
    /// 专属快捷键主键；为空表示未绑定快捷键。
    #[serde(default)]
    pub(crate) key_code: String,
    #[serde(default)]
    pub(crate) ctrl: bool,
    #[serde(default)]
    pub(crate) shift: bool,
    #[serde(default)]
    pub(crate) alt: bool,
    #[serde(default)]
    pub(crate) meta: bool,
    #[serde(default)]
    pub(crate) caps_lock: bool,
    #[serde(default)]
    pub(crate) trigger_mode: ShortcutTriggerMode,
    #[serde(default)]
    pub(crate) asr_model: Option<String>,
    #[serde(default)]
    pub(crate) smart_llm_provider_id: Option<String>,
    #[serde(default)]
    pub(crate) smart_llm_model: Option<String>,
    #[serde(default)]
    pub(crate) active_app_context_enabled: Option<bool>,
    #[serde(default)]
    pub(crate) active_app_context_redaction_enabled: Option<bool>,
    #[serde(default)]
    pub(crate) context_note: Option<String>,
    #[serde(default)]
    pub(crate) processing_mode: ProfileProcessingMode,
    #[serde(default)]
    pub(crate) polish_level: Option<ProfilePolishLevel>,
    #[serde(default)]
    pub(crate) smart_template_id: Option<String>,
    /// 自动识别意图覆盖：`None` 跟随全局，`Some(true)` 开启，`Some(false)` 仅听写。
    #[serde(default)]
    pub(crate) auto_intent_enabled: Option<bool>,
    #[serde(default)]
    pub(crate) smart_processing_min_chars: Option<u32>,
    #[serde(default)]
    pub(crate) inject_method: Option<String>,
}

impl Default for DictationProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            matchers: Vec::new(),
            key_code: String::new(),
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
            caps_lock: false,
            trigger_mode: ShortcutTriggerMode::Toggle,
            asr_model: None,
            smart_llm_provider_id: None,
            smart_llm_model: None,
            active_app_context_enabled: None,
            active_app_context_redaction_enabled: None,
            context_note: None,
            processing_mode: ProfileProcessingMode::Inherit,
            polish_level: None,
            smart_template_id: None,
            auto_intent_enabled: None,
            smart_processing_min_chars: None,
            inject_method: None,
        }
    }
}

impl DictationProfile {
    pub(crate) fn mods(&self) -> u8 {
        hotkey_mods(self.ctrl, self.shift, self.alt, self.meta, self.caps_lock)
    }

    pub(crate) fn press_hold_mode(&self) -> bool {
        self.trigger_mode == ShortcutTriggerMode::PressHold
    }

    pub(crate) fn has_shortcut(&self) -> bool {
        !self.key_code.trim().is_empty()
    }

    pub(crate) fn has_matchers(&self) -> bool {
        self.matchers.iter().any(|item| !item.trim().is_empty())
    }

    pub(crate) fn matches_app(&self, identity: &crate::active_app_context::AppIdentity) -> bool {
        let process_name = identity.process_name.to_lowercase();
        let app_name = identity.app_name.to_lowercase();
        self.matchers.iter().any(|matcher| {
            let matcher = matcher.trim().to_lowercase();
            !matcher.is_empty() && (matcher == process_name || matcher == app_name)
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExtraDictationShortcut {
    #[serde(default)]
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) key_code: String,
    #[serde(default)]
    pub(crate) ctrl: bool,
    #[serde(default)]
    pub(crate) shift: bool,
    #[serde(default)]
    pub(crate) alt: bool,
    #[serde(default)]
    pub(crate) meta: bool,
    #[serde(default)]
    pub(crate) caps_lock: bool,
    #[serde(default)]
    pub(crate) trigger_mode: ShortcutTriggerMode,
}

impl ExtraDictationShortcut {
    pub(crate) fn has_shortcut(&self) -> bool {
        !self.key_code.trim().is_empty()
    }

    pub(crate) fn mods(&self) -> u8 {
        hotkey_mods(self.ctrl, self.shift, self.alt, self.meta, self.caps_lock)
    }

    pub(crate) fn press_hold_mode(&self) -> bool {
        self.trigger_mode == ShortcutTriggerMode::PressHold
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DictationSettings {
    #[serde(default = "default_key_code")]
    pub(crate) key_code: String,
    #[serde(default = "default_linux_primary_modifier")]
    pub(crate) ctrl: bool,
    #[serde(default = "default_linux_primary_modifier")]
    pub(crate) shift: bool,
    #[serde(default)]
    pub(crate) alt: bool,
    #[serde(default)]
    pub(crate) meta: bool,
    #[serde(default)]
    pub(crate) caps_lock: bool,
    #[serde(default = "default_inject_method")]
    pub(crate) inject_method: String,
    #[serde(default)]
    pub(crate) press_hold_mode: bool,
    #[serde(default)]
    pub(crate) extra_shortcuts: Vec<ExtraDictationShortcut>,
    #[serde(default)]
    pub(crate) profiles: Vec<DictationProfile>,
}

impl Default for DictationSettings {
    fn default() -> Self {
        let (ctrl, shift) = if cfg!(target_os = "linux") {
            (true, true)
        } else {
            (false, false)
        };
        Self {
            key_code: default_key_code(),
            ctrl,
            shift,
            alt: false,
            meta: false,
            caps_lock: false,
            inject_method: default_inject_method(),
            press_hold_mode: false,
            extra_shortcuts: Vec::new(),
            profiles: Vec::new(),
        }
    }
}

pub(crate) fn dictation_mods(settings: &DictationSettings) -> u8 {
    hotkey_mods(
        settings.ctrl,
        settings.shift,
        settings.alt,
        settings.meta,
        settings.caps_lock,
    )
}

pub(crate) fn hotkey_mods(
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
    caps_lock: bool,
) -> u8 {
    let mut mods = 0u8;
    if ctrl {
        mods |= hotkey::MOD_CTRL;
    }
    if shift {
        mods |= hotkey::MOD_SHIFT;
    }
    if alt {
        mods |= hotkey::MOD_ALT;
    }
    if meta {
        mods |= hotkey::MOD_WIN;
    }
    if caps_lock {
        mods |= hotkey::MOD_CAPSLOCK;
    }
    mods
}

/// 应用语音输入热键；key_code 为空表示未设置，直接清除即可。
pub(crate) fn apply_dictation_hotkey(settings: &DictationSettings) -> Result<(), String> {
    let mut bindings = Vec::with_capacity(
        1 + MAX_DICTATION_EXTRA_SHORTCUTS + MAX_DICTATION_SHORTCUT_PROFILES,
    );
    if !settings.key_code.trim().is_empty() {
        let vk = hotkey::code_to_vk(&settings.key_code)
            .ok_or_else(|| format!("不支持的按键：{}", settings.key_code))?;
        bindings.push(hotkey::HotkeyBinding {
            vk,
            mods: dictation_mods(settings),
            profile_id: None,
            press_hold_mode: settings.press_hold_mode,
        });
    }
    for extra in settings
        .extra_shortcuts
        .iter()
        .filter(|extra| extra.has_shortcut())
    {
        let vk = hotkey::code_to_vk(&extra.key_code)
            .ok_or_else(|| format!("备用快捷键使用了不支持的按键：{}", extra.key_code))?;
        bindings.push(hotkey::HotkeyBinding {
            vk,
            mods: extra.mods(),
            profile_id: None,
            press_hold_mode: extra.press_hold_mode(),
        });
    }
    for profile in settings
        .profiles
        .iter()
        .filter(|profile| profile.enabled && profile.has_shortcut())
    {
        let vk = hotkey::code_to_vk(&profile.key_code)
            .ok_or_else(|| format!("听写方案「{}」使用了不支持的按键", profile.name))?;
        bindings.push(hotkey::HotkeyBinding {
            vk,
            mods: profile.mods(),
            profile_id: Some(profile.id.clone()),
            press_hold_mode: profile.press_hold_mode(),
        });
    }
    hotkey::set_hotkeys(&bindings)
}

#[cfg(test)]
mod dictation_settings_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_dictation_shortcut_matches_platform() {
        let settings = DictationSettings::default();
        #[cfg(target_os = "macos")]
        {
            assert_eq!(settings.key_code, "Fn");
            assert!(!settings.ctrl && !settings.shift);
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(settings.key_code, "Space");
            assert!(settings.ctrl && settings.shift);
        }
        #[cfg(windows)]
        {
            assert_eq!(settings.key_code, "CapsLock");
            assert!(!settings.ctrl && !settings.shift);
        }
        assert!(!settings.alt && !settings.meta);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn capslock_dictation_shortcut_migrates_to_platform_combo() {
        let mut settings = DictationSettings {
            key_code: "CapsLock".into(),
            ctrl: false,
            shift: false,
            ..Default::default()
        };
        let mut subtitle = SubtitleShortcutSettings::default();
        let mut assistant = crate::application::assistant::AssistantShortcutSettings::default();
        migrate_linux_shortcuts(&mut settings, &mut subtitle, &mut assistant);
        assert_eq!(settings.key_code, "Space");
        assert!(settings.ctrl && settings.shift);
    }

    #[test]
    fn dictation_settings_serde_defaults_match_platform_default() {
        let parsed: DictationSettings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(parsed, DictationSettings::default());
    }

    #[test]
    fn legacy_dictation_settings_default_to_empty_profiles() {
        let settings: DictationSettings = serde_json::from_value(json!({
            "key_code": "CapsLock",
            "inject_method": "paste"
        }))
        .unwrap();
        assert_eq!(settings.key_code, "CapsLock");
        assert!(settings.profiles.is_empty());
    }

    #[test]
    fn dictation_profile_uses_camel_case_nested_contract() {
        let settings: DictationSettings = serde_json::from_value(json!({
            "profiles": [{
                "id": "private-chat",
                "name": "私密聊天",
                "enabled": true,
                "matchers": ["Weixin.exe", "QQ.exe"],
                "keyCode": "F9",
                "processingMode": "smartOnly",
                "triggerMode": "pressHold",
                "asrModel": "local-sensevoice",
                "smartLlmProviderId": "local-polish-4b",
                "activeAppContextEnabled": false,
                "activeAppContextRedactionEnabled": true,
                "contextNote": "保持口语",
                "polishLevel": "light",
                "autoIntentEnabled": false,
                "smartProcessingMinChars": 0,
                "injectMethod": "type"
            }]
        }))
        .unwrap();
        let profile = &settings.profiles[0];
        assert_eq!(profile.matchers, vec!["Weixin.exe", "QQ.exe"]);
        assert_eq!(profile.processing_mode, ProfileProcessingMode::SmartOnly);
        assert_eq!(profile.trigger_mode, ShortcutTriggerMode::PressHold);
        assert_eq!(profile.asr_model.as_deref(), Some("local-sensevoice"));
        assert_eq!(profile.smart_llm_provider_id.as_deref(), Some("local-polish-4b"));
        assert_eq!(profile.active_app_context_enabled, Some(false));
        assert_eq!(profile.active_app_context_redaction_enabled, Some(true));
        assert_eq!(profile.context_note.as_deref(), Some("保持口语"));
        assert_eq!(profile.polish_level, Some(ProfilePolishLevel::Light));
        assert_eq!(profile.auto_intent_enabled, Some(false));
        assert_eq!(profile.smart_processing_min_chars, Some(0));
        assert_eq!(profile.inject_method.as_deref(), Some("type"));
    }

    #[test]
    fn minimal_profile_defaults_to_toggle_and_inherit() {
        let settings: DictationSettings = serde_json::from_value(json!({
            "profiles": [{
                "id": "minimal",
                "name": "最简方案"
            }]
        }))
        .unwrap();
        let profile = &settings.profiles[0];
        assert!(profile.enabled);
        assert_eq!(profile.trigger_mode, ShortcutTriggerMode::Toggle);
        assert_eq!(profile.processing_mode, ProfileProcessingMode::Inherit);
        assert!(!profile.has_shortcut());
        assert!(!profile.has_matchers());
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct SubtitleShortcutSettings {
    #[serde(default)]
    pub(crate) key_code: String,
    #[serde(default)]
    pub(crate) ctrl: bool,
    #[serde(default)]
    pub(crate) shift: bool,
    #[serde(default)]
    pub(crate) alt: bool,
    #[serde(default)]
    pub(crate) meta: bool,
    #[serde(default)]
    pub(crate) caps_lock: bool,
}

pub(crate) fn subtitle_shortcut_mods(settings: &SubtitleShortcutSettings) -> u8 {
    hotkey_mods(
        settings.ctrl,
        settings.shift,
        settings.alt,
        settings.meta,
        settings.caps_lock,
    )
}

/// 应用实时字幕热键；key_code 为空表示未设置，直接清除即可。
pub(crate) fn apply_subtitle_hotkey(settings: &SubtitleShortcutSettings) -> Result<(), String> {
    if settings.key_code.trim().is_empty() {
        hotkey::clear_subtitle_hotkey();
        return Ok(());
    }
    let vk = hotkey::code_to_vk(&settings.key_code)
        .ok_or_else(|| format!("不支持的按键：{}", settings.key_code))?;
    hotkey::set_subtitle_hotkey(vk, subtitle_shortcut_mods(settings))
}

pub(crate) const AUTOSTART_ARG: &str = "--autostarted";

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct StartupSettings {
    #[serde(default)]
    pub(crate) silent_start: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartupStatus {
    pub(crate) autostart: bool,
    pub(crate) silent_start: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionStatus {
    pub(crate) default_asr_provider: String,
}

pub(crate) use crate::asr_input::{
    AsrInputSender, AsrStreamHandle, AsrStreamInput, AsrStreamReceiver, RawAudioReceiver,
};
