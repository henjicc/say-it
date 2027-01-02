//! 下拉层跟随触发按钮，所在的滚动区只参与按钮本身的排版。
use super::*;
use crate::interpret::Field;
use application::{ExecutionMode, Polish, Recognition, SpeechModel};
use nsh_core::{
    Checked,
    TransformOrigin,
    element::input,
    overlay::{Align, Placement},
};

#[derive(Clone, Copy, PartialEq)]
struct Position {
    width: f32,
    limit: f32,
    up: bool,
}

/// 是否展示「实时 / 非实时」筛选栏与行内标签：
/// 仅在允许实时与非实时模型混选的识别场景（语音输入、模型对比）展示；
/// 强制实时的「实时字幕」与文件/时间戳识别的「生成字幕 / 文稿对齐 / 录音转写」隐藏模式筛选与标签。
fn shows_asr_mode_ui(kind: Picker) -> bool {
    matches!(kind, Picker::Asr(Recognition::Dictation) | Picker::Compare(_))
}

fn dropdown_width(natural: f32, anchor_width: f32, viewport_width: f32, model: bool) -> f32 {
    let limit = (viewport_width - 16.).max(0.);
    if model {
        640f32.min(limit)
    } else {
        natural.min(limit.max(anchor_width)).max(anchor_width)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeviceListKind {
    Microphone,
    CaptionSource,
    InterpretInput,
    InterpretOutput,
}

impl DeviceListKind {
    fn from_picker(kind: Picker) -> Option<Self> {
        match kind {
            Picker::Microphone => Some(Self::Microphone),
            Picker::CaptionSource => Some(Self::CaptionSource),
            Picker::Interpret(Field::Input) => Some(Self::InterpretInput),
            Picker::Interpret(Field::Output | Field::Monitor) => Some(Self::InterpretOutput),
            _ => None,
        }
    }

    fn slot(self) -> usize {
        match self {
            Self::Microphone => 0,
            Self::CaptionSource => 1,
            Self::InterpretInput => 2,
            Self::InterpretOutput => 3,
        }
    }

    fn load_blocking(self) -> Result<Vec<engine::Device>, String> {
        match self {
            Self::Microphone => engine::devices(false),
            Self::CaptionSource => engine::devices(true),
            Self::InterpretInput => {
                let mut list = engine::devices(false)?;
                list.insert(1, engine::Device::Output(String::new()));
                Ok(list)
            }
            Self::InterpretOutput => engine::interpreting::outputs(),
        }
    }

    fn fallback(self, p: &application::Preferences, kind: Picker) -> Vec<engine::Device> {
        let mut list = match self {
            Self::Microphone => vec![engine::Device::Input(String::new())],
            Self::CaptionSource | Self::InterpretInput => vec![
                engine::Device::Input(String::new()),
                engine::Device::Output(String::new()),
            ],
            Self::InterpretOutput => vec![engine::Device::Output(String::new())],
        };
        let current = match kind {
            Picker::Microphone => engine::Device::Input(p.mic.clone()),
            Picker::CaptionSource => engine::Device::selected(p, Page::Captions),
            Picker::Interpret(Field::Input) => {
                if p.interpret.system {
                    engine::Device::Output(String::new())
                } else {
                    engine::Device::Input(p.interpret.input.clone())
                }
            }
            Picker::Interpret(Field::Output) => {
                engine::Device::Output(p.interpret.output.clone())
            }
            Picker::Interpret(Field::Monitor) => {
                engine::Device::Output(p.interpret.headphones.clone())
            }
            _ => return list,
        };
        if !list.contains(&current) {
            list.push(current);
        }
        list
    }
}

thread_local! {
    static DEVICE_CACHE: std::cell::RefCell<[Option<Vec<engine::Device>>; 4]> =
        const { std::cell::RefCell::new([None, None, None, None]) };
    static DEVICE_WARMING: std::cell::RefCell<[bool; 4]> =
        const { std::cell::RefCell::new([false; 4]) };
    static FONT_CACHE: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
    static FONT_WARMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn cached_devices(kind: DeviceListKind) -> Option<Vec<engine::Device>> {
    DEVICE_CACHE.with(|cache| cache.borrow()[kind.slot()].clone())
}

fn store_devices(kind: DeviceListKind, items: Vec<engine::Device>) {
    DEVICE_CACHE.with(|cache| cache.borrow_mut()[kind.slot()] = Some(items));
}

fn warm_devices(s: Studio, kind: DeviceListKind) {
    let slot = kind.slot();
    let should_load = DEVICE_CACHE.with(|c| c.borrow()[slot].is_none())
        && DEVICE_WARMING.with(|w| {
            let mut flags = w.borrow_mut();
            if flags[slot] {
                false
            } else {
                flags[slot] = true;
                true
            }
        });
    if !should_load {
        return;
    }
    s.spawn_app(async move {
        let result = nsh_core::element::blocking(move || kind.load_blocking()).await;
        DEVICE_WARMING.with(|w| w.borrow_mut()[slot] = false);
        if let Ok(Ok(items)) = result {
            store_devices(kind, items);
        }
    });
}

fn cached_fonts() -> Option<Vec<String>> {
    FONT_CACHE.with(|cache| cache.borrow().clone())
}

fn store_fonts(items: Vec<String>) {
    FONT_CACHE.with(|cache| *cache.borrow_mut() = Some(items));
}

fn warm_fonts(s: Studio) {
    let should_load = FONT_CACHE.with(|c| c.borrow().is_none())
        && FONT_WARMING.with(|w| {
            if w.get() {
                false
            } else {
                w.set(true);
                true
            }
        });
    if !should_load {
        return;
    }
    s.spawn_app(async move {
        let result = nsh_core::element::blocking(system_fonts).await;
        FONT_WARMING.with(|w| w.set(false));
        if let Ok(items) = result {
            store_fonts(items);
        }
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ServiceKey {
    id: String,
    provider_id: Option<String>,
    model: String,
}

impl ServiceKey {
    fn from_service(svc: &application::Service) -> Self {
        Self {
            id: svc.id.clone(),
            provider_id: svc.provider_id.clone(),
            model: svc.model.clone(),
        }
    }

    fn find<'a>(&self, services: &'a [application::Service]) -> Option<&'a application::Service> {
        services
            .iter()
            .find(|svc| svc.id == self.id)
            .or_else(|| {
                services.iter().find(|svc| {
                    self.provider_id.is_some()
                        && svc.provider_id == self.provider_id
                        && svc.model == self.model
                })
            })
    }
}

fn position(top: f32, bottom: f32, height: f32, search: bool, model: bool) -> (bool, f32) {
    let below = (height - bottom - 14.).max(0.);
    let above = (top - 14.).max(0.);
    let (preferred, min) = if model {
        (440., 440.)
    } else if search {
        (366., 154.)
    } else {
        (312., 110.)
    };
    let up = below < min && above > below;
    (up, if up { above } else { below }.min(preferred))
}

fn label(value: &str) -> &str {
    if value.is_empty() {
        "系统默认"
    } else {
        value
    }
}

fn next_option(ids: &[usize], cursor: Option<usize>, forward: bool) -> Option<usize> {
    let pos = cursor.and_then(|id| ids.iter().position(|v| *v == id));
    match pos {
        None => ids.first().copied(),
        Some(i) => Some(
            ids[if forward {
                (i + 1) % ids.len()
            } else {
                (i + ids.len() - 1) % ids.len()
            }],
        ),
    }
}

fn matches(kind: Picker, entries: &[String], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter_map(|(i, v)| {
            let alias = match kind {
                Picker::Interpret(Field::Target) => engine::interpreting::TARGETS[i].0,
                _ => "",
            };
            let raw = label(v);
            let translated = crate::i18n::t(raw);
            (raw.to_lowercase().contains(&needle)
                || translated.to_lowercase().contains(&needle)
                || alias.contains(&needle))
                .then_some(i)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Picker {
    Interpret(Field),
    Ignored(Signal<Vec<String>>, Signal<String>),
    PolishTiming,
    PolishTemplate,
    FilterMask,
    ScreenText,
    Microphone,
    CueTone,
    CueHold,
    MicHold,
    CaptionSource,
    ObsScene,
    Motion,
    Fade,
    SourceLanguage(Page),
    TargetLanguage(Page),
    Template(usize),
    Reasoning,
    ClickCount,
    GestureMode,
    #[cfg(windows)]
    ImeScheme,
    #[cfg(windows)]
    ImePageSize,
    #[cfg(windows)]
    ImeRanking,
    UiLocale,
    Font,
    Anchor,
    HistoryType,
    HistoryStatus,
    Run,
    BenchScene,
    #[cfg(windows)]
    Probe(Signal<usize>, Signal<bool>),
    Setup(Signal<SpeechModel>),
    Asr(Recognition),
    Compare(usize),
    Polish,
    SubtitleModel,
    DefaultModel,
    Usage(engine::Task),
}
pub const HISTORY_TYPES: [&str; 5] = [
    "全部类型",
    "语音输入",
    "翻译输入",
    "选区编辑",
    "智能助手",
];
pub const HISTORY_STATUS: [&str; 6] = [
    "全部状态",
    "原文已保存",
    "结果已保存，待输入",
    "已完成",
    "失败",
    "已取消",
];
pub const HISTORY_STATUS_KEYS: [&str; 6] = ["", "已识别", "已处理", "已完成", "失败", "已取消"];
const ANCHORS: [&str; 3] = ["屏幕底部", "屏幕中部", "屏幕顶部"];
const CURVES: [&str; 4] = ["缓出（先快后慢）", "缓入缓出", "匀速", "缓入（先慢后快）"];

fn device_label(device: &engine::Device, captions: bool) -> String {
    match device {
        engine::Device::Input(v) if captions && v.is_empty() => "麦克风（系统默认）".into(),
        engine::Device::Input(v) => v.clone(),
        engine::Device::Output(v) if v.is_empty() => "系统音频（默认）".into(),
        engine::Device::Output(v) => format!("系统音频 · {v}"),
    }
}

fn system_fonts() -> Vec<String> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut families: Vec<String> = db
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect();
    families.sort();
    families.dedup();
    if families.is_empty() {
        return application::COMMON_FONTS.map(String::from).to_vec();
    }
    families
}

fn local_asr(s: Studio, usage: Recognition) -> impl Iterator<Item = String> {
    let enabled = !s.cloud_only();
    let available = s.available();
    SpeechModel::ALL
        .into_iter()
        .filter(move |&m| enabled && available.has(m))
        .map(move |m| m.title(usage).to_owned())
}
fn local_options(s: Studio, task: engine::Task) -> Vec<String> {
    if s.prefs.with(|p| p.execution == ExecutionMode::Cloud) {
        return vec![];
    }
    let available = s.available();
    let mut out: Vec<String> = Polish::ALL
        .into_iter()
        .filter(|&model| {
            task != engine::Task::Ask
                && match available.local(model) {
                    engine::Model::Current => true,
                    engine::Model::Legacy => task == engine::Task::Polish,
                    engine::Model::Missing => false,
                }
        })
        .map(|v| v.label().into())
        .collect();
    if task != engine::Task::Ask && available.text_engine {
        s.prefs.with(|p| {
            for extra in packs::installed_extra_packs() {
                if extra.kind() == packs::ExtraPackKind::Polish
                    && extra.mode(p) != crate::application::LocalModelMode::Off
                    && (!extra.is_legacy_polish() || task == engine::Task::Polish)
                {
                    let lbl = extra.display_name();
                    if !out.contains(&lbl) {
                        out.push(lbl);
                    }
                }
            }
        });
    }
    out
}
impl Picker {
    const TIMING: [&'static str; 2] = ["每次语音输入", "达到指定长度"];
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Interpret(field) => field.title(),
            Self::ScreenText => "屏幕文字",
            Self::Microphone => "麦克风",
            Self::Ignored(..) => "从运行中或本地软件添加",
            Self::PolishTiming => "处理时机",
            Self::PolishTemplate => "润色模板",
            Self::FilterMask => "默认遮挡方式",
            Self::CueTone => "当前音色",
            Self::CueHold => "保持时长",
            Self::MicHold => "麦克风保活",
            Self::CaptionSource => "声音来源",
            Self::ObsScene => "安装场景",
            Self::Motion => "位移曲线",
            Self::Fade => "淡入曲线",
            Self::SourceLanguage(_) => "源语言",
            Self::TargetLanguage(_) => "目标语言",
            Self::ClickCount => "连击次数",
            Self::GestureMode => "唤出后",
            #[cfg(windows)]
            Self::ImeScheme => "拼音方案",
            #[cfg(windows)]
            Self::ImePageSize => "每页候选词数量",
            #[cfg(windows)]
            Self::ImeRanking => "候选排序",
            Self::UiLocale => "界面语言",
            Self::Template(_) => "当前模板",
            Self::Reasoning => "深度思考",
            Self::Font => "字体",
            Self::Anchor => "位置",
            Self::HistoryType => "任务类型",
            Self::HistoryStatus => "结果状态",
            Self::Run => "选择运行记录",
            #[cfg(windows)]
            Self::Probe(..) => "测试时长",
            Self::BenchScene => "场景",
            Self::Setup(_) => "听写底座",
            Self::Asr(_) => "识别模型",
            Self::Compare(_) => "选择语音识别模型",
            Self::Polish => "润色模型",
            Self::SubtitleModel => "翻译模型",
            Self::DefaultModel => services::DEFAULT_MODEL,
            Self::Usage(task) => task.usage(),
        }
    }
    fn paused(self, s: Studio) -> bool {
        s.prefs.with(|p| match p.execution {
            ExecutionMode::Local => {
                matches!(self, Self::DefaultModel | Self::Usage(engine::Task::Ask))
            }
            ExecutionMode::Cloud => false,
            ExecutionMode::Custom => false,
        })
    }
    fn current(self, s: Studio) -> String {
        if self.paused(s) {
            return String::new();
        }
        match self {
            Self::Interpret(field) => field.current(s),
            Self::CueTone => s.prefs.with(crate::cues::tone_current),
            Self::CueHold => s
                .prefs
                .with(|p| crate::cues::hold_label(p.cues.minutes).into()),
            Self::Ignored(..) => "选择要忽略的软件…".into(),
            Self::PolishTemplate => s.prefs.with(|p| p.polish_templates.current().label()),
            Self::PolishTiming => s
                .prefs
                .with(|p| Self::TIMING[usize::from(p.polish_min_chars > 0)].into()),
            Self::FilterMask => s.prefs.with(|p| {
                if p.subtitle_filter.mask_mode == "custom" {
                    "自定义替换词".into()
                } else {
                    "星号遮挡（***）".into()
                }
            }),
            Self::MicHold => s.prefs.with(|p| p.mic_hold.label().into()),
            Self::ScreenText => s.prefs.with(|p| {
                if p.execution != crate::application::ExecutionMode::Local
                    && !p.ocr_model.is_empty()
                    && let Some(c) = p.ocr_plugins().find(|c| c.id == p.ocr_model)
                {
                    c.label
                } else {
                    crate::ocr::LABEL.to_owned()
                }
            }),
            Self::Microphone => s.prefs.with(|p| p.mic.clone()),
            Self::CaptionSource => s
                .prefs
                .with(|p| device_label(&engine::Device::selected(p, Page::Captions), true)),
            Self::Motion => s.prefs.with(|p| CURVES[p.style.motion_curve].into()),
            Self::Fade => s.prefs.with(|p| CURVES[p.style.fade_curve].into()),
            Self::HistoryType => HISTORY_TYPES[s.history_kind.get()].into(),
            Self::ObsScene => s.broadcast.scene_label(),
            Self::HistoryStatus => HISTORY_STATUS[s.history_status.get()].into(),
            #[cfg(windows)]
            Self::Probe(index, _) => format!("{} 秒", crate::pointer::SECONDS[index.get()]),
            Self::Run => s.tools.selection(),
            Self::Setup(model) => packs::Pack::Speech(model.get()).manifest().name.clone(),
            Self::BenchScene => crate::engine::bench::SCENES[s.tools.bench[1].scene.get()]
                .1
                .into(),
            Self::Anchor => s.prefs.with(|p| ANCHORS[p.style.position].into()),
            Self::Font => s.prefs.with(|p| p.style.font.clone()),
            Self::SourceLanguage(page) | Self::TargetLanguage(page) => s.prefs.with(|p| {
                let captions = page == Page::Captions;
                let pair = p.languages(captions);
                let code = if matches!(self, Self::SourceLanguage(_)) {
                    &pair.source
                } else {
                    &pair.target
                };
                let name = crate::templates::language_name(code);
                if code == "auto" || p.translation_targets(captions).contains(&code.as_str()) {
                    name.into()
                } else {
                    format!("{name}（当前模型不支持）")
                }
            }),
            Self::ClickCount => format!("连击 {} 次", s.prefs.with(|p| p.mouse_gesture.count)),
            Self::GestureMode => {
                gestures::MODES[s.prefs.with(|p| p.mouse_gesture.direct) as usize].into()
            }
            #[cfg(windows)]
            Self::ImeScheme => s.prefs.with(|p| crate::ime_panel::scheme_label(&p.ime).into()),
            #[cfg(windows)]
            Self::ImePageSize => s.prefs.with(|p| format!("{} 个", p.ime.page_size)),
            #[cfg(windows)]
            Self::ImeRanking => s
                .prefs
                .with(|p| crate::ime_panel::ranking_label(&p.ime).into()),
            Self::UiLocale => s
                .prefs
                .with(|p| crate::settings_ext::locale_display_label(&p.ui_locale)),
            Self::Reasoning => s.prefs.with(|p| p.assistant.reasoning.label().into()),
            Self::Template(tab) => s.prefs.with(|p| {
                let c = &p.assistant.templates[tab];
                c.label(c.active)
            }),
            Self::Compare(i) => {
                let _ = s.downloads.extra_installed.get();
                s.prefs.with(|p| {
                    let usage = p.comparison.usage();
                    let Some(key) = p.comparison.slots.get(i).and_then(|s| s.as_deref()) else {
                        return "不选择模型".into();
                    };
                    if let Some(m) = SpeechModel::from_key(key) {
                        return m.title(usage).into();
                    }
                    if let Some(extra) = packs::find_installed_extra_pack(key)
                        .filter(|e| e.kind() == packs::ExtraPackKind::Asr)
                    {
                        return extra.display_name();
                    }
                    if let Some(m) = engine::cloud::models().find(|m| m.id == key) {
                        return m.label.clone();
                    }
                    for u in [Recognition::Dictation, Recognition::File] {
                        if let Some(c) = p.custom_asr_choices(u).into_iter().find(|c| c.id == key) {
                            return c.label;
                        }
                        if let Some(c) = p.plugin_choices(Some(u)).find(|c| c.id == key) {
                            return c.label;
                        }
                    }
                    key.to_owned()
                })
            }
            Self::Asr(usage) => {
                let _ = s.downloads.extra_installed.get();
                s.prefs.with(|p| p.asr_label(usage))
            }
            Self::DefaultModel => s.prefs.with(|p| {
                p.default_service()
                    .map(|svc| p.service_display_title(svc))
                    .or_else(|| p.pending_default().map(|(_, label)| label.to_owned()))
                    .unwrap_or_default()
            }),
            Self::Usage(task) => {
                let _ = s.downloads.extra_installed.get();
                s.prefs
                    .with(|p| {
                        if p.route(task) == Some(services::FOLLOW) {
                            Some(services::FOLLOW.to_string())
                        } else {
                            p.online_label(task)
                        }
                    })
                    .unwrap_or_else(|| {
                        if s.prefs.with(|p| p.uses_service(task)) {
                            return String::new();
                        }
                        let selected = s.prefs.with(|p| {
                            if let Some(eid) = p.extra_local_polish_for(Some(task))
                                && let Some(extra) = packs::find_installed_extra_pack(eid)
                            {
                                return extra.display_name();
                            }
                            p.local_model(Some(task)).label().to_owned()
                        });
                        local_options(s, task)
                            .into_iter()
                            .find(|name| name == &selected)
                            .unwrap_or_else(|| {
                                if s.prefs.with(|p| p.execution != ExecutionMode::Local) {
                                    services::FOLLOW.to_string()
                                } else {
                                    String::new()
                                }
                            })
                    })
            }
            Self::SubtitleModel => {
                let _ = s.downloads.extra_installed.get();
                if s.prefs.with(|p| p.cloud_captions()) {
                    return s.prefs.with(|p| {
                        if let Some(choice) = p.dedicated_translation_for(true) {
                            return choice.label;
                        }
                        if let Some(route) = p.caption_route() {
                            if route == services::FOLLOW {
                                return services::FOLLOW.into();
                            }
                            if let Some(svc) = p.resolve_service(route) {
                                return p.service_display_title(svc);
                            }
                            return "请重新选择模型".into();
                        }
                        services::FOLLOW.into()
                    });
                }
                if s.cloud_only() {
                    return services::FOLLOW.into();
                }
                let text_engine_ready = s.available().text_engine;
                if let Some(extra_result) = s.prefs.with(|p| {
                    let eid = p.selection.extra_local_polish_for("字幕翻译")?;
                    let label = packs::find_installed_extra_pack(eid)
                        .filter(|e| {
                            e.kind() == packs::ExtraPackKind::Polish
                                && !e.is_legacy_polish()
                                && e.mode(p) != application::LocalModelMode::Off
                                && text_engine_ready
                        })
                        .map(|e| e.display_name())
                        .unwrap_or_else(|| {
                            if p.execution != ExecutionMode::Local {
                                services::FOLLOW.into()
                            } else {
                                String::new()
                            }
                        });
                    Some(label)
                }) {
                    return extra_result;
                }
                let model = s.prefs.with(|p| p.subtitle_model());
                if s.available().local(model) == engine::Model::Current {
                    model.label().into()
                } else if s.prefs.with(|p| p.execution != ExecutionMode::Local) {
                    services::FOLLOW.into()
                } else {
                    model.label().into()
                }
            }
            Self::Polish => {
                let _ = s.downloads.extra_installed.get();
                let text_engine_ready = s.available().text_engine;
                let local_status = s.local_status(None);
                s.prefs.with(|p| polish_current_label(p, local_status, text_engine_ready))
            }
        }
    }
    fn options(self, s: Studio) -> Result<Vec<String>, String> {
        match self {
            Self::Interpret(field) => Ok(field.options(s)),
            Self::CueTone => Ok(crate::cues::tone_options()),
            Self::CueHold => Ok(crate::cues::HOLD
                .map(|(_, label)| label.to_owned())
                .to_vec()),
            Self::PolishTemplate => Ok(s
                .prefs
                .with_untracked(|p| p.polish_templates.items.iter().map(|t| t.label()).collect())),
            Self::Ignored(apps, _) => Ok(apps.get_untracked()),
            Self::PolishTiming => Ok(Self::TIMING.map(str::to_owned).to_vec()),
            Self::FilterMask => Ok(vec!["星号遮挡（***）".into(), "自定义替换词".into()]),
            Self::MicHold => Ok(application::MicHold::ALL
                .map(|v| v.label().to_owned())
                .to_vec()),
            Self::ScreenText => Ok(s.prefs.with(|p| {
                let mut opts = vec![crate::ocr::LABEL.to_owned()];
                if p.execution != crate::application::ExecutionMode::Local {
                    opts.extend(p.ocr_plugins().map(|c| c.label));
                }
                opts
            })),
            Self::Microphone | Self::CaptionSource | Self::Font => {
                unreachable!("系统设备和字体由后台加载")
            }
            Self::HistoryType => Ok(HISTORY_TYPES.map(str::to_owned).to_vec()),
            Self::ObsScene => Ok(s.broadcast.scenes.get()),
            Self::HistoryStatus => Ok(HISTORY_STATUS.map(str::to_owned).to_vec()),
            #[cfg(windows)]
            Self::Probe(..) => Ok(crate::pointer::SECONDS.map(|v| format!("{v} 秒")).to_vec()),
            Self::Run => Ok(s.tools.labels()),
            Self::Setup(_) => Ok(SpeechModel::ALL
                .into_iter()
                .map(|m| packs::Pack::Speech(m).manifest().name.clone())
                .collect()),
            Self::BenchScene => Ok(crate::engine::bench::SCENES
                .map(|v| v.1.to_owned())
                .to_vec()),
            Self::Anchor => Ok(ANCHORS.map(String::from).to_vec()),
            Self::Motion | Self::Fade => Ok(CURVES.map(String::from).to_vec()),
            Self::SourceLanguage(_) | Self::TargetLanguage(_) => {
                unreachable!("语种菜单保留语言代码")
            }
            Self::ClickCount => Ok((gestures::MIN_MOUSE_RAPID_CLICK_COUNT
                ..=gestures::MAX_MOUSE_RAPID_CLICK_COUNT)
                .map(|n| format!("连击 {n} 次"))
                .collect()),
            Self::GestureMode => Ok(gestures::MODES.map(String::from).to_vec()),
            #[cfg(windows)]
            Self::ImeScheme => Ok(crate::ime_panel::PINYIN_SCHEMES
                .iter()
                .map(|o| o.label.to_owned())
                .collect()),
            #[cfg(windows)]
            Self::ImePageSize => Ok(crate::ime_panel::PAGE_SIZES
                .iter()
                .map(|n| format!("{n} 个"))
                .collect()),
            #[cfg(windows)]
            Self::ImeRanking => Ok(crate::ime_panel::RANKING_MODES
                .iter()
                .map(|(_, l)| (*l).to_owned())
                .collect()),
            Self::UiLocale => Ok(crate::settings_ext::UI_LOCALES
                .iter()
                .map(|(code, _)| crate::settings_ext::locale_display_label(code))
                .collect()),
            Self::Reasoning => Ok(services::Thinking::LEVELS
                .map(|v| v.label().into())
                .to_vec()),
            Self::Template(tab) => Ok(s.prefs.with_untracked(|p| {
                let c = &p.assistant.templates[tab];
                (0..c.items.len()).map(|i| c.label(i)).collect()
            })),
            Self::DefaultModel => Ok(s
                .prefs
                .with_untracked(|p| p.services.iter().map(|svc| p.service_display_title(svc)).collect())),
            Self::Usage(task) => Ok(self.options_with_keys(s)?.0),
            Self::Compare(_) => {
                let usage = s.prefs.with_untracked(|p| p.comparison.usage());
                let mut entries: Vec<String> = Vec::new();
                let mut push_unique = |label: String| {
                    if !entries.iter().any(|existing| existing == &label) {
                        entries.push(label);
                    }
                };
                s.prefs.with(|p| {
                    for label in local_asr(s, usage) {
                        push_unique(label);
                    }
                    if !s.cloud_only() {
                        for extra in packs::installed_extra_packs() {
                            if extra.kind() == packs::ExtraPackKind::Asr
                                && extra.mode(p) != crate::application::LocalModelMode::Off
                                && (extra.supports_scene(Recognition::Dictation)
                                    || extra.supports_scene(Recognition::File))
                            {
                                push_unique(extra.display_name());
                            }
                        }
                    }
                    // 合并提供实时与文件两类 ASR 模型，允许录音与上传文件对比跨模式混测（对齐主分支）。
                    for u in [Recognition::Dictation, Recognition::File] {
                        for m in p.offered_local_builtin_asr_models(u) {
                            push_unique(m.label.clone());
                        }
                        for m in p.offered_cloud_asr_models(u) {
                            push_unique(m.label.clone());
                        }
                        for c in p.custom_asr_choices(u) {
                            push_unique(c.label);
                        }
                        for m in p.plugin_choices(Some(u)) {
                            push_unique(m.label);
                        }
                    }
                });
                entries.insert(0, "不选择模型".into());
                Ok(entries)
            }
            Self::Asr(usage) => Ok(s.prefs.with(|p| {
                // 字幕生成与文稿对齐（Page::Captions）仅列出支持逐字时间戳的模型；当前已选若不支持仍保留显示。
                let require_word_timing =
                    usage == Recognition::File && s.page.get() == Page::Captions;
                let current_label = require_word_timing.then(|| p.asr_label(usage));
                let local_enabled = !s.cloud_only();
                let available = s.available();
                let mut list: Vec<String> = SpeechModel::ALL
                    .into_iter()
                    .filter(|&m| {
                        local_enabled
                            && available.has(m)
                            && (!require_word_timing
                                || packs::Pack::Speech(m).manifest().word_timing())
                    })
                    .map(|m| m.title(usage).to_owned())
                    .chain(
                        packs::installed_extra_packs()
                            .into_iter()
                            .filter(|extra| {
                                local_enabled
                                    && extra.kind() == packs::ExtraPackKind::Asr
                                    && extra.mode(p) != crate::application::LocalModelMode::Off
                                    && extra.supports_scene(usage)
                                    && (!require_word_timing || extra.manifest.word_timing())
                            })
                            .map(|extra| extra.display_name()),
                    )
                    .chain(
                        p.offered_local_builtin_asr_models(usage)
                            .into_iter()
                            .filter(|m| !require_word_timing || m.supports_alignment_timestamps)
                            .map(|m| m.label.clone()),
                    )
                    .chain(
                        p.offered_cloud_asr_models(usage)
                            .into_iter()
                            .filter(|m| !require_word_timing || m.supports_alignment_timestamps)
                            .map(|m| m.label.clone()),
                    )
                    .chain(
                        p.custom_asr_choices(usage)
                            .into_iter()
                            .filter(|c| !require_word_timing || c.supports_alignment_timestamps)
                            .map(|c| c.label),
                    )
                    .chain(
                        p.plugin_choices(Some(usage))
                            .filter(|m| !require_word_timing || m.supports_alignment_timestamps)
                            .map(|m| m.label),
                    )
                    .collect();
                if let Some(cur) = current_label
                    && !cur.is_empty()
                    && !list.iter().any(|item| item == &cur)
                {
                    list.insert(0, cur);
                }
                list
            })),
            Self::SubtitleModel => Ok(self.options_with_keys(s)?.0),
            Self::Polish => Ok(self.options_with_keys(s)?.0),
        }
    }

    fn current_service_key(self, s: Studio) -> Option<ServiceKey> {
        match self {
            Self::DefaultModel => {
                s.prefs.with(|p| p.default_service().map(ServiceKey::from_service))
            }
            Self::Polish => s.prefs.with(|p| {
                if p.selection
                    .routes
                    .get(services::DICTATION_POLISH)
                    .map(String::as_str)
                    == Some(services::FOLLOW)
                {
                    return None;
                }
                p.dictation_service().map(ServiceKey::from_service)
            }),
            Self::Usage(task) => s.prefs.with(|p| {
                if p.route(task) == Some(services::FOLLOW) {
                    return None;
                }
                if task == engine::Task::Translate && p.dedicated_translation_for(false).is_some() {
                    return None;
                }
                p.uses_service(task)
                    .then(|| p.service(task).map(ServiceKey::from_service))
                    .flatten()
            }),
            Self::SubtitleModel => s.prefs.with(|p| {
                if !p.cloud_captions() || p.dedicated_translation_for(true).is_some() {
                    return None;
                }
                let route = p.caption_route()?;
                if route == services::FOLLOW {
                    return None;
                }
                p.resolve_service(route).map(ServiceKey::from_service)
            }),
            _ => None,
        }
    }

    fn options_with_keys(self, s: Studio) -> Result<(Vec<String>, Vec<Option<ServiceKey>>), String> {
        match self {
            Self::DefaultModel => Ok(s.prefs.with_untracked(|p| {
                let mut labels = Vec::with_capacity(p.services.len());
                let mut keys = Vec::with_capacity(p.services.len());
                for svc in &p.services {
                    labels.push(p.service_display_title(svc));
                    keys.push(Some(ServiceKey::from_service(svc)));
                }
                (labels, keys)
            })),
            Self::Polish => Self::Usage(engine::Task::Polish).options_with_keys(s),
            Self::Usage(task) => {
                let locals = local_options(s, task);
                let mut labels = Vec::new();
                let mut keys = Vec::new();
                for item in locals {
                    labels.push(item);
                    keys.push(None);
                }
                if s.prefs
                    .with_untracked(|p| p.execution == ExecutionMode::Local)
                {
                    return Ok((labels, keys));
                }
                let exclude_acp = matches!(task, engine::Task::Optimize);
                if !exclude_acp
                    || s.prefs.with(|p| {
                        p.default_service()
                            .is_none_or(|svc| !svc.endpoint.starts_with("acp:"))
                    })
                {
                    labels.insert(0, services::FOLLOW.into());
                    keys.insert(0, None);
                }
                s.prefs.with(|p| {
                    for svc in p
                        .services
                        .iter()
                        .filter(|svc| !exclude_acp || !svc.endpoint.starts_with("acp:"))
                    {
                        labels.push(p.service_display_title(svc));
                        keys.push(Some(ServiceKey::from_service(svc)));
                    }
                    if task == engine::Task::Translate {
                        for m in engine::cloud::translations().filter(|m| p.offers_translation(*m))
                        {
                            labels.push(m.label.to_owned());
                            keys.push(None);
                        }
                        for m in p.plugin_choices(None) {
                            labels.push(m.label);
                            keys.push(None);
                        }
                    }
                });
                Ok((labels, keys))
            }
            Self::SubtitleModel => {
                let locals = local_options(s, engine::Task::Translate);
                let mut labels = Vec::new();
                let mut keys = Vec::new();
                for item in locals {
                    labels.push(item);
                    keys.push(None);
                }
                if s.prefs
                    .with_untracked(|p| p.execution == ExecutionMode::Local)
                {
                    return Ok((labels, keys));
                }
                if s.prefs.with(|p| {
                    p.default_service()
                        .is_none_or(|svc| !svc.endpoint.starts_with("acp:"))
                }) {
                    labels.insert(0, services::FOLLOW.into());
                    keys.insert(0, None);
                }
                s.prefs.with(|p| {
                    for svc in p
                        .services
                        .iter()
                        .filter(|svc| !svc.endpoint.starts_with("acp:"))
                    {
                        labels.push(p.service_display_title(svc));
                        keys.push(Some(ServiceKey::from_service(svc)));
                    }
                    for m in engine::cloud::translations().filter(|m| p.offers_translation(*m)) {
                        labels.push(m.label.to_owned());
                        keys.push(None);
                    }
                    for m in p.plugin_choices(None) {
                        labels.push(m.label);
                        keys.push(None);
                    }
                });
                Ok((labels, keys))
            }
            _ => {
                let items = self.options(s)?;
                let keys = vec![None; items.len()];
                Ok((items, keys))
            }
        }
    }
    fn choose(
        self,
        s: Studio,
        index: usize,
        entries: Signal<Vec<String>>,
        service_keys: Stored<Vec<Option<ServiceKey>>>,
        devices: Stored<Vec<engine::Device>>,
    ) {
        match self {
            Self::Interpret(field) => field.choose(s, index, devices),
            Self::ScreenText => {
                if index == 0 {
                    s.prefs.update(|p| p.ocr_model.clear());
                    s.spawn_app(async move {
                        match nsh_core::element::blocking(crate::ocr::verify).await {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => {
                                let _ = s.message.try_set(e);
                            }
                            Err(e) => {
                                let _ = s.message.try_set(e.to_string());
                            }
                        }
                    });
                } else {
                    let chosen = entries.with_untracked(|items| items.get(index).cloned());
                    if let Some(label) = chosen {
                        let pending = s.prefs.with_untracked(|p| {
                            let choice = p.ocr_plugins().find(|c| c.label == label)?;
                            let approval_key = choice.ocr_approval_key();
                            let needs_confirm = !p
                                .ocr_approved_providers
                                .iter()
                                .any(|id| id == &approval_key);
                            Some((choice.id, approval_key, choice.label, needs_confirm))
                        });
                        if let Some((id, provider, lbl, needs_confirm)) = pending {
                            if needs_confirm {
                                s.pending_ocr_switch.set(Some((id, provider, lbl)));
                                s.modal.set(Some(OCR_CONFIRM_DIALOG));
                            } else {
                                s.prefs.update(|p| p.ocr_model = id);
                            }
                        }
                    }
                }
            }
            Self::Microphone | Self::CaptionSource => devices.with(|items| {
                let choice = &items[index];
                match choice.check_choice(items) {
                    Ok(()) => s
                        .prefs
                        .update(|p| choice.apply(p, self == Self::CaptionSource)),
                    Err(e) => s.message.set(e),
                }
            }),
            Self::CueTone => crate::cues::apply_simple_tone(s, index),
            Self::CueHold => s
                .prefs
                .update(|p| p.cues.minutes = crate::cues::HOLD[index].0),
            Self::MicHold => s
                .prefs
                .update(|p| p.mic_hold = application::MicHold::ALL[index]),
            Self::Ignored(_, error) => {
                entries.with_untracked(|v| crate::intent_panel::add(s, error, &v[index]))
            }
            Self::PolishTemplate => s.prefs.update(|p| p.polish_templates.active = index),
            Self::PolishTiming => {
                reveal();
                s.prefs.update(|p| {
                    if index == 0 {
                        p.polish_min_chars = 0
                    } else if p.polish_min_chars == 0 {
                        p.polish_min_chars = application::Preferences::DEFAULT_POLISH_MIN;
                    }
                });
            }
            Self::FilterMask => {
                reveal();
                s.prefs.update(|p| {
                    p.subtitle_filter.mask_mode = if index == 1 { "custom" } else { "stars" }.into();
                });
            }
            Self::Motion => s.prefs.update(|p| p.style.motion_curve = index),
            Self::Fade => s.prefs.update(|p| p.style.fade_curve = index),
            Self::HistoryType => s.history_kind.set(index),
            Self::HistoryStatus => s.history_status.set(index),
            Self::ObsScene => s.broadcast.scene.set(index),
            Self::Setup(model) => model.set(SpeechModel::ALL[index]),
            #[cfg(windows)]
            Self::Probe(duration, _) => duration.set(index),
            Self::BenchScene => s.tools.bench[1].scene.set(index),
            Self::Run => {
                let picked = entries.with_untracked(|items| items[index].clone());
                if s.tools.labels().contains(&picked) {
                    s.tools.selected.set(picked);
                }
            }
            Self::Anchor => s.prefs.update(|p| p.style.position = index),
            Self::Font => s
                .prefs
                .update(|p| p.style.font = entries.with_untracked(|items| items[index].clone())),
            Self::SourceLanguage(_) | Self::TargetLanguage(_) => unreachable!("语种使用代码提交"),
            Self::ClickCount => s.prefs.update(|p| {
                p.mouse_gesture.count = index as u8 + gestures::MIN_MOUSE_RAPID_CLICK_COUNT
            }),
            Self::GestureMode => s.prefs.update(|p| p.mouse_gesture.direct = index == 1),
            #[cfg(windows)]
            Self::ImeScheme => {
                let option = &crate::ime_panel::PINYIN_SCHEMES[index];
                s.prefs.update(|p| {
                    p.ime.schema_id = "rime_ice".into();
                    p.ime.shuangpin_scheme = option.shuangpin.map(str::to_owned);
                });
            }
            #[cfg(windows)]
            Self::ImePageSize => {
                let size = crate::ime_panel::PAGE_SIZES[index];
                s.prefs.update(|p| p.ime.page_size = size);
            }
            #[cfg(windows)]
            Self::ImeRanking => {
                let mode = crate::ime_panel::RANKING_MODES[index].0;
                s.prefs.update(|p| p.ime.ranking_mode = mode.into());
            }
            Self::UiLocale => {
                let code = crate::settings_ext::UI_LOCALES[index].0;
                s.prefs.update(|p| p.ui_locale = code.into());
            }
            Self::Reasoning => s
                .prefs
                .update(|p| p.assistant.reasoning = services::Thinking::LEVELS[index]),
            Self::Template(tab) => s
                .prefs
                .update(|p| p.assistant.templates[tab].active = index),
            Self::SubtitleModel => {
                let picked = entries.with_untracked(|v| v[index].clone());
                let picked_key = service_keys.with(|keys| keys.get(index).cloned().flatten());
                s.update_models(|p| {
                    if picked == services::FOLLOW {
                        p.selection.shared_translation = false;
                        p.selection.caption_model = None;
                        p.selection.extra_local_polish.remove("字幕翻译");
                        p.selection.caption_route = Some(services::FOLLOW.to_owned());
                        return;
                    }
                    if let Some(svc) = picked_key
                        .as_ref()
                        .and_then(|key| key.find(&p.services))
                        .filter(|v| !v.endpoint.starts_with("acp:"))
                    {
                        let svc_id = svc.id.clone();
                        p.selection.shared_translation = false;
                        p.selection.caption_model = None;
                        p.selection.extra_local_polish.remove("字幕翻译");
                        p.selection.caption_route = Some(svc_id);
                        return;
                    }
                    let plugin_id = p
                        .plugin_choices(None)
                        .find(|m| m.label == picked)
                        .map(|m| m.id);
                    if let Some(id) = plugin_id {
                        p.selection.shared_translation = false;
                        p.selection.caption_model = None;
                        p.selection.extra_local_polish.remove("字幕翻译");
                        p.selection.caption_route = Some(id);
                        return;
                    }
                    let dedicated_id = engine::cloud::translations()
                        .find(|m| m.label == picked && p.offers_translation(*m))
                        .map(|m| m.id.to_owned());
                    if let Some(id) = dedicated_id {
                        p.selection.shared_translation = false;
                        p.selection.caption_model = None;
                        p.selection.extra_local_polish.remove("字幕翻译");
                        p.selection.caption_route = Some(id);
                        return;
                    }
                    if let Some(model) = Polish::ALL.into_iter().find(|m| m.label() == picked) {
                        p.selection.shared_translation = false;
                        p.selection.caption_route = None;
                        p.selection.extra_local_polish.remove("字幕翻译");
                        p.selection.caption_model = Some(model);
                        return;
                    }
                    if let Some(extra) = packs::installed_extra_packs().into_iter().find(|e| {
                        e.kind() == packs::ExtraPackKind::Polish && e.display_name() == picked
                    }) {
                        p.selection.shared_translation = false;
                        p.selection.caption_route = None;
                        p.selection.caption_model = None;
                        p.selection
                            .extra_local_polish
                            .insert("字幕翻译".into(), extra.manifest.id);
                    }
                });
            }
            Self::Polish | Self::DefaultModel | Self::Usage(_) => {
                let picked_key = service_keys.with(|keys| keys.get(index).cloned().flatten());
                if matches!(
                    self,
                    Self::DefaultModel | Self::Polish | Self::Usage(engine::Task::Ask)
                ) {
                    let notice = s.prefs.with_untracked(|p| {
                        let selected_label = entries.with_untracked(|list| list[index].clone());
                        let chosen_service = picked_key
                            .as_ref()
                            .and_then(|key| key.find(&p.services));
                        match self {
                            Self::DefaultModel => {
                                let svc = chosen_service?;
                                let prev = p.default_service().map(|v| v.id.as_str());
                                if prev == Some(svc.id.as_str()) {
                                    return None;
                                }
                                let mut candidate = p.clone();
                                candidate
                                    .selection
                                    .routes
                                    .insert(self.title().to_owned(), svc.id.clone());
                                let dict_affected = p.polish
                                    && p.selection
                                        .routes
                                        .get(services::DICTATION_POLISH)
                                        .map(String::as_str)
                                        == Some(services::FOLLOW)
                                    && candidate.dictation_service() != p.dictation_service();
                                let needs_ctx = p.context_enabled()
                                    && dict_affected
                                    && !p.context_online_notice_dismissed;
                                let needs_vision = p.active_ask_vision_authorized()
                                    && candidate.service(engine::Task::Ask).is_some_and(|target| {
                                        p.service(engine::Task::Ask) != Some(target)
                                            && candidate.ask_capabilities_for(target).vision
                                            && !candidate.has_vision_consent_for(target)
                                            && !p.assistant.screen_vision_notice_dismissed
                                    });
                                if !needs_ctx && !needs_vision {
                                    let needs_ask_text = p.context_enabled()
                                        && !p.context_online_notice_dismissed
                                        && candidate.service(engine::Task::Ask).is_some_and(|target| {
                                            p.service(engine::Task::Ask) != Some(target)
                                                && !candidate.ask_capabilities_for(target).vision
                                        });
                                    if needs_ask_text {
                                        return Some(
                                            crate::context_panel::PendingScreenNotice::AssistantTextSwitch {
                                                route_key: self.title().to_owned(),
                                                route_value: svc.id.clone(),
                                                model_label: p.service_display_title(svc),
                                            },
                                        );
                                    }
                                    return None;
                                }
                                Some(crate::context_panel::PendingScreenNotice::UsageDefaultModelSwitch {
                                    service_id: svc.id.clone(),
                                    model_label: p.service_display_title(svc),
                                    both: needs_ctx && needs_vision,
                                    vision_only: !needs_ctx && needs_vision,
                                })
                            }
                            Self::Polish => {
                                if !p.context_enabled() || p.context_online_notice_dismissed {
                                    return None;
                                }
                                let (route_value, target_label) = if let Some(svc) = chosen_service {
                                    if p.dictation_service().is_some_and(|cur| cur.id == svc.id) {
                                        return None;
                                    }
                                    (Some(svc.id.clone()), p.service_display_title(svc))
                                } else if selected_label == services::FOLLOW {
                                    let def = p.default_service()?;
                                    if p.dictation_service().is_some_and(|cur| cur.id == def.id) {
                                        return None;
                                    }
                                    (Some(services::FOLLOW.to_owned()), p.service_display_title(def))
                                } else {
                                    return None;
                                };
                                Some(crate::context_panel::PendingScreenNotice::DictationModelSwitch {
                                    route_value,
                                    model_label: target_label,
                                })
                            }
                            Self::Usage(engine::Task::Ask) => {
                                let route_val = if let Some(svc) = chosen_service {
                                    svc.id.clone()
                                } else if selected_label == services::FOLLOW {
                                    services::FOLLOW.to_owned()
                                } else {
                                    return None;
                                };
                                let mut candidate = p.clone();
                                candidate
                                    .selection
                                    .routes
                                    .insert(self.title().to_owned(), route_val.clone());
                                let target = candidate.service(engine::Task::Ask)?;
                                if p.service(engine::Task::Ask) == Some(target) {
                                    return None;
                                }
                                if candidate.ask_capabilities_for(target).vision {
                                    if p.active_ask_vision_authorized()
                                        && !candidate.has_vision_consent_for(target)
                                        && !p.assistant.screen_vision_notice_dismissed
                                    {
                                        return Some(
                                            crate::context_panel::PendingScreenNotice::AssistantVisionSwitch {
                                                route_key: self.title().to_owned(),
                                                route_value: route_val,
                                                model_label: candidate.service_display_title(target),
                                            },
                                        );
                                    }
                                    return None;
                                }
                                if !p.context_enabled() || p.context_online_notice_dismissed {
                                    return None;
                                }
                                Some(crate::context_panel::PendingScreenNotice::AssistantTextSwitch {
                                    route_key: self.title().to_owned(),
                                    route_value: route_val,
                                    model_label: candidate.service_display_title(target),
                                })
                            }
                            _ => None,
                        }
                    });
                    if let Some(pending) = notice {
                        s.pending_screen_notice.set(Some(pending));
                        s.modal.set(Some(crate::context_panel::NOTICE));
                        return;
                    }
                }
                let keep_vision_on_dismissed = s.prefs.with_untracked(|p| {
                    matches!(self, Self::DefaultModel | Self::Usage(engine::Task::Ask))
                        && p.active_ask_vision_authorized()
                        && p.assistant.screen_vision_notice_dismissed
                });
                s.update_models(|p| {
                    let key = if self == Self::Polish {
                        services::DICTATION_POLISH
                    } else {
                        self.title()
                    };
                    if self == Self::Usage(engine::Task::Translate)
                        && p.selection.shared_translation
                    {
                        // 修改助手「翻译输入」前先物化旧版共享字幕翻译路由（含云端/本地/ACP回退本地），防止连带篡改实时字幕翻译模型。
                        if p.selection.caption_route.as_deref().is_none_or(str::is_empty)
                            && p.selection.caption_model.is_none()
                        {
                            if let Some(r) = p.caption_route().map(str::to_owned) {
                                p.selection.caption_route = Some(r);
                            } else if p.selection.extra_local_polish_for("字幕翻译").is_none() {
                                if let Some(extra) = p
                                    .extra_local_polish_for(Some(engine::Task::Translate))
                                    .map(str::to_owned)
                                {
                                    p.selection.extra_local_polish.insert("字幕翻译".into(), extra);
                                } else {
                                    p.selection.caption_model = Some(p.subtitle_model());
                                }
                            }
                        }
                        p.selection.shared_translation = false;
                    }
                    let chosen_service_id = picked_key
                        .as_ref()
                        .and_then(|skey| skey.find(&p.services))
                        .map(|svc| svc.id.clone());
                    let chosen_plugin_id = (chosen_service_id.is_none()
                        && self == Self::Usage(engine::Task::Translate))
                    .then(|| {
                        p.plugin_choices(None)
                            .find(|m| entries.with_untracked(|v| m.label == v[index]))
                            .map(|m| m.id)
                    })
                    .flatten();
                    let chosen_dedicated_id = (chosen_service_id.is_none()
                        && chosen_plugin_id.is_none()
                        && self == Self::Usage(engine::Task::Translate))
                    .then(|| {
                        engine::cloud::translations()
                            .find(|m| {
                                entries.with_untracked(|v| m.label == v[index])
                                    && p.offers_translation(*m)
                            })
                            .map(|m| m.id)
                    })
                    .flatten();
                    if let Some(svc_id) = chosen_service_id {
                        p.selection.routes.insert(key.to_owned(), svc_id);
                        p.selection.extra_local_polish.remove(key);
                    } else if let Some(plugin_id) = chosen_plugin_id {
                        p.selection.routes.insert(key.into(), plugin_id);
                        p.selection.extra_local_polish.remove(key);
                        return;
                    } else if let Some(dedicated_id) = chosen_dedicated_id {
                        p.selection.routes.insert(key.into(), dedicated_id.into());
                        p.selection.extra_local_polish.remove(key);
                        return;
                    } else if entries.with_untracked(|list| list[index] == services::FOLLOW) {
                        p.selection
                            .routes
                            .insert(key.to_owned(), services::FOLLOW.to_owned());
                        p.selection.extra_local_polish.remove(key);
                    } else if let Some(model) = Polish::ALL
                        .into_iter()
                        .find(|m| entries.with_untracked(|items| items[index] == m.label()))
                    {
                        p.selection.routes.remove(key);
                        p.selection.extra_local_polish.remove(key);
                        if self == Self::Polish {
                            p.selection.local_polish = model;
                        } else if let Self::Usage(task) = self {
                            p.selection
                                .assistant_models
                                .insert(task.usage().into(), model);
                        }
                    } else if let Some(extra) = packs::installed_extra_packs().into_iter().find(|e| {
                        e.kind() == packs::ExtraPackKind::Polish
                            && entries.with_untracked(|items| items[index] == e.display_name())
                    }) {
                        p.selection.routes.remove(key);
                        p.selection
                            .extra_local_polish
                            .insert(key.to_owned(), extra.manifest.id);
                    }
                    if keep_vision_on_dismissed
                        && let Some(ask_svc) = p.service(engine::Task::Ask).cloned()
                        && p.ask_capabilities_for(&ask_svc).vision
                    {
                        p.grant_vision_consent(&ask_svc, true);
                        p.assistant.screen_vision_enabled = true;
                    }
                })
            }
            Self::Compare(i) => s.prefs.update(|p| {
                let usage = p.comparison.usage();
                let name = entries.with_untracked(|v| v[index].clone());
                let next_val = if index == 0 || name == "不选择模型" {
                    None
                } else if let Some(m) = SpeechModel::ALL
                    .into_iter()
                    .find(|m| m.title(usage) == name)
                {
                    Some(m.key().to_owned())
                } else if let Some(extra) = packs::installed_extra_packs().into_iter().find(|e| {
                    e.kind() == packs::ExtraPackKind::Asr && e.display_name() == name
                }) {
                    Some(extra.manifest.id)
                } else if let Some(m) = engine::cloud::by_label(&name).filter(|m| {
                    p.offers_asr(m, Recognition::Dictation) || p.offers_asr(m, Recognition::File)
                }) {
                    Some(m.id.clone())
                } else if let Some(c) = p
                    .custom_asr_choices(Recognition::Dictation)
                    .into_iter()
                    .chain(p.custom_asr_choices(Recognition::File))
                    .chain(p.plugin_choices(Some(Recognition::Dictation)))
                    .chain(p.plugin_choices(Some(Recognition::File)))
                    .find(|c| c.label == name)
                {
                    Some(c.id)
                } else {
                    return;
                };
                if let Some(slot) = p.comparison.slots.get_mut(i) {
                    *slot = next_val;
                }
            }),
            Self::Asr(usage) => s.prefs.update(|p| {
                let name = entries.with_untracked(|list| list[index].clone());
                if let Some(model) = SpeechModel::ALL
                    .into_iter()
                    .find(|m| m.title(usage) == name)
                {
                    p.select_local_asr(usage, model);
                } else if let Some(extra) = packs::installed_extra_packs().into_iter().find(|e| {
                    e.kind() == packs::ExtraPackKind::Asr && e.display_name() == name
                }) {
                    p.select_extra_local_asr(usage, extra.manifest.id);
                } else if let Some(m) =
                    engine::cloud::by_label(&name).filter(|m| p.offers_asr(m, usage))
                {
                    p.selection.extra_local_asr.remove(&usage);
                    p.selection.online_asr.insert(usage, m.id.clone());
                } else if let Some(c) = p
                    .custom_asr_choices(usage)
                    .into_iter()
                    .find(|c| c.label == name)
                {
                    p.selection.extra_local_asr.remove(&usage);
                    p.selection.online_asr.insert(usage, c.id);
                } else {
                    let plugin = p.plugin_choices(Some(usage)).find(|m| m.label == name);
                    if let Some(m) = plugin {
                        p.selection.extra_local_asr.remove(&usage);
                        p.selection.online_asr.insert(usage, m.id);
                    }
                }
            }),
        }
    }
}

pub const OCR_CONFIRM_DIALOG: (Page, usize) = (Page::Models, 103);

pub fn ocr_confirm_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || {
        s.pending_ocr_switch.set(None);
        s.modal.set(None);
    };
    let (model_id, provider_id, label) = s
        .pending_ocr_switch
        .get_untracked()
        .unwrap_or_default();
    let mid = stored(model_id);
    let pid = stored(provider_id);
    let cancel_ref = element_ref();
    let did_focus = stored(false);
    view()
        .child(
            view().px(px(20.)).py(px(16.)).child(
                line(
                    format!(
                        "选择“{label}”后，场景感知会把当前窗口截图发送给该第三方供应商进行识别。确认后才会保存选择并发送截图。"
                    ),
                    13.5,
                    t.subtle,
                )
                .line_height(nsh_core::LineHeight::Multiple(1.6)),
            ),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    secondary("取消", close)
                        .h(px(26.))
                        .element_ref(&cancel_ref)
                        .on_layout(move |_: &Bounds<Points>| {
                            if !did_focus.replace(true) {
                                cancel_ref.focus();
                            }
                        }),
                )
                .child(
                    button("确认并使用", true, move || {
                        let chosen_id = mid.get();
                        let chosen_provider = pid.get();
                        s.prefs.update(|p| {
                            p.ocr_model = chosen_id;
                            if !chosen_provider.is_empty()
                                && !p.ocr_approved_providers.iter().any(|x| x == &chosen_provider)
                            {
                                p.ocr_approved_providers.push(chosen_provider);
                            }
                        });
                        close();
                    })
                    .h(px(26.)),
                ),
        )
}

pub fn dropdown(s: Studio, kind: Picker) -> View {
    selector(s, kind, false)
}

/// 全方位字幕 AI 优化入口与弹出面板：统一命名「AI 优化」（不暴露云端后缀），支持勾选单项或全选优化、
/// 面板内切换优化模型、波形时间轴贴合（含可选多模态波形图复核）与上下文双语翻译。
pub fn optimize(s: Studio) -> View {
    let t = theme();
    let kind = Picker::Usage(engine::Task::Optimize);
    let shown = signal(false);
    let model_list_open = signal(false);
    let entries = signal(Vec::<String>::new());
    let service_keys = stored(Vec::<Option<ServiceKey>>::new());
    let devices = stored(Vec::<engine::Device>::new());
    let close = move || {
        shown.set(false);
        model_list_open.set(false);
    };
    let optimizing = move || s.is_optimizing();
    let disabled = move || {
        !optimizing()
            && (s.busy.get().is_some()
                || s.file_busy.get() == Some(Page::Captions)
                || s.captions.track.with(Vec::is_empty))
    };

    let trigger = action("AI 优化", move || {
        if optimizing() {
            s.cancel_optimization();
            return;
        }
        if disabled() {
            return;
        }
        let next = !shown.get_untracked();
        if next {
            if let Ok((list, keys)) = kind.options_with_keys(s) {
                service_keys.replace(keys);
                entries.set(list);
            }
            model_list_open.set(false);
        }
        shown.set(next);
    })
    .h(px(28.))
    .px(px(9.))
    .gap(px(5.))
    .rounded(px(6.))
    .border_1()
    .border_color(move || {
        if optimizing() {
            rgb(blend(t.bg, t.err, 36))
        } else {
            rgb(t.soft_border)
        }
    })
    .bg(move || {
        if optimizing() {
            rgb(blend(t.bg, t.err, 14))
        } else {
            rgb(t.soft)
        }
    })
    .disabled(disabled)
    .child(dynamic(move || {
        if optimizing() {
            glyph(CLOSE, t.err, 13.).into_element()
        } else {
            glyph(icon_path(Page::Assistant), t.accent, 13.5).into_element()
        }
    }))
    .child(
        text(move || {
            let label = if optimizing() {
                "取消优化"
            } else {
                "AI 优化"
            };
            crate::i18n::t(label).into_owned()
        })
        .font_family(FONT)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || rgb(if optimizing() { t.err } else { t.accent })),
    )
    .child(when(
        move || !optimizing(),
        move || {
            view()
                .transition_transform()
                .duration(duration(FAST))
                .rotate(move || deg(if shown.get() { 180. } else { 0. }))
                .child(glyph(DOWN, t.accent, 11.5))
        },
    ))
    .tooltip(tooltip_box(dynamic(move || {
        let msg = if optimizing() {
            let st = s.status.get();
            if st.is_empty() {
                "点击取消当前 AI 优化".to_owned()
            } else {
                format!("{st}（点击取消）")
            }
        } else {
            "打开 AI 字幕优化面板（校对断句、波形贴合、双语翻译等）".to_owned()
        };
        line(msg, 12., t.fg)
    })));

    crate::timeline::menu(s, shown, trigger, false, 396., move || {
        let t = theme();
        let timed = s.timed_subtitles();
        let is_cloud = move || s.prefs.with(|p| p.uses_service(engine::Task::Optimize));

        fn item_card(
            t: Theme,
            title: &'static str,
            desc: &'static str,
            badge: Option<&'static str>,
            enabled: impl Fn() -> bool + Copy + 'static,
            checked: impl Fn() -> bool + Copy + 'static,
            on_toggle: impl Fn() + 'static,
            extra: Option<AnyElement>,
        ) -> View {
            let active = move || enabled() && checked();
            let box_mark = view()
                .w(px(15.))
                .h(px(15.))
                .mt(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(move || rgb(if active() { t.accent } else { t.edge }))
                .bg(move || {
                    if active() {
                        rgb(t.accent)
                    } else {
                        t.surface_bg()
                    }
                })
                .items_center()
                .justify_center()
                .flex_none()
                .child(when(active, move || glyph(CHECK, on_accent(), 10.5)));
            view()
                .rounded(px(8.))
                .border_1()
                .border_color(move || {
                    if active() {
                        rgb(t.soft_border)
                    } else {
                        rgba(0)
                    }
                })
                .bg(move || {
                    if active() {
                        rgb(t.soft)
                    } else {
                        rgb(t.subpanel)
                    }
                })
                .opacity(move || if enabled() { 1.0_f32 } else { 0.5_f32 })
                .px(px(10.))
                .py(px(8.))
                .gap(px(8.))
                .child(
                    action(title, move || {
                        if enabled() {
                            on_toggle();
                        }
                    })
                    .disabled(move || !enabled())
                    .w_full()
                    .p(px(0.))
                    .items_start()
                    .justify_start()
                    .gap(px(8.))
                    .hover(|v| v.bg(rgba(0)))
                    .child(box_mark)
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        line(title, 12.5, t.fg).font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(dynamic(move || {
                                        if !enabled() {
                                            view()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(t.surface_bg())
                                                .child(line("需云端模型", 10.5, t.subtle))
                                        } else if let Some(b) = badge {
                                            view()
                                                .px(px(5.))
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(t.surface_bg())
                                                .child(line(b, 10.5, t.accent))
                                        } else {
                                            view()
                                        }
                                    })),
                            )
                            .child(line(desc, 11.5, t.subtle)),
                    ),
                )
                .when_some(extra, |v, ext| v.child(ext))
        }

        let undo_hint = if cfg!(target_os = "macos") {
            "⌘Z"
        } else {
            "Ctrl+Z"
        };

        view()
            .p(px(10.))
            .gap(px(10.))
            // 顶部标题与全选
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(line("AI 字幕优化", 13.5, t.fg).font_weight(FontWeight::SEMIBOLD))
                            .when(timed, |v| {
                                v.child(
                                    view()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(t.subpanel))
                                        .child(line("逐字时间戳驱动", 10.5, t.subtle)),
                                )
                            }),
                    )
                    .child(
                        action("全选所有项", move || {
                            let cloud = is_cloud();
                            let all_on = s
                                .optimize_plan
                                .with_untracked(|p| p.all_selected_for(cloud));
                            s.optimize_plan.update(|p| p.set_all_for(!all_on, cloud));
                        })
                        .h(px(24.))
                        .px(px(6.))
                        .child(
                            text(move || {
                                let cloud = is_cloud();
                                let lbl = if s.optimize_plan.with(|p| p.all_selected_for(cloud)) {
                                    "取消全选"
                                } else {
                                    "全选所有项"
                                };
                                crate::i18n::t(lbl).into_owned()
                            })
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.accent))
                            .font_weight(FontWeight::MEDIUM),
                        ),
                    ),
            )
            // 紧凑模型切换栏与思考深度（内联展开，不触发嵌套浮层冲突或整栏重绘）
            .child(
                view()
                    .rounded(px(8.))
                    .bg(rgb(t.subpanel))
                    .overflow_hidden()
                    .child(
                        action("选择优化模型", move || {
                            if let Ok((list, keys)) = kind.options_with_keys(s) {
                                service_keys.replace(keys);
                                entries.set(list);
                            }
                            model_list_open.update(|v| *v = !*v);
                        })
                        .w_full()
                        .h(px(32.))
                        .px(px(10.))
                        .justify_between()
                        .child(line("优化模型", 12., t.subtle))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(4.))
                                .min_w(px(0.))
                                .child(
                                    text(move || kind.current(s))
                                        .font_family(FONT)
                                        .text_size(px(12.))
                                        .text_color(rgb(t.fg))
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate(),
                                )
                                .child(
                                    view()
                                        .transition_transform()
                                        .duration(duration(FAST))
                                        .rotate(move || {
                                            deg(if model_list_open.get() { 180. } else { 0. })
                                        })
                                        .child(glyph(DOWN, t.subtle, 11.5)),
                                ),
                        ),
                    )
                    .child(when(
                        move || model_list_open.get(),
                        move || {
                            let cur = kind.current(s);
                            let cur_key = kind.current_service_key(s);
                            let list = entries.get();
                            scroll()
                                .max_h(px(140.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .p(px(4.))
                                .children(list.into_iter().enumerate().map(move |(idx, label)| {
                                    let active = match service_keys
                                        .with(|keys| keys.get(idx).cloned().flatten())
                                    {
                                        Some(key) => cur_key.as_ref() == Some(&key),
                                        None => cur_key.is_none() && label == cur,
                                    };
                                    action(&label, move || {
                                        kind.choose(s, idx, entries, service_keys, devices);
                                        model_list_open.set(false);
                                    })
                                    .w_full()
                                    .h(px(28.))
                                    .px(px(8.))
                                    .rounded(px(5.))
                                    .justify_between()
                                    .when(active, |v| v.bg(t.surface_bg()))
                                    .child(
                                        raw_line(label, 12., if active { t.accent } else { t.fg })
                                            .when(active, |v| v.font_weight(FontWeight::MEDIUM))
                                            .truncate()
                                            .flex_1(),
                                    )
                                    .when(active, |v| v.child(glyph(CHECK, t.accent, 12.)))
                                }))
                        },
                    ))
                    .child(when(
                        move || s.prefs.with(|p| p.uses_service(engine::Task::Optimize)),
                        move || {
                            view()
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .h(px(32.))
                                .px(px(10.))
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(line("思考深度", 12., t.subtle))
                                .child(view().flex_row().items_center().gap(px(4.)).children(
                                    [
                                        services::Thinking::Off,
                                        services::Thinking::Low,
                                        services::Thinking::Medium,
                                        services::Thinking::High,
                                    ]
                                    .into_iter()
                                    .map(move |level| {
                                        let is_on = move || {
                                            s.optimize_plan.with(|p| p.thinking == level)
                                        };
                                        action(level.label(), move || {
                                            s.optimize_plan.update(|p| p.thinking = level);
                                        })
                                        .h(px(22.))
                                        .px(px(8.))
                                        .rounded(px(5.))
                                        .border_1()
                                        .border_color(move || {
                                            if is_on() {
                                                rgb(t.accent)
                                            } else {
                                                rgb(t.edge)
                                            }
                                        })
                                        .bg(move || {
                                            if is_on() {
                                                t.surface_bg()
                                            } else {
                                                rgba(0)
                                            }
                                        })
                                        .child(
                                            text(move || crate::i18n::t(level.label()).into_owned())
                                                .font_family(FONT)
                                                .text_size(px(11.))
                                                .text_color(move || {
                                                    rgb(if is_on() { t.accent } else { t.subtle })
                                                }),
                                        )
                                    }),
                                ))
                        },
                    )),
            )
            // 6 项可勾选优化模块（外层 scroll 与各卡片保持挂载，切换任意选项零闪烁、零跳滚）
            .child(
                scroll()
                    .max_h(px(330.))
                    .gap(px(6.))
                    .child(item_card(
                        t,
                        "智能断句与错字校对",
                        "结合热词词库与逐字时间戳修正同音错字并按语义断句",
                        Some("推荐"),
                        move || true,
                        move || s.optimize_plan.with(|p| p.proofread),
                        move || s.optimize_plan.update(|p| p.proofread = !p.proofread),
                        None,
                    ))
                    .child(item_card(
                        t,
                        "时间轴精修（波形贴合）",
                        "基于 20ms 波形能量起止点贴合字幕边界，消除早出与尾音拖尾",
                        Some("20ms 精度"),
                        move || true,
                        move || s.optimize_plan.with(|p| p.timeline),
                        move || s.optimize_plan.update(|p| p.timeline = !p.timeline),
                        Some(
                            when(
                                move || s.optimize_plan.with(|p| p.timeline),
                                move || {
                                    view()
                                        .pt(px(7.))
                                        .pl(px(23.))
                                        .border_t_1()
                                        .border_color(rgb(t.line))
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .opacity(move || if is_cloud() { 1.0_f32 } else { 0.5_f32 })
                                        .child(
                                            line(
                                                "附带波形概览图辅助模型判断（多模态）",
                                                11.5,
                                                t.muted,
                                            )
                                            .flex_1(),
                                        )
                                        .child(
                                            switch(
                                                "波形图辅助",
                                                move || {
                                                    is_cloud()
                                                        && s.optimize_plan
                                                            .with(|p| p.vision_check)
                                                },
                                                move || {
                                                    if is_cloud() {
                                                        s.optimize_plan.update(|p| {
                                                            p.vision_check = !p.vision_check
                                                        })
                                                    }
                                                },
                                            )
                                            .disabled(move || !is_cloud()),
                                        )
                                },
                            )
                            .into_element(),
                        ),
                    ))
                    .child(item_card(
                        t,
                        "字幕翻译（支持双语）",
                        "结合上下文逐句翻译，保持与原时间轴精准对齐",
                        None,
                        is_cloud,
                        move || s.optimize_plan.with(|p| p.translate),
                        move || s.optimize_plan.update(|p| p.translate = !p.translate),
                        Some(
                            when(
                                move || is_cloud() && s.optimize_plan.with(|p| p.translate),
                                move || {
                                    view()
                                        .pt(px(7.))
                                        .pl(px(23.))
                                        .border_t_1()
                                        .border_color(rgb(t.line))
                                        .gap(px(6.))
                                        .child(
                                            view().flex_row().flex_wrap().gap(px(4.)).children(
                                                crate::engine::OPTIMIZE_TARGET_LANGS.iter().map(
                                                    move |&(code, lbl)| {
                                                        let is_on = move || {
                                                            s.optimize_plan
                                                                .with(|p| p.target_lang == code)
                                                        };
                                                        action(lbl, move || {
                                                            s.optimize_plan.update(|p| {
                                                                p.target_lang = code.to_owned();
                                                            });
                                                        })
                                                        .h(px(24.))
                                                        .px(px(8.))
                                                        .rounded(px(5.))
                                                        .border_1()
                                                        .border_color(move || {
                                                            if is_on() {
                                                                rgb(t.accent)
                                                            } else {
                                                                rgb(t.edge)
                                                            }
                                                        })
                                                        .bg(move || {
                                                            if is_on() {
                                                                t.surface_bg()
                                                            } else {
                                                                rgba(0)
                                                            }
                                                        })
                                                        .child(
                                                            text(move || {
                                                                crate::i18n::t(lbl).into_owned()
                                                            })
                                                            .font_family(FONT)
                                                            .text_size(px(11.5))
                                                            .text_color(move || {
                                                                rgb(if is_on() {
                                                                    t.accent
                                                                } else {
                                                                    t.muted
                                                                })
                                                            }),
                                                        )
                                                    },
                                                ),
                                            ),
                                        )
                                        .child(
                                            view().flex_row().flex_wrap().gap(px(4.)).children(
                                                [
                                                    crate::engine::BilingualLayout::OriginalTop,
                                                    crate::engine::BilingualLayout::TranslationTop,
                                                    crate::engine::BilingualLayout::TranslationOnly,
                                                ]
                                                .into_iter()
                                                .map(move |layout| {
                                                    let is_on = move || {
                                                        s.optimize_plan
                                                            .with(|p| p.bilingual == layout)
                                                    };
                                                    action(layout.label(), move || {
                                                        s.optimize_plan
                                                            .update(|p| p.bilingual = layout);
                                                    })
                                                    .h(px(24.))
                                                    .px(px(7.))
                                                    .rounded(px(5.))
                                                    .border_1()
                                                    .border_color(move || {
                                                        if is_on() {
                                                            rgb(t.accent)
                                                        } else {
                                                            rgb(t.edge)
                                                        }
                                                    })
                                                    .bg(move || {
                                                        if is_on() {
                                                            t.surface_bg()
                                                        } else {
                                                            rgba(0)
                                                        }
                                                    })
                                                    .child(
                                                        text(move || {
                                                            crate::i18n::t(layout.label())
                                                                .into_owned()
                                                        })
                                                        .font_family(FONT)
                                                        .text_size(px(11.))
                                                        .text_color(move || {
                                                            rgb(if is_on() {
                                                                t.accent
                                                            } else {
                                                                t.subtle
                                                            })
                                                        }),
                                                    )
                                                }),
                                            ),
                                        )
                                },
                            )
                            .into_element(),
                        ),
                    ))
                    .child(item_card(
                        t,
                        "去除语气词与口语顺滑",
                        "清理「嗯、啊、那个」及结巴重复，完整保留原话信息",
                        None,
                        is_cloud,
                        move || s.optimize_plan.with(|p| p.fillers),
                        move || s.optimize_plan.update(|p| p.fillers = !p.fillers),
                        None,
                    ))
                    .child(item_card(
                        t,
                        "节奏与时长规范",
                        "自动补足过短一闪而过字幕（<0.8s）并弥合极小闪烁间隙",
                        None,
                        move || true,
                        move || s.optimize_plan.with(|p| p.pacing),
                        move || s.optimize_plan.update(|p| p.pacing = !p.pacing),
                        None,
                    ))
                    .child(item_card(
                        t,
                        "标点与排版规范",
                        "去除行尾句号逗号（保留？！），规范中英文空格与大小写",
                        None,
                        is_cloud,
                        move || s.optimize_plan.with(|p| p.punctuation),
                        move || s.optimize_plan.update(|p| p.punctuation = !p.punctuation),
                        None,
                    )),
            )
            // 底部执行栏
            .child(
                view()
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        text(move || {
                            let count = s
                                .optimize_plan
                                .with(|p| p.selected_count_for(is_cloud()));
                            if count == 0 {
                                crate::i18n::t("请至少选择一项").into_owned()
                            } else {
                                format!("已选 {count} 项 · 支持 {undo_hint} 撤销")
                            }
                        })
                        .font_family(FONT)
                        .text_size(px(11.5))
                        .text_color(rgb(t.subtle)),
                    )
                    .child(
                        button("开始优化", true, move || {
                            let chosen = s
                                .optimize_plan
                                .get_untracked()
                                .for_model(is_cloud());
                            close();
                            s.optimize_with_plan(chosen);
                        })
                        .h(px(30.))
                        .px(px(14.))
                        .disabled(move || {
                            s.optimize_plan
                                .with(|p| p.selected_count_for(is_cloud()) == 0)
                        }),
                    ),
            )
    })
}
fn selector(s: Studio, kind: Picker, toolbar: bool) -> View {
    let name = match kind {
        Picker::ObsScene if s.page.get_untracked() == Page::Assistant => "目标场景",
        Picker::Microphone
            if s.page.get_untracked() == Page::Settings
                && s.layout.get_untracked() == Layout::Pro =>
        {
            "输入设备"
        }
        Picker::Interpret(Field::Model) if s.page.get_untracked() == Page::Models => "同声传译",
        Picker::Asr(usage) if s.page.get_untracked() == Page::Models => usage.title(),
        Picker::Usage(engine::Task::Optimize) if s.page.get_untracked() == Page::Captions => {
            "AI 优化模型"
        }
        Picker::Polish if s.page.get_untracked() == Page::Models => services::DICTATION_POLISH,
        Picker::Polish if s.layout.get_untracked() == Layout::Pro => "智能模型",
        Picker::Usage(engine::Task::Translate) if s.page.get_untracked() == Page::Models => "翻译",
        Picker::Usage(task) if s.page.get_untracked() == Page::Assistant => {
            if task == engine::Task::Translate {
                "翻译模型"
            } else {
                "智能模型"
            }
        }
        _ => kind.title(),
    };
    let plugin_category = move |name: &str| {
        s.prefs.with(|p| match kind {
            Picker::Asr(usage) => p
                .custom_asr_choices(usage)
                .into_iter()
                .find(|m| m.label == name)
                .or_else(|| p.plugin_choices(Some(usage)).find(|m| m.label == name))
                .map(|m| m.category),
            Picker::Compare(_) => p
                .custom_asr_choices(Recognition::Dictation)
                .into_iter()
                .chain(p.custom_asr_choices(Recognition::File))
                .find(|m| m.label == name)
                .or_else(|| {
                    p.plugin_choices(Some(Recognition::Dictation))
                        .chain(p.plugin_choices(Some(Recognition::File)))
                        .find(|m| m.label == name)
                })
                .map(|m| m.category),
            Picker::Usage(engine::Task::Translate) | Picker::SubtitleModel => p
                .plugin_choices(None)
                .find(|m| m.label == name)
                .map(|m| m.category),
            _ => None,
        })
    };
    // 每次打开菜单时一次性缓存已安装扩展模型包元数据（(display_name, id, kind, is_file_asr)），避免悬浮/按键/筛选在 UI 线程重复扫盘。
    let extra_packs_cache = stored(Vec::<(String, String, packs::ExtraPackKind, bool)>::new());
    let category = move |v: &str| {
        if let Picker::Asr(usage) = kind {
            if let Some(m) = engine::cloud::by_label(v) {
                return if m.category == "file" { 2 } else { 1 };
            }
            if let Some(category) = plugin_category(v) {
                return if category == "file" { 2 } else { 1 };
            }
            if let Some(is_file) = extra_packs_cache.with(|list| {
                list.iter()
                    .find(|(name, _, k, _)| *k == packs::ExtraPackKind::Asr && name == v)
                    .map(|(_, _, _, f)| *f)
            }) {
                return if is_file { 2 } else { 1 };
            }
            if usage.uses_file_audio() && v != SpeechModel::Paraformer.title(usage) {
                return 2;
            }
        } else if matches!(kind, Picker::Compare(_)) {
            if v == "不选择模型" {
                return 0;
            }
            if let Some(m) = engine::cloud::by_label(v) {
                return if m.category == "file" { 2 } else { 1 };
            }
            if let Some(category) = plugin_category(v) {
                return if category == "file" { 2 } else { 1 };
            }
            if let Some(is_file) = extra_packs_cache.with(|list| {
                list.iter()
                    .find(|(name, _, k, _)| *k == packs::ExtraPackKind::Asr && name == v)
                    .map(|(_, _, _, f)| *f)
            }) {
                return if is_file { 2 } else { 1 };
            }
        }
        1
    };
    let screen_text = kind == Picker::ScreenText;
    let inline = matches!(
        kind,
        Picker::Template(_) | Picker::PolishTemplate | Picker::ClickCount | Picker::CueTone
    );
    let compare = matches!(kind, Picker::Compare(_));
    let standalone = compare
        || (matches!(kind, Picker::UiLocale | Picker::Microphone)
            && s.modal.get_untracked() == Some(crate::onboarding::DIALOG))
        || matches!(
            kind,
            Picker::HistoryType | Picker::HistoryStatus | Picker::Run | Picker::Ignored(..)
        );
    let model = matches!(
        kind,
        Picker::Asr(_)
            | Picker::Compare(_)
            | Picker::Polish
            | Picker::SubtitleModel
            | Picker::DefaultModel
            | Picker::Usage(_)
            | Picker::Interpret(Field::Model)
    );
    let (enter_ms, leave_ms) = if model { (220., 170.) } else { (150., 115.) };
    let t = theme();
    let anchor = element_ref();
    let selected = computed(move || kind.current(s));
    let entries = signal(Vec::<String>::new());
    let entry_service_keys = stored(Vec::<Option<ServiceKey>>::new());
    let opened = signal(false);
    let devices = stored(Vec::<engine::Device>::new());
    let interpreter_ids = stored(Vec::<String>::new());
    let languages = stored(Vec::<Option<&'static str>>::new());
    if !s.preview {
        if let Some(dev_kind) = DeviceListKind::from_picker(kind) {
            warm_devices(s, dev_kind);
        } else if kind == Picker::Font {
            warm_fonts(s);
        }
    }
    let disabled = move || {
        #[cfg(windows)]
        if matches!(kind, Picker::Probe(_, active) if active.get()) {
            return true;
        }
        kind.paused(s)
            || picker_busy_locked(
                kind,
                s.busy.get(),
                s.interpreting.active.get() || s.interpreting.starting.get(),
            )
            || kind == Picker::Anchor && s.prefs.with(|p| p.broadcast.mode != 0)
            || kind == Picker::ObsScene && !s.broadcast.can_select()
            || kind == Picker::CueHold && !s.prefs.with(|p| p.cues.hold)
    };
    let place = signal(None::<Position>);
    let query = signal(String::new());
    let filter = signal(0usize);
    let provider = signal(0usize);
    let translation = matches!(
        kind,
        Picker::Usage(engine::Task::Translate) | Picker::SubtitleModel
    );
    let show_mode_ui = shows_asr_mode_ui(kind);
    // 每次打开时冻结来源、底层模型 ID 和行号。排序只改变可见顺序，提交仍使用 options 生成的原始索引。
    let sources = stored(Vec::<crate::model_sources::Source>::new());
    let source_ids = stored(Vec::<usize>::new());
    let entry_model_ids = stored(Vec::<String>::new());
    let source_name = move |i: usize| sources.with(|rows| rows[i].name.clone());
    let candidates = computed(move || {
        let query = query.get();
        entries.with(|items| {
            if !model {
                return matches(kind, items, &query);
            }
            let needle = query.trim().to_lowercase();
            let mut ids = items
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let source = source_ids.with(|ids| ids[i]);
                    let src_name = source_name(source);
                    let src_tr = crate::i18n::t(&src_name);
                    let v_tr = crate::i18n::t(v);
                    let raw_id = entry_model_ids
                        .with(|mids| mids.get(i).cloned().unwrap_or_default());
                    ((!show_mode_ui || filter.get() == 0 || filter.get() == category(v))
                        && (src_name.to_lowercase().contains(&needle)
                            || src_tr.to_lowercase().contains(&needle)
                            || v.to_lowercase().contains(&needle)
                            || v_tr.to_lowercase().contains(&needle)
                            || raw_id.to_lowercase().contains(&needle)))
                    .then_some(i)
                })
                .collect::<Vec<_>>();
            source_ids.with(|srcs| {
                sources.with(|rows| {
                    ids.sort_by_key(|&id| {
                        let s_idx = srcs[id];
                        let is_default = rows.get(s_idx).is_some_and(|r| r.tab == usize::MAX);
                        (usize::from(!is_default), s_idx)
                    });
                });
            });
            ids
        })
    });
    let count = move |i: usize| {
        candidates
            .get()
            .into_iter()
            .filter(|&id| i == 0 || source_ids.with(|ids| ids[id] == i))
            .collect::<Vec<_>>()
    };
    let visible = computed(move || count(provider.get()));
    let selectable = move |i: usize| languages.with(|codes| !matches!(codes.get(i), Some(None)));
    let enabled = computed(move || {
        visible
            .get()
            .into_iter()
            .filter(|&i| selectable(i))
            .collect::<Vec<_>>()
    });
    let searchable = computed(move || {
        kind == Picker::Font
            || matches!(kind, Picker::Interpret(Field::Target) | Picker::Ignored(..))
            || matches!(kind, Picker::Microphone | Picker::CaptionSource)
                && entries.with(|items| {
                    items.len() > 5 + if kind == Picker::CaptionSource { 2 } else { 1 }
                })
    });
    let pending = signal(None::<usize>);
    let chosen = move |i: usize, items: &[String], current: &str| match kind {
        Picker::PolishTemplate => s.prefs.with(|p| p.polish_templates.active == i),
        Picker::Template(tab) => s.prefs.with(|p| p.assistant.templates[tab].active == i),
        Picker::DefaultModel | Picker::Polish | Picker::Usage(_) | Picker::SubtitleModel => {
            if let Some(key) = entry_service_keys.with(|keys| keys.get(i).cloned().flatten()) {
                kind.current_service_key(s).as_ref() == Some(&key)
            } else {
                kind.current_service_key(s).is_none() && items[i] == current
            }
        }
        _ => items[i] == current,
    };
    let cursor = computed(move || {
        let ids = visible.get();
        let current = selected.get();
        pending.get().filter(|i| ids.contains(i)).or_else(|| {
            entries.with(|items| ids.iter().find(|&&i| chosen(i, items, &current)).copied())
        })
    });
    let show_with_keys = move |items: Vec<String>, keys: Vec<Option<ServiceKey>>| {
        pending.set(None);
        filter.set(0);
        provider.set(0);
        entry_service_keys.replace(keys.clone());
        if model {
            let asr_usage = match kind {
                Picker::Asr(u) => Some(u),
                Picker::Compare(_) => Some(s.prefs.with_untracked(|p| p.comparison.usage())),
                _ => None,
            };
            let cached_extras: Vec<(String, String, packs::ExtraPackKind, bool)> =
                packs::installed_extra_packs()
                    .into_iter()
                    .map(|e| {
                        let k = e.kind();
                        let is_file = e.is_file_asr(asr_usage);
                        (e.display_name(), e.manifest.id, k, is_file)
                    })
                    .collect();
            let (rows, ids, raw_ids) = s.prefs.with_untracked(|p| {
                let rows = crate::model_sources::picker_sources(p);
                let index = |tab| rows.iter().rposition(|src| src.tab == tab).unwrap_or(0);
                let by_key = |key: &str| rows.iter().position(|src| src.key == key).unwrap_or(0);
                let resolve_choice_source = |m: &engine::cloud::Choice| -> usize {
                    if let Some((ext_id, _)) = &m.extension {
                        let plugin_key = format!("plugin:{ext_id}");
                        if let Some(pos) = rows.iter().position(|src| src.key == plugin_key) {
                            return pos;
                        }
                    }
                    if let Some(cred) = &m.credential_provider
                        && let Some(pos) = rows.iter().position(|src| src.key == *cred)
                    {
                        return pos;
                    }
                    rows.iter()
                        .position(|src| src.key == m.provider)
                        .unwrap_or_else(|| index(crate::plugins::TAB))
                };
                let pairs: Vec<(usize, String)> = items
                    .iter()
                    .enumerate()
                    .map(|(entry_idx, name)| {
                        let v = name.as_str();
                        if let Some(svc) = keys
                            .get(entry_idx)
                            .and_then(|k| k.as_ref())
                            .and_then(|k| k.find(&p.services))
                        {
                            let mid = format!("{} {}", svc.id, svc.model);
                            if svc.endpoint.starts_with("plugin:") {
                                return (
                                    svc.provider_id
                                        .as_deref()
                                        .and_then(|k| rows.iter().position(|src| src.key == k))
                                        .unwrap_or_else(|| index(crate::plugins::TAB)),
                                    mid,
                                );
                            }
                            let src_idx = svc
                                .provider_id
                                .as_deref()
                                .and_then(|k| rows.iter().position(|src| src.key == k))
                                .unwrap_or_else(|| index(crate::model_sources::OTHER_TAB));
                            return (src_idx, mid);
                        }
                        if let Some(choice) = match kind {
                            Picker::Asr(usage) => {
                                p.plugin_choices(Some(usage)).find(|m| m.label == v)
                            }
                            Picker::Compare(_) => p
                                .plugin_choices(Some(Recognition::Dictation))
                                .chain(p.plugin_choices(Some(Recognition::File)))
                                .find(|m| m.label == v),
                            Picker::Usage(engine::Task::Translate) | Picker::SubtitleModel => {
                                p.plugin_choices(None).find(|m| m.label == v)
                            }
                            _ => None,
                        } {
                            return (
                                resolve_choice_source(&choice),
                                format!("{} {}", choice.id, choice.model),
                            );
                        }
                        if let Some(choice) = match kind {
                            Picker::Asr(u) => p
                                .custom_asr_choices(u)
                                .into_iter()
                                .find(|m| m.label == *v),
                            Picker::Compare(_) => p
                                .custom_asr_choices(Recognition::Dictation)
                                .into_iter()
                                .chain(p.custom_asr_choices(Recognition::File))
                                .find(|m| m.label == *v),
                            _ => None,
                        } {
                            let src_key = choice
                                .config_provider
                                .as_deref()
                                .unwrap_or(&choice.provider);
                            return (
                                by_key(src_key),
                                format!("{} {}", choice.id, choice.model),
                            );
                        }
                        if matches!(kind, Picker::Asr(_) | Picker::Compare(_))
                            && let Some(m) = engine::cloud::by_label(v)
                        {
                            if m.provider_id == "apple-speech"
                                || m.id == engine::cloud::APPLE_SPEECH_MODEL_ID
                            {
                                return (index(1), m.id.clone());
                            }
                            return (by_key(&m.provider_id), m.id.clone());
                        }
                        if translation
                            && let Some(m) = engine::cloud::translations().find(|m| m.label == v)
                        {
                            return (by_key(m.provider), m.id.to_owned());
                        }
                        if let Some(m) = p.interpreters().find(|m| m.label == *v) {
                            return (resolve_choice_source(&m), format!("{} {}", m.id, m.model));
                        }
                        if v == services::FOLLOW || v == "不选择模型" {
                            return (index(usize::MAX), "default".to_owned());
                        }
                        if let Some(svc) = p.services.iter().find(|svc| svc.title() == v) {
                            let mid = format!("{} {}", svc.id, svc.model);
                            if svc.endpoint.starts_with("plugin:") {
                                return (
                                    svc.provider_id
                                        .as_deref()
                                        .and_then(|k| rows.iter().position(|src| src.key == k))
                                        .unwrap_or_else(|| index(crate::plugins::TAB)),
                                    mid,
                                );
                            }
                            let src_idx = svc
                                .provider_id
                                .as_deref()
                                .and_then(|k| rows.iter().position(|src| src.key == k))
                                .unwrap_or_else(|| index(crate::model_sources::OTHER_TAB));
                            return (src_idx, mid);
                        }
                        let local_id = crate::packs::Pack::ALL
                            .into_iter()
                            .find(|pk| {
                                matches!(pk, crate::packs::Pack::Speech(m) if {
                                    [Recognition::Dictation, Recognition::Captions, Recognition::File]
                                        .iter()
                                        .any(|u| m.title(*u) == v)
                                }) || matches!(pk, crate::packs::Pack::Text(m) if m.label() == v)
                            })
                            .map(|pk| pk.manifest().id.clone())
                            .or_else(|| {
                                cached_extras
                                    .iter()
                                    .find(|(name, _, _, _)| name == v)
                                    .map(|(_, id, _, _)| id.clone())
                            })
                            .unwrap_or_default();
                        (index(1), local_id)
                    })
                    .collect();
                let (ids, raw_ids): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
                (rows, ids, raw_ids)
            });
            extra_packs_cache.replace(cached_extras);
            sources.replace(rows);
            source_ids.replace(ids);
            entry_model_ids.replace(raw_ids);
        }
        entries.set(items);
        query.set(String::new());
        opened.set(true);
    };
    let show = move |items: Vec<String>| {
        let len = items.len();
        show_with_keys(items, vec![None; len]);
    };
    let device_labels = move |items: &[engine::Device]| -> Vec<String> {
        items
            .iter()
            .map(|d| {
                if matches!(kind, Picker::Interpret(Field::Output | Field::Monitor))
                    && matches!(d, engine::Device::Output(name) if name.is_empty())
                {
                    "系统默认输出".into()
                } else if matches!(kind, Picker::Interpret(_)) {
                    Field::device_label(d)
                } else {
                    device_label(d, kind == Picker::CaptionSource)
                }
            })
            .collect()
    };
    let show_devices = move |items: Vec<engine::Device>| {
        let labels = device_labels(&items);
        devices.replace(items);
        show(labels)
    };
    let refresh_open_devices = move |items: Vec<engine::Device>| {
        if devices.with(|cur| *cur == items) {
            return;
        }
        let labels = device_labels(&items);
        devices.replace(items);
        entries.set(labels);
    };
    let open = move || {
        if disabled() || opened.get_untracked() {
            return;
        }
        match kind {
            Picker::SourceLanguage(page) | Picker::TargetLanguage(page) => {
                let mut codes = s
                    .prefs
                    .with_untracked(|p| p.translation_targets(page == Page::Captions));
                if matches!(kind, Picker::SourceLanguage(_)) {
                    codes.insert(0, "auto")
                }
                let mut items = codes
                    .iter()
                    .map(|code| crate::templates::language_name(code).to_owned())
                    .collect::<Vec<_>>();
                let mut keys = codes.into_iter().map(Some).collect::<Vec<_>>();
                let current = selected.get_untracked();
                if !items.contains(&current) {
                    items.insert(0, current);
                    keys.insert(0, None);
                }
                languages.replace(keys);
                show(items)
            }
            Picker::Interpret(Field::Model) => {
                let (ids, labels) = s.prefs.with_untracked(|p| {
                    p.interpreters().map(|m| (m.id, m.label)).unzip()
                });
                interpreter_ids.replace(ids);
                show(labels)
            }
            Picker::CaptionSource
            | Picker::Microphone
            | Picker::Interpret(Field::Input | Field::Output | Field::Monitor) => {
                let dev_kind = DeviceListKind::from_picker(kind).expect("device picker");
                #[cfg(windows)]
                if s.preview {
                    let input = kind == Picker::Interpret(Field::Input);
                    let output = matches!(kind, Picker::Interpret(Field::Monitor | Field::Output));
                    let mut list = screenshot::devices()
                        .into_iter()
                        .map(engine::Device::Input)
                        .collect::<Vec<_>>();
                    if kind == Picker::CaptionSource {
                        list.insert(1, engine::Device::Output(String::new()));
                        list.push(engine::Device::Output("测试扬声器".into()));
                    }
                    if input {
                        list.insert(1, engine::Device::Output(String::new()));
                    }
                    if output {
                        list = vec![
                            engine::Device::Output(String::new()),
                            engine::Device::Output("测试耳机".into()),
                        ]
                    }
                    show_devices(list);
                    return;
                }
                let initial = cached_devices(dev_kind)
                    .unwrap_or_else(|| s.prefs.with_untracked(|p| dev_kind.fallback(p, kind)));
                show_devices(initial);
                spawn(async move {
                    let result = nsh_core::element::blocking(move || dev_kind.load_blocking()).await;
                    if let Ok(Ok(items)) = result {
                        store_devices(dev_kind, items.clone());
                        if opened.try_get() == Some(true) && !disabled() {
                            refresh_open_devices(items);
                        }
                    } else if let Ok(Err(e)) = result
                        && opened.try_get() == Some(true)
                        && cached_devices(dev_kind).is_none()
                    {
                        s.message.set(e);
                    }
                });
            }
            Picker::Font => {
                if s.preview {
                    show(application::COMMON_FONTS.map(String::from).to_vec());
                    return;
                }
                let with_current = move |mut items: Vec<String>| {
                    let current = selected.get_untracked();
                    if !items.contains(&current) {
                        items.insert(0, current);
                    }
                    items
                };
                if let Some(items) = cached_fonts() {
                    show(with_current(items));
                    return;
                }
                show(with_current(application::COMMON_FONTS.map(String::from).to_vec()));
                spawn(async move {
                    if let Ok(items) = nsh_core::element::blocking(system_fonts).await {
                        store_fonts(items.clone());
                        if opened.try_get() == Some(true) {
                            entries.set(with_current(items));
                        }
                    }
                });
            }
            _ => match kind.options_with_keys(s) {
                Ok((items, keys)) => show_with_keys(items, keys),
                Err(e) => s.message.set(e),
            },
        }
    };
    let close = move || opened.set(false);
    let choose = move |i: usize| {
        if !disabled() {
            if let Picker::SourceLanguage(page) | Picker::TargetLanguage(page) = kind {
                let Some(code) = languages.with(|v| v[i]) else {
                    return;
                };
                s.prefs.update(|p| {
                    let pair = if page == Page::Captions {
                        &mut p.caption_languages
                    } else {
                        &mut p.assistant.languages
                    };
                    if matches!(kind, Picker::SourceLanguage(_)) {
                        pair.source = code.into()
                    } else {
                        pair.target = code.into()
                    }
                });
            } else if kind == Picker::Interpret(Field::Model) {
                let id = interpreter_ids.with(|ids| ids[i].clone());
                if s.prefs
                    .with_untracked(|p| p.interpreters().any(|m| m.id == id))
                {
                    s.prefs.update(|p| p.interpret.model = id)
                } else {
                    s.message.set("插件已变化，请重新选择模型".into())
                }
            } else {
                kind.choose(s, i, entries, entry_service_keys, devices);
            }
        }
    };
    let commit = move |i: usize| {
        choose(i);
        close();
        anchor.focus();
    };
    let submit = move || {
        if !opened.get_untracked() {
            return;
        }
        if let Some(id) = cursor
            .get_untracked()
            .or_else(|| enabled.get_untracked().first().copied())
            .filter(|&id| selectable(id))
        {
            commit(id)
        }
    };
    let toggle = move || {
        if opened.get_untracked() {
            close()
        } else {
            open()
        }
    };
    let advance = move |forward: bool| {
        if !opened.get_untracked() {
            open();
            return;
        }
        let ids = enabled.get_untracked();
        if let Some(next) = next_option(&ids, cursor.get_untracked(), forward) {
            if matches!(
                kind,
                Picker::SourceLanguage(_)
                    | Picker::TargetLanguage(_)
                    | Picker::Interpret(Field::Target)
            ) {
                choose(next)
            } else {
                // 设备、模型、润色时机等选项会触发额外操作，确认后再应用。
                pending.set(Some(next))
            }
        }
    };
    let size_menu = move || {
        let viewport = window();
        let height = viewport.height.0;
        let search = searchable.get();
        let font = format!("13px {FONT}");
        let natural = entries.with(|items| {
            items
                .iter()
                .map(|v| {
                    let display = if kind == Picker::UiLocale {
                        std::borrow::Cow::Borrowed(label(v))
                    } else {
                        crate::i18n::t(label(v))
                    };
                    measure_text(&font, &display).0.ceil() + 48.
                })
                .fold(0., f32::max)
        });
        spawn(async move {
            if let Some(m) = anchor.measure().await {
                if opened.try_get() != Some(true) {
                    return;
                }
                let (up, limit) = position(
                    m.page.y.0,
                    m.page.y.0 + m.frame.size.height.0,
                    height,
                    search,
                    model,
                );
                let width = dropdown_width(natural, m.frame.size.width.0, viewport.width.0, model);
                place.try_set(Some(Position { width, limit, up }));
            }
        });
    };
    effect(move || {
        if opened.get() {
            size_menu()
        } else if place.get_untracked().is_some() {
            let ms = duration(leave_ms);
            spawn(async move {
                timer(std::time::Duration::from_millis(ms as u64)).await;
                if opened.try_get() == Some(false) {
                    place.try_set(None);
                }
            });
        }
    });
    effect(move || {
        if opened.get()
            && ((!s.preview && desk::window_state().is_some_and(|w| !w.focused)) || disabled())
        {
            close()
        }
    });
    let trigger = action(name, toggle)
        .disabled(disabled)
        .element_ref(&anchor)
        .role(AccessibilityRole::Combobox)
        .accessibility_state(move || AccessibilityState {
            expanded: Some(opened.get()),
            has_popup: true,
            ..Default::default()
        })
        .on_key_down(move |e: &KeyEvent| match e.key.as_ref() {
            "ArrowDown" | "ArrowUp" if !opened.get_untracked() => open(),
            _ => {}
        })
        .on_layout(move |_: &Bounds<Points>| {
            if opened.get_untracked() {
                size_menu()
            }
        })
        .justify_start()
        .gap(px(6.))
        .px(px(8.))
        .min_w(px(0.))
        .max_w(relative(0.68))
        .overflow_hidden()
        .border_1()
        .bg(move || -> AdaptiveColor {
            if opened.get() || standalone {
                t.surface_bg().into()
            } else {
                rgba(0).into()
            }
        })
        .border_color(move || -> AdaptiveColor {
            if opened.get() {
                rgb(t.edge).into()
            } else if standalone {
                rgb(t.line).into()
            } else {
                rgba(0).into()
            }
        })
        .hover(move |v| v.bg(t.surface_bg()).border_color(rgb(t.line)))
        .when(!toolbar, |v| {
            v.child(
                view()
                    .flex_row()
                    .items_center()
                    .min_w(px(0.))
                    .flex_shrink(1.)
                    .overflow_hidden()
                    .when(screen_text, |v| {
                        v.child(
                            view().flex_none().mr(px(6.)).child(dynamic(move || {
                                let id = selected.with(|name| {
                                    if name != crate::ocr::LABEL
                                        && let Some(c) = s
                                            .prefs
                                            .with(|p| p.ocr_plugins().find(|c| &c.label == name))
                                    {
                                        return c.credential_provider.unwrap_or(c.provider);
                                    }
                                    "local".to_owned()
                                });
                                crate::provider::brand(&id, 15.)
                            })),
                        )
                    })
                    .when(model, |v| {
                        v.child(dynamic(move || {
                            let brand_id = selected.with(|name| {
                                if name.is_empty()
                                    || name == services::FOLLOW
                                    || name == "不选择模型"
                                    || name == "请选择模型"
                                {
                                    return None;
                                }
                                if matches!(kind, Picker::Asr(_) | Picker::Compare(_))
                                    && let Some(m) = engine::cloud::by_label(name)
                                {
                                    if m.provider_id == "apple-speech"
                                        || m.id == engine::cloud::APPLE_SPEECH_MODEL_ID
                                    {
                                        return Some("local".to_owned());
                                    }
                                    return Some(m.provider_id.clone());
                                }
                                if translation
                                    && let Some(m) =
                                        engine::cloud::translations().find(|m| name == m.label)
                                {
                                    return Some(m.provider.to_owned());
                                }
                                if kind == Picker::Interpret(Field::Model)
                                    && let Some(choice) = s
                                        .prefs
                                        .with(|p| p.interpreters().find(|m| &m.label == name))
                                {
                                    return Some(
                                        choice.credential_provider.unwrap_or(choice.provider),
                                    );
                                }
                                if let Some(choice) = s.prefs.with(|p| match kind {
                                    Picker::Asr(u) => p
                                        .custom_asr_choices(u)
                                        .into_iter()
                                        .find(|m| &m.label == name)
                                        .or_else(|| {
                                            p.plugin_choices(Some(u)).find(|m| &m.label == name)
                                        }),
                                    Picker::Compare(_) => p
                                        .custom_asr_choices(Recognition::Dictation)
                                        .into_iter()
                                        .chain(p.custom_asr_choices(Recognition::File))
                                        .find(|m| &m.label == name)
                                        .or_else(|| {
                                            p.plugin_choices(Some(Recognition::Dictation))
                                                .chain(p.plugin_choices(Some(Recognition::File)))
                                                .find(|m| &m.label == name)
                                        }),
                                    _ if translation => {
                                        p.plugin_choices(None).find(|m| &m.label == name)
                                    }
                                    _ => None,
                                }) {
                                    return Some(
                                        choice.credential_provider.unwrap_or(choice.provider),
                                    );
                                }
                                if let Some(brand) = s.prefs.with(|p| {
                                    if let Some((pid, lbl)) = p.pending_default()
                                        && name == lbl
                                    {
                                        return Some(pid.to_owned());
                                    }
                                    let svc = kind
                                        .current_service_key(s)
                                        .and_then(|key| key.find(&p.services))
                                        .or_else(|| {
                                            p.services.iter().find(|svc| {
                                                &p.service_display_title(svc) == name
                                                    || &svc.title() == name
                                            })
                                        })?;
                                    if svc.endpoint.starts_with("plugin:") {
                                        return Some(
                                            p.find_plugin_llm(svc)
                                                .map(|(ext, _)| {
                                                    ext.credential_provider
                                                        .clone()
                                                        .unwrap_or_else(|| ext.provider.clone())
                                                })
                                                .unwrap_or_else(|| format!("plugin:{}", svc.id)),
                                        );
                                    }
                                    if svc.endpoint.starts_with("acp:") {
                                        return Some(
                                            p.find_acp_provider(svc)
                                                .map(|cp| cp.kind.clone())
                                                .unwrap_or_else(|| svc.endpoint.clone()),
                                        );
                                    }
                                    if let Some(pid) = svc.provider_id.as_deref() {
                                        return Some(
                                            p.custom_providers
                                                .iter()
                                                .find(|cp| cp.id == pid)
                                                .map(|cp| cp.kind.clone())
                                                .unwrap_or_else(|| pid.to_owned()),
                                        );
                                    }
                                    Some(services::service_adapter(svc).to_owned())
                                }) {
                                    return Some(brand);
                                }
                                if SpeechModel::ALL.into_iter().any(|m| {
                                    name == m.title(Recognition::Dictation)
                                        || name == m.title(Recognition::File)
                                }) || Polish::ALL.into_iter().any(|m| name == m.label())
                                    || s.downloads.has_installed_extra_display_name(name)
                                {
                                    return Some("local".to_owned());
                                }
                                None
                            });
                            if let Some(id) = brand_id {
                                view().flex_none().mr(px(6.)).child(crate::provider::brand(&id, 15.))
                            } else {
                                view()
                            }
                        }))
                    })
                    .child(
                        text(move || {
                            selected.with(|v| {
                                if kind.paused(s) {
                                    return crate::i18n::t("当前模式已暂停").into_owned();
                                }
                                if model && v.is_empty() {
                                    return crate::i18n::t("请选择模型").into_owned();
                                }
                                let raw = label(v);
                                if kind == Picker::UiLocale {
                                    raw.to_owned()
                                } else {
                                    crate::i18n::t(raw).into_owned()
                                }
                            })
                        })
                        .font_family(FONT)
                        .text_size(px(13.))
                        .text_color(rgb(t.fg))
                        .flex_shrink(1.)
                        .min_w(px(0.))
                        .truncate(),
                    ),
            )
        })
        .child(
            view()
                .flex_none()
                .transition_transform()
                .duration(duration(200.))
                .rotate(move || deg(if opened.get() { 180. } else { 0. }))
                .child(glyph(DOWN, t.muted, 14.)),
        );
    #[cfg(windows)]
    if !toolbar && s.preview && screenshot::popup(s, kind) {
        open();
    }
    view()
        .flex_col()
        .child(if toolbar {
            let task = engine::Task::Optimize;
            let optimizing = move || s.is_optimizing();
            view()
                .flex_row()
                .items_center()
                .child(
                    action("AI 优化", move || {
                        if optimizing() {
                            s.cancel_optimization();
                        } else if untracked(|| s.assistant_ready(task)) {
                            s.optimize()
                        } else {
                            open()
                        }
                    })
                    .gap(px(5.))
                    .px(px(6.))
                    .h(px(28.))
                    .disabled(move || {
                        !optimizing() && (s.captions.track.with(Vec::is_empty) || disabled())
                    })
                    .child(dynamic(move || {
                        if optimizing() {
                            glyph(CLOSE, t.err, 13.).into_element()
                        } else {
                            glyph(icon_path(Page::Assistant), t.muted, 14.).into_element()
                        }
                    }))
                    .child(
                        text(move || {
                            let label = if optimizing() {
                                "取消优化"
                            } else {
                                s.prefs.with(|p| {
                                    if p.uses_service(task) {
                                        "AI 优化（云端）"
                                    } else {
                                        "AI 优化"
                                    }
                                })
                            };
                            crate::i18n::t(label).into_owned()
                        })
                        .font_family(FONT)
                        .text_size(px(12.5))
                        .text_color(move || rgb(if optimizing() { t.err } else { t.fg })),
                    )
                    .tooltip(tooltip_box(dynamic(move || {
                        line(
                            if optimizing() {
                                "点击取消当前字幕优化".to_owned()
                            } else if s.captions.track.with(Vec::is_empty) {
                                "当前没有可优化的字幕".to_owned()
                            } else if s.prefs.with(|p| p.is_acp_route(task)) {
                                "字幕优化不支持 Agent（ACP），请在设置中改选云端或本地大模型"
                                    .to_owned()
                            } else if let Some(service) = s
                                .prefs
                                .with(|p| p.service(task).map(|svc| p.service_display_title(svc)))
                            {
                                format!("使用 {service} 优化字幕")
                            } else {
                                format!("使用 {} 优化字幕", selected.get())
                            },
                            12.,
                            t.fg,
                        )
                    }))),
                )
                .child(
                    trigger
                        .justify_center()
                        .gap(px(0.))
                        .w(px(24.))
                        .h(px(28.))
                        .px(px(4.))
                        .max_w(px(24.)),
                )
        } else if compare {
            trigger
                .w_full()
                .max_w(relative(1.))
                .h(px(32.))
                .justify_between()
        } else if matches!(kind, Picker::Ignored(..)) {
            trigger
                .w_full()
                .max_w(relative(1.))
                .h(px(32.))
                .justify_between()
        } else if inline {
            trigger.max_w(relative(1.))
        } else if standalone && kind == Picker::Microphone {
            trigger
                .w_full()
                .max_w(relative(1.))
                .h(px(32.))
                .justify_between()
        } else if standalone {
            let w = if kind == Picker::Run {
                280.
            } else if kind == Picker::UiLocale {
                144.
            } else {
                160.
            };
            trigger
                .w(px(w))
                .max_w(px(w))
                .h(px(28.))
                .justify_between()
        } else {
            row(name, trigger.mr(px(-8.)))
        })
        .when(kind == Picker::Polish, |v| {
            v.child(dynamic(move || {
                if s.page.get() == Page::Models && s.tab.get() == 0 {
                    return view();
                }
                s.prefs.with(|p| {
                    if p.dictation_service().is_none()
                        && (p.execution == ExecutionMode::Cloud || p.dictation_route().is_some())
                    {
                        view().child(line("请先选择在线润色模型。", 12., t.muted))
                    } else {
                        view()
                    }
                })
            }))
        })
        .when(matches!(kind, Picker::Asr(_)), |v| {
            v.child(dynamic(move || {
                if s.page.get() == Page::Models && s.tab.get() == 0 {
                    return view();
                }
                let Picker::Asr(usage) = kind else {
                    return view();
                };
                match s.prefs.with(|p| p.online_asr(usage)) {
                    Ok(None) if !s.has_local_asr(usage) => {
                        view().pb(px(4.)).child(line(
                            "这个模型未安装或已停用，请检查本地模型。",
                            12.,
                            t.err,
                        ))
                    }
                    Err(e)
                        if s.prefs
                            .with(|p| p.selection.online_asr.contains_key(&usage)) =>
                    {
                        view().child(line(e, 12., t.muted))
                    }
                    _ => view(),
                }
            }))
        })
        .when(kind == Picker::SubtitleModel, |v| {
            v.child(dynamic(move || {
                if s.prefs.with(|p| {
                    p.dedicated_translation_for(true).is_none() && p.caption_translation_is_acp()
                }) {
                    return view()
                        .pb(px(4.))
                        .role(AccessibilityRole::Alert)
                        .child(line(
                            "实时字幕翻译不支持 Agent（ACP），请改选云端或本地模型。",
                            12.,
                            t.warn,
                        ));
                }
                if s.prefs.with(|p| p.cloud_captions()) || s.cloud_only() {
                    return view();
                }
                let _ = s.downloads.extra_installed.get();
                let text_engine_ready = s.available().text_engine;
                let extra_selected = s.prefs.with(|p| {
                    p.selection
                        .extra_local_polish_for("字幕翻译")
                        .map(|eid| {
                            packs::find_installed_extra_pack(eid).is_some_and(|e| {
                                e.kind() == packs::ExtraPackKind::Polish
                                    && !e.is_legacy_polish()
                                    && e.mode(p) != crate::application::LocalModelMode::Off
                                    && text_engine_ready
                            })
                        })
                });
                if let Some(ok) = extra_selected {
                    return if ok {
                        view()
                    } else {
                        view()
                            .pb(px(4.))
                            .child(line("这个模型未安装或不可用，请重新选择。", 12., t.err))
                    };
                }
                let model = s.prefs.with(|p| p.subtitle_model());
                if s.available().local(model) != engine::Model::Current {
                    view()
                        .pb(px(4.))
                        .child(line("这个模型未安装或不可用，请重新选择。", 12., t.err))
                } else {
                    view()
                }
            }))
        })
        .child(dynamic(move || {
            let Some(pos) = place.get().filter(|_| !outgoing()) else {
                return view().h(px(0.)).into_element();
            };
            let phase = animated_value(if s.preview || reduce_motion() { 1. } else { 0. });
            effect(move || {
                if opened.get() {
                    let _ =
                        phase.timing(1., duration(enter_ms), Easing::Bezier(0.22, 1., 0.36, 1.));
                } else {
                    let _ = phase.timing(0., duration(leave_ms), Easing::Bezier(0.4, 0., 1., 1.));
                }
            });
            let search = searchable.get();
            {
                for (key, forward) in [("down", true), ("up", false)] {
                    on_key_with(
                        key,
                        KeyOptions {
                            when: nsh_core::keymap::When::Always,
                            ..Default::default()
                        },
                        move |_| {
                            if opened.get_untracked() {
                                advance(forward)
                            }
                        },
                    );
                }
                if !search && !model {
                    on_key_with(
                        "enter",
                        KeyOptions {
                            when: nsh_core::keymap::When::NotEditing,
                            for_focus: true,
                            ..Default::default()
                        },
                        move |_| {
                            if opened.get_untracked() {
                                submit()
                            }
                        },
                    );
                }
            }
            let list = view()
                .flex_col()
                .p(px(if model { 8. } else { 4. }))
                .child(dynamic(move || {
                    let ids = visible.get();
                    let items = entries.get();
                    let current = selected.get();
                    let highlighted = cursor.get();
                    let mut rows_out = Vec::<AnyElement>::new();
                    let mut last_group = None::<usize>;
                    for &i in &ids {
                        if model {
                            let grp = source_ids.with(|s_ids| s_ids[i]);
                            if last_group != Some(grp) {
                                let is_first = last_group.is_none();
                                last_group = Some(grp);
                                let (grp_tab, grp_brand, grp_name) = sources.with(|rows| {
                                    let r = &rows[grp];
                                    (r.tab, r.brand.clone(), r.name.clone())
                                });
                                let has_token_price = !matches!(kind, Picker::Asr(_) | Picker::Compare(_))
                                    && ids.iter().any(|&idx| {
                                        source_ids.with(|s_ids| s_ids[idx] == grp)
                                            && ((translation
                                                && engine::cloud::translations()
                                                    .find(|m| m.label == items[idx])
                                                    .and_then(|m| {
                                                        crate::provider::translation_price(m.id)
                                                    })
                                                    .is_some())
                                                || (kind == Picker::Interpret(Field::Model)
                                                    && s.prefs.with(|p| {
                                                        p.interpreters()
                                                            .find(|m| m.label == items[idx])
                                                            .and_then(|m| {
                                                                crate::provider::translation_price(
                                                                    &m.model,
                                                                )
                                                                .or_else(|| {
                                                                    crate::provider::llm_price(
                                                                        &m.provider,
                                                                        &m.model,
                                                                    )
                                                                })
                                                            })
                                                            .is_some()
                                                    }))
                                                || s.prefs.with(|p| {
                                                    entry_service_keys
                                                        .with(|keys| {
                                                            keys.get(idx).cloned().flatten()
                                                        })
                                                        .and_then(|k| k.find(&p.services))
                                                        .and_then(|svc| {
                                                            crate::provider::llm_price(
                                                                services::service_adapter(svc),
                                                                &svc.model,
                                                            )
                                                        })
                                                        .is_some()
                                                }))
                                    });
                                const SPARKLES: &str = "M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0zM20 3v4M22 5h-4M4 17v2M5 18H3";
                                let header_icon = if grp_tab == usize::MAX {
                                    view().child(glyph(SPARKLES, t.subtle, 14.))
                                } else if grp_tab == crate::plugins::TAB {
                                    view().child(glyph(crate::plugins::ICON, t.subtle, 14.))
                                } else if !grp_brand.is_empty() {
                                    crate::provider::brand(&grp_brand, 14.)
                                } else {
                                    view().child(icon(Page::Models, t.subtle, 14.))
                                };
                                rows_out.push(
                                    view()
                                        .when(!is_first, |v| {
                                            v.mt(px(4.)).pt(px(4.)).border_t_1().border_color(rgb(t.line))
                                        })
                                        .child(
                                            view()
                                                .h(px(30.))
                                                .px(px(12.))
                                                .gap(px(6.))
                                                .items_center()
                                                .justify_between()
                                                .flex_row()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .min_w(px(0.))
                                                        .child(header_icon)
                                                        .child(line(&grp_name, 12., t.subtle).truncate()),
                                                )
                                                .when(has_token_price, |v| {
                                                    v.child(line("每百万 token 输入 / 输出", 11.5, t.subtle))
                                                }),
                                        )
                                        .into_element(),
                                );
                            }
                        }
                        let active = highlighted == Some(i);
                        let title = label(&items[i]);
                        let option = element_ref();
                        let (price_text, is_acp_badge) = if model {
                            let item_name = items[i].as_str();
                            if matches!(kind, Picker::Asr(_) | Picker::Compare(_)) {
                                if let Some(m) = engine::cloud::by_label(item_name) {
                                    (crate::provider::asr_price(&m.id), false)
                                } else if SpeechModel::ALL.into_iter().any(|m| {
                                    item_name == m.title(Recognition::Dictation)
                                        || item_name == m.title(Recognition::File)
                                }) || extra_packs_cache.with(|list| {
                                    list.iter().any(|(name, _, k, _)| {
                                        *k == packs::ExtraPackKind::Asr && name == item_name
                                    })
                                }) {
                                    (Some("免费"), false)
                                } else {
                                    (None, false)
                                }
                            } else if translation
                                && let Some(m) =
                                    engine::cloud::translations().find(|m| m.label == item_name)
                            {
                                (crate::provider::translation_price(m.id), false)
                            } else if kind == Picker::Interpret(Field::Model) {
                                s.prefs.with(|p| {
                                    let price =
                                        p.interpreters().find(|m| m.label == item_name).and_then(
                                            |m| {
                                                crate::provider::asr_price(&m.model)
                                                    .or_else(|| {
                                                        crate::provider::translation_price(&m.model)
                                                    })
                                                    .or_else(|| {
                                                        crate::provider::llm_price(
                                                            &m.provider,
                                                            &m.model,
                                                        )
                                                    })
                                            },
                                        );
                                    (price, false)
                                })
                            } else {
                                s.prefs.with(|p| {
                                    if let Some(svc) = entry_service_keys
                                        .with(|keys| keys.get(i).cloned().flatten())
                                        .and_then(|k| k.find(&p.services))
                                    {
                                        if svc.endpoint.starts_with("acp:") {
                                            (None, true)
                                        } else {
                                            (
                                                crate::provider::llm_price(
                                                    services::service_adapter(svc),
                                                    &svc.model,
                                                ),
                                                false,
                                            )
                                        }
                                    } else {
                                        (None, false)
                                    }
                                })
                            }
                        } else {
                            (None, false)
                        };
                        let option_btn = action(title, move || commit(i))
                            .when(kind == Picker::UiLocale, |v| v.label(title.to_owned()));
                        rows_out.push(
                            option_btn
                                .disabled(!selectable(i))
                                .when(model, |v| v.tooltip(tip(title)))
                                .role(AccessibilityRole::Option)
                                .accessibility_state(AccessibilityState {
                                    selected: chosen(i, &items, &current),
                                    ..Default::default()
                                })
                                .element_ref(&option)
                                .when(active, |v| {
                                    v.on_layout(move |_: &Bounds<Points>| {
                                        option.reveal(
                                            nsh_core::RevealOptions::default()
                                                .vertical(nsh_core::ScrollAlignment::Nearest)
                                                .animated(false),
                                        )
                                    })
                                })
                                .h(px(if model { 36. } else { 32. }))
                                .rounded(px(if model { 7. } else { 5. }))
                                .gap(px(8.))
                                .justify_start()
                                .when(active, |v| {
                                    v.bg(t.subpanel_bg()).hover(move |v| v.bg(t.subpanel_bg()))
                                })
                                .when(!active, |v| v.hover(move |v| v.bg(t.hover_bg())))
                                .when(model, |v| {
                                    v.child(
                                        view()
                                            .flex_none()
                                            .w(px(14.))
                                            .items_center()
                                            .justify_center()
                                            .when(active, |c| c.child(glyph(CHECK, t.accent, 14.))),
                                    )
                                })
                                .when(screen_text, |v| {
                                    let opt_label = &items[i];
                                    if opt_label == crate::ocr::LABEL {
                                        v.child(crate::provider::brand("local", 15.))
                                    } else {
                                        let brand_id = s.prefs.with_untracked(|p| {
                                            p.ocr_plugins().find(|c| c.label == *opt_label).map(|c| {
                                                c.credential_provider
                                                    .clone()
                                                    .unwrap_or_else(|| c.provider.clone())
                                            })
                                        });
                                        match brand_id.as_deref() {
                                            Some(b) if !b.is_empty() => {
                                                v.child(crate::provider::brand(b, 15.))
                                            }
                                            _ => v.child(glyph(crate::plugins::ICON, t.muted, 14.)),
                                        }
                                    }
                                })
                                .child(
                                    if kind == Picker::UiLocale {
                                        raw_line(
                                            title.to_owned(),
                                            13.,
                                            if active { t.fg } else { t.muted },
                                        )
                                    } else {
                                        line(title, 13., if active { t.fg } else { t.muted })
                                    }
                                    .when(active, |l| l.font_weight(FontWeight::MEDIUM))
                                    .min_w(px(0.))
                                    .truncate()
                                    .flex_1(),
                                )
                                .when_some(price_text, |v, price| {
                                    v.child(line(price, 12., t.subtle))
                                })
                                .when(
                                    show_mode_ui && items[i] != "不选择模型",
                                    |v| {
                                    v.child(
                                        view()
                                            .rounded(px(4.))
                                            .bg(if active {
                                                t.surface_bg()
                                            } else {
                                                t.subpanel_bg()
                                            })
                                            .px(px(6.))
                                            .py(px(2.))
                                            .child(line(
                                                if category(&items[i]) == 2 {
                                                    "非实时"
                                                } else {
                                                    "实时"
                                                },
                                                11.,
                                                t.subtle,
                                            )),
                                    )
                                })
                                .when(is_acp_badge, |v| {
                                    v.child(
                                        view()
                                            .rounded(px(4.))
                                            .bg(if active {
                                                t.surface_bg()
                                            } else {
                                                t.subpanel_bg()
                                            })
                                            .px(px(6.))
                                            .py(px(2.))
                                            .child(line("ACP", 10., t.subtle)),
                                    )
                                })
                                .when(active && !model, |v| {
                                    v.child(glyph(CHECK, t.accent, 14.))
                                })
                                .into_element(),
                        );
                    }
                    view()
                        .flex_col()
                        .when(ids.is_empty(), |v| {
                            v.child(view().px(px(12.)).py(px(8.)).child(line(
                                if model {
                                    "没有符合条件的模型"
                                } else {
                                    "无匹配结果"
                                },
                                13.,
                                t.muted,
                            )))
                        })
                        .children(rows_out)
                }));
            let panel = view()
                .flex_col()
                .when(!model && pos.up, |v| v.flex_col_reverse())
                .role(if model {
                    AccessibilityRole::Dialog
                } else {
                    AccessibilityRole::Listbox
                })
                .label(crate::i18n::t(name).into_owned())
                .w_full()
                .h_full()
                .rounded(px(if model { 12. } else { 8. }))
                .border_1()
                .border_color(rgb(t.edge))
                .bg(t.overlay_bg())
                .when(t.glass, |v| v.backdrop_blur(px(12.)))
                .shadow(menu_shadow())
                .transform_origin(TransformOrigin {
                    y: relative(if pos.up { 1. } else { 0. }).into(),
                    ..Default::default()
                })
                .bind_opacity(&phase)
                .when(!model, |v| {
                    v.bind_translate_y(&phase.mul(4.).add(-4.))
                        .bind_scale(&phase.mul(0.02).add(0.98))
                })
                .when(model, |v| {
                    let shift = if pos.up { 10. } else { -10. };
                    v.bind_translate_y(&phase.mul(-shift).add(shift))
                        .bind_transform(
                            nsh_core::TransformKind::ScaleX,
                            &phase.mul(0.015).add(0.985),
                        )
                        .bind_transform(nsh_core::TransformKind::ScaleY, &phase.mul(0.06).add(0.94))
                })
                .when(search && !model, |v| {
                    v.child(
                        view()
                            .flex_none()
                            .p(px(4.))
                            .border_color(rgb(t.line))
                            .when(pos.up, |v| v.border_t_1())
                            .when(!pos.up, |v| v.border_b_1())
                            .child(
                                input()
                                    .label(
                                        crate::i18n::t(if kind == Picker::Interpret(Field::Target) {
                                            "搜索语言"
                                        } else if matches!(kind, Picker::Ignored(..)) {
                                            "搜索软件"
                                        } else if kind == Picker::Font {
                                            "搜索字体"
                                        } else {
                                            "搜索设备"
                                        })
                                        .into_owned(),
                                    )
                                    .placeholder(
                                        crate::i18n::t(match kind {
                                            Picker::Ignored(..) => "搜索软件…",
                                            Picker::Interpret(Field::Target) => "搜索语言…",
                                            Picker::Font => "搜索字体…",
                                            Picker::CaptionSource => "搜索设备…",
                                            _ => "搜索麦克风…",
                                        })
                                        .into_owned(),
                                    )
                                    .auto_focus(!s.preview)
                                    .value(move || query.get())
                                    .on_change(move |v: &str| {
                                        pending.set(None);
                                        query.set(v.into())
                                    })
                                    .on_submit(move |_: &str| submit())
                                    .font_family(FONT)
                                    .text_size(px(13.))
                                    .text_color(rgb(t.fg))
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(4.))
                                    .bg(t.surface_bg())
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .focus(move |v| v.border_color(rgb(t.accent))),
                            ),
                    )
                });
            let list_scroll = element_ref();
            let list = scroll()
                .element_ref(&list_scroll)
                .when(model, |v| {
                    v.role(AccessibilityRole::Listbox)
                        .label(crate::i18n::t(name).into_owned())
                })
                .flex_1()
                .min_h(px(0.))
                .child(list);
            let panel = if !model {
                panel.child(list)
            } else {
                let compact = pos.width < 500.;
                let ordered = sources.get();
                let source_list = scroll()
                    .flex_none()
                    .w(px(if compact { 116. } else { 160. }))
                    .border_r_1()
                    .border_color(rgb(t.line))
                    .child(view().p(px(8.)).children(ordered.into_iter().enumerate().map(|(i, source)| {
                        dynamic(move || {
                            if i != 0 && !source_ids.with(|ids| ids.contains(&i)) {
                                return view();
                            }
                            let active = i == provider.get();
                            let matched_len = count(i).len();
                            let aria = if crate::i18n::current() == crate::i18n::Locale::En {
                                format!(
                                    "{}, {} {}",
                                    crate::i18n::t(&source.name),
                                    matched_len,
                                    if matched_len == 1 { "model" } else { "models" }
                                )
                            } else {
                                format!(
                                    "{}，{} {}",
                                    crate::i18n::t(&source.name),
                                    matched_len,
                                    crate::i18n::t("个模型")
                                )
                            };
                            const SPARKLES_RAIL: &str = "M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0zM20 3v4M22 5h-4M4 17v2M5 18H3";
                            action(&source.name, move || {
                                pending.set(None);
                                provider.set(i);
                                list_scroll.scroll_to(point(px(0.), px(0.)), false);
                            })
                            .label(aria)
                            .accessibility_state(AccessibilityState {
                                pressed: Some(if active { Checked::True } else { Checked::False }),
                                ..Default::default()
                            })
                            .gap(px(8.))
                            .h(px(32.))
                            .opacity(if matched_len == 0 && i != 0 && !active {
                                0.5_f32
                            } else {
                                1.0_f32
                            })
                            .when(active, |v| v.bg(t.subpanel_bg()))
                            .when(!compact, |v| {
                                if source.tab == usize::MAX {
                                    return v.child(glyph(SPARKLES_RAIL, t.subtle, 14.));
                                }
                                if source.tab == crate::plugins::TAB {
                                    return v.child(glyph(crate::plugins::ICON, t.muted, 14.));
                                }
                                if !source.brand.is_empty() {
                                    return v.child(crate::provider::brand(&source.brand, 14.));
                                }
                                v.child(glyph(
                                    if i == 0 {
                                        GRID
                                    } else {
                                        icon_path(Page::Models)
                                    },
                                    t.subtle,
                                    14.,
                                ))
                            })
                            .child(
                                line(&source.name, 13., if active { t.fg } else { t.muted })
                                    .when(active, |l| l.font_weight(FontWeight::MEDIUM))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate(),
                            )
                            .child(
                                text(move || count(i).len().to_string())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(rgb(t.subtle)),
                            )
                        })
                    })));
                panel
                    .child(
                        view()
                            .p(px(12.))
                            .flex_row()
                            .gap(px(8.))
                            .items_center()
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .relative()
                                    .justify_center()
                                    .child(
                                        input()
                                            .label(crate::i18n::t("搜索模型").into_owned())
                                            .placeholder(
                                                crate::i18n::t(if compact {
                                                    "搜索模型…"
                                                } else {
                                                    "搜索模型名称或供应商…"
                                                })
                                                .into_owned(),
                                            )
                                            .auto_focus(!s.preview)
                                            .value(move || query.get())
                                            .on_change(move |v: &str| {
                                                pending.set(None);
                                                query.set(v.into())
                                            })
                                            .on_submit(move |_: &str| submit())
                                            .font_family(FONT)
                                            .text_size(px(13.))
                                            .text_color(rgb(t.fg))
                                            .h(px(32.))
                                            .pl(px(36.))
                                            .pr(px(8.))
                                            .rounded(px(6.))
                                            .bg(t.surface_bg())
                                            .border_1()
                                            .border_color(rgb(t.edge))
                                            .focus(move |v| v.border_color(rgb(t.accent))),
                                    )
                                    .child(
                                        view()
                                            .absolute()
                                            .left(px(12.))
                                            .pointer_events(PointerEvents::None)
                                            .child(glyph(
                                                "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0m-2 6 6 6",
                                                t.faint,
                                                16.,
                                            )),
                                    ),
                            )
                            .when(
                                show_mode_ui
                                    && entries.with_untracked(|items| {
                                        items.iter().any(|v| category(v) > 0)
                                    }),
                                |v| {
                                    v.child(
                                        segments(
                                            &["全部", "实时", "非实时"],
                                            move || filter.get(),
                                            move |i| {
                                                pending.set(None);
                                                filter.set(i)
                                            },
                                        )
                                        .w(px(if compact {
                                            160.
                                        } else {
                                            184.
                                        })),
                                    )
                                },
                            ),
                    )
                    .child(dynamic(move || {
                        let acp_msg = if kind == Picker::SubtitleModel
                            && s.prefs.with(|p| {
                                p.dedicated_translation_for(true).is_none()
                                    && p.caption_translation_is_acp()
                            })
                        {
                            Some("实时字幕翻译不支持 Agent（ACP），请在设置中改选云端或本地大模型".to_owned())
                        } else if kind == Picker::Usage(engine::Task::Optimize)
                            && s.prefs.with(|p| p.is_acp_route(engine::Task::Optimize))
                        {
                            Some("字幕优化不支持 Agent（ACP），请在设置中改选云端或本地大模型".to_owned())
                        } else {
                            None
                        };
                        let notice = acp_msg.or_else(|| {
                            let cur = selected.get();
                            let unavailable = !cur.is_empty()
                                && !matches!(
                                    cur.as_str(),
                                    services::FOLLOW
                                        | "不选择模型"
                                        | "请选择模型"
                                        | "选择同声传译模型"
                                        | "当前模式已暂停"
                                )
                                && entries.with(|items| !items.iter().any(|v| v == &cur));
                            unavailable.then(|| {
                                format!(
                                    "当前已选「{cur}」未启用或不可用，可直接改选下方模型，或点左下角「管理模型」启用。"
                                )
                            })
                        });
                        let Some(msg) = notice else {
                            return view().h(px(0.)).into_element();
                        };
                        view()
                            .px(px(12.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(blend(t.bg, t.warn, 12)))
                            .child(line(msg, 12., t.warn))
                            .into_element()
                    }))
                    .child(
                        view()
                            .flex_1()
                            .min_h(px(0.))
                            .flex_row()
                            .child(source_list)
                            .child(list),
                    )
                    .when(
                        s.modal.get_untracked() != Some(crate::onboarding::DIALOG),
                        |v| {
                            v.child(
                                view()
                                    .flex_row()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(button("管理模型", false, move || {
                                        let source =
                                            sources.with(|rows| rows[provider.get_untracked()].clone());
                                        close();
                                        if s.try_go(Page::Models) {
                                            let is_standalone_plugin = source.tab
                                                == crate::plugins::TAB
                                                && source.key.starts_with("plugin:");
                                            if source.tab == crate::provider::CUSTOM_TAB
                                                || is_standalone_plugin
                                            {
                                                s.active_custom_provider.set(Some(source.key));
                                            } else {
                                                s.active_custom_provider.set(None);
                                            }
                                            let target_tab = if compare {
                                                1
                                            } else if source.tab == usize::MAX
                                                || source.tab == crate::model_sources::OTHER_TAB
                                            {
                                                0
                                            } else {
                                                source.tab
                                            };
                                            s.tab.set(target_tab)
                                        }
                                    })),
                            )
                        },
                    )
            };
            overlay()
                .anchor(&anchor)
                .align(Align::Start)
                .placement(if pos.up {
                    Placement::Top
                } else {
                    Placement::Bottom
                })
                .offset(px(6.))
                .margin(px(8.))
                .w(px(pos.width))
                .h(move || {
                    Length::from(px(if model {
                        pos.limit
                    } else {
                        (visible.get().len().max(1) as f32 * 32.
                            + 10.
                            + if search { 39. } else { 0. })
                        .min(pos.limit)
                    }))
                })
                .closing(move || !opened.get())
                .pointer_events(move || {
                    if opened.get() {
                        PointerEvents::Auto
                    } else {
                        PointerEvents::None
                    }
                })
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus()
                })
                .child(panel)
                .into_element()
        }))
}

/// 仅在对应功能的实时采集/评测确实占用该模型或设备时锁定选择器；后台离线任务（如字幕优化、文件转写）均已快照配置，不阻塞用户切换模型。
fn picker_busy_locked(
    kind: Picker,
    busy: Option<(Page, Activity)>,
    interpreting_active: bool,
) -> bool {
    match kind {
        Picker::Asr(Recognition::Dictation) => busy == Some((Page::Dictation, Activity::Mic)),
        Picker::Asr(Recognition::Captions) | Picker::CaptionSource => {
            busy == Some((Page::Captions, Activity::Mic))
        }
        Picker::Asr(Recognition::File | Recognition::Recording) => false,
        Picker::Compare(_) => busy.is_some_and(|(p, _)| p == Page::Models),
        Picker::Interpret(f) => f.locked_for(interpreting_active),
        _ => false,
    }
}

fn polish_current_label(
    p: &application::Preferences,
    local_status: engine::Model,
    text_engine_ready: bool,
) -> String {
    if let Some(route) = p.dictation_route() {
        if route == services::FOLLOW {
            return services::FOLLOW.into();
        }
        return p
            .dictation_service()
            .map(|svc| p.service_display_title(svc))
            .unwrap_or_default();
    }
    if p.execution == ExecutionMode::Cloud {
        return String::new();
    }
    if let Some(extra_id) = p.selection.extra_local_polish_for(services::DICTATION_POLISH) {
        if let Some(extra) = crate::packs::find_installed_extra_pack(extra_id)
            && extra.kind() == crate::packs::ExtraPackKind::Polish
            && extra.mode(p) != application::LocalModelMode::Off
            && text_engine_ready
        {
            return extra.display_name();
        }
        return if p.execution != ExecutionMode::Local {
            services::FOLLOW.into()
        } else {
            String::new()
        };
    }
    if local_status != engine::Model::Missing {
        p.selection.local_polish.label().into()
    } else if p.execution != ExecutionMode::Local {
        services::FOLLOW.into()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_menu_prefers_below_until_search_and_results_no_longer_fit() {
        assert_eq!(position(300., 330., 500., true, false), (false, 156.));
        assert_eq!(position(300., 330., 480., true, false), (true, 286.));
        assert_eq!(position(300., 330., 480., false, false), (false, 136.));
    }
    #[test]
    fn tall_model_picker_uses_the_larger_side_when_space_is_limited() {
        assert_eq!(position(340., 370., 600., true, true), (true, 326.));
        assert_eq!(position(120., 150., 720., true, true), (false, 440.));
    }
    #[test]
    fn menu_navigation_tracks_highlight_in_the_filtered_list() {
        let ids = [2, 5, 6];
        assert_eq!(super::next_option(&ids, Some(2), true), Some(5));
        assert_eq!(super::next_option(&ids, Some(2), false), Some(6));
        assert_eq!(super::next_option(&[], None, false), None);
    }
    #[test]
    fn interpretation_filters_on_language_code_and_localized_name() {
        let labels = engine::interpreting::TARGETS.map(|v| v.1.into());
        let kind = Picker::Interpret(Field::Target);
        assert_eq!(matches(kind, &labels, " JA "), vec![2]);
        assert_eq!(matches(kind, &labels, "日本語"), vec![2]);
    }
    #[test]
    fn filtered_options_keep_their_original_indices() {
        let items = vec![String::new(), "USB Mic".into(), "Virtual".into()];
        assert_eq!(matches(Picker::Microphone, &items, " usb "), vec![1]);
        assert_eq!(matches(Picker::Microphone, &items, "系统"), vec![0]);
    }
    #[test]
    fn device_fallback_always_includes_default_and_selected_device() {
        let mut prefs = application::Preferences::default();
        prefs.mic = "USB Mic".into();
        let mic_list = DeviceListKind::Microphone.fallback(&prefs, Picker::Microphone);
        assert_eq!(
            mic_list,
            vec![
                engine::Device::Input(String::new()),
                engine::Device::Input("USB Mic".into()),
            ]
        );
        let cap_list = DeviceListKind::CaptionSource.fallback(&prefs, Picker::CaptionSource);
        assert!(cap_list.contains(&engine::Device::Input(String::new())));
        assert!(cap_list.contains(&engine::Device::Output(String::new())));
        assert!(cap_list.contains(&engine::Device::Input("USB Mic".into())));
    }
    #[test]
    fn left_aligned_dropdown_width_uses_viewport_room() {
        assert_eq!(dropdown_width(280., 120., 1060., false), 280.);
        assert_eq!(dropdown_width(90., 120., 1060., false), 120.);
        assert_eq!(dropdown_width(1200., 120., 800., false), 784.);
        assert_eq!(dropdown_width(200., 120., 1060., true), 640.);
    }

    #[test]
    fn asr_mode_ui_only_appears_for_mixed_realtime_and_file_scenes() {
        assert!(super::shows_asr_mode_ui(Picker::Asr(Recognition::Dictation)));
        assert!(super::shows_asr_mode_ui(Picker::Compare(0)));
        assert!(!super::shows_asr_mode_ui(Picker::Asr(Recognition::Captions)));
        assert!(!super::shows_asr_mode_ui(Picker::Asr(Recognition::File)));
        assert!(!super::shows_asr_mode_ui(Picker::Asr(Recognition::Recording)));
        assert!(!super::shows_asr_mode_ui(Picker::Polish));
        assert!(!super::shows_asr_mode_ui(Picker::SubtitleModel));
    }

    #[test]
    fn cloud_polish_picker_returns_empty_when_dictation_route_missing() {
        let mut p = application::Preferences {
            execution: ExecutionMode::Cloud,
            ..Default::default()
        };
        assert_eq!(polish_current_label(&p, engine::Model::Current, true), "");
        assert_eq!(polish_current_label(&p, engine::Model::Missing, false), "");

        p.selection
            .routes
            .insert(services::DICTATION_POLISH.into(), services::FOLLOW.into());
        assert_eq!(
            polish_current_label(&p, engine::Model::Missing, false),
            services::FOLLOW
        );
    }

    #[test]
    fn model_pickers_stay_openable_during_unrelated_background_tasks() {
        let processing = Some((Page::Captions, Activity::Processing));
        assert!(!picker_busy_locked(
            Picker::Asr(Recognition::Dictation),
            processing,
            false
        ));
        assert!(!picker_busy_locked(
            Picker::Asr(Recognition::Captions),
            processing,
            false
        ));
        assert!(!picker_busy_locked(
            Picker::Asr(Recognition::File),
            processing,
            false
        ));
        assert!(!picker_busy_locked(Picker::DefaultModel, processing, false));
        assert!(!picker_busy_locked(Picker::Polish, processing, false));
        assert!(!picker_busy_locked(
            Picker::Usage(engine::Task::Translate),
            processing,
            false
        ));
        assert!(!picker_busy_locked(
            Picker::Interpret(Field::Model),
            processing,
            false
        ));

        // 对应实时麦克风/同传运行中才锁定该项自身
        assert!(picker_busy_locked(
            Picker::Asr(Recognition::Dictation),
            Some((Page::Dictation, Activity::Mic)),
            false
        ));
        assert!(!picker_busy_locked(
            Picker::Asr(Recognition::Captions),
            Some((Page::Dictation, Activity::Mic)),
            false
        ));
        assert!(picker_busy_locked(
            Picker::Asr(Recognition::Captions),
            Some((Page::Captions, Activity::Mic)),
            false
        ));
        assert!(picker_busy_locked(
            Picker::Interpret(Field::Model),
            Some((Page::Assistant, Activity::Mic)),
            true
        ));
    }

    #[test]
    fn service_key_selects_second_instance_even_when_titles_collide() {
        let s1 = application::Service {
            id: "provider:llm-openai:gpt-4o".into(),
            provider_id: Some("llm-openai".into()),
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: "gpt-4o".into(),
            label: Some("GPT-4o".into()),
            thinking: None,
        };
        let s2 = application::Service {
            id: "provider:llm-openai-2:gpt-4o".into(),
            provider_id: Some("llm-openai-2".into()),
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: "gpt-4o".into(),
            label: Some("GPT-4o".into()),
            thinking: None,
        };
        let list = vec![s1.clone(), s2.clone()];
        assert_eq!(s1.title(), s2.title());

        let key2 = ServiceKey::from_service(&s2);
        let found = key2.find(&list).expect("should match second instance");
        assert_eq!(found.id, s2.id);
        assert_eq!(found.provider_id.as_deref(), Some("llm-openai-2"));

        // 即使服务 ID 变化，仍能按 (provider_id, model) 精确命中第二个实例而非第一个
        let key2_by_pm = ServiceKey {
            id: "legacy-id".into(),
            provider_id: Some("llm-openai-2".into()),
            model: "gpt-4o".into(),
        };
        assert_eq!(key2_by_pm.find(&list).map(|s| s.id.as_str()), Some(s2.id.as_str()));
    }

    #[test]
    fn polish_current_label_uses_disambiguated_service_display_title() {
        let mut p = application::Preferences {
            execution: ExecutionMode::Cloud,
            ..Default::default()
        };
        p.custom_providers.push(application::CustomProvider {
            id: "llm-deepseek-office".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek 办公".into(),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            ..Default::default()
        });
        let s1 = application::Service {
            id: "provider:llm-deepseek:deepseek-chat".into(),
            provider_id: Some("llm-deepseek".into()),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            model: "deepseek-chat".into(),
            label: Some("DeepSeek Chat".into()),
            thinking: None,
        };
        let s2 = application::Service {
            id: "provider:llm-deepseek-office:deepseek-chat".into(),
            provider_id: Some("llm-deepseek-office".into()),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            model: "deepseek-chat".into(),
            label: Some("DeepSeek Chat".into()),
            thinking: None,
        };
        assert_eq!(s1.title(), s2.title());
        p.services = vec![s1, s2.clone()];
        p.selection
            .routes
            .insert(services::DICTATION_POLISH.into(), s2.id.clone());

        let expected = p.service_display_title(&s2);
        assert_ne!(expected, s2.title());
        assert_eq!(
            polish_current_label(&p, engine::Model::Missing, false),
            expected
        );
    }
}
