//! --screenshot <文件.png> [模式] [页面] [主题] [页签] [采样毫秒] [展开状态] [进度百分比] [工作状态]
//! 独立预览进程，只渲染空白工作区，不加载用户配置和历史。
use super::*;
use nsh_platform_windows::{AppOptions, AppView, Root};
use std::{
    error::Error,
    fs::File,
    io::BufWriter,
    time::{Duration, Instant},
};
use windows_nsh::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute},
        Gdi::*,
    },
    Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
    System::Ole::{OleInitialize, OleUninitialize},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

// 截图计时以场景实际触发为准，不能把首次创建字体、窗口的时间算进动画。
static TRANSITION: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
pub async fn transition() {
    timer(Duration::from_millis(400)).await;
    TRANSITION.get_or_init(Instant::now);
}

fn expanded() -> bool {
    std::env::args_os().nth(8).is_some_and(|v| v == "expanded")
}

pub fn frame() -> Option<f32> {
    if sample_time().is_some() {
        return None;
    }
    Some(
        std::env::args()
            .nth(9)
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(45.)
            .clamp(0., 100.),
    )
}
fn sample_time() -> Option<Duration> {
    std::env::args()
        .nth(7)
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
}

pub fn popup(s: Studio, kind: picker::Picker) -> bool {
    use picker::Picker::*;
    let key = match kind {
        Interpret(crate::interpret::Field::Target) => "livelanguage",
        Interpret(_) => return false,
        ScreenText => "ocr",
        Microphone | CaptionSource => "microphone",
        PolishTiming => "timing",
        FilterMask => "filtermask",
        Ignored(..) => "intentpicker",
        PolishTemplate => "polishtemplate",
        CueTone => "cuetone",
        CueHold => "hold",
        MicHold => "keepalive",
        Motion => "motion",
        Fade => "fade",
        TargetLanguage(_) => "language",
        SourceLanguage(_) => "source",
        ClickCount => "clicks",
        GestureMode => "gesture",
        ImeScheme => "imescheme",
        ImePageSize => "imepagesize",
        ImeRanking => "imeranking",
        UiLocale => "uilocale",
        Template(_) => "template",
        Reasoning => "reasoning",
        Font => "font",
        Anchor => "anchor",
        DefaultModel => "defaultmodel",
        HistoryType => "type",
        HistoryStatus => "status",
        Run => "runs",
        BenchScene | ObsScene => "scene",
        Probe(..) => "duration",
        Setup(_) => "setupmodel",
        Compare(0) => "model",
        Compare(_) => "",
        Asr(application::Recognition::File) if s.page.get_untracked() == Page::Models => "model",
        Asr(_) | Polish | SubtitleModel | Usage(_) if s.page.get_untracked() == Page::Models => "",
        Asr(application::Recognition::Recording) if s.tab.get_untracked() == 2 => "",
        Usage(engine::Task::Optimize) => "optimize",
        Usage(engine::Task::Summary) if s.page.get_untracked() == Page::Transcript => "",
        Asr(_) | Polish | SubtitleModel | Usage(_) => "model",
    };
    preview_locale_and_tag().1.is_some_and(|v| {
        v == key
            || (v == "unsupported" && key == "language")
            || (v == "mtpicker" && matches!(kind, SubtitleModel | Usage(engine::Task::Translate)))
            || ((v == "sdkpicker" || v == "pluginpicker") && key == "model")
            || (v == "cloud" && kind == Usage(engine::Task::Translate))
    })
}
pub fn devices() -> Vec<String> {
    [
        "",
        "USB Audio Device",
        "麦克风阵列（测试输入设备）",
        "Virtual Recording Device (Audio System)",
        "外接麦克风",
        "桌面音频接口",
        "USB Headset",
        "会议室麦克风",
    ]
    .map(String::from)
    .to_vec()
}

#[component]
fn PreviewFrame() -> impl IntoElement {
    // 让 NSH 在客户区绘制实际的 Windows 标题栏按钮，预览窗口始终禁止激活。
    let mut attrs = studio_attributes();
    attrs.focusable = Some(false);
    attrs.taskbar = Some(false);
    desk::current_window().set(attrs);
    view()
}

fn preview_locale_and_tag() -> (Option<&'static str>, Option<String>) {
    let env_loc = match std::env::var("SAYIT_PREVIEW_LOCALE").ok().as_deref() {
        Some("en") => Some("en"),
        Some("zh-Hant" | "hant") => Some("zh-Hant"),
        Some("zh-Hans" | "zh") => Some("zh-Hans"),
        _ => None,
    };
    let Some(raw) = std::env::args().nth(11) else {
        return (env_loc, None);
    };
    if raw == "en" {
        (Some("en"), None)
    } else if raw == "hant" {
        (Some("zh-Hant"), None)
    } else if let Some(rest) = raw.strip_prefix("en:") {
        (Some("en"), (!rest.is_empty()).then(|| rest.to_owned()))
    } else if let Some(rest) = raw.strip_prefix("hant:") {
        (Some("zh-Hant"), (!rest.is_empty()).then(|| rest.to_owned()))
    } else {
        (env_loc, Some(raw))
    }
}

#[component]
fn Preview() -> impl IntoElement {
    let (preview_locale, scenario_tag) = preview_locale_and_tag();
    if let Some(code) = preview_locale {
        crate::i18n::set_active(crate::i18n::resolve(code));
    }
    if std::env::args_os().nth(3).is_some_and(|arg| arg == "phone") {
        if scenario_tag.as_deref() == Some("mobilesnippets") {
            let sample = vec![
                application::Snippet {
                    id: "snip-1".into(),
                    enabled: true,
                    trigger: "公司地址".into(),
                    aliases: vec!["办公地址".into(), "邮寄地址".into()],
                    shortcut_code: "gsdz".into(),
                    content: "上海市浦东新区示例路 88 号\nA 座 12 层".into(),
                },
                application::Snippet {
                    id: "snip-2".into(),
                    enabled: false,
                    trigger: "日报模板".into(),
                    aliases: vec![],
                    shortcut_code: "rb".into(),
                    content: "日期：{{date}} {{weekday}}\n今日进展：".into(),
                },
            ];
            return mobile::home_with(false, true, 1, sample);
        }
        return mobile::home(false, expanded());
    }
    let s = Studio::new(false);
    if std::env::var("SAYIT_SCREENSHOT_PREFERENCES").as_deref() == Ok("1") {
        if let Some(mut persisted) = crate::settings::persisted_for_preview() {
            persisted.needs_setup = false;
            s.installed.set(crate::engine::Models::detect(&persisted));
            s.prefs.set(persisted);
        }
    } else {
        s.installed.update(|m| m.speech[application::SpeechModel::Paraformer as usize] = true);
    }
    if std::env::args_os().nth(3).is_some_and(|v| v == "recorder") {
        s.elapsed.set(75200);
        s.meters.set([
            Some([0.31, 0.78, 0.47, 0.16]),
            if expanded() {
                None
            } else {
                Some([0.12, 0.22, 0.47, 0.85])
            },
        ]);
        return view()
            .flex_1()
            .items_center()
            .justify_center()
            .bg(rgb(theme().bg))
            .child(workspace::recorder(s))
            .into_element();
    }
    let mut args = std::env::args().skip(3);
    let pro = args.next().as_deref() == Some("pro");
    let page = match args.next().as_deref() {
        Some("captions") => Page::Captions,
        Some("assistant") => Page::Assistant,
        Some("transcript") => Page::Transcript,
        Some("settings") => Page::Settings,
        Some("lexicon") => Page::Lexicon,
        Some("history") => Page::History,
        Some("models") => Page::Models,
        Some("developer") if pro => {
            s.developer.set(true);
            Page::Developer
        }
        _ => Page::Dictation,
    };
    if pro {
        s.layout.set(Layout::Pro);
    }
    s.go(page);
    let dark = args.next().as_deref() == Some("dark");
    let raw_tab = args
        .next()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let (page, tab) = if !pro && page == Page::Settings && raw_tab == panels::SIMPLE_SETTINGS_MODELS {
        s.go(Page::Models);
        (Page::Models, 0)
    } else if !pro && page == Page::Models && raw_tab == 3 {
        (page, crate::plugins::TAB)
    } else if pro || page == Page::Models {
        (
            page,
            panels::sections(page)
                .get(raw_tab)
                .map(|v| v.0)
                .unwrap_or_default(),
        )
    } else {
        (page, raw_tab.min(panels::tabs(page).len() - 1))
    };
    s.tab.set(tab);
    if page == Page::Models && matches!(scenario_tag.as_deref(), Some("download" | "catalog")) {
        s.prefs.update(|p| p.models = "fixture-empty-models".into());
    }
    let expanded = expanded();
    s.prefs.update(|p| {
        if let Some(code) = preview_locale {
            p.ui_locale = code.into();
        }
        p.polish = expanded;
        if expanded && (page == Page::Dictation || scenario_tag.as_deref() == Some("guide4")) {
            p.read_context = crate::context::Permission::Local;
        }
        p.subtitle_filter.enabled = expanded
            || matches!(
                scenario_tag.as_deref(),
                Some("filter" | "filtercustom" | "filterbulk")
            );
        if page == Page::Captions
            && (tab == 4
                || matches!(
                    scenario_tag.as_deref(),
                    Some("filter" | "filtercustom" | "filterbulk")
                ))
        {
            if scenario_tag.as_deref() == Some("filtercustom") {
                p.subtitle_filter.mask_mode = "custom".into();
            }
            if p.subtitle_filter.enabled {
                let mut sample =
                    crate::rules::parse_with("敏感词, 旧词 =  ! 上下文例外", true, true)
                        .expect("示例过滤规则");
                sample.extend(
                    crate::rules::parse(r"/1[3-9]\d(\d{4})(\d{4})/g => 1**$2", false)
                        .expect("示例正则过滤"),
                );
                if let Some(re) = sample.iter_mut().find(|r| !r.is_find_mode()) {
                    re.name = "手机号脱敏".into();
                }
                p.subtitle_filter.rules = sample;
            }
        }
        p.rules = expanded;
        if scenario_tag.as_deref() == Some("rulefind") {
            p.rule_table.extend(
                crate::rules::parse("示列, 事例 = 示例 ! 事例分析", true).expect("示例规则"),
            );
        }
        p.pro = pro;
        p.theme = if dark { 2 } else { 1 }
    });
    if std::env::args_os().nth(10).is_some_and(|v| v == "busy") {
        let (activity, status) = match page {
            Page::Assistant => (Activity::Processing, "正在本地处理"),
            Page::Transcript | Page::Captions if tab == 0 => (Activity::File, "正在转写"),
            _ => (Activity::Mic, "正在录音"),
        };
        // 只给预览视图提供数据，不启动采音、文件解码或模型。
        s.busy.set(Some((page, activity)));
        s.status.set(status.into());
        if activity != Activity::Processing {
            s.elapsed.set(23000);
            s.peaks
                .set(std::array::from_fn(|i| ((i * 7) % 13) as f32 / 20.));
            s.partial.set("这是一段测试文字".into());
            if page == Page::Captions {
                s.live_caption.set(s.partial.get_untracked());
                if activity == Activity::Mic {
                    s.floating.set(true)
                }
            }
        }
    }
    if page == Page::Assistant {
        s.more.set(tab != 0)
    }
    if page == Page::Dictation && tab == 2 && expanded {
        s.prefs.update(|p| p.orb.enabled = true);
    }
    match scenario_tag.as_deref() {
        Some(mode @ ("clicks" | "gesture" | "direct" | "shake")) if page == Page::Dictation => {
            s.prefs.update(|p| {
                p.mouse_gesture.rapid = true;
                p.mouse_gesture.shake = true;
                p.mouse_gesture.direct = mode == "direct";
            })
        }
        Some(mode @ ("compare" | "comparisonfile" | "compareprogress")) => {
            use application::SpeechModel::*;
            s.prefs.update(|p| {
                p.comparison.slots = vec![
                    Some(Paraformer.key().into()),
                    Some(FunAsr.key().into()),
                ];
                p.comparison.upload = mode != "compare";
            });
            if mode == "compareprogress" {
                s.comparison.file.set(Some("示例会议.wav".into()));
                s.comparison.duration.set(60000);
                s.elapsed.set((frame().unwrap_or(50.) * 600.) as u64);
                s.busy.set(Some((Page::Models, Activity::File)));
                s.status.set("正在转写".into());
            }
            if mode == "compare" {
                for model in [Paraformer, FunAsr] {
                    s.comparison.receive(
                        model.key().into(),
                        engine::Compared::Text {
                            finals: "下周三开会，记得带周报。".into(),
                            partial: String::new(),
                        },
                    );
                    s.comparison
                        .receive(model.key().into(), engine::Compared::Done);
                }
            }
        }
        Some("unpin") if page == Page::Models => {
            let model = application::SpeechModel::Qwen17;
            let pack = packs::Pack::Speech(model);
            s.installed.update(|m| m.speech[model as usize] = true);
            s.prefs.update(|p| {
                p.local_model_modes.insert(pack.manifest().id.clone(), application::LocalModelMode::Pinned);
            });
            s.residency.set(vec![(pack, engine::residency::Status::Ready)]);
        }
        Some("download") if page == Page::Models => {
            let pack = packs::Pack::Speech(application::SpeechModel::SenseVoice);
            s.downloads.active.set(vec![packs::Progress {
                pack,
                bytes: (pack.size() as f32 * frame().unwrap_or(50.) / 100.) as u64,
                total: pack.size(),
                command: packs::Command::Run,
            }]);
        }
        Some("setupmodel") => s.modal.set(Some(crate::onboarding::DIALOG)),
        Some(label @ ("sensevoice" | "funasr" | "cohere" | "qwen")) => s.prefs.update(|p| {
            let usage = application::Recognition::for_source(
                page,
                matches!(page, Page::Transcript | Page::Captions) && tab == 0,
            );
            p.selection.recognition.insert(
                usage,
                match label {
                    "cohere" => application::SpeechModel::CohereNano,
                    "qwen" => application::SpeechModel::Qwen17,
                    "funasr" => application::SpeechModel::FunAsr,
                    _ => application::SpeechModel::SenseVoice,
                },
            );
        }),
        Some(mode @ ("sdk" | "sdkadd" | "sdkpicker" | "mt" | "mtpicker")) => {
            s.prefs.update(|p| {
                for (id, _) in engine::cloud::PROVIDERS.iter().take(4) {
                    p.asr_keys.insert((*id).into());
                }
                p.selection.online_asr.insert(
                    application::Recognition::Dictation,
                    "qwen-audio-3.1-asr-flash-streaming".into(),
                );
            });
            if matches!(mode, "mt" | "mtpicker") {
                s.prefs.update(|p| {
                    p.style.translate = true;
                    p.selection.shared_translation = true;
                    p.selection.routes.insert(
                        engine::Task::Translate.usage().into(),
                        "qwen-mt-flash".into(),
                    );
                });
            }
            if mode == "sdkadd" {
                s.modal.set(Some((
                    Page::Models,
                    crate::provider::FIRST + engine::cloud::PROVIDERS.len(),
                )))
            }
        }
        Some(mode @ ("localonly" | "cloudonly")) => s.switch_execution(if mode == "localonly" {
            application::ExecutionMode::Local
        } else {
            application::ExecutionMode::Cloud
        }),
        Some("theme") => s.prefs.update(|p| {
            p.colors.accent = 0xffe560;
            p.colors.background = Some(if dark { 0x161323 } else { 0xfff8ef })
        }),
        Some("cues") => s.modal.set(Some((Page::Settings, 2))),
        Some("about") => s.modal.set(Some((Page::Settings, 0))),
        Some("environment") => s.modal.set(Some((Page::Settings, 1))),
        Some("developer") => s.developer.set(true),
        Some("collect") => {
            s.developer.set(true);
            s.tools.preview_collection();
        }
        Some("filter") => s.modal.set(Some((Page::Captions, 4))),
        Some(
            mode @ ("plugins" | "modelimport" | "plugininstall" | "pluginremove" | "pluginpicker"
            | "pluginkey" | "pluginactions"),
        ) => crate::plugins::sample(s, mode),
        Some(
            mode @ ("volckeys" | "addcloud" | "addcustom" | "addagent" | "addagentclaude" | "addagentcustom"
            | "acpready" | "acpclaude" | "llmpicker" | "customllm"),
        ) => {
            s.prefs.update(|p| {
                p.asr_keys.insert("bailian".into());
                p.asr_keys.insert("volcengine".into());
                p.asr_keys.insert("volcengine:arkApiKey".into());
                p.custom_providers.push(application::CustomProvider {
                    id: "acp-codex-demo".into(),
                    kind: "acp:codex".into(),
                    display_name: "Codex".into(),
                    endpoint: String::new(),
                    keep_loaded: true,
                    command: String::new(),
                    args: Vec::new(),
                    acp: Some(application::AcpSnapshot {
                        ready: true,
                        auth_required: false,
                        agent_name: "codex".into(),
                        agent_title: "Codex".into(),
                        agent_version: "0.42.0".into(),
                        detected_runtime: "codex-acp（本机已安装）".into(),
                        supports_image: true,
                        auth_hint: String::new(),
                        last_error: String::new(),
                        models: vec![
                            engine::cloud::wire::AcpModelInfo {
                                id: "gpt-5-codex".into(),
                                label: "GPT-5 Codex".into(),
                                default_reasoning: "medium".into(),
                                reasoning_options: vec![
                                    engine::cloud::wire::AcpModelOption {
                                        value: "low".into(),
                                        label: "Low".into(),
                                    },
                                    engine::cloud::wire::AcpModelOption {
                                        value: "medium".into(),
                                        label: "Medium".into(),
                                    },
                                    engine::cloud::wire::AcpModelOption {
                                        value: "high".into(),
                                        label: "High".into(),
                                    },
                                ],
                            },
                            engine::cloud::wire::AcpModelInfo {
                                id: "o4-mini".into(),
                                label: "o4-mini".into(),
                                default_reasoning: String::new(),
                                reasoning_options: vec![],
                            },
                        ],
                        fetched_at: Some(1_735_689_600_000),
                    }),
                });
                p.custom_providers.push(application::CustomProvider {
                    id: "acp-claude-demo".into(),
                    kind: "acp:claude".into(),
                    display_name: "Claude Code".into(),
                    endpoint: String::new(),
                    keep_loaded: false,
                    command: String::new(),
                    args: Vec::new(),
                    acp: Some(application::AcpSnapshot {
                        ready: false,
                        auth_required: true,
                        detected_runtime: "Claude CLI + npx".into(),
                        auth_hint: "请点击「登录」完成 Claude Code 账号认证".into(),
                        ..Default::default()
                    }),
                });
                if mode == "customllm" {
                    p.custom_providers.push(application::CustomProvider {
                        id: "llm-custom-demo".into(),
                        kind: "llm:custom".into(),
                        display_name: "本机 Ollama".into(),
                        endpoint: "http://localhost:11434/v1/chat/completions".into(),
                        ..Default::default()
                    });
                }
                p.sync_provider_services();
            });
            match mode {
                "customllm" => {
                    s.active_custom_provider.set(Some("llm-custom-demo".into()));
                    s.tab.set(crate::provider::CUSTOM_TAB);
                }
                "addcloud" | "addcustom" | "addagent" | "addagentclaude" | "addagentcustom" => {
                    s.modal.set(Some((Page::Models, 0)));
                }
                "acpready" => {
                    s.active_custom_provider.set(Some("acp-codex-demo".into()));
                    s.tab.set(crate::provider::CUSTOM_TAB);
                }
                "acpclaude" => {
                    s.active_custom_provider.set(Some("acp-claude-demo".into()));
                    s.tab.set(crate::provider::CUSTOM_TAB);
                }
                "llmpicker" => {
                    s.llm_picker_provider.set(Some("volcengine".into()));
                    s.modal.set(Some(crate::provider::LLM_PICKER_DIALOG));
                }
                _ => {}
            }
        }
        Some(mode @ ("source" | "language" | "bilingual" | "translatedonly" | "unsupported"))
            if page == Page::Captions =>
        {
            s.prefs.update(|p| {
                p.style.translate = true;
                p.style.translation_only = mode == "translatedonly";
                if mode == "unsupported" {
                    p.caption_languages.target = "yue".into();
                    p.caption_languages.source = "lo".into();
                }
            })
        }
        Some("benchmark" | "scene") if page == Page::Developer => benchmark::sample(s, tab == 7),
        Some("records" | "runs") if page == Page::Developer => developer::sample(s),
        Some("records") => {
            for kind in ["选区编辑", "翻译输入", "语音输入"] {
                let mut entry =
                    crate::history::Record::new(kind, "已完成", "这是一段测试文字。".into());
                entry.created_at = 1735689600;
                if kind == "语音输入" {
                    entry.source = "这是一段测试文字".into();
                    entry.spoken_ms = 3200;
                    entry.text = "这是一段侧试文字。".into();
                    entry.edit("这是一段测试文字。".into())
                }
                s.history.insert(entry, false, s.message)
            }
        }
        Some(mode @ ("learning" | "draft" | "evidence")) if page == Page::History => {
            s.prefs.update(|p| {
                p.services.push(application::Service {
                    id: "preview".into(),
                    endpoint: "https://example.com/v1".into(),
                    model: "测试模型".into(),
                    ..Default::default()
                });
                p.selection
                    .routes
                    .insert(services::DEFAULT_MODEL.into(), "preview".into());
            });
            history::preview_learning(s, mode)
        }
        Some("localcontextnotice") => {
            s.prefs.update(|p| {
                p.polish = true;
                p.selection.routes.remove(services::DICTATION_POLISH);
                p.clear_context_access();
            });
            s.modal.set(Some(crate::context_panel::NOTICE));
        }
        Some(op @ ("onlinepolish" | "contextnotice" | "redactnotice" | "contextallowed")) => {
            s.prefs.update(|p| {
                p.polish = true;
                p.services.push(application::Service {
                    id: "preview".into(),
                    endpoint: "https://example.org/v1/chat/completions".into(),
                    model: "示例模型".into(),
                    ..Default::default()
                });
                p.selection
                    .routes
                    .insert(services::DICTATION_POLISH.into(), "preview".into());
                p.clear_context_access();
                if matches!(op, "redactnotice" | "contextallowed") {
                    p.read_context =
                        crate::context::Permission::Online(p.dictation_service().unwrap().clone())
                }
            });
            if op == "contextnotice" {
                s.modal.set(Some(crate::context_panel::NOTICE));
            }
        }
        Some("tts" | "speaking") => s.prefs.update(|p| {
            p.services.push(application::Service {
                id: "preview".into(),
                endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
                model: "示例问答模型".into(),
                ..Default::default()
            });
            p.selection
                .routes
                .insert(engine::Task::Ask.usage().into(), "preview".into());
            p.assistant.auto_speak = Some("preview".into());
        }),
        Some(op @ ("askcaps" | "askvisionnotice" | "askacp" | "askacpbypass")) => {
            s.prefs.update(|p| {
                let (endpoint, model) = if matches!(op, "askacp" | "askacpbypass") {
                    ("acp:codex", "gpt-5-codex")
                } else {
                    (
                        "https://api.deepseek.com/v1/chat/completions",
                        "deepseek-flash",
                    )
                };
                p.services.push(application::Service {
                    id: "preview".into(),
                    endpoint: endpoint.into(),
                    model: model.into(),
                    ..Default::default()
                });
                p.selection
                    .routes
                    .insert(engine::Task::Ask.usage().into(), "preview".into());
                p.assistant.web_search_enabled = true;
                if op != "askvisionnotice" {
                    if let Some(svc) = p.service(engine::Task::Ask).cloned() {
                        p.grant_vision_consent(&svc, false);
                    }
                    p.assistant.screen_vision_enabled = true;
                } else {
                    p.assistant.screen_vision_enabled = false;
                }
                p.assistant.acp_workspace_dir = "D:\\Workspace\\Demo".into();
            });
            if op == "askvisionnotice" {
                s.pending_screen_notice.set(Some(
                    crate::context_panel::PendingScreenNotice::AssistantVisionToggle {
                        model_label: "Qwen3.5-Plus".into(),
                    },
                ));
                s.modal.set(Some(crate::context_panel::NOTICE));
            } else if op == "askacpbypass" {
                s.modal.set(Some(crate::template_panel::ACP_BYPASS));
            }
        }
        Some("cloud" | "defaultmodel") => s.prefs.update(|p| {
            p.services.push(application::Service {
                id: "preview".into(),
                endpoint: "https://example.com/v1/chat/completions".into(),
                model: "示例模型".into(),
                ..Default::default()
            })
        }),
        Some(
            op @ ("intent" | "intentpicker" | "intentlist" | "intentrow" | "intentopen"
            | "intentclose"),
        ) => {
            s.prefs.update(|p| {
                p.polish = true;
                p.auto_intent = true;
                if op == "intentlist" {
                    p.intent_scope.ignored = vec!["terminal.exe".into(), "editor.exe".into()];
                }
            });
            effect(move || {
                s.installed.update(|models| {
                    models.text_engine = true;
                    models.polish[application::Polish::Balanced as usize] = engine::Model::Current;
                })
            });
            if !matches!(op, "intentrow" | "intentopen") {
                s.modal.set(Some(crate::intent_panel::DIALOG));
            }
            if matches!(op, "intentopen" | "intentclose") {
                let opening = op == "intentopen";
                spawn(async move {
                    transition().await;
                    s.modal.set(opening.then_some(crate::intent_panel::DIALOG));
                });
            }
        }
        Some("sceneapps" | "scenelist") => s.modal.set(Some(crate::scenes::DIALOG)),
        Some(op @ ("polishmanage" | "polishtrash" | "polishcopy")) => {
            if op != "polishmanage" {
                s.prefs.update(|p| {
                    let i = p.polish_templates.add(Some(0));
                    if op == "polishtrash" {
                        p.polish_templates.remove(i);
                    } else {
                        p.polish_templates.active = i;
                    }
                });
            }
            s.modal.set(Some(crate::polish_panel::DIALOG))
        }
        Some(
            op @ ("snippet" | "snippetedit" | "snippettry" | "snippetsmodal" | "snippetslist"),
        ) => {
            s.prefs.update(|p| {
                p.snippets_enabled = true;
                p.snippets_homophone_match = true;
                p.snippets = vec![
                    application::Snippet {
                        id: "snip-1".into(),
                        enabled: true,
                        trigger: "公司地址".into(),
                        aliases: vec!["办公地址".into(), "邮寄地址".into()],
                        shortcut_code: "gsdz".into(),
                        content: "上海市浦东新区示例路 88 号\nA 座 12 层".into(),
                    },
                    application::Snippet {
                        id: "snip-2".into(),
                        enabled: false,
                        trigger: "日报模板".into(),
                        aliases: vec![],
                        shortcut_code: "rb".into(),
                        content: "日期：{{date}} {{weekday}}\n今日进展：".into(),
                    },
                ];
            });
            if op == "snippetsmodal" {
                s.modal.set(Some((Page::Lexicon, 3)));
            }
        }
        Some(
            op @ ("hotwordssync" | "hotwordsclear" | "hotwordsproposal" | "contextpreview"
            | "personamodal" | "personabg"),
        ) => {
            s.prefs.update(|p| {
                p.hotwords = vec![
                    application::Hotword {
                        text: "Antigravity".into(),
                        weight: 4,
                    },
                    application::Hotword {
                        text: "说吧".into(),
                        weight: 5,
                    },
                    application::Hotword {
                        text: "Qwen".into(),
                        weight: 3,
                    },
                ];
                p.context = "本次会议涉及术语：{{hotwords}}。内容为桌面端语音识别技术讨论。".into();
                p.asr_keys.insert("bailian".into());
            });
            s.lexicon.bump_list();
            if matches!(op, "hotwordssync" | "hotwordsclear" | "hotwordsproposal") {
                s.lexicon.phase.set(crate::lexicon_panel::SyncPhase::Done);
                s.lexicon.message.set("已同步到供应商".into());
                s.lexicon.results.set(vec![crate::lexicon_panel::SyncLine {
                    provider_id: "bailian".into(),
                    display_name: "阿里云百炼".into(),
                    ok: true,
                    message: "已同步 2 个词表".into(),
                }]);
            }
            if op == "hotwordsproposal" {
                s.lexicon.proposal.set(Some(crate::mcp::PersonaProposal {
                    id: "preview-1".into(),
                    created_at: 1735689600,
                    source: "mcp".into(),
                    summary: "基于近期听写记录提炼了常用技术专词与口误替换规则。".into(),
                    add_hotwords: vec!["Tauri".into(), "Spout2".into()],
                    context_template: Some("日常讨论桌面端开发、Rust、NSH 与语音识别。".into()),
                    add_replace_rules: vec![crate::mcp::ProposedReplaceRule {
                        find: "克劳德".into(),
                        replacement: "Claude".into(),
                    }],
                }));
            }
            if matches!(op, "personamodal" | "personabg") {
                s.modal.set(Some((Page::Lexicon, 0)));
            }
        }
        Some("provider") => s.modal.set(Some((Page::Models, 0))),
        Some(op @ ("dialogue" | "export" | "summary" | "speakers" | "renamespeaker")) => {
            s.media(Page::Transcript).set(Some("测试会议.wav".into()));
            let mut cues = application::parse_subtitles("1\n00:00:01,000 --> 00:00:04,000\n今天讨论新版本的测试计划。\n\n2\n00:00:05,000 --> 00:00:09,000\n先检查窗口缩放，再核对录音导出。\n\n3\n00:00:10,000 --> 00:00:14,500\n明天下午三点汇总反馈。").expect("转写样本");
            if matches!(op, "speakers" | "renamespeaker") {
                cues[0].speaker = Some("1".into());
                cues[1].speaker = Some("2".into());
                cues[2].speaker = Some("1".into());
            }
            s.transcript.replace_track(cues);
            s.transcript.recording.update(|r| {
                r.duration = 15000;
                r.stars.insert(5000);
                r.peaks = (0..150).map(|i| ((i * 37 % 83) as f32) / 100.).collect();
                if matches!(op, "speakers" | "renamespeaker") {
                    r.speaker_names.insert("1".into(), "张总".into());
                }
                if op == "summary" {
                    r.summary =
                        "会议摘要\n\n检查窗口缩放和录音导出。\n\n待办事项\n\n明天下午三点汇总反馈。"
                            .into()
                }
            });
            if op == "renamespeaker" {
                s.renaming_speaker.set(Some("2".into()));
                s.modal.set(Some(crate::transcript::RENAME_SPEAKER));
            }
        }
        Some("profiles" | "profilesexpanded") => {
            s.prefs.update(|p| {
                let mut chat = application::Profile::preset_private_chat();
                chat.shortcut_key = "alt+shift+1".into();
                let formal = application::Profile::preset_formal_writing();
                let raw = application::Profile::preset_raw();
                p.profiles = vec![chat, formal, raw];
                p.upgrade_profiles();
            });
        }
        Some("imeon") => {
            s.prefs.update(|p| {
                p.ime.enabled = true;
                p.ime.shuangpin_scheme = Some("double_pinyin_flypy".into());
                p.ime.ranking_mode = "hybrid".into();
            });
        }
        Some("devdiag") => {
            s.developer.set(true);
        }
        Some("glass") => {
            s.prefs.update(|p| p.orb.glass_enabled = true);
        }
        Some("resetmodal") => {
            s.modal.set(Some(crate::settings_ext::RESET_DATA_DIALOG));
        }
        Some("updatemodal") => {
            let wire = engine::cloud::wire::WireAvailableUpdate {
                product_id: crate::settings_ext::NSH_UPDATER_PRODUCT_ID.into(),
                channel: crate::settings_ext::NSH_UPDATER_CHANNEL.into(),
                version: "0.2.0-nsh-beta.1".into(),
                tag: "v0.2.0-nsh-beta.1".into(),
                pub_date: "2026-12-18".into(),
                prerelease: true,
                notes: "- 原生 NSH 主界面设置页与诊断工具完善\n- 加强产品隔离与安全防护\n- 优化云端多密钥与 ACP Agent 管理".into(),
                release_url: "https://github.com/henjicc/say-it/releases".into(),
                filename: "SayIt-NSH-Beta_0.2.0-nsh-beta.1_x64-setup.exe".into(),
                size_bytes: 48 * 1024 * 1024,
                sha256: "0".repeat(64),
                urls: vec!["https://github.com/henjicc/say-it/releases".into()],
            };
            s.update_check.set(crate::settings_ext::UpdateSnapshot {
                checking: false,
                checked: true,
                source: Some("cnb".into()),
                available: Some(crate::settings_ext::ReleaseInfo {
                    version: wire.version.clone(),
                    prerelease: wire.prerelease,
                    published_at: wire.pub_date.clone(),
                    body: wire.notes.clone(),
                    html_url: wire.release_url.clone(),
                }),
                wire_available: Some(wire),
                total_bytes: 48 * 1024 * 1024,
                ..Default::default()
            });
            s.modal.set(Some(crate::settings_ext::UPDATE_DIALOG));
        }
        Some("script" | "aligned") => {
            s.script.set("第一段测试字幕\n第二段测试字幕".into());
            if scenario_tag.as_deref() == Some("script") {
                s.modal.set(Some((Page::Captions, 7)));
            } else {
                let cues = application::parse_subtitles("1\n00:00:01,250 --> 00:00:03,600\n第一段测试字幕\n\n2\n00:00:04,000 --> 00:00:06,500\n第二段测试字幕").expect("时间轴");
                let [(exact, exact_meta), (corrected, corrected_meta)] = application::align(
                    &cues,
                    &[],
                    &s.script.get_untracked(),
                    &s.script.get_untracked(),
                    s.prefs.with_untracked(|p| p.line_width()),
                )
                .expect("对齐预览");
                s.captions.replace_track(exact);
                s.captions
                    .recording
                    .update(|r| r.alignment = Some((0, corrected, exact_meta, corrected_meta, 0)));
            }
        }
        Some("scene") if page == Page::Captions => {
            s.broadcast
                .scenes
                .set(vec!["测试场景".into(), "备用场景".into()]);
            s.prefs.update(|p| p.broadcast.mode = 1);
        }
        Some("obsposition") => {
            s.prefs.update(|p| p.broadcast.mode = 1);
            s.modal.set(Some((Page::Captions, 6)));
        }
        Some("spout" | "obs") => {
            let spout = std::env::args().nth(11).as_deref() == Some("spout");
            s.prefs
                .update(|p| p.broadcast.mode = if spout { 2 } else { 1 });
        }
        Some("track" | "presets" | "captionexport" | "cueedit" | "cueinsert" | "cuewave") => {
            let doc = s.caption_document(s.tab.get_untracked());
            doc.replace_track(application::parse_subtitles("1\n00:00:01,250 --> 00:00:03,600\n第一段测试字幕\n\n2\n00:00:04,000 --> 00:00:06,500\n第二段测试字幕").expect("字幕预览样本"));
            let preview = std::env::args().nth(11);
            if tab == 2 {
                doc.recording
                    .update(|r| r.subtitle_file = Some("字幕示例.srt".into()));
            }
            if preview.as_deref() == Some("cueinsert") {
                doc.insert_below(0, s.message);
            }
            if preview.as_deref() == Some("cueedit") {
                doc.edit.set(Some(state::CueEdit {
                    insert: false,
                    index: 0,
                    start: "1250".into(),
                    end: "3600".into(),
                    text: "第一段测试字幕".into(),
                }));
            }
            if preview.as_deref() == Some("cuewave") {
                doc.recording.update(|r| {
                    r.duration = 6500;
                    r.peaks = (0..128)
                        .map(|i| 0.65 * (i as f32 * 0.21).sin().abs())
                        .collect();
                })
            }
        }
        Some("model" | "detail" | "language") if page == Page::Assistant => s.more.set(true),
        Some("real") if page == Page::Captions => s.floating.set(true),
        Some("template" | "templates" | "source" | "trial" | "manage")
            if page == Page::Assistant && tab < 3 =>
        {
            s.more.set(true);
            if std::env::args().nth(11).as_deref() == Some("manage") {
                s.modal.set(Some((Page::Assistant, tab)))
            }
        }
        Some("compose") if page == Page::Assistant => {
            s.composing.set(true);
            s.more.set(true);
            s.assistant.replace("这是用于检查输入框的示例。".into());
        }
        Some(
            key @ ("liveidle" | "livelanguage" | "liverun" | "livepreset" | "liveexport"
            | "liveobs" | "liveexpand" | "livecollapse"),
        ) if page == Page::Assistant && tab == 3 => {
            s.more.set(true);
            crate::interpret::sample(s, key);
        }
        Some("interpret" | "interpreten") if page == Page::Assistant && tab == 3 => {
            s.more.set(true);
            s.modal.set(Some((Page::Assistant, 3)))
        }
        Some("assistantkey") => {
            s.more.set(true);
            s.prefs.update(|p| {
                p.assistant_keys = [
                    "ctrl+shift+u".into(),
                    "ctrl+shift+e".into(),
                    "ctrl+shift+j".into(),
                ]
            });
            effect(move || {
                s.installed.update(|models| {
                    models.speech[0] = true;
                    models.text_engine = true;
                    models.polish[application::Polish::Balanced as usize] = engine::Model::Current;
                })
            });
        }
        Some("shortcut") if page == Page::Captions => {
            s.prefs.update(|p| p.caption_key = "mod+alt+k".into())
        }
        Some("shortcut") => s.recording_key.set(Some(0)),
        Some("backup") => s.prefs.update(|p| {
            p.shortcuts.0.push(application::Binding {
                key: "ctrl+alt+k".into(),
                hold: cfg!(windows),
            })
        }),
        Some("history") => s.modal.set(Some((Page::History, 0))),
        Some("historysettings") => s.modal.set(Some(crate::history::SETTINGS_DIALOG)),
        Some("rules") => s.modal.set(Some((Page::Lexicon, 1))),
        Some("persona") => s.modal.set(Some((Page::Lexicon, 0))),
        Some(name) if name.starts_with("guide") => s.modal.set(Some(crate::onboarding::DIALOG)),
        Some("switchmode") => {
            spawn(async move {
                transition().await;
                s.switch_execution(application::ExecutionMode::Local);
            });
        }
        Some("navigate" | "switchtab") => {
            let navigation = std::env::args_os().nth(11).is_some_and(|v| v == "navigate");
            if navigation {
                s.go(if page == Page::Dictation {
                    Page::Settings
                } else {
                    Page::Dictation
                });
            } else {
                s.tab.set(if tab == 0 && panels::tabs(page).len() > 1 {
                    1
                } else {
                    0
                });
            }
            spawn(async move {
                transition().await;
                s.go(page);
                s.tab.set(tab);
                if page == Page::Assistant {
                    s.more.set(tab != 0)
                }
            });
        }
        Some("try") => s.trying.set(true),
        Some("processing") => {
            s.trying.set(true);
            s.busy.set(Some((page, Activity::Processing)))
        }
        Some("result") => {
            s.trying.set(true);
            s.document(page).replace("下午三点开会，记得带周报".into())
        }
        _ => {}
    }
    if scenario_tag.as_deref() == Some("orbmenu") {
        return view()
            .flex_1()
            .bg(rgb(theme().stage))
            .items_center()
            .justify_center()
            .child(crate::orb_menu::body(s, || {}, || {}))
            .into_element();
    }
    workspace::workspace(s).into_element()
}

pub fn render_snapshot(entry: Instant) -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(2).ok_or("需要 PNG 输出路径")?;
    if std::env::args_os().nth(3).is_some_and(|v| v == "phone")
        && std::env::args_os().nth(4).is_some_and(|v| v != "dictation")
    {
        return Err("手机预览仅支持文本处理首页".into());
    }
    let size = match std::env::args().nth(3).as_deref() {
        Some("phone" | "narrow") => (390, 844),
        Some("pro" | "simple") | None => (1060, 720),
        Some("answer" | "indicator") => (0, 0),
        Some("recorder") => (260, 160),
        Some("compact") => (720, 600),
        _ => return Err("无效的预览模式".into()),
    };
    let measure = std::env::args_os()
        .nth(12)
        .is_some_and(|v| v == "--measure");
    if measure
        && (sample_time().is_some()
            || std::env::args_os().nth(3).is_none_or(|v| v != "simple")
            || std::env::args_os().nth(4).is_none_or(|v| v != "dictation"))
    {
        return Err("首帧计时只支持静态简易听写首页".into());
    }
    // 本进程不进入正式入口，不能激活主窗口、注册托盘或接管单实例。
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
    }
    let result = if matches!(std::env::args().nth(3).as_deref(), Some("answer" | "indicator")) {
        crate::answer::snapshot(
            std::env::args_os().nth(3).is_some_and(|v| v == "indicator"),
            std::env::args_os().nth(5).is_some_and(|v| v == "dark"),
            std::env::args().nth(11).as_deref(),
            std::env::args_os().nth(10).is_some_and(|v| v == "busy"),
            sample_time(),
        )
    } else if measure {
        // 新建 HWND 以排除复用上一帧的可能。两次都走相同的隐藏和标题栏初始化流程。
        render(size, Some(("first", entry))).and_then(|frame| {
            drop(frame);
            render(size, Some(("reopen", Instant::now())))
        })
    } else {
        render(size, None)
    };
    unsafe {
        OleUninitialize();
    }
    let (pixels, w, h) = result?;
    let mut out = png::Encoder::new(BufWriter::new(File::create_new(path)?), w, h);
    out.set_color(png::ColorType::Rgba);
    let mut writer = out.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}

fn has_body(pixels: &[u8], width: u32, height: u32) -> bool {
    // 简易听写首页两栏均需出现正文或控件。系统标题栏和空白背景不算首帧。
    let w = width as usize;
    let h = height as usize;
    [(5, 37), (45, 93)].into_iter().all(|(left, right)| {
        let mut low = 255u8;
        let mut high = 0u8;
        for y in (h / 8..h * 9 / 10).step_by(4) {
            for x in (w * left / 100..w * right / 100).step_by(4) {
                let green = pixels[(y * w + x) * 4 + 1];
                low = low.min(green);
                high = high.max(green);
                if high - low > 60 {
                    return true;
                }
            }
        }
        false
    })
}

fn report_metric(
    kind: &str,
    entry: Instant,
    mounted: Instant,
    first: Instant,
) -> windows::core::Result<()> {
    use windows::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    memory.cb = std::mem::size_of_val(&memory) as u32;
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            std::ptr::addr_of_mut!(memory).cast(),
            memory.cb,
        )?;
    }
    println!(
        "NSH_METRIC {}",
        serde_json::json!({
            "kind": kind,
            "entry_ms": (first - entry).as_millis(),
            "content_ms": (first - mounted).as_millis(),
            "working_set": memory.WorkingSetSize,
            "private_bytes": memory.PrivateUsage,
            "peak_working_set": memory.PeakWorkingSetSize,
        })
    );
    Ok(())
}

fn render(
    size: (i32, i32),
    metric: Option<(&str, Instant)>,
) -> Result<(Vec<u8>, u32, u32), Box<dyn Error>> {
    let id = "com.henjicc.sayit.nshbeta.preview";
    let app = AppView::new(
        None,
        AppOptions {
            app_id: id.into(),
            appearance: if std::env::args_os().nth(5).is_some_and(|v| v == "dark") {
                Appearance::Dark
            } else {
                Appearance::Light
            },
            skip_taskbar: true,
            size,
            ..Default::default()
        },
    )?;
    let hwnd = app.hwnd();
    // DWM 隐藏后才让 NSH 绘制。隐藏失败直接返回，避免窗口干扰用户。
    unsafe {
        let yes = 1i32;
        DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&yes as *const i32).cast(), 4)?;
        SetWindowPos(
            hwnd,
            None,
            GetSystemMetrics(SM_XVIRTUALSCREEN) - size.0 * 4,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
    }
    // 隐藏期间切换无系统标题栏，NSH 会保持原客户区尺寸。显示后切换会多出系统标题栏的高度。
    if !matches!(
        std::env::args().nth(3).as_deref(),
        Some("phone" | "recorder" | "indicator")
    ) {
        app.load(Root::new::<PreviewFrame>(|| ()).app_id(id).into());
        let deadline = Instant::now() + Duration::from_secs(5);
        while unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_NOACTIVATE.0 as isize == 0 {
            if Instant::now() >= deadline {
                return Err("预览标题栏未就绪".into());
            }
            pump();
            std::thread::sleep(Duration::from_millis(2));
        }
        app.stop();
    }
    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize,
        );
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        )?;
    }
    // NSH 在窗口位置变化时把锚定菜单分派给独立 HWND。等客户区和位置确定后再挂载内容，
    // 保持所有浮层在本次 PrintWindow 的客户区内。
    let mounted = Instant::now();
    app.load(Root::new::<Preview>(|| ()).app_id(id).into());
    let start = Instant::now();
    let sample = sample_time();
    let timed_transition = matches!(
        std::env::args().nth(11).as_deref(),
        Some(
            "navigate"
                | "switchtab"
                | "guideslide"
                | "switchmode"
                | "intentopen"
                | "intentclose"
                | "liveexpand"
                | "livecollapse"
        )
    );
    let deadline = start + sample.unwrap_or_default() + Duration::from_secs(6);
    let mut previous = None;
    let result: Result<_, Box<dyn Error>> = loop {
        pump();
        if Instant::now() > deadline {
            break Err("预览窗口未产生稳定画面".into());
        }
        std::thread::sleep(Duration::from_millis(if metric.is_some() { 2 } else { 12 }));
        let elapsed = if timed_transition && sample.is_some_and(|d| d >= Duration::from_millis(400))
        {
            let Some(at) = TRANSITION.get() else {
                continue;
            };
            Duration::from_millis(400) + at.elapsed()
        } else {
            start.elapsed()
        };
        if let Some((kind, entry)) = metric {
            let frame = capture(hwnd)?;
            if has_body(&frame.0, frame.1, frame.2) {
                report_metric(kind, entry, mounted, Instant::now())?;
                break Ok(frame);
            }
            continue;
        }
        if elapsed < sample.unwrap_or(Duration::from_millis(600)) {
            continue;
        }
        let frame = capture(hwnd)?;
        if frame.0.chunks_exact(4).any(|p| p[..3] != frame.0[..3]) {
            if sample.is_some() || previous.as_ref() == Some(&frame) {
                break Ok(frame);
            }
            previous = Some(frame);
        }
    };
    app.stop();
    unsafe {
        DestroyWindow(hwnd)?;
    }
    // PrintWindow 返回 BGRA，待画面选定再转换，避免将逐像素导出成本算入计时。
    let (mut pixels, w, h) = result?;
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Ok((pixels, w, h))
}

fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn capture(hwnd: HWND) -> Result<(Vec<u8>, u32, u32), Box<dyn Error>> {
    // HWND 由本进程的 AppView 创建。只请求该窗口的客户区，不读取桌面像素。
    unsafe {
        let mut area = RECT::default();
        GetClientRect(hwnd, &mut area)?;
        let (w, h) = (area.right, area.bottom);
        if w <= 0 || h <= 0 {
            return Err("没有预览区域".into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, bitmap.into());
        let printed = !old.is_invalid() && PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(3)).as_bool();
        let pixels = printed.then(|| {
            std::slice::from_raw_parts(bits as *const u8, w as usize * h as usize * 4).to_vec()
        });
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        Ok((pixels.ok_or("无法读取预览画面")?, w as u32, h as u32))
    }
}
