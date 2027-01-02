use super::*;
use Page::*;
use application::Export;
use nsh_core::LiveRegion;
use panels::{controls, primary, tabs};

#[derive(Debug, Clone, PartialEq, Eq)]
enum WindowDrop {
    Sayit(Vec<std::path::PathBuf>),
    Media(Page, std::path::PathBuf),
    Captions(std::path::PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropHint {
    Sayit,
    Media(Page),
    Captions,
}

impl WindowDrop {
    fn hint(&self) -> DropHint {
        match self {
            Self::Sayit(_) => DropHint::Sayit,
            Self::Media(page, _) => DropHint::Media(*page),
            Self::Captions(_) => DropHint::Captions,
        }
    }
}

fn has_ext(path: &std::path::Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| allowed.iter().any(|a| ext.eq_ignore_ascii_case(a)))
}

pub(crate) fn has_sayit_uri(uris: &[String]) -> bool {
    uris.iter()
        .any(|u| u.to_ascii_lowercase().ends_with(".sayit"))
}

pub(crate) fn collect_sayit_paths(uris: &[String]) -> Vec<std::path::PathBuf> {
    uris.iter()
        .filter_map(|u| nsh_core::access::file_url_path(u))
        .filter(|p| has_ext(p, &["sayit"]))
        .collect()
}

pub(crate) fn enqueue_sayit_drop(s: Studio, sayit_paths: Vec<std::path::PathBuf>) {
    if sayit_paths.is_empty() {
        return;
    }
    if s.busy.get_untracked().is_some() || s.file_busy.get_untracked().is_some() {
        s.message.set("请先结束当前任务后再安装 .sayit 包".into());
        return;
    }
    s.plugins.enqueue_inspect(s, sayit_paths);
}

fn classify_window_drop(
    page: Page,
    tab: usize,
    paths: Vec<std::path::PathBuf>,
) -> Option<WindowDrop> {
    let sayit: Vec<std::path::PathBuf> = paths
        .iter()
        .filter(|p| has_ext(p, &["sayit"]))
        .cloned()
        .collect();
    if !sayit.is_empty() {
        return Some(WindowDrop::Sayit(sayit));
    }
    let path = paths.into_iter().next()?;
    match page {
        Transcript if crate::engine::cloud::is_supported_media_extension(&path) => {
            Some(WindowDrop::Media(Transcript, path))
        }
        Captions if has_ext(&path, &["srt", "vtt"]) => Some(WindowDrop::Captions(path)),
        Captions if crate::engine::cloud::is_supported_media_extension(&path) => {
            Some(WindowDrop::Media(Captions, path))
        }
        Models if tab == 3 && crate::engine::cloud::is_supported_media_extension(&path) => {
            Some(WindowDrop::Media(Models, path))
        }
        _ => None,
    }
}

fn drag_paths(uris: &[String]) -> Vec<std::path::PathBuf> {
    uris.iter()
        .map(|u| nsh_core::access::file_url_path(u).unwrap_or_else(|| std::path::PathBuf::from(u)))
        .collect()
}

fn is_settings_directory(page: Page) -> bool {
    !matches!(page, Dictation | Captions | Transcript | Assistant)
}

fn workspace_nav_page(mode: Layout, page: Page) -> Page {
    if mode != Layout::Pro && is_settings_directory(page) {
        Settings
    } else {
        page
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsPane {
    Category(panels::SimpleSettingsTab),
    Other(Page),
}

impl SettingsPane {
    fn from_state(page: Page, tab: usize) -> Self {
        panels::SimpleSettingsTab::from_state(page, tab)
            .map_or(Self::Other(page), Self::Category)
    }

    fn rank(self) -> usize {
        match self {
            Self::Category(cat) => cat.index(),
            Self::Other(_) => panels::SIMPLE_SETTINGS.len(),
        }
    }

    fn motion(last: Self, next: Self, compact: bool) -> SlideMotion {
        let forward = next.rank() > last.rank();
        if compact {
            SlideMotion::Horizontal(forward)
        } else {
            SlideMotion::Vertical(forward)
        }
    }
}

// 弹窗与角标只依赖语言、配色、明暗与毛玻璃开关；通过 Memo 去重，避免修改其他业务设置
// （如插件更新、开关切换）时重建整层 overlay 并重放淡入动画导致闪动。
fn overlay_appearance(
    s: Studio,
) -> Memo<(crate::i18n::Locale, crate::application::Colors, bool, bool)> {
    computed(move || {
        let (locale, colors, glass) = s.prefs.with(|p| {
            (
                crate::i18n::resolve(&p.ui_locale),
                p.colors,
                p.orb.glass_enabled,
            )
        });
        (locale, colors, dark(), glass)
    })
}

fn navigation_motion(
    (last_mode, last_page, _): (Layout, Page, bool),
    (mode, page, detail): (Layout, Page, bool),
) -> SlideMotion {
    let rank = |p| {
        [
            Dictation, Assistant, Captions, Transcript, Models, Lexicon, Developer, History,
            Settings,
        ]
        .iter()
        .position(|&v| v == p)
        .unwrap_or_default()
    };

    if last_mode != mode {
        // 对齐主分支 App.tsx：窗口初次布局、缩放或切换简易/专业布局不做整窗横滑动画。
        SlideMotion::None
    } else if page == last_page {
        SlideMotion::Horizontal(detail)
    } else if mode == Layout::Pro {
        SlideMotion::Vertical(rank(page) > rank(last_page))
    } else {
        SlideMotion::Main((page as usize) > (last_page as usize))
    }
}

pub fn workspace(s: Studio) -> View {
    shortcuts::bind(s, false);
    about::observe_environment(s);
    let alerts = init_alert_state(s);
    effect(move || {
        s.system_alert_open.set(alerts.active_alert.get().is_some());
    });
    cleanup(move || {
        let _ = s.system_alert_open.try_set(false);
    });
    effect(move || {
        if s.recording_key.get().is_some()
            || s.modal.get().is_some()
            || s.system_alert_open.get()
            || s.shortcut_conflict.get().is_some()
        {
            return;
        }
        on_key("mod+shift+m", move |_| s.prefs.update(|p| p.pro = !p.pro));
        on_key("mod+shift+h", move |_| show_history(s));
        for (key, page) in shortcuts::NAVIGATION {
            on_key(key, move |_| s.go(page))
        }
    });
    let palette = computed(move || s.prefs.with(|p| p.colors));
    let locale = computed(move || crate::i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone())));
    let split = signal(
        s.prefs
            .with_untracked(|p| p.split_width.unwrap_or(420) as f32),
    );
    let short = computed(move || s.width.get() < 820.);
    let drag_hint = signal(None::<DropHint>);
    let settings_btn_ref = element_ref();
    let static_stack_h = signal(0f32);
    // 自动 3 秒消退普通提示，报错保留至手动关闭（对齐 ui/src/components/ui/Toast.tsx）。
    let toast_gen = stored(0u64);
    effect(move || {
        let _seq = s.message_seq.get();
        let msg = s.message.get();
        if msg.is_empty() {
            return;
        }
        let is_err = match s.toast_tone.get_untracked() {
            Some((ref m, crate::state::ToastTone::Err)) if m == &msg => true,
            Some((ref m, crate::state::ToastTone::Info)) if m == &msg => false,
            _ => is_error_toast(&msg),
        };
        let gen_now = toast_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        if !is_err {
            spawn(async move {
                timer(std::time::Duration::from_millis(3000)).await;
                if toast_gen.get() == gen_now {
                    let _ = s.message.try_set(String::new());
                    let _ = s.toast_tone.try_set(None);
                    s.toast_action.replace(None);
                }
            });
        }
    });
    let glass = computed(move || {
        s.prefs
            .with(|p| (p.orb.glass_enabled, p.orb.glass_tint, p.orb.glass_material.clone()))
    });
    view()
        .flex_1()
        .flex_col()
        .relative()
        .p_safe_area()
        .font_family(FONT)
        .windows_backdrop(move || {
            glass
                .get()
                .0
                .then(nsh_core::WindowsBackdrop::default)
        })
        .macos_backdrop(move || {
            let (enabled, _, mat) = glass.get();
            enabled.then(|| {
                let mut b = nsh_core::MacOsBackdrop::default();
                b.material = match mat.as_str() {
                    "hudWindow" | "hud" => nsh_core::MacOsBackdropMaterial::HudWindow,
                    "popover" | "content" => nsh_core::MacOsBackdropMaterial::Popover,
                    "underWindow" | "underWindowBackground" => {
                        nsh_core::MacOsBackdropMaterial::WindowBackground
                    }
                    _ => nsh_core::MacOsBackdropMaterial::Sidebar,
                };
                b.blending = nsh_core::MacOsBackdropBlending::BehindWindow;
                b.state = nsh_core::MacOsBackdropState::Active;
                b
            })
        })
        .on_layout(move |b: &Bounds<Points>| {
            if b.size.width.0 > 0. {
                s.width.set(b.size.width.0);
            }
        })
        .on_file_drag_enter(move |e: &FileDragEvent| {
            if s.system_alert_open.get_untracked() {
                drag_hint.set(None);
                return;
            }
            let paths = drag_paths(&e.uris);
            let layout = s.layout.get_untracked();
            let tab = s.tab.get_untracked();
            let hint = classify_window_drop(s.page.get_untracked(), tab, paths)
                .map(|d| d.hint())
                .filter(|hint| {
                    matches!(hint, DropHint::Sayit)
                        || (s.modal.get_untracked().is_none()
                            && match hint {
                                DropHint::Media(page) => !s.page_locked_untracked(*page),
                                DropHint::Captions => {
                                    !s.page_locked_untracked(Captions)
                                        && (layout != Layout::Pro || tab == 7)
                                }
                                DropHint::Sayit => true,
                            })
                });
            drag_hint.set(hint);
        })
        .on_file_drag_leave(move || drag_hint.set(None))
        .on_file_drop(move |e: &FileDropEvent| {
            drag_hint.set(None);
            if s.system_alert_open.get_untracked() {
                return;
            }
            let paths: Vec<std::path::PathBuf> = e
                .uris
                .iter()
                .filter_map(|u| nsh_core::access::file_url_path(u))
                .collect();
            match classify_window_drop(s.page.get_untracked(), s.tab.get_untracked(), paths) {
                Some(WindowDrop::Sayit(sayit_paths)) => enqueue_sayit_drop(s, sayit_paths),
                Some(WindowDrop::Captions(path)) => {
                    if s.modal.get_untracked().is_some() {
                        return;
                    }
                    if s.layout.get_untracked() == Layout::Pro {
                        if s.tab.get_untracked() == 7 {
                            crate::script::import_path(s, path);
                        } else {
                            s.message.set(
                                "当前页面不支持导入字幕文件，请切换到「按文稿对齐」或简单模式「字幕编辑」"
                                    .into(),
                            );
                        }
                        return;
                    }
                    if s.page_locked_untracked(Captions) {
                        s.message.set("请先结束当前任务".into());
                        return;
                    }
                    if s.tab.get_untracked() != 2 {
                        select_tab(s, 2);
                    }
                    s.open_captions(path);
                }
                Some(WindowDrop::Media(Models, path)) => {
                    if s.modal.get_untracked().is_some() || s.page_locked_untracked(Models) {
                        return;
                    }
                    if !s.prefs.with_untracked(|p| p.comparison.upload) {
                        s.prefs.update(|p| p.comparison.upload = true);
                    }
                    s.select_media(Models, path);
                }
                Some(WindowDrop::Media(page, path)) => {
                    if s.modal.get_untracked().is_some() {
                        return;
                    }
                    if s.page_locked_untracked(page) {
                        s.message.set("请先结束当前任务".into());
                        return;
                    }
                    if page == Transcript
                        && s.tab.get_untracked() == 1
                        && s.busy.get_untracked().is_none()
                        && s.meeting_state.get_untracked().is_none()
                    {
                        select_tab(s, 0);
                    } else if page == Captions
                        && !matches!(s.tab.get_untracked(), 0 | 7)
                        && s.busy.get_untracked().is_none()
                    {
                        select_tab(s, 0);
                    }
                    s.select_media(page, path);
                }
                None => {}
            }
        })
        .child(dynamic(move || {
            crate::i18n::set_active(locale.get());
            let (glass_on, glass_tint, _) = glass.get();
            let colors = palette.get();
            nsh_core::element::provide_context(Theme::resolve_with_glass(
                colors,
                dark(),
                glass_on,
            ));
            let t = theme();
            let root_bg = if glass_on {
                // 对齐 ui/src/store/useThemeStore.ts:60-65, 349-354, 397-402：
                // followAccent（colors.soft）使用 #F8FAFC / #05070B 混色基底；custom 模式为空或相反色调回落 #F8F9FB / #121212。
                let base_raw = if colors.soft {
                    if dark() { 0x05070b } else { 0xf8fafc }
                } else if let Some(bg_c) = colors.background
                    && widgets::same_tone(bg_c, dark())
                {
                    bg_c
                } else if dark() {
                    0x111113
                } else {
                    0xfafafb
                };
                let glass_color = widgets::mix(colors.accent, base_raw, if dark() { 0.97 } else { 0.98 });
                let alpha = (glass_tint.clamp(0, 40) as u32 * 255) / 100;
                rgba((glass_color << 8) | alpha)
            } else {
                rgb(t.bg)
            };
            view()
                .flex_1()
                .flex_col()
                .relative()
                .bg(root_bg)
                .child(when(
                    move || cfg!(windows) || s.modal.get() != Some(crate::onboarding::DIALOG),
                    move || {
                        dynamic(move || {
                            toolbar(
                                s,
                                s.page.get(),
                                s.layout.get(),
                                short.get(),
                                settings_btn_ref,
                            )
                        })
                    },
                ))
                .child(when(
                    move || s.modal.get() != Some(crate::onboarding::DIALOG),
                    move || {
                        view()
                            .flex_1()
                            .min_h(px(0.))
                            .flex_row()
                            .child(when(
                                move || s.layout.get() == Layout::Pro,
                                move || dynamic(move || rail(s, s.page.get())),
                            ))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .min_h(px(0.))
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(cross_slide(
                                        true,
                                        move || {
                                            let mode = s.layout.get();
                                            let page = workspace_nav_page(mode, s.page.get());
                                            (
                                                mode,
                                                page,
                                                page == Assistant
                                                    && mode != Layout::Pro
                                                    && s.more.get(),
                                            )
                                        },
                                        navigation_motion,
                                        move |(mode, page, detail)| {
                                            let body = if page == Assistant
                                                && mode != Layout::Pro
                                                && !detail
                                            {
                                                panels::more(s)
                                            } else if mode != Layout::Pro && page == Settings {
                                                settings_shell(s, mode, split)
                                            } else {
                                                workspace_body(s, page, mode, split, None)
                                            };
                                            if glass_on {
                                                body.bg(rgba(0))
                                            } else {
                                                body.bg(rgb(t.bg))
                                            }
                                        },
                                    )),
                            )
                    },
                ))
        }))
        // 弹窗、系统提醒、右下角提示栈与拖放遮罩独立挂载在调色板重建边界之外，避免调色时销毁已打开弹窗与提示。
        .child(dialog(s))
        .child(system_alert_modal(s, alerts))
        .child(shortcut_conflict_overlay(s))
        .child(pro_mode_tip(s, settings_btn_ref, alerts.active_alert))
        .child(corner_static_cards(s, alerts, static_stack_h))
        .child(corner_toast_overlay(s, static_stack_h))
        .child(when(
            move || drag_hint.get().is_some() && !s.system_alert_open.get(),
            move || {
                crate::i18n::set_active(locale.get());
                let t = Theme::resolve_with_glass(palette.get(), dark(), glass.get().0);
                nsh_core::element::provide_context(t);
                let (art, heading_text, sub_text) = match drag_hint.get_untracked().unwrap_or(DropHint::Sayit) {
                    DropHint::Sayit => (
                        crate::plugins::ICON,
                        "松开以安装说吧插件",
                        "支持 .sayit 插件包和模型包",
                    ),
                    DropHint::Captions => (
                        IMPORT,
                        "松开以导入字幕文件",
                        "支持 SRT、VTT 字幕文件",
                    ),
                    DropHint::Media(Transcript) => (
                        IMPORT,
                        "松开以导入音视频文件",
                        "用于文件转写",
                    ),
                    DropHint::Media(Captions) => (
                        IMPORT,
                        "松开以导入音视频文件",
                        "用于生成字幕",
                    ),
                    DropHint::Media(_) => (
                        IMPORT,
                        "松开以导入对比音频",
                        "用于模型对比识别",
                    ),
                };
                overlay()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba((t.accent << 8) | 0x1a))
                    .items_center()
                    .justify_center()
                    .pointer_events(PointerEvents::None)
                    .child(
                        view()
                            .px(px(36.))
                            .py(px(28.))
                            .rounded(px(10.))
                            .border_2()
                            .border_color(rgb(t.accent))
                            .bg(t.overlay_bg())
                            .when(t.glass, |v| v.backdrop_blur(px(12.)))
                            .shadow(menu_shadow())
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .child(glyph(art, t.accent, 28.))
                            .child(
                                line(heading_text, 15., t.fg)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(line(sub_text, 12.5, t.subtle)),
                    )
            },
        ))
}

pub(super) fn select_tab(s: Studio, tab: usize) {
    if s.page.get_untracked() == Captions && !s.finish_caption() {
        return;
    }
    if s.page.get_untracked() == Captions
        && s.busy.get_untracked() != Some((Captions, Activity::Mic))
        && !s.interpreting.sync.get_untracked()
    {
        let keep_preview = if s.layout.get_untracked() == Layout::Pro {
            matches!(tab, 1 | 3 | 4 | 5 | 6)
        } else {
            tab == 1
        };
        if !keep_preview {
            s.floating.set(false);
        }
    }
    if s.busy.get_untracked().is_none() {
        s.trying.set(false);
        s.draft.text.set(String::new());
    }
    s.tab.set(tab);
}
fn select_simple_settings(s: Studio, cat: panels::SimpleSettingsTab) {
    let item = cat.item();
    nsh_core::element::batch(|| {
        if s.try_go(item.page) && item.page != Models {
            select_tab(s, item.section_tab);
        }
    });
}

// 简易模式设置外框（宽窗口左侧目录 + 窄窗口顶部六标签，共用 panels::SIMPLE_SETTINGS）。
fn settings_shell(s: Studio, mode: Layout, split: Signal<f32>) -> View {
    let t = theme();
    let compact = mode == Layout::Single;
    let last_pane = stored(SettingsPane::from_state(
        s.page.get_untracked(),
        s.tab.get_untracked(),
    ));
    let pane = computed(move || {
        let page = s.page.get();
        if s.layout.get() == mode && is_settings_directory(page) {
            last_pane.replace(SettingsPane::from_state(page, s.tab.get()));
        }
        last_pane.get()
    });
    let body = view()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .overflow_hidden()
        .child(cross_slide(
            true,
            move || pane.get(),
            move |last, next| SettingsPane::motion(last, next, compact),
            move |selected| {
                let page_body = match selected {
                    SettingsPane::Category(panels::SimpleSettingsTab::Models) => {
                        workspace_body(s, Models, mode, split, None)
                    }
                    SettingsPane::Category(cat) => {
                        workspace_body(s, Settings, mode, split, Some(cat.item().section_tab))
                    }
                    SettingsPane::Other(p) => workspace_body(s, p, mode, split, None),
                };
                page_body.bg(t.canvas_bg())
            },
        ));
    if compact {
        return view()
            .flex_1()
            .flex_col()
            .min_h(px(0.))
            .overflow_hidden()
            .child(
                view()
                    .flex_none()
                    .px(px(18.))
                    .pt(px(20.))
                    .pb(px(4.))
                    .child(heading("设置").mb(px(12.)))
                    .child(segments(
                        &panels::SIMPLE_SETTINGS_LABELS,
                        move || pane.get().rank().min(panels::SIMPLE_SETTINGS.len() - 1),
                        move |i| {
                            select_simple_settings(s, panels::SimpleSettingsTab::from_index(i))
                        },
                    )),
            )
            .child(body);
    }
    view()
        .flex_1()
        .flex_row()
        .min_h(px(0.))
        .overflow_hidden()
        .child(settings_nav(s, pane))
        .child(body)
}

fn workspace_body(
    s: Studio,
    page: Page,
    mode: Layout,
    split: Signal<f32>,
    pinned_tab: Option<usize>,
) -> View {
    let target = search::Target::new(s.search_hit);
    #[cfg(windows)]
    if s.preview
        && let Some(
            kind @ ("lab" | "tuning" | "templates" | "trial" | "injection" | "track" | "cuewave"
            | "cueedit" | "cueinsert" | "presets"),
        ) = std::env::args().nth(11).as_deref()
        && (mode == Layout::Pro || !matches!(kind, "track" | "cuewave" | "cueedit" | "cueinsert" | "presets"))
    {
        let y = if !matches!(kind, "tuning" | "templates") {
            2000.
        } else {
            415.
        };
        spawn(async move {
            timer(std::time::Duration::from_millis(200)).await;
            target.scroll.scroll_to(point(px(0.), px(y)), false);
        });
    }
    let t = theme();
    let compact = mode == Layout::Single;
    let pro = mode == Layout::Pro;
    let work = matches!(page, Dictation | Captions | Transcript | Assistant);
    let dual = mode == Layout::Split && work;
    let directory = mode == Layout::Split && !work;
    let model_directory = page == Models;
    let master_detail = pro || model_directory;
    let show_directory = signal(s.preview && std::env::args().nth(11).as_deref() == Some("sources"));
    let last_tab = stored(pinned_tab.unwrap_or_else(|| s.tab.get_untracked()));
    let tab = computed(move || {
        if let Some(fixed) = pinned_tab {
            return fixed;
        }
        if s.page.get() == page && s.layout.get() == mode {
            let selected = s.tab.get();
            last_tab.replace(if !master_detail && selected >= tabs(page).len() {
                0
            } else {
                selected
            });
        }
        last_tab.get()
    });
    if (master_detail || directory) && pinned_tab.is_none() {
        effect(move || {
            let _ = tab.get();
            target.scroll.scroll_to(point(px(0.), px(0.)), false);
        });
    }
    let pad = if model_directory && !compact {
        40.
    } else if directory {
        36.
    } else if compact {
        18.
    } else if page == History {
        32.
    } else if dual {
        PAD
    } else {
        40.
    };

    let available = signal(640f32);
    let in_simple_settings = !pro && matches!(page, Settings | Models);
    let form = view()
        .w_full()
        .when(!dual, |v| {
            v.max_w(px(if matches!(page, History | Developer) {
                920. + 2. * pad
            } else if directory && !model_directory {
                632.
            } else {
                820.
            }))
        })
        .flex_col()
        .px(px(pad))
        .pt(px(if compact && in_simple_settings {
            4.
        } else if directory && !model_directory {
            24.
        } else {
            20.
        }))
        .pb(px(if master_detail { 40. } else { 24. }))
        .when(directory && !model_directory, |v| {
            v.child(dynamic(move || {
                heading(if page == Settings {
                    tabs(Settings)[tab.get()]
                } else {
                    page.name()
                })
                .mb(px(10.))
            }))
        })
        .when(compact && !work && page != Settings, |v| {
            v.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .mb(px(if model_directory { 12. } else { 18. }))
                    .child(if model_directory {
                        button(page.name(), false, move || show_directory.set(true))
                            .child(glyph(DOWN, t.muted, 14.))
                    } else {
                        view().child(heading(page.name()))
                    })
                    .when(compact && page == Lexicon, |v| {
                        v.child(button("返回设置", false, move || s.go(Settings)))
                    }),
            )
        })
        .when(
            !master_detail
                && page != Assistant
                && page != Settings
                && tabs(page).len() > 1,
            |v| {
                v.child(
                    segmented(
                        tabs(page),
                        &tab_icons(page),
                        move || tab.get(),
                        move |i| select_tab(s, i),
                    )
                    .mb(px(22.)),
                )
            },
        )
        .when(!pro && page == Assistant, |v| {
            v.child(
                view()
                    .mb(px(22.))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        action("更多功能", move || s.more.set(false))
                            .px(px(6.))
                            .ml(px(-6.))
                            .child(glyph("m15 6-6 6 6 6", t.muted, 16.))
                            .child(line("更多功能", 12.5, t.muted)),
                    )
                    .child(dynamic(move || {
                        let id = tab.get();
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(glyph(
                                [
                                    panels::TRANSLATE,
                                    panels::EDIT,
                                    panels::QUESTION,
                                    panels::AUDIO,
                                    icon_path(Assistant),
                                    icon_path(Transcript),
                                ][id],
                                t.accent,
                                14.,
                            ))
                            .child(
                                line(tabs(page)[id], 13., t.fg).font_weight(FontWeight::SEMIBOLD),
                            )
                    })),
            )
        })
        .child(cross_slide(
            false,
            move || tab.get(),
            move |last, selected| {
                let rank = |id| {
                    if model_directory {
                        crate::model_sources::rank_tab(s, id)
                    } else if master_detail {
                        panels::sections(page)
                            .iter()
                            .position(|v| v.0 == id)
                            .unwrap_or_default()
                    } else {
                        id
                    }
                };

                let next = rank(selected) > rank(last);
                if master_detail || directory {
                    SlideMotion::Vertical(next)
                } else {
                    SlideMotion::Horizontal(next)
                }
            },
            move |selected| {
                target.section(page, selected, pro);
                let content = if master_detail {
                    view()
                        .child(
                            view()
                                .flex_row()
                                .min_h(px(32.))
                                .items_center()
                                .mb(px(20.))
                                .child(search::mark(
                                    if page == Models && selected == crate::plugins::TAB {
                                        view().child(dynamic(move || {
                                            if let Some(pid) = s
                                                .active_custom_provider
                                                .get()
                                                .and_then(|k| k.strip_prefix("plugin:").map(str::to_owned))
                                            {
                                                let name = s
                                                    .prefs
                                                    .with(|p| {
                                                        p.extensions
                                                            .iter()
                                                            .find(|e| e.id == pid)
                                                            .map(|e| {
                                                                if !e.display_name.trim().is_empty()
                                                                {
                                                                    e.display_name.clone()
                                                                } else {
                                                                    e.provider.clone()
                                                                }
                                                            })
                                                    })
                                                    .or_else(|| {
                                                        s.plugins.installed_name(&pid)
                                                    })
                                                    .unwrap_or_else(|| pid.clone());
                                                return view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(12.))
                                                    .child(crate::provider::brand(
                                                        &format!("plugin:{pid}"),
                                                        18.,
                                                    ))
                                                    .child(
                                                        line(name, 18., theme().fg)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .min_w(px(0.))
                                                            .truncate(),
                                                    );
                                            }
                                            view().child(heading(panels::title(page, selected, true)))
                                        }))
                                    } else if page == Models && selected == crate::provider::CUSTOM_TAB {
                                        view().child(dynamic(move || {
                                            let current = s.active_custom_provider.get().and_then(|cid| {
                                                s.prefs.with(|p| {
                                                    p.custom_providers
                                                        .iter()
                                                        .find(|c| c.id == cid)
                                                        .cloned()
                                                })
                                            });
                                            let (icon_key, title_el) = match current {
                                                Some(cp) => (
                                                    cp.kind,
                                                    line(cp.display_name, 18., theme().fg)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .min_w(px(0.))
                                                        .truncate(),
                                                ),
                                                None => ("llm-custom".into(), heading("模型来源")),
                                            };
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(12.))
                                                .child(crate::provider::brand(&icon_key, 18.))
                                                .min_w(px(0.))
                                                .child(title_el)
                                        }))
                                    } else {
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(12.))
                                            .when(page == Models, |v| {
                                                if let Some((id, _)) =
                                                    crate::provider::provider(selected)
                                                {
                                                    v.child(crate::provider::brand(id, 18.))
                                                } else {
                                                    v
                                                }
                                            })
                                            .child(
                                                view()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        heading(panels::title(page, selected, true))
                                                            .when(
                                                                page == Dictation && selected == 5,
                                                                |v| {
                                                                    v.tooltip(tip("生效顺序：专属快捷键 > 前台软件匹配（自上而下）> 全局默认。方案内未修改的项自动跟随全局设置。"))
                                                                },
                                                            ),
                                                    )
                                                    .when(page == History, |v| {
                                                        v.child(line(
                                                            "记录识别结果与修改，用于追溯历史与学习你的表达习惯。",
                                                            12.,
                                                            theme().muted,
                                                        ))
                                                    }),
                                            )
                                            .when(
                                                cfg!(windows) && page == Dictation && selected == 7,
                                                |v| {
                                                    #[cfg(windows)]
                                                    {
                                                        v.child(crate::ime_panel::beta_pill())
                                                    }
                                                    #[cfg(not(windows))]
                                                    {
                                                        v
                                                    }
                                                },
                                            )
                                    },
                                    panels::title(page, selected, true),
                                ))
                                .child(view().flex_1())
                                .gap(px(8.))
                                .when(page == Models && selected == crate::provider::CUSTOM_TAB, |v| {
                                    v.child(when(
                                        move || s.active_custom_provider.with(Option::is_some),
                                        move || {
                                            crate::widgets::danger_icon_button(
                                                "删除供应商",
                                                "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7",
                                                16.,
                                                move || {
                                                    if let Some(cid) =
                                                        s.active_custom_provider.get_untracked()
                                                    {
                                                        s.pending_remove_provider.set(Some(cid));
                                                        s.modal.set(Some(
                                                            crate::provider::REMOVE_DIALOG,
                                                        ));
                                                    }
                                                },
                                            )
                                        },
                                    ))
                                })
                                .when(
                                    page == Models
                                        && crate::provider::provider(selected).is_some_and(
                                            |(id, _)| crate::provider::is_removable_builtin(id),
                                        ),
                                    |v| {
                                        let id = crate::provider::provider(selected).unwrap().0;
                                        v.child(crate::widgets::danger_icon_button(
                                            "移除供应商",
                                            "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7",
                                            16.,
                                            move || {
                                                s.pending_remove_provider.set(Some(id.to_owned()));
                                                s.modal
                                                    .set(Some(crate::provider::REMOVE_DIALOG));
                                            },
                                        ))
                                    },
                                )
                                .when(page == Dictation && selected == 3, |v| {
                                    v.child(switch("本地规则",move||s.prefs.with(|p|p.rules),move||s.prefs.update(|p|p.rules=!p.rules)))
                                })
                                .when(page == Dictation && selected == 4, |v| {
                                    v.child(switch("启用快捷短语",move||s.prefs.with(|p|p.snippets_enabled),move||s.prefs.update(|p|p.snippets_enabled=!p.snippets_enabled)))
                                })
                                .when(page == Dictation && selected == 5, |v| {
                                    v.child(crate::profile_panel::header_actions(s))
                                })
                                .when(page == Dictation && selected == 1, |v| {
                                    v.child(panels::polish_switch(s))
                                })
                                .when(page == Developer && selected == 2, |v| {
                                    v.child(when(
                                        move || !s.tools.runs.with(Vec::is_empty),
                                        move || picker::dropdown(s, picker::Picker::Run),
                                    ))
                                })
                                .when(page == History, |v| {
                                    v.child(secondary("历史设置", move || {
                                        if s.try_go(Settings) {
                                            s.tab.set(4)
                                        }
                                    }))
                                })
                                .when(page == Models && selected == crate::plugins::TAB, |v| {
                                    v.child(when(
                                        move || {
                                            s.active_custom_provider
                                                .with(|k| !k.as_deref().is_some_and(|s| s.starts_with("plugin:")))
                                        },
                                        move || crate::plugins::actions(s),
                                    ))
                                })
                                .when(page == Models && selected == 1, |v| {
                                    v.child(panels::model_actions(s))
                                })
                                .when(page == Lexicon && selected == 0, |v| {
                                    v.child(crate::lexicon_panel::header_right(s))
                                })
                                .when(work, |v| {
                                    v.child(dynamic(move || {
                                        let idle = s.busy.get().is_none();
                                        if page == Assistant && selected == 3 {
                                            return crate::interpret::header(s).into_element();
                                        }
                                        if page == Captions && matches!(selected, 0 | 7)
                                            || page == Assistant
                                                && selected < 3
                                                && idle
                                                && s.composing.get()
                                                && s.assistant.text.with(String::is_empty)
                                            || page == Transcript
                                                && selected == 1
                                                && !matches!(
                                                    s.busy.get(),
                                                    Some((
                                                        Transcript,
                                                        Activity::File | Activity::Processing
                                                    ))
                                                )
                                                && s.file_busy.get() != Some(Transcript)
                                            || page == Dictation
                                            || page == Transcript
                                                && selected == 0
                                                && idle
                                                && s.media(page).with(Option::is_none)
                                        {
                                            return view().into_element();
                                        }
                                        if page == Captions && matches!(selected, 1 | 3 | 4 | 5 | 6)
                                        {
                                            let captions_running = s.busy.get()
                                                == Some((Page::Captions, Activity::Mic))
                                                || s.interpreting.sync.get();
                                            return view()
                                                .flex_row()
                                                .gap(px(8.))
                                                .child(when(
                                                    move || s.has_live_captions(),
                                                    move || {
                                                        view()
                                                            .flex_row()
                                                            .gap(px(6.))
                                                            .child(crate::timeline::exports(
                                                                s, true, false,
                                                            ))
                                                    },
                                                ))
                                                .child(
                                                    button(
                                                        if s.floating.get() && !captions_running {
                                                            "关闭预览"
                                                        } else {
                                                            "预览"
                                                        },
                                                        false,
                                                        move || s.floating.update(|v| *v = !*v),
                                                    )
                                                    .accessibility_state(AccessibilityState {
                                                        pressed: Some(
                                                            if s.floating.get() && !captions_running
                                                            {
                                                                nsh_core::Checked::True
                                                            } else {
                                                                nsh_core::Checked::False
                                                            },
                                                        ),
                                                        ..Default::default()
                                                    })
                                                    .border_1()
                                                    .border_color(rgb(theme().edge))
                                                    .bg(theme().surface_bg())
                                                    .disabled(move || {
                                                        s.busy.get()
                                                            == Some((Page::Captions, Activity::Mic))
                                                            || s.interpreting.sync.get()
                                                    }),
                                                )
                                                .child(primary(s, page, selected))
                                                .into_element();
                                        }
                                        primary(s, page, selected)
                                    }))
                                }),
                        )
                        .when(page == Dictation && selected == 0, |v| {
                            v.child(group("触发"))
                                .child(demo::scene(s, move || selected))
                        })
                        .when(page == Dictation && matches!(selected, 1 | 2 | 6), |v| {
                            v.child(demo::scene(s, move || selected))
                        })
                        .when(page == Assistant && selected < 3, |v| {
                            v.child(demo::assistant(s, selected))
                        })
                        .child(controls(s, page, selected, pro))
                } else {
                    controls(s, page, selected, pro)
                };
                content.bg(t.canvas_bg())
            },
        ))
        .when(compact && work && page != Dictation, |v| {
            v.child(
                view()
                    .mt(px(18.))
                    .child(dynamic(move || primary(s, page, tab.get()))),
            )
        })
        .when(work && !dual, |v| {
            v.child(dynamic(move || {
                let id = tab.get();
                if pro
                    && (page == Dictation
                        || page == Transcript && (id == 1 || id == 2)
                        || page == Assistant && id == 3
                        || page == Captions && matches!(id, 1 | 3 | 4 | 5 | 6))
                {
                    return view();
                }
                view().mt(px(22.)).child(stage(s, page, true, id))
            }))
        });
    let inspector = view()
        .flex_col()
        .min_w(px(0.))
        .when(dual, |v| {
            v.flex_none()
                .w(move || Length::from(px(clamp_width(split.get(), s.width.get()))))
        })
        .when(!dual, |v| v.flex_1())
        .when(cfg!(target_os = "macos") && pro, |v| {
            v.child(view().h(px(41.)).flex_none().self_stretch().window_drag(true))
        })
        .child(scroll_fade_at(
            target.scroll,
            target.offset,
            s.preview,
            view().w_full().when(master_detail, |v| v.items_center()).child(form),
        ))
        .when(dual && page != Dictation, |v| {
            v.child(dynamic(move || {
                let id = tab.get();
                if page == Assistant
                    && (id == 3 || (id < 3 && !s.composing.get() && s.busy.get().is_none()))
                {
                    return view().into_element();
                }
                view()
                    .flex_none()
                    .px(px(PAD))
                    .pt(px(14.))
                    .pb(px(18.))
                    .child(primary(s, page, id))
                    .into_element()
            }))
        });
    view()
        .flex_1()
        .flex_row()
        .min_h(px(0.))
        .overflow_hidden()
        .when(master_detail && !compact && page != History, |v| {
            v.child(nodes(s, page, target, pro, show_directory))
        })
        .when(compact && model_directory, |v| {
            v.child(when(move || show_directory.get(), move || {
                let prev_focus = capture_focus_origin();
                let drawer_ref = element_ref();
                restore_focus_on_unmount(drawer_ref, prev_focus);
                let scrim_bg = if dark() {
                    rgba(0x000000ad)
                } else {
                    rgba(0x0f172a4d)
                };
                overlay()
                    .element_ref(&drawer_ref)
                    .absolute()
                    .inset(px(0.))
                    .role(AccessibilityRole::Dialog)
                    .label(crate::i18n::t("模型目录").into_owned())
                    .on_cancel(move || show_directory.set(false))
                    .child(
                        view()
                            .absolute()
                            .inset(px(0.))
                            .bg(scrim_bg)
                            .on_press(move || show_directory.set(false)),
                    )
                    .child(
                        nodes(s, page, target, false, show_directory)
                            .h_full()
                            .bg(t.overlay_bg())
                            .when(t.glass, |v| v.backdrop_blur(px(12.))),
                    )
            }))
        })
        .child(inspector)
        .when(dual, |v| {
            v.child(divider(s, split)).child(if page == Dictation {
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .bg(t.stage_bg())
                    .px(px(32.))
                    .py(px(28.))
                    .justify_center()
                    .items_center()
                    .child(
                        view()
                            .w_full()
                            .max_w(px(620.))
                            .child(demo::scene(s, move || tab.get())),
                    )
            } else {
                let stage_panel = move |id| {
                    if page == Captions && id != 1 {
                        return view()
                            .flex_1()
                            .min_h(px(0.))
                            .bg(t.canvas_bg())
                            .child(stage(s, page, false, id))
                            .into_element();
                    }
                    scroll()
                        .flex_1()
                        .bg(if page == Transcript || page == Captions && id != 1 {
                            t.canvas_bg()
                        } else if t.glass {
                            rgba((t.stage << 8) | 0x26)
                        } else {
                            rgb(t.stage)
                        })
                        .child(
                            view()
                                .min_h(move || Length::from(px(available.get().max(490.))))
                                .px(px(if page == Transcript { 0. } else { 32. }))
                                .py(px(if page == Transcript { 0. } else { 28. }))
                                .child(stage(s, page, false, id)),
                        )
                        .into_element()
                };
                view()
                    .flex_1()
                    .min_w(px(0.))
                    .on_layout(move |b: &Bounds<Points>| available.set(b.size.height.0))
                    .child(if page == Captions {
                        cross_slide(
                            true,
                            move || tab.get(),
                            |old, new| SlideMotion::Horizontal(new > old),
                            move |id| view().flex_1().child(stage_panel(id)),
                        )
                        .into_element()
                    } else {
                        dynamic(move || stage_panel(tab.get()))
                    })
            })
        })
}

fn clamp_width(left: f32, width: f32) -> f32 {
    left.round().clamp(340., (width - 381.).max(340.))
}

fn divider_accessibility_value(left: f32, width: f32) -> nsh_core::AccessibilityValue {
    let min = 340f32;
    let max = (width - 381.).max(min);
    let now = left.round().clamp(min, max);
    nsh_core::AccessibilityValue {
        min: Some(min),
        max: Some(max),
        now: Some(now),
        text: Some(format!("{}px", now as i32).into()),
    }
}

fn divider(s: Studio, split: Signal<f32>) -> View {
    let t = theme();
    let origin = stored(0.);
    let dragging = signal(false);
    let save = move |width: f32| {
        split.set(width);
        s.prefs
            .update(|p| p.split_width = (width != 420.).then_some(width as u32));
    };
    let set = move |n| save(clamp_width(n, s.width.get_untracked()));
    let finish = move || {
        dragging.set(false);
        let width = split.get_untracked();
        if width != origin.get() {
            save(width)
        } else {
            split.set(
                s.prefs
                    .with_untracked(|p| p.split_width.unwrap_or(420) as f32),
            );
        }
    };
    view()
        .flex_none()
        .w(px(9.))
        .mx(px(-4.))
        .z_index(1)
        .pointer_events(nsh_core::PointerEvents::BoxOnly)
        .items_center()
        .cursor(Cursor::ColResize)
        .focusable(true)
        .accessible(true)
        // nsh-core 0.9 无 Separator 角色，按 nsh-base ResizeHandle 约定使用 Adjustable + 水平方向 + RangeValue 语义。
        .role(AccessibilityRole::Adjustable)
        .accessibility_orientation(Some(nsh_core::geometry::Axis::Horizontal))
        .accessibility_value(move || Some(divider_accessibility_value(split.get(), s.width.get())))
        .accessibility_actions(vec![
            nsh_core::AccessibilityActionDef {
                name: "increment".into(),
                label: None,
            },
            nsh_core::AccessibilityActionDef {
                name: "decrement".into(),
                label: None,
            },
        ])
        .on_accessibility_action(move |action: &str| {
            let current = clamp_width(split.get_untracked(), s.width.get_untracked());
            match action {
                "increment" => set(current + 16.),
                "decrement" => set(current - 16.),
                _ => {}
            }
        })
        .label(crate::i18n::t("调整左右栏宽度").into_owned())
        .tooltip(tip("拖动调宽，双击恢复默认"))
        .claim_touches(TouchClaim::on_move())
        .on_responder_grant(move |_: &ResponderEvent| {
            dragging.set(true);
            let start = clamp_width(split.get_untracked(), s.width.get_untracked());
            split.set(start);
            origin.replace(start);
        })
        .on_responder_move(move |e: &ResponderEvent| {
            split.set(clamp_width(
                origin.get() + e.gesture.delta.x.0,
                s.width.get_untracked(),
            ))
        })
        .on_responder_release(move |_: &ResponderEvent| finish())
        .on_responder_terminate(move |_: &ResponderEvent| finish())
        .on_press(move |e: &PressEvent| {
            if e.clicks == 2 {
                save(420.)
            }
        })
        .on_key_down(move |e: &KeyEvent| {
            let current = clamp_width(split.get_untracked(), s.width.get_untracked());
            let step = if e.modifiers.shift { 48. } else { 16. };
            match e.key.as_ref() {
                "ArrowLeft" => set(current - step),
                "ArrowRight" => set(current + step),
                "Home" => set(340.),
                "End" => set(s.width.get_untracked()),
                _ => {}
            }
        })
        .child(view().flex_1().w(px(1.)).bg(rgb(t.line)))
        .child(
            view()
                .absolute()
                .top(px(0.))
                .bottom(px(0.))
                .left(px(3.))
                .w(px(3.))
                .transition_colors()
                .duration(duration(FAST))
                .bg(move || -> AdaptiveColor {
                    if dragging.get() {
                        rgb(t.accent).into()
                    } else {
                        rgba(0).into()
                    }
                }),
        )
        .hover(move |v| v.bg(rgb(t.soft)))
        .focus_visible(move |v| v.bg(rgb(t.soft)))
}

fn elapsed(s: Studio) -> Text {
    let t = theme();
    text(move || {
        let secs = s.elapsed.get() / 1000;
        format!("{:02}:{:02}", secs / 60, secs % 60)
    })
    .font_family(FONT)
    .text_size(px(12.))
    .text_color(rgb(t.muted))
}

pub(crate) fn is_error_toast(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    msg.contains("失败")
        || msg.contains("错误")
        || msg.contains("无法")
        || msg.contains("不能")
        || msg.contains("不可用")
        || msg.contains("不支持")
        || msg.contains("未找到")
        || msg.contains("未安装")
        || msg.contains("未启用")
        || msg.contains("已停用")
        || msg.contains("已禁用")
        || msg.contains("实时翻译需要")
        || msg.contains("拒绝")
        || msg.contains("超时")
        || msg.contains("异常")
        || msg.contains("缺少")
        || msg.contains("不存在")
        || msg.contains("请先")
        || msg.contains("请重新")
        || lower.contains("error")
        || lower.contains("failed")
}

fn unified_update_counts(s: Studio) -> (bool, usize, usize) {
    let snap = s.update_check.get();
    let app_avail = s.prefs.with(|p| {
        snap.available.as_ref().is_some_and(|r| {
            p.updater.ignored_app_version != r.version
                || snap.downloading
                || snap.ready_path.is_some()
        })
    });
    let installed = s.installed.get();
    let model_n = s
        .prefs
        .with(|p| s.downloads.visible_update_count(p, installed));
    let plugin_n = s.prefs.with(|p| s.plugins.update_count(p));
    (app_avail, model_n, plugin_n)
}

const CORNER_CARD_WIDTH: f32 = 336.;
const SYSTEM_ALERT_MODAL_WIDTH: f32 = 480.;
const UPGRADE_NOTICE_MODAL_WIDTH: f32 = 576.;
const QQ_GROUP_URL: &str = "https://qm.qq.com/q/NtUy2RvRyq";
const SAYIT_QQ_QR_SVG: &str = concat!(
    r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 33 33">"##,
    r##"<rect x="0.5" y="0.5" width="6" height="6" rx="0.72" fill="none" stroke="#111827" stroke-width="1"/>"##,
    r##"<rect x="2" y="2" width="3" height="3" rx="0.45" fill="#111827"/>"##,
    r##"<rect x="26.5" y="0.5" width="6" height="6" rx="0.72" fill="none" stroke="#111827" stroke-width="1"/>"##,
    r##"<rect x="28" y="2" width="3" height="3" rx="0.45" fill="#111827"/>"##,
    r##"<rect x="0.5" y="26.5" width="6" height="6" rx="0.72" fill="none" stroke="#111827" stroke-width="1"/>"##,
    r##"<rect x="2" y="28" width="3" height="3" rx="0.45" fill="#111827"/>"##,
    r##"<rect x="24.5" y="24.5" width="4" height="4" rx="0.55" fill="none" stroke="#111827" stroke-width="1"/>"##,
    r##"<rect x="26" y="26" width="1" height="1" rx="0.25" fill="#111827"/>"##,
    r##"<path fill="none" stroke="#111827" stroke-width="0.96" stroke-linecap="round" d="M8.5 0.5h.01M12.5 0.5h.01M18.5 0.5h.01M20.5 0.5h.01M22.5 0.5h2M11.5 1.5h4M17.5 1.5h2M23.5 1.5h.01M9.5 2.5h1M13.5 2.5h.01M16.5 2.5h.01M23.5 2.5h1M8.5 3.5h.01M11.5 3.5h1M15.5 3.5h.01M17.5 3.5h2M22.5 3.5h.01M24.5 3.5h.01M11.5 4.5h.01M15.5 4.5h1M18.5 4.5h.01M21.5 4.5h1M24.5 4.5h.01M9.5 5.5h1M13.5 5.5h2M17.5 5.5h.01M19.5 5.5h2M23.5 5.5h1M8.5 6.5h.01M10.5 6.5h.01M12.5 6.5h.01M14.5 6.5h.01M16.5 6.5h.01M18.5 6.5h.01M20.5 6.5h.01M22.5 6.5h.01M24.5 6.5h.01M11.5 7.5h3M16.5 7.5h2M21.5 7.5h2M2.5 8.5h.01M4.5 8.5h2M8.5 8.5h.01M10.5 8.5h.01M12.5 8.5h.01M14.5 8.5h.01M16.5 8.5h1M19.5 8.5h3M25.5 8.5h.01M29.5 8.5h.01M32.5 8.5h.01M0.5 9.5h.01M3.5 9.5h1M7.5 9.5h.01M9.5 9.5h3M16.5 9.5h2M22.5 9.5h.01M24.5 9.5h.01M26.5 9.5h.01M30.5 9.5h2M0.5 10.5h7M9.5 10.5h.01M12.5 10.5h2M16.5 10.5h.01M18.5 10.5h1M21.5 10.5h.01M26.5 10.5h.01M28.5 10.5h1M31.5 10.5h1M0.5 11.5h.01M3.5 11.5h1M7.5 11.5h4M13.5 11.5h.01M15.5 11.5h1M18.5 11.5h2M23.5 11.5h1M0.5 12.5h1M4.5 12.5h.01M6.5 12.5h.01M12.5 12.5h1M17.5 12.5h.01M20.5 12.5h.01M24.5 12.5h3M29.5 12.5h.01M32.5 12.5h.01M0.5 13.5h1M3.5 13.5h.01M7.5 13.5h1M14.5 13.5h.01M16.5 13.5h.01M18.5 13.5h.01M20.5 13.5h.01M24.5 13.5h.01M26.5 13.5h.01M31.5 13.5h1M0.5 14.5h1M3.5 14.5h1M6.5 14.5h1M10.5 14.5h2M16.5 14.5h.01M21.5 14.5h.01M24.5 14.5h1M27.5 14.5h1M31.5 14.5h1M1.5 15.5h.01M7.5 15.5h1M10.5 15.5h.01M12.5 15.5h2M16.5 15.5h6M24.5 15.5h4M31.5 15.5h1M0.5 16.5h9M11.5 16.5h4M18.5 16.5h1M21.5 16.5h2M25.5 16.5h1M28.5 16.5h3M0.5 17.5h.01M2.5 17.5h.01M4.5 17.5h.01M7.5 17.5h.01M9.5 17.5h1M13.5 17.5h.01M15.5 17.5h.01M19.5 17.5h1M26.5 17.5h.01M29.5 17.5h1M32.5 17.5h.01M0.5 18.5h.01M6.5 18.5h.01M11.5 18.5h2M15.5 18.5h2M20.5 18.5h1M26.5 18.5h1M30.5 18.5h2M2.5 19.5h1M5.5 19.5h.01M9.5 19.5h1M15.5 19.5h.01M17.5 19.5h.01M21.5 19.5h1M28.5 19.5h.01M31.5 19.5h1M0.5 20.5h2M4.5 20.5h.01M6.5 20.5h.01M9.5 20.5h.01M11.5 20.5h.01M13.5 20.5h.01M15.5 20.5h.01M17.5 20.5h.01M21.5 20.5h.01M24.5 20.5h.01M26.5 20.5h1M29.5 20.5h.01M32.5 20.5h.01M1.5 21.5h4M7.5 21.5h1M10.5 21.5h.01M12.5 21.5h2M18.5 21.5h3M23.5 21.5h2M30.5 21.5h2M0.5 22.5h.01M5.5 22.5h5M13.5 22.5h1M17.5 22.5h.01M20.5 22.5h4M26.5 22.5h.01M29.5 22.5h1M32.5 22.5h.01M1.5 23.5h1M5.5 23.5h.01M8.5 23.5h.01M12.5 23.5h3M18.5 23.5h1M21.5 23.5h.01M24.5 23.5h1M28.5 23.5h1M0.5 24.5h.01M3.5 24.5h3M10.5 24.5h1M13.5 24.5h2M17.5 24.5h.01M19.5 24.5h.01M23.5 24.5h.01M31.5 24.5h.01M8.5 25.5h1M12.5 25.5h.01M15.5 25.5h.01M17.5 25.5h.01M21.5 25.5h1M29.5 25.5h.01M32.5 25.5h.01M13.5 26.5h.01M16.5 26.5h.01M19.5 26.5h1M22.5 26.5h.01M29.5 26.5h3M8.5 27.5h.01M12.5 27.5h.01M15.5 27.5h2M19.5 27.5h.01M21.5 27.5h1M29.5 27.5h.01M32.5 27.5h.01M8.5 28.5h.01M12.5 28.5h.01M14.5 28.5h.01M17.5 28.5h1M20.5 28.5h.01M22.5 28.5h.01M31.5 28.5h.01M9.5 29.5h.01M11.5 29.5h1M14.5 29.5h1M19.5 29.5h.01M22.5 29.5h1M28.5 29.5h1M8.5 30.5h1M13.5 30.5h.01M17.5 30.5h.01M22.5 30.5h3M27.5 30.5h1M32.5 30.5h.01M10.5 31.5h.01M12.5 31.5h1M18.5 31.5h1M21.5 31.5h.01M23.5 31.5h2M27.5 31.5h.01M31.5 31.5h.01M9.5 32.5h1M12.5 32.5h3M17.5 32.5h.01M19.5 32.5h1M22.5 32.5h.01M24.5 32.5h5M31.5 32.5h1"/>"##,
    r##"</svg>"##,
);
const SHIELD_ALERT_ICON: &str =
    "M12 2 4 5v6c0 5.5 3.4 9.7 8 11 4.6-1.3 8-5.5 8-11V5l-8-3m0 6v4m0 4h.01";
const ALERT_CIRCLE_ICON: &str =
    "M22 12A10 10 0 1 1 2 12a10 10 0 1 1 20 0M12 8v4m0 4h.01";
const CHECK_CIRCLE_ICON: &str =
    "M22 11.08V12a10 10 0 1 1-5.93-9.14M22 4 12 14.01l-3-3";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SystemAlertKind {
    ReadonlyProtection,
    UpgradeNotice,
    MacBlockingPermissions,
}

fn active_system_alert(
    preview: bool,
    modal_open: bool,
    can_save: bool,
    readonly_deferred: bool,
    upgrade_notice: bool,
    mac_blocking_missing: bool,
    blocking_perm_deferred: bool,
) -> Option<SystemAlertKind> {
    if preview || modal_open {
        return None;
    }
    if !can_save {
        return (!readonly_deferred).then_some(SystemAlertKind::ReadonlyProtection);
    }
    if upgrade_notice {
        return Some(SystemAlertKind::UpgradeNotice);
    }
    if mac_blocking_missing && !blocking_perm_deferred {
        return Some(SystemAlertKind::MacBlockingPermissions);
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CornerStaticVisibility {
    readonly_card: bool,
    mac_perm_card: bool,
    update_card: bool,
    env_hint_card: bool,
}

impl CornerStaticVisibility {
    fn any(self) -> bool {
        self.readonly_card || self.mac_perm_card || self.update_card || self.env_hint_card
    }
}

fn select_corner_static_cards(
    preview: bool,
    modal_open: bool,
    system_alert_open: bool,
    can_save: bool,
    readonly_deferred: bool,
    mac_blocking_missing: bool,
    blocking_perm_deferred: bool,
    has_update_card: bool,
    has_env_hint: bool,
    env_hint_dismissed: bool,
) -> CornerStaticVisibility {
    if preview || modal_open || system_alert_open {
        return CornerStaticVisibility {
            readonly_card: false,
            mac_perm_card: false,
            update_card: false,
            env_hint_card: false,
        };
    }
    let readonly_card = !can_save && readonly_deferred;
    let mac_perm_card = can_save && mac_blocking_missing && blocking_perm_deferred;
    let has_urgent = readonly_card || mac_perm_card;
    let update_card = has_update_card;
    let env_hint_card = !has_urgent && !update_card && has_env_hint && !env_hint_dismissed;
    CornerStaticVisibility {
        readonly_card,
        mac_perm_card,
        update_card,
        env_hint_card,
    }
}

use crate::onboarding::mac_perm::MacPermKind;

fn is_mic_denied(perm: crate::onboarding::MicPermission) -> bool {
    matches!(
        perm,
        crate::onboarding::MicPermission::Denied | crate::onboarding::MicPermission::Restricted
    )
}

fn should_poll_macos_permissions(
    suppressed: bool,
    ax_ok: bool,
    mic_perm: crate::onboarding::MicPermission,
    needs_im: bool,
    im_ok: bool,
    needs_screen: bool,
    screen_ok: bool,
) -> bool {
    !suppressed
        && (!ax_ok
            || mic_perm != crate::onboarding::MicPermission::Allowed
            || (needs_im && !im_ok)
            || (needs_screen && !screen_ok))
}

#[derive(Clone, Copy)]
struct AlertState {
    readonly_deferred: Signal<bool>,
    blocking_perm_deferred: Signal<bool>,
    env_hint_dismissed: Signal<bool>,
    mac_ax_ok: Signal<bool>,
    mac_mic_perm: Signal<crate::onboarding::MicPermission>,
    mac_im_ok: Signal<bool>,
    mac_screen_ok: Signal<bool>,
    mac_perm_busy: Signal<Option<MacPermKind>>,
    mac_action_error: Signal<String>,
    mac_needs_im: Memo<bool>,
    mac_needs_screen: Memo<bool>,
    mac_blocking_missing: Memo<bool>,
    active_alert: Memo<Option<SystemAlertKind>>,
}

fn init_alert_state(s: Studio) -> AlertState {
    let readonly_deferred = signal(false);
    let blocking_perm_deferred = signal(false);
    let env_hint_dismissed = signal(false);
    let mac_ax_ok = signal(if s.preview {
        true
    } else {
        crate::onboarding::mac_perm::accessibility_granted()
    });
    let mac_mic_perm = signal(if cfg!(target_os = "macos") && !s.preview {
        crate::onboarding::microphone_permission_status()
    } else {
        crate::onboarding::MicPermission::Allowed
    });
    let mac_im_ok = signal(if s.preview {
        true
    } else {
        crate::onboarding::mac_perm::input_monitoring_granted()
    });
    let mac_screen_ok = signal(if s.preview {
        true
    } else {
        crate::onboarding::mac_perm::screen_recording_granted()
    });
    let mac_perm_busy = signal(None::<MacPermKind>);
    let mac_action_error = signal(String::new());
    let mac_needs_im = computed(move || {
        cfg!(target_os = "macos") && s.prefs.with(about::needs_macos_input_monitoring)
    });
    let mac_needs_screen = computed(move || {
        cfg!(target_os = "macos")
            && s.prefs
                .with(|p| p.context_enabled() || p.active_ask_vision_authorized())
    });
    let mac_blocking_missing = computed(move || {
        cfg!(target_os = "macos")
            && !s.preview
            && (!mac_ax_ok.get()
                || is_mic_denied(mac_mic_perm.get())
                || (mac_needs_im.get() && !mac_im_ok.get()))
    });
    let active_alert = computed(move || {
        active_system_alert(
            s.preview,
            s.modal.get().is_some(),
            s.can_save.get(),
            readonly_deferred.get(),
            s.upgrade_notice.get(),
            mac_blocking_missing.get(),
            blocking_perm_deferred.get(),
        )
    });

    #[cfg(target_os = "macos")]
    if !s.preview {
        effect(move || {
            let _ = (s.foreground.get(), lifecycle(), s.recheck.get());
            let prev_ax = mac_ax_ok.get_untracked();
            let now_ax = crate::onboarding::mac_perm::accessibility_granted();
            let prev_im = mac_im_ok.get_untracked();
            let now_im = crate::onboarding::mac_perm::input_monitoring_granted();
            let prev_screen = mac_screen_ok.get_untracked();
            let now_screen = crate::onboarding::mac_perm::screen_recording_granted();
            let prev_mic_perm = mac_mic_perm.get_untracked();
            let now_mic_perm = crate::onboarding::microphone_permission_status();
            let needs_im = mac_needs_im.get_untracked();
            let needs_screen = mac_needs_screen.get_untracked();
            if prev_ax != now_ax {
                mac_ax_ok.set(now_ax);
            }
            if prev_im != now_im {
                mac_im_ok.set(now_im);
            }
            if prev_screen != now_screen {
                mac_screen_ok.set(now_screen);
            }
            if prev_mic_perm != now_mic_perm {
                mac_mic_perm.set(now_mic_perm);
            }
            if now_ax
                && !is_mic_denied(now_mic_perm)
                && (!needs_im || now_im)
                && (!needs_screen || now_screen)
                && !mac_action_error.with_untracked(String::is_empty)
            {
                mac_action_error.set(String::new());
            }
            if (!prev_ax && now_ax) || (!prev_im && now_im) {
                crate::shortcuts::refresh_macos_after_permission();
            }
            if prev_ax != now_ax
                || prev_im != now_im
                || prev_screen != now_screen
                || prev_mic_perm != now_mic_perm
            {
                s.recheck.update(|n| *n = n.wrapping_add(1));
            }
        });
        let poll_gen = stored(0u64);
        cleanup(move || {
            poll_gen.with(|g| *g = g.wrapping_add(1));
        });
        effect(move || {
            let suppressed = s.modal.get() == Some(crate::onboarding::DIALOG)
                || lifecycle() == nsh_core::platform::Lifecycle::Background;
            let gesture_needs_im = s.prefs.with(|p| p.mouse_gesture.active())
                && (!mac_ax_ok.get() || s.gesture_error.with(Option::is_some));
            let needs_im = mac_needs_im.get() || gesture_needs_im;
            let needs_screen = mac_needs_screen.get();
            let missing = should_poll_macos_permissions(
                suppressed,
                mac_ax_ok.get(),
                mac_mic_perm.get(),
                needs_im,
                mac_im_ok.get(),
                needs_screen,
                mac_screen_ok.get(),
            );
            let epoch = poll_gen.with(|g| {
                *g = g.wrapping_add(1);
                *g
            });
            if missing {
                spawn(async move {
                    while poll_gen.get() == epoch {
                        timer(std::time::Duration::from_millis(1200)).await;
                        if poll_gen.get() != epoch {
                            break;
                        }
                        let prev_ax = mac_ax_ok.try_get().unwrap_or(false);
                        let now_ax = crate::onboarding::mac_perm::accessibility_granted();
                        let prev_im = mac_im_ok.try_get().unwrap_or(false);
                        let now_im = crate::onboarding::mac_perm::input_monitoring_granted();
                        let prev_screen = mac_screen_ok.try_get().unwrap_or(false);
                        let now_screen = crate::onboarding::mac_perm::screen_recording_granted();
                        let prev_mic_perm = mac_mic_perm
                            .try_get()
                            .unwrap_or(crate::onboarding::MicPermission::Allowed);
                        let now_mic_perm = crate::onboarding::microphone_permission_status();
                        if prev_ax != now_ax {
                            let _ = mac_ax_ok.try_set(now_ax);
                        }
                        if prev_im != now_im {
                            let _ = mac_im_ok.try_set(now_im);
                        }
                        if prev_screen != now_screen {
                            let _ = mac_screen_ok.try_set(now_screen);
                        }
                        if prev_mic_perm != now_mic_perm {
                            let _ = mac_mic_perm.try_set(now_mic_perm);
                        }
                        if (!prev_ax && now_ax) || (!prev_im && now_im) {
                            crate::shortcuts::refresh_macos_after_permission();
                        }
                        if prev_ax != now_ax
                            || prev_im != now_im
                            || prev_screen != now_screen
                            || prev_mic_perm != now_mic_perm
                        {
                            if let Some(n) = s.recheck.try_get() {
                                let _ = s.recheck.try_set(n.wrapping_add(1));
                            }
                        }
                    }
                });
            }
        });
        let prev_perm = stored((
            mac_ax_ok.get_untracked(),
            is_mic_denied(mac_mic_perm.get_untracked()),
            mac_im_ok.get_untracked(),
            mac_blocking_missing.get_untracked(),
        ));
        effect(move || {
            let ax = mac_ax_ok.get();
            let mic_denied = is_mic_denied(mac_mic_perm.get());
            let im = mac_im_ok.get();
            let blocking = mac_blocking_missing.get();
            let (p_ax, p_mic_denied, p_im, p_blocking) =
                prev_perm.replace((ax, mic_denied, im, blocking));
            let perm_granted = (!p_ax && ax) || (p_mic_denied && !mic_denied) || (!p_im && im);
            if p_blocking && !blocking {
                blocking_perm_deferred.set(false);
                mac_action_error.set(String::new());
                let upgrade_still_needs_screen = active_alert.get_untracked()
                    == Some(SystemAlertKind::UpgradeNotice)
                    && mac_needs_screen.get_untracked()
                    && !mac_screen_ok.get_untracked();
                if perm_granted
                    && !upgrade_still_needs_screen
                    && s.modal.get_untracked() != Some(crate::onboarding::DIALOG)
                {
                    s.show_toast("权限已就绪", crate::state::ToastTone::Info);
                }
            }
        });
    }

    AlertState {
        readonly_deferred,
        blocking_perm_deferred,
        env_hint_dismissed,
        mac_ax_ok,
        mac_mic_perm,
        mac_im_ok,
        mac_screen_ok,
        mac_perm_busy,
        mac_action_error,
        mac_needs_im,
        mac_needs_screen,
        mac_blocking_missing,
        active_alert,
    }
}

fn urgent_primary_face(v: View) -> View {
    let t = theme();
    let c = Control::new(0xdc2626);
    let hover_bg = blend(c.bg, 0, 10);
    let pressed_bg = blend(c.bg, 0, 18);
    v.h(px(30.))
        .px(px(12.))
        .bg(rgb(c.bg))
        .text_color(rgb(c.fg))
        .border_1()
        .border_color(rgb(blend(c.bg, 0, 18)))
        .shadow(control_shadow())
        .hover(move |v| v.bg(rgb(hover_bg)))
        .active(move |v| v.opacity(1.).translate_y(px(0.5)).bg(rgb(pressed_bg)))
        .disabled_style(move |v| {
            v.opacity(1.)
                .bg(t.strong_bg())
                .text_color(rgb(t.faint))
                .border_color(rgba(0))
                .shadow_none()
        })
}

fn urgent_primary_button(label: &str, f: impl Fn() + 'static) -> View {
    let label_owned = crate::i18n::t(label).into_owned();
    urgent_primary_face(action(label, f)).child(
        text(label_owned)
            .font_family(FONT)
            .text_size(px(13.))
            .line_height(nsh_core::LineHeight::Multiple(1.45))
            .font_weight(FontWeight::MEDIUM),
    )
}

fn subtle_text_link(label: &str, f: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, f)
        .h(px(24.))
        .px(px(6.))
        .hover(move |v| v.bg(t.hover_bg()))
        .child(line(label, 12., t.subtle))
}

fn open_data_dir(s: Studio) {
    if let Some(dir) = crate::settings_ext::effective_data_dir() {
        s.spawn_app(async move {
            if let Err(e) = nsh_core::element::open_path(dir).await {
                let msg = format!("无法打开数据目录：{e}");
                let _ = s
                    .toast_tone
                    .try_set(Some((msg.clone(), crate::state::ToastTone::Err)));
                let _ = s.message.try_set(msg);
                if let Some(seq) = s.message_seq.try_get() {
                    let _ = s.message_seq.try_set(seq.wrapping_add(1));
                }
            }
        });
    } else {
        s.show_error("找不到数据目录");
    }
}

fn missing_permission_row(s: Studio, alerts: AlertState, perm: MacPermKind) -> View {
    let t = theme();
    let (name, purpose) = perm.meta();
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(6.))
        .bg(rgb(blend(t.overlay, t.err, 7)))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(view().size(px(6.)).rounded_full().flex_none().bg(rgb(t.err)))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(line(name, 12.5, t.fg).font_weight(FontWeight::MEDIUM))
                        .child(raw_line("·", 12., t.faint))
                        .child(line(purpose, 12., t.subtle)),
                ),
        )
        .child(
            secondary_face(
                action("授权", move || {
                    spawn_single_permission_grant(s, alerts, perm)
                })
                .h(px(26.))
                .px(px(10.))
                .flex_none(),
            )
            .disabled(move || alerts.mac_perm_busy.get().is_some())
            .child(
                text(move || {
                    let label = if alerts.mac_perm_busy.get() == Some(perm) {
                        "请求中…"
                    } else {
                        "授权"
                    };
                    crate::i18n::t(label).into_owned()
                })
                .font_family(FONT)
                .text_size(px(12.))
                .line_height(nsh_core::LineHeight::Multiple(1.4))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(t.fg)),
            ),
        )
}

fn collect_upgrade_missing_perms(alerts: AlertState) -> Vec<MacPermKind> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut rows = Vec::new();
    if !alerts.mac_ax_ok.get() {
        rows.push(MacPermKind::Accessibility);
    }
    if is_mic_denied(alerts.mac_mic_perm.get()) {
        rows.push(MacPermKind::Microphone);
    }
    if alerts.mac_needs_im.get() && !alerts.mac_im_ok.get() {
        rows.push(MacPermKind::InputMonitoring);
    }
    if alerts.mac_needs_screen.get() && !alerts.mac_screen_ok.get() {
        rows.push(MacPermKind::ScreenRecording);
    }
    rows
}

fn collect_core_missing_perms(alerts: AlertState) -> Vec<MacPermKind> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut rows = Vec::new();
    if !alerts.mac_ax_ok.get() {
        rows.push(MacPermKind::Accessibility);
    }
    if is_mic_denied(alerts.mac_mic_perm.get()) {
        rows.push(MacPermKind::Microphone);
    }
    if alerts.mac_needs_im.get() && !alerts.mac_im_ok.get() {
        rows.push(MacPermKind::InputMonitoring);
    }
    rows
}

/// 逐项请求单个 macOS 权限：复用统一的单项授权入口，只打开当前权限对应的系统设置页与拖拽小窗。
fn spawn_single_permission_grant(s: Studio, alerts: AlertState, perm: MacPermKind) {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (s, alerts, perm);
    }
    #[cfg(target_os = "macos")]
    {
        if alerts.mac_perm_busy.get_untracked().is_some() {
            return;
        }
        alerts.mac_action_error.set(String::new());
        alerts.mac_perm_busy.set(Some(perm));
        s.spawn_app(async move {
            let step_res = crate::onboarding::mac_perm::grant_permission(perm).await;
            let now_ax = crate::onboarding::mac_perm::accessibility_granted();
            let now_im = crate::onboarding::mac_perm::input_monitoring_granted();
            let now_screen = crate::onboarding::mac_perm::screen_recording_granted();
            let _ = alerts.mac_ax_ok.try_set(now_ax);
            let _ = alerts.mac_im_ok.try_set(now_im);
            let _ = alerts.mac_screen_ok.try_set(now_screen);
            let _ = alerts
                .mac_mic_perm
                .try_set(crate::onboarding::microphone_permission_status());
            if now_ax || now_im {
                crate::shortcuts::refresh_macos_after_permission();
            }
            if let Some(n) = s.recheck.try_get() {
                let _ = s.recheck.try_set(n.wrapping_add(1));
            }
            if let Err(err) = step_res {
                let _ = alerts.mac_action_error.try_set(err);
            }
            let _ = alerts.mac_perm_busy.try_set(None);
        });
    }
}

fn system_alert_modal(s: Studio, alerts: AlertState) -> AnyElement {
    let appearance = overlay_appearance(s);
    let last_kind = stored(None::<SystemAlertKind>);
    dynamic(move || {
        let Some(kind) = alerts.active_alert.get() else {
            last_kind.replace(None);
            return view().into_element();
        };
        let (loc, colors, is_dark, glass_on) = appearance.get();
        crate::i18n::set_active(loc);
        let t = Theme::resolve_with_glass(colors, is_dark, glass_on);
        nsh_core::element::provide_context(t);
        let newly_opened = last_kind.replace(Some(kind)) != Some(kind);

        let close_alert = move || match kind {
            SystemAlertKind::ReadonlyProtection => alerts.readonly_deferred.set(true),
            SystemAlertKind::UpgradeNotice => {
                crate::formal_migration::dismiss_upgrade_notice();
                s.upgrade_notice.set(false);
                if alerts.mac_blocking_missing.get_untracked() {
                    alerts.blocking_perm_deferred.set(true);
                }
            }
            SystemAlertKind::MacBlockingPermissions => alerts.blocking_perm_deferred.set(true),
        };

        let (title, role) = match kind {
            SystemAlertKind::ReadonlyProtection => (
                "应用设置加载失败，已进入只读保护",
                AccessibilityRole::AlertDialog,
            ),
            SystemAlertKind::UpgradeNotice => {
                ("已升级至全新原生版「说吧！」", AccessibilityRole::Dialog)
            }
            SystemAlertKind::MacBlockingPermissions => (
                "缺少核心权限，暂无法正常使用",
                AccessibilityRole::AlertDialog,
            ),
        };

        let header_icon: AnyElement = match kind {
            SystemAlertKind::ReadonlyProtection => {
                glyph(ALERT_CIRCLE_ICON, t.err, 18.).into_element()
            }
            SystemAlertKind::UpgradeNotice => dynamic(move || {
                let has_stale = !collect_upgrade_missing_perms(alerts).is_empty();
                glyph(
                    if has_stale {
                        SHIELD_ALERT_ICON
                    } else {
                        CHECK_CIRCLE_ICON
                    },
                    if has_stale { t.err } else { t.accent },
                    18.,
                )
            })
            .into_element(),
            SystemAlertKind::MacBlockingPermissions => {
                glyph(SHIELD_ALERT_ICON, t.err, 18.).into_element()
            }
        };

        let body: View = match kind {
            SystemAlertKind::ReadonlyProtection => {
                let err_detail = s.init_error.get();
                view()
                    .px(px(24.))
                    .pb(px(16.))
                    .gap(px(10.))
                    .child(
                        line(
                            "当前显示的可能不是真实配置，本次会话暂停写入以免覆盖磁盘文件。",
                            13.,
                            t.muted,
                        )
                        .line_height(nsh_core::LineHeight::Multiple(1.6)),
                    )
                    .when_some(err_detail, |v, detail| {
                        v.child(
                            text(crate::i18n::t(&detail).into_owned())
                                .font_family(MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(rgb(t.err))
                                .number_of_lines(3u32)
                                .text_overflow(nsh_core::EllipsizeMode::Tail),
                        )
                    })
            }
            SystemAlertKind::UpgradeNotice => {
                let open_qq = move || {
                    s.spawn_app(async move {
                        let _ = nsh_core::element::open_url(QQ_GROUP_URL).await;
                    });
                };
                let highlight_item = move |content: &'static str| {
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(9.))
                        .child(
                            view()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(rgb(t.accent)),
                        )
                        .child(
                            line(content, 12.5, t.fg)
                                .flex_1()
                                .min_w(px(0.))
                                .line_height(nsh_core::LineHeight::Multiple(1.5)),
                        )
                };
                view().px(px(24.)).pb(px(18.)).pt(px(2.)).child(dynamic(move || {
                    let narrow = s.width.get() < 560.;
                    let qr_size = if narrow { 84. } else { 114. };
                    let left_col = view()
                        .flex_col()
                        .gap(px(14.))
                        .when(!narrow, |v| v.flex_1().min_w(px(0.)))
                        .child(
                            line(
                                "你的设置、密钥、历史与模型已全部自动迁移保留。全新原生架构带来更低的内存占用与更顺滑的响应体验。",
                                13.,
                                t.muted,
                            )
                            .line_height(nsh_core::LineHeight::Multiple(1.65)),
                        )
                        .child(dynamic(move || {
                            let rows = collect_upgrade_missing_perms(alerts);
                            let err = alerts.mac_action_error.get();
                            if rows.is_empty() && err.is_empty() {
                                return view()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(highlight_item(
                                        "主窗口原生渲染，常驻待机内存大幅下降",
                                    ))
                                    .child(highlight_item(
                                        "原位承接全部配置与插件，支持随时无损回退旧版",
                                    ))
                                    .child(highlight_item(
                                        "使用中如遇问题或有改进建议，欢迎随时进群反馈",
                                    ));
                            }
                            let has_rows = !rows.is_empty();
                            view()
                                .flex_col()
                                .gap(px(8.))
                                .when(has_rows, |v| {
                                    v.child(
                                        line(
                                            "由于原生版变更了程序签名，macOS 需重新确认以下权限（后续更新不再需要）：",
                                            12.5,
                                            t.fg,
                                        )
                                        .font_weight(FontWeight::MEDIUM)
                                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                                    )
                                })
                                .when(has_rows, |v| {
                                    v.child(
                                        view().flex_col().gap(px(6.)).children(
                                            rows.into_iter().map(|perm| {
                                                missing_permission_row(s, alerts, perm)
                                            }),
                                        ),
                                    )
                                })
                                .when(!err.is_empty(), |v| {
                                    v.child(
                                        line(err, 12., t.err)
                                            .number_of_lines(2u32)
                                            .text_overflow(nsh_core::EllipsizeMode::Tail),
                                    )
                                })
                        }));

                    let qr_card = view()
                        .flex_none()
                        .p(px(7.))
                        .rounded(px(8.))
                        .bg(rgb(0xffffff))
                        .cursor_pointer()
                        .tooltip(tip("扫码或点击打开 QQ 加群链接"))
                        .on_press(open_qq)
                        .child(
                            nsh_core::element::svg(nsh_core::element::ImageSrc::svg_markup(
                                SAYIT_QQ_QR_SVG,
                            ))
                            .size(px(qr_size)),
                        );

                    let qq_copy = view()
                        .flex_col()
                        .gap(px(4.))
                        .when(!narrow, |v| v.items_center())
                        .when(narrow, |v| v.flex_1().min_w(px(0.)).items_start())
                        .child(
                            line("加入 QQ 交流群", 13., t.fg).font_weight(FontWeight::MEDIUM),
                        )
                        .child(
                            line("问题反馈、功能建议与版本尝鲜", 11.5, t.subtle)
                                .when(!narrow, |v| v.text_center())
                                .line_height(nsh_core::LineHeight::Multiple(1.45)),
                        )
                        .child(
                            action("点击直接加群", open_qq)
                                .h(px(26.))
                                .mt(px(4.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .bg(rgb(t.soft))
                                .hover(move |v| v.bg(rgb(blend(t.bg, t.accent, 18))))
                                .child(
                                    line("点击直接加群", 12., t.accent)
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                        );

                    let right_col = if narrow {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(14.))
                            .p(px(12.))
                            .rounded(px(10.))
                            .bg(t.subpanel_bg())
                            .child(qr_card)
                            .child(qq_copy)
                    } else {
                        view()
                            .flex_none()
                            .w(px(178.))
                            .p(px(14.))
                            .rounded(px(10.))
                            .bg(t.subpanel_bg())
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .child(qr_card)
                            .child(qq_copy)
                    };

                    if narrow {
                        view()
                            .flex_col()
                            .gap(px(14.))
                            .child(left_col)
                            .child(right_col)
                    } else {
                        view()
                            .flex_row()
                            .items_start()
                            .gap(px(24.))
                            .child(left_col)
                            .child(right_col)
                    }
                }))
            }
            SystemAlertKind::MacBlockingPermissions => view()
                .px(px(24.))
                .pb(px(16.))
                .gap(px(10.))
                .child(dynamic(move || {
                    let rows = collect_core_missing_perms(alerts);
                    let err = alerts.mac_action_error.get();
                    view()
                        .flex_col()
                        .gap(px(6.))
                        .children(
                            rows.into_iter()
                                .map(|perm| missing_permission_row(s, alerts, perm)),
                        )
                        .when(!err.is_empty(), |v| {
                            v.child(
                                line(err, 12., t.err)
                                    .number_of_lines(2u32)
                                    .text_overflow(nsh_core::EllipsizeMode::Tail),
                            )
                        })
                })),
        };

        let initial_focus_ref = element_ref();
        let pending_focus = stored(!s.preview);
        let focus_on_mount = move |btn: View| {
            btn.element_ref(&initial_focus_ref)
                .on_layout(move |_: &Bounds<Points>| {
                    if pending_focus.replace(false) {
                        initial_focus_ref.focus();
                    }
                })
        };

        let footer: View = match kind {
            SystemAlertKind::ReadonlyProtection => view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(24.))
                .pt(px(4.))
                .pb(px(20.))
                .child(
                    subtle_text_link("打开数据目录", move || open_data_dir(s)).ml(px(-6.)),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(focus_on_mount(secondary("稍后处理", close_alert).h(px(30.))))
                        .child(urgent_primary_button("立即重启", move || s.relaunch()).h(px(30.))),
                ),
            SystemAlertKind::UpgradeNotice => view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(24.))
                .pt(px(4.))
                .pb(px(20.))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .ml(px(-6.))
                        .child(subtle_text_link("打开备份目录", move || open_data_dir(s)))
                        .child(raw_line("·", 12., t.faint))
                        .child(subtle_text_link("反馈与诊断", move || {
                            close_alert();
                            if s.try_go(Page::Settings) {
                                let tab = if s.layout.get_untracked() == Layout::Pro {
                                    2
                                } else {
                                    panels::SIMPLE_SETTINGS_ABOUT
                                };
                                s.tab.set(tab);
                            } else {
                                s.modal.set(Some((Page::Settings, 0)));
                            }
                        }))
                        .when(
                            crate::identity::UPDATER_INSTALL_SUPPORTED
                                && crate::identity::legacy_rollback_asset().is_some(),
                            |v| {
                                v.child(raw_line("·", 12., t.faint)).child(dynamic(move || {
                                    let blocked = crate::settings_ext::rollback_blocked(s);
                                    subtle_text_link("回退到旧版", move || {
                                        if crate::settings_ext::rollback_blocked_untracked(s) {
                                            return;
                                        }
                                        close_alert();
                                        crate::settings_ext::open_rollback_legacy_dialog(s);
                                    })
                                    .disabled(blocked)
                                    .when(blocked, |v| {
                                        v.tooltip(tip(
                                            "任务进行中、正在下载更新、迁移或重置数据时暂不可回退",
                                        ))
                                    })
                                }))
                            },
                        ),
                )
                .child(dynamic(move || {
                    let has_stale = !collect_upgrade_missing_perms(alerts).is_empty();
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .when(has_stale, |v| {
                            v.child(focus_on_mount(secondary("稍后处理", close_alert).h(px(30.))))
                        })
                        .when(!has_stale, |v| {
                            v.child(focus_on_mount(button("开始使用", true, close_alert).h(px(30.))))
                        })
                })),
            SystemAlertKind::MacBlockingPermissions => view()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .px(px(24.))
                .pt(px(4.))
                .pb(px(20.))
                .child(focus_on_mount(secondary("稍后处理", close_alert).h(px(30.)))),
        };

        let prev_focus = capture_focus_origin();
        let modal_overlay_ref = element_ref();
        restore_focus_on_unmount(modal_overlay_ref, prev_focus);
        let start = if s.preview || reduce_motion() || !newly_opened {
            1.
        } else {
            0.
        };
        let scrim = animated_value(start);
        let phase = animated_value(start);
        let scale = animated_value(0.975 + 0.025 * start);
        let offset = animated_value((1. - start) * 8.);
        if start < 1. {
            let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
            let _ = scrim.timing(1., duration(160.), ease);
            let _ = phase.timing(1., duration(180.), ease);
            let _ = scale.timing(1., duration(180.), ease);
            let _ = offset.timing(0., duration(180.), ease);
        }

        overlay()
            .element_ref(&modal_overlay_ref)
            .on_cancel(close_alert)
            .absolute()
            .inset(px(0.))
            .z_index(55)
            .items_center()
            .justify_center()
            .p(px(20.))
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba(if is_dark { 0x000000ad } else { 0x0f172a4d }))
                    .bind_opacity(&scrim)
                    .on_press(close_alert),
            )
            .child(
                view()
                    .w_full()
                    .max_w(px(if kind == SystemAlertKind::UpgradeNotice {
                        UPGRADE_NOTICE_MODAL_WIDTH
                    } else {
                        SYSTEM_ALERT_MODAL_WIDTH
                    }))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(t.overlay_bg())
                    .when(t.glass, |v| v.backdrop_blur(px(12.)))
                    .shadow(menu_shadow())
                    .role(role)
                    .label(crate::i18n::t(title).into_owned())
                    .bind_opacity(&phase)
                    .bind_scale(&scale)
                    .bind_translate_y(&offset)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .px(px(24.))
                            .pt(px(20.))
                            .pb(px(14.))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(header_icon)
                                    .child(
                                        line(title, 15.5, t.fg)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate(),
                                    ),
                            )
                            .child(
                                tool("关闭", CLOSE, close_alert)
                                    .w(px(26.))
                                    .h(px(26.))
                                    .mr(px(-6.)),
                            ),
                    )
                    .child(body)
                    .child(footer),
            )
            .into_element()
    })
}

fn shortcut_conflict_overlay(s: Studio) -> AnyElement {
    let appearance = overlay_appearance(s);
    let was_open = stored(false);
    dynamic(move || {
        let Some(reason) = s.shortcut_conflict.get() else {
            was_open.replace(false);
            return view().into_element();
        };
        let (loc, colors, is_dark, glass_on) = appearance.get();
        crate::i18n::set_active(loc);
        let t = Theme::resolve_with_glass(colors, is_dark, glass_on);
        nsh_core::element::provide_context(t);
        let newly_opened = !was_open.replace(true);
        let close = move || s.shortcut_conflict.set(None);
        const TRIANGLE_ALERT: &str =
            "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3M12 9v4M12 17h.01";
        let prev_focus = capture_focus_origin();
        let modal_overlay_ref = element_ref();
        restore_focus_on_unmount(modal_overlay_ref, prev_focus);
        let start = if s.preview || reduce_motion() || !newly_opened {
            1.
        } else {
            0.
        };
        let scrim = animated_value(start);
        let phase = animated_value(start);
        let scale = animated_value(0.975 + 0.025 * start);
        let offset = animated_value((1. - start) * 8.);
        if start < 1. {
            let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
            let _ = scrim.timing(1., duration(160.), ease);
            let _ = phase.timing(1., duration(180.), ease);
            let _ = scale.timing(1., duration(180.), ease);
            let _ = offset.timing(0., duration(180.), ease);
        }
        overlay()
            .element_ref(&modal_overlay_ref)
            .on_cancel(close)
            .absolute()
            .inset(px(0.))
            .z_index(92)
            .items_center()
            .justify_center()
            .p(px(20.))
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba(if is_dark { 0x000000ad } else { 0x0f172a4d }))
                    .bind_opacity(&scrim)
                    .on_press(close),
            )
            .child(
                view()
                    .w_full()
                    .max_w(px(448.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(t.overlay_bg())
                    .when(t.glass, |v| v.backdrop_blur(px(12.)))
                    .shadow(menu_shadow())
                    .role(AccessibilityRole::AlertDialog)
                    .label(crate::i18n::t("快捷键冲突").into_owned())
                    .bind_opacity(&phase)
                    .bind_scale(&scale)
                    .bind_translate_y(&offset)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .px(px(24.))
                            .pt(px(20.))
                            .pb(px(10.))
                            .child(line("快捷键冲突", 15., t.fg).font_weight(FontWeight::SEMIBOLD)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_start()
                            .gap(px(12.))
                            .px(px(24.))
                            .pb(px(16.))
                            .child(
                                view()
                                    .flex_none()
                                    .w(px(32.))
                                    .h(px(32.))
                                    .rounded_full()
                                    .bg(rgb(blend(t.bg, t.warn, 12)))
                                    .items_center()
                                    .justify_center()
                                    .child(glyph(TRIANGLE_ALERT, t.warn, 16.)),
                            )
                            .child(
                                line(reason, 13., t.muted)
                                    .flex_1()
                                    .min_w(px(0.))
                                    .line_height(nsh_core::LineHeight::Multiple(1.6)),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .px(px(24.))
                            .pt(px(4.))
                            .pb(px(20.))
                            .child(cancel_primary_button("知道了", !s.preview, close).h(px(28.))),
                    ),
            )
            .into_element()
    })
}

fn pro_mode_tip(
    s: Studio,
    settings_anchor: ElementRef,
    active_alert: Memo<Option<SystemAlertKind>>,
) -> AnyElement {
    // 进入设置页或切换到专业模式时自动关闭并清零挂起的提示，避免切回简洁模式后再次弹出。
    effect(move || {
        let on_settings = s.page.get() == Settings;
        let is_pro = s.layout.get() == Layout::Pro || s.prefs.with(|p| p.pro);
        if (on_settings || is_pro)
            && s.prefs.with_untracked(|p| p.pro_mode_tip_pending)
        {
            s.prefs.update(|p| {
                p.pro_mode_tip_pending = false;
                p.pro_mode_tip_dismissed = true;
            });
        }
    });
    let appearance = overlay_appearance(s);
    let hidden_by_prefs = computed(move || {
        s.prefs.with(|p| {
            p.needs_setup || !p.pro_mode_tip_pending || p.pro_mode_tip_dismissed || p.pro
        })
    });
    let was_open = stored(false);
    dynamic(move || {
        if s.preview
            || s.layout.get() == Layout::Pro
            || s.modal.get().is_some()
            || active_alert.get().is_some()
            || hidden_by_prefs.get()
        {
            was_open.replace(false);
            return view().into_element();
        }
        let (loc, colors, is_dark, glass_on) = appearance.get();
        crate::i18n::set_active(loc);
        let t = Theme::resolve_with_glass(colors, is_dark, glass_on);
        nsh_core::element::provide_context(t);
        let newly_opened = !was_open.replace(true);
        let dismiss = move || {
            s.prefs.update(|p| {
                p.pro_mode_tip_pending = false;
                p.pro_mode_tip_dismissed = true;
            });
        };
        let start = if reduce_motion() || !newly_opened {
            1.
        } else {
            0.
        };
        let phase = animated_value(start);
        let dy = animated_value((1. - start) * -4.);
        if start < 1. {
            let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
            let _ = phase.timing(1., duration(160.), ease);
            let _ = dy.timing(0., duration(160.), ease);
        }
        overlay()
            .anchor(&settings_anchor)
            .placement(Placement::Bottom)
            .align(Align::Center)
            .offset(px(8.))
            .on_press_outside(move |_: &Point<Points>| dismiss())
            .on_cancel(dismiss)
            .child(
                view()
                    .relative()
                    .w(px(264.))
                    .pt(px(4.))
                    .role(AccessibilityRole::Summary)
                    .label(crate::i18n::t("专业模式切换提示").into_owned())
                    .accessibility_live_region(|| LiveRegion::Polite)
                    .bind_opacity(&phase)
                    .bind_translate_y(&dy)
                    .child(
                        view()
                            .w_full()
                            .p(px(14.))
                            .gap(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(t.edge))
                            .bg(rgb(t.overlay))
                            .shadow(menu_shadow())
                            .child(
                                line("想尝试更多进阶功能？", 13., t.fg)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                line(
                                    "可在「设置」里切换到专业模式，解锁听写历史、应用规则、快捷键方案与高级调试。",
                                    12.,
                                    t.subtle,
                                )
                                .line_height(nsh_core::LineHeight::Multiple(1.55)),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .justify_end()
                                    .items_center()
                                    .gap(px(6.))
                                    .pt(px(2.))
                                    .child(
                                        action("去设置", move || {
                                            dismiss();
                                            if s.try_go(Settings) {
                                                s.tab.set(panels::SIMPLE_SETTINGS_APPEARANCE);
                                            }
                                        })
                                        .h(px(26.))
                                        .px(px(8.))
                                        .rounded(px(6.))
                                        .hover(move |v| v.bg(t.hover_bg()))
                                        .child(line("去设置", 12., t.muted)),
                                    )
                                    .child(button("知道了", true, dismiss).h(px(26.))),
                            ),
                    )
                    .child(
                        view()
                            .absolute()
                            .top(px(0.))
                            .left(relative(0.5))
                            .ml(px(-4.))
                            .w(px(8.))
                            .h(px(8.))
                            .rotate(deg(45.))
                            .bg(rgb(t.overlay))
                            .border_t_1()
                            .border_l_1()
                            .border_color(rgb(t.edge))
                            .pointer_events(PointerEvents::None),
                    ),
            )
            .into_element()
    })
}

struct UpdateCardData {
    signature: String,
    title: String,
    description: String,
}

fn build_update_card_data(s: Studio, loc: crate::i18n::Locale) -> Option<UpdateCardData> {
    let snap = s.update_check.get();
    let installed = s.installed.get();
    let (auto_check, dismissed_sig, app_rel, model_updates, extra_updates, plugin_updates) =
        s.prefs.with(|p| {
            let rel = snap.available.clone().filter(|r| {
                p.updater.ignored_app_version != r.version
                    || snap.downloading
                    || snap.ready_path.is_some()
            });
            let models = s.downloads.visible_updates(p, installed);
            let extras = s.downloads.visible_extra_updates(p);
            let plugins = s.plugins.available_updates(p);
            (
                p.updater.auto_check,
                p.updater.dismissed_update_signature.clone(),
                rel,
                models,
                extras,
                plugins,
            )
        });
    if !auto_check {
        return None;
    }
    let model_n = model_updates.len() + extra_updates.len();
    let plugin_n = plugin_updates.len();
    if app_rel.is_none() && model_n == 0 && plugin_n == 0 {
        return None;
    }
    let mut sig_parts = Vec::new();
    if let Some(ref rel) = app_rel {
        sig_parts.push(format!("app:{}", rel.version));
    }
    for (pack, upd) in &model_updates {
        sig_parts.push(format!("m:{}:{}", pack.manifest().id, upd.version));
    }
    for (_, upd) in &extra_updates {
        sig_parts.push(format!("m:{}:{}", upd.id, upd.version));
    }
    for (_, next) in &plugin_updates {
        sig_parts.push(format!("p:{}:{}", next.id, next.version));
    }
    let signature = sig_parts.join("|");
    if signature.is_empty() || dismissed_sig == signature {
        return None;
    }
    let list_sep = if loc == crate::i18n::Locale::En {
        ", "
    } else {
        "、"
    };
    let fmt_v = |v: &str| {
        let trimmed = v.trim();
        if trimmed.starts_with('v') || trimmed.starts_with('V') {
            trimmed.to_owned()
        } else {
            format!("v{trimmed}")
        }
    };
    let (title, description) = if let Some(ref rel) = app_rel {
        let v = fmt_v(&rel.version);
        if model_n > 0 || plugin_n > 0 {
            let mut extras = Vec::new();
            if model_n > 0 {
                extras.push(format!("{model_n} 个模型"));
            }
            if plugin_n > 0 {
                extras.push(format!("{plugin_n} 个插件"));
            }
            let mut names = Vec::new();
            for (pack, _) in &model_updates {
                names.push(pack.manifest().name.clone());
            }
            for (_, upd) in &extra_updates {
                names.push(upd.name.clone());
            }
            for (inst, _) in &plugin_updates {
                names.push(inst.name.clone());
            }
            (
                format!("发现软件 {v} 及 {}更新", extras.join("、")),
                format!("{} 也有新版本可升级", names.join("、")),
            )
        } else if snap.ready_path.is_some() {
            (
                format!("软件 {v} 已就绪"),
                "安装包已下载并校验通过，随时可以安装".to_owned(),
            )
        } else {
            let size_str = snap
                .wire_available
                .as_ref()
                .filter(|w| w.size_bytes > 0)
                .map(|w| crate::model_list::bytes(w.size_bytes));
            let desc = match size_str {
                Some(sz) => format!("{sz} · 点击查看更新内容并下载"),
                None => "点击查看更新内容与下载方式".to_owned(),
            };
            (format!("发现软件新版本 {v}"), desc)
        }
    } else if model_n == 1 && plugin_n == 0 {
        if let Some((pack, upd)) = model_updates.first() {
            let cur = s.prefs.with_untracked(|p| pack.manifest_for(p).version);
            let note = upd.notes.trim();
            let desc = if !note.is_empty() {
                note.to_owned()
            } else if upd.size_bytes > 0 {
                format!(
                    "当前 {} · {}",
                    fmt_v(&cur),
                    crate::model_list::bytes(upd.size_bytes)
                )
            } else {
                format!("当前 {}", fmt_v(&cur))
            };
            (
                format!("{} 可更新至 {}", pack.manifest().name, fmt_v(&upd.version)),
                desc,
            )
        } else {
            let (cur, upd) = &extra_updates[0];
            let note = upd.notes.trim();
            let desc = if !note.is_empty() {
                note.to_owned()
            } else if upd.size_bytes > 0 {
                format!(
                    "当前 {} · {}",
                    fmt_v(cur),
                    crate::model_list::bytes(upd.size_bytes)
                )
            } else {
                format!("当前 {}", fmt_v(cur))
            };
            (
                format!("{} 可更新至 {}", upd.name, fmt_v(&upd.version)),
                desc,
            )
        }
    } else if plugin_n == 1 && model_n == 0 {
        let (inst, next) = &plugin_updates[0];
        let note = next.notes.trim();
        let desc = if !note.is_empty() {
            note.to_owned()
        } else if next.bytes > 0 {
            format!(
                "当前 {} · {}",
                fmt_v(&inst.version),
                crate::model_list::bytes(next.bytes)
            )
        } else {
            format!("当前 {}", fmt_v(&inst.version))
        };
        (
            format!("{} 可更新至 {}", inst.name, fmt_v(&next.version)),
            desc,
        )
    } else if model_n > 0 && plugin_n > 0 {
        let mut names = Vec::new();
        for (pack, upd) in &model_updates {
            names.push(format!(
                "{} ({})",
                crate::i18n::t(&pack.manifest().name),
                fmt_v(&upd.version)
            ));
        }
        for (_, upd) in &extra_updates {
            names.push(format!(
                "{} ({})",
                crate::i18n::t(&upd.name),
                fmt_v(&upd.version)
            ));
        }
        for (inst, next) in &plugin_updates {
            names.push(format!(
                "{} ({})",
                crate::i18n::t(&inst.name),
                fmt_v(&next.version)
            ));
        }
        (
            format!("{model_n} 个本地模型与 {plugin_n} 个插件有更新"),
            names.join(list_sep),
        )
    } else if plugin_n > 0 {
        let names: Vec<String> = plugin_updates
            .iter()
            .map(|(inst, next)| {
                format!(
                    "{} ({})",
                    crate::i18n::t(&inst.name),
                    fmt_v(&next.version)
                )
            })
            .collect();
        (format!("{plugin_n} 个官方插件有更新"), names.join(list_sep))
    } else {
        let mut names = Vec::new();
        for (pack, upd) in &model_updates {
            names.push(format!(
                "{} ({})",
                crate::i18n::t(&pack.manifest().name),
                fmt_v(&upd.version)
            ));
        }
        for (_, upd) in &extra_updates {
            names.push(format!(
                "{} ({})",
                crate::i18n::t(&upd.name),
                fmt_v(&upd.version)
            ));
        }
        (format!("{model_n} 个本地模型有更新"), names.join(list_sep))
    };

    Some(UpdateCardData {
        signature,
        title,
        description,
    })
}

fn corner_card_shell(t: Theme, urgent: bool) -> View {
    view()
        .w(px(CORNER_CARD_WIDTH))
        .max_w(relative(1.))
        .p(px(14.))
        .gap(px(10.))
        .rounded(px(10.))
        .border_1()
        .border_color(if urgent {
            rgba((t.err << 8) | 0x66)
        } else {
            rgb(t.edge)
        })
        .bg(rgb(t.overlay))
        .shadow(menu_shadow())
}

fn animate_corner_card(v: View, newly_shown: bool, preview: bool) -> AnyElement {
    if !newly_shown || preview || reduce_motion() {
        return v.into_element();
    }
    let opacity = animated_value(0.);
    let dy = animated_value(8.);
    let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
    let _ = opacity.timing(1., duration(170.), ease);
    let _ = dy.timing(0., duration(170.), ease);
    v.bind_opacity(&opacity)
        .bind_translate_y(&dy)
        .into_element()
}

fn corner_static_cards(
    s: Studio,
    alerts: AlertState,
    static_stack_h: Signal<f32>,
) -> AnyElement {
    let readonly_shown = stored(false);
    let mac_perm_shown = stored(false);
    let update_shown = stored(false);
    let env_hint_shown = stored(false);
    let appearance = overlay_appearance(s);
    cleanup(move || {
        let _ = static_stack_h.try_set(0.);
    });

    dynamic(move || {
        #[cfg(target_os = "macos")]
        let _ = (
            alerts.mac_screen_ok.get(),
            alerts.mac_im_ok.get(),
            alerts.mac_mic_perm.get(),
        );

        let modal_open = s.modal.get().is_some();
        let system_alert_open = alerts.active_alert.get().is_some();
        let can_save = s.can_save.get();
        let readonly_deferred = alerts.readonly_deferred.get();
        let mac_blocking_missing = alerts.mac_blocking_missing.get();
        let blocking_perm_deferred = alerts.blocking_perm_deferred.get();
        let env_hint_dismissed = alerts.env_hint_dismissed.get();

        let (loc, colors, is_dark, glass_on) = appearance.get();
        crate::i18n::set_active(loc);

        let update_payload = if !s.preview && !modal_open && !system_alert_open {
            build_update_card_data(s, loc)
        } else {
            None
        };
        let env_summary = if !s.preview
            && !modal_open
            && !system_alert_open
            && !env_hint_dismissed
            && can_save
            && !mac_blocking_missing
            && update_payload.is_none()
        {
            about::pending_summary(s)
        } else {
            None
        };

        let vis = select_corner_static_cards(
            s.preview,
            modal_open,
            system_alert_open,
            can_save,
            readonly_deferred,
            mac_blocking_missing,
            blocking_perm_deferred,
            update_payload.is_some(),
            env_summary.is_some(),
            env_hint_dismissed,
        );

        if !vis.readonly_card {
            readonly_shown.replace(false);
        }
        if !vis.mac_perm_card {
            mac_perm_shown.replace(false);
        }
        if !vis.update_card {
            update_shown.replace(false);
        }
        if !vis.env_hint_card {
            env_hint_shown.replace(false);
        }
        if !vis.any() {
            if static_stack_h.get_untracked() != 0. {
                static_stack_h.set(0.);
            }
            return view().into_element();
        }

        let t = Theme::resolve_with_glass(colors, is_dark, glass_on);
        nsh_core::element::provide_context(t);

        let mut cards: Vec<AnyElement> = Vec::new();

        // 1a. 只读保护降级收口卡（紧急红）
        if vis.readonly_card {
            let newly = !readonly_shown.replace(true);
            let card = corner_card_shell(t, true)
                .role(AccessibilityRole::Alert)
                .accessibility_live_region(|| LiveRegion::Assertive)
                .label(crate::i18n::t("只读保护").into_owned())
                .child(
                    view()
                        .gap(px(4.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(view().size(px(8.)).rounded_full().bg(rgb(t.err)))
                                .child(
                                    line("只读保护", 12., t.err)
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                        )
                        .child(
                            line("设置加载失败，修改不会保存", 13., t.fg)
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .child(
                    view().flex_row().justify_end().child(
                        urgent_primary_button("查看详情", move || {
                            alerts.readonly_deferred.set(false);
                        })
                        .h(px(26.)),
                    ),
                );
            cards.push(animate_corner_card(card, newly, s.preview));
        }

        // 1b. macOS 核心权限降级收口卡（紧急红）
        if vis.mac_perm_card {
            let newly = !mac_perm_shown.replace(true);
            let mut missing_names = Vec::new();
            if !alerts.mac_ax_ok.get() {
                missing_names.push(crate::i18n::t("辅助功能").into_owned());
            }
            if is_mic_denied(alerts.mac_mic_perm.get()) {
                missing_names.push(crate::i18n::t("麦克风").into_owned());
            }
            if alerts.mac_needs_im.get() && !alerts.mac_im_ok.get() {
                missing_names.push(crate::i18n::t("输入监控").into_owned());
            }
            let count = missing_names.len().max(1);
            let sep = if loc == crate::i18n::Locale::En {
                ", "
            } else {
                "、"
            };
            let joined = missing_names.join(sep);
            let card = corner_card_shell(t, true)
                .role(AccessibilityRole::Alert)
                .accessibility_live_region(|| LiveRegion::Assertive)
                .label(crate::i18n::t("核心权限未就绪").into_owned())
                .child(
                    view()
                        .gap(px(4.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(view().size(px(8.)).rounded_full().bg(rgb(t.err)))
                                .child(
                                    line("核心权限未就绪", 12., t.err)
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                        )
                        .child(
                            line(format!("{count} 项核心权限待授权"), 13., t.fg)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .when(!joined.is_empty(), |v| {
                            v.child(raw_line(joined, 12., t.subtle).truncate())
                        }),
                )
                .child(
                    view().flex_row().justify_end().child(
                        urgent_primary_button("立即授权", move || {
                            alerts.blocking_perm_deferred.set(false);
                        })
                        .h(px(26.)),
                    ),
                );
            cards.push(animate_corner_card(card, newly, s.preview));
        }

        // 2a. 软件 / 模型 / 插件更新提醒卡（强调蓝）
        if vis.update_card
            && let Some(upd) = update_payload
        {
            let newly = !update_shown.replace(true);
            let sig_close = upd.signature.clone();
            let sig_later = upd.signature.clone();
            let sig_view = upd.signature;
            let card = corner_card_shell(t, false)
                .role(AccessibilityRole::Summary)
                .accessibility_live_region(|| LiveRegion::Polite)
                .label(crate::i18n::t("发现可用更新").into_owned())
                .child(
                    view()
                        .flex_row()
                        .items_start()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(4.))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            view().size(px(8.)).rounded_full().bg(rgb(t.accent)),
                                        )
                                        .child(
                                            line("发现可用更新", 12., t.accent)
                                                .font_weight(FontWeight::MEDIUM),
                                        ),
                                )
                                .child(
                                    line(upd.title, 13., t.fg).font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(
                                    line(upd.description, 12., t.subtle)
                                        .line_height(nsh_core::LineHeight::Multiple(1.5))
                                        .number_of_lines(2u32)
                                        .text_overflow(nsh_core::EllipsizeMode::Tail),
                                ),
                        )
                        .child(
                            tool("稍后提醒", CLOSE, move || {
                                let sig = sig_close.clone();
                                s.prefs
                                    .update(|p| p.updater.dismissed_update_signature = sig);
                            })
                            .w(px(24.))
                            .h(px(24.)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            button("稍后再说", false, move || {
                                let sig = sig_later.clone();
                                s.prefs
                                    .update(|p| p.updater.dismissed_update_signature = sig);
                            })
                            .h(px(26.)),
                        )
                        .child(
                            button("查看更新", true, move || {
                                let sig = sig_view.clone();
                                s.prefs
                                    .update(|p| p.updater.dismissed_update_signature = sig);
                                s.modal.set(Some(crate::settings_ext::UPDATE_DIALOG));
                            })
                            .h(px(26.)),
                        ),
                );
            cards.push(animate_corner_card(card, newly, s.preview));
        }

        // 2b. 次要环境建议卡（强调蓝，全部就绪或存在紧急卡/更新卡时不显示）
        if vis.env_hint_card
            && let Some(summary) = env_summary
        {
            let newly = !env_hint_shown.replace(true);
            let action_target = summary.action;
            let card = corner_card_shell(t, false)
                .role(AccessibilityRole::Summary)
                .accessibility_live_region(|| LiveRegion::Polite)
                .label(crate::i18n::t("环境提醒").into_owned())
                .child(
                    view()
                        .flex_row()
                        .items_start()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(4.))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            view().size(px(8.)).rounded_full().bg(rgb(t.accent)),
                                        )
                                        .child(
                                            line("环境提醒", 12., t.accent)
                                                .font_weight(FontWeight::MEDIUM),
                                        ),
                                )
                                .child(
                                    line(summary.message, 13., t.fg)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .number_of_lines(1u32)
                                        .text_overflow(nsh_core::EllipsizeMode::Tail),
                                ),
                        )
                        .child(
                            tool("暂不提醒", CLOSE, move || {
                                alerts.env_hint_dismissed.set(true);
                            })
                            .w(px(24.))
                            .h(px(24.)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            button("暂不提醒", false, move || {
                                alerts.env_hint_dismissed.set(true);
                            })
                            .h(px(26.)),
                        )
                        .child(
                            button("查看", true, move || match &action_target {
                                about::PendingAction::Environment => {
                                    s.modal.set(Some((Page::Settings, 1)));
                                }
                                about::PendingAction::Models {
                                    tab,
                                    custom_provider,
                                } => {
                                    if s.try_go(Page::Models) {
                                        s.active_custom_provider.set(custom_provider.clone());
                                        s.tab.set(*tab);
                                    }
                                }
                            })
                            .h(px(26.)),
                        ),
                );
            cards.push(animate_corner_card(card, newly, s.preview));
        }

        overlay()
            .absolute()
            .bottom(px(16.))
            .left(px(16.))
            .right(px(16.))
            .z_index(60)
            .flex_col()
            .items_end()
            .pointer_events(PointerEvents::BoxNone)
            .child(
                view()
                    .w(px(CORNER_CARD_WIDTH))
                    .max_w(relative(1.))
                    .flex_col()
                    .gap(px(10.))
                    .pointer_events(PointerEvents::BoxNone)
                    .on_layout(move |b: &Bounds<Points>| {
                        let h = b.size.height.0.max(0.);
                        if (static_stack_h.get_untracked() - h).abs() > 0.5 {
                            static_stack_h.set(h);
                        }
                    })
                    .children(cards),
            )
            .into_element()
    })
}

fn corner_toast_overlay(s: Studio, static_stack_h: Signal<f32>) -> AnyElement {
    let last_toast = stored(None::<(u64, String)>);
    let appearance = overlay_appearance(s);

    dynamic(move || {
        let seq = s.message_seq.get();
        let msg = s.message.get();
        if msg.is_empty() {
            last_toast.replace(None);
            return view().into_element();
        }

        let (loc, colors, is_dark, glass_on) = appearance.get();
        crate::i18n::set_active(loc);
        let t = Theme::resolve_with_glass(colors, is_dark, glass_on);
        nsh_core::element::provide_context(t);

        let err = match s.toast_tone.get() {
            Some((ref m, crate::state::ToastTone::Err)) if m == &msg => true,
            Some((ref m, crate::state::ToastTone::Info)) if m == &msg => false,
            _ => is_error_toast(&msg),
        };
        let custom_action = s
            .toast_action
            .get()
            .filter(|(m, _, _)| m == &msg)
            .map(|(_, label, cb)| (label, cb));
        let newly = last_toast.with(|prev| {
            !matches!(prev.as_ref(), Some((p_seq, p_msg)) if *p_seq == seq && p_msg == &msg)
        });
        last_toast.replace(Some((seq, msg.clone())));

        let card = corner_card_shell(t, err)
            .gap(px(8.))
            .role(if err {
                AccessibilityRole::Alert
            } else {
                AccessibilityRole::Summary
            })
            .accessibility_live_region(move || {
                if err {
                    LiveRegion::Assertive
                } else {
                    LiveRegion::Polite
                }
            })
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        view()
                            .mt(px(5.))
                            .size(px(8.))
                            .rounded_full()
                            .flex_none()
                            .bg(rgb(if err { t.err } else { t.accent })),
                    )
                    .child(
                        view().flex_1().min_w(px(0.)).child(
                            scroll().w_full().max_h(px(120.)).child(
                                line(msg, 12.5, t.fg)
                                    .w_full()
                                    .line_height(nsh_core::LineHeight::Multiple(1.5)),
                            ),
                        ),
                    )
                    .child(
                        tool("关闭提示", CLOSE, move || {
                            s.toast_tone.set(None);
                            s.toast_action.replace(None);
                            s.message.set(String::new());
                        })
                        .w(px(24.))
                        .h(px(24.))
                        .flex_none(),
                    ),
            )
            .when_some(custom_action, |v, (act_label, cb)| {
                v.child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .child(link_button(&act_label, move || {
                            s.toast_action.replace(None);
                            s.toast_tone.set(None);
                            s.message.set(String::new());
                            cb();
                        })),
                )
            });

        overlay()
            .absolute()
            .bottom(move || {
                let static_h = static_stack_h.get();
                Length::from(px(16. + if static_h > 0. { static_h + 10. } else { 0. }))
            })
            .left(px(16.))
            .right(px(16.))
            .z_index(100)
            .flex_col()
            .items_end()
            .pointer_events(PointerEvents::BoxNone)
            .child(animate_corner_card(card, newly, s.preview))
            .into_element()
    })
}

pub(crate) fn show_history(s: Studio) {
    if s.modal.get_untracked() == Some(crate::onboarding::DIALOG) {
        return;
    }
    if s.layout.get_untracked() == Layout::Pro {
        s.go(History)
    } else {
        s.modal.set(Some((History, 0)))
    }
}
fn tab_icons(page: Page) -> Vec<&'static str> {
    match page {
        Dictation => vec![icon_path(Dictation), icon_path(Assistant), ORB],
        Transcript => vec![IMPORT, icon_path(Dictation)],
        Captions => vec![
            icon_path(Assistant),
            "M8 8a6 6 0 0 0 0 8m8-8a6 6 0 0 1 0 8M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14M14 12a2 2 0 1 0-4 0 2 2 0 1 0 4 0",
            panels::EDIT,
        ],
        _ => vec![],
    }
}

fn nav(
    s: Studio,
    p: Page,
    label: &str,
    active: bool,
    vertical: bool,
    small: bool,
    short: bool,
) -> View {
    let t = theme();
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    let color = if active {
        t.accent
    } else if vertical {
        t.subtle
    } else {
        t.muted
    };
    let h_pad = if vertical {
        2.
    } else if small {
        5.
    } else if short {
        8.
    } else {
        12.
    };
    let item_gap = if vertical {
        2.
    } else if short {
        4.
    } else {
        6.
    };
    action(p.name(), move || s.go(p))
        .accessibility_state(AccessibilityState {
            selected: active,
            ..Default::default()
        })
        .hover(move |v| v.bg(if active { rgb(t.soft) } else { t.hover_bg() }))
        .border_1()
        .px(px(h_pad))
        .gap(px(item_gap))
        .h(px(28.))
        .when(vertical, |v| {
            v.flex_col()
                .w(px(if en { 56. } else { 48. }))
                .h(px(46.))
        })
        .bg(if active { rgb(t.soft) } else { t.canvas_bg() })
        .border_color(if active { rgb(t.soft_border) } else { rgba(0) })
        .when(!small, |v| {
            v.child(glyph(
                if p == Assistant && !vertical {
                    GRID
                } else {
                    icon_path(p)
                },
                color,
                if vertical { 17. } else { 13.5 },
            ))
        })
        .child(
            line(
                label,
                if vertical {
                    if en { 10. } else { 11. }
                } else {
                    12.5
                },
                color,
            )
            .when(vertical, |v| v.max_w(relative(1.)).truncate())
            .when(active, |v| {
                v.font_weight(if vertical {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
            }),
        )
}

fn toolbar(
    s: Studio,
    page: Page,
    mode: Layout,
    short: bool,
    settings_btn_ref: ElementRef,
) -> View {
    let t = theme();
    let bar = desk::title_bar();
    let narrow = mode == Layout::Single;
    let pro = mode == Layout::Pro;
    if cfg!(target_os = "macos") && pro {
        return view();
    }
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    let compact = narrow || (short && en);
    let right = if cfg!(windows) {
        bar.right.0.max(138.)
    } else {
        bar.right.0
    };
    let navigation = move || {
        view()
            .disabled(move || s.modal.get() == Some(crate::onboarding::DIALOG))
            .flex_row()
            .gap(px(if short { 2. } else { 4. }))
            .items_center()
            .justify_center()
            .children(
                [
                    (Dictation, "语音输入"),
                    (Captions, "字幕工具"),
                    (Transcript, "录音转写"),
                    (Assistant, "更多功能"),
                    (Settings, "设置"),
                ]
                .map(|(p, label)| {
                    let btn = nav(
                        s,
                        p,
                        label,
                        p == page || p == Settings && matches!(page, Lexicon | Models),
                        false,
                        compact,
                        short,
                    );
                    if p == Settings {
                        btn.element_ref(&settings_btn_ref)
                    } else {
                        btn
                    }
                }),
            )
    };
    let history = move || {
        action("听写历史", move || show_history(s))
            .disabled(move || s.modal.get() == Some(crate::onboarding::DIALOG))
            .tooltip(tip("听写历史"))
            .w(px(26.))
            .h(px(26.))
            .px(px(0.))
            .child(icon(History, t.muted, 15.))
    };
    view()
        .flex_col()
        .flex_none()
        .border_b_1()
        .border_color(rgb(t.line))
        .when(is_desktop(), |v| {
            let symmetric = !pro && !narrow && !short;
            let left_inner = view()
                .w_full()
                .h_full()
                .flex_row()
                .items_center()
                .pl(px(bar.left.0 + if short { 10. } else { 16. }))
                .when(cfg!(windows), |v| {
                    v.child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(if short { 6. } else { 8. }))
                            .when(!short, |b| b.min_w(px(104.)))
                            .child(app_mark())
                            .child(
                                line("说吧!", 13., t.fg).font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                });
            let right_inner = view()
                .w_full()
                .h_full()
                .flex_row()
                .items_center()
                .justify_end()
                .pr(px(right + if cfg!(target_os = "macos") { 12. } else { 6. }))
                .child(dynamic(move || {
                    if s.modal.get() == Some(crate::onboarding::DIALOG) {
                        return view();
                    }
                    let (app_avail, model_n, plugin_n) = unified_update_counts(s);
                    let has_upd = app_avail || model_n > 0 || plugin_n > 0;
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .when(!pro && has_upd, |v| {
                            v.child(
                                action("查看可用更新", move || {
                                    s.modal
                                        .set(Some(crate::settings_ext::UPDATE_DIALOG));
                                })
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .bg(rgb(t.soft))
                                .border_1()
                                .border_color(rgb(t.soft_border))
                                .gap(px(5.))
                                .child(view().size(px(6.)).rounded_full().bg(rgb(t.accent)))
                                .child(
                                    line("有更新", 11.5, t.accent)
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                            )
                        })
                        .when(!pro, |v| v.child(history()))
                }));
            v.child(
                view()
                    .h(px(41.))
                    .flex_row()
                    .items_center()
                    .window_drag(true)
                    .child(
                        // 左右外层槽保持零内边距且对称 flex_1 + min_w(0)，避免右侧窗口按钮留白
                        // （144px）与左侧 Logo 留白（16px）不等宽把中间导航 Tab 推偏。
                        view()
                            .flex_1()
                            .h_full()
                            .when(symmetric, |v| v.min_w(px(0.)).overflow_hidden())
                            .child(left_inner),
                    )
                    .when(!pro && !narrow, |v| {
                        v.child(
                            view().flex_none().child(when(
                                move || s.modal.get() != Some(crate::onboarding::DIALOG),
                                navigation,
                            )),
                        )
                    })
                    .child(
                        view()
                            .flex_1()
                            .h_full()
                            .when(symmetric, |v| v.min_w(px(0.)).overflow_hidden())
                            .child(right_inner),
                    ),
            )
        })
        .when(narrow, |v| {
            v.child(when(
                move || s.modal.get() != Some(crate::onboarding::DIALOG),
                move || navigation().h(px(40.)),
            ))
        })
}

fn rail(s: Studio, page: Page) -> View {
    let t = theme();
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    let (app_avail, model_n, plugin_n) = unified_update_counts(s);
    let item = move |(p, label)| {
        let dot = (p == Models && (model_n > 0 || plugin_n > 0)) || (p == Settings && app_avail);
        let tip_text = if dot {
            crate::i18n::t(&format!("{label}（有可用更新）")).into_owned()
        } else {
            crate::i18n::t(label).into_owned()
        };
        view()
            .relative()
            .child(
                nav(s, p, label, p == page, true, false, false)
                    .tooltip(tip_raw(tip_text)),
            )
            .when(dot, |v| {
                v.child(
                    view()
                        .absolute()
                        .top(px(4.))
                        .right(px(7.))
                        .size(px(8.))
                        .rounded_full()
                        .border_2()
                        .border_color(rgb(t.bg))
                        .bg(rgb(t.accent))
                        .pointer_events(PointerEvents::None),
                )
            })
    };
    let rail_w = if cfg!(target_os = "macos") {
        desk::title_bar().left.0.ceil().max(78.)
    } else if en {
        66.
    } else {
        60.
    };
    view()
        .role(AccessibilityRole::Navigation)
        .label(crate::i18n::t("主导航").into_owned())
        .flex_col()
        .flex_none()
        .w(px(rail_w))
        .border_r_1()
        .border_color(rgb(t.line))
        .pb(px(10.))
        .when(cfg!(target_os = "macos"), |v| {
            v.child(view().h(px(41.)).flex_none().self_stretch().window_drag(true))
        })
        .when(!cfg!(target_os = "macos"), |v| v.pt(px(10.)))
        .child(
            scroll().flex_1().child(
                view()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .children(
                        [
                            (Dictation, "输入"),
                            (Assistant, "助手"),
                            (Captions, "字幕"),
                            (Transcript, "转写"),
                        ]
                        .map(item),
                    )
                    .child(view().w(px(24.)).h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                    .children([(Models, "模型"), (Lexicon, "词库")].map(item))
                    .child(when(
                        move || s.developer.get(),
                        move || {
                            view()
                                .items_center()
                                .child(view().w(px(24.)).h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                                .child(item((Developer, "开发者")))
                        },
                    )),
            ),
        )
        .child(
            view()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .children([(History, "历史"), (Settings, "设置")].map(item)),
        )
}

fn node_button(label: &str, active: bool, go: impl Fn() + 'static) -> View {
    let t = theme();
    action(label, go)
        .justify_start()
        .gap(px(10.))
        .h(px(34.))
        .mb(px(2.))
        .border_1()
        .border_color(if active { rgb(t.soft_border) } else { rgba(0) })
        .bg(if active { rgb(t.soft) } else { t.canvas_bg() })
        .hover(move |v| v.bg(if active { rgb(t.soft) } else { t.hover_bg() }))
}

pub(super) fn node(label: &str, active: bool, graphic: impl IntoElement, go: impl Fn() + 'static) -> View {
    let t = theme();
    node_button(label, active, go)
        .child(graphic)
        .child(
            line(label, 13., if active { t.fg } else { t.muted })
                .when(active, |v| v.font_weight(FontWeight::MEDIUM))
                .min_w(px(0.))
                .truncate(),
        )
}
fn catalog(title: &str, pro: bool) -> View {
    let t = theme();
    let en = crate::i18n::current() == crate::i18n::Locale::En;
    view()
        .w(px(if en { 232. } else { 216. }))
        .flex_none()
        .flex_col()
        .border_r_1()
        .border_color(rgb(t.line))
        .px(px(12.))
        .when(cfg!(target_os = "macos") && pro, |v| {
            v.child(view().h(px(41.)).flex_none().self_stretch().window_drag(true))
        })
        .child(
            view()
                .h(px(60.))
                .pt(px(8.))
                .px(px(8.))
                .justify_center()
                .child(line(title, 14.5, t.fg).font_weight(FontWeight::SEMIBOLD)),
        )
}
fn nodes(
    s: Studio,
    page: Page,
    target: search::Target,
    pro: bool,
    open: Signal<bool>,
) -> View {
    let t = theme();
    let select = move |id| {
        open.set(false);
        select_tab(s, id);
    };
    catalog(
        match page {
            Captions => "字幕",
            Transcript => "转写",
            Lexicon => "词库",
            Assistant => "助手",
            _ => page.name(),
        },
        pro,
    )
    .when(page == Settings, |v| v.child(search::field(s, target)))
    .child(
        scroll()
            .flex_1()
            .child(
                view().children(
                    panels::sections(page)
                        .into_iter()
                        .filter(move |(id, _, _)| {
                            page != Models || (crate::provider::provider(*id).is_none() && (pro || *id != 3))
                        })
                        .map(move |(id, name, art)| {
                            dynamic(move || {
                                if page == Models && id == 1 {
                                    return crate::model_sources::list(s, open);
                                }
                                let active = s.tab.get() == id;
                                if page == Models
                                    && id == 2
                                    && !active
                                    && s.prefs.with(|p| {
                                        !p.services.iter().any(|svc| svc.provider_id.is_none())
                                    })
                                {
                                    return view();
                                }
                                let color = if active { t.accent } else { t.subtle };
                                view()
                                    .when(
                                        page == Dictation
                                            && (id == 1 || id == 5 || (cfg!(windows) && id == 7))
                                            || page == Assistant && id == 3
                                            || page == Developer && id == 3,
                                        |v| v.child(view().h(px(1.)).my(px(8.)).bg(rgb(t.line))),
                                    )
                                    .when(page == Models && id == crate::plugins::TAB, |v| {
                                        v.child(view().h(px(1.)).my(px(8.)).bg(rgb(t.line)))
                                    })
                                    .when(page == Captions && matches!(id, 0 | 1), |v| {
                                        v.child(if id == 1 {
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .pt(px(14.))
                                                .mb(px(6.))
                                                .child(line("实时字幕", 12., t.faint))
                                                .child(dynamic(move || {
                                                    let running = s.busy.get()
                                                        == Some((Captions, Activity::Mic));
                                                    line(
                                                        if running {
                                                            "运行中"
                                                        } else {
                                                            "未运行"
                                                        },
                                                        12.,
                                                        if running { t.accent } else { t.faint },
                                                    )
                                                }))
                                        } else {
                                            view()
                                                .pt(px(14.))
                                                .mb(px(6.))
                                                .child(line("生成字幕", 12., t.faint))
                                        })
                                    })
                                    .child(
                                        node(
                                            name,
                                            active,
                                            glyph(art, color, 15.),
                                            move || {
                                                if page == Models && id == crate::plugins::TAB {
                                                    s.active_custom_provider.set(None);
                                                }
                                                select(id)
                                            },
                                        )
                                        .when(cfg!(windows) && page == Dictation && id == 7, |v| {
                                            #[cfg(windows)]
                                            {
                                                v.gap(px(6.)).px(px(8.)).child(crate::ime_panel::beta_pill())
                                            }
                                            #[cfg(not(windows))]
                                            {
                                                v
                                            }
                                        })
                                        .when_some(
                                            s.prefs.with(|p| {
                                                #[cfg(windows)]
                                                if (page, id) == (Dictation, 7)
                                                    && crate::ime_panel::ime_isolation_block_reason()
                                                        .is_some()
                                                {
                                                    return Some("已隔离".to_owned());
                                                }
                                                let off = match (page, id) {
                                                    (Dictation, 1) => !p.polish,
                                                    (Dictation, 3) => !p.rules,
                                                    (Dictation, 4) => !p.snippets_enabled,
                                                    (Dictation, 7) if cfg!(windows) => !p.ime.enabled,
                                                    (Captions, 3) => !p.style.translate,
                                                    (Captions, 4) => !p.subtitle_filter.enabled,
                                                    _ => false,
                                                };
                                                if off {
                                                    Some("已关闭".to_owned())
                                                } else if (page, id) == (Dictation, 4) {
                                                    let n = p.snippets.iter().filter(|v| v.enabled).count();
                                                    (n > 0).then(|| n.to_string())
                                                } else if (page, id) == (Dictation, 5) {
                                                    let n = p
                                                        .profiles
                                                        .iter()
                                                        .filter(|v| {
                                                            v.enabled
                                                                && (v.has_shortcut()
                                                                    || v.has_matchers())
                                                        })
                                                        .count();
                                                    (n > 0).then(|| n.to_string())
                                                } else {
                                                    None
                                                }
                                            }),
                                            |v, badge| {
                                                v.child(view().flex_1()).child(
                                                    line(badge, 11., t.faint).flex_none(),
                                                )
                                            },
                                        ),
                                    )
                            })
                        }),
                ),
            ),
    )
    .when(page == Settings, |v| {
        v.child(
            action("关于", move || s.modal.set(Some((Settings, 0))))
                .justify_start()
                .h(px(34.))
                .mb(px(12.))
                .gap(px(10.))
                .child(glyph(INFO, t.subtle, 16.))
                .child(line("关于", 13., t.subtle)),
        )
    })
}

fn settings_nav(s: Studio, pane: Memo<SettingsPane>) -> View {
    let t = theme();
    // 三栏并排时给右侧表单留出可用宽度，保留完整的模型来源列表。
    let icons = computed(move || {
        pane.get() == SettingsPane::Category(panels::SimpleSettingsTab::Models)
            && s.width.get() < 900.
    });
    view()
        .w(move || Length::from(px(if icons.get() { 62. } else { 196. })))
        .flex_none()
        .border_r_1()
        .border_color(rgb(t.line))
        .px(px(12.))
        .py(px(16.))
        .child(
            scroll().flex_1().child(
                view().flex_col().children(
                    panels::SIMPLE_SETTINGS.iter().map(|item| {
                        let target_pane = SettingsPane::Category(item.tab);
                        let cat = item.tab;
                        let name = item.label;
                        let art = item.icon;
                        dynamic(move || {
                            let active = pane.get() == target_pane;
                            let go = move || select_simple_settings(s, cat);
                            let icon = glyph(art, if active { t.accent } else { t.muted }, 16.);
                            if icons.get() {
                                node_button(name, active, go)
                                    .justify_center()
                                    .child(icon)
                                    .tooltip(tip(name))
                            } else {
                                node_button(name, active, go)
                                    .child(icon)
                                    .child(
                                        line(name, 13., if active { t.accent } else { t.muted })
                                            .when(active, |v| v.font_weight(FontWeight::MEDIUM))
                                            .min_w(px(0.))
                                            .truncate(),
                                    )
                            }
                        })
                    }),
                ),
            ),
        )
}

pub fn caption(s: Studio) -> View {
    let display = computed(move || desk::window_state().and_then(|w| w.display));
    let style = computed(move || demo::caption_style(s));
    effect(move || {
        let Some(area) = display.get().and_then(desk::display).map(|d| d.bounds) else {
            return;
        };
        let frame = demo::CaptionFrame::new(&style.get(), area.size.width.0, area.size.height.0);
        desk::current_window().set_bounds(nsh_core::desktop::WindowFrame {
            x: Some(px(area.origin.x.0 + (area.size.width.0 - frame.width) / 2.)),
            y: Some(px(area.origin.y.0 + frame.top)),
            width: Some(px(frame.width)),
            height: Some(px(frame.height)),
            animated: Some(false),
        });
    });
    view().flex_1().window_drag(true).child(dynamic(move || {
        let monitor = display
            .get()
            .and_then(desk::display)
            .map(|d| d.bounds.size)
            .unwrap_or_else(|| nsh_core::geometry::size(px(1920.), px(1080.)));
        let frame = demo::CaptionFrame::new(&style.get(), monitor.width.0, monitor.height.0);
        let phrase = if s.busy.get() == Some((Captions, Activity::Mic)) || s.interpreting.sync.get()
        {
            [s.live_caption, s.translated]
        } else {
            demo::subtitle_sample(s)
        };
        frame.surface(s, phrase)
    }))
}

pub fn recorder(s: Studio) -> View {
    const WARN: u32 = 0xd9a441;
    const ERROR: u32 = 0xe5726c;
    const FG: u32 = 0xf1f5f9;
    let meter = move |track: usize, icon: &'static str| {
        let lost = computed(move || s.meters.with(|m| m[track].is_none()));
        view()
            .flex_row()
            .items_center()
            .gap(px(3.))
            .child(dynamic(move || {
                glyph(icon, if lost.get() { WARN } else { FG }, 14.)
            }))
            .child(
                view()
                    .w(px(16.))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .children((0..4).map(move |i| {
                        view()
                            .w(px(2.))
                            .rounded_full()
                            .bg(move || -> AdaptiveColor {
                                rgb(if lost.get() { WARN } else { FG }).into()
                            })
                            .h(move || {
                                Length::from(px(16.
                                    * s.meters.with(|m| m[track].unwrap_or_default()[i].max(0.12))))
                            })
                    })),
            )
    };
    let face = view()
        .w(px(208.))
        .h(px(36.))
        .flex_row()
        .items_center()
        .window_drag(true)
        .px(px(10.))
        .gap(px(8.))
        .rounded_full()
        .bg(rgb(0x181b22))
        .child(
            view()
                .w(px(8.))
                .h(px(8.))
                .rounded_full()
                .bg(move || -> AdaptiveColor {
                    rgb(
                        if s.meters.with(|m| m[0].is_none() || m[1].is_none()) {
                            WARN
                        } else {
                            ERROR
                        },
                    )
                    .into()
                }),
        )
        .child(
            text(move || application::short_clock(s.meeting_elapsed.get()))
                .font_family(FONT)
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(FG))
                .flex_1(),
        )
        .child(meter(0, icon_path(Dictation)))
        .child(meter(
            1,
            "M11 5L6 9H2v6h4l5 4V5M15.54 8.46a5 5 0 0 1 0 7.07",
        ))
        .child(
            action("停止录制", move || {
                if s.meeting_state.get_untracked() == Some(Activity::Mic) {
                    s.stop_meeting()
                }
            })
            .px(px(0.))
            .w(px(24.))
            .h(px(24.))
            .hover(|v| v.bg(rgba(0xffffff20)))
            .child(view().w(px(10.)).h(px(10.)).rounded(px(2.5)).bg(rgb(ERROR))),
        );
    slide(face, 0., false, 180.)
}

fn meeting_bar(s: Studio) -> View {
    let t = theme();
    let pulse = demo::timeline(s, 2000., 0.)
        .interpolate(&[0., 25., 50., 75., 100.], &[1., 0.75, 0.5, 0.75, 1.]);
    view()
        .flex_none()
        .flex_row()
        .items_center()
        .h(px(64.))
        .gap(px(10.))
        .px(px(20.))
        .border_t_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.stage))
        .child(
            view()
                .flex_none()
                .w(px(10.))
                .h(px(10.))
                .rounded_full()
                .bg(rgb(REC))
                .bind_opacity(&pulse),
        )
        .child(
            text(move || application::short_clock(s.meeting_elapsed.get()))
                .font_family(MONO_FONT)
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.fg)),
        )
        .child(
            line(
                format!("正在录制（{}）", panels::MEETING_AUDIO),
                12.,
                t.subtle,
            )
            .flex_1()
            .min_w(px(0.))
            .truncate(),
        )
        .child(stop_button("停止并转写", 28., move || s.stop_meeting()))
}

fn empty_media(s: Studio, page: Page, tab: usize) -> View {
    let t = theme();
    let edit = page == Captions && tab == 2;
    let recording = page == Transcript && s.meeting_state.get() == Some(Activity::Mic);
    let hint = match (page, tab) {
        (Captions, 2) => "导入已有 SRT / VTT 字幕直接精修",
        (Captions, _) => "选择音视频后即可生成带时间轴的 SRT / VTT 字幕",
        _ if recording => {
            "正在录制会议音频（麦克风 + 系统音频），停止后将自动转写并呈现对话稿"
        }
        _ => "上传会议/电话录音或开始实时录制，转写完成后可声文同步回听并生成 AI 纪要",
    };
    view()
        .flex_1()
        .min_h(px(160.))
        .when(page == Transcript, |v| v.px(px(32.)))
        .items_center()
        .justify_center()
        .gap(px(if edit { 12. } else { 10. }))
        .child(if edit {
            glyph("M14 2H5v20h14V7l-5-5v5h5M8 12h8M8 16h8", t.faint, 24.).into_element()
        } else {
            icon(page, t.faint, 24.).into_element()
        })
        .child(line(hint, 13., if edit { t.muted } else { t.subtle }).text_center())
        .when(edit, |v| {
            v.child(
                line(
                    "支持改字、微调时间轴、拆分合并、整体偏移，可选挂载音视频边听边校",
                    12.,
                    t.subtle,
                )
                .text_center(),
            )
            .child(
                primary_face(action("导入字幕文件", move || s.import_captions()))
                    .gap(px(6.))
                    .h(px(28.))
                    .child(glyph(crate::script::IMPORT, on_accent(), 14.))
                    .child(line("导入字幕文件", 12.5, on_accent())),
            )
        })
}

fn stage(s: Studio, page: Page, inline: bool, tab: usize) -> View {
    if page == Assistant {
        let has = computed(move || {
            !s.document(page).text.with(String::is_empty)
                || s.busy.get().is_some_and(|(p, _)| p == Assistant)
        });
        return view().flex_1().justify_center().child(dynamic(move || {
            let id = tab;
            if id == 3 {
                return crate::interpret::stage(s, inline);
            }
            if !has.get() && id < 3 {
                return if inline && s.layout.get() == Layout::Pro {
                    view()
                } else {
                    demo::assistant(s, id)
                };
            }
            document_editor(s, page, inline)
        }));
    }
    if !matches!(page, Transcript | Captions) {
        return document_editor(s, page, inline);
    }
    let doc = if page == Captions {
        s.caption_document(tab)
    } else {
        s.document(page)
    };
    let empty = computed(move || {
        doc.text.with(String::is_empty)
            && doc.original.with(String::is_empty)
            && !doc.has_previous()
            && !doc.can_revert(false) && !doc.can_revert(true)
            && !s.busy.get().is_some_and(|v| v.0 == page)
            && !(page == Transcript && s.meeting_state.get().is_some())
    });
    view().flex_1().child(dynamic(move || {
        let live = page == Captions && tab == 1 && !inline;
        if page == Transcript
            && matches!(
                s.meeting_state.get(),
                Some(Activity::Preparing | Activity::Saving)
            )
        {
            return view().flex_1().items_center().justify_center().child(line(
                s.meeting_status.get(),
                13.,
                theme().subtle,
            ));
        }
        if page == Transcript && s.meeting_state.get() == Some(Activity::Mic) {
            return view()
                .flex_1()
                .flex_col()
                .child(empty_media(s, page, tab))
                .child(meeting_bar(s));
        }
        if (s.busy.get() == Some((page, Activity::File)) || s.file_busy.get() == Some(page))
            && (matches!(tab, 0 | 7) || page == Transcript)
        {
            return demo::weave(
                s,
                if page == Captions {
                    "正在生成字幕…"
                } else {
                    "正在转写录音…"
                },
            );
        }
        if page == Transcript
            && !empty.get()
            && !s
                .busy
                .get()
                .is_some_and(|(p, a)| p == page && a != Activity::Processing)
            && s.file_busy.get() != Some(Transcript)
        {
            return transcript::dialogue(s, inline);
        }
        if page == Captions
            && !empty.get()
            && matches!(tab, 0 | 2 | 7)
            && !s
                .busy
                .get()
                .is_some_and(|(p, a)| p == Captions && a != Activity::Processing)
            && s.file_busy.get() != Some(Captions)
        {
            let editor = crate::timeline::workbench(s, doc, tab, inline);
            return if s.layout.get() == Layout::Pro {
                view()
                    .gap(px(8.))
                    .child(line("字幕", 12., theme().muted).font_weight(FontWeight::MEDIUM))
                    .child(editor)
            } else {
                editor
            };
        }
        if empty.get() && s.layout.get() == Layout::Pro && tab != 2 {
            return view();
        }
        if empty.get() && !live {
            return empty_media(s, page, tab);
        }
        view()
            .flex_col()
            .flex_1()
            .when(live, |v| {
                v.child(
                    view()
                        .flex_1()
                        .min_h(px(145.))
                        .justify_center()
                        .child(dynamic(move || demo::subtitles(s))),
                )
            })
            .when(!empty.get() && (!live || inline), |v| {
                v.child(document_editor(s, page, inline))
            })
    }))
}

fn document_editor(s: Studio, page: Page, inline: bool) -> View {
    let t = theme();
    let document = s.document(page);
    let doc = document.text;
    let busy = move || {
        s.busy.get().is_some_and(|v| v.0 == page)
            && !(page == Dictation && s.output.get().is_some())
    };
    let label = match page {
        Assistant => "处理结果",
        Transcript => "转写结果",
        Captions => "字幕记录",
        _ => "试说区",
    };
    let header = view()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_wrap()
        .min_h(px(32.))
        .child(line(label, 13.5, t.fg).font_weight(FontWeight::SEMIBOLD))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(2.))
                .child(when(
                    move || busy() && s.layout.get() != Layout::Single,
                    move || {
                        view()
                            .flex_row()
                            .gap(px(6.))
                            .items_center()
                            .mr(px(6.))
                            .child(view().rounded_full().w(px(6.)).h(px(6.)).bg(rgb(
                                if matches!(s.busy.get(), Some((_, Activity::Mic))) {
                                    REC
                                } else {
                                    t.accent
                                },
                            )))
                            .child(if matches!(s.busy.get(), Some((_, Activity::Processing))) {
                                text(move || crate::i18n::t(&s.status.get()).into_owned())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(rgb(t.muted))
                            } else {
                                elapsed(s)
                            })
                    },
                ))
                .child(when(
                    move || {
                        document
                            .original
                            .with(|raw| !raw.is_empty() && doc.with(|v| raw != v))
                            && !busy()
                    },
                    move || {
                        tool("还原原文", UNDO, move || {
                            doc.set(document.original.get_untracked())
                        })
                    },
                ))
                .child(when(
                    move || document.has_previous() && !busy(),
                    move || tool("切换至上一份草稿", SWAP, move || document.swap()),
                ))
                .child(when(
                    move || page == Dictation && !busy(),
                    move || {
                        tool("润色", icon_path(Assistant), move || {
                            s.transform(engine::Task::Polish, doc)
                        })
                        .disabled(move || doc.with(|v| v.trim().is_empty()))
                    },
                ))
                .when(matches!(page, Transcript | Captions), |v| {
                    v.when(page == Transcript, |v| {
                        v.child(
                            tool("生成 AI 纪要", icon_path(Assistant), move || {
                                crate::transcript::trigger_summary(s);
                            })
                            .disabled(move || busy() || doc.with(|t| t.trim().is_empty())),
                        )
                    })
                    .child(
                        tool(
                            "导出纯文本",
                            "M12 15V3m-5 5 5-5 5 5M4 15v5h16v-5",
                            move || s.export(page, Export::Text),
                        )
                        .disabled(move || busy() || doc.with(String::is_empty)),
                    )
                    .child(when(
                        move || !document.track.with(Vec::is_empty),
                        move || {
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    button("SRT", false, move || s.export(page, Export::Srt))
                                        .disabled(move || busy() || doc.with(String::is_empty))
                                        .tooltip(tip("导出字幕，识别时间按分段估算")),
                                )
                                .child(
                                    button("VTT", false, move || s.export(page, Export::Vtt))
                                        .disabled(move || busy() || doc.with(String::is_empty)),
                                )
                        },
                    ))
                })
                .child(
                    copy_button(move || doc.get_untracked(), s.message)
                        .disabled(move || doc.with(String::is_empty)),
                ),
        );
    let hint = match page {
        Dictation => "试着说一句话…",
        Captions => "开始字幕后，识别到的文字会逐行显示",
        Transcript => "转写完成后，可以在这里校对和编辑",
        _ => "处理后的文本会显示在这里",
    };
    let box_height = if inline {
        148.
    } else if page == Captions {
        258.
    } else {
        316.
    };
    view()
        .flex_col()
        .when(!inline, |v| v.flex_1())
        .when(!inline && page == Assistant, |v| {
            v.child(
                view()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .min_h(px(100.))
                    .child(demo::overview(s, page)),
            )
        })
        .child(
            view()
                .flex_col()
                .gap(px(8.))
                .mt(px(if inline { 0. } else { 20. }))
                .child(header)
                .child(when(
                    move || {
                        (inline || page == Transcript)
                            && page != Captions
                            && busy()
                            && s.partial.with(|v| !v.is_empty())
                    },
                    move || {
                        text(move || s.partial.get())
                            .font_family(FONT)
                            .text_size(px(14.))
                            .text_color(rgb(t.accent))
                    },
                ))
                .child(
                    editor(
                        label,
                        move || {
                            if busy() {
                                String::new()
                            } else {
                                if page == Dictation {
                                    format!("{}，{hint}", shortcuts::prompt(s))
                                } else {
                                    hint.to_owned()
                                }
                            }
                        },
                        box_height,
                        move || doc.get(),
                        move |v| doc.set(v.into()),
                    )
                    .readonly(busy),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        CornerStaticVisibility, Layout, Page, SettingsPane, SlideMotion, SystemAlertKind,
        WindowDrop, active_system_alert, clamp_width, classify_window_drop,
        divider_accessibility_value, navigation_motion, select_corner_static_cards,
        workspace_nav_page,
    };
    use std::path::PathBuf;

    #[test]
    fn split_reserves_both_panes_at_the_desktop_breakpoint() {
        assert_eq!(clamp_width(420., 720.), 340.);
        assert_eq!(clamp_width(780., 1060.), 679.);
        assert_eq!(clamp_width(215., 1060.), 340.);
    }

    #[test]
    fn divider_accessibility_value_reports_clamped_split_range() {
        let v = divider_accessibility_value(420., 1060.);
        assert_eq!(v.min, Some(340.));
        assert_eq!(v.max, Some(679.));
        assert_eq!(v.now, Some(420.));
        assert_eq!(v.text.as_deref(), Some("420px"));

        let narrow = divider_accessibility_value(500., 700.);
        assert_eq!(narrow.min, Some(340.));
        assert_eq!(narrow.max, Some(340.));
        assert_eq!(narrow.now, Some(340.));
    }

    #[test]
    fn window_drop_routes_sayit_media_subtitles_and_compare_tab() {
        let sayit = PathBuf::from("plugin.sayit");
        let audio = PathBuf::from("sample.mp3");
        let srt = PathBuf::from("clip.srt");
        let txt = PathBuf::from("notes.txt");

        assert_eq!(
            classify_window_drop(Page::Settings, 0, vec![audio.clone(), sayit.clone()]),
            Some(WindowDrop::Sayit(vec![sayit]))
        );
        assert_eq!(
            classify_window_drop(Page::Transcript, 0, vec![audio.clone()]),
            Some(WindowDrop::Media(Page::Transcript, audio.clone()))
        );
        assert_eq!(
            classify_window_drop(Page::Captions, 0, vec![audio.clone()]),
            Some(WindowDrop::Media(Page::Captions, audio.clone()))
        );
        assert_eq!(
            classify_window_drop(Page::Captions, 0, vec![srt.clone()]),
            Some(WindowDrop::Captions(srt))
        );
        assert_eq!(
            classify_window_drop(Page::Models, 3, vec![audio.clone()]),
            Some(WindowDrop::Media(Page::Models, audio.clone()))
        );
        assert_eq!(classify_window_drop(Page::Models, 0, vec![audio.clone()]), None);
        assert_eq!(classify_window_drop(Page::Transcript, 0, vec![txt]), None);
    }

    #[test]
    fn layout_changes_do_not_trigger_full_window_slide_motion() {
        assert_eq!(
            navigation_motion(
                (Layout::Single, Page::Dictation, false),
                (Layout::Split, Page::Dictation, false),
            ),
            SlideMotion::None
        );
        assert_eq!(
            navigation_motion(
                (Layout::Split, Page::Dictation, false),
                (Layout::Pro, Page::Dictation, false),
            ),
            SlideMotion::None
        );
        assert_eq!(
            navigation_motion(
                (Layout::Split, Page::Dictation, false),
                (Layout::Split, Page::Captions, false),
            ),
            SlideMotion::Main(true)
        );
        assert_eq!(
            navigation_motion(
                (Layout::Pro, Page::Dictation, false),
                (Layout::Pro, Page::Settings, false),
            ),
            SlideMotion::Vertical(true)
        );
        assert_eq!(
            navigation_motion(
                (Layout::Split, Page::Assistant, false),
                (Layout::Split, Page::Assistant, true),
            ),
            SlideMotion::Horizontal(true)
        );
    }

    #[test]
    fn settings_directory_keeps_sidebar_anchored_and_slides_vertically() {
        use crate::panels::{
            SIMPLE_SETTINGS_ABOUT, SIMPLE_SETTINGS_APPEARANCE, SIMPLE_SETTINGS_GENERAL,
            SIMPLE_SETTINGS_SOUND, SIMPLE_SETTINGS_UPDATE, SimpleSettingsTab,
        };
        // 简易模式窄宽窗口下，设置与模型服务都归属同一个设置壳
        assert_eq!(
            workspace_nav_page(Layout::Split, Page::Settings),
            Page::Settings
        );
        assert_eq!(
            workspace_nav_page(Layout::Split, Page::Models),
            Page::Settings
        );
        assert_eq!(
            workspace_nav_page(Layout::Single, Page::Models),
            Page::Settings
        );
        assert_eq!(
            workspace_nav_page(Layout::Pro, Page::Models),
            Page::Models
        );

        // 六类映射与顺序：通用(0) -> 外观(1) -> 模型(2) -> 声音(3) -> 更新(4) -> 关于(5)
        let general = SettingsPane::from_state(Page::Settings, SIMPLE_SETTINGS_GENERAL);
        let appearance = SettingsPane::from_state(Page::Settings, SIMPLE_SETTINGS_APPEARANCE);
        let models = SettingsPane::from_state(Page::Models, 1);
        let sound = SettingsPane::from_state(Page::Settings, SIMPLE_SETTINGS_SOUND);
        let update = SettingsPane::from_state(Page::Settings, SIMPLE_SETTINGS_UPDATE);
        let about = SettingsPane::from_state(Page::Settings, SIMPLE_SETTINGS_ABOUT);
        assert_eq!(general, SettingsPane::Category(SimpleSettingsTab::General));
        assert_eq!(appearance, SettingsPane::Category(SimpleSettingsTab::Appearance));
        assert_eq!(models, SettingsPane::Category(SimpleSettingsTab::Models));
        assert_eq!(sound, SettingsPane::Category(SimpleSettingsTab::Sound));
        assert_eq!(update, SettingsPane::Category(SimpleSettingsTab::Update));
        assert_eq!(about, SettingsPane::Category(SimpleSettingsTab::About));

        assert_eq!(
            SettingsPane::motion(general, appearance, false),
            SlideMotion::Vertical(true)
        );
        assert_eq!(
            SettingsPane::motion(appearance, models, false),
            SlideMotion::Vertical(true)
        );
        assert_eq!(
            SettingsPane::motion(models, sound, false),
            SlideMotion::Vertical(true)
        );
        assert_eq!(
            SettingsPane::motion(sound, update, true),
            SlideMotion::Horizontal(true)
        );
        assert_eq!(
            SettingsPane::motion(about, general, true),
            SlideMotion::Horizontal(false)
        );
    }

    #[test]
    fn system_alert_modal_enforces_priority_and_defer_transitions() {
        // 优先级 1：只读保护压过升级与权限弹窗
        assert_eq!(
            active_system_alert(false, false, false, false, true, true, false),
            Some(SystemAlertKind::ReadonlyProtection)
        );
        // 只读保护延后后不弹出依赖写入的升级或权限弹窗
        assert_eq!(
            active_system_alert(false, false, false, true, true, true, false),
            None
        );
        // 优先级 2：升级通知压过核心权限弹窗
        assert_eq!(
            active_system_alert(false, false, true, false, true, true, false),
            Some(SystemAlertKind::UpgradeNotice)
        );
        // 升级通知关闭且同步置位 blocking_perm_deferred 时不连环弹第二个弹窗
        assert_eq!(
            active_system_alert(false, false, true, false, false, true, true),
            None
        );
        // 优先级 3：常规会话缺失核心权限时弹阻塞弹窗，点「稍后处理」后消失
        assert_eq!(
            active_system_alert(false, false, true, false, false, true, false),
            Some(SystemAlertKind::MacBlockingPermissions)
        );
        assert_eq!(
            active_system_alert(false, false, true, false, false, false, false),
            None
        );
        // 业务弹窗或预览模式下静音
        assert_eq!(
            active_system_alert(false, true, false, false, true, true, false),
            None
        );
        assert_eq!(
            active_system_alert(false, true, true, false, true, false, false),
            None
        );
        assert_eq!(
            active_system_alert(true, false, true, false, true, true, false),
            None
        );
    }

    #[test]
    fn corner_static_cards_downgrade_urgent_alerts_and_cap_density() {
        // 只读保护降级收口为红卡，并压制次要环境提醒，允许同屏最多再展示 1 张更新卡
        assert_eq!(
            select_corner_static_cards(false, false, false, false, true, false, false, true, true, false),
            CornerStaticVisibility {
                readonly_card: true,
                mac_perm_card: false,
                update_card: true,
                env_hint_card: false,
            }
        );
        // 核心权限降级收口为红卡，压制次要环境提醒
        assert_eq!(
            select_corner_static_cards(false, false, false, true, false, true, true, false, true, false),
            CornerStaticVisibility {
                readonly_card: false,
                mac_perm_card: true,
                update_card: false,
                env_hint_card: false,
            }
        );
        // 有更新卡时不再叠加次要环境建议卡
        assert_eq!(
            select_corner_static_cards(false, false, false, true, false, false, false, true, true, false),
            CornerStaticVisibility {
                readonly_card: false,
                mac_perm_card: false,
                update_card: true,
                env_hint_card: false,
            }
        );
        // 无紧急卡与更新卡时才展示次要环境提醒；用户关闭后静默
        assert_eq!(
            select_corner_static_cards(false, false, false, true, false, false, false, false, true, false),
            CornerStaticVisibility {
                readonly_card: false,
                mac_perm_card: false,
                update_card: false,
                env_hint_card: true,
            }
        );
        assert_eq!(
            select_corner_static_cards(false, false, false, true, false, false, false, false, true, true),
            CornerStaticVisibility {
                readonly_card: false,
                mac_perm_card: false,
                update_card: false,
                env_hint_card: false,
            }
        );
        // 任意业务弹窗或居中系统弹窗打开时收起全部静态角卡避免遮挡与竞态
        assert!(!select_corner_static_cards(
            false, true, false, false, true, true, true, true, true, false
        )
        .any());
        assert!(!select_corner_static_cards(
            false, false, true, true, false, true, true, true, true, false
        )
        .any());
    }

    #[test]
    fn is_error_toast_covers_live_translation_and_local_model_errors() {
        use super::is_error_toast;

        assert!(is_error_toast(
            "实时翻译需要 SayIt Polish v2.2 模型，请在模型页选择或关闭实时翻译"
        ));
        assert!(is_error_toast("未找到 SayIt Polish 4B，请在本地模型页下载"));
        assert!(is_error_toast("本地整理模型已停用，请在模型页开启"));
        assert!(is_error_toast("当前翻译模型不支持所选目标语言"));
        assert!(!is_error_toast("已导出"));
    }

    #[test]
    fn macos_permission_polling_covers_undetermined_mic_and_non_blocking_perms_until_ready() {
        use super::should_poll_macos_permissions;
        use crate::onboarding::MicPermission;

        // 麦克风尚未决定时必须纳入轮询，避免系统弹窗点击「允许」后右下角提醒卡死。
        assert!(should_poll_macos_permissions(
            false,
            true,
            MicPermission::NotDetermined,
            false,
            true,
            false,
            true,
        ));
        // 屏幕录制未授权且功能需要看屏时也必须纳入轮询。
        assert!(should_poll_macos_permissions(
            false,
            true,
            MicPermission::Allowed,
            false,
            true,
            true,
            false,
        ));
        // 全部所需权限就绪后立刻停表（零后台轮询）。
        assert!(!should_poll_macos_permissions(
            false,
            true,
            MicPermission::Allowed,
            true,
            true,
            true,
            true,
        ));
        // 引导窗口或应用退至后台时暂停轮询。
        assert!(!should_poll_macos_permissions(
            true,
            false,
            MicPermission::NotDetermined,
            true,
            false,
            true,
            false,
        ));
    }
}

pub fn dialog(s: Studio) -> AnyElement {
    let shown = signal(s.modal.get_untracked());
    let appearance = overlay_appearance(s);
    let plugin_modal_kind = computed(move || {
        (
            crate::plugins::removing(s),
            crate::plugins::importing_model(s),
            crate::plugins::confirming_action(s),
        )
    });
    let last_modal = stored(None::<(Page, usize)>);
    effect(move || {
        if let Some(target) = s.modal.get() {
            shown.set(Some(target))
        } else if shown.get_untracked().is_some() {
            let ms = duration(140.);
            spawn(async move {
                timer(std::time::Duration::from_millis(ms as u64)).await;
                if s.modal.try_get().flatten().is_none() {
                    shown.try_set(None);
                }
            });
        }
    });
    dynamic(move || {
        let Some((page, tab)) = shown.get() else {
            last_modal.replace(None);
            return view().h(px(0.)).into_element();
        };
        if (page, tab) == crate::onboarding::DIALOG {
            // onboarding::show 内部保留步骤与草稿状态，在内部订阅 ui_locale、colors 与暗色主题实时刷新。
            // 此处严禁调用响应式 dark()，避免切换系统/应用主题时重建向导并重置回第 1 步。
            last_modal.replace(Some((page, tab)));
            return crate::onboarding::show(s);
        }
        let (loc, colors, is_dark, glass_on) = appearance.get();
        crate::i18n::set_active(loc);
        nsh_core::element::provide_context(Theme::resolve_with_glass(colors, is_dark, glass_on));
        let t = theme();
        let newly_opened = last_modal.replace(Some((page, tab))) != Some((page, tab));
        let close = move || {
            if s.resetting.get_untracked()
                || ((page, tab) == (Models, 3) && crate::plugins::modal_installing(s))
                || ((page, tab) == crate::settings_ext::ROLLBACK_LEGACY_DIALOG
                    && s.update_check
                        .with_untracked(|u| u.rollback.downloading || u.rollback.launching))
            {
                return;
            }
            s.clear_modal_state();
            s.modal.set(match (page, tab) {
                crate::history::SETTINGS_DIALOG => Some((History, 0)),
                _ => None,
            });
        };
        let about = page == Settings && tab == 0;
        let guide = (page, tab) == (Assistant, 3);
        let lang = signal(usize::from(
            guide
                && (crate::i18n::current() == crate::i18n::Locale::En
                    || (s.preview && std::env::args().nth(11).as_deref() == Some("interpreten"))),
        ));
        let (remove_plugin, model_import, confirm_plugin_action) = if (page, tab) == (Models, 3) {
            plugin_modal_kind.get()
        } else {
            (false, false, false)
        };
        let adding_service = (page, tab) == (Models, 0);
        let service_height = signal(476_f32);
        let custom_provider_modal = (page, tab) == crate::provider::CUSTOM_DIALOG;
        let remove_provider_modal = (page, tab) == crate::provider::REMOVE_DIALOG;
        let llm_picker_modal = (page, tab) == crate::provider::LLM_PICKER_DIALOG;
        let position = (page, tab) == (Captions, 6);
        let script = (page, tab) == (Captions, 7);
        let persona = (page, tab) == (Lexicon, 0);
        let intent = (page, tab) == crate::intent_panel::DIALOG;
        let detailed = intent && s.layout.get_untracked() == Layout::Pro;
        let scenes = (page, tab) == crate::scenes::DIALOG;
        let templates = (page, tab) == crate::polish_panel::DIALOG;
        let notice = (page, tab) == crate::context_panel::NOTICE;
        let acp_bypass = (page, tab) == crate::template_panel::ACP_BYPASS;
        let rename_speaker = (page, tab) == crate::transcript::RENAME_SPEAKER;
        let update_modal = (page, tab) == crate::settings_ext::UPDATE_DIALOG;
        let content_diag_modal = (page, tab) == crate::settings_ext::CONTENT_DIAG_DIALOG;
        let clear_logs_modal = (page, tab) == crate::settings_ext::CLEAR_LOGS_DIALOG;
        let reset_data_modal = (page, tab) == crate::settings_ext::RESET_DATA_DIALOG;
        let rollback_legacy_modal = (page, tab) == crate::settings_ext::ROLLBACK_LEGACY_DIALOG;
        let delete_profile_modal = (page, tab) == crate::profile_panel::DELETE_DIALOG;
        let trial_perm_modal = (page, tab) == crate::demo::TRIAL_PERM_DIALOG;
        let ocr_confirm_modal = (page, tab) == crate::picker::OCR_CONFIRM_DIALOG;
        let asr_start = crate::provider::FIRST + engine::cloud::PROVIDERS.len();
        let asr_end = asr_start + engine::cloud::PROVIDERS.len();
        let adding_asr_modal = page == Models && (asr_start..asr_end).contains(&tab);
        let title = match (page, tab) {
            (Settings, 1) => "环境状态",
            (Settings, 2) => "选择提示音",
            crate::history::SETTINGS_DIALOG => "历史设置",
            crate::settings_ext::UPDATE_DIALOG => "检查更新",
            crate::settings_ext::CONTENT_DIAG_DIALOG => "开启临时正文日志",
            crate::settings_ext::CLEAR_LOGS_DIALOG => "确认清空诊断日志",
            crate::settings_ext::RESET_DATA_DIALOG => "确认重置全部数据",
            crate::settings_ext::ROLLBACK_LEGACY_DIALOG => "回退到旧版",
            crate::profile_panel::DELETE_DIALOG => "确认删除听写方案",
            crate::demo::TRIAL_PERM_DIALOG => "开启权限即可试说",
            crate::picker::OCR_CONFIRM_DIALOG => "确认使用第三方 OCR",
            (Captions, 6) => "请在 OBS 中调整字幕位置",
            (Captions, 4) => "实时字幕词语过滤",
            (Captions, _) => "文稿对齐",
            (Lexicon, 3) => "快捷短语",
            (Models, 1) => "模型目录",
            (Models, 2) => "添加大模型服务",
            (Models, 3) if model_import => "安装本地模型",
            (Models, 3) if remove_plugin => "确认卸载插件",
            (Models, 3) if confirm_plugin_action => "确认执行插件操作",
            (Models, 3) => "安装 .sayit 包",
            crate::provider::CUSTOM_DIALOG => "供应商配置",
            crate::provider::REMOVE_DIALOG => "确认删除供应商",
            crate::provider::LLM_PICKER_DIALOG => "添加大模型",
            (Models, i) if (asr_start..asr_end).contains(&i) => "添加识别模型",
            (Models, i) if crate::provider::provider(i).is_some() => {
                crate::provider::provider(i).unwrap().1
            }
            (Models, _) => "添加大模型服务",
            crate::intent_panel::DIALOG => {
                if detailed {
                    "自动识别意图配置"
                } else {
                    "自动识别触发范围"
                }
            }
            crate::scenes::DIALOG => "软件场景名单",
            crate::polish_panel::DIALOG => "管理模板",
            crate::context_panel::NOTICE => crate::context_panel::dialog_title(s),
            (History, _) => "听写历史",
            (Assistant, 6) => "确认开启完全放开（Bypass）？",
            (Assistant, 7) => "导出同声传译内容",
            (Assistant, 9) => "OBS 独立译音源",
            (Assistant, 3) => "同声传译使用指南",
            (Assistant, 0) => "翻译输入模板",
            (Assistant, 1) => "选区编辑模板",
            (Assistant, _) => "智能助手模板",
            (Transcript, 5) => "重命名说话人",
            (Lexicon, 0) => "个性设定",
            _ => "本地规则",
        };
        let still = s.preview;
        #[cfg(windows)]
        let still = still && crate::screenshot::frame().is_some();
        let start = if still || reduce_motion() || !newly_opened {
            1.
        } else {
            0.
        };
        let scrim = animated_value(start);
        let phase = animated_value(start);
        let scale = animated_value(0.975 + 0.025 * start);
        let offset = animated_value((1. - start) * 8.);
        effect(move || {
            let open = s.modal.get().is_some();
            let (opacity, zoom, dy, ms, easing) = if open {
                (1., 1., 0., 180., Easing::Bezier(0.22, 1., 0.36, 1.))
            } else {
                (0., 0.985, 5., 140., Easing::Bezier(0.42, 0., 1., 1.))
            };
            let _ = scrim.timing(opacity, duration(if open { 160. } else { ms }), easing);
            let _ = phase.timing(opacity, duration(ms), easing);
            let _ = scale.timing(zoom, duration(ms), easing);
            let _ = offset.timing(dy, duration(ms), easing);
        });
        let close_button = element_ref();
        let pending_focus = stored((intent || (page == Assistant && tab >= 7)) && !s.preview);
        let compact_fullbleed = notice
            || position
            || rename_speaker
            || trial_perm_modal
            || content_diag_modal
            || clear_logs_modal
            || reset_data_modal
            || rollback_legacy_modal
            || delete_profile_modal
            || remove_provider_modal
            || acp_bypass
            || ocr_confirm_modal
            || (page == Models && tab == 3);
        let is_alert_dialog = content_diag_modal
            || clear_logs_modal
            || reset_data_modal
            || rollback_legacy_modal
            || delete_profile_modal
            || remove_provider_modal
            || acp_bypass
            || ocr_confirm_modal
            || remove_plugin
            || confirm_plugin_action;
        let prev_focus = capture_focus_origin();
        let modal_overlay_ref = element_ref();
        restore_focus_on_unmount(modal_overlay_ref, prev_focus);
        let assistant_template_modal = page == Assistant && !guide && !acp_bypass && tab < 7;
        overlay()
            .element_ref(&modal_overlay_ref)
            .absolute()
            .inset(px(0.))
            .on_cancel(close)
            .closing(move || s.modal.get().is_none())
            .items_center()
            .justify_center()
            .p(px(if scenes || templates {0.}else{24.}))
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba(if is_dark { 0x000000ad } else { 0x0f172a4d }))
                    .bind_opacity(&scrim)
                    .on_press(close),
            )
            .child(
                view()
                    .w_full()
                    .when(scenes, |v|v.w(relative(0.8)))
                    .when(templates,|v|v.w(relative(0.86)))
                    .max_w(px(if matches!((page,tab),(Lexicon,1)|(Lexicon,3)|(Captions,4)){672.}else if persona{540.}else if page==Assistant && tab>=7{if tab==9{480.}else{460.}}else if intent{512.}else if notice{436.}else if trial_perm_modal{472.}else if ocr_confirm_modal{460.}else if acp_bypass{448.}else if rename_speaker{384.}else if templates{980.}else if scenes{820.}else if model_import || remove_plugin || confirm_plugin_action || remove_provider_modal || content_diag_modal || clear_logs_modal || reset_data_modal || delete_profile_modal{430.}else if rollback_legacy_modal{460.}else if update_modal{520.}else if guide{660.}else if position{448.}else if script {
                        600.
                    } else if about {
                        380.
                    } else if page == Settings || page == Models {
                        576.
                    } else if page == History {
                        920.
                    } else {
                        768.
                    }))
                    .when(!compact_fullbleed, |v| {
                        v.h(relative(if adding_service {0.85} else if matches!((page,tab),(Lexicon,1)|(Lexicon,3)|(Captions,4)){0.84}else if persona{0.66}else if intent{0.90}else if templates{0.82}else if guide { 0.92 } else if script {
                            0.68
                        } else if about || page == Settings && tab == 2 {
                            1.
                        } else {
                            0.8
                        }))
                    })
                    .max_h(move || {
                        Length::from(px(if compact_fullbleed {
                            if rename_speaker {
                                248.
                            } else if trial_perm_modal {
                                460.
                            } else {
                                640.
                            }
                        } else if matches!((page,tab),(Lexicon,1)|(Lexicon,3)|(Captions,4)){680.}else if persona{560.}else if page==Assistant && tab>=7{crate::interpret::dialog_height(s,tab)}else if intent {if detailed{542.+s.prefs.with(|p|p.intent_scope.ignored.len().min(6)) as f32*34.}else{352.}}else if script {
                            580.
                        } else if about {
                            if s.developer.get() { 550. } else { 508. }
                        } else if page == Settings {
                            match tab {
                                2 => 534.,
                                10 => 600.,
                                1 if !s.prefs.with(|p| p.polish) => 382.,
                                _ => 446.,
                            }
                        } else if page == Models {
                            if llm_picker_modal { 580. } else if custom_provider_modal { 600. } else if tab == 1 { 246. } else if tab>=crate::provider::FIRST {600.} else if adding_service { service_height.get() } else { 458. }
                        } else {
                            720.
                        }))
                    })
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(t.overlay_bg())
                    .when(t.glass, |v| v.backdrop_blur(px(12.)))
                    .shadow(menu_shadow())
                    .role(if is_alert_dialog {
                        AccessibilityRole::AlertDialog
                    } else {
                        AccessibilityRole::Dialog
                    })
                    .label(crate::i18n::t(title).into_owned())
                    .bind_opacity(&phase)
                    .bind_scale(&scale)
                    .bind_translate_y(&offset)
                    .when(about, |v| v.child(scroll_fade(s.preview, about::about(s))))
                    .when(!about, |v| {
                        v.child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(20.))
                                .py(px(14.))
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(dynamic(move || {
                                    let heading_text = if guide && lang.get() == 1 {
                                        "Live Interpretation Quick Guide".to_owned()
                                    } else if update_modal {
                                        crate::settings_ext::update_dialog_title(s)
                                    } else if llm_picker_modal {
                                        if let Some(pid) = s.llm_picker_provider.get() {
                                            let name = s.prefs.with(|p| {
                                                crate::provider::provider_display_name(p, &pid)
                                            });
                                            format!("{name} · 添加大模型")
                                        } else {
                                            title.to_owned()
                                        }
                                    } else if adding_asr_modal {
                                        let base = tab.saturating_sub(engine::cloud::PROVIDERS.len());
                                        if let Some((_, pname)) = crate::provider::provider(base) {
                                            format!("{pname} · 添加识别模型")
                                        } else {
                                            title.to_owned()
                                        }
                                    } else {
                                        title.to_owned()
                                    };
                                    let heading = if guide {
                                        raw_line(heading_text, 15., t.fg)
                                    } else {
                                        line(heading_text, 15., t.fg)
                                    };
                                    heading
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                }))
                                .when(
                                    !position
                                        && !(page == Models && tab == 3)
                                        && !remove_plugin
                                        && !reset_data_modal
                                        && !rollback_legacy_modal
                                        && !content_diag_modal
                                        && !clear_logs_modal
                                        && !remove_provider_modal
                                        && !delete_profile_modal
                                        && !confirm_plugin_action
                                        && !ocr_confirm_modal
                                        && !acp_bypass,
                                    |v| {
                                        v.child(
                                            tool("关闭", CLOSE, close)
                                                .w(px(26.))
                                                .h(px(26.))
                                                .element_ref(&close_button)
                                                .on_layout(move |_: &Bounds<Points>| {
                                                    if pending_focus.replace(false)
                                                        && s.modal.get_untracked()
                                                            == Some((page, tab))
                                                    {
                                                        close_button.focus()
                                                    }
                                                }),
                                        )
                                    },
                                ),
                        )
                        .when(script, |v| v.child(crate::script::form(s, true)))
                        .when(scenes, |v|v.child(crate::scenes::dialog(s)))
                        .when(templates,|v|v.child(crate::polish_panel::dialog(s)))
                        .when(intent,|v|v.child(crate::intent_panel::dialog(s)))
                        .when(persona, |v| v.child(crate::lexicon_panel::persona_modal(s)))
                        .when(llm_picker_modal, |v| v.child(crate::provider::llm_picker_dialog(s)))
                        .when(adding_service, |v| v.child(services::form(s, service_height)))
                        .when(notice, |v| v.child(crate::context_panel::dialog(s)))
                        .when(position, |v| {
                            v.child(
                                view().px(px(20.)).py(px(16.)).child(
                                    line("当前字幕输出目标为 OBS，因此“位置”和“位置偏移”由 OBS 画布控制。请在 OBS 中选中字幕源后，通过拖动、缩放或变换设置调整位置。", 13.5, t.subtle)
                                        .line_height(nsh_core::LineHeight::Multiple(1.6)),
                                ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .justify_end()
                                    .px(px(20.))
                                    .py(px(12.))
                                    .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(cancel_primary_button("关闭", !s.preview, close).h(px(26.))),
                            )
                        })
                        .when(content_diag_modal, |v| v.child(crate::settings_ext::content_diag_dialog(s)))
                        .when(clear_logs_modal, |v| v.child(crate::settings_ext::clear_logs_dialog(s)))
                        .when(reset_data_modal, |v| v.child(crate::settings_ext::reset_data_dialog(s)))
                        .when(rollback_legacy_modal, |v| v.child(crate::settings_ext::rollback_legacy_dialog(s)))
                        .when(delete_profile_modal, |v| v.child(crate::profile_panel::delete_dialog(s)))
                        .when(remove_provider_modal, |v| v.child(crate::provider::remove_provider_dialog(s)))
                        .when(acp_bypass, |v| v.child(crate::template_panel::acp_bypass_dialog(s)))
                        .when(ocr_confirm_modal, |v| v.child(crate::picker::ocr_confirm_dialog(s)))
                        .when(rename_speaker, |v| v.child(crate::transcript::rename_speaker_dialog(s)))
                        .when(trial_perm_modal, |v| v.child(crate::demo::trial_permission_dialog(s)))
                        .when(page == Models && tab == 3, |v| v.child(crate::plugins::dialog(s)))
                        .when(update_modal, |v| v.child(crate::settings_ext::update_dialog(s)))
                        .when(assistant_template_modal, |v| {
                            v.child(crate::template_panel::manage(s, tab, true))
                        })
                        .when(!script && !scenes && !templates && !intent && !persona && !llm_picker_modal && !adding_service && !update_modal && !assistant_template_modal && !compact_fullbleed, |v| {
                            v.child(scroll_fade(
                                s.preview,
                                view()
                                    .px(px(20.))
                                    .py(px(match (page, tab) {
                                        (Settings, 2) => 16.,
                                        (Settings, t) if t < 10 => 4.,
                                        _ => 20.,
                                    }))
                                    .child(if page == Settings && tab == 2 {
                                        crate::cues::picker(s)
                                    } else if (page, tab) == crate::history::SETTINGS_DIALOG {
                                        crate::history::settings(s, false)
                                    } else if page == Settings {
                                        about::environment(s)
                                    } else if guide {
                                        view().child(dynamic(move||crate::interpret::guide(lang.get()==1)))
                                    } else if page==Assistant && tab>=7{crate::interpret::dialog(s,tab)
                                    } else if page == Lexicon && tab == 3 {
                                        crate::snippet_panel::panel(s, true)
                                    } else if custom_provider_modal {
                                        crate::provider::custom_panel(s, true)
                                    } else if page == Models && tab == 2 {
                                        crate::provider::directory(s).child(services::list(s))
                                    } else if page == Models && tab == 1 {
                                        panels::model_folder(s)
                                    } else if page == Models && tab>=crate::provider::FIRST {
                                        let all=tab>=crate::provider::FIRST+engine::cloud::PROVIDERS.len();
                                        crate::provider::panel(s,if all{tab-engine::cloud::PROVIDERS.len()}else{tab},all)
                                    } else if page == History {
                                        view()
                                            .gap(px(12.))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .justify_end()
                                                    .child(secondary("历史设置", move || {
                                                        s.modal.set(Some(
                                                            crate::history::SETTINGS_DIALOG,
                                                        ))
                                                    })),
                                            )
                                            .child(controls(s, page, tab, false))
                                    } else {
                                        controls(s, page, tab, false)
                                    }),
                            ))
                        })
                        .when((page,tab)==(Lexicon,1),|v|{
                            let show_toggle=s.page.get_untracked()==Dictation;
                            v.child(view().flex_row().items_center().justify_end().gap(px(8.)).px(px(20.)).py(px(12.)).border_t_1().border_color(rgb(t.line))
                                .when(show_toggle,|v|v.child(view().flex_row().items_center().gap(px(8.)).flex_1()
                                    .child(switch("启用本地规则",move||s.prefs.with(|p|p.rules),move||s.prefs.update(|p|p.rules=!p.rules)))
                                    .child(text(move||crate::i18n::t(if s.prefs.with(|p|p.rules){"已开启"}else{"已关闭"}).into_owned()).font_family(FONT).text_size(px(12.)).text_color(rgb(t.muted)))))
                                .child(button("完成",true,close).h(px(26.))))
                        })
                        .when((page,tab)==(Lexicon,3),|v|{
                            v.child(view().flex_row().items_center().justify_end().gap(px(8.)).px(px(20.)).py(px(12.)).border_t_1().border_color(rgb(t.line))
                                .child(view().flex_row().items_center().gap(px(8.)).flex_1()
                                    .child(switch("启用快捷短语",move||s.prefs.with(|p|p.snippets_enabled),move||s.prefs.update(|p|p.snippets_enabled=!p.snippets_enabled)))
                                    .child(text(move||crate::i18n::t(if s.prefs.with(|p|p.snippets_enabled){"已开启"}else{"已关闭"}).into_owned()).font_family(FONT).text_size(px(12.)).text_color(rgb(t.muted))))
                                .child(button("完成",true,close).h(px(26.))))
                        })
                        .when((page,tab)==(Captions,4) || persona,|v|{
                            v.child(view().flex_row().items_center().justify_end().gap(px(8.)).px(px(20.)).py(px(12.)).border_t_1().border_color(rgb(t.line))
                                .child(button("完成",true,close).h(px(26.))))
                        })
                        .when(adding_asr_modal, |v| {
                            v.child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.))
                                    .px(px(20.))
                                    .py(px(12.))
                                    .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(line("开启后将立即出现在用途下拉框中", 12., t.subtle))
                                    .child(button("完成", true, close).h(px(26.))),
                            )
                        })
                    .when(guide,|v|v.child(crate::interpret::footer(s,lang)))
                         .when(page==Assistant && tab>=7,|v|v.child(crate::interpret::dialog_footer(s,tab)))
                    }),
            )
            .into_element()
    })
}
