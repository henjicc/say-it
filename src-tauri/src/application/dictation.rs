use crate::application::audio_session::{AudioLease, AudioOwner};
use crate::application::contract::{next_revision, DomainEventEnvelope};
use crate::commands::asr::{
    asr_stream_finish_inner, prepare_asr_stream_inner, stop_asr_stream_inner,
};
use crate::commands::dictation::{inject_text_inner, write_clipboard_text_inner};
use crate::commands::transcription::{transcription_cancel_inner, transcription_start_with_recording};
use crate::desktop::{
    attach_backend_mic_raw_with_preroll, attach_backend_mic_to_asr_inner, pause_backend_mic_inner,
    prepare_dictation_indicator, release_backend_mic_if_idle, release_backend_mic_inner,
    start_backend_mic_inner,
};
use crate::application::local_rules_engine::{
    apply_local_rules, validate_local_rule, ApplyOptions,
};
use crate::application::local_rules_schema::LocalRule;
use crate::prelude::*;
use crate::providers::alibabacloud::TranscriptionParams;
use crate::state::{
    DictationProfile, ProfileProcessingMode, RawAudioReceiver, RuntimeState,
};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tauri::AppHandle;

const DOMAIN_EVENT: &str = "domain-event";
mod processing;
mod delivery;
mod ime_bridge;
const FINALIZE_TIMEOUT_MS: u64 = 8_000;
/// 停止时识别模型还在加载：音频在排队，最多再等这么久让它加载完。
const MODEL_LOAD_WAIT: Duration = Duration::from_secs(60);
/// 松手后等选区读完的上限。选区在开始录音时就开始读，通常早已读完。
const INTENT_CONTEXT_WAIT: Duration = Duration::from_secs(2);
const CLIPBOARD_FALLBACK_NOTICE_MS: u64 = 3_200;
const MAX_SMART_TEMPLATES: usize = 50;
const MAX_SMART_PROCESSING_MIN_CHARS: u32 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DictationPhase {
    Idle,
    WaitingForVoice,
    Recording,
    Finishing,
    ProcessingFile,
    Injecting,
    Failed,
}

impl Default for DictationPhase {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DictationMode {
    Realtime,
    File,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DictationTrigger {
    #[default]
    Standard,
    FloatingOrb {
        target_confirmed: bool,
    },
    MouseGesture {
        target_confirmed: bool,
    },
}

impl DictationTrigger {
    fn is_floating_orb(self) -> bool {
        matches!(self, Self::FloatingOrb { .. } | Self::MouseGesture { .. })
    }

    fn target_confirmed(self) -> bool {
        matches!(
            self,
            Self::FloatingOrb {
                target_confirmed: true
            } | Self::MouseGesture {
                target_confirmed: true
            }
        )
    }

    fn is_mouse_gesture(self) -> bool {
        matches!(self, Self::MouseGesture { .. })
    }
}

fn select_activation_target(
    trigger: DictationTrigger,
    supplied: Option<crate::active_app_context::ActivationTarget>,
    current: Option<crate::active_app_context::ActivationTarget>,
) -> Option<crate::active_app_context::ActivationTarget> {
    if trigger.is_floating_orb() {
        supplied
    } else {
        supplied.or(current)
    }
}

#[derive(Clone, Copy)]
enum FloatingFallbackKind {
    Processing,
    Delivery,
}

#[derive(Debug, PartialEq, Eq)]
enum DeliveryOutcome {
    Injected,
    ClipboardFallback { delivery_error: String },
    Failed(String),
}

fn is_accessibility_permission_error(error: &str) -> bool {
    error.contains("辅助功能权限")
        || error.contains("輔助使用權限")
        || error.to_ascii_lowercase().contains("accessibility")
}

fn clipboard_delivery_outcome(
    delivery_error: String,
    clipboard_result: Result<(), String>,
) -> DeliveryOutcome {
    match clipboard_result {
        Ok(()) => DeliveryOutcome::ClipboardFallback { delivery_error },
        Err(clipboard_error) => DeliveryOutcome::Failed(match crate::i18n::current() {
            crate::i18n::Locale::En => format!("{delivery_error}; copying to clipboard also failed: {clipboard_error}"),
            crate::i18n::Locale::ZhHant => format!("{delivery_error}；寫入剪貼簿也失敗：{clipboard_error}"),
            crate::i18n::Locale::ZhHans => format!("{delivery_error}；写入剪贴板也失败：{clipboard_error}"),
        }),
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SmartTemplate {
    id: String,
    name: String,
    prompt: String,
}

/// 听写方案解析后实际生效的全链路会话配置。
#[derive(Clone, Debug)]
struct EffectivePostProcessing {
    local_rules_enabled: bool,
    smart_processing_enabled: bool,
    /// `0` 表示每次听写，正数表示达到该字符数才处理。
    smart_processing_min_chars: u32,
    smart_template_id: String,
    polish_level: Option<crate::application::smart_text::PolishLevel>,
    context_note: Option<String>,
    active_app_context_enabled: bool,
    /// 方案显式要求开启读屏时，覆盖普通软件黑名单（仍遵守系统级敏感密码框保护）。
    force_allow_blocked_context: bool,
    active_app_context_redaction_enabled: bool,
    auto_intent_enabled: bool,
    /// 方案显式要求开启自动意图识别时，覆盖全局忽略软件名单。
    force_allow_blocked_auto_intent: bool,
    /// 命中的方案名，仅用于调试日志与追踪。
    matched_profile: Option<String>,
    /// 是否由专属快捷键直接触发。
    matched_via_shortcut: bool,
}

impl EffectivePostProcessing {
    fn smart_overrides(&self) -> crate::application::smart_text::SmartOverrides<'_> {
        crate::application::smart_text::SmartOverrides {
            polish_level: self.polish_level,
            context_note: self.context_note.as_deref(),
        }
    }
}

/// 按「专属快捷键 > 前台软件匹配（自上而下）> 全局默认」解析本次会话命中的听写方案。
/// 当传入的快捷键方案 ID 已不存在或已停用时返回 `Err(())`，提示调用方忽略失效热键信号。
fn select_dictation_profile<'a>(
    profiles: &'a [DictationProfile],
    shortcut_profile_id: Option<&str>,
    identity: Option<&crate::active_app_context::AppIdentity>,
) -> Result<Option<(&'a DictationProfile, bool)>, ()> {
    if let Some(profile_id) = shortcut_profile_id {
        let profile = profiles
            .iter()
            .find(|profile| profile.enabled && profile.id == profile_id)
            .ok_or(())?;
        return Ok(Some((profile, true)));
    }
    let Some(identity) = identity else {
        return Ok(None);
    };
    Ok(profiles
        .iter()
        .find(|profile| profile.enabled && profile.matches_app(identity))
        .map(|profile| (profile, false)))
}

/// 将命中方案的模型覆写冻结进会话级配置副本。
fn apply_profile_model_overrides(prefs: &mut DictationPrefs, profile: Option<&DictationProfile>) {
    let Some(profile) = profile else { return };
    if let Some(asr) = profile.asr_model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        prefs.asr_model = asr.to_string();
    }
    if let Some(provider_id) = profile
        .smart_llm_provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        prefs.smart_llm_provider_id = provider_id.to_string();
        prefs.smart_llm_model = profile
            .smart_llm_model
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
    }
}
fn default_smart_auto_intent_disabled() -> Vec<String> {
    vec!["ask".into()]
}

fn intent_action_key(intent: crate::providers::local_llm::Intent) -> Option<&'static str> {
    use crate::providers::local_llm::Intent;
    match intent {
        Intent::Dictate => None,
        Intent::Edit => Some("edit"),
        Intent::Translate => Some("translate"),
        Intent::Define => Some("define"),
        Intent::Ask => Some("ask"),
    }
}

fn intent_disabled_in_list(disabled: &[String], key: &str) -> bool {
    disabled.iter().any(|item| item.trim().eq_ignore_ascii_case(key))
}

fn all_auto_intents_disabled(disabled: &[String]) -> bool {
    ["edit", "translate", "define", "ask"]
        .iter()
        .all(|key| intent_disabled_in_list(disabled, key))
}

fn normalize_app_token(raw: &str) -> String {
    let trimmed = raw.trim().to_lowercase();
    trimmed
        .strip_suffix(".exe")
        .or_else(|| trimmed.strip_suffix(".app"))
        .unwrap_or(&trimmed)
        .trim()
        .to_string()
}

fn app_matches_auto_intent_blocklist(
    identity: Option<&crate::active_app_context::AppIdentity>,
    blocked_apps: &[String],
) -> bool {
    let Some(identity) = identity else {
        return false;
    };
    let app = normalize_app_token(&identity.app_name);
    let process = normalize_app_token(&identity.process_name);
    if app.is_empty() && process.is_empty() {
        return false;
    }
    blocked_apps.iter().any(|entry| {
        let token = normalize_app_token(entry);
        !token.is_empty() && (token == app || token == process)
    })
}

fn app_blocked_from_context_probe(
    identity: Option<&crate::active_app_context::AppIdentity>,
    blocked_apps: &[String],
) -> bool {
    let Some(identity) = identity else {
        return false;
    };
    crate::active_app_context::is_blocked_app_name(&identity.process_name, blocked_apps)
        || crate::active_app_context::is_blocked_app_name(&identity.app_name, blocked_apps)
}

/// 当前听写设置是否允许该意图由自动意图识别触发（`dictationPrefs.smartAutoIntentDisabled`）。
/// 缺省排除 `ask`（智能助手），避免焦点误判或口述陈述句被劫持为智能助手提问。
pub(crate) fn auto_intent_allows(
    state: &RuntimeState,
    intent: crate::providers::local_llm::Intent,
) -> bool {
    let Some(key) = intent_action_key(intent) else {
        return true;
    };
    let disabled = state
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| {
            settings
                .dictation_prefs
                .get("smartAutoIntentDisabled")
                .and_then(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                })
        })
        .unwrap_or_else(default_smart_auto_intent_disabled);
    !intent_disabled_in_list(&disabled, key)
}

fn default_true_bool() -> bool {
    true
}

fn default_indicator_position() -> String {
    "bottom".into()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DictationPrefs {
    asr_model: String,
    keep_alive_ms: u64,
    /// 麦克风常开：应用启动后即保持打开，听写结束不自动释放，消除冷启延迟。
    mic_always_on: bool,
    /// 语音输入录音期间临时静音系统默认输出，避免背景音频串入麦克风。
    mute_system_audio: bool,
    cue_enabled: bool,
    cue_start: String,
    cue_end: String,
    cue_hold_enabled: bool,
    /// 提示音输出保持的分钟数，0 表示一直保持。
    cue_hold_minutes: u64,
    local_rules_enabled: bool,
    local_rules: Vec<LocalRule>,
    #[serde(default = "default_true_bool")]
    snippets_enabled: bool,
    #[serde(default = "default_true_bool")]
    snippets_homophone_match: bool,
    #[serde(default)]
    snippets: Vec<crate::application::snippets::QuickSnippet>,
    smart_processing_enabled: bool,
    smart_llm_provider_id: String,
    smart_llm_model: String,
    smart_processing_min_chars: u32,
    smart_template_id: String,
    smart_templates: Vec<SmartTemplate>,
    /// 智能处理时读取当前软件的文字作为上下文（含说话过程中的动态上下文、语音问答带上屏幕内容）。
    active_app_context_enabled: bool,
    active_app_context_redaction_enabled: bool,
    active_app_context_online_notice_dismissed: bool,
    active_app_context_ocr_model: String,
    active_app_context_ocr_approved_providers: Vec<String>,
    active_app_context_blocked_apps: Vec<String>,
    mic_device_id: String,
    dictation_silence_disconnect_enabled: bool,
    dictation_silence_disconnect_ms: u64,
    dictation_silence_threshold: f32,
    /// 本地模型包识别结果是否用标点模型补标点；未装标点模型包时不生效。
    local_punctuation_enabled: bool,
    /// 本地模型识别结果是否执行中文数字转阿拉伯数字（ITN），默认开启。
    local_itn_enabled: bool,
    /// 听写快捷键是否让本地整理模型自动识别改写、翻译、查词和提问。关闭时只做听写，
    /// 这些操作走助手各自的快捷键。
    smart_auto_intent: bool,
    /// 自动识别意图排除触发的能力（`edit` / `translate` / `define` / `ask`），默认排除 `ask`。
    #[serde(default = "default_smart_auto_intent_disabled")]
    smart_auto_intent_disabled: Vec<String>,
    /// 忽略自动意图识别的软件名单（进程名或应用名），命中时仅做听写。
    #[serde(default)]
    smart_auto_intent_blocked_apps: Vec<String>,
    /// 听写预览窗位置：`"bottom"`（默认）或 `"cursor"`（鼠标附近）。
    #[serde(default = "default_indicator_position")]
    indicator_position: String,
    /// 是否显示底部录音波形/处理中胶囊；关闭后仅保留实时文字预览。
    #[serde(default = "default_true_bool")]
    indicator_show_waveform: bool,
    #[serde(flatten)]
    dsp: DspParams,
}
impl Default for DictationPrefs {
    fn default() -> Self {
        Self {
            asr_model: crate::providers::registry::default_realtime_model().into(),
            keep_alive_ms: 600_000,
            mic_always_on: false,
            mute_system_audio: false,
            cue_enabled: true,
            cue_start: "beep-up".into(),
            cue_end: "beep-down".into(),
            cue_hold_enabled: true,
            cue_hold_minutes: 10,
            local_rules_enabled: false,
            local_rules: vec![],
            snippets_enabled: true,
            snippets_homophone_match: true,
            snippets: vec![],
            smart_processing_enabled: false,
            smart_llm_provider_id: "default".into(),
            smart_llm_model: String::new(),
            // 旧版本没有长度门槛，反序列化缺失字段时必须保持原有“每次听写”语义。
            smart_processing_min_chars: 0,
            smart_template_id: String::new(),
            smart_templates: vec![],
            active_app_context_enabled: true,
            active_app_context_redaction_enabled: true,
            active_app_context_online_notice_dismissed: false,
            active_app_context_ocr_model: String::new(),
            active_app_context_ocr_approved_providers: vec![],
            active_app_context_blocked_apps: vec![],
            mic_device_id: String::new(),
            dictation_silence_disconnect_enabled: true,
            dictation_silence_disconnect_ms: 5_000,
            dictation_silence_threshold: 0.0001,
            local_punctuation_enabled: true,
            local_itn_enabled: true,
            smart_auto_intent: false,
            smart_auto_intent_disabled: default_smart_auto_intent_disabled(),
            smart_auto_intent_blocked_apps: vec![],
            indicator_position: default_indicator_position(),
            indicator_show_waveform: true,
            dsp: DspParams::default(),
        }
    }
}

impl DictationPrefs {
    /// 结合命中的听写方案解析本次会话实际生效的配置；未命中方案时全部沿用全局设置。
    fn resolve_effective(
        &self,
        matched: Option<(&DictationProfile, bool)>,
    ) -> EffectivePostProcessing {
        let mut effective = EffectivePostProcessing {
            local_rules_enabled: self.local_rules_enabled,
            smart_processing_enabled: self.smart_processing_enabled,
            smart_processing_min_chars: self.smart_processing_min_chars,
            smart_template_id: self.smart_template_id.clone(),
            polish_level: None,
            context_note: None,
            active_app_context_enabled: self.active_app_context_enabled,
            force_allow_blocked_context: false,
            active_app_context_redaction_enabled: self.active_app_context_redaction_enabled,
            auto_intent_enabled: self.smart_auto_intent,
            force_allow_blocked_auto_intent: false,
            matched_profile: None,
            matched_via_shortcut: false,
        };
        let Some((profile, via_shortcut)) = matched else {
            return effective;
        };
        match profile.processing_mode {
            ProfileProcessingMode::Inherit => {}
            ProfileProcessingMode::Raw => {
                effective.local_rules_enabled = false;
                effective.smart_processing_enabled = false;
            }
            ProfileProcessingMode::LocalOnly => {
                effective.local_rules_enabled = true;
                effective.smart_processing_enabled = false;
            }
            ProfileProcessingMode::SmartOnly => {
                effective.local_rules_enabled = false;
                effective.smart_processing_enabled = true;
            }
            ProfileProcessingMode::SmartAndLocal => {
                effective.local_rules_enabled = true;
                effective.smart_processing_enabled = true;
            }
        }
        if let Some(min_chars) = profile.smart_processing_min_chars {
            effective.smart_processing_min_chars = min_chars;
        }
        if let Some(template_id) = profile
            .smart_template_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            effective.smart_template_id = template_id.to_string();
        }
        if let Some(level) = profile.polish_level {
            effective.polish_level = Some(level.into());
        }
        if let Some(note) = profile
            .context_note
            .as_deref()
            .map(str::trim)
            .filter(|note| !note.is_empty())
        {
            effective.context_note = Some(note.to_string());
        }
        if let Some(enabled) = profile.active_app_context_enabled {
            effective.active_app_context_enabled = enabled;
            effective.force_allow_blocked_context = enabled;
        }
        if let Some(redaction) = profile.active_app_context_redaction_enabled {
            effective.active_app_context_redaction_enabled = redaction;
        }
        if let Some(auto_intent) = profile.auto_intent_enabled {
            effective.auto_intent_enabled = auto_intent;
            effective.force_allow_blocked_auto_intent = auto_intent;
        }
        effective.matched_profile = Some(profile.name.clone());
        effective.matched_via_shortcut = via_shortcut;
        effective
    }
}

fn smart_text_char_count(text: &str) -> usize {
    text.trim().chars().count()
}

fn should_run_smart_processing(effective: &EffectivePostProcessing, text: &str) -> bool {
    should_run_smart_processing_with_intent(effective, text, None, false, false)
}

/// 识别无选区时明显的口述翻译短指令（如“翻译成英文：今天下雨了”“用日语说谢谢”“英语怎么说你好”），
/// 避免默认最少整理字数门槛把短口述翻译误当普通短句跳过。
fn looks_like_spoken_translate_instruction(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    const DIRECT_MARKERS: &[&str] = &["翻译", "翻譯", "译成", "譯成", "译为", "譯為"];
    if DIRECT_MARKERS.iter().any(|marker| trimmed.contains(marker)) {
        return true;
    }
    let ascii_lower = trimmed.to_ascii_lowercase();
    if ascii_lower.contains("translate")
        || ascii_lower.contains("in english")
        || ascii_lower.contains("to english")
    {
        return true;
    }
    const ACTION_MARKERS: &[&str] = &[
        "怎么说", "怎麼說", "用", "换成", "換成", "改成", "转成", "轉成", "转为", "轉為",
    ];
    const LANG_MARKERS: &[&str] = &[
        "英文", "英语", "英語", "日文", "日语", "日語", "韩文", "韩语", "韓文", "韓語",
        "法文", "法语", "法語", "德文", "德语", "德語", "中文", "西班牙文", "西班牙语",
        "西班牙語", "俄文", "俄语", "俄語", "粤语", "粵語",
    ];
    ACTION_MARKERS.iter().any(|marker| trimmed.contains(marker))
        && LANG_MARKERS.iter().any(|lang| trimmed.contains(lang))
}

/// 开启自动意图识别且有选区、焦点不可输入（且允许智能助手）或口述明确翻译指令（且允许翻译）时，
/// 豁免最少文本长度限制，避免被当成普通短听写直接覆盖选区或跳过意图识别。
fn intent_bypasses_min_chars(
    text: &str,
    intent: Option<&crate::application::assistant::IntentContext>,
    allow_ask: bool,
    allow_translate: bool,
) -> bool {
    intent.is_some_and(|ctx| {
        ctx.selection.is_some()
            || (!ctx.editable && allow_ask)
            || (allow_translate && looks_like_spoken_translate_instruction(text))
    })
}

fn should_run_smart_processing_with_intent(
    effective: &EffectivePostProcessing,
    text: &str,
    intent: Option<&crate::application::assistant::IntentContext>,
    allow_ask: bool,
    allow_translate: bool,
) -> bool {
    let char_count = smart_text_char_count(text);
    effective.smart_processing_enabled
        && char_count > 0
        && (effective.smart_processing_min_chars == 0
            || char_count >= effective.smart_processing_min_chars as usize
            || intent_bypasses_min_chars(text, intent, allow_ask, allow_translate))
}

/// 本地 OCR 不花钱，按下时就和录音并行识别，松开后不用再等；插件 OCR 可能按次计费，
/// 等识别出的文字达到智能处理的最少长度才提交。
fn should_defer_active_app_context_ocr(effective: &EffectivePostProcessing, ocr_is_plugin: bool) -> bool {
    cfg!(any(windows, target_os = "macos"))
        && ocr_is_plugin
        && effective.smart_processing_enabled
        && effective.smart_processing_min_chars > 0
}

fn resolve_inject_method(
    global_method: &str,
    profile: Option<&DictationProfile>,
) -> String {
    profile
        .and_then(|profile| profile.inject_method.as_deref())
        .filter(|method| *method == "paste" || *method == "type")
        .unwrap_or(global_method)
        .to_string()
}

type RawRecordingResult = Result<Option<crate::audio_wav::RecordedWav>, String>;

#[derive(Default)]
struct Session {
    delivery: delivery::DeliveryState,
    processing_cancellation: tokio_util::sync::CancellationToken,
    epoch: u64,
    phase: DictationPhase,
    mode: Option<DictationMode>,
    public_id: Option<String>,
    asr_session_id: Option<String>,
    file_job_id: Option<String>,
    committed: String,
    segment: String,
    recorded_samples: usize,
    sample_rate: u32,
    /// 停止并排空录音后冻结采样时长，避免把上传与识别耗时算进说话时长。
    recorded_ms: Option<u64>,
    injected_epoch: Option<u64>,
    lease: Option<AudioLease>,
    /// 录音期间持有的系统输出临时静音守卫；停止、取消、失败或覆盖会话时 Drop 自动恢复。
    mute_guard: Option<crate::desktop::SystemMuteGuard>,
    prefs: DictationPrefs,
    /// 本次听写按前台软件解析出的后处理配置；`None` 表示尚未开始，回落全局。
    effective: Option<EffectivePostProcessing>,
    /// 启动时冻结的注入方式，避免录音过程中修改设置影响当前会话。
    inject_method: String,
    trigger: DictationTrigger,
    /// 听写启动时的目标窗口。悬浮窗恢复操作会先重新激活它，再注入未处理原文。
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    app_identity: Option<crate::active_app_context::AppIdentity>,
    started_at: Option<Instant>,
    assistant_request: Option<crate::application::assistant::AssistantRequest>,
    history_allowed: bool,
    /// ASR 完成后立即落盘的记录；后续阶段只能更新它，不能覆盖原文或另建重复记录。
    history_id: Option<String>,
    error: Option<String>,
    pending_fallback: Option<PendingFallback>,
    last_voice_at: Option<Instant>,
    /// 最近一次出现新识别文字（文件模式为检测到说话）的时间，见 `IDLE_AUTO_STOP`。
    last_activity_at: Option<Instant>,
    /// 智能处理的开头预热已经发起过；无人声时断开会让识别会话重连多次，预热只在第一次时做。
    smart_prewarmed: bool,
    /// 本地整理模型已按读到的屏幕上下文预算过提示词开头，见 `warm_smart_processing_head`。
    smart_head_warmed: bool,
    silence_streaming: bool,
    raw_done: Option<tokio::sync::oneshot::Receiver<RawRecordingResult>>,
    temp_audio_path: Option<PathBuf>,
    /// 开启「保存历史录音」时暂存的本次录音 WAV；Drop 时自动清理临时文件。
    history_audio_wav: Option<crate::audio_wav::RecordedWav>,
    save_history_audio: bool,
    active_app_context: Option<crate::active_app_context::DictationContextCaptureHandle>,
    /// 最近一次同步到本地 ASR 动态热词时的屏幕上下文指纹，避免相同文本重复提取。
    last_screen_vocab_hash: Option<u64>,
    /// finalize 会把捕获句柄移出会话；保留独立令牌，让取消/会话替换仍能中断 OCR。
    active_app_context_cancellation: Option<crate::active_app_context::ContextCaptureCancellation>,
    /// 智能处理进行中时存在；用户点胶囊跳过时取消它，改为直接输出识别原文。
    smart_skip: Option<tokio_util::sync::CancellationToken>,
    /// 智能处理用支持意图的本地模型时，开始录音后读取的选区与焦点；读完前为 `None`。
    intent_context: Option<tokio::sync::watch::Receiver<Option<crate::application::assistant::IntentContext>>>,
    /// 在主窗口演示区原地试说时为真：不弹出桌面听写胶囊，实时波形改发主窗口驱动演示胶囊。
    inline_demo: bool,
    /// 内置输入法原生流式上屏与双轨降级控制器。
    ime_bridge: Option<ime_bridge::VoiceImeController>,
}

#[derive(Clone, Debug)]
struct PendingFallback {
    text: String,
    method: String,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
}

impl Session {
    fn is_current(&self, epoch: u64) -> bool {
        self.epoch == epoch
    }

    fn claim_injection(&mut self, epoch: u64) -> bool {
        if !self.is_current(epoch) || self.injected_epoch == Some(epoch) || self.delivery.failed() {
            return false;
        }
        self.injected_epoch = Some(epoch);
        self.delivery.finish();
        true
    }

    fn mark_failed(&mut self, error: String, pending_fallback: Option<PendingFallback>) {
        self.processing_cancellation.cancel();
        self.phase = DictationPhase::Failed;
        self.raw_done.take();
        self.error = Some(error);
        self.pending_fallback = pending_fallback;
    }

    fn begin_pending_fallback(&mut self) -> Result<PendingFallback, String> {
        if self.phase != DictationPhase::Failed {
            return Err("当前没有可恢复的失败语音输入".into());
        }
        let pending = self
            .pending_fallback
            .clone()
            .ok_or_else(|| "本次失败没有可输入的未处理原文".to_string())?;
        self.phase = DictationPhase::Injecting;
        self.error = None;
        Ok(pending)
    }
}

pub(crate) struct DictationRuntime {
    session: Arc<Mutex<Session>>,
    operation: Arc<tokio::sync::Mutex<()>>,
    epochs: AtomicU64,
    changed: Arc<tokio::sync::Notify>,
    inline_demo: AtomicBool,
}

#[derive(Default)]
pub(crate) struct StartCancellation {
    pub(crate) follow_up: bool,
    cancelled: AtomicBool,
    started: AtomicBool,
    started_epoch: AtomicU64,
}

impl StartCancellation {
    pub(crate) fn new(follow_up: bool) -> Self {
        Self { follow_up, ..Self::default() }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn has_started(&self) -> bool {
        self.started.load(Ordering::SeqCst)
    }

    fn try_start(&self) -> bool {
        if self.is_cancelled() {
            return false;
        }
        self.started.store(true, Ordering::SeqCst);
        !self.is_cancelled()
    }

    pub(crate) fn cancel(&self) -> bool {
        self.cancelled.store(true, Ordering::SeqCst);
        self.has_started()
    }

    fn attach_epoch(&self, epoch: u64) {
        self.started_epoch.store(epoch, Ordering::SeqCst);
    }

    fn started_epoch(&self) -> Option<u64> {
        let epoch = self.started_epoch.load(Ordering::SeqCst);
        (epoch != 0).then_some(epoch)
    }
}

impl Default for DictationRuntime {
    fn default() -> Self {
        Self {
            session: Arc::new(Mutex::new(Session::default())),
            operation: Arc::new(tokio::sync::Mutex::new(())),
            epochs: AtomicU64::new(0),
            changed: Arc::new(tokio::sync::Notify::new()),
            inline_demo: AtomicBool::new(false),
        }
    }
}

impl DictationRuntime {
    pub(crate) fn current_dsp_params(&self) -> DspParams {
        self.session
            .lock()
            .map(|session| session.prefs.dsp.clone())
            .unwrap_or_default()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DictationSnapshot {
    phase: DictationPhase,
    session_id: Option<String>,
    text: String,
    error: Option<String>,
    active_app_context: Option<crate::active_app_context::ActiveAppContextSummary>,
}

pub(crate) fn initialize(app: AppHandle) {
    let changed = app.state::<RuntimeState>().dictation_runtime.changed.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            changed.notified().await;
            delivery::flush(&app).await;
        }
    });
}

pub(crate) fn request_toggle_with_profile(app: AppHandle, profile_id: Option<String>) {
    let activation_target = crate::active_app_context::activation_target();
    tauri::async_runtime::spawn(async move {
        if let Err(e) =
            toggle_from_shortcut(app.clone(), activation_target, profile_id, None).await
        {
            present_runtime_error(&app, e).await;
        }
    });
}
pub(crate) fn request_start_with_profile_guarded(
    app: AppHandle,
    profile_id: Option<String>,
    cancellation: Arc<StartCancellation>,
) {
    let activation_target = crate::active_app_context::activation_target();
    tauri::async_runtime::spawn(async move {
        if cancellation.is_cancelled() {
            return;
        }
        let result =
            toggle_from_shortcut(app.clone(), activation_target, profile_id, Some(&cancellation))
                .await;
        if cancellation.is_cancelled() {
            return;
        }
        if let Err(e) = result {
            present_runtime_error(&app, e).await;
        }
    });
}
pub(crate) fn request_stop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(e) = stop(app.clone()).await {
            present_runtime_error(&app, e).await;
        }
    });
}
pub(crate) fn request_cancel(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        if let Err(e) = cancel(app.clone()).await {
            publish_state(&app, Some(e));
        }
    });
}

pub(crate) fn request_cancel_started(app: AppHandle, cancellation: Arc<StartCancellation>) {
    tauri::async_runtime::spawn(async move {
        let result = cancel_session(app.clone(), None, Some(&cancellation)).await;
        if let Err(e) = result {
            publish_state(&app, Some(e));
        }
    });
}

pub(crate) fn is_active(app: &AppHandle) -> bool {
    app.state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map(|session| !matches!(session.phase, DictationPhase::Idle | DictationPhase::Failed))
        .unwrap_or(false)
}

pub(crate) fn is_floating_orb_active(app: &AppHandle) -> bool {
    app.state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map(|session| {
            session.trigger.is_floating_orb()
                && !matches!(session.phase, DictationPhase::Idle | DictationPhase::Failed)
        })
        .unwrap_or(false)
}

pub(crate) fn is_mouse_gesture_recording(app: &AppHandle) -> bool {
    app.state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map(|session| {
            session.trigger.is_mouse_gesture()
                && matches!(
                    session.phase,
                    DictationPhase::WaitingForVoice | DictationPhase::Recording
                )
        })
        .unwrap_or(false)
}

fn present_request_error(app: &AppHandle, error: String) {
    let can_present = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map(|mut session| {
            if !matches!(session.phase, DictationPhase::Idle | DictationPhase::Failed) {
                return false;
            }
            session.mark_failed(error.clone(), None);
            true
        })
        .unwrap_or(false);
    publish_state(app, Some(error.clone()));
    if can_present {
        if crate::desktop::native_dictation_indicator_enabled() {
            let _ = crate::desktop::show_dictation_indicator_notice(app, truncate_notice(&error));
        } else {
            let _ = crate::desktop::show_dictation_indicator_error(app, error, false);
        }
    }
}

fn present_floating_request_error(app: &AppHandle, error: String) {
    if let Ok(mut session) = app.state::<RuntimeState>().dictation_runtime.session.lock() {
        if matches!(session.phase, DictationPhase::Idle | DictationPhase::Failed) {
            session.mark_failed(error.clone(), None);
        }
    }
    publish_state(app, Some(error.clone()));
    crate::desktop::complete_floating_orb(app.clone(), "error", error, 3000);
}

async fn present_runtime_error(app: &AppHandle, error: String) {
    let active_epoch = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .ok()
        .and_then(|session| {
            (!matches!(session.phase, DictationPhase::Idle | DictationPhase::Failed))
                .then_some(session.epoch)
        });
    if let Some(epoch) = active_epoch {
        let _ = fail(app.clone(), epoch, error).await;
    } else {
        present_request_error(app, error);
    }
}

#[tauri::command]
pub(crate) async fn dictation_toggle(app: AppHandle) -> Result<(), String> {
    let result = toggle(app.clone(), None, None, None).await;
    if let Err(error) = &result {
        present_runtime_error(&app, error.clone()).await;
    }
    result
}
#[tauri::command]
pub(crate) async fn dictation_start(app: AppHandle) -> Result<(), String> {
    let result = start(app.clone(), None, None, None).await;
    if let Err(error) = &result {
        present_runtime_error(&app, error.clone()).await;
    }
    result
}
#[tauri::command]
pub(crate) async fn dictation_stop(app: AppHandle) -> Result<(), String> {
    let result = stop(app.clone()).await;
    if let Err(error) = &result {
        present_runtime_error(&app, error.clone()).await;
    }
    result
}
#[tauri::command]
pub(crate) async fn dictation_cancel(app: AppHandle) -> Result<(), String> {
    cancel(app).await
}

#[tauri::command]
pub(crate) async fn dictation_use_raw_text(app: AppHandle) -> Result<(), String> {
    use_pending_fallback(app).await
}
/// 当前可切换的软件列表，供「按软件配置规则」选择目标。仅读取窗口元信息，
/// 不读取窗口内容，与上下文黑名单无关。
#[tauri::command]
pub(crate) fn list_running_apps() -> Vec<crate::active_app_context::AppIdentity> {
    crate::active_app_context::list_running_apps()
}

#[tauri::command]
pub(crate) fn get_dictation_runtime(
    state: tauri::State<'_, RuntimeState>,
) -> Result<DictationSnapshot, String> {
    snapshot(&state)
}

#[tauri::command]
pub(crate) fn set_dictation_inline_demo(
    state: tauri::State<'_, RuntimeState>,
    active: bool,
) {
    state.dictation_runtime.inline_demo.store(active, Ordering::Release);
}

#[tauri::command]
pub(crate) fn preview_dictation_cue(app: AppHandle, kind: String, which: String) -> Result<(), String> {
    if which != "start" && which != "end" {
        return Err("未知提示音位置".into());
    }
    if kind == "none" {
        return Ok(());
    }
    // 输出流常驻时播放不再查默认设备，试听前先检查一次，换了设备也从新设备播出。
    crate::desktop::warm_cue_output();
    if crate::desktop::play_native_cue(&app, &kind, &which) {
        return Ok(());
    }
    let _ = app.emit_to(
        "main",
        "dictation-play-cue",
        json!({ "which": which, "kind": kind }),
    );
    Ok(())
}

/// 用户在语音输入里选的麦克风；没选时为 `None`，用系统默认设备。其他录音功能沿用它。
pub(crate) fn preferred_mic_device(state: &RuntimeState) -> Result<Option<String>, String> {
    Ok(current_prefs(state)?.mic_device())
}

impl DictationPrefs {
    fn mic_device(&self) -> Option<String> {
        Some(self.mic_device_id.clone()).filter(|id| !id.trim().is_empty())
    }
}

fn current_prefs(state: &RuntimeState) -> Result<DictationPrefs, String> {
    serde_json::from_value(
        state
            .app_settings
            .lock()
            .map_err(|_| "应用配置锁失败")?
            .dictation_prefs
            .clone(),
    )
    .map_err(|e| format!("语音输入配置无效：{e}"))
}

/// 开发者页标出当前模型用：智能处理选的供应商和模型，模型为空表示用供应商配置里的模型。
pub(crate) fn smart_llm_selection(state: &RuntimeState) -> Result<(String, String), String> {
    let prefs = current_prefs(state)?;
    Ok((prefs.smart_llm_provider_id, prefs.smart_llm_model))
}

/// 开发者对比测试用：当前生效的智能处理模板、供应商和模型。
pub(crate) fn smart_test_defaults(state: &RuntimeState) -> Result<(String, String, String), String> {
    let prefs = current_prefs(state)?;
    let template = prefs
        .smart_templates
        .iter()
        .find(|template| template.id == prefs.smart_template_id)
        .ok_or("当前智能处理模板不存在")?
        .prompt
        .clone();
    Ok((template, prefs.smart_llm_provider_id, prefs.smart_llm_model))
}

fn snapshot(state: &RuntimeState) -> Result<DictationSnapshot, String> {
    let s = state
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?;
    Ok(DictationSnapshot {
        phase: s.phase,
        session_id: s.public_id.clone(),
        text: format!("{}{}", s.committed, s.segment),
        error: s.error.clone(),
        active_app_context: state.active_app_context.latest_summary(),
    })
}

pub(crate) fn domain_snapshot(
    state: &RuntimeState,
) -> Result<crate::application::contract::DomainSnapshot, String> {
    use crate::application::contract::{DomainRunState, DomainSnapshot};
    let s = state
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?;
    let run_state = match s.phase {
        DictationPhase::Idle => DomainRunState::Idle,
        DictationPhase::Finishing | DictationPhase::ProcessingFile | DictationPhase::Injecting => {
            DomainRunState::Stopping
        }
        DictationPhase::Failed => DomainRunState::Failed,
        DictationPhase::WaitingForVoice | DictationPhase::Recording => DomainRunState::Running,
    };
    Ok(DomainSnapshot {
        state: run_state,
        session_id: s.public_id.clone(),
    })
}

async fn toggle(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    shortcut_profile_id: Option<String>,
    cancellation: Option<&StartCancellation>,
) -> Result<(), String> {
    let phase = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .phase;
    match phase {
        DictationPhase::Idle | DictationPhase::Failed => {
            start(app, activation_target, shortcut_profile_id, cancellation).await
        }
        DictationPhase::WaitingForVoice | DictationPhase::Recording => stop(app).await,
        _ => Ok(()),
    }
}

fn should_route_shortcut_to_floating_orb(phase: DictationPhase, enabled: bool) -> bool {
    enabled && matches!(phase, DictationPhase::Idle | DictationPhase::Failed)
}

fn shortcut_uses_floating_orb(app: &AppHandle, phase: DictationPhase) -> bool {
    let enabled = app
        .state::<RuntimeState>()
        .floating_orb
        .lock()
        .map(|settings| settings.enabled)
        .unwrap_or(false);
    should_route_shortcut_to_floating_orb(phase, enabled)
}

async fn toggle_from_shortcut(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    shortcut_profile_id: Option<String>,
    cancellation: Option<&StartCancellation>,
) -> Result<(), String> {
    crate::desktop::native_test::end();
    let phase = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .phase;
    // 回答窗拿着焦点时，听写快捷键用来语音追问；结束仍走下面的 toggle 与松开停止。
    if matches!(phase, DictationPhase::Idle | DictationPhase::Failed)
        && cancellation.map_or_else(crate::desktop::native_answer::hotkey_follows_up, |c| c.follow_up)
    {
        return crate::application::assistant::start_follow_up_voice(app, true).await;
    }
    if !shortcut_uses_floating_orb(&app, phase) {
        return toggle(app, activation_target, shortcut_profile_id, cancellation).await;
    }

    crate::desktop::sync_floating_orb_window(&app)?;
    if cancellation.is_none() {
        crate::desktop::set_floating_orb_phase(&app, "recording", "聆听中…");
    }
    let target_confirmed = activation_target.is_some();
    if let Err(error) = start_internal(
        app.clone(),
        activation_target,
        shortcut_profile_id,
        None,
        DictationTrigger::FloatingOrb { target_confirmed },
        cancellation,
    )
    .await
    {
        present_floating_request_error(&app, error);
    }
    Ok(())
}

async fn start(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    shortcut_profile_id: Option<String>,
    cancellation: Option<&StartCancellation>,
) -> Result<(), String> {
    start_internal(
        app,
        activation_target,
        shortcut_profile_id,
        None,
        DictationTrigger::Standard,
        cancellation,
    )
    .await
}

pub(crate) async fn start_assistant(
    app: AppHandle,
    request: crate::application::assistant::AssistantRequest,
) -> Result<(), String> {
    start_internal(
        app,
        request.target,
        None,
        Some(request),
        DictationTrigger::Standard,
        None,
    )
    .await
}

pub(crate) async fn start_from_floating_orb(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    target_confirmed: bool,
) -> Result<(), String> {
    start_internal(
        app,
        activation_target,
        None,
        None,
        DictationTrigger::FloatingOrb { target_confirmed },
        None,
    )
    .await
}

pub(crate) async fn start_from_mouse_gesture(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    target_confirmed: bool,
) -> Result<(), String> {
    start_internal(
        app,
        activation_target,
        None,
        None,
        DictationTrigger::MouseGesture { target_confirmed },
        None,
    )
    .await
}

pub(crate) async fn stop_from_floating_orb(app: AppHandle) -> Result<(), String> {
    let floating = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .trigger
        .is_floating_orb();
    if !floating {
        return Err("当前语音输入不是由悬浮球启动".into());
    }
    stop(app).await
}

pub(crate) async fn cancel_from_floating_orb(app: AppHandle) -> Result<(), String> {
    let floating = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .trigger
        .is_floating_orb();
    if !floating || !is_active(&app) {
        return Err("当前没有悬浮球语音输入可取消".into());
    }
    cancel(app).await
}

pub(crate) async fn stop_assistant_follow_up(app: AppHandle) -> Result<(), String> {
    let is_follow_up = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .assistant_request
        .as_ref()
        .is_some_and(|request| request.follow_up);
    if !is_follow_up {
        return Err("当前没有正在识别的语音追问".into());
    }
    stop(app).await
}

pub(crate) async fn cancel_assistant_if_active(app: AppHandle) -> Result<(), String> {
    let active = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .assistant_request
        .is_some();
    if active {
        cancel(app).await
    } else {
        Ok(())
    }
}

/// 会话开始后才失败的请求（麦克风占用、ASR 建连失败）不经过 fail_internal，各入口又各自
/// 处理错误，所以在这里统一补终态事件，否则这次会话在日志里有始无终。已有会话在进行时的
/// 拒绝（例如语音追问撞上听写）不是那个会话的终态，不记。
async fn start_internal(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    shortcut_profile_id: Option<String>,
    assistant_request: Option<crate::application::assistant::AssistantRequest>,
    trigger: DictationTrigger,
    cancellation: Option<&StartCancellation>,
) -> Result<(), String> {
    let result = start_session(
        app.clone(),
        activation_target,
        shortcut_profile_id,
        assistant_request,
        trigger,
        cancellation,
    )
    .await;
    if let Err(error) = &result {
        let no_active_session = app
            .state::<RuntimeState>()
            .dictation_runtime
            .session
            .lock()
            .is_ok_and(|session| {
                matches!(session.phase, DictationPhase::Idle | DictationPhase::Failed)
            });
        if no_active_session {
            crate::application::diagnostics::event(
                "warn",
                crate::application::diagnostics::DICTATION_REQUEST_FAILED,
                serde_json::json!({ "detail": error }),
            );
        }
    }
    result
}

fn uses_cursor_capsule(
    request: Option<&crate::application::assistant::AssistantRequest>,
) -> bool {
    request.is_some_and(|r| {
        r.action == crate::application::assistant::AssistantAction::Ask && !r.follow_up
    }) && crate::desktop::native_answer::native_answer_enabled()
}

async fn start_session(
    app: AppHandle,
    activation_target: Option<crate::active_app_context::ActivationTarget>,
    shortcut_profile_id: Option<String>,
    assistant_request: Option<crate::application::assistant::AssistantRequest>,
    trigger: DictationTrigger,
    cancellation: Option<&StartCancellation>,
) -> Result<(), String> {
    let start_requested_at = Instant::now();
    let inline_follow_up = assistant_request
        .as_ref()
        .is_some_and(|request| request.follow_up);
    let cursor_capsule = uses_cursor_capsule(assistant_request.as_ref());
    let current_target = (!trigger.is_floating_orb() && !cfg!(feature = "performance-acceptance"))
        .then(crate::active_app_context::activation_target)
        .flatten();
    let activation_target = select_activation_target(trigger, activation_target, current_target);
    let history_allowed = activation_target
        .and_then(|target| crate::active_app_context::target_is_sensitive(target).ok())
        .is_some_and(|sensitive| !sensitive);
    let state = app.state::<RuntimeState>();
    let operation = state.dictation_runtime.operation.clone();
    let _guard = operation.lock().await;
    if cancellation.is_some_and(StartCancellation::is_cancelled) {
        return Ok(());
    }
    let phase = state
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?
        .phase;
    if !matches!(phase, DictationPhase::Idle | DictationPhase::Failed) {
        if inline_follow_up {
            return Err("当前有其他语音识别任务正在进行".into());
        }
        return Ok(());
    }
    if let Some(guard) = cancellation {
        if !guard.try_start() {
            return Ok(());
        }
    }
    crate::application::final_draft::cancel_current(&app, "newDictationStarted");
    let prefs_value = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败")?
        .dictation_prefs
        .clone();
    let mut prefs: DictationPrefs =
        serde_json::from_value(prefs_value).map_err(|e| format!("语音输入配置无效：{e}"))?;
    let dictation_settings = state
        .dictation
        .lock()
        .map_err(|_| "听写快捷键配置锁失败")?
        .clone();
    // 先解析前台软件与命中听写方案，再冻结模型与后处理配置，避免后续静音断流/读屏/预热读到未覆写的值。
    let app_identity = activation_target.and_then(crate::active_app_context::app_identity);
    let matched_profile = if assistant_request.is_some() {
        None
    } else {
        match select_dictation_profile(
            &dictation_settings.profiles,
            shortcut_profile_id.as_deref(),
            app_identity.as_ref(),
        ) {
            Ok(matched) => matched,
            Err(()) => {
                if let Some(profile_id) = shortcut_profile_id.as_deref() {
                    dlog!("[dictation] 忽略已失效的听写方案快捷键信号：{profile_id}");
                }
                return Ok(());
            }
        }
    };
    let global_asr_before = prefs.asr_model.clone();
    let global_llm_provider_before = prefs.smart_llm_provider_id.clone();
    let global_llm_model_before = prefs.smart_llm_model.clone();
    apply_profile_model_overrides(&mut prefs, matched_profile.map(|(profile, _)| profile));
    // 纯本地模式下，听写方案里单独指定的在线识别或在线大模型不得越权联网：自动沿用全局纯本地槽位。
    if crate::application::execution_mode::is_local_only(&state) {
        if prefs.asr_model != global_asr_before
            && !crate::application::execution_mode::is_local_asr_model_for_mode(
                &state,
                &prefs.asr_model,
            )
        {
            prefs.asr_model = global_asr_before;
        }
        if prefs.smart_llm_provider_id != global_llm_provider_before
            && !crate::application::smart_text::is_local_polish_provider(
                &state,
                &prefs.smart_llm_provider_id,
            )
        {
            prefs.smart_llm_provider_id = global_llm_provider_before;
            prefs.smart_llm_model = global_llm_model_before;
        }
    }
    if prefs.asr_model.trim().is_empty() {
        prefs.asr_model = crate::providers::registry::default_realtime_model().into();
        dlog!("[dictation] 检测到空的听写模型配置，已回退到默认实时模型");
    }
    if prefs.cue_enabled
        && (prefs.cue_start != "none" || (prefs.cue_end != "none" && prefs.cue_hold_enabled))
    {
        crate::desktop::warm_cue_output();
    }
    if crate::commands::asr::is_local_asr_model(&state, &prefs.asr_model) {
        prefs.dictation_silence_disconnect_enabled = false;
    }
    validate_rules(&prefs)?;
    crate::application::snippets::validate_snippets(&prefs.snippets)?;
    validate_smart_processing(&prefs)?;
    let inject_method = resolve_inject_method(
        &dictation_settings.inject_method,
        matched_profile.map(|(profile, _)| profile),
    );
    let epoch = state
        .dictation_runtime
        .epochs
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    if let Some(guard) = cancellation {
        guard.attach_epoch(epoch);
        if guard.is_cancelled() {
            return Ok(());
        }
        if trigger.is_floating_orb() {
            crate::desktop::set_floating_orb_phase(&app, "recording", "聆听中…");
        }
    }
    // 会话生命周期事件：有始有终才健康。曾经出现过会话无声消失（无完成/失败/
    // 取消任何记录）导致首次听写没有注入也没有剪贴板回退，靠这组事件定位。
    crate::application::diagnostics::event(
        "info",
        "dictation.sessionStarted",
        serde_json::json!({
            "sessionId": epoch,
            "floatingOrb": trigger.is_floating_orb(),
            "mouseGesture": trigger.is_mouse_gesture(),
            "targetCaptured": activation_target.is_some(),
        }),
    );
    let effective = prefs.resolve_effective(matched_profile);
    validate_effective_post_processing(&prefs, &effective)?;
    if let Some(identity) = &app_identity {
        crate::development_debug_log(
            "dictation",
            format_args!(
                "前台软件={}（{}），命中方案={}（{}），ASR={}，LLM={}/{}，读屏={}，脱敏={}，本地处理={}，智能处理={}，最少字符数={}，模板={}，注入方式={}",
                identity.app_name,
                identity.process_name,
                effective.matched_profile.as_deref().unwrap_or("全局默认"),
                if effective.matched_via_shortcut { "专属快捷键" } else { "前台软件/主快捷键" },
                prefs.asr_model,
                prefs.smart_llm_provider_id,
                prefs.smart_llm_model,
                effective.active_app_context_enabled,
                effective.active_app_context_redaction_enabled,
                effective.local_rules_enabled,
                effective.smart_processing_enabled,
                effective.smart_processing_min_chars,
                effective.smart_template_id,
                inject_method,
            ),
        );
    }
    let smart_is_local = crate::application::smart_text::is_local_polish_provider(
        &state,
        &prefs.smart_llm_provider_id,
    );
    let effective_smart_prewarm = should_prewarm_smart_eagerly(
        effective.smart_processing_enabled,
        effective.smart_processing_min_chars,
        smart_is_local,
        assistant_request.is_none(),
    );
    // 软件上下文（截图、OCR）等录音启动之后再开始，见下方 trace.recordingReady 之后。
    // 语音问答在开启软件上下文时一并采集当前窗口内容（Windows 另含动态上下文），让无视觉模型或关截图时有回退。
    let needs_context = match &assistant_request {
        None => {
            effective.active_app_context_enabled
                && effective.smart_processing_enabled
                && (crate::application::smart_text::is_local_polish_provider(
                    &state,
                    &prefs.smart_llm_provider_id,
                ) || prefs
                    .smart_templates
                    .iter()
                    .find(|template| template.id == effective.smart_template_id)
                    .is_some_and(|template| {
                        crate::application::smart_text::requires_active_app_context(&template.prompt)
                    }))
        }
        Some(request) => {
            prefs.active_app_context_enabled
                && request.action == crate::application::assistant::AssistantAction::Ask
                && !request.follow_up
        }
    };
    let context_blocked_apps = if effective.force_allow_blocked_context && assistant_request.is_none() {
        Vec::new()
    } else {
        prefs.active_app_context_blocked_apps.clone()
    };
    let context_capture = if needs_context {
        activation_target
            .map(|target| {
                let ocr_provider = resolve_active_app_context_ocr_provider(
                    &state,
                    &prefs.active_app_context_ocr_model,
                    &prefs.active_app_context_ocr_approved_providers,
                );
                let defer_ocr = assistant_request.is_none()
                    && should_defer_active_app_context_ocr(
                        &effective,
                        matches!(ocr_provider, crate::providers::capabilities::OcrProvider::Plugin { .. }),
                    );
                (target, ocr_provider, defer_ocr)
            })
    } else {
        None
    };
    // 悬浮球的结果总是按听写插入，不读选区；命中自动意图忽略名单、敏感软件/上下文忽略名单或全部意图均已排除时同样按纯听写处理。
    let auto_intent_blocked_by_app = (!effective.force_allow_blocked_auto_intent
        && app_matches_auto_intent_blocklist(
            app_identity.as_ref(),
            &prefs.smart_auto_intent_blocked_apps,
        ))
        || (!effective.force_allow_blocked_context
            && app_blocked_from_context_probe(app_identity.as_ref(), &context_blocked_apps));
    let intent_target = activation_target.filter(|_| {
        effective.auto_intent_enabled
            && !auto_intent_blocked_by_app
            && !all_auto_intents_disabled(&prefs.smart_auto_intent_disabled)
            && effective.smart_processing_enabled
            && assistant_request.is_none()
            && !trigger.is_floating_orb()
            && crate::application::smart_text::auto_intent_supported(
                &state,
                &prefs.smart_llm_provider_id,
                &prefs.smart_llm_model,
                &effective.smart_template_id,
            )
    });
    let info = crate::providers::registry::model_info(&prefs.asr_model)
        .cloned()
        .or_else(|| {
            state
                .plugin_registry
                .lock()
                .ok()
                .and_then(|plugins| plugins.model(&prefs.asr_model).cloned())
        })
        .ok_or_else(|| format!("语音输入模型未登记：{}", prefs.asr_model))?;
    let mode = if info.scenes.iter().any(|s| s == "dictationFile") {
        DictationMode::File
    } else {
        DictationMode::Realtime
    };
    if mode == DictationMode::Realtime {
        crate::application::plugin_management::refresh_browser_session_before_recording(
            &app,
            &state,
            &prefs.asr_model,
        )
        .await?;
    }
    crate::desktop::native_test::end();
    let lease = state.audio_session.acquire(AudioOwner::Dictation)?;
    state.audio_session.attach(&lease, "dictation")?;
    let mic = match start_backend_mic_inner(prefs.mic_device(), &state, &lease) {
        Ok(mic) => mic,
        Err(error) => {
            let _ = state.audio_session.release(&lease);
            return Err(error);
        }
    };
    let defer_system_mute = prefs.mute_system_audio
        && crate::desktop::system_mute_affects_own_cues()
        && prefs.cue_enabled
        && prefs.cue_start != "none";
    let mute_guard = if prefs.mute_system_audio && !defer_system_mute {
        crate::desktop::acquire_system_mute()
    } else {
        None
    };
    let public_id = Uuid::new_v4().to_string();
    let inline_demo = !inline_follow_up
        && state.dictation_runtime.inline_demo.load(Ordering::Acquire)
        && activation_target.is_some_and(|target| target.process_id == std::process::id());
    let allow_native_ime =
        assistant_request.is_none() && !trigger.is_floating_orb() && !inline_demo;
    let ime_target_hwnd = activation_target.map(|t| t.window_handle as u64);
    let ime_controller = ime_bridge::VoiceImeController::new(
        state.ime_runtime.commit_bridge(),
        ime_target_hwnd,
        allow_native_ime,
    );
    crate::desktop::native_candidate::begin_voice_dictation_suppression(epoch);
    let save_history_audio = history_allowed
        && crate::application::history::audio_recording_allowed(
            &app,
            app_identity
                .as_ref()
                .map(|identity| identity.app_name.as_str())
                .unwrap_or(""),
            app_identity
                .as_ref()
                .map(|identity| identity.process_name.as_str())
                .unwrap_or(""),
        );
    let prev_mute_guard = {
        let mut s = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        let prev_mute_guard = s.mute_guard.take();
        s.processing_cancellation.cancel();
        s.ime_bridge = None;
        *s = Session {
            epoch,
            phase: if mode == DictationMode::Realtime && prefs.dictation_silence_disconnect_enabled
            {
                DictationPhase::WaitingForVoice
            } else {
                DictationPhase::Recording
            },
            mode: Some(mode),
            public_id: Some(public_id),
            sample_rate: mic.sample_rate,
            lease: Some(lease),
            mute_guard,
            prefs: prefs.clone(),
            effective: Some(effective),
            inject_method,
            trigger,
            activation_target,
            app_identity,
            started_at: Some(Instant::now()),
            last_activity_at: Some(Instant::now()),
            assistant_request,
            history_allowed,
            save_history_audio,
            silence_streaming: false,
            inline_demo,
            ime_bridge: Some(ime_controller),
            ..Session::default()
        };
        prev_mute_guard
    };
    drop(prev_mute_guard);
    let preroll = if mode == DictationMode::Realtime {
        crate::state::AsrPreroll::Enabled
    } else {
        crate::state::AsrPreroll::Disabled
    };
    let (_, raw_rx) = match attach_backend_mic_raw_with_preroll(&state, preroll, true) {
        Ok(value) => value,
        Err(error) => {
            cleanup_failed_start(&state, epoch);
            return Err(error);
        }
    };
    let (raw_done, raw_result) = tokio::sync::oneshot::channel();
    if let Ok(mut s) = state.dictation_runtime.session.lock() {
        if s.epoch == epoch {
            s.raw_done = Some(raw_result);
        }
    }
    spawn_raw_consumer(
        app.clone(),
        epoch,
        raw_rx,
        raw_done,
        mode,
        mic.sample_rate,
        save_history_audio,
    );
    // 文件模式录音期间没有识别会话；实时模式且开启静音断流（仅在线模型，本地 ASR 上方已强制关闭）
    // 会先进入等待说话态，按下快捷键即开始预热智能处理（加载本地润色模型或预连 TLS），不等开口出声。
    if should_prewarm_smart_at_start(
        mode,
        prefs.dictation_silence_disconnect_enabled,
        effective_smart_prewarm,
    ) {
        if let Ok(mut s) = state.dictation_runtime.session.lock() {
            if s.epoch == epoch {
                s.smart_prewarmed = true;
            }
        }
        spawn_smart_prewarm(&app, &prefs);
    }
    if mode == DictationMode::Realtime && !prefs.dictation_silence_disconnect_enabled {
        if let Err(error) = open_asr(app.clone(), epoch).await {
            cleanup_failed_start(&state, epoch);
            return Err(error);
        }
    }
    if !trigger.is_floating_orb() && !inline_demo && !cursor_capsule {
        let _ = prepare_dictation_indicator(&app);
    }
    if cursor_capsule {
        crate::application::assistant::park_capsule_session_if_running(&app);
        crate::desktop::native_answer::native_answer_show_capsule(
            &app,
            sayit_overlay_core::answer::CapsulePhase::Listening,
            "",
        );
    } else if !inline_follow_up && !trigger.is_floating_orb() {
        if inline_demo {
            if mode == DictationMode::File {
                emit_main_waveform(&app, 0.0, vec![]);
            }
        } else {
            // 原生指示器几何固定，layout 只对 WebView（字幕）有意义；
            // 跳过可避免这次调用连带创建 WebView 指示窗。
            if !crate::desktop::native_dictation_indicator_enabled() {
                let _ = crate::desktop::set_indicator_layout(
                    app.clone(),
                    Some(460.0),
                    Some(188.0),
                    Some("bottom".into()),
                    Some(crate::desktop::DICTATION_INDICATOR_OFFSET_Y),
                );
            }
            if mode == DictationMode::File {
                // 非实时模型从录音态第一帧就显示静态波形；首批 PCM 到达后再更新实际幅度，
                // 避免快捷键刚触发时短暂误显示成纯文字处理态。
                emit_waveform(&app, 0.0, vec![]);
            }
            let _ = crate::desktop::set_indicator_state(app.clone(), "recording".into());
        }
    }
    crate::application::performance::record(
        "dictation.request_to_recording",
        start_requested_at.elapsed().as_millis() as u64,
    );
    crate::application::dev_trace::mark("trace.recordingReady", serde_json::json!({}));
    let start_cue_started = if trigger.is_floating_orb() {
        play_floating_orb_cue_inner(&app, "start", &prefs, defer_system_mute)
    } else {
        play_cue_async_inner(app.clone(), "start", &prefs, defer_system_mute)
    };
    if defer_system_mute {
        let app_for_mute = app.clone();
        tauri::async_runtime::spawn(async move {
            let cue_delay = resolve_deferred_mute_delay(start_cue_started).await;
            if !cue_delay.is_zero() {
                sleep(cue_delay).await;
            }
            // 与 start/stop/cancel/finalize/fail 串行，避免过期延迟任务在快速停启窗口内
            // 抢占新会话的静音令牌，随后复查失配又把新会话中途解除静音。
            let operation = app_for_mute
                .state::<RuntimeState>()
                .dictation_runtime
                .operation
                .clone();
            let _op_guard = operation.lock().await;
            let still_recording = app_for_mute
                .state::<RuntimeState>()
                .dictation_runtime
                .session
                .lock()
                .map(|s| {
                    s.epoch == epoch
                        && matches!(
                            s.phase,
                            DictationPhase::Recording | DictationPhase::WaitingForVoice
                        )
                })
                .unwrap_or(false);
            if !still_recording {
                return;
            }
            let Some(guard) = crate::desktop::acquire_system_mute() else {
                return;
            };
            // 重新校验会话状态：若静音期间已停止/取消，锁外丢弃守卫立即恢复。
            let leftover = match app_for_mute
                .state::<RuntimeState>()
                .dictation_runtime
                .session
                .lock()
            {
                Ok(mut s)
                    if s.epoch == epoch
                        && matches!(
                            s.phase,
                            DictationPhase::Recording | DictationPhase::WaitingForVoice
                        ) =>
                {
                    let prev = s.mute_guard.replace(guard);
                    prev
                }
                _ => Some(guard),
            };
            drop(leftover);
        });
    }
    // 截图和 OCR 很吃 CPU，和麦克风、本地识别模型一起启动会把按下到开始录音拖慢一两百毫秒，
    // 所以等录音、提示音都起来了再开始；截的仍是听写目标窗口。
    if let Some((target, ocr_provider, defer_ocr)) = context_capture {
        let handle = state.active_app_context.begin_dictation_capture(
            target,
            context_blocked_apps,
            ocr_provider,
            defer_ocr,
        );
        let cancellation = handle.cancellation();
        match state.dictation_runtime.session.lock() {
            Ok(mut session) if session.epoch == epoch => {
                session.active_app_context = Some(handle);
                session.active_app_context_cancellation = Some(cancellation);
            }
            _ => cancellation.cancel(),
        }
    }
    if let Some(target) = intent_target {
        let (sender, receiver) = tokio::sync::watch::channel(None);
        if let Ok(mut session) = state.dictation_runtime.session.lock() {
            if session.epoch == epoch {
                session.intent_context = Some(receiver);
            }
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let context = crate::application::assistant::capture_intent_context(&app, target).await;
            let _ = sender.send(Some(context));
        });
    }
    publish_state(&app, None);
    Ok(())
}

fn cleanup_failed_start(state: &RuntimeState, epoch: u64) {
    let (lease, mute_guard) = state
        .dictation_runtime
        .session
        .lock()
        .ok()
        .and_then(|mut s| {
            if s.epoch != epoch {
                return None;
            }
            s.phase = DictationPhase::Failed;
            s.processing_cancellation.cancel();
            s.raw_done.take();
            s.mode = None;
            s.public_id = None;
            if let Some(cancellation) = s.active_app_context_cancellation.take() {
                cancellation.cancel();
            }
            s.active_app_context.take();
            s.save_history_audio = false;
            s.history_audio_wav = None;
            s.ime_bridge = None;
            Some((s.lease.take(), s.mute_guard.take()))
        })
        .unwrap_or((None, None));
    drop(mute_guard);
    crate::desktop::native_candidate::end_voice_dictation_suppression(epoch);
    if let Some(lease) = lease {
        let _ = release_backend_mic_inner(state, &lease);
        let _ = state.audio_session.release(&lease);
    }
}

/// 保留 file 模式现有的 30 分钟自动收尾行为；PCM 已改为边录边写。
const FILE_MODE_MAX_RECORDING: Duration = Duration::from_secs(30 * 60);
const FILE_MODE_LIMIT_NOTICE: &str = "单次语音输入录音已达 30 分钟上限，已自动停止并开始识别。";

/// 误触发或忘了结束时，不让听写一直占着麦克风、持续消耗识别额度：
/// 这么久没有新的识别文字就自动结束。实时模式不以“检测到声音”为准——背景音乐、
/// 电视会被当成人声，连接一直开着却识别不出字；文件模式结束后才有文字，只能看有没有人说话。
const IDLE_AUTO_STOP: Duration = Duration::from_secs(120);

/// 自动结束时取消前的会话内容，由 `cancel_session` 在确认会话仍在录音后原子取出。
struct IdleStopped {
    text: String,
    save_history: bool,
    identity: crate::active_app_context::AppIdentity,
    model: String,
    duration_ms: u64,
    trigger: DictationTrigger,
}

/// 自动结束时用户多半已在做别的事：已识别的原文只存进历史，不切窗口、不粘贴、
/// 不调用智能处理，其余收尾与取消相同。
async fn auto_stop_idle(app: AppHandle, epoch: u64) {
    let stopped = match cancel_session(app.clone(), Some(epoch), None).await {
        Ok(Some(stopped)) => stopped,
        Ok(None) => return,
        Err(error) => {
            crate::application::diagnostics::event(
                "error",
                "dictation.idleAutoStopFailed",
                serde_json::json!({ "sessionId": epoch, "error": error }),
            );
            return;
        }
    };
    crate::application::diagnostics::event(
        "info",
        "dictation.idleAutoStop",
        serde_json::json!({ "sessionId": epoch, "textChars": stopped.text.chars().count() }),
    );
    let notice = if stopped.text.is_empty() {
        "两分钟没有识别到内容，已自动结束".to_string()
    } else if !stopped.save_history {
        "两分钟没有识别到新内容，已自动结束".to_string()
    } else {
        let state = app.state::<RuntimeState>();
        match crate::application::history::record(
            &app,
            crate::application::history::NewHistoryEntry {
                task_kind: "dictation".into(),
                source_text: stopped.text.clone(),
                output_text: stopped.text,
                smart_processing_applied: false,
                instruction: String::new(),
                app_name: stopped.identity.app_name,
                process_name: stopped.identity.process_name,
                provider_id: history_provider_id(&state, &stopped.model),
                model_id: stopped.model,
                status: "recognized".into(),
                error: None,
                duration_ms: stopped.duration_ms,
            },
        ) {
            // 历史记录关闭或当前软件被排除时不会写入，返回空 id。
            Ok(id) if id.is_empty() => "两分钟没有识别到新内容，已自动结束".to_string(),
            Ok(_) => "两分钟没有识别到新内容，已自动结束，内容已存到历史记录".to_string(),
            Err(error) => format!("已自动结束，但保存到历史记录失败：{error}"),
        }
    };
    // 写历史期间用户可能已开始新的听写，提示不能盖住它。
    if is_active(&app) {
        return;
    }
    if stopped.trigger.is_floating_orb() {
        crate::desktop::complete_floating_orb(app, "cancelled", notice, 3000);
    } else {
        let _ = crate::desktop::show_dictation_indicator_notice(&app, notice);
    }
}

fn file_mode_recording_is_full(samples: usize, sample_rate: u32) -> bool {
    if sample_rate == 0 {
        return false;
    }
    samples as u64 >= FILE_MODE_MAX_RECORDING.as_secs() * sample_rate as u64
}

fn spawn_raw_consumer(
    app: AppHandle,
    epoch: u64,
    mut rx: RawAudioReceiver,
    done: tokio::sync::oneshot::Sender<RawRecordingResult>,
    mode: DictationMode,
    sample_rate: u32,
    save_history_audio: bool,
) {
    tauri::async_runtime::spawn_blocking(move || {
        let mut recording = if mode == DictationMode::File || save_history_audio {
            match crate::audio_wav::WavRecording::new(
                sample_rate,
                crate::audio_wav::Quantization::Round,
            ) {
                Ok(recording) => Some(recording),
                Err(error) => {
                    if mode == DictationMode::File {
                        let error = format!("创建语音输入录音失败：{error}");
                        let _ = done.send(Err(error.clone()));
                        let _ = tauri::async_runtime::block_on(fail(app, epoch, error));
                        return;
                    }
                    eprintln!("[history] 创建历史录音临时文件失败：{error}");
                    None
                }
            }
        } else {
            None
        };
        // 实时模式仅用于历史回放诊断的录音限制最长 5 分钟，避免忘记关闭时撑满磁盘。
        let history_audio_sample_cap = (sample_rate as usize).saturating_mul(300);
        let mut history_audio_written = 0usize;
        let mut write_error = None;
        // 文件听写不建立 ASR 流，因此单独持有一份流式 DSP 只供波形预览使用。
        // 文件直接按原有量化方式写盘；波形预览 DSP 不得改变识别输入。
        let mut waveform_dsp: Option<StreamDsp> = None;
        let mut noise_floor = NoiseFloor::new();
        let mut stop_requested = false;
        let mut last_chunk_at: Option<Instant> = None;
        let mut last_vocab_sync: Option<Instant> = None;
        loop {
            if done.is_closed() {
                return;
            }
            let samples = match rx.blocking_recv() {
                Ok(Some(samples)) => samples,
                Ok(None) => break,
                Err(error) => {
                    write_error = Some(error);
                    break;
                }
            };
            // 波形数据由本线程推送；与 overlay.frameStall 对照，区分卡顿出在数据还是出帧。
            let received_at = Instant::now();
            if let Some(gap) = last_chunk_at.map(|at| received_at - at) {
                if gap.as_secs_f32() >= crate::application::diagnostics::STALL_SECONDS {
                    crate::application::diagnostics::event(
                        "debug",
                        "dictation.audioStall",
                        json!({ "gapMs": gap.as_millis() as u64 }),
                    );
                }
            }
            last_chunk_at = Some(received_at);
            let mut limit_reached = false;
            let mut idle_expired = false;
            let level = rms(&samples);
            noise_floor.update(level, samples.len() as f32 / sample_rate.max(1) as f32);
            let (need_open, need_close, waveform_config) = {
                let state = app.state::<RuntimeState>();
                let Ok(mut s) = state.dictation_runtime.session.lock() else {
                    break;
                };
                if s.epoch != epoch
                    || !matches!(
                        s.phase,
                        DictationPhase::Recording
                            | DictationPhase::WaitingForVoice
                            | DictationPhase::Finishing
                            | DictationPhase::ProcessingFile
                    )
                {
                    break;
                }
                let voiced = noise_floor.is_voice(level, s.prefs.dictation_silence_threshold);
                if voiced {
                    s.last_voice_at = Some(Instant::now());
                }
                if s.mode == Some(DictationMode::File) {
                    s.recorded_samples += samples.len();
                    limit_reached = file_mode_recording_is_full(s.recorded_samples, s.sample_rate);
                    // 文件模式结束后才识别，自动结束会丢掉已录的话；只拦从头到尾没人说话的误触发，
                    // 录到过说话后交给 30 分钟上限。
                    if voiced {
                        s.last_activity_at = None;
                    }
                }
                if matches!(
                    s.phase,
                    DictationPhase::Recording | DictationPhase::WaitingForVoice
                ) {
                    idle_expired = s
                        .last_activity_at
                        .is_some_and(|at| at.elapsed() >= IDLE_AUTO_STOP);
                }
                let mut need_open = false;
                let mut need_close = false;
                if s.mode == Some(DictationMode::Realtime)
                    && s.prefs.dictation_silence_disconnect_enabled
                {
                    if voiced {
                        if !s.silence_streaming {
                            s.silence_streaming = true;
                            s.phase = DictationPhase::Recording;
                            need_open = true;
                        }
                    } else if s.silence_streaming
                        && s.last_voice_at
                            .map(|v| {
                                v.elapsed()
                                    >= Duration::from_millis(
                                        s.prefs.dictation_silence_disconnect_ms,
                                    )
                            })
                            .unwrap_or(false)
                    {
                        s.silence_streaming = false;
                        s.phase = DictationPhase::WaitingForVoice;
                        need_close = true;
                    }
                }
                let assistant_follow_up = s
                    .assistant_request
                    .as_ref()
                    .is_some_and(|request| request.follow_up);
                let assistant_capsule = uses_cursor_capsule(s.assistant_request.as_ref());
                let floating_orb = s.trigger.is_floating_orb();
                let inline_demo = s.inline_demo;
                let waveform_config =
                    should_show_waveform(s.mode, assistant_follow_up || assistant_capsule, floating_orb)
                        .then(|| {
                            (
                                s.prefs.dsp.clone(),
                                s.sample_rate,
                                assistant_follow_up,
                                assistant_capsule,
                                floating_orb,
                                inline_demo,
                            )
                        });
                (need_open, need_close, waveform_config)
            };
            // 不持有会话状态锁执行磁盘 I/O，查询状态与取消不必等写入。
            if let Some(rec) = recording.as_mut() {
                if mode == DictationMode::File {
                    if let Err(error) = rec.append(&samples) {
                        write_error = Some(format!("写入语音输入录音失败：{error}"));
                        break;
                    }
                } else if history_audio_written < history_audio_sample_cap {
                    let remaining = history_audio_sample_cap - history_audio_written;
                    let slice = &samples[..samples.len().min(remaining)];
                    if let Err(error) = rec.append(slice) {
                        eprintln!("[history] 写入历史录音失败，已跳过本次音频保存：{error}");
                        recording = None;
                    } else {
                        history_audio_written += slice.len();
                    }
                }
            }
            if let Some((
                params,
                sample_rate,
                assistant_follow_up,
                assistant_capsule,
                floating_orb,
                inline_demo,
            )) = waveform_config
            {
                let dsp = waveform_dsp.get_or_insert_with(|| {
                    let mut meter_params = params;
                    meter_params.denoise_enabled = false;
                    StreamDsp::new(meter_params, sample_rate)
                });
                let processed = pcm16le_to_f32(&dsp.process(&samples));
                if !processed.is_empty() {
                    // 波形经过自动增益，安静时底噪会被放大撑满；按原始电平相对底噪的高度压掉。
                    let display = noise_floor.display_gain(level);
                    let scale = |values: Vec<f32>| -> Vec<f32> {
                        values.into_iter().map(|value| value * display).collect()
                    };
                    let level = rms(&processed) * display;
                    if floating_orb {
                        let peaks = scale(summarize_rms(&processed, 5));
                        crate::desktop::emit_floating_orb_waveform(&app, level, peaks.clone());
                        if inline_demo {
                            emit_main_waveform(&app, level, peaks);
                        }
                    } else if assistant_capsule {
                        crate::desktop::native_answer::native_answer_level(level);
                    } else if assistant_follow_up {
                        // 追问窗展示的是实时响度而非瞬时峰值。分段 RMS 不会被单个
                        // 尖峰直接顶满，视觉上更接近用户实际说话强弱。
                        let peaks = scale(summarize_rms(&processed, 6));
                        crate::application::assistant::publish_follow_up_waveform(
                            &app, level, peaks,
                        );
                    } else if inline_demo {
                        let peaks = scale(summarize_rms(&processed, 6));
                        emit_main_waveform(&app, level, peaks);
                    } else {
                        // 胶囊同样用分段 RMS：自动增益后的峰值几乎总在满幅附近，柱子会一直顶到头。
                        let peaks = scale(summarize_rms(&processed, 6));
                        emit_waveform(&app, level, peaks);
                    }
                }
            }
            if limit_reached && !stop_requested {
                stop_requested = true;
                crate::dlog!("[dictation] file 模式录音达到上限，自动收尾");
                publish_state(&app, Some(FILE_MODE_LIMIT_NOTICE.to_string()));
                request_stop(app.clone());
            }
            if mode == DictationMode::Realtime
                && last_vocab_sync.is_none_or(|at| at.elapsed() >= Duration::from_millis(250))
            {
                last_vocab_sync = Some(received_at);
                sync_local_asr_screen_vocab(&app.state::<RuntimeState>(), epoch);
                warm_smart_processing_head(&app);
            }
            if idle_expired && !stop_requested {
                stop_requested = true;
                tauri::async_runtime::spawn(auto_stop_idle(app.clone(), epoch));
            }
            if need_close {
                disconnect_silent_asr(app.clone(), epoch);
            }
            if need_open {
                if let Err(error) = tauri::async_runtime::block_on(open_asr(app.clone(), epoch)) {
                    let _ = tauri::async_runtime::block_on(fail(
                        app.clone(),
                        epoch,
                        format!("连接实时语音识别失败：{error}"),
                    ));
                    break;
                }
            }
        }
        if done.is_closed() {
            return;
        }
        let result = if let Some(error) = write_error {
            drop(recording);
            Err(error)
        } else {
            recording
                .map(|recording| recording.finish())
                .transpose()
                .map_err(|error| format!("完成语音输入录音失败：{error}"))
        };
        let recording_error = result.as_ref().err().cloned();
        // 成功结果连同文件所有权一起交给 stop；取消后接收端不存在会自动清理文件。
        let _ = done.send(result);

        let state = app.state::<RuntimeState>();
        let capture_error = state
            .backend_mic
            .lock()
            .ok()
            .and_then(|mut capture| capture.last_error.take());
        let still_recording = state
            .dictation_runtime
            .session
            .lock()
            .map(|session| {
                session.epoch == epoch
                    && matches!(
                        session.phase,
                        DictationPhase::Recording | DictationPhase::WaitingForVoice
                    )
            })
            .unwrap_or(false);
        if still_recording {
            let _ = tauri::async_runtime::block_on(fail(
                app,
                epoch,
                recording_error
                    .or(capture_error)
                    .unwrap_or_else(|| "麦克风采集已意外停止".into()),
            ));
        }
    });
}

/// 刚建好的 ASR 流是否仍然属于当前会话。
///
/// 判定同时看 epoch 与阶段：`stop()` / `fail_internal()` 不推进 epoch，只靠 epoch
/// 判断会把已经收尾的会话误判成仍在进行。
fn asr_stream_still_wanted(state: &RuntimeState, epoch: u64) -> Result<bool, String> {
    let session = state
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?;
    Ok(session.epoch == epoch
        && matches!(
            session.phase,
            DictationPhase::Recording | DictationPhase::WaitingForVoice
        ))
}

async fn open_asr(app: AppHandle, epoch: u64) -> Result<(), String> {
    let (model, rate, dsp) = {
        let state = app.state::<RuntimeState>();
        let s = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        if s.epoch != epoch || s.asr_session_id.is_some() {
            return Ok(());
        }
        (
            s.prefs.asr_model.clone(),
            s.sample_rate,
            s.prefs.dsp.clone(),
        )
    };
    let state = app.state::<RuntimeState>();
    let response = prepare_asr_stream_inner(
        app.clone(),
        &state,
        None,
        Some(model),
        Some(rate),
        Some(dsp),
    )
    .await?;
    // 准备连接的 await 可能包含浏览器会话刷新或平台资源准备，期间会话
    // 可能已经结束或被新会话取代，因此必须在把这条流挂回麦克风**之前**确认它仍然有效。
    //
    // 只比 epoch 不够：epoch 只在 `start_internal` 推进，`stop()` / `fail_internal()` 都不推进。
    // stop() 若在建流期间完成，它看到 `asr_session_id` 仍是 None，会走「无 ASR 会话」分支
    // 直接 finalize 把会话收尾，而此处的 epoch 依然相等。于是刚建好的流会被挂回麦克风并
    // 写进一个已经结束的会话：`Pause` 只清路由不停 cpal 流、`keep_alive_ms` 默认 10 分钟，
    // 麦克风会在这段时间里继续把真实环境音上传给云端供应商（隐私与计费问题），
    // 而这条流永远不会被 `stop_asr_stream_inner` 关闭。
    //
    // 挂接本身是无条件覆盖麦克风路由的，所以校验只能前置——放在挂接之后就已经把新会话的
    // 路由冲掉了。
    if !asr_stream_still_wanted(&state, epoch)? {
        let _ = stop_asr_stream_inner(&response.session_id, &state);
        return Ok(());
    }
    if let Err(error) = attach_backend_mic_to_asr_inner(&response.session_id, &state) {
        let _ = stop_asr_stream_inner(&response.session_id, &state);
        return Err(error);
    }
    let mut s = state
        .dictation_runtime
        .session
        .lock()
        .map_err(|_| "听写状态锁失败")?;
    if s.epoch != epoch
        || !matches!(
            s.phase,
            DictationPhase::Recording | DictationPhase::WaitingForVoice
        )
    {
        drop(s);
        let _ = stop_asr_stream_inner(&response.session_id, &state);
        return Ok(());
    }
    s.asr_session_id = Some(response.session_id.clone());
    s.last_screen_vocab_hash = None;
    let prewarm = (!s.smart_prewarmed
        && s.assistant_request.is_none()
        && s.effective.as_ref().is_some_and(|effective| effective.smart_processing_enabled))
    .then(|| {
        (
            s.prefs.clone(),
            s.effective.as_ref().map_or(0, |effective| effective.smart_processing_min_chars),
        )
    });
    drop(s);
    sync_local_asr_screen_vocab(&state, epoch);
    response.start()?;
    // 排在识别会话开始建立之后：本地整理模型的预载要等识别模型加载完。
    if let Some((prefs, min_chars)) = prewarm {
        let smart_is_local = crate::application::smart_text::is_local_polish_provider(
            &state,
            &prefs.smart_llm_provider_id,
        );
        if should_prewarm_smart_eagerly(true, min_chars, smart_is_local, true) {
            if let Ok(mut s) = state.dictation_runtime.session.lock() {
                if s.epoch == epoch {
                    s.smart_prewarmed = true;
                }
            }
            spawn_smart_prewarm(&app, &prefs);
        }
    }
    publish_state(&app, None);
    Ok(())
}

fn disconnect_silent_asr(app: AppHandle, epoch: u64) {
    let state = app.state::<RuntimeState>();
    let session = state
        .dictation_runtime
        .session
        .lock()
        .ok()
        .and_then(|mut s| {
            if s.epoch == epoch {
                // 断开时供应商未必会先发 final。Apple 本地识别尤其可能只有
                // partial；先保存用户已经看到的最后快照，再关闭旧流。
                commit_current_segment(&mut s);
                s.asr_session_id.take()
            } else {
                None
            }
        });
    if let Some(id) = session {
        let _ = stop_asr_stream_inner(&id, &state);
    }
    publish_state(&app, None);
}

/// 云端智能处理预热仅做轻量 TLS 预连，可提前触发；本地整理模型加载需数 GB 显存与较长耗时，
/// 设了最少整理字数门槛时不在文本尚未达标前抢先拉起，避免短句白白触发加载并争抢算力。
fn should_prewarm_smart_eagerly(
    smart_processing_enabled: bool,
    smart_processing_min_chars: u32,
    smart_is_local: bool,
    is_plain_dictation: bool,
) -> bool {
    is_plain_dictation
        && smart_processing_enabled
        && !(smart_is_local && smart_processing_min_chars > 0)
}

fn should_prewarm_smart_at_stop(
    smart_processing_enabled: bool,
    smart_processing_min_chars: u32,
    smart_is_local: bool,
    text_meets_threshold: bool,
) -> bool {
    smart_processing_enabled
        && (!smart_is_local || smart_processing_min_chars == 0 || text_meets_threshold)
}

fn should_prewarm_smart_at_start(
    mode: DictationMode,
    silence_disconnect_enabled: bool,
    effective_smart_prewarm: bool,
) -> bool {
    effective_smart_prewarm
        && (mode == DictationMode::File
            || (mode == DictationMode::Realtime && silence_disconnect_enabled))
}

/// 后台连上智能处理的服务器（不调用模型）。识别会话第一次建立时连一次；录音较长时连接可能已被服务端
/// 回收，松手时再连一次，与等待识别结果并行，松手后的请求直接复用。
fn spawn_smart_prewarm(app: &AppHandle, prefs: &DictationPrefs) {
    let app = app.clone();
    let provider_id = prefs.smart_llm_provider_id.clone();
    let model = prefs.smart_llm_model.clone();
    tauri::async_runtime::spawn(async move {
        crate::application::smart_text::prewarm_connection(
            &app.state::<RuntimeState>(),
            &provider_id,
            &model,
        )
        .await;
    });
}

/// 停止前这么短的时间内还有人声，就认为话音未落。
const STOP_TAIL_TRIGGER: Duration = Duration::from_millis(500);
/// 话音未落时多录一小段，完整接住尾音与音频驱动缓冲。
const STOP_TAIL_CAPTURE: Duration = Duration::from_millis(300);
/// 即使未命中话音未落阈值，也短暂多留一点时间排空音频采集驱动里的尾帧，避免说完立刻停导致漏字。
const STOP_TAIL_BASE_CAPTURE: Duration = Duration::from_millis(140);

async fn stop(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RuntimeState>();
    let operation = state.dictation_runtime.operation.clone();
    let _guard = operation.lock().await;
    let (epoch, mode, session_id, prefs, raw_done, lease, mute_guard, inline_follow_up, cursor_capsule, trigger, inline_demo, save_history_audio, mid_speech, stop_prewarm) = {
        let mut s = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        if !matches!(
            s.phase,
            DictationPhase::Recording | DictationPhase::WaitingForVoice
        ) {
            return Ok(());
        }
        let mid_speech = s
            .last_voice_at
            .is_some_and(|at| at.elapsed() < STOP_TAIL_TRIGGER);
        crate::application::diagnostics::event(
            "info",
            "dictation.stopRequested",
            serde_json::json!({ "sessionId": s.epoch }),
        );
        s.phase = if s.mode == Some(DictationMode::File) {
            DictationPhase::ProcessingFile
        } else {
            DictationPhase::Finishing
        };
        if let Some(context) = s.active_app_context.as_ref() {
            context.stop_watching();
        }
        let stop_prewarm = (s.assistant_request.is_none()
            && s.effective
                .as_ref()
                .is_some_and(|effective| effective.smart_processing_enabled))
        .then(|| {
            let effective = s.effective.as_ref().unwrap();
            let text = format!("{}{}", s.committed, s.segment);
            let intent = s
                .intent_context
                .as_ref()
                .and_then(|rx| rx.borrow().clone());
            let allow_ask =
                !s.inline_demo && !intent_disabled_in_list(&s.prefs.smart_auto_intent_disabled, "ask");
            let allow_translate = !s.inline_demo
                && !intent_disabled_in_list(&s.prefs.smart_auto_intent_disabled, "translate");
            let text_meets_threshold = should_run_smart_processing_with_intent(
                effective,
                &text,
                intent.as_ref(),
                allow_ask,
                allow_translate,
            );
            (effective.smart_processing_min_chars, text_meets_threshold)
        });
        (
            s.epoch,
            s.mode,
            s.asr_session_id.clone(),
            s.prefs.clone(),
            s.raw_done.take(),
            s.lease.clone(),
            s.mute_guard.take(),
            s.assistant_request
                .as_ref()
                .is_some_and(|request| request.follow_up),
            uses_cursor_capsule(s.assistant_request.as_ref()),
            s.trigger,
            s.inline_demo,
            s.save_history_audio,
            mid_speech,
            stop_prewarm,
        )
    };
    if let Some((min_chars, text_meets_threshold)) = stop_prewarm {
        let smart_is_local = crate::application::smart_text::is_local_polish_provider(
            &state,
            &prefs.smart_llm_provider_id,
        );
        if should_prewarm_smart_at_stop(true, min_chars, smart_is_local, text_meets_threshold) {
            spawn_smart_prewarm(&app, &prefs);
        }
    }
    let audio_generation = lease.as_ref().map(|v| v.generation).unwrap_or(0);
    // 人常常在最后一个字的尾音还没落下或刚落下、音频驱动缓冲还没吐完时就按停止；
    // 话音刚落时多录 300ms，其余情况也保留 140ms 排空驱动尾帧，免得尾字被截掉。
    let tail_capture = if mid_speech {
        STOP_TAIL_CAPTURE
    } else {
        STOP_TAIL_BASE_CAPTURE
    };
    sleep(tail_capture).await;
    if let Some(lease) = lease.as_ref() {
        pause_backend_mic_inner(&state, lease)?;
    }
    // 麦克风已停采，立即恢复系统输出（早于后处理与结束提示音）。
    drop(mute_guard);
    let recording = if mode == Some(DictationMode::File) {
        let result = drain_file_recording(raw_done).await;
        match result {
            Ok(recording) => Some(recording),
            Err(error) => {
                drop(_guard);
                return fail(app, epoch, error).await;
            }
        }
    } else if save_history_audio {
        if let Ok(recording) = drain_file_recording(raw_done).await {
            if recording.samples > 0 {
                if let Ok(mut session) = state.dictation_runtime.session.lock() {
                    if session.epoch == epoch {
                        session.history_audio_wav = Some(recording);
                    }
                }
            }
        }
        None
    } else {
        None
    };
    {
        let mut session = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        freeze_recorded_duration(&mut session);
    }
    if prefs.mic_always_on {
        // 麦克风常开模式下保留采集流与滚动预录缓冲，不调度空闲释放。
    } else if prefs.keep_alive_ms == 0 {
        if let Some(lease) = lease.as_ref() {
            let _ = release_backend_mic_inner(&state, lease);
        }
    } else {
        schedule_release(app.clone(), epoch, audio_generation, prefs.keep_alive_ms);
    }
    publish_state(&app, None);
    if trigger.is_floating_orb() {
        crate::desktop::set_floating_orb_phase(&app, "processing", "识别中…");
    } else if cursor_capsule {
        crate::desktop::native_answer::native_answer_update_capsule(
            sayit_overlay_core::answer::CapsulePhase::Thinking,
            "正在识别…",
        );
    } else if !inline_follow_up && !inline_demo {
        let _ = crate::desktop::set_indicator_state(app.clone(), "processing".into());
    }
    let result = match mode {
        Some(DictationMode::Realtime) => {
            if let Some(id) = session_id {
                sync_local_asr_screen_vocab(&state, epoch);
                asr_stream_finish_inner(&id, &state)
                    .map(|_| spawn_finalize_timeout(app.clone(), epoch))
            } else {
                // finalize 会短暂获取同一把 operation 锁来原子提交 UI 终态；
                // 没有 ASR 会话时这里是同步调用，必须先释放 stop 持有的锁。
                drop(_guard);
                finalize(app.clone(), epoch).await;
                return Ok(());
            }
        }
        Some(DictationMode::File) => {
            start_file_job(
                app.clone(),
                epoch,
                recording.expect("文件录音已排空"),
                prefs,
            )
            .await
        }
        None => Ok(()),
    };
    if let Err(error) = result {
        // fail 也会获取 operation 锁来保护终态 UI；先结束 stop 的临界区。
        drop(_guard);
        return fail(app, epoch, error).await;
    }
    Ok(())
}

async fn start_file_job(
    app: AppHandle,
    epoch: u64,
    recording: crate::audio_wav::RecordedWav,
    prefs: DictationPrefs,
) -> Result<(), String> {
    if recording.samples == 0 {
        return Err("未录到音频".into());
    }
    let path = {
        let state = app.state::<RuntimeState>();
        let mut session = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        if session.epoch != epoch {
            return Ok(());
        }
        let path = recording.into_path();
        let value = path.to_string_lossy().into_owned();
        session.temp_audio_path = Some(path);
        value
    };
    let params = TranscriptionParams {
        model: prefs.asr_model,
        language_hints: vec![],
        diarization_enabled: Some(false),
        speaker_count: None,
        channel_id: None,
        special_word_filter: String::new(),
    };
    let state = app.state::<RuntimeState>();
    transcription_start_with_recording(
        app.clone(),
        &state,
        path,
        Some(params),
        "dictation",
        false,
        None,
        |job_id| {
            let mut session = state
                .dictation_runtime
                .session
                .lock()
                .map_err(|_| "听写状态锁失败")?;
            if session.epoch != epoch {
                return Err("语音输入会话已结束".into());
            }
            session.file_job_id = Some(job_id.into());
            Ok(())
        },
    )
    .await?;
    Ok(())
}

async fn drain_file_recording(
    done: Option<tokio::sync::oneshot::Receiver<RawRecordingResult>>,
) -> Result<crate::audio_wav::RecordedWav, String> {
    let done = done.ok_or("语音输入录音任务不存在")?;
    tokio::time::timeout(Duration::from_secs(10), done)
        .await
        .map_err(|_| "语音输入尾部音频或文件写入超时".to_string())?
        .map_err(|_| "语音输入录音任务提前结束".to_string())??
        .ok_or_else(|| "语音输入录音文件不存在".into())
}

async fn cancel(app: AppHandle) -> Result<(), String> {
    cancel_session(app, None, None).await.map(|_| ())
}

/// `idle_epoch` 为自动结束的会话：只有它仍在录音或等待说话时才取消，并带出取消前的原文；
/// 确认与清理在同一把操作锁内完成，期间用户手动结束或开始新会话都不会被误取消。
async fn cancel_session(
    app: AppHandle,
    idle_epoch: Option<u64>,
    start_cancellation: Option<&StartCancellation>,
) -> Result<Option<IdleStopped>, String> {
    let state = app.state::<RuntimeState>();
    let operation = state.dictation_runtime.operation.clone();
    let _guard = operation.lock().await;
    let expected_started_epoch = match start_cancellation {
        Some(cancellation) => match cancellation.started_epoch() {
            Some(epoch) => Some(epoch),
            None => {
                return Ok(None);
            }
        },
        None => None,
    };
    let mut idle_stopped = None;
    let (
        asr,
        file_job,
        lease,
        mute_guard,
        temp_path,
        active_app_context,
        active_app_context_cancellation,
        trigger,
        inline_demo,
        history,
    ) = {
        let mut s = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        if let Some(epoch) = idle_epoch {
            if s.epoch != epoch
                || !matches!(
                    s.phase,
                    DictationPhase::Recording | DictationPhase::WaitingForVoice
                )
            {
                return Ok(None);
            }
            idle_stopped = Some(IdleStopped {
                text: format!("{}{}", s.committed, s.segment).trim().to_string(),
                save_history: s.history_allowed && s.assistant_request.is_none(),
                identity: s.app_identity.clone().unwrap_or_default(),
                model: s.prefs.asr_model.clone(),
                duration_ms: s
                    .started_at
                    .map(|at| at.elapsed().as_millis() as u64)
                    .unwrap_or(0),
                trigger: s.trigger,
            });
        }
        if let Some(expected_epoch) = expected_started_epoch {
            if s.epoch != expected_epoch
                || matches!(s.phase, DictationPhase::Idle | DictationPhase::Failed)
            {
                return Ok(None);
            }
        }
        let ids = (
            s.asr_session_id.take(),
            s.file_job_id.take(),
            s.lease.take(),
            s.mute_guard.take(),
            s.temp_audio_path.take(),
            s.active_app_context.take(),
            s.active_app_context_cancellation.take(),
            s.trigger,
            s.inline_demo,
            s.history_id.take().map(|id| {
                (
                    id,
                    s.started_at
                        .map(|time| time.elapsed().as_millis() as u64)
                        .unwrap_or(0),
                )
            }),
        );
        let cancelled_epoch = s.epoch;
        s.processing_cancellation.cancel();
        s.epoch = state
            .dictation_runtime
            .epochs
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        crate::application::diagnostics::event(
            "info",
            "dictation.sessionCancelled",
            serde_json::json!({ "sessionId": cancelled_epoch }),
        );
        s.phase = DictationPhase::Idle;
        s.delivery = delivery::DeliveryState::default();
        s.mode = None;
        s.public_id = None;
        s.committed.clear();
        s.segment.clear();
        s.recorded_samples = 0;
        s.raw_done.take();
        s.recorded_ms = None;
        s.error = None;
        s.pending_fallback = None;
        s.activation_target = None;
        s.assistant_request = None;
        s.trigger = DictationTrigger::Standard;
        s.inline_demo = false;
        s.save_history_audio = false;
        s.history_audio_wav = None;
        s.ime_bridge = None;
        crate::desktop::native_candidate::end_voice_dictation_suppression(cancelled_epoch);
        ids
    };
    if let Some((id, duration)) = history {
        if let Err(error) = crate::application::history::update_result(
            &app,
            &id,
            None,
            "cancelled",
            None,
            duration,
            None,
        ) {
            eprintln!("[history] 保存取消状态失败：{error}");
        }
    }
    if let Some(cancellation) = active_app_context_cancellation {
        cancellation.cancel();
    }
    drop(active_app_context);
    if let Some(lease) = lease {
        let _ = pause_backend_mic_inner(&state, &lease);
        let _ = release_backend_mic_inner(&state, &lease);
        let _ = state.audio_session.release(&lease);
    }
    drop(mute_guard);
    if let Some(id) = asr {
        let _ = stop_asr_stream_inner(&id, &state);
    }
    if let Some(id) = file_job {
        let _ = transcription_cancel_inner(&app, &state, &id);
    }
    remove_temp(temp_path);
    hotkey::set_dictation_active(false);
    crate::desktop::native_answer::native_answer_hide_capsule_if_active();
    if !trigger.is_floating_orb() {
        if !inline_demo {
            let _ = crate::desktop::set_indicator_state(app.clone(), "hidden".into());
        }
    } else if idle_stopped.is_none() {
        // 自动结束由调用方在悬浮球上显示原因，这里不再先闪一下「已取消」。
        crate::desktop::complete_floating_orb(
            app.clone(),
            "cancelled",
            crate::i18n::tr3("已取消", "已取消", "Cancelled").to_string(),
            800,
        );
    }
    publish_state(&app, None);
    Ok(idle_stopped)
}

fn publish_recognition_state(app: &AppHandle) {
    publish_state(app, None);
    let (follow_up_voice, capsule_text) = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .ok()
        .map(|session| {
            let active = matches!(
                session.phase,
                DictationPhase::Recording | DictationPhase::WaitingForVoice
            );
            let text = format!("{}{}", session.committed, session.segment);
            let follow_up = session
                .assistant_request
                .as_ref()
                .filter(|request| request.follow_up)
                .map(|_| (active, text.clone()));
            let capsule = (active && uses_cursor_capsule(session.assistant_request.as_ref()))
                .then_some(text);
            (follow_up, capsule)
        })
        .unwrap_or((None, None));
    if let Some((active, text)) = follow_up_voice {
        crate::application::assistant::publish_follow_up_voice_input(app, active, &text);
    }
    if let Some(text) = capsule_text {
        crate::desktop::native_answer::native_answer_update_capsule(
            sayit_overlay_core::answer::CapsulePhase::Listening,
            &text,
        );
    }
}

fn sync_local_asr_screen_vocab(state: &RuntimeState, epoch: u64) {
    use std::hash::{Hash, Hasher};

    let (session_id, screen_context) = {
        let Ok(mut session) = state.dictation_runtime.session.lock() else {
            return;
        };
        if session.epoch != epoch {
            return;
        }
        let Some(session_id) = session.asr_session_id.clone() else {
            return;
        };
        let Some(ctx) = session
            .active_app_context
            .as_mut()
            .and_then(|handle| handle.ready_for_prompt())
        else {
            return;
        };
        if ctx.trim().is_empty() {
            return;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        ctx.hash(&mut hasher);
        let hash = hasher.finish();
        if session.last_screen_vocab_hash == Some(hash) {
            return;
        }
        session.last_screen_vocab_hash = Some(hash);
        (session_id, ctx)
    };

    let terms = crate::providers::local_asr::screen_vocab::extract_screen_hotwords(&screen_context);
    let count = terms.len();
    if let Ok(streams) = state.asr_streams.lock() {
        if let Some(handle) = streams.get(&session_id) {
            handle.set_dynamic_vocabulary(terms);
        }
    }
    crate::application::diagnostics::event(
        "debug",
        "localAsr.screenVocabUpdated",
        serde_json::json!({ "count": count }),
    );
}

/// 录音还在继续时，把已经识别出的文字先交给本地整理模型（选的是云端模型时不做任何事）。
fn speculate_smart_processing(app: &AppHandle) {
    dispatch_local_speculation(app, false);
}

/// 屏幕上下文一读到就让本地整理模型先算好提示词开头，不必等第一段识别文字。每次听写只做一次。
fn warm_smart_processing_head(app: &AppHandle) {
    dispatch_local_speculation(app, true);
}

fn dispatch_local_speculation(app: &AppHandle, warm_head: bool) {
    let state = app.state::<RuntimeState>();
    let Ok(mut session) = state.dictation_runtime.session.lock() else {
        return;
    };
    let Some(effective) = session.effective.as_ref() else {
        return;
    };
    let text = format!("{}{}", session.committed, session.segment);
    let wanted = if warm_head {
        !session.smart_head_warmed
            && text.is_empty()
            && effective.smart_processing_enabled
            && effective.smart_processing_min_chars == 0
    } else {
        should_run_smart_processing(effective, &text)
    };
    if session.phase != DictationPhase::Recording || session.assistant_request.is_some() || !wanted {
        return;
    }
    let template_id = effective.smart_template_id.clone();
    let polish_level = effective.polish_level;
    let context_note = effective.context_note.clone();
    let redact_context = effective.active_app_context_redaction_enabled;
    let provider_id = session.prefs.smart_llm_provider_id.clone();
    let app_name = session
        .app_identity
        .as_ref()
        .map(|identity| identity.app_name.clone())
        .unwrap_or_default();
    // 上下文读到了就一起带上：放在提示词开头，松手后的正式整理只需补算新增的文字。
    let raw_context = session
        .active_app_context
        .as_mut()
        .and_then(|handle| handle.ready_for_prompt())
        .unwrap_or_default();
    let active_app_context = if redact_context && !raw_context.is_empty() {
        crate::active_app_context::redact_sensitive_text(&raw_context)
    } else {
        raw_context
    };
    // 选区还没读完时先不整理：选区在提示词开头，带不带它的两版结果互相用不上。
    let intent = match &session.intent_context {
        Some(receiver) => match receiver.borrow().clone() {
            Some(context) => Some(context),
            None => return,
        },
        None => None,
    };
    if warm_head {
        // 没有屏幕文字时开头只有几十个 token，不值得单独预热。
        if active_app_context.trim().is_empty() {
            return;
        }
        session.smart_head_warmed = true;
    }
    drop(session);
    crate::application::smart_text::speculate_local_polish(
        &state,
        &text,
        &template_id,
        &active_app_context,
        &app_name,
        &provider_id,
        intent.as_ref(),
        crate::application::smart_text::SmartOverrides {
            polish_level,
            context_note: context_note.as_deref(),
        },
    );
}

fn commit_current_segment(session: &mut Session) {
    if !session.segment.is_empty() {
        session.committed.push_str(&session.segment);
        session.segment.clear();
    }
}

fn spawn_finalize_timeout(app: AppHandle, epoch: u64) {
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_millis(FINALIZE_TIMEOUT_MS)).await;
        let waiting_since = std::time::Instant::now();
        let runtime = &app.state::<RuntimeState>().dictation_runtime;
        loop {
            match runtime.record_finish_timeout(epoch, waiting_since.elapsed() >= MODEL_LOAD_WAIT) {
                Ok(true) => break,
                Ok(false) => sleep(Duration::from_millis(500)).await,
                Err(error) => {
                    crate::application::diagnostics::event(
                        "error",
                        "dictation.deliveryFailed",
                        json!({ "error": error }),
                    );
                    break;
                }
            }
        }
    });
}

fn finalize_session_is_current(
    state: &RuntimeState,
    epoch: u64,
    cancellation: Option<&crate::active_app_context::ContextCaptureCancellation>,
) -> bool {
    !cancellation.is_some_and(|cancellation| cancellation.is_cancelled())
        && state
            .dictation_runtime
            .session
            .lock()
            .map(|session| session.epoch == epoch && session.phase == DictationPhase::Injecting)
            .unwrap_or(false)
}

fn cleanup_stale_finalize(
    state: &RuntimeState,
    lease: Option<AudioLease>,
    temp_path: Option<PathBuf>,
) {
    if let Some(lease) = lease {
        let _ = state.audio_session.release(&lease);
    }
    remove_temp(temp_path);
}

fn history_provider_id(state: &RuntimeState, model: &str) -> String {
    crate::providers::registry::model_info(model)
        .map(|info| {
            crate::commands::common::read_provider_settings(state)
                .map(|settings| {
                    crate::providers::resolve_catalog_provider_id(&settings, &info.provider_id)
                })
                .unwrap_or_else(|_| info.provider_id.clone())
        })
        .or_else(|| {
            state
                .plugin_registry
                .lock()
                .ok()
                .and_then(|plugins| plugins.provider_id_for_model(model))
        })
        .unwrap_or_default()
}

fn validate_injection_target(
    check: crate::active_app_context::TargetInjectionCheck,
) -> Result<(), String> {
    if check.is_sensitive {
        return Err("当前焦点是安全输入框，结果已保留但未注入".into());
    }
    if check.editable == Some(false) {
        return Err("当前焦点不在输入框内，结果已保留但未注入".into());
    }
    Ok(())
}

async fn prepare_target_for_injection(
    target: crate::active_app_context::ActivationTarget,
) -> Result<(), String> {
    crate::active_app_context::activate_target(target)?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let current = crate::active_app_context::activation_target()
        .ok_or_else(|| "重新激活后无法确认原目标窗口".to_string())?;
    if !crate::active_app_context::same_activation_target(current, target) {
        return Err("原目标窗口已变化，结果已保留但未注入".into());
    }
    let check = tauri::async_runtime::spawn_blocking(move || {
        crate::active_app_context::inspect_target_for_injection(current)
    })
    .await
    .map_err(|error| format!("检查注入目标焦点失败：{error}"))??;
    validate_injection_target(check)
}

/// 在停止录音时冻结采样时长，不能把后续上传/转写等待算作说话时长。
fn freeze_recorded_duration(session: &mut Session) {
    let samples = std::mem::take(&mut session.recorded_samples);
    if session.sample_rate > 0 && samples > 0 {
        session.recorded_ms =
            Some((samples as u64).saturating_mul(1000) / session.sample_rate as u64);
    }
}

/// sherpa 本地模型的识别结果没有标点；装了标点模型包且开关打开时补上，再交给本地规则。
/// 补标点失败只记日志、沿用原文，不让整次听写失败。
async fn punctuate_local_asr_text(
    state: &RuntimeState,
    prefs: &DictationPrefs,
    text: String,
) -> String {
    if !prefs.local_punctuation_enabled || text.is_empty() {
        return text;
    }
    let spec = (|| -> Result<_, String> {
        let registry = state.plugin_registry.lock().map_err(|_| "插件注册表锁失败")?;
        let unpunctuated = registry
            .model(&prefs.asr_model)
            .is_some_and(|model| model.protocol.starts_with("local-sherpa"));
        if !unpunctuated {
            return Ok(None);
        }
        let providers = state.providers.lock().map_err(|_| "供应商配置锁失败")?;
        Ok(registry.punctuation_model(&providers))
    })();
    let result = match spec {
        Ok(None) => return text,
        Ok(Some(spec)) => {
            let input = text.clone();
            tauri::async_runtime::spawn_blocking(move || {
                crate::providers::local_asr::add_punctuation(&spec, &input)
            })
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result)
        }
        Err(error) => Err(error),
    };
    result.unwrap_or_else(|error| {
        crate::application::diagnostics::event(
            "error",
            "dictation.punctuationFailed",
            serde_json::json!({ "message": error }),
        );
        text
    })
}

/// 用户在胶囊上点击跳过：中断正在进行的智能处理，本次听写改为直接输出（补标点后）识别原文。
/// 不在智能处理中时无事可做。
pub(crate) fn skip_smart_processing(app: &AppHandle) {
    let state = app.state::<RuntimeState>();
    let skip = state
        .dictation_runtime
        .session
        .lock()
        .ok()
        .and_then(|mut session| session.smart_skip.take());
    if let Some(skip) = skip {
        skip.cancel();
    }
}

async fn finalize(app: AppHandle, epoch: u64) {
    let state = app.state::<RuntimeState>();
    let operation = state.dictation_runtime.operation.clone();
    let begin_guard = operation.lock().await;
    let (
        processing_cancellation,
        text,
        prefs,
        effective,
        method,
        mode,
        lease,
        mute_guard,
        asr,
        mut temp_path,
        history_audio_wav,
        save_history_audio,
        active_app_context,
        active_app_context_cancellation,
        activation_target,
        app_identity,
        started_at,
        recorded_duration_ms,
        mut assistant_request,
        history_allowed,
        trigger,
        inline_demo,
        mut intent_receiver,
        ime_bridge_ctrl,
    ) = {
        let state = app.state::<RuntimeState>();
        let Ok(mut s) = state.dictation_runtime.session.lock() else {
            return;
        };
        if !s.is_current(epoch)
            || !matches!(
                s.phase,
                DictationPhase::Finishing | DictationPhase::ProcessingFile
            )
        {
            return;
        }
        if !s.claim_injection(epoch) {
            return;
        }
        s.phase = DictationPhase::Injecting;
        let method = if s.inject_method == "type" {
            "type".to_string()
        } else {
            "paste".to_string()
        };
        (
            s.processing_cancellation.clone(),
            format!("{}{}", s.committed, s.segment).trim().to_string(),
            s.prefs.clone(),
            s.effective
                .clone()
                .unwrap_or_else(|| s.prefs.resolve_effective(None)),
            method,
            s.mode,
            s.lease.take(),
            s.mute_guard.take(),
            s.asr_session_id.take(),
            s.temp_audio_path.take(),
            s.history_audio_wav.take(),
            s.save_history_audio,
            s.active_app_context.take(),
            s.active_app_context_cancellation.clone(),
            s.activation_target,
            s.app_identity.clone(),
            s.started_at,
            s.recorded_ms.unwrap_or_else(|| {
                s.started_at
                    .map(|value| value.elapsed().as_millis() as u64)
                    .unwrap_or(0)
            }),
            s.assistant_request.clone(),
            s.history_allowed,
            s.trigger,
            s.inline_demo,
            s.intent_context.take(),
            s.ime_bridge.take(),
        )
    };
    drop(mute_guard);
    struct FinalizeImeGuard {
        epoch: u64,
        ctrl: Option<ime_bridge::VoiceImeController>,
    }
    impl Drop for FinalizeImeGuard {
        fn drop(&mut self) {
            self.ctrl = None;
            crate::desktop::native_candidate::end_voice_dictation_suppression(self.epoch);
        }
    }
    let mut ime_guard = FinalizeImeGuard {
        epoch,
        ctrl: ime_bridge_ctrl,
    };
    // 快捷短语（定型文）纯内存整句预匹配（同时兼容 ITN 前原文与 ITN 后数字形式）：
    // 提前到 smart_processing 判定、历史写入与胶囊切态之前，命中时避免误切 smartProcessing 态与残留 smart_skip。
    let matched_snippet = if assistant_request.is_none() {
        let direct = crate::application::snippets::match_voice_snippet_template(
            &text,
            &prefs.snippets,
            prefs.snippets_enabled,
            prefs.snippets_homophone_match,
        );
        direct.or_else(|| {
            if prefs.local_itn_enabled
                && crate::commands::asr::is_local_asr_model(&state, &prefs.asr_model)
            {
                let itn_text = crate::providers::local_asr::apply_chinese_itn(&text);
                if itn_text != text {
                    return crate::application::snippets::match_voice_snippet_template(
                        &itn_text,
                        &prefs.snippets,
                        prefs.snippets_enabled,
                        prefs.snippets_homophone_match,
                    );
                }
            }
            None
        })
    } else {
        None
    };
    let snippet_matched = matched_snippet.is_some();
    let allow_ask = auto_intent_allows(&state, crate::providers::local_llm::Intent::Ask);
    let allow_translate = auto_intent_allows(&state, crate::providers::local_llm::Intent::Translate);
    // 先仅取已就绪的意图上下文（绝不在持 operation 锁时等待异步采集，避免阻塞取消/新会话或延迟 ASR 释放与原文落盘）。
    let mut prefetched_intent_context = intent_receiver
        .as_ref()
        .and_then(|receiver| receiver.borrow().clone());
    let mut should_process_smart_text = !snippet_matched
        && should_run_smart_processing_with_intent(
            &effective,
            &text,
            prefetched_intent_context.as_ref(),
            allow_ask,
            allow_translate,
        );
    // 开启自动意图识别且文本短于最少整理字数，但异步选区/可编辑性采集尚未完成时，
    // 需在释放 operation 锁与 ASR 流后等待其就绪再最终决定是否走智能处理。
    let pending_intent_decision = !snippet_matched
        && !should_process_smart_text
        && assistant_request.is_none()
        && effective.smart_processing_enabled
        && effective.smart_processing_min_chars > 0
        && smart_text_char_count(&text) > 0
        && smart_text_char_count(&text) < effective.smart_processing_min_chars as usize
        && prefetched_intent_context.is_none()
        && intent_receiver.is_some();
    if !history_allowed {
        crate::application::dev_trace::mark_sensitive();
    }
    crate::application::dev_trace::mark(
        "trace.asrFinal",
        serde_json::json!({
            "assistant":assistant_request.is_some(),
            "asrModel":&prefs.asr_model,
            "fileMode":mode == Some(DictationMode::File),
            "appName":app_identity.as_ref().map(|identity| identity.app_name.as_str()),
            "rawTextChars":text.chars().count(),
            "rawText":&text,
            "smartEnabled":effective.smart_processing_enabled,
            "smartWillRun":should_process_smart_text,
            "smartMinChars":effective.smart_processing_min_chars,
            "smartTemplateId":&effective.smart_template_id,
            "smartProviderId":&prefs.smart_llm_provider_id,
            "smartModel":&prefs.smart_llm_model,
            "matchedProfile":&effective.matched_profile,
            "matchedViaShortcut":effective.matched_via_shortcut,
        }),
    );
    // 原文必须先落盘，再释放 ASR / 等待上下文 / 调用智能处理 / 向目标软件输入。
    // 智能助手多轮语音追问由原会话归并更新同一条历史记录，此处跳过写入独立 recognized 记录。
    let is_assistant_follow_up = assistant_request.as_ref().is_some_and(|r| r.follow_up);
    let initial_history = if history_allowed && !text.is_empty() && !is_assistant_follow_up {
        let identity = assistant_request
            .as_ref()
            .and_then(|request| request.identity.clone())
            .or_else(|| app_identity.clone())
            .unwrap_or_default();
        crate::application::history::record(
            &app,
            crate::application::history::NewHistoryEntry {
                task_kind: assistant_request
                    .as_ref()
                    .map(|request| request.action.task_kind())
                    .unwrap_or("dictation")
                    .into(),
                source_text: assistant_request
                    .as_ref()
                    .and_then(|request| request.selection.as_ref())
                    .map(|selection| selection.text.clone())
                    .unwrap_or_else(|| text.clone()),
                output_text: text.clone(),
                smart_processing_applied: assistant_request.is_none() && should_process_smart_text,
                instruction: assistant_request
                    .as_ref()
                    .filter(|request| {
                        request.action
                            != crate::application::assistant::AssistantAction::TranslateSpeech
                    })
                    .map(|_| text.clone())
                    .unwrap_or_default(),
                app_name: identity.app_name,
                process_name: identity.process_name,
                provider_id: history_provider_id(&state, &prefs.asr_model),
                model_id: prefs.asr_model.clone(),
                status: "recognized".into(),
                error: None,
                duration_ms: recorded_duration_ms,
            },
        )
        .map(Some)
    } else {
        Ok(None)
    };
    crate::application::dev_trace::mark("trace.historyWritten", serde_json::json!({}));
    let history_id = initial_history.as_ref().ok().cloned().flatten();
    if let Some(id) = history_id.clone().filter(|id| !id.is_empty() && save_history_audio) {
        let archived_temp = if history_audio_wav.is_none() {
            temp_path.take()
        } else {
            None
        };
        if history_audio_wav.is_some() || archived_temp.is_some() {
            let app_for_audio = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let source_wav = history_audio_wav
                    .as_ref()
                    .map(|wav| wav.path().to_path_buf())
                    .or_else(|| archived_temp.clone());
                if let Some(wav_path) = source_wav {
                    if let Err(error) =
                        crate::application::history::attach_audio(&app_for_audio, &id, &wav_path)
                    {
                        eprintln!("[history] 归档历史录音失败：{error}");
                    }
                }
                drop(history_audio_wav);
                remove_temp(archived_temp);
            });
        }
    } else {
        drop(history_audio_wav);
    }
    if let Ok(mut session) = state.dictation_runtime.session.lock() {
        session.history_id = history_id.clone();
    }
    if let Some(id) = asr {
        let state = app.state::<RuntimeState>();
        let _ = stop_asr_stream_inner(&id, &state);
    }
    crate::application::dev_trace::mark("trace.asrStreamStopped", serde_json::json!({}));
    let state = app.state::<RuntimeState>();
    // 胶囊显示「可跳过」的同时就装好令牌：之后等截图识别、调大模型的任何时刻点击都有效。
    let smart_skip = tokio_util::sync::CancellationToken::new();
    {
        if !finalize_session_is_current(&state, epoch, active_app_context_cancellation.as_ref()) {
            cleanup_stale_finalize(&state, lease, temp_path);
            return;
        }
        let skippable =
            assistant_request.is_none() && (should_process_smart_text || pending_intent_decision);
        if skippable {
            if let Ok(mut session) = state.dictation_runtime.session.lock() {
                if session.is_current(epoch) {
                    session.smart_skip = Some(smart_skip.clone());
                }
            }
        }
        publish_state(&app, None);
        crate::application::dev_trace::mark("trace.statePublished", serde_json::json!({}));
        // ASR 已经结束；无论是普通听写的智能优化，还是智能助手任务，
        // 后续都统一投影为“处理中”，避免模型调用期间仍误显示“识别中”。
        // 只有听写智能处理能跳过，胶囊用 smartProcessing 表示可点击；助手任务用 processing。
        if uses_cursor_capsule(assistant_request.as_ref()) {
            let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let label = if preview.is_empty() {
                "深度思考中…"
            } else {
                preview.as_str()
            };
            crate::desktop::native_answer::native_answer_update_capsule(
                sayit_overlay_core::answer::CapsulePhase::Thinking,
                label,
            );
        } else if (assistant_request.is_some()
            || should_process_smart_text
            || pending_intent_decision)
            && !assistant_request
                .as_ref()
                .is_some_and(|request| request.follow_up)
        {
            if trigger.is_floating_orb() {
                crate::desktop::set_floating_orb_phase(&app, "smartProcessing", "处理中…");
            } else if !inline_demo {
                let indicator = if skippable { "smartProcessing" } else { "processing" };
                let _ = crate::desktop::set_indicator_state(app.clone(), indicator.into());
            }
        }
    }
    crate::application::dev_trace::mark("trace.indicatorUpdated", serde_json::json!({}));
    drop(begin_guard);
    if let Err(error) = initial_history {
        cleanup_stale_finalize(&state, lease, temp_path);
        let _ = fail_with_raw_fallback(
            app,
            epoch,
            format!("识别原文保存失败：{error}"),
            text,
            method,
            FloatingFallbackKind::Processing,
        )
        .await;
        return;
    }
    crate::application::dev_trace::mark("trace.historySaved", serde_json::json!({}));
    // 已释放 operation 锁并停止 ASR 流，此处可安全等待异步辅助功能选区/可编辑性探测完成并支持随时取消。
    if pending_intent_decision {
        if let Some(mut receiver) = intent_receiver.take() {
            let Some(waited) = processing::until_cancelled(
                &processing_cancellation,
                tokio::time::timeout(INTENT_CONTEXT_WAIT, receiver.wait_for(Option::is_some)),
            )
            .await
            else {
                cleanup_stale_finalize(&state, lease, temp_path);
                return;
            };
            prefetched_intent_context =
                waited.ok().and_then(Result::ok).and_then(|ctx| ctx.clone());
        }
        should_process_smart_text = should_run_smart_processing_with_intent(
            &effective,
            &text,
            prefetched_intent_context.as_ref(),
            allow_ask,
            allow_translate,
        );
        if !should_process_smart_text {
            if let Ok(mut session) = state.dictation_runtime.session.lock() {
                if session.is_current(epoch) {
                    session.smart_skip = None;
                }
            }
        }
    }
    // 历史里保留识别原文，标点只加在交给后续处理和输出的文本上；
    // 是否做智能处理已在上面按原文字数判断。这次真会做智能处理时由大模型整理标点，不再先补。
    let text = if prefs.local_itn_enabled
        && crate::commands::asr::is_local_asr_model(&state, &prefs.asr_model)
    {
        crate::providers::local_asr::apply_chinese_itn(&text)
    } else {
        text
    };
    let asr_text = text.clone();
    let mut smart_run = None;
    let mut smart_skipped = false;
    let mut intent_dispatched = false;
    let mut assistant_processed = None;
    let (processed, raw_text, active_app_context, smart_applied, learned_rule_ids) =
        if let Some((template_content, _trigger, kind)) = matched_snippet {
            drop(active_app_context);
            let Some(expanded) = processing::until_cancelled(
                &processing_cancellation,
                async move {
                    tokio::task::spawn_blocking(move || {
                        crate::application::snippets::render_snippet_content(&template_content)
                    })
                    .await
                    .unwrap_or_default()
                },
            )
            .await
            else {
                cleanup_stale_finalize(&state, lease, temp_path);
                return;
            };
            crate::application::dev_trace::mark(
                "trace.snippetMatched",
                serde_json::json!({
                    "matchKind": kind.as_str(),
                    "outputTextChars": expanded.chars().count(),
                }),
            );
            crate::application::dev_trace::mark(
                "trace.rulesDone",
                serde_json::json!({
                    "outputTextChars": expanded.chars().count(),
                    "outputText": &expanded,
                    "learnedRuleIds": [],
                }),
            );
            (expanded, asr_text.clone(), String::new(), false, Vec::new())
        } else {
        let text = if assistant_request.is_none() && should_process_smart_text {
            text
        } else {
            punctuate_local_asr_text(&state, &prefs, text).await
        };
        let asks_with_screen = assistant_request.as_ref().is_some_and(|request| {
            request.action == crate::application::assistant::AssistantAction::Ask
        });
        // 留着这次的上下文记录（含动态上下文），整理之后给“这个”“这里”补注。
        let mut referents: Option<crate::active_app_context::CapturedActiveAppContext> = None;
        let mut active_app_context = if assistant_request.is_some() && !asks_with_screen {
            drop(active_app_context);
            String::new()
        } else if assistant_request.is_none() && !should_process_smart_text {
            // 延迟截图不会自行进入 OCR；尽早释放句柄与截图，短文本不占用后续资源。
            drop(active_app_context);
            if effective.smart_processing_enabled && !text.is_empty() {
                crate::development_debug_log(
                    "dictation",
                    format_args!(
                        "智能处理已跳过：识别文本字符数={}，最少字符数={}",
                        smart_text_char_count(&text),
                        effective.smart_processing_min_chars,
                    ),
                );
            }
            String::new()
        } else if let Some(handle) = active_app_context {
            'capture: {
                let Some(captured) = processing::until_cancelled(&processing_cancellation, async {
                    tokio::select! {
                        biased;
                        _ = smart_skip.cancelled() => None,
                        captured = state.active_app_context.resolve_dictation_capture(handle) => {
                            Some(captured)
                        }
                    }
                })
                .await
                else {
                    cleanup_stale_finalize(&state, lease, temp_path);
                    return;
                };
                // 用户已点跳过：不再等截图识别，智能处理也不会再用到上下文。
                let Some(captured) = captured else {
                    break 'capture String::new();
                };
                let current_session = state.dictation_runtime.session.lock().ok();
                if current_session.as_deref().is_some_and(|session| {
                    session.epoch == epoch
                        && session.phase == DictationPhase::Injecting
                        && !active_app_context_cancellation
                            .as_ref()
                            .is_some_and(|cancellation| cancellation.is_cancelled())
                }) {
                    // 保持会话锁直到 summary 写入完成，避免取消或新会话插在
                    // current 检查与 remember 之间，让旧会话覆盖最近上下文。
                    state.active_app_context.remember(&captured);
                    let raw_prompt = captured.format_for_prompt();
                    let prompt = if effective.active_app_context_redaction_enabled {
                        crate::active_app_context::redact_sensitive_text(&raw_prompt)
                    } else {
                        raw_prompt
                    };
                    crate::development_debug_log(
                        "dictation",
                        format_args!(
                            "本次语音输入采用的软件上下文：状态={:?}，字符数={}，脱敏={}\n--- 上下文开始 ---\n{}\n--- 上下文结束 ---",
                            captured.status,
                            prompt.chars().count(),
                            effective.active_app_context_redaction_enabled,
                            prompt,
                        ),
                    );
                    referents = Some(captured);
                    prompt
                } else {
                    String::new()
                }
            }
        } else {
            String::new()
        };
        crate::application::dev_trace::mark(
            "trace.contextReady",
            serde_json::json!({"activeAppContextChars":active_app_context.chars().count()}),
        );
        if let Some(request) = assistant_request.as_mut() {
            request.screen = std::mem::take(&mut active_app_context);
        }
        // 回答问题的大模型看不到用户的屏幕：问题里的“这个”“这里”补上说话时指着或选中的内容。
        let text = match &referents {
            Some(context) if asks_with_screen => context.annotate_references(&text, &text),
            _ => text,
        };
        // 延迟 OCR 最长会等待新的 5 秒截止。等待期间若用户取消或开始了新会话，
        // 旧会话不得继续调用智能处理，更不能注入文本。
        if !finalize_session_is_current(&state, epoch, active_app_context_cancellation.as_ref()) {
            cleanup_stale_finalize(&state, lease, temp_path);
            return;
        }
        // 普通听写固定采用：ASR 原文 → 智能处理 → 本地规则 → 个性化精确纠错。
        // 本地规则是用户对**最终文本**的确定性兜底修正，必须作用在大模型输出之上；
        // 顺序反过来的话，用户为聊天框关掉的句末标点会被 LLM 重新补回、自定义查找替换
        // 也会被改回去，现象是「规则开着但没生效」且没有任何提示。
        // 智能助手有独立任务语义，不参与这条个性化纠错流水线。
        let raw_text = text.clone();
        assistant_processed = if let Some(request) = assistant_request.as_mut() {
            request.history_id = history_id.clone();
            request.history_allowed = history_allowed;
            let Some(result) = processing::until_cancelled(
                &processing_cancellation,
                crate::application::assistant::process(&app, &state, request, &text),
            )
            .await else {
                cleanup_stale_finalize(&state, lease, temp_path);
                return;
            };
            match result {
                Ok(value) => Some(value),
                Err(error) => {
                    if !finalize_session_is_current(
                        &state,
                        epoch,
                        active_app_context_cancellation.as_ref(),
                    ) {
                        cleanup_stale_finalize(&state, lease, temp_path);
                        return;
                    }
                    if let Some(lease) = &lease {
                        let _ = state.audio_session.release(lease);
                    }
                    remove_temp(temp_path.clone());
                    let identity = request.identity.clone().unwrap_or_default();
                    if history_allowed && !is_assistant_follow_up {
                        if let Err(error) = crate::application::history::record_or_update(
                            &app,
                            history_id.as_deref(),
                            crate::application::history::NewHistoryEntry {
                                task_kind: request.action.task_kind().into(),
                                source_text: request
                                    .selection
                                    .as_ref()
                                    .map(|value| value.text.clone())
                                    .unwrap_or_else(|| raw_text.clone()),
                                output_text: raw_text.clone(),
                                smart_processing_applied: false,
                                instruction: if request.action
                                    == crate::application::assistant::AssistantAction::TranslateSpeech
                                {
                                    String::new()
                                } else {
                                    raw_text.clone()
                                },
                                app_name: identity.app_name,
                                process_name: identity.process_name,
                                provider_id: history_provider_id(&state, &prefs.asr_model),
                                model_id: prefs.asr_model.clone(),
                                status: "failed".into(),
                                error: Some(error.clone()),
                                duration_ms: request.started_at.elapsed().as_millis() as u64,
                            },
                        ) {
                            eprintln!("[history] 保存助手失败结果失败：{error}");
                        }
                    }
                    crate::application::assistant::publish_answer(
                        &app,
                        request,
                        String::new(),
                        Some(error.clone()),
                        false,
                    );
                    let _ = fail(app, epoch, error).await;
                    return;
                }
            }
        } else {
            None
        };
        let smart_processed = if let Some(result) = &assistant_processed {
            result.output.clone()
        } else if should_process_smart_text {
            let Some(template) = prefs
                .smart_templates
                .iter()
                .find(|template| template.id == effective.smart_template_id)
            else {
                let state = app.state::<RuntimeState>();
                if let Some(lease) = &lease {
                    let _ = state.audio_session.release(lease);
                }
                remove_temp(temp_path.clone());
                let fallback =
                    smart_failure_fallback_text(&state, &prefs, &effective, text.clone()).await;
                let _ = fail_with_raw_fallback(
                    app,
                    epoch,
                    "当前智能处理模板不存在".to_string(),
                    fallback,
                    method.clone(),
                    FloatingFallbackKind::Processing,
                )
                .await;
                return;
            };
            if !finalize_session_is_current(&state, epoch, active_app_context_cancellation.as_ref()) {
                cleanup_stale_finalize(&state, lease, temp_path);
                return;
            }
            let mut intent_context = match prefetched_intent_context.take() {
                Some(context) => Some(context),
                None => match intent_receiver {
                    Some(mut receiver) => tokio::time::timeout(
                        INTENT_CONTEXT_WAIT,
                        receiver.wait_for(Option::is_some),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|context| context.clone()),
                    None => None,
                },
            };
            if let Some(context) = intent_context.as_mut() {
                crate::application::assistant::recheck_editable_if_needed(context, activation_target)
                    .await;
            }
            let smart_result = processing::until_cancelled(&processing_cancellation, async {
                tokio::select! {
                    biased;
                    _ = smart_skip.cancelled() => None,
                    result = crate::application::smart_text::process_smart_text(
                        &state,
                        &text,
                        &template.id,
                        &template.prompt,
                        &active_app_context,
                        app_identity
                            .as_ref()
                            .map(|identity| identity.app_name.as_str())
                            .unwrap_or_default(),
                        &prefs.smart_llm_provider_id,
                        &prefs.smart_llm_model,
                        intent_context.as_ref(),
                        effective.smart_overrides(),
                    ) => Some(result),
                }
            })
            .await;
            if let Ok(mut session) = state.dictation_runtime.session.lock() {
                if session.is_current(epoch) {
                    session.smart_skip = None;
                }
            }
            let Some(smart_result) = smart_result else {
                cleanup_stale_finalize(&state, lease, temp_path);
                return;
            };
            if !finalize_session_is_current(&state, epoch, active_app_context_cancellation.as_ref()) {
                cleanup_stale_finalize(&state, lease, temp_path);
                return;
            }
            match smart_result {
                // 用户跳过：智能处理时没补标点，这里补上再交给本地规则。
                None => {
                    smart_skipped = true;
                    punctuate_local_asr_text(&state, &prefs, text.clone()).await
                }
                Some(Ok(run)) => {
                    let mut output = run.output.clone();
                    let command = run
                        .intent
                        .as_ref()
                        .filter(|intent| intent.intent != crate::providers::local_llm::Intent::Dictate)
                        .map(|intent| (intent.intent, intent.output.clone()));
                    smart_run = Some(run);
                    if let Some((intent, local_output)) = command {
                        let dispatched = match intent_context.clone() {
                            Some(context) => {
                                let Some(dispatched) = processing::until_cancelled(
                                    &processing_cancellation,
                                    crate::application::assistant::dispatch_intent(
                                        &app,
                                        &state,
                                        intent,
                                        &local_output,
                                        context,
                                        activation_target,
                                        app_identity.clone(),
                                        &text,
                                    ),
                                )
                                .await
                                else {
                                    cleanup_stale_finalize(&state, lease, temp_path);
                                    return;
                                };
                                dispatched
                            }
                            None => None,
                        };
                        let as_dictation = match dispatched {
                            Some((request, Ok(processed))) => {
                                output = processed.output.clone();
                                assistant_processed = Some(processed);
                                assistant_request = Some(request);
                                intent_dispatched = true;
                                false
                            }
                            // 有选中时按听写插入会覆盖选区，只报错；没有选中时插入不会弄丢任何内容，
                            // 而判成指令却执行失败的多半本来就是听写，按听写插入。
                            Some((request, Err(error))) if request.selection.is_some() => {
                                if let Some(lease) = &lease {
                                    let _ = state.audio_session.release(lease);
                                }
                                remove_temp(temp_path.clone());
                                crate::application::assistant::publish_answer(
                                    &app,
                                    &request,
                                    String::new(),
                                    Some(error.clone()),
                                    false,
                                );
                                let _ = fail(app, epoch, error).await;
                                return;
                            }
                            Some((request, Err(error))) => {
                                crate::application::assistant::publish_answer(
                                    &app,
                                    &request,
                                    String::new(),
                                    Some(format!("{error}（已按听写插入）")),
                                    false,
                                );
                                true
                            }
                            None => true,
                        };
                        if as_dictation {
                            let Some(result) = processing::until_cancelled(
                                &processing_cancellation,
                                crate::application::smart_text::polish_as_dictation(
                                    &state,
                                    &prefs.smart_llm_provider_id,
                                    &prefs.smart_llm_model,
                                    &template.id,
                                    &template.prompt,
                                    &text,
                                    &active_app_context,
                                    app_identity
                                        .as_ref()
                                        .map(|identity| identity.app_name.as_str())
                                        .unwrap_or_default(),
                                    intent_context.as_ref(),
                                    effective.smart_overrides(),
                                ),
                            )
                            .await
                            else {
                                cleanup_stale_finalize(&state, lease, temp_path);
                                return;
                            };
                            match result {
                                Ok(value) => output = value,
                                Err(error) => {
                                    if let Some(lease) = &lease {
                                        let _ = state.audio_session.release(lease);
                                    }
                                    remove_temp(temp_path.clone());
                                    let _ = fail_with_raw_fallback(
                                        app,
                                        epoch,
                                        error,
                                        text.clone(),
                                        method.clone(),
                                        FloatingFallbackKind::Processing,
                                    )
                                    .await;
                                    return;
                                }
                            }
                        }
                    }
                    output
                }
                Some(Err(error)) => {
                    if let Some(lease) = &lease {
                        let _ = state.audio_session.release(lease);
                    }
                    remove_temp(temp_path.clone());
                    let fallback =
                        smart_failure_fallback_text(&state, &prefs, &effective, text.clone()).await;
                    let _ = fail_with_raw_fallback(
                        app,
                        epoch,
                        error,
                        fallback,
                        method.clone(),
                        FloatingFallbackKind::Processing,
                    )
                    .await;
                    return;
                }
            }
        } else {
            text.clone()
        };
        let smart_applied = assistant_request.is_none() && should_process_smart_text && !smart_skipped;
        crate::application::dev_trace::mark(
            "trace.smartDone",
            serde_json::json!({"smartTextChars":smart_processed.chars().count()}),
        );
        // 对 AI 说话时对面看不到用户的屏幕，给“这个”“这里”补上说话时选中或鼠标指着的内容；
        // 发给人的话不动。补注在本地规则之前，规则仍作用在最终文本上。
        let talks_to_ai = app_identity.as_ref().is_some_and(|identity| {
            matches!(
                crate::application::smart_text::app_scene_for_state(&state, &identity.app_name),
                "AI 对话" | "终端"
            )
        });
        let smart_processed = match &referents {
            Some(context) if assistant_request.is_none() && talks_to_ai => {
                context.annotate_references(&text, &smart_processed)
            }
            _ => smart_processed,
        };
        // 本地规则在这里才执行：作用对象是智能处理之后的最终文本。
        let locally_processed = if assistant_request.is_some() {
            smart_processed
        } else {
            match apply_rules(&smart_processed, &prefs, effective.local_rules_enabled) {
                Ok(value) => value,
                Err(error) => {
                    if let Some(lease) = &lease {
                        let _ = state.audio_session.release(lease);
                    }
                    remove_temp(temp_path.clone());
                    let _ = fail_with_raw_fallback(
                        app,
                        epoch,
                        error,
                        raw_text.clone(),
                        method.clone(),
                        FloatingFallbackKind::Processing,
                    )
                    .await;
                    return;
                }
            }
        };
        let learning_app_name = assistant_request
            .as_ref()
            .and_then(|request| request.identity.as_ref())
            .or(app_identity.as_ref())
            .map(|identity| identity.app_name.as_str())
            .unwrap_or_default();
        let learned = if assistant_processed.is_none() {
            crate::application::learning::apply_active_rules(
                &state,
                &locally_processed,
                learning_app_name,
            )
        } else {
            crate::application::learning::AppliedLearning {
                text: locally_processed,
                rule_ids: Vec::new(),
            }
        };
        let processed = learned.text;
        crate::application::dev_trace::mark(
            "trace.rulesDone",
            serde_json::json!({
                "outputTextChars":processed.chars().count(),
                "outputText":&processed,
                "learnedRuleIds":&learned.rule_ids,
            }),
        );
        (processed, raw_text, active_app_context, smart_applied, learned.rule_ids)
    };
    if !finalize_session_is_current(&state, epoch, active_app_context_cancellation.as_ref()) {
        cleanup_stale_finalize(&state, lease, temp_path);
        return;
    }
    // 与 start/cancel 串行化“最后一次 current 检查 + 注入 + 会话提交 + UI 终态”。
    // cancel 若先取得锁，本次不会注入；注入若已开始，则 cancel 会在其完成后收尾。
    let operation = state.dictation_runtime.operation.clone();
    let _guard = operation.lock().await;
    if !finalize_session_is_current(&state, epoch, active_app_context_cancellation.as_ref()) {
        cleanup_stale_finalize(&state, lease, temp_path);
        return;
    }
    let assistant_detached = assistant_processed.as_ref().is_some_and(|a| a.detached);
    if !assistant_detached {
        if let Some(id) = history_id.as_deref() {
            if let Err(error) = crate::application::history::update_result(
                &app,
                id,
                Some(&processed),
                "processed",
                None,
                started_at
                    .map(|time| time.elapsed().as_millis() as u64)
                    .unwrap_or(0),
                smart_run
                    .as_ref()
                    .map(|run| serde_json::json!(run).to_string())
                    .as_deref(),
            ) {
                eprintln!("[history] 保存处理结果失败（原文已保留）：{error}");
            }
            if let Err(error) =
                crate::application::learning::record_rule_applications(&app, id, &learned_rule_ids)
            {
                crate::application::diagnostics::event(
                    "warn",
                    "learning.ruleApplicationsFailed",
                    serde_json::json!({"historyId":id,"errorCode":"historyWriteFailed","detail":error}),
                );
            }
        }
    }
    #[cfg(feature = "performance-acceptance")]
    let acceptance_delivery = {
        super::performance_acceptance::capture_dictation_output(&processed);
        true
    };
    #[cfg(not(feature = "performance-acceptance"))]
    let acceptance_delivery = false;
    // 普通听写在粘贴前就收起胶囊，结束音跟着在那里发出，收尾处不再重复。
    let mut end_cue_played = false;
    let injection_result = if acceptance_delivery || processed.is_empty() {
        Ok(())
    } else if trigger.is_floating_orb() {
        if !trigger.target_confirmed() {
            Err(crate::i18n::tr3(
                "未能确认底层目标窗口",
                "未能確認目標視窗",
                "Could not verify target window",
            )
            .into())
        } else {
            match activation_target {
                Some(target) => match prepare_target_for_injection(target).await {
                    Ok(()) => {
                        let identity = app_identity
                            .clone()
                            .or_else(|| crate::active_app_context::app_identity(target))
                            .unwrap_or_default();
                        let observation = if assistant_request.is_none()
                            && !snippet_matched
                            && mode != Some(DictationMode::File)
                        {
                            crate::application::final_draft::prepare(
                                &app,
                                history_id.as_deref(),
                                target,
                                &identity,
                                &processed,
                            )
                            .await
                        } else {
                            None
                        };
                        let injection_result =
                            inject_text_inner(processed.clone(), Some(method.clone())).await;
                        if injection_result.is_ok() {
                            crate::application::assistant::record_delivery(
                                &state, target, &processed,
                            );
                        }
                        if let Some(observation) = observation {
                            if injection_result.is_ok() {
                                crate::application::final_draft::mark_injected(&app, observation);
                            } else {
                                crate::application::final_draft::cancel(
                                    &app,
                                    observation,
                                    "injectionFailed",
                                );
                            }
                        }
                        injection_result
                    }
                    Err(error) => Err(error),
                },
                None => Err(crate::i18n::tr3(
                    "语音输入开始时的目标窗口已丢失",
                    "開始語音輸入時的目標視窗已遺失",
                    "Original target window was lost",
                )
                .into()),
            }
        }
    } else if let (Some(request), Some(assistant)) =
        (assistant_request.as_ref(), assistant_processed.as_ref())
    {
        if assistant.show_answer {
            crate::application::assistant::publish_answer_with_reasoning(
                &app,
                request,
                processed.clone(),
                assistant.reasoning.clone(),
                None,
                true,
            );
        }
        if assistant.should_inject {
            if let Some(target) = request.target {
                match prepare_target_for_injection(target).await {
                    Ok(()) => {
                        let result =
                            inject_text_inner(processed.clone(), Some(method.clone())).await;
                        if result.is_ok() {
                            crate::application::assistant::record_delivery(
                                &state, target, &processed,
                            );
                        }
                        result
                    }
                    Err(error) => Err(error),
                }
            } else {
                Err("智能助手的原目标窗口已丢失".into())
            }
        } else {
            Ok(())
        }
    } else {
        match activation_target {
            Some(target) => match prepare_target_for_injection(target).await {
                Ok(()) => {
                    let identity = app_identity
                        .clone()
                        .or_else(|| crate::active_app_context::app_identity(target))
                        .unwrap_or_default();
                    let observation = if !snippet_matched && mode != Some(DictationMode::File) {
                        crate::application::final_draft::prepare(
                            &app,
                            history_id.as_deref(),
                            target,
                            &identity,
                            &processed,
                        )
                        .await
                    } else {
                        None
                    };
                    // 粘贴之后还要等剪贴板恢复、写历史，胶囊在这里就开始退场，和文字上屏同步；
                    // 粘贴失败时下面的剪贴板兜底会重新显示提示。
                    if !trigger.is_floating_orb() {
                        play_cue_async(app.clone(), "end", &prefs);
                        end_cue_played = true;
                        if !inline_demo {
                            let _ = crate::desktop::set_indicator_state(app.clone(), "hidden".into());
                        }
                    }
                    // 轨道 A：前台仍处于原绑定的说吧输入法非密码框会话且为单行文本时，直接原生 Commit 上屏（不动剪贴板）；
                    // 含换行、焦点已切走或推送失败时无缝降级至轨道 B 剪贴板粘贴。
                    let committed_via_ime = if let Some(ctrl) = ime_guard.ctrl.as_mut() {
                        if ctrl.is_native() {
                            match ctrl.try_commit(&processed) {
                                Ok(true) => {
                                    ime_guard.ctrl = None;
                                    true
                                }
                                Ok(false) => {
                                    ime_guard.ctrl = None;
                                    crate::application::diagnostics::event(
                                        "info",
                                        "dictation.imeFallbackToClipboard",
                                        serde_json::json!({
                                            "sessionId": epoch,
                                            "reason": if processed.contains('\n') || processed.contains('\r') {
                                                "multilineUsesClipboard"
                                            } else {
                                                "sessionInactiveOrSwitched"
                                            }
                                        }),
                                    );
                                    false
                                }
                                Err(err) => {
                                    ime_guard.ctrl = None;
                                    crate::application::diagnostics::event(
                                        "warn",
                                        "dictation.imeFallbackToClipboard",
                                        serde_json::json!({
                                            "sessionId": epoch,
                                            "reason": err
                                        }),
                                    );
                                    false
                                }
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    let injection_result = if committed_via_ime {
                        Ok(())
                    } else {
                        inject_text_inner(processed.clone(), Some(method.clone())).await
                    };
                    if injection_result.is_ok() {
                        crate::application::assistant::record_delivery(
                            &state, target, &processed,
                        );
                    }
                    if let Some(observation) = observation {
                        if injection_result.is_ok() {
                            crate::application::final_draft::mark_injected(&app, observation);
                        } else {
                            crate::application::final_draft::cancel(
                                &app,
                                observation,
                                "injectionFailed",
                            );
                        }
                    }
                    injection_result
                }
                Err(error) => Err(error),
            },
            None => Err("语音输入开始时的目标窗口已丢失".into()),
        }
    };
    // 结果本该直接上屏（听写、翻译输入、可编辑选区的改写）却注入不了时，留在剪贴板并提示粘贴；
    // 要在回答窗里看的结果交给回答窗显示错误。
    let delivers_into_input = assistant_processed
        .as_ref()
        .is_none_or(|assistant| !assistant.show_answer);
    let delivery_outcome = match injection_result {
        Ok(()) => DeliveryOutcome::Injected,
        Err(delivery_error) if delivers_into_input && !processed.is_empty() => {
            clipboard_delivery_outcome(
                delivery_error,
                write_clipboard_text_inner(processed.clone()).await,
            )
        }
        Err(error) => DeliveryOutcome::Failed(error),
    };
    let used_clipboard_fallback =
        matches!(&delivery_outcome, DeliveryOutcome::ClipboardFallback { .. });
    let missing_accessibility_fallback = matches!(
        &delivery_outcome,
        DeliveryOutcome::ClipboardFallback { delivery_error }
            if is_accessibility_permission_error(delivery_error)
    );
    if let Some(lease) = lease {
        let _ = state.audio_session.release(&lease);
    }
    remove_temp(temp_path);
    let delivery_error = match &delivery_outcome {
        DeliveryOutcome::Injected => None,
        DeliveryOutcome::ClipboardFallback { delivery_error } => Some(delivery_error.as_str()),
        DeliveryOutcome::Failed(error) => Some(error.as_str()),
    };
    crate::application::diagnostics::event(
        if matches!(&delivery_outcome, DeliveryOutcome::Injected) {
            "info"
        } else {
            "warn"
        },
        "dictation.injectionFinished",
        serde_json::json!({
            "sessionId":epoch,
            "historyId":&history_id,
            "status":match &delivery_outcome {
                DeliveryOutcome::Injected => "succeeded",
                DeliveryOutcome::ClipboardFallback { .. } => "clipboardFallback",
                DeliveryOutcome::Failed(_) => "failed",
            },
            "outputTextChars":processed.chars().count(),
            "outputTextFingerprint":crate::application::diagnostics::fingerprint(&processed),
            "smartProcessingApplied":smart_applied,
            "errorCode":delivery_error.map(|_| "injectionFailed"),
            "detail":delivery_error,
        }),
    );
    if let DeliveryOutcome::Failed(e) = &delivery_outcome {
        let e = e.clone();
        if let Some(request) = assistant_request.as_ref() {
            crate::application::assistant::publish_answer(
                &app,
                request,
                processed.clone(),
                Some(e.clone()),
                true,
            );
            let identity = request.identity.clone().unwrap_or_default();
            if history_allowed {
                if let Err(error) = crate::application::history::record_or_update(
                    &app,
                    history_id.as_deref(),
                    crate::application::history::NewHistoryEntry {
                        task_kind: request.action.task_kind().into(),
                        source_text: raw_text.clone(),
                        output_text: processed.clone(),
                        smart_processing_applied: false,
                        instruction: raw_text.clone(),
                        app_name: identity.app_name,
                        process_name: identity.process_name,
                        provider_id: history_provider_id(&state, &prefs.asr_model),
                        model_id: prefs.asr_model.clone(),
                        status: "failed".into(),
                        error: Some(e.clone()),
                        duration_ms: request.started_at.elapsed().as_millis() as u64,
                    },
                ) {
                    eprintln!("[history] 保存助手输入失败结果失败：{error}");
                }
            }
            drop(_guard);
            let _ = fail(app, epoch, e).await;
            return;
        }
        // fail 负责在同一把 operation 锁下提交失败终态，避免与 start/cancel 交错。
        drop(_guard);
        let _ = fail_with_raw_fallback(
            app,
            epoch,
            e,
            processed.clone(),
            method,
            FloatingFallbackKind::Delivery,
        )
        .await;
        return;
    }
    let committed = if let Ok(mut s) = state.dictation_runtime.session.lock() {
        if s.epoch == epoch
            && s.phase == DictationPhase::Injecting
            && !active_app_context_cancellation
                .as_ref()
                .is_some_and(|cancellation| cancellation.is_cancelled())
        {
            s.phase = DictationPhase::Idle;
            s.mode = None;
            s.public_id = None;
            s.file_job_id = None;
            s.committed.clear();
            s.segment.clear();
            s.active_app_context_cancellation = None;
            s.activation_target = None;
            s.trigger = DictationTrigger::Standard;
            s.inline_demo = false;
            s.error = None;
            s.pending_fallback = None;
            s.assistant_request = None;
            s.smart_skip = None;
            true
        } else {
            false
        }
    } else {
        false
    };
    if !committed {
        return;
    }
    let identity = assistant_request
        .as_ref()
        .and_then(|request| request.identity.clone())
        .or(app_identity)
        .unwrap_or_default();
    // 敏感输入框、助手指令和快捷短语展开不进训练样本；处理结果只是当时实际插入的文字，供参考。
    if crate::application::dev_trace::training_samples_enabled()
        && history_allowed
        && !snippet_matched
        && (assistant_request.is_none() || intent_dispatched)
        && !asr_text.is_empty()
    {
        crate::application::dev_trace::append_training_sample(serde_json::json!({
            "time":crate::application::diagnostics::now_millis() as u64,
            "rawText":&asr_text,
            "outputText":&processed,
            "appContext":&active_app_context,
            "appName":&identity.app_name,
            "processName":&identity.process_name,
            "settings":crate::application::smart_text::training_sample_settings(
                &state,
                &identity.app_name,
                effective.smart_overrides(),
            ),
            "asrModel":&prefs.asr_model,
            "smartApplied":smart_applied,
            "smartTemplateId":&effective.smart_template_id,
            "intent":smart_run.as_ref().and_then(|run| run.intent.as_ref()),
        }));
    }
    let task_kind = assistant_request
        .as_ref()
        .map(|request| request.action.task_kind())
        .unwrap_or("dictation");
    let history_source = assistant_request
        .as_ref()
        .and_then(|request| {
            request
                .selection
                .as_ref()
                .map(|selection| selection.text.clone())
        })
        .unwrap_or_else(|| raw_text.clone());
    let instruction = assistant_request
        .as_ref()
        .filter(|request| {
            request.action != crate::application::assistant::AssistantAction::TranslateSpeech
        })
        .map(|_| raw_text.clone())
        .unwrap_or_default();
    let assistant_detached = assistant_processed.as_ref().is_some_and(|a| a.detached);
    if history_allowed && !assistant_detached && (!history_source.is_empty() || !processed.is_empty()) {
        if let Err(error) = crate::application::history::record_or_update(
            &app,
            history_id.as_deref(),
            crate::application::history::NewHistoryEntry {
                task_kind: task_kind.into(),
                source_text: history_source,
                output_text: processed.clone(),
                smart_processing_applied: smart_applied,
                instruction,
                app_name: identity.app_name,
                process_name: identity.process_name,
                provider_id: history_provider_id(&state, &prefs.asr_model),
                model_id: prefs.asr_model.clone(),
                status: "succeeded".into(),
                error: None,
                duration_ms: assistant_request
                    .as_ref()
                    .map(|request| request.started_at.elapsed().as_millis() as u64)
                    .or_else(|| started_at.map(|value| value.elapsed().as_millis() as u64))
                    .unwrap_or(0),
            },
        ) {
            eprintln!("[history] 保存最终结果失败（原文已保留）：{error}");
        }
    }
    crate::application::diagnostics::event(
        "info",
        "dictation.completed",
        serde_json::json!({
            "sessionId":epoch,
            "historyId":&history_id,
            "status":"succeeded",
            "durationMs":started_at.map(|value| value.elapsed().as_millis()).unwrap_or(0),
            "outputTextChars":processed.chars().count(),
            "outputTextFingerprint":crate::application::diagnostics::fingerprint(&processed),
        }),
    );
    crate::application::diagnostics::content_event(
        "dictation.completed",
        serde_json::json!({"historyId":&history_id,"outputText":&processed}),
    );
    let _ = crate::application::history::record_usage(&app, &processed, recorded_duration_ms);
    hotkey::set_dictation_active(false);
    if trigger.is_floating_orb() {
        if !used_clipboard_fallback && !processed.is_empty() {
            if let Some(target) = activation_target {
                crate::desktop::record_floating_orb_injected_target(&app, target);
            }
        }
        let auto_enter_target = (!used_clipboard_fallback && !processed.is_empty())
            .then_some(activation_target)
            .flatten()
            .filter(|_| crate::desktop::floating_orb_auto_enter_enabled(&app));
        let submit_enter_target =
            (!used_clipboard_fallback && auto_enter_target.is_none() && !processed.is_empty())
                .then_some(activation_target)
                .flatten();
        if let Some(target) = submit_enter_target {
            crate::desktop::arm_floating_orb_submit_enter(&app, target);
        }
        play_floating_orb_cue(&app, "end", &prefs);
        if let Some(target) = auto_enter_target {
            crate::desktop::auto_submit_floating_orb_enter(app.clone(), target);
        } else if used_clipboard_fallback {
            let fallback_notice = if missing_accessibility_fallback {
                crate::i18n::tr3(
                    "缺少辅助功能权限，已复制请粘贴",
                    "缺少輔助使用權限，已複製請貼上",
                    "Accessibility needed — copied, paste manually",
                )
            } else {
                crate::i18n::tr3("已复制，请粘贴", "已複製，請貼上", "Copied — paste to insert")
            };
            crate::desktop::complete_floating_orb(
                app.clone(),
                "fallback",
                fallback_notice.to_string(),
                CLIPBOARD_FALLBACK_NOTICE_MS,
            );
        } else {
            let (message, delay) = if processed.is_empty() {
                (crate::i18n::tr3("未识别到内容", "未辨識到內容", "No speech detected"), 2000)
            } else if submit_enter_target.is_some() {
                // 悬浮球需要保持展示到快捷回车窗口结束，用户才有机会点击。
                (crate::i18n::tr3("已完成", "已完成", "Done"), crate::desktop::ORB_SUBMIT_ENTER_WINDOW_MS)
            } else {
                (crate::i18n::tr3("已完成", "已完成", "Done"), 1200)
            };
            crate::desktop::complete_floating_orb(
                app.clone(),
                "success",
                message.to_string(),
                delay,
            );
        }
    } else {
        // 结束音先发出，再收起胶囊：声音和胶囊消失同时被感知。
        if !end_cue_played {
            play_cue_async(app.clone(), "end", &prefs);
        }
        if !inline_demo {
            if missing_accessibility_fallback {
                let _ = crate::desktop::show_dictation_indicator_notice(
                    &app,
                    crate::i18n::tr3(
                        "缺少辅助功能权限，已复制请粘贴",
                        "缺少輔助使用權限，已複製請貼上",
                        "Accessibility needed — copied, paste manually",
                    )
                    .to_string(),
                );
            } else if used_clipboard_fallback {
                let _ = crate::desktop::show_dictation_indicator_clipboard_fallback(&app);
                schedule_clipboard_fallback_hide(app.clone(), epoch);
            } else {
                let _ = crate::desktop::set_indicator_state(app.clone(), "hidden".into());
            }
        }
    }
    let state_error = if inline_demo && used_clipboard_fallback {
        Some(if missing_accessibility_fallback {
            crate::i18n::tr3(
                "缺少辅助功能权限，无法自动填入输入框，结果已复制到剪贴板",
                "缺少輔助使用權限，無法自動填入輸入框，結果已複製到剪貼簿",
                "Accessibility permission is required to insert text automatically; result copied to clipboard",
            )
            .to_string()
        } else {
            crate::i18n::tr3(
                "未能自动填入输入框，结果已复制到剪贴板",
                "未能自動填入輸入框，結果已複製到剪貼簿",
                "Could not insert text automatically; result copied to clipboard",
            )
            .to_string()
        })
    } else {
        None
    };
    publish_state_with_text(
        &app,
        state_error,
        processed,
        None,
        !trigger.is_floating_orb()
            && !inline_demo
            && !used_clipboard_fallback
            && should_show_final_text_in_indicator(mode)
            && !assistant_request
                .as_ref()
                .is_some_and(|request| request.follow_up)
            && !uses_cursor_capsule(assistant_request.as_ref()),
    );
}

async fn use_pending_fallback(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RuntimeState>();
    let operation = state.dictation_runtime.operation.clone();
    let _guard = operation.lock().await;
    let (epoch, pending, prefs, mode) = {
        let mut session = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        let pending = session.begin_pending_fallback()?;
        (session.epoch, pending, session.prefs.clone(), session.mode)
    };
    publish_state(&app, None);
    let _ = crate::desktop::set_indicator_state(app.clone(), "hidden".into());

    let result = async {
        let target = pending
            .activation_target
            .ok_or_else(|| "无法定位语音输入开始时的目标窗口，请重新聚焦输入框后再语音输入".to_string())?;
        crate::active_app_context::activate_target(target)?;
        sleep(Duration::from_millis(120)).await;
        inject_text_inner(pending.text.clone(), Some(pending.method.clone())).await
    }
    .await;

    if let Err(error) = result {
        if let Ok(mut session) = state.dictation_runtime.session.lock() {
            if session.epoch == epoch && session.phase == DictationPhase::Injecting {
                session.phase = DictationPhase::Failed;
                session.error = Some(error.clone());
            }
        }
        let _ = crate::desktop::show_dictation_indicator_error(&app, error.clone(), true);
        publish_state(&app, Some(error.clone()));
        return Err(error);
    }

    let committed = state
        .dictation_runtime
        .session
        .lock()
        .map(|mut session| {
            if session.epoch != epoch || session.phase != DictationPhase::Injecting {
                return false;
            }
            session.phase = DictationPhase::Idle;
            session.mode = None;
            session.public_id = None;
            session.file_job_id = None;
            session.committed.clear();
            session.segment.clear();
            session.activation_target = None;
            session.error = None;
            session.pending_fallback = None;
            true
        })
        .unwrap_or(false);
    if !committed {
        return Ok(());
    }
    play_cue_async(app.clone(), "end", &prefs);
    publish_state_with_text(
        &app,
        None,
        pending.text,
        None,
        should_show_final_text_in_indicator(mode),
    );
    Ok(())
}

async fn fail(app: AppHandle, epoch: u64, error: String) -> Result<(), String> {
    fail_internal(app, epoch, error, None, None, None).await
}

/// 智能处理没做成时交给用户的原文：和跳过智能处理一样补标点、再过本地规则；
/// 规则出错时退回只补了标点的文本，不能因此丢掉原文。
async fn smart_failure_fallback_text(
    state: &RuntimeState,
    prefs: &DictationPrefs,
    effective: &EffectivePostProcessing,
    text: String,
) -> String {
    let punctuated = punctuate_local_asr_text(state, prefs, text).await;
    apply_rules(&punctuated, prefs, effective.local_rules_enabled).unwrap_or(punctuated)
}

async fn fail_with_raw_fallback(
    app: AppHandle,
    epoch: u64,
    error: String,
    text: String,
    method: String,
    floating_kind: FloatingFallbackKind,
) -> Result<(), String> {
    let (activation_target, floating) = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .ok()
        .and_then(|session| {
            (session.epoch == epoch)
                .then_some((session.activation_target, session.trigger.is_floating_orb()))
        })
        .unwrap_or((None, false));
    // 已有识别原文时的恢复策略：智能处理失败优先把原文直接注入原输入框；
    // 注入不了（目标丢失/注入失败/交付环节本就失败过）再写剪贴板保底。
    // 用户至少要拿到原文，且知道是哪一步出的问题。
    let step = match floating_kind {
        FloatingFallbackKind::Processing => "智能处理",
        FloatingFallbackKind::Delivery => "注入",
    };
    let mut feedback: Option<(&'static str, String, u64)> = None;
    if !text.is_empty() {
        let mut injected = false;
        if matches!(floating_kind, FloatingFallbackKind::Processing) {
            if let Some(target) = activation_target {
                if crate::active_app_context::activate_target(target).is_ok() {
                    sleep(Duration::from_millis(120)).await;
                    injected = inject_text_inner(text.clone(), Some(method.clone()))
                        .await
                        .is_ok();
                }
            }
        }
        let clipboard_ok = !injected && write_clipboard_text_inner(text.clone()).await.is_ok();
        let (phase, message) = if injected {
            (
                "success",
                match crate::i18n::current() {
                    crate::i18n::Locale::En => format!("{step} failed; inserted raw text"),
                    crate::i18n::Locale::ZhHant => format!("{step}失敗，已輸入原文"),
                    crate::i18n::Locale::ZhHans => format!("{step}失败，已注入原文"),
                },
            )
        } else if clipboard_ok {
            (
                "fallback",
                match crate::i18n::current() {
                    crate::i18n::Locale::En => format!("{step} failed; raw text copied to clipboard"),
                    crate::i18n::Locale::ZhHant => format!("{step}失敗，原文已複製到剪貼簿"),
                    crate::i18n::Locale::ZhHans => format!("{step}失败，原文已复制到剪贴板"),
                },
            )
        } else {
            (
                "error",
                match crate::i18n::current() {
                    crate::i18n::Locale::En => format!("{step} failed; raw text saved in history"),
                    crate::i18n::Locale::ZhHant => format!("{step}失敗，原文已儲存在歷史紀錄"),
                    crate::i18n::Locale::ZhHans => format!("{step}失败，原文已保存在历史记录"),
                },
            )
        };
        feedback = Some((phase, message, 3500));
    }
    let (floating_feedback, notice_message) = if floating {
        (feedback, None)
    } else {
        (None, feedback)
    };
    fail_internal(
        app,
        epoch,
        error,
        Some(PendingFallback {
            text,
            method,
            activation_target,
        }),
        floating_feedback,
        notice_message.map(|(_, message, _)| message),
    )
    .await
}

async fn fail_internal(
    app: AppHandle,
    epoch: u64,
    error: String,
    pending_fallback: Option<PendingFallback>,
    floating_feedback: Option<(&'static str, String, u64)>,
    notice_message: Option<String>,
) -> Result<(), String> {
    let state = app.state::<RuntimeState>();
    let operation = state.dictation_runtime.operation.clone();
    let _guard = operation.lock().await;
    let (
        lease,
        mute_guard,
        mut temp_path,
        history_audio_wav,
        save_history_audio,
        asr,
        file_job,
        active_app_context,
        active_app_context_cancellation,
        history,
        history_id,
        duration_ms,
        floating,
    ) = {
        let mut s = state
            .dictation_runtime
            .session
            .lock()
            .map_err(|_| "听写状态锁失败")?;
        // 迟到的错误不得把已经正常结束的同 epoch 会话重新标成失败，
        // 也无需重复提交已经失败会话的 UI 与资源清理。
        if s.epoch != epoch || matches!(s.phase, DictationPhase::Idle | DictationPhase::Failed) {
            return Ok(());
        }
        crate::application::dev_trace::finish_failed(&error);
        let history = failed_history_entry(
            &s,
            history_provider_id(&state, &s.prefs.asr_model),
            &error,
            pending_fallback.as_ref(),
        );
        let floating = s.trigger.is_floating_orb();
        let save_history_audio = s.save_history_audio;
        s.save_history_audio = false;
        s.ime_bridge = None;
        s.mark_failed(
            error.clone(),
            if floating { None } else { pending_fallback },
        );
        (
            s.lease.take(),
            s.mute_guard.take(),
            s.temp_audio_path.take(),
            s.history_audio_wav.take(),
            save_history_audio,
            s.asr_session_id.take(),
            s.file_job_id.take(),
            s.active_app_context.take(),
            s.active_app_context_cancellation.take(),
            history,
            s.history_id.clone(),
            s.started_at
                .map(|time| time.elapsed().as_millis() as u64)
                .unwrap_or(0),
            floating,
        )
    };
    if let Some(cancellation) = active_app_context_cancellation {
        cancellation.cancel();
    }
    drop(active_app_context);
    if let Some(lease) = lease {
        let _ = release_backend_mic_inner(&state, &lease);
        let _ = state.audio_session.release(&lease);
    }
    drop(mute_guard);
    if let Some(id) = asr {
        let _ = stop_asr_stream_inner(&id, &state);
    }
    if let Some(id) = file_job {
        let _ = transcription_cancel_inner(&app, &state, &id);
    }
    let mut attached_history_id: Option<String> = None;
    if let Some(entry) = history {
        match crate::application::history::record_or_update(&app, history_id.as_deref(), entry) {
            Ok(id) => {
                attached_history_id = Some(id.clone());
                if let Ok(mut session) = state.dictation_runtime.session.lock() {
                    if session.is_current(epoch) {
                        session.history_id = Some(id);
                    }
                }
            }
            Err(error) => eprintln!("[history] 保存失败结果失败：{error}"),
        }
    } else if let Some(id) = history_id {
        attached_history_id = Some(id.clone());
        if let Err(error) = crate::application::history::update_result(
            &app,
            &id,
            None,
            "failed",
            Some(&error),
            duration_ms,
            None,
        ) {
            eprintln!("[history] 保存失败状态失败：{error}");
        }
    }
    if let Some(id) = attached_history_id.filter(|id| !id.is_empty() && save_history_audio) {
        let archived_temp = if history_audio_wav.is_none() {
            temp_path.take()
        } else {
            None
        };
        if history_audio_wav.is_some() || archived_temp.is_some() {
            let app_for_audio = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let source_wav = history_audio_wav
                    .as_ref()
                    .map(|wav| wav.path().to_path_buf())
                    .or_else(|| archived_temp.clone());
                if let Some(wav_path) = source_wav {
                    if let Err(error) =
                        crate::application::history::attach_audio(&app_for_audio, &id, &wav_path)
                    {
                        eprintln!("[history] 归档失败历史录音失败：{error}");
                    }
                }
                drop(history_audio_wav);
                remove_temp(archived_temp);
            });
        }
    } else {
        drop(history_audio_wav);
    }
    remove_temp(temp_path);
    hotkey::set_dictation_active(false);
    crate::desktop::native_candidate::end_voice_dictation_suppression(epoch);
    crate::desktop::native_answer::native_answer_hide_capsule_if_active();
    if floating {
        let (phase, message, delay) = floating_feedback.unwrap_or(("error", error.clone(), 3000));
        let message = floating_failure_details(phase, message, &error);
        crate::desktop::complete_floating_orb(app.clone(), phase, message, delay);
    } else if crate::desktop::native_dictation_indicator_enabled() {
        // Windows 原生模式：错误提示走原生通知面板（哪步失败 + 已如何兜底），
        // 自动消失，不再为可交互面板激活 WebView。
        let message = notice_message.unwrap_or_else(|| truncate_notice(&error));
        let _ = crate::desktop::show_dictation_indicator_notice(&app, message);
    } else {
        let can_use_raw_text = state
            .dictation_runtime
            .session
            .lock()
            .map(|session| session.pending_fallback.is_some())
            .unwrap_or(false);
        let _ =
            crate::desktop::show_dictation_indicator_error(&app, error.clone(), can_use_raw_text);
    }
    publish_state(&app, Some(error.clone()));
    Err(error)
}

fn failed_history_entry(
    session: &Session,
    provider_id: String,
    error: &str,
    pending_fallback: Option<&PendingFallback>,
) -> Option<crate::application::history::NewHistoryEntry> {
    if !session.history_allowed || (session.history_id.is_some() && pending_fallback.is_none()) {
        return None;
    }
    let identity = session.app_identity.clone().unwrap_or_default();
    // 尚未产出 final 的识别失败也要留痕；不要把错误提示伪装成识别文字。
    let text = pending_fallback
        .map(|pending| pending.text.clone())
        .unwrap_or_else(|| format!("{}{}", session.committed, session.segment));
    Some(crate::application::history::NewHistoryEntry {
        task_kind: session
            .assistant_request
            .as_ref()
            .map(|request| request.action.task_kind())
            .unwrap_or("dictation")
            .into(),
        source_text: text.clone(),
        output_text: text,
        smart_processing_applied: false,
        instruction: String::new(),
        app_name: identity.app_name,
        process_name: identity.process_name,
        provider_id,
        model_id: session.prefs.asr_model.clone(),
        status: "failed".into(),
        error: Some(error.into()),
        duration_ms: session
            .started_at
            .map(|started| started.elapsed().as_millis() as u64)
            .unwrap_or(0),
    })
}

/// 把可能很长的内部错误（如插件抛出的 JSON 串）收成通知面板能放下的短文案：
/// 取首行，最多 72 个字符。
fn truncate_notice(error: &str) -> String {
    let first_line = error.lines().next().unwrap_or("").trim();
    const MAX: usize = 72;
    if first_line.chars().count() > MAX {
        let mut s: String = first_line.chars().take(MAX).collect();
        s.push('…');
        s
    } else {
        first_line.to_string()
    }
}

fn floating_failure_details(phase: &str, message: String, error: &str) -> String {
    if phase == "error" && message != error && !error.is_empty() {
        format!("{message}\n\n{error}")
    } else {
        message
    }
}

fn remove_temp(path: Option<PathBuf>) {
    if let Some(path) = path {
        tauri::async_runtime::spawn(async move {
            let _ = tokio::fs::remove_file(path).await;
        });
    }
}

/// 「已复制到剪贴板」提示 3.2 秒后是否还该把指示窗收起来。
///
/// 指示窗是听写提示条与实时字幕条**共用**的同一个窗口。这次隐藏是延时执行的，
/// 期间用户完全可能开起实时字幕——只看听写会话状态就会把刚出现的字幕条一并关掉，
/// 而用户看不到任何原因。
fn clipboard_notice_should_hide(
    session_epoch: u64,
    expected_epoch: u64,
    dictation_phase: DictationPhase,
    subtitle_owns_indicator: bool,
) -> bool {
    session_epoch == expected_epoch
        && dictation_phase == DictationPhase::Idle
        && !subtitle_owns_indicator
}

fn schedule_clipboard_fallback_hide(app: AppHandle, epoch: u64) {
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_millis(CLIPBOARD_FALLBACK_NOTICE_MS)).await;
        let state = app.state::<RuntimeState>();
        let Ok(session) = state.dictation_runtime.session.lock() else {
            return;
        };
        let (session_epoch, phase) = (session.epoch, session.phase);
        drop(session);
        if clipboard_notice_should_hide(
            session_epoch,
            epoch,
            phase,
            crate::application::subtitles::owns_indicator(&state),
        ) {
            let _ = crate::desktop::set_indicator_state(app.clone(), "hidden".into());
        }
    });
}

fn schedule_release(app: AppHandle, epoch: u64, generation: u64, delay: u64) {
    tauri::async_runtime::spawn(async move {
        if delay > 0 {
            sleep(Duration::from_millis(delay)).await;
        }
        let state = app.state::<RuntimeState>();
        let should = state
            .dictation_runtime
            .session
            .lock()
            .map(|s| {
                s.epoch == epoch
                    && !matches!(
                        s.phase,
                        DictationPhase::Recording | DictationPhase::WaitingForVoice
                    )
            })
            .unwrap_or(false);
        if should {
            let _ = release_backend_mic_if_idle(&state, generation);
        }
    });
}

fn publish_state(app: &AppHandle, error: Option<String>) {
    let ((text, preview_from), show_in_indicator, error) = app
        .state::<RuntimeState>()
        .dictation_runtime
        .session
        .lock()
        .map(|s| {
            (
                (format!("{}{}", s.committed, s.segment), Some(s.committed.chars().count())),
                !s.trigger.is_floating_orb()
                    && !s.inline_demo
                    && should_show_final_text_in_indicator(s.mode),
                error.or_else(|| s.error.clone()),
            )
        })
        .unwrap_or_default();
    publish_state_with_text(app, error, text, preview_from, show_in_indicator);
}
/// `preview_from` 见 `desktop::show_indicator_text`；最终结果传 `None`。
fn publish_state_with_text(
    app: &AppHandle,
    error: Option<String>,
    text: String,
    preview_from: Option<usize>,
    show_in_indicator: bool,
) {
    let state = app.state::<RuntimeState>();
    let Ok(s) = state.dictation_runtime.session.lock() else {
        return;
    };
    let revision = next_revision(&state.snapshot_revision);
    let event = DomainEventEnvelope {
        revision,
        domain: "dictation".into(),
        event_type: "stateChanged".into(),
        session_id: s.public_id.clone(),
        payload: json!({"phase": s.phase, "recording": matches!(s.phase, DictationPhase::Recording | DictationPhase::WaitingForVoice), "text": text, "error": error, "activeAppContext": state.active_app_context.latest_summary()}),
    };
    hotkey::set_dictation_active(!matches!(
        s.phase,
        DictationPhase::Idle | DictationPhase::Failed
    ));
    let _ = app.emit(DOMAIN_EVENT, event);
    if show_in_indicator && !text.is_empty() {
        let _ = crate::desktop::show_indicator_text(app, text, false, preview_from);
    }
    if matches!(s.phase, DictationPhase::Idle | DictationPhase::Failed) {
        super::idle_reclaim::request(app);
    }
}

fn emit_main_waveform(app: &AppHandle, level: f32, peaks: Vec<f32>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit(
            "dictation-indicator-waveform",
            json!({"active": true, "level": level, "peaks": peaks}),
        );
    }
}

fn emit_waveform(app: &AppHandle, level: f32, peaks: Vec<f32>) {
    if crate::desktop::native_dictation_indicator_enabled() {
        crate::desktop::native_indicator_set_waveform(level, peaks.clone());
    }
    if let Some(w) = app.get_webview_window("dictation-indicator") {
        let _ = w.emit(
            "dictation-indicator-waveform",
            json!({"active": true, "level": level, "peaks": peaks}),
        );
    }
}

fn should_show_waveform(
    mode: Option<DictationMode>,
    assistant_follow_up: bool,
    floating_orb: bool,
) -> bool {
    // 胶囊录音态已常驻波形（方案二定稿），所有模式都发波形数据；
    // 曾经的"仅文件听写显示波形"会让实时模型下胶囊波形永远静止。
    let _ = (mode, assistant_follow_up, floating_orb);
    true
}

fn should_show_final_text_in_indicator(mode: Option<DictationMode>) -> bool {
    mode != Some(DictationMode::File)
}

fn pcm16le_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0)
        .collect()
}
fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        0.0
    } else {
        (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt()
    }
}
fn summarize_rms(samples: &[f32], n: usize) -> Vec<f32> {
    let size = (samples.len() / n.max(1)).max(1);
    (0..n)
        .map(|i| {
            rms(samples
                .get(i * size..((i + 1) * size).min(samples.len()))
                .unwrap_or(&[]))
        })
        .collect()
}

/// 应用规则里显式开启该项的启用规则；用于判断某项配置是否需要校验。
fn validate_rules(prefs: &DictationPrefs) -> Result<(), String> {
    if !prefs.local_rules_enabled {
        return Ok(());
    }
    for rule in prefs.local_rules.iter().filter(|r| r.enabled) {
        validate_local_rule(rule)?;
    }
    Ok(())
}

fn validate_effective_post_processing(
    prefs: &DictationPrefs,
    effective: &EffectivePostProcessing,
) -> Result<(), String> {
    if effective.local_rules_enabled {
        for rule in prefs.local_rules.iter().filter(|rule| rule.enabled) {
            validate_local_rule(rule)?;
        }
    }
    if effective.smart_processing_enabled {
        let scope = effective
            .matched_profile
            .as_deref()
            .map(|name| format!("听写方案「{name}」"))
            .unwrap_or_else(|| "本次听写".to_string());
        validate_template(prefs, &effective.smart_template_id, &scope)?;
    }
    Ok(())
}

fn validate_template(prefs: &DictationPrefs, template_id: &str, scope: &str) -> Result<(), String> {
    let template = prefs
        .smart_templates
        .iter()
        .find(|template| template.id == template_id)
        .ok_or_else(|| format!("{scope}引用的智能处理模板不存在"))?;
    if template.name.trim().is_empty() {
        return Err("智能处理模板名称不能为空".to_string());
    }
    crate::application::smart_text::render_prompt(&template.prompt, "验证文本", "", "", "", "")?;
    Ok(())
}

fn validate_smart_processing(prefs: &DictationPrefs) -> Result<(), String> {
    if prefs.smart_templates.len() > MAX_SMART_TEMPLATES {
        return Err(format!("智能处理模板不能超过 {MAX_SMART_TEMPLATES} 个"));
    }
    if prefs.smart_processing_min_chars > MAX_SMART_PROCESSING_MIN_CHARS {
        return Err(format!(
            "智能处理最少字符数不能超过 {MAX_SMART_PROCESSING_MIN_CHARS}"
        ));
    }
    if prefs.smart_processing_enabled {
        prefs
            .smart_templates
            .iter()
            .find(|template| template.id == prefs.smart_template_id)
            .ok_or_else(|| "请选择有效的智能处理模板".to_string())?;
        validate_template(prefs, &prefs.smart_template_id, "全局配置")?;
    }
    Ok(())
}
fn validate_ocr_preferences(prefs: &DictationPrefs) -> Result<(), String> {
    if prefs.active_app_context_ocr_model.len() > 128 {
        return Err("场景感知 OCR 模型 ID 过长".into());
    }
    if prefs.active_app_context_ocr_approved_providers.len() > 128 {
        return Err("场景感知 OCR 隐私授权记录过多".into());
    }
    let mut seen = std::collections::HashSet::new();
    for provider_id in &prefs.active_app_context_ocr_approved_providers {
        let valid = !provider_id.is_empty()
            && provider_id.len() <= 64
            && provider_id.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
            });
        if !valid || !seen.insert(provider_id) {
            return Err(format!(
                "场景感知 OCR 隐私授权供应商 ID 非法或重复：{provider_id}"
            ));
        }
    }
    Ok(())
}
pub(crate) fn validate_dictation_settings_value(value: &Value) -> Result<(), String> {
    let prefs: DictationPrefs =
        serde_json::from_value(value.clone()).map_err(|e| format!("语音输入配置无效：{e}"))?;
    if prefs.asr_model.trim().is_empty() {
        return Err("语音输入模型不能为空".into());
    }
    if !matches!(prefs.indicator_position.as_str(), "bottom" | "cursor") {
        return Err(format!("无效的听写预览位置：{}", prefs.indicator_position));
    }
    validate_rules(&prefs)?;
    crate::application::snippets::validate_snippets(&prefs.snippets)?;
    validate_smart_processing(&prefs)?;
    validate_ocr_preferences(&prefs)
}

/// 修复已经落盘的空模型值。只处理显式存在的字段，不能把旧版空对象变成“已配置”，
/// 否则会阻断前端 localStorage 的一次性迁移。
pub(crate) fn repair_empty_asr_model(value: &mut Value) -> bool {
    let Some(model) = value.get_mut("asrModel") else {
        return false;
    };
    if model.as_str().is_some_and(|value| !value.trim().is_empty()) {
        return false;
    }
    *model = Value::String(crate::providers::registry::default_realtime_model().into());
    true
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn active_app_context_ocr_model_from_value(value: &Value) -> String {
    serde_json::from_value::<DictationPrefs>(value.clone())
        .map(|prefs| prefs.active_app_context_ocr_model)
        .unwrap_or_default()
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn active_app_context_ocr_approved_providers_from_value(value: &Value) -> Vec<String> {
    serde_json::from_value::<DictationPrefs>(value.clone())
        .map(|prefs| prefs.active_app_context_ocr_approved_providers)
        .unwrap_or_default()
}

pub(crate) fn resolve_active_app_context_ocr_provider(
    state: &RuntimeState,
    selected_model: &str,
    approved_providers: &[String],
) -> crate::providers::capabilities::OcrProvider {
    use crate::providers::capabilities::OcrProvider;

    let selected = selected_model.trim();
    if selected.is_empty() {
        return OcrProvider::default_local();
    }
    if matches!(selected, "system-ocr" | "system" | "builtin-windows-ocr") {
        return OcrProvider::system();
    }
    if selected == crate::providers::PPOCR_MODEL_ID
        || selected == crate::providers::PPOCR_PROVIDER_ID
        || selected == "ppocr"
    {
        return OcrProvider::PpOcr;
    }

    let settings = match crate::commands::common::read_provider_settings(state) {
        Ok(settings) => settings,
        Err(error) => {
            return OcrProvider::Unavailable {
                selection: selected.into(),
                reason: error,
            }
        }
    };
    let registry = match state.plugin_registry.lock() {
        Ok(registry) => registry,
        Err(_) => {
            return OcrProvider::Unavailable {
                selection: selected.into(),
                reason: "插件注册表锁失败".into(),
            }
        }
    };
    let provider_id = registry.provider_id_for_model(selected).or_else(|| {
        settings
            .profiles
            .iter()
            .find(|profile| profile.id == selected)
            .map(|profile| profile.id.clone())
    });
    let Some(provider_id) = provider_id else {
        return OcrProvider::Unavailable {
            selection: selected.into(),
            reason: format!("OCR 模型 {selected} 不可用；请安装对应模型包或重新选择。"),
        };
    };
    let Some(profile) = settings.profiles.iter().find(|profile| {
        profile.id == provider_id
            && profile.enabled
            && profile
                .capabilities
                .iter()
                .any(|capability| capability == "ocr")
    }) else {
        return OcrProvider::Unavailable {
            selection: selected.into(),
            reason: format!("OCR 模型 {selected} 的供应商未启用或已卸载。"),
        };
    };
    let runtime = match registry.runtime_for_provider(&provider_id) {
        Ok(Some(runtime)) => runtime.bind_credentials(state.credentials.clone()),
        Ok(None) => {
            return OcrProvider::Unavailable {
                selection: selected.into(),
                reason: format!("OCR 供应商 {provider_id} 没有可调用的识别运行时。"),
            }
        }
        Err(error) => {
            return OcrProvider::Unavailable {
                selection: selected.into(),
                reason: error,
            }
        }
    };
    if crate::application::execution_mode::is_local_only(state) {
        return OcrProvider::PpOcr;
    }
    if !approved_providers.iter().any(|id| id == &provider_id) {
        return OcrProvider::Unavailable {
            selection: selected.into(),
            reason: format!("尚未确认向第三方 OCR 供应商 {provider_id} 发送场景感知截图。"),
        };
    }
    OcrProvider::Plugin {
        spec: runtime,
        profile: profile.clone(),
    }
}
fn apply_rules(text: &str, prefs: &DictationPrefs, enabled: bool) -> Result<String, String> {
    if !enabled {
        return Ok(text.into());
    }
    apply_local_rules(text, &prefs.local_rules, &ApplyOptions::dictation())
}

/// 按提示音设置打开或关闭原生输出流：应用启动时、每次保存听写设置后调用。
pub(crate) fn apply_cue_output(app: &AppHandle) {
    let prefs = app
        .state::<RuntimeState>()
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| serde_json::from_value::<DictationPrefs>(settings.dictation_prefs.clone()).ok());
    let Some(prefs) = prefs else { return };
    let hold = match (prefs.cue_hold_enabled, prefs.cue_hold_minutes) {
        (false, _) => crate::desktop::CueHold::Off,
        (true, 0) => crate::desktop::CueHold::Forever,
        (true, minutes) => crate::desktop::CueHold::For(Duration::from_secs(minutes * 60)),
    };
    crate::desktop::configure_cue_output(prefs.cue_enabled, hold);
}

/// 将已保存的听写预览位置与波形胶囊开关同步到原生听写指示器。
pub(crate) fn apply_indicator_style(app: &AppHandle) {
    let prefs = app
        .state::<RuntimeState>()
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| {
            serde_json::from_value::<DictationPrefs>(settings.dictation_prefs.clone()).ok()
        });
    let Some(prefs) = prefs else { return };
    crate::desktop::native_indicator_set_style(
        &prefs.indicator_position,
        prefs.indicator_show_waveform,
    );
}

/// 按麦克风保活设置同步空闲采集流：
/// - 同步全局 `mic_always_on` 标记，使所有共享释放路径统一遵守常开策略；
/// - 常开时仅在完全空闲时无侵入预热（不顶掉正在运行的电平预览）；
/// - 从常开切回「用完即关」或限时保活时，空闲流按新策略立即释放或按新时长调度释放。
pub(crate) fn apply_mic_keep_alive(app: &AppHandle) {
    let prefs = app
        .state::<RuntimeState>()
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| serde_json::from_value::<DictationPrefs>(settings.dictation_prefs.clone()).ok());
    let Some(prefs) = prefs else { return };
    app.state::<RuntimeState>()
        .mic_always_on
        .store(prefs.mic_always_on, Ordering::Release);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<RuntimeState>();
        if prefs.mic_always_on {
            let Ok(Some(lease)) = state.audio_session.try_acquire_if_idle(AudioOwner::Legacy) else {
                return;
            };
            if let Err(error) = start_backend_mic_inner(prefs.mic_device(), &state, &lease) {
                dlog!("[backend-mic] 常开预热失败：{error}");
            }
            let _ = state.audio_session.release(&lease);
        } else if let Some(generation) = state.audio_session.idle_generation() {
            let has_worker = state
                .backend_mic
                .lock()
                .ok()
                .is_some_and(|guard| guard.worker.is_some());
            if !has_worker {
                return;
            }
            if prefs.keep_alive_ms == 0 {
                let _ = release_backend_mic_if_idle(&state, generation);
            } else {
                let epoch = state.dictation_runtime.epochs.load(Ordering::Acquire);
                schedule_release(app.clone(), epoch, generation, prefs.keep_alive_ms);
            }
        }
    });
}

/// 延迟静音等待提示音播完的音频时长上限，避免超长自定义提示音让背景音长时间串入麦克风。
const DEFER_MUTE_CUE_CAP: Duration = Duration::from_millis(450);
/// 提示音样本写入输出流后额外等待的缓冲排空余量：
/// Windows WASAPI 共享模式混音与驱动输出管线延迟略高，留 70ms 避免截断短音色尾音；
/// macOS CoreAudio 输出延迟较低，30ms 即可完整放出。
#[cfg(windows)]
const DEFER_MUTE_DRAIN_MARGIN: Duration = Duration::from_millis(70);
#[cfg(not(windows))]
const DEFER_MUTE_DRAIN_MARGIN: Duration = Duration::from_millis(30);
/// 等待原生音频线程完成冷开并开始播放的超时上限。
const DEFER_MUTE_START_TIMEOUT: Duration = Duration::from_millis(250);
/// 走 WebView 回退播放（如非 PCM16 自定义音色）时的默认估计时长。
const DEFER_MUTE_FALLBACK_CUE: Duration = Duration::from_millis(280);

async fn resolve_deferred_mute_delay(
    started: Option<tokio::sync::oneshot::Receiver<Duration>>,
) -> Duration {
    match started {
        Some(rx) => match tokio::time::timeout(DEFER_MUTE_START_TIMEOUT, rx).await {
            Ok(Ok(duration)) => duration.min(DEFER_MUTE_CUE_CAP) + DEFER_MUTE_DRAIN_MARGIN,
            // 原生设备打开失败（未发出声音）或等待超时：立即静音，不再白白放行背景音。
            Ok(Err(_)) | Err(_) => Duration::ZERO,
        },
        None => DEFER_MUTE_FALLBACK_CUE + DEFER_MUTE_DRAIN_MARGIN,
    }
}

/// 听写开始/结束提示音：能原生播放就立即播放，与指示器同时出现；
/// 否则交给指示器 WebView（不存在时交给主窗口）播放。
fn play_cue_async(app: AppHandle, which: &'static str, prefs: &DictationPrefs) {
    let _ = play_cue_async_inner(app, which, prefs, false);
}

fn play_cue_async_inner(
    app: AppHandle,
    which: &'static str,
    prefs: &DictationPrefs,
    notify_started: bool,
) -> Option<tokio::sync::oneshot::Receiver<Duration>> {
    if !prefs.cue_enabled {
        return None;
    }
    let kind = if which == "start" {
        prefs.cue_start.clone()
    } else {
        prefs.cue_end.clone()
    };
    if kind == "none" {
        return None;
    }
    if notify_started {
        if let Some(rx) = crate::desktop::play_native_cue_notifying(&app, &kind, which) {
            return Some(rx);
        }
    } else if crate::desktop::play_native_cue(&app, &kind, which) {
        return None;
    }
    tauri::async_runtime::spawn(async move {
        if app.get_webview_window("dictation-indicator").is_some() {
            // 只有刚建好的 WebView 才需要等它注册监听器。
            let wait = crate::desktop::indicator_listener_wait();
            if !wait.is_zero() {
                sleep(wait).await;
            }
            let _ = app.emit_to(
                "dictation-indicator",
                "dictation-indicator-play-cue",
                json!({ "which": which, "kind": kind }),
            );
            return;
        }
        let _ = app.emit_to(
            "main",
            "dictation-play-cue",
            json!({ "which": which, "kind": kind }),
        );
    });
    None
}

fn play_floating_orb_cue(app: &AppHandle, which: &'static str, prefs: &DictationPrefs) {
    let _ = play_floating_orb_cue_inner(app, which, prefs, false);
}

fn play_floating_orb_cue_inner(
    app: &AppHandle,
    which: &'static str,
    prefs: &DictationPrefs,
    notify_started: bool,
) -> Option<tokio::sync::oneshot::Receiver<Duration>> {
    if !prefs.cue_enabled {
        return None;
    }
    let kind = if which == "start" {
        prefs.cue_start.as_str()
    } else {
        prefs.cue_end.as_str()
    };
    if kind == "none" {
        return None;
    }
    if notify_started {
        if let Some(rx) = crate::desktop::play_native_cue_notifying(app, kind, which) {
            return Some(rx);
        }
    } else if crate::desktop::play_native_cue(app, kind, which) {
        return None;
    }
    crate::desktop::emit_floating_orb_cue(app, which, kind);
    None
}

#[cfg(test)]
mod tests {
    use crate::application::local_rules_engine::{
        is_builtin_punctuation_merge_rule, BUILTIN_PUNCTUATION_RULE,
    };

    #[test]
    fn failure_before_transcript_is_recorded_and_existing_history_is_updated() {
        let mut session = super::Session {
            history_allowed: true,
            ..Default::default()
        };
        let entry =
            super::failed_history_entry(&session, "bailian".into(), "完整识别错误", None).unwrap();
        assert!(entry.source_text.is_empty());
        assert!(entry.output_text.is_empty());
        assert_eq!(entry.error.as_deref(), Some("完整识别错误"));
        assert_eq!(entry.status, "failed");
        session.committed = "已识别".into();
        session.segment = "部分文字".into();
        let partial =
            super::failed_history_entry(&session, "bailian".into(), "识别中断", None).unwrap();
        assert_eq!(partial.source_text, "已识别部分文字");
        session.history_allowed = false;
        assert!(super::failed_history_entry(&session, "bailian".into(), "错误", None).is_none());
        session.history_allowed = true;
        session.history_id = Some("existing".into());
        assert!(super::failed_history_entry(&session, "bailian".into(), "错误", None).is_none());
    }

    use super::*;

    #[test]
    fn start_cancellation_only_claims_a_session_that_actually_started() {
        let cancelled_before_start = StartCancellation::new(false);
        assert_eq!(cancelled_before_start.started_epoch(), None);
        assert!(!cancelled_before_start.cancel());
        assert!(!cancelled_before_start.try_start());
        assert!(!cancelled_before_start.has_started());
        cancelled_before_start.attach_epoch(9);
        assert_eq!(cancelled_before_start.started_epoch(), Some(9));

        let started_before_cancel = StartCancellation::new(false);
        assert!(started_before_cancel.try_start());
        assert!(started_before_cancel.has_started());
        assert!(started_before_cancel.cancel());
        assert!(started_before_cancel.has_started());
        assert!(!started_before_cancel.try_start());
        started_before_cancel.attach_epoch(7);
        assert_eq!(started_before_cancel.started_epoch(), Some(7));
    }

    #[test]
    fn floating_error_details_preserve_the_reason_alongside_recovery_hints() {
        assert_eq!(
            floating_failure_details(
                "error",
                "复制失败，请在历史记录中查看".into(),
                "剪贴板被占用"
            ),
            "复制失败，请在历史记录中查看\n\n剪贴板被占用"
        );
        assert_eq!(
            floating_failure_details("error", "识别失败".into(), "识别失败"),
            "识别失败"
        );
        assert_eq!(
            floating_failure_details("error", "未识别到内容".into(), ""),
            "未识别到内容"
        );
        assert_eq!(
            floating_failure_details("fallback", "已复制，请粘贴".into(), "注入失败"),
            "已复制，请粘贴"
        );
    }

    fn activation_target(process_id: u32) -> crate::active_app_context::ActivationTarget {
        crate::active_app_context::ActivationTarget {
            window_handle: process_id as isize,
            process_id,
            cursor_position: None,
        }
    }

    #[test]
    fn floating_orb_never_falls_back_to_an_unrelated_current_target() {
        let current = activation_target(7);
        assert!(select_activation_target(
            DictationTrigger::FloatingOrb {
                target_confirmed: false,
            },
            None,
            Some(current),
        )
        .is_none());
        assert!(select_activation_target(
            DictationTrigger::MouseGesture {
                target_confirmed: false,
            },
            None,
            Some(current),
        )
        .is_none());
        assert_eq!(
            select_activation_target(DictationTrigger::Standard, None, Some(current))
                .map(|target| target.process_id),
            Some(7)
        );
    }

    #[test]
    fn enabled_floating_orb_owns_shortcut_start_but_not_active_session_stop() {
        assert!(should_route_shortcut_to_floating_orb(
            DictationPhase::Idle,
            true
        ));
        assert!(should_route_shortcut_to_floating_orb(
            DictationPhase::Failed,
            true
        ));
        assert!(!should_route_shortcut_to_floating_orb(
            DictationPhase::Recording,
            true
        ));
        assert!(!should_route_shortcut_to_floating_orb(
            DictationPhase::Idle,
            false
        ));
    }

    #[test]
    fn explicit_empty_asr_model_is_repaired_without_changing_legacy_empty_object() {
        let mut broken = json!({ "asrModel": "  " });
        assert!(repair_empty_asr_model(&mut broken));
        assert_eq!(
            broken["asrModel"],
            crate::providers::registry::default_realtime_model()
        );

        let mut legacy = json!({});
        assert!(!repair_empty_asr_model(&mut legacy));
        assert_eq!(legacy, json!({}));
    }

    #[test]
    fn only_plugin_ocr_is_deferred_and_only_for_an_enabled_positive_minimum() {
        let prefs = DictationPrefs {
            smart_processing_enabled: true,
            smart_processing_min_chars: 20,
            ..Default::default()
        };
        let effective = prefs.resolve_effective(None);
        assert_eq!(
            should_defer_active_app_context_ocr(&effective, true),
            cfg!(any(windows, target_os = "macos"))
        );
        // 本地 OCR 按下时就识别。
        assert!(!should_defer_active_app_context_ocr(&effective, false));

        let mut immediate = effective.clone();
        immediate.smart_processing_min_chars = 0;
        assert!(!should_defer_active_app_context_ocr(&immediate, true));
    }

    #[test]
    fn epoch_and_single_injection_are_explicit() {
        let runtime = DictationRuntime::default();
        assert_eq!(runtime.epochs.fetch_add(1, Ordering::AcqRel) + 1, 1);
        let mut s = runtime.session.lock().unwrap();
        s.epoch = 1;
        assert!(s.claim_injection(1));
        assert!(!s.claim_injection(1));
    }

    #[test]
    fn failed_session_can_begin_raw_fallback_once() {
        let mut session = Session::default();
        session.mark_failed(
            "智能处理失败".into(),
            Some(PendingFallback {
                text: "未处理原文".into(),
                method: "paste".into(),
                activation_target: None,
            }),
        );

        let pending = session.begin_pending_fallback().unwrap();
        assert_eq!(pending.text, "未处理原文");
        assert_eq!(pending.method, "paste");
        assert_eq!(session.phase, DictationPhase::Injecting);
        assert!(session.error.is_none());
        assert!(session.begin_pending_fallback().is_err());
    }

    #[test]
    fn failed_session_without_raw_text_cannot_begin_fallback() {
        let mut session = Session::default();
        session.mark_failed("实时识别连接失败".into(), None);

        assert!(session.begin_pending_fallback().is_err());
        assert_eq!(session.phase, DictationPhase::Failed);
        assert_eq!(session.error.as_deref(), Some("实时识别连接失败"));
    }

    #[test]
    fn completed_text_uses_clipboard_as_a_successful_delivery_fallback() {
        assert_eq!(
            clipboard_delivery_outcome("目标窗口已关闭".into(), Ok(())),
            DeliveryOutcome::ClipboardFallback {
                delivery_error: "目标窗口已关闭".into()
            }
        );
        assert_eq!(
            clipboard_delivery_outcome("目标窗口已关闭".into(), Err("剪贴板被占用".into())),
            DeliveryOutcome::Failed("目标窗口已关闭；写入剪贴板也失败：剪贴板被占用".into())
        );
    }

    #[test]
    fn validate_injection_target_rejects_sensitive_and_confirmed_non_editable_only() {
        use crate::active_app_context::TargetInjectionCheck;

        assert!(validate_injection_target(TargetInjectionCheck {
            is_sensitive: true,
            editable: Some(true),
        })
        .is_err());
        assert!(validate_injection_target(TargetInjectionCheck {
            is_sensitive: false,
            editable: Some(false),
        })
        .is_err());
        assert!(validate_injection_target(TargetInjectionCheck {
            is_sensitive: false,
            editable: Some(true),
        })
        .is_ok());
        assert!(validate_injection_target(TargetInjectionCheck {
            is_sensitive: false,
            editable: None,
        })
        .is_ok());
    }

    #[test]
    fn rules_support_backrefs_and_lookaround() {
        let p = DictationPrefs {
            local_rules_enabled: true,
            local_rules: vec![LocalRule {
                id: "a".into(),
                enabled: true,
                mode: "".into(),
                find: "".into(),
                pattern: "(?<=中)([A-Z])\\1".into(),
                flags: "g".into(),
                replacement: "$1".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(apply_rules("中AA", &p, true).unwrap(), "中A");
    }

    #[test]
    fn find_rules_support_aliases_blacklist_and_thousands_of_entries_fast() {
        let mut rules: Vec<LocalRule> = (0..2_000)
            .map(|i| LocalRule {
                id: format!("hot-{i}"),
                enabled: true,
                mode: "find".into(),
                find: format!("测试热词{i}"),
                aliases: vec![format!("term_{i}")],
                blacklist: Vec::new(),
                flags: "gi".into(),
                replacement: format!("替换词{i}"),
                ..Default::default()
            })
            .collect();
        rules.push(LocalRule {
            id: "claude".into(),
            enabled: true,
            mode: "find".into(),
            find: "克劳德".into(),
            aliases: vec!["cloud".into()],
            blacklist: vec!["weather".into(), "天气".into()],
            flags: "gi".into(),
            replacement: "Claude".into(),
            ..Default::default()
        });
        let prefs = DictationPrefs {
            local_rules_enabled: true,
            local_rules: rules,
            ..Default::default()
        };
        assert!(validate_rules(&prefs).is_ok());
        assert_eq!(
            apply_rules("今天用克劳德和cloud写代码，命中term_1999", &prefs, true).unwrap(),
            "今天用Claude和Claude写代码，命中替换词1999"
        );
        // 黑名单词 weather 或 天气 出现时，不替换 cloud / 克劳德
        assert_eq!(
            apply_rules("check the weather cloud today", &prefs, true).unwrap(),
            "check the weather cloud today"
        );
        assert_eq!(
            apply_rules("今天天气不错，cloud很低", &prefs, true).unwrap(),
            "今天天气不错，cloud很低"
        );
        // 英文单词边界保护：unweathered 不触发 weather 黑名单
        assert_eq!(
            apply_rules("unweathered cloud code", &prefs, true).unwrap(),
            "unweathered Claude code"
        );
        // 重复执行 2,000 词条批处理走缓存，单次应在数毫秒内完成
        let start = Instant::now();
        for _ in 0..50 {
            let _ = apply_rules("今天用克劳德写代码测试热词123", &prefs, true).unwrap();
        }
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "2000 条热词后处理耗时过长：{:?}",
            start.elapsed()
        );
    }

    fn punct_rule(pattern: &str, replacement: &str) -> DictationPrefs {
        DictationPrefs {
            local_rules_enabled: true,
            local_rules: vec![LocalRule {
                id: "dedupe-punct".into(),
                enabled: true,
                mode: "regex".into(),
                find: String::new(),
                pattern: pattern.into(),
                flags: "g".into(),
                replacement: replacement.into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// 内置标点规则是可以被用户编辑的；改完它就是一条普通替换规则。
    ///
    /// Rust 此前只比 `id == "dedupe-punct"`，于是不论用户把 pattern / replacement 改成
    /// 什么，真实听写都仍走内置的标点归一化；而前端试运行按整体快照判定，用的是用户
    /// 自己的替换结果。两边给出不同答案，用户的改动等于永久无效且毫无提示。
    #[test]
    fn edited_builtin_punctuation_rule_uses_the_user_replacement() {
        let untouched = punct_rule(&BUILTIN_PUNCTUATION_RULE.patterns[1], "$1");
        assert!(is_builtin_punctuation_merge_rule(&untouched.local_rules[0]));
        // 未改动：走内置归一化，「，。」合并成「。」而不是保留第一个「，」。
        assert_eq!(apply_rules("你好，。世界", &untouched, true).unwrap(), "你好。世界");

        let edited = punct_rule(&BUILTIN_PUNCTUATION_RULE.patterns[1], "");
        assert!(!is_builtin_punctuation_merge_rule(&edited.local_rules[0]));
        // 用户把替换改成「删除」，就必须真的删掉。
        assert_eq!(apply_rules("你好，。世界", &edited, true).unwrap(), "你好世界");

        let repatterned = punct_rule("，+", "、");
        assert!(!is_builtin_punctuation_merge_rule(&repatterned.local_rules[0]));
        assert_eq!(apply_rules("你好，，世界", &repatterned, true).unwrap(), "你好、世界");
    }

    /// 删掉语气词后留下的「。，」要合并成句号，不能把句子边界降成逗号。
    #[test]
    fn builtin_punctuation_merge_keeps_the_strongest_mark() {
        let rule = punct_rule(&BUILTIN_PUNCTUATION_RULE.patterns[1], "$1");
        assert_eq!(apply_rules("还不错。，其实", &rule, true).unwrap(), "还不错。其实");
        assert_eq!(apply_rules("真的吗？。好", &rule, true).unwrap(), "真的吗？好");
    }

    /// 旧版内置 pattern 也必须被认成内置，否则老用户升级后行为会突变。
    #[test]
    fn legacy_builtin_punctuation_pattern_is_still_recognized() {
        let legacy = punct_rule(&BUILTIN_PUNCTUATION_RULE.patterns[0], "$1");
        assert!(is_builtin_punctuation_merge_rule(&legacy.local_rules[0]));
    }

    /// 判定依据是两端共用的那份 JSON，改一边就会在这里暴露。
    #[test]
    fn builtin_punctuation_definition_matches_the_frontend_engine() {
        let engine = include_str!("../../../ui/src/features/dictation/localRulesEngine.ts");
        assert!(
            engine.contains("builtin-punctuation-rule.json"),
            "前端必须消费 shared/builtin-punctuation-rule.json，而不是另写一份常量"
        );
        assert_eq!(BUILTIN_PUNCTUATION_RULE.id, "dedupe-punct");
        assert_eq!(BUILTIN_PUNCTUATION_RULE.flags, "g");
        assert_eq!(BUILTIN_PUNCTUATION_RULE.replacement, "$1");
        assert_eq!(BUILTIN_PUNCTUATION_RULE.patterns.len(), 2);
    }

    /// 停止并冻结计数后，finalize 必须仍然拿得到真实说话时长。
    ///
    /// 四个 finalize 入口全在 stop() 之后，原来那段「按采样数算时长」的代码因此
    /// 从未执行过，一律回落到 started_at.elapsed()：file 模式把上传与转写的耗时
    /// 也算成说话时长，history::output_metrics 的「节省时间」长期 saturate 成 0。
    #[test]
    fn file_recording_waits_for_tail_and_propagates_worker_failure() {
        tauri::async_runtime::block_on(async {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let worker = tauri::async_runtime::spawn_blocking(move || {
                let mut recording = crate::audio_wav::WavRecording::new(16_000, crate::audio_wav::Quantization::Round).unwrap();
                recording.append(&vec![0.1; 4096]).unwrap();
                recording.append(&[0.2; 17]).unwrap();
                let _ = tx.send(Ok(Some(recording.finish().unwrap())));
            });
            let recording = drain_file_recording(Some(rx)).await.unwrap();
            assert_eq!(recording.samples, 4113);
            worker.await.unwrap();
            let (tx, rx) = tokio::sync::oneshot::channel();
            tx.send(Err("disk full".into())).ok().unwrap();
            assert_eq!(drain_file_recording(Some(rx)).await.err().unwrap(), "disk full");
            let (tx, rx) = tokio::sync::oneshot::channel();
            drop(tx);
            assert!(drain_file_recording(Some(rx)).await.is_err());
            assert!(drain_file_recording(None).await.is_err());
        });
    }

    #[test]
    fn recorded_duration_survives_the_recording_handoff() {
        let mut session = Session {
            sample_rate: 16_000,
            recorded_samples: 32_000,
            ..Session::default()
        };

        freeze_recorded_duration(&mut session);

        assert_eq!(session.recorded_samples, 0, "冻结后清空计数，避免重复计算");
        assert_eq!(
            session.recorded_ms,
            Some(2_000),
            "32000 帧 / 16kHz = 2 秒，必须在停止时记下"
        );
    }

    #[test]
    fn recorded_duration_stays_unset_without_usable_samples() {
        let mut empty = Session {
            sample_rate: 16_000,
            ..Session::default()
        };
        freeze_recorded_duration(&mut empty);
        assert_eq!(empty.recorded_ms, None, "没有采样时应回落到时钟时长");

        let mut unknown_rate = Session {
            sample_rate: 0,
            recorded_samples: 1_000,
            ..Session::default()
        };
        freeze_recorded_duration(&mut unknown_rate);
        assert_eq!(unknown_rate.recorded_ms, None, "采样率未知时不能瞎算");
    }

    /// finalize 必须读冻结后的时长，不能读已清空的采样计数。
    #[test]
    fn finalize_reads_the_recorded_duration_not_the_drained_samples() {
        let source = include_str!("dictation.rs").replace("\r\n", "\n");
        let production = &source[..source.find("#[cfg(test)]").expect("应当存在测试模块")];
        let start = production
            .find("async fn finalize(")
            .expect("finalize 必须仍然存在");
        let body = &production[start..];
        let body = &body[..body.find("\n}\n").expect("函数体未闭合")];

        assert!(
            body.contains("recorded_ms"),
            "finalize 必须用 stop() 记下的说话时长"
        );
        assert!(
            !body.contains("recorded_samples"),
            "finalize 不能用停止后已清空的计数计算时长"
        );
    }

    /// 「已复制到剪贴板」提示的延时隐藏必须让开实时字幕。
    ///
    /// 指示窗是听写提示条与字幕条共用的同一个窗口，而这次隐藏是 3.2 秒之后才执行的。
    /// 只看听写会话状态的话，用户在这期间开起实时字幕就会被这条延时任务一把关掉，
    /// 而且看不到任何原因。
    #[test]
    fn file_mode_recording_stops_at_the_hard_limit() {
        // 存储方式改变后仍保持原有 30 分钟自动收尾行为。
        let rate = 48_000u32;
        let limit = FILE_MODE_MAX_RECORDING.as_secs() as usize * rate as usize;
        assert!(!file_mode_recording_is_full(limit - 1, rate));
        assert!(file_mode_recording_is_full(limit, rate));
        // 16kHz 设备的上限按同一个时长换算，而不是同一个采样数。
        assert!(!file_mode_recording_is_full(limit, 192_000));
        // 采样率未知时不误判为已满。
        assert!(!file_mode_recording_is_full(usize::MAX, 0));
    }

    #[test]
    fn written_wav_has_a_correct_header_and_payload() {
        let path = std::env::temp_dir().join(format!("say-it-wav-test-{}.wav", Uuid::new_v4()));
        crate::audio_wav::write_mono_pcm16(&path, &[0.0, 1.0, -1.0, 0.5], 16_000, crate::audio_wav::Quantization::Round).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).ok();

        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16_000);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        assert_eq!(bytes.len(), 44 + 8);
        let pcm: Vec<i16> = bytes[44..]
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(pcm, crate::audio_prep::f32_to_i16(&[0.0, 1.0, -1.0, 0.5]));
    }

    #[test]
    fn clipboard_notice_hide_yields_to_a_live_subtitle_bar() {
        // 听写已收尾、字幕没开：正常收起提示条。
        assert!(clipboard_notice_should_hide(7, 7, DictationPhase::Idle, false));

        // 这 3.2 秒里用户开了实时字幕：绝不能碰指示窗。
        assert!(!clipboard_notice_should_hide(7, 7, DictationPhase::Idle, true));

        // 已经开始了新一轮听写：本来就该跳过。
        assert!(!clipboard_notice_should_hide(8, 7, DictationPhase::Idle, false));
        assert!(!clipboard_notice_should_hide(
            7,
            7,
            DictationPhase::Recording,
            false
        ));
    }

    /// 回归：刚建好的 ASR 流是否仍属于当前会话，必须同时看 epoch **和**阶段。
    ///
    /// epoch 只在 `start_internal` 推进，`stop()` / `fail_internal()` 都不推进。只比 epoch
    /// 的话，「建流期间用户按停止」会被误判成会话仍在进行：刚建好的流被挂回麦克风并写进
    /// 已结束的会话，麦克风在 keep_alive_ms（默认 10 分钟）内继续把环境音上传给云端供应商，
    /// 而这条流永远不会被关闭。
    #[test]
    fn asr_stream_is_abandoned_once_the_session_left_recording() {
        let state = crate::state::RuntimeState::default();
        let epoch = 7;
        {
            let mut session = state.dictation_runtime.session.lock().unwrap();
            session.epoch = epoch;
            session.phase = DictationPhase::Recording;
        }
        assert!(asr_stream_still_wanted(&state, epoch).unwrap());

        // 用户在建流期间按了停止：epoch 不变，只有阶段回到 Idle。
        state.dictation_runtime.session.lock().unwrap().phase = DictationPhase::Idle;
        assert!(
            !asr_stream_still_wanted(&state, epoch).unwrap(),
            "会话已收尾时必须放弃这条流，只比 epoch 会漏掉 stop() 这条路径"
        );

        // 失败态同理。
        state.dictation_runtime.session.lock().unwrap().phase = DictationPhase::Failed;
        assert!(!asr_stream_still_wanted(&state, epoch).unwrap());

        // 被新会话取代：epoch 已推进。
        {
            let mut session = state.dictation_runtime.session.lock().unwrap();
            session.epoch = epoch + 1;
            session.phase = DictationPhase::Recording;
        }
        assert!(!asr_stream_still_wanted(&state, epoch).unwrap());

        // 等待声音阶段仍然需要这条流。
        {
            let mut session = state.dictation_runtime.session.lock().unwrap();
            session.epoch = epoch + 1;
            session.phase = DictationPhase::WaitingForVoice;
        }
        assert!(asr_stream_still_wanted(&state, epoch + 1).unwrap());
    }

    /// 回归：听写后处理顺序固定为「ASR 原文 → 智能处理 → 本地规则 → 个性化精确纠错」。
    ///
    /// 本地规则是用户对**最终文本**的确定性兜底修正，必须作用在大模型输出之上
    /// （CLAUDE.md 的硬性约定）。反过来的话，用户为聊天框关掉的句末标点会被 LLM
    /// 重新补回、自定义查找替换也会被改回去，现象是「规则开着但没生效」且无任何提示。
    ///
    /// 这个顺序曾被提交 8398053 在一次大改动里顺带翻转，且静默存活了很久——纯函数
    /// 单测覆盖不到 `finalize` 里的调用顺序，所以这里对源码本身做契约检查：
    /// 只看 `#[cfg(test)]` 之前的生产代码区间，避免匹配到测试自身。
    #[test]
    fn local_rules_must_run_after_smart_processing() {
        let source = include_str!("dictation.rs");
        let production = &source[..source.find("#[cfg(test)]").expect("应当存在测试模块")];

        let smart_at = production
            .find("smart_text::process_smart_text(")
            .expect("finalize 应当调用 process_smart_text");
        let rules_at = production
            .find("apply_rules(&smart_processed")
            .expect("本地规则必须作用在 smart_processed 上");
        let learning_at = production
            .find("learning::apply_active_rules(")
            .expect("finalize 应当调用 apply_active_rules");

        assert!(
            smart_at < rules_at,
            "本地规则必须跑在智能处理**之后**：它是对最终文本的确定性兜底"
        );
        assert!(
            rules_at < learning_at,
            "个性化精确纠错应当作用在本地规则之后"
        );
        assert!(
            !production.contains("apply_rules(&text"),
            "本地规则不得再作用在 ASR 原文上"
        );
    }
    fn identity(process_name: &str) -> crate::active_app_context::AppIdentity {
        crate::active_app_context::AppIdentity {
            process_name: process_name.into(),
            app_name: process_name.trim_end_matches(".exe").into(),
            window_title: None,
        }
    }

    fn base_prefs() -> DictationPrefs {
        DictationPrefs {
            asr_model: "global-asr".into(),
            smart_llm_provider_id: "default".into(),
            smart_llm_model: String::new(),
            local_rules_enabled: true,
            smart_processing_enabled: false,
            smart_processing_min_chars: 120,
            smart_template_id: "global".into(),
            active_app_context_enabled: true,
            active_app_context_redaction_enabled: true,
            active_app_context_online_notice_dismissed: false,
            smart_auto_intent: true,
            ..Default::default()
        }
    }

    fn make_profile(id: &str, name: &str) -> DictationProfile {
        DictationProfile {
            id: id.into(),
            name: name.into(),
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn auto_intent_defaults_exclude_ask_and_blocklist_matches_app_or_process() {
        use crate::providers::local_llm::Intent;
        let state = RuntimeState::default();
        assert!(auto_intent_allows(&state, Intent::Edit));
        assert!(auto_intent_allows(&state, Intent::Translate));
        assert!(auto_intent_allows(&state, Intent::Define));
        assert!(!auto_intent_allows(&state, Intent::Ask));

        {
            let mut settings = state.app_settings.lock().unwrap();
            settings.dictation_prefs = serde_json::json!({
                "smartAutoIntentDisabled": ["define", "translate"],
            });
        }
        assert!(auto_intent_allows(&state, Intent::Ask));
        assert!(auto_intent_allows(&state, Intent::Edit));
        assert!(!auto_intent_allows(&state, Intent::Define));
        assert!(!auto_intent_allows(&state, Intent::Translate));
        assert!(!all_auto_intents_disabled(&["define".into(), "translate".into()]));
        assert!(all_auto_intents_disabled(&[
            "edit".into(),
            "translate".into(),
            "define".into(),
            "ask".into(),
        ]));

        let wt = identity("WindowsTerminal.exe");
        assert!(app_matches_auto_intent_blocklist(Some(&wt), &["windowsterminal".into()]));
        assert!(app_matches_auto_intent_blocklist(Some(&wt), &["WindowsTerminal.exe".into()]));
        assert!(!app_matches_auto_intent_blocklist(Some(&wt), &["Antigravity.exe".into()]));

        let pw = identity("1Password.exe");
        let ima = identity("ima.exe");
        assert!(app_blocked_from_context_probe(Some(&pw), &[]));
        assert!(app_blocked_from_context_probe(Some(&ima), &["ima".into()]));
        assert!(!app_blocked_from_context_probe(Some(&ima), &["Weixin.exe".into()]));
    }

    #[test]
    fn unmatched_app_falls_back_to_global_defaults() {
        let mut chat = make_profile("chat", "私密聊天");
        chat.matchers = vec!["Weixin.exe".into()];
        chat.processing_mode = ProfileProcessingMode::SmartOnly;

        let profiles = [chat];
        let matched = select_dictation_profile(&profiles, None, Some(&identity("notepad.exe"))).unwrap();
        assert!(matched.is_none());

        let effective = base_prefs().resolve_effective(matched);
        assert!(effective.local_rules_enabled);
        assert!(!effective.smart_processing_enabled);
        assert_eq!(effective.smart_template_id, "global");
        assert!(effective.matched_profile.is_none());
    }

    #[test]
    fn shortcut_trigger_takes_precedence_over_app_matcher_and_applies_full_overrides() {
        let mut app_profile = make_profile("chat", "私密聊天");
        app_profile.matchers = vec!["Weixin.exe".into(), "QQ.exe".into()];
        app_profile.asr_model = Some("local-sensevoice".into());
        app_profile.smart_llm_provider_id = Some("local-polish-4b".into());
        app_profile.active_app_context_enabled = Some(false);
        app_profile.active_app_context_redaction_enabled = Some(false);
        app_profile.context_note = Some("口语自然表达".into());
        app_profile.processing_mode = ProfileProcessingMode::SmartAndLocal;
        app_profile.polish_level = Some(crate::state::ProfilePolishLevel::Light);
        app_profile.smart_template_id = Some("polish".into());
        app_profile.auto_intent_enabled = Some(false);
        app_profile.smart_processing_min_chars = Some(0);
        app_profile.inject_method = Some("type".into());

        let mut raw_profile = make_profile("raw", "原文直出");
        raw_profile.key_code = "F9".into();
        raw_profile.processing_mode = ProfileProcessingMode::Raw;
        raw_profile.active_app_context_enabled = Some(false);
        raw_profile.inject_method = Some("type".into());

        let profiles = vec![app_profile, raw_profile];

        // 1. 前台软件多匹配命中（大小写不敏感）
        let by_app = select_dictation_profile(&profiles, None, Some(&identity("qq.exe")))
            .unwrap()
            .expect("should match QQ.exe");
        assert!(!by_app.1);
        let mut prefs = base_prefs();
        apply_profile_model_overrides(&mut prefs, Some(by_app.0));
        assert_eq!(prefs.asr_model, "local-sensevoice");
        assert_eq!(prefs.smart_llm_provider_id, "local-polish-4b");
        let effective = prefs.resolve_effective(Some(by_app));
        assert_eq!(effective.matched_profile.as_deref(), Some("私密聊天"));
        assert!(!effective.matched_via_shortcut);
        assert!(effective.local_rules_enabled && effective.smart_processing_enabled);
        assert_eq!(effective.smart_processing_min_chars, 0);
        assert_eq!(effective.smart_template_id, "polish");
        assert_eq!(
            effective.polish_level,
            Some(crate::application::smart_text::PolishLevel::Light)
        );
        assert_eq!(effective.context_note.as_deref(), Some("口语自然表达"));
        assert!(!effective.active_app_context_enabled);
        assert!(!effective.active_app_context_redaction_enabled);
        assert!(!effective.auto_intent_enabled);
        assert_eq!(resolve_inject_method("paste", Some(by_app.0)), "type");

        // 2. 专属快捷键优先于前台软件匹配，且未覆写项回落全局而非叠加软件方案
        let by_shortcut =
            select_dictation_profile(&profiles, Some("raw"), Some(&identity("Weixin.exe")))
                .unwrap()
                .expect("should match shortcut profile");
        assert!(by_shortcut.1);
        let mut raw_prefs = base_prefs();
        apply_profile_model_overrides(&mut raw_prefs, Some(by_shortcut.0));
        assert_eq!(raw_prefs.asr_model, "global-asr");
        let raw_effective = raw_prefs.resolve_effective(Some(by_shortcut));
        assert_eq!(raw_effective.matched_profile.as_deref(), Some("原文直出"));
        assert!(raw_effective.matched_via_shortcut);
        assert!(!raw_effective.local_rules_enabled && !raw_effective.smart_processing_enabled);
        assert!(!raw_effective.active_app_context_enabled);
        assert!(raw_effective.auto_intent_enabled);
    }

    #[test]
    fn first_enabled_matching_app_profile_wins_and_disabled_shortcut_is_ignored() {
        let mut disabled = make_profile("off", "停用的");
        disabled.enabled = false;
        disabled.matchers = vec!["code.exe".into()];
        disabled.key_code = "F9".into();

        let mut first = make_profile("first", "第一条");
        first.matchers = vec!["code.exe".into()];
        first.smart_template_id = Some("first-tpl".into());

        let mut second = make_profile("second", "第二条");
        second.matchers = vec!["code.exe".into()];
        second.smart_template_id = Some("second-tpl".into());

        let profiles = vec![disabled, first, second];
        assert!(select_dictation_profile(&profiles, Some("off"), None).is_err());

        let matched = select_dictation_profile(&profiles, None, Some(&identity("Code.exe")))
            .unwrap()
            .unwrap();
        let effective = base_prefs().resolve_effective(Some(matched));
        assert_eq!(effective.matched_profile.as_deref(), Some("第一条"));
        assert_eq!(effective.smart_template_id, "first-tpl");
    }

    #[test]
    fn profile_processing_modes_and_validation_work_when_global_switches_are_off() {
        let mut prefs = DictationPrefs {
            local_rules_enabled: false,
            smart_processing_enabled: false,
            smart_template_id: "valid".into(),
            smart_templates: vec![SmartTemplate {
                id: "valid".into(),
                name: "有效模板".into(),
                prompt: format!("处理：{}", crate::application::smart_text::TEXT_PLACEHOLDER),
            }],
            local_rules: vec![LocalRule {
                id: "bad".into(),
                enabled: true,
                mode: String::new(),
                find: String::new(),
                pattern: "([".into(),
                flags: "g".into(),
                replacement: String::new(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(validate_rules(&prefs).is_ok());

        let mut local_only = make_profile("local", "仅本地");
        local_only.processing_mode = ProfileProcessingMode::LocalOnly;
        let effective_local = prefs.resolve_effective(Some((&local_only, true)));
        assert!(effective_local.local_rules_enabled && !effective_local.smart_processing_enabled);
        assert!(validate_effective_post_processing(&prefs, &effective_local).is_err());

        prefs.local_rules.clear();
        let mut smart_only = make_profile("smart", "仅智能");
        smart_only.processing_mode = ProfileProcessingMode::SmartOnly;
        let effective_smart = prefs.resolve_effective(Some((&smart_only, true)));
        assert!(!effective_smart.local_rules_enabled && effective_smart.smart_processing_enabled);
        assert!(validate_effective_post_processing(&prefs, &effective_smart).is_ok());
    }

    #[test]
    fn smart_processing_min_chars_uses_unicode_character_boundary() {
        let prefs = DictationPrefs {
            smart_processing_enabled: true,
            smart_processing_min_chars: 4,
            ..Default::default()
        };
        let effective = prefs.resolve_effective(None);
        assert!(!should_run_smart_processing(&effective, " 你好世 "));
        assert!(should_run_smart_processing(&effective, " 你好世界 "));

        // 开启自动意图且有选区，或不可编辑且允许 ask 时，短指令豁免最少长度限制。
        let with_selection = crate::application::assistant::IntentContext {
            selection: Some(crate::application::assistant::SelectionSnapshot {
                text: "serendipity".into(),
                app_name: "Safari".into(),
                process_name: "Safari".into(),
                process_id: 1,
                truncated: false,
                editable: false,
                secure: false,
                method: "ax".into(),
                bounds: None,
                elapsed_ms: 0,
            }),
            editable: false,
        };
        let non_editable = crate::application::assistant::IntentContext {
            selection: None,
            editable: false,
        };
        let editable_empty = crate::application::assistant::IntentContext {
            selection: None,
            editable: true,
        };
        assert!(should_run_smart_processing_with_intent(
            &effective,
            "翻译",
            Some(&with_selection),
            false,
            false
        ));
        assert!(should_run_smart_processing_with_intent(
            &effective,
            "这是啥",
            Some(&non_editable),
            true,
            false
        ));
        assert!(!should_run_smart_processing_with_intent(
            &effective,
            "这是啥",
            Some(&non_editable),
            false,
            false
        ));
        assert!(!should_run_smart_processing_with_intent(
            &effective,
            "好的",
            Some(&editable_empty),
            true,
            true
        ));
        // 无选区、可编辑且允许翻译时，短口述翻译指令豁免最少字数门槛，普通短句仍跳过。
        let high_min = DictationPrefs {
            smart_processing_enabled: true,
            smart_processing_min_chars: 140,
            ..Default::default()
        }
        .resolve_effective(None);
        assert!(should_run_smart_processing_with_intent(
            &high_min,
            "翻译成英文：今天下雨了",
            Some(&editable_empty),
            false,
            true
        ));
        assert!(should_run_smart_processing_with_intent(
            &high_min,
            "用日语说一下谢谢",
            Some(&editable_empty),
            false,
            true
        ));
        assert!(should_run_smart_processing_with_intent(
            &high_min,
            "英语怎么说谢谢",
            Some(&editable_empty),
            false,
            true
        ));
        assert!(should_run_smart_processing_with_intent(
            &high_min,
            "in English hello",
            Some(&editable_empty),
            false,
            true
        ));
        assert!(!should_run_smart_processing_with_intent(
            &high_min,
            "翻译成英文：今天下雨了",
            Some(&editable_empty),
            false,
            false
        ));
        assert!(!should_run_smart_processing_with_intent(
            &high_min,
            "今天下雨了",
            Some(&editable_empty),
            false,
            true
        ));
    }

    #[test]
    fn stale_epoch_does_not_match() {
        let mut s = Session::default();
        s.epoch = 2;
        assert!(!s.is_current(1));
    }

    #[test]
    fn disconnect_commits_the_last_partial_segment() {
        let mut session = Session {
            committed: "第一段".into(),
            segment: "第二段尚未收到 final".into(),
            ..Default::default()
        };
        commit_current_segment(&mut session);
        assert_eq!(session.committed, "第一段第二段尚未收到 final");
        assert!(session.segment.is_empty());

        commit_current_segment(&mut session);
        assert_eq!(session.committed, "第一段第二段尚未收到 final");
    }

    #[test]
    fn waveform_is_shown_for_all_dictation_modes() {
        for (mode, follow_up, orb) in [
            (Some(DictationMode::File), false, false),
            (Some(DictationMode::Realtime), true, false),
            (Some(DictationMode::Realtime), false, true),
            (Some(DictationMode::Realtime), false, false),
            (None, false, false),
        ] {
            assert!(
                should_show_waveform(mode, follow_up, orb),
                "mode={mode:?} follow_up={follow_up} orb={orb}"
            );
        }
    }

    #[test]
    fn waveform_rms_summary_does_not_treat_one_spike_as_full_volume() {
        let mut samples = vec![0.0; 64];
        samples[0] = 1.0;
        let rms_levels = summarize_rms(&samples, 1);
        assert!(rms_levels[0] < 0.2);
    }

    #[test]
    fn file_dictation_never_projects_final_text_to_indicator() {
        assert!(!should_show_final_text_in_indicator(Some(
            DictationMode::File
        )));
        assert!(should_show_final_text_in_indicator(Some(
            DictationMode::Realtime
        )));
    }
    #[test]
    fn smart_template_limit_applies_while_processing_is_disabled() {
        let mut prefs = DictationPrefs::default();
        prefs.smart_templates = (0..=MAX_SMART_TEMPLATES)
            .map(|index| SmartTemplate {
                id: format!("template-{index}"),
                name: format!("模板 {index}"),
                prompt: "{{text}}".into(),
            })
            .collect();
        assert!(validate_smart_processing(&prefs).is_err());
    }
    #[test]
    fn waveform_preview_decodes_processed_pcm() {
        assert_eq!(
            pcm16le_to_f32(&[0, 0, 255, 127, 0, 128]),
            vec![0.0, i16::MAX as f32 / 32768.0, -1.0]
        );
    }

    #[test]
    fn legacy_ppocr_and_builtin_model_work_without_model_pack() {
        let state = RuntimeState::default();
        for selected in [
            "",
            crate::providers::PPOCR_MODEL_ID,
            crate::providers::PPOCR_PROVIDER_ID,
        ] {
            assert!(matches!(
                resolve_active_app_context_ocr_provider(
                    &state,
                    selected,
                    &[],
                ),
                crate::providers::capabilities::OcrProvider::PpOcr
            ));
        }
    }

    #[test]
    fn legacy_system_selection_uses_platform_default() {
        let state = RuntimeState::default();
        for selected in ["system-ocr", "system", "builtin-windows-ocr"] {
            let provider = resolve_active_app_context_ocr_provider(
                &state,
                selected,
                &[],
            );
            #[cfg(windows)]
            assert!(matches!(
                provider,
                crate::providers::capabilities::OcrProvider::PpOcr
            ));
            #[cfg(target_os = "macos")]
            assert!(matches!(
                provider,
                crate::providers::capabilities::OcrProvider::System
            ));
        }
    }

    #[test]
    fn remote_ocr_requires_provider_specific_privacy_approval() {
        let root = std::env::temp_dir().join(format!("sayit-ocr-privacy-{}", Uuid::new_v4()));
        let plugin = root.join("remote-ocr");
        std::fs::create_dir_all(plugin.join("connector")).unwrap();
        std::fs::write(
            plugin.join("connector/index.js"),
            b"export function recognizeImage() { return { blocks: [] }; }",
        )
        .unwrap();
        std::fs::write(
            plugin.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": "remote-ocr",
                "name": "Remote OCR",
                "version": "1.0.0",
                "provider": {
                    "id": "remote-ocr",
                    "displayName": "Remote OCR",
                    "authKind": "none",
                    "capabilities": ["ocr"],
                    "config": {}
                },
                "source": {"namespace":"remote-ocr"},
                "capabilities": [],
                "models": [],
                "runtime": {
                    "kind": "javascript",
                    "entrypoint": "connector/index.js",
                    "hostApiVersion": 1
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let registry = crate::providers::plugin::load_registry_from(&root).unwrap();
        let mut settings = crate::providers::ProviderSettings::default();
        registry.merge_provider_profiles(&mut settings);
        let state = RuntimeState::default();
        *state.plugin_registry.lock().unwrap() = registry;
        *state.providers.lock().unwrap() = settings;

        assert!(matches!(
            resolve_active_app_context_ocr_provider(
                &state,
                "remote-ocr",
                &[],
            ),
            crate::providers::capabilities::OcrProvider::Unavailable { .. }
        ));
        assert!(matches!(
            resolve_active_app_context_ocr_provider(
                &state,
                "remote-ocr",
                &["remote-ocr".into()],
            ),
            crate::providers::capabilities::OcrProvider::Plugin { .. }
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn realtime_silence_disconnect_prewarms_smart_processing_at_start() {
        assert!(should_prewarm_smart_at_start(DictationMode::File, false, true));
        assert!(should_prewarm_smart_at_start(DictationMode::Realtime, true, true));
        assert!(!should_prewarm_smart_at_start(DictationMode::Realtime, false, true));
        assert!(!should_prewarm_smart_at_start(DictationMode::Realtime, true, false));
    }

    #[test]
    fn local_smart_prewarm_respects_min_chars_threshold() {
        // 本地整理模型设了最少字数门槛时，不抢先加载，松手时只有达标才预热。
        assert!(!should_prewarm_smart_eagerly(true, 140, true, true));
        assert!(should_prewarm_smart_eagerly(true, 0, true, true));
        assert!(should_prewarm_smart_eagerly(true, 140, false, true));
        assert!(!should_prewarm_smart_at_stop(true, 140, true, false));
        assert!(should_prewarm_smart_at_stop(true, 140, true, true));
        assert!(should_prewarm_smart_at_stop(true, 140, false, false));
    }

    #[test]
    fn accessibility_permission_error_is_detected() {
        assert!(is_accessibility_permission_error("缺少辅助功能权限，无法自动上屏"));
        assert!(is_accessibility_permission_error("缺少輔助使用權限"));
        assert!(is_accessibility_permission_error("Missing Accessibility permission"));
        assert!(!is_accessibility_permission_error("焦点窗口不支持输入"));
    }

    #[test]
    fn mute_system_audio_defaults_off_and_deserializes_from_camel_case() {
        let legacy: DictationPrefs = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!legacy.mute_system_audio);

        let enabled: DictationPrefs =
            serde_json::from_value(serde_json::json!({ "muteSystemAudio": true })).unwrap();
        assert!(enabled.mute_system_audio);
    }

    #[test]
    fn indicator_style_defaults_backward_compatibly_and_validates_position() {
        let legacy: DictationPrefs = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(legacy.indicator_position, "bottom");
        assert!(legacy.indicator_show_waveform);

        let custom = serde_json::json!({
            "asrModel": "qwen-audio-3.1-asr-flash-streaming",
            "indicatorPosition": "cursor",
            "indicatorShowWaveform": false
        });
        assert!(validate_dictation_settings_value(&custom).is_ok());

        let invalid = serde_json::json!({
            "asrModel": "qwen-audio-3.1-asr-flash-streaming",
            "indicatorPosition": "floating-corner"
        });
        assert!(validate_dictation_settings_value(&invalid).is_err());
    }

    #[tokio::test]
    async fn deferred_mute_delay_tracks_native_start_caps_long_cues_and_skips_failed_output() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(Duration::from_millis(180)).unwrap();
        assert_eq!(
            resolve_deferred_mute_delay(Some(rx)).await,
            Duration::from_millis(180) + DEFER_MUTE_DRAIN_MARGIN
        );

        let (tx, rx) = tokio::sync::oneshot::channel();
        tx.send(Duration::from_millis(900)).unwrap();
        assert_eq!(
            resolve_deferred_mute_delay(Some(rx)).await,
            DEFER_MUTE_CUE_CAP + DEFER_MUTE_DRAIN_MARGIN
        );

        // 原生输出流打开失败丢弃发送端时应立即静音，不再空等。
        let (tx, rx) = tokio::sync::oneshot::channel::<Duration>();
        drop(tx);
        assert_eq!(resolve_deferred_mute_delay(Some(rx)).await, Duration::ZERO);

        // WebView 回退路径保留默认等待。
        assert_eq!(
            resolve_deferred_mute_delay(None).await,
            DEFER_MUTE_FALLBACK_CUE + DEFER_MUTE_DRAIN_MARGIN
        );
    }
}
