use super::*;

const BOOK: &str = "M12 7c-2-3-6-3-10-2v15c4-1 8-1 10 2 2-3 6-3 10-2V5c-4-1-8-1-10 2v15";
const AUDIO_OUT: &str = "M11 5 6 9H3v6h3l5 4zM15 8a6 6 0 0 1 0 8M18 5a10 10 0 0 1 0 14";
const GUIDE: (Page, usize) = (Page::Assistant, 3);

fn guide_button(s: Studio, outlined: bool) -> View {
    let t = theme();
    action("使用指南", move || s.modal.set(Some(GUIDE)))
        .h(px(28.))
        .when(outlined, |v| {
            v.border_1()
                .border_color(rgb(t.edge))
                .bg(t.surface_bg())
                .shadow_sm()
        })
        .child(glyph(BOOK, t.muted, 14.))
        .child(line("使用指南", 12., t.fg))
}

fn surface() -> View {
    let t = theme();
    view()
        .w_full()
        .bg(t.surface_bg())
        .border_1()
        .border_color(rgb(t.line))
        .rounded(px(8.))
}

use engine::interpreting::{Bus, ExportOptions, PRESETS, Record, Route, TARGETS, Turn, VOICES};
use picker::{Picker, dropdown};
use std::sync::Arc;

const EXPORT: (Page, usize) = (Page::Assistant, 7);
pub(crate) const OBS: (Page, usize) = (Page::Assistant, 9);
const ROUTES: [(Route, &str, &str); 4] = [
    (Route::Obs, "OBS 独立译音源（推荐直播）", "OBS 译音源"),
    (Route::Device, "本机播放设备 / 虚拟声卡", "播放设备"),
    (Route::Both, "OBS 译音源 + 本机设备", "OBS + 设备"),
    (Route::Silent, "关闭声音输出（仅文字与字幕）", "关闭声音"),
];

#[derive(Clone, Copy)]
pub struct Session {
    pub active: Signal<bool>,
    pub starting: Signal<bool>,
    pub recording: Stored<bool>,
    pub sync: Signal<bool>,
    pub last_error: Signal<String>,
    current: Signal<Turn>,
    history: Signal<Vec<Turn>>,
    record: Stored<Arc<Record>>,
    export: Signal<ExportOptions>,
    last_caption: Stored<Option<(String, String, bool, bool, bool)>>,
}
impl Session {
    pub fn new() -> Self {
        Self {
            active: signal(false),
            starting: signal(false),
            recording: stored(false),
            sync: signal(false),
            last_error: signal(String::new()),
            current: signal(Turn::default()),
            history: signal(Vec::new()),
            record: stored(Arc::new(Record::default())),
            export: signal(ExportOptions::default()),
            last_caption: stored(None),
        }
    }
    pub fn clear(self) {
        self.last_error.set(String::new());
        self.current.set(Turn::default());
        self.history.set(Vec::new());
        self.record.replace(Arc::new(Record::default()));
        self.last_caption.replace(None);
    }
    pub fn reapply_caption(self, s: Studio) {
        if !self.sync.get_untracked() {
            return;
        }
        let Some((raw_src, raw_tr, source_done, translation_done, closed)) =
            self.last_caption.with(|v| v.clone())
        else {
            return;
        };
        let filter = s.prefs.with_untracked(|p| p.subtitle_filter.clone());
        let source = crate::application::caption_text(
            &raw_src,
            &filter,
            true,
            !closed && !source_done,
        )
        .unwrap_or(raw_src);
        let translation = crate::application::caption_text(
            &raw_tr,
            &filter,
            false,
            !closed && !translation_done,
        )
        .unwrap_or(raw_tr);
        s.live_caption.set(source);
        s.translated.set(translation);
    }
    pub fn receive(self, s: Studio, turn: Turn, closed: bool) {
        if self.sync.get_untracked() && !turn.empty() {
            self.last_caption.replace(Some((
                turn.source.clone(),
                turn.translation.clone(),
                turn.source_done,
                turn.translation_done,
                closed,
            )));
            self.reapply_caption(s);
        }
        if closed {
            if !turn.empty() {
                self.history.update(|v| v.push(turn))
            }
            self.current.set(Turn::default());
        } else {
            self.current.set(turn)
        }
    }
    pub fn finish(self, record: Arc<Record>) {
        self.current.set(Turn::default());
        self.history.set(
            record
                .turns
                .iter()
                .filter(|t| !t.empty())
                .cloned()
                .collect(),
        );
        self.record.replace(record);
    }
    pub fn copy(self) -> String {
        self.history.with_untracked(|v| {
            v.iter()
                .chain([&self.current.get_untracked()])
                .map(|t| t.text(0))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        })
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Model,
    Input,
    Target,
    Voice,
    Preset,
    OutputMode,
    Output,
    Monitor,
    Subtitle,
    Layout,
    Kind,
    Time,
    Text,
}
impl Field {
    pub fn title(self) -> &'static str {
        match self {
            Self::Model => "同传模型",
            Self::Input => "输入音源",
            Self::Target => "目标语言",
            Self::Voice => "译文音色",
            Self::Preset => "预设声音",
            Self::OutputMode => "输出路由",
            Self::Output => "目标输出设备",
            Self::Monitor => "监听设备",
            Self::Subtitle => "字幕输出方式",
            Self::Layout => "字幕内容",
            Self::Kind => "导出内容",
            Self::Time => "时间轴方式",
            Self::Text => "文字与字幕内容",
        }
    }
    pub fn locked(self, s: Studio) -> bool {
        !matches!(
            self,
            Self::Subtitle | Self::Layout | Self::Kind | Self::Time | Self::Text
        ) && s.busy.get().is_some()
    }
    pub fn device_label(d: &engine::Device) -> String {
        match d {
            engine::Device::Input(v) if v.is_empty() => "默认麦克风".into(),
            engine::Device::Output(v) if v.is_empty() => "系统音频（回环采集）".into(),
            engine::Device::Input(v) | engine::Device::Output(v) => v.clone(),
        }
    }
    pub fn options(self, s: Studio) -> Vec<String> {
        let labels: &[&str] = match self {
            Self::Target => return TARGETS.map(|v| v.1.into()).to_vec(),
            Self::Voice => return VOICES.map(|v| v.1.into()).to_vec(),
            Self::Preset => &PRESETS,
            Self::OutputMode => return ROUTES.map(|v| v.1.into()).to_vec(),
            Self::Subtitle if cfg!(windows) => {
                &["桌面悬浮窗", "OBS 浏览器源", "OBS（Spout2 透明纹理）"]
            }
            Self::Subtitle => &["桌面悬浮窗", "OBS 浏览器源"],
            Self::Layout | Self::Text => &["双语（原文 + 译文）", "仅译文"],
            Self::Kind if s.interpreting.record.with(|r| r.audio_ms() > 0) => &[
                "完整套包（WAV + SRT + TXT）",
                "仅字幕文件（.srt）",
                "仅文本记录（.txt）",
                "仅译后音频（.wav）",
            ],
            Self::Kind => &[
                "字幕与文本（SRT + TXT）",
                "仅字幕文件（.srt）",
                "仅文本记录（.txt）",
            ],
            Self::Time => &["紧凑配音时间轴（推荐）", "全程录制时间轴"],
            _ => unreachable!(),
        };
        labels.iter().map(|v| v.to_string()).collect()
    }
    pub fn current(self, s: Studio) -> String {
        s.prefs.with(|prefs| {
            let p = &prefs.interpret;
            let idx = match self {
                Self::Model => {
                    return prefs
                        .interpreters()
                        .find(|m| m.id == p.model)
                        .or_else(|| {
                            p.model
                                .trim()
                                .is_empty()
                                .then(|| prefs.interpreters().next())
                                .flatten()
                        })
                        .map(|m| m.label)
                        .unwrap_or_else(|| "选择同声传译模型".into());
                }
                Self::Input => return Self::device_label(&p.device()),
                Self::Target => TARGETS.iter().position(|v| v.0 == p.target),
                Self::Voice => VOICES.iter().position(|v| v.0 == p.voice),
                Self::Preset => PRESETS.iter().position(|v| *v == p.preset),
                Self::OutputMode => ROUTES.iter().position(|v| v.0 == p.route),
                Self::Output | Self::Monitor => {
                    let d = if self == Self::Output {
                        &p.output
                    } else {
                        &p.headphones
                    };
                    return if d.is_empty() {
                        "系统默认输出".into()
                    } else {
                        d.clone()
                    };
                }
                Self::Subtitle => Some(prefs.broadcast.mode),
                Self::Layout => Some(usize::from(prefs.style.translation_only)),
                Self::Kind => Some(s.interpreting.export.get().kind),
                Self::Time => Some(usize::from(s.interpreting.export.get().realtime)),
                Self::Text => Some(usize::from(s.interpreting.export.get().translated)),
            };
            idx.and_then(|i| self.options(s).get(i).cloned())
                .unwrap_or_else(|| "请选择".into())
        })
    }
    pub fn choose(self, s: Studio, index: usize, devices: Stored<Vec<engine::Device>>) {
        if matches!(self, Self::Kind | Self::Time | Self::Text) {
            if self == Self::Kind {
                reveal()
            }
            s.interpreting.export.update(|o| match self {
                Self::Kind => o.kind = index,
                Self::Time => o.realtime = index == 1,
                _ => o.translated = index == 1,
            });
            return;
        }
        if matches!(self, Self::Input | Self::Output | Self::Monitor)
            && let Err(e) = devices.with(|v| v[index].check_choice(v))
        {
            s.message.set(e);
            return;
        }
        if matches!(self, Self::OutputMode | Self::Voice) {
            reveal()
        }
        s.prefs.update(|prefs| {
            let p = &mut prefs.interpret;
            match self {
                Self::Input | Self::Output | Self::Monitor => devices.with(|v| match &v[index] {
                    engine::Device::Input(n) => {
                        p.system = false;
                        p.input = n.clone()
                    }
                    engine::Device::Output(_) if self == Self::Input => p.system = true,
                    engine::Device::Output(n) if self == Self::Output => p.output = n.clone(),
                    engine::Device::Output(n) => p.headphones = n.clone(),
                }),
                Self::Target => p.target = TARGETS[index].0.into(),
                Self::Voice => p.voice = VOICES[index].0.into(),
                Self::Preset => p.preset = PRESETS[index].into(),
                Self::OutputMode => p.route = ROUTES[index].0,
                Self::Subtitle => prefs.broadcast.mode = index,
                Self::Layout => prefs.style.translation_only = index == 1,
                _ => unreachable!(),
            }
        })
    }
}
fn field(s: Studio, f: Field) -> View {
    dropdown(s, Picker::Interpret(f))
}
fn run_button(s: Studio) -> View {
    let t = theme();
    view().child(dynamic(move||{
        if s.interpreting.active.get(){
            if s.interpreting.starting.get() {
                return stop_button("正在启动…", 28., move || s.stop()).disabled(true);
            }
            let stopping=s.status.with(|s|matches!(s.as_str(),"正在结束"|"正在收尾"));
            return stop_button(if stopping{"正在停止…"}else{"停止同传"},28.,move||s.stop()).disabled(stopping)
        }
        let unavailable=s.busy.get().is_some()||s.prefs.with(|p|p.interpreter().is_err());
        let fg=if unavailable{t.muted}else{on_accent()};
        let v=action("开始同传",move||{
            let bus:Option<Bus>=if s.prefs.with_untracked(|p|p.interpret.route.obs()){
                let Some(tx)=s.broadcast.audio.get()else{s.message.set("OBS 译音源尚未就绪，请检查连接".into());return};
                Some(tx)
            }else{None};
            s.start(Page::Assistant,engine::Source::Interpret(bus))
        });
        let v=if unavailable{
            v.bg(t.strong_bg()).disabled(true).disabled_style(|d| d.opacity(1.))
        }else{
            primary_face(v)
        };
        v.h(px(28.)).child(glyph("M9 9a4 4 0 0 0 0 6M15 9a4 4 0 0 1 0 6M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14M11 12h2",fg,14.))
         .child(line("开始同传",12.,fg))
    }))
}
pub fn header(s: Studio) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(guide_button(s, false))
        .child(run_button(s))
}

fn plugin_manager(s: Studio) {
    if s.try_go(Page::Models) {
        s.tab.set(crate::plugins::TAB)
    }
}

pub fn installed(s: Studio) -> bool {
    s.prefs.with(|p| {
        p.extensions
            .iter()
            .any(|e| e.models.iter().any(|m| m.category == "liveInterpret"))
    })
}

pub fn controls(s: Studio, pro: bool) -> View {
    let t = theme();
    let installed = computed(move || installed(s));
    view().child(dynamic(move||{
        if installed.get(){return settings(s,pro)}
        view().pt(px(4.)).child(surface().p(px(16.))
          .child(dynamic(move||line(s.plugins.interpret_status(),13.5,t.fg).font_weight(FontWeight::MEDIUM)))
          .child(line("安装「阿里云百炼同声传译」.sayit 插件后即可启用声音克隆同声传译，并自动复用现有百炼 API Key，无需重复配置。",12.5,t.muted).mt(px(6.)).line_height(nsh_core::LineHeight::Multiple(1.625)))
          .child(view().flex_row().flex_wrap().mt(px(14.)).gap(px(8.))
          .child(button("前往插件管理",true,move||plugin_manager(s)).h(px(28.))).child(guide_button(s,true))))
    })).when(pro,|v|v.child(view().mt(px(52.)).child(stage(s,true))))
}

fn settings(s: Studio, pro: bool) -> View {
    use Field::*;
    let t = theme();
    let route = computed(move || s.prefs.with(|p| p.interpret.route));
    let voice = move || route.get() != Route::Silent;
    let section = move |title: &str| group(title).pt(px(if pro { 28. } else { 20. })).pb(px(6.));
    let locked = move || s.busy.get().is_some();
    view()
        .when(!pro, |v| {
            v.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(run_button(s))
                    .child(guide_button(s, false)),
            )
        })
        .child(dynamic(move || {
            if s.interpreting.active.get() {
                return view();
            }
            let err = s.interpreting.last_error.get();
            if err.trim().is_empty() {
                return view();
            }
            view()
                .mt(px(8.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(blend(t.bg, t.err, 36)))
                .bg(rgb(blend(t.bg, t.err, 12)))
                .child(
                    line(err, 12.5, t.err)
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                )
        }))
        .child(section("声音与翻译").pt(px(if pro { 0. } else { 20. })))
        .child(field(s, Model))
        .child(dynamic(move || {
            if s.interpreting.active.get() {
                return view();
            }
            let available = s.prefs.with(|p| p.interpreters().next().is_some());
            if available {
                view()
            } else {
                let is_local_mode = s
                    .prefs
                    .with(|p| p.execution == application::ExecutionMode::Local);
                view()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(line(
                        if is_local_mode {
                            "纯本地模式下无法使用云端同传"
                        } else {
                            "请先配置同传插件的 API Key"
                        },
                        12.,
                        t.err,
                    ))
                    .when(!is_local_mode, |v| {
                        v.child(
                            button("去填写", false, move || {
                                if s.try_go(Page::Models) {
                                    let target_tab = s.prefs.with_untracked(|p| {
                                        let ext = p.extensions.iter().find(|e| {
                                            e.models.iter().any(|m| m.category == "liveInterpret")
                                        });
                                        if let Some(ext) = ext {
                                            let host = ext
                                                .credential_provider
                                                .as_deref()
                                                .unwrap_or(&ext.provider);
                                            if let Some(idx) = crate::provider::tab_for(host) {
                                                return Some((idx, None));
                                            }
                                            return Some((
                                                crate::plugins::TAB,
                                                Some(format!("plugin:{}", ext.id)),
                                            ));
                                        }
                                        None
                                    });
                                    if let Some((tab, custom)) = target_tab {
                                        s.active_custom_provider.set(custom);
                                        s.tab.set(tab);
                                    } else {
                                        s.tab.set(crate::plugins::TAB);
                                    }
                                }
                            })
                            .h(px(26.)),
                        )
                    })
            }
        }))
        .child(field(s, Input).tooltip(line(
            "选择说话人使用的麦克风或需要实时同传的系统音频源。",
            12.,
            t.fg,
        )))
        .child(field(s, Target).tooltip(line(
            "选择要实时翻译并合成输出的目标语种。",
            12.,
            t.fg,
        )))
        .child(when(voice, move || {
            view()
                .child(field(s, Voice).tooltip(line(
                    "首次锁定适合单人，每句跟随适合多人轮流发言。",
                    12.,
                    t.fg,
                )))
                .child(when(
                    move || s.prefs.with(|p| p.interpret.voice == "preset"),
                    move || field(s, Preset),
                ))
        }))
        .child(section("译音输出"))
        .child(field(s, OutputMode).tooltip(line(
            "选择将译后声音送到 OBS 独立音轨、本机音频设备，或仅输出双语文字。",
            12.,
            t.fg,
        )))
        .child(when(
            move || route.get().obs(),
            move || {
                view()
                    .child(row(
                        "OBS 译音源",
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(dynamic(move || {
                                let connected = s.broadcast.audio_connected.get();
                                line(
                                    if connected {
                                        "已接入"
                                    } else if s.prefs.with(|p| p.broadcast.audio_source.is_some()) {
                                        "已安装（等待加载）"
                                    } else {
                                        "未添加"
                                    },
                                    12.,
                                    if connected { t.success } else { t.muted },
                                )
                            }))
                            .child(dynamic(move || {
                                button(
                                    if s.prefs.with(|p| p.broadcast.audio_source.is_some()) {
                                        "管理"
                                    } else {
                                        "一键添加到 OBS"
                                    },
                                    false,
                                    move || s.modal.set(Some(OBS)),
                                )
                                .h(px(28.))
                            })),
                    ))
                    .child(when(
                        move || !s.broadcast.audio_url(s).is_empty(),
                        move || {
                            broadcast::copy_row(s, "译音源地址", move || {
                                s.broadcast.audio_url(s)
                            })
                        },
                    ))
            },
        ))
        .child(when(move || route.get().local(), move || {
            field(s, Output).tooltip(line(
                "选择输出译后声音的扬声器或虚拟声卡设备。",
                12.,
                t.fg,
            ))
        }))
        .child(when(voice, move || {
            view()
                .child(
                    row(
                        "本地耳机监听",
                        switch(
                            "本地耳机监听",
                            move || s.prefs.with(|p| p.interpret.monitor),
                            move || {
                                reveal();
                                s.prefs
                                    .update(|p| p.interpret.monitor = !p.interpret.monitor)
                            },
                        )
                        .disabled(locked),
                    )
                    .tooltip(line(
                        "佩戴耳机自检译音，避免外放回声导致循环翻译。",
                        12.,
                        t.fg,
                    )),
                )
                .child(when(
                    move || s.prefs.with(|p| p.interpret.monitor),
                    move || field(s, Monitor),
                ))
        }))
        .child(section("同步字幕"))
        .child(
            row(
                "同步输出双语字幕",
                switch(
                    "同步输出双语字幕",
                    move || s.prefs.with(|p| p.interpret.subtitles),
                    move || {
                        reveal();
                        s.prefs
                            .update(|p| p.interpret.subtitles = !p.interpret.subtitles)
                    },
                )
                .disabled(locked),
            )
            .tooltip(line(
                "开启后同步推送原文与译文到桌面悬浮窗或 OBS 字幕源。",
                12.,
                t.fg,
            )),
        )
        .child(when(
            move || s.prefs.with(|p| p.interpret.subtitles),
            move || {
                view()
                    .child(field(s, Subtitle).tooltip(line(
                        "选择同传双语字幕的输出位置。",
                        12.,
                        t.fg,
                    )))
                    .child(field(s, Layout).tooltip(line(
                        "选择字幕同时显示双语或仅显示译文。",
                        12.,
                        t.fg,
                    )))
                    .child(row(
                        "样式与接入",
                        button("前往字幕工具设置", false, move || {
                            let pro = s.layout.get_untracked() == application::Layout::Pro;
                            if s.try_go(Page::Captions) {
                                s.tab.set(if pro { 6 } else { 1 })
                            }
                        })
                        .h(px(28.)),
                    ))
            },
        ))
}

fn content(turn: &Turn, live: bool) -> View {
    let t = theme();
    let size = if live { 13.5 } else { 13. };
    view()
        .gap(px(if live { 4. } else { 2. }))
        .when(live, |v| {
            v.bg(rgb(t.soft)).px(px(12.)).py(px(10.)).rounded(px(8.))
        })
        .when(!turn.source.is_empty(), |v| {
            v.child(raw_line(
                turn.source.clone(),
                size,
                if live { t.muted } else { t.subtle },
            ))
        })
        .when(!turn.translation.is_empty(), |v| {
            v.child(
                raw_line(
                    turn.translation.clone(),
                    size,
                    if live { t.accent } else { t.fg },
                )
                .font_weight(if live {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                }),
            )
        })
}

pub fn stage(s: Studio, compact: bool) -> View {
    let t = theme();
    let a = s.interpreting;
    let count = computed(move || a.history.with(Vec::len));
    let empty = move || count.get() == 0 && a.current.with(Turn::empty);
    let route = computed(move || s.prefs.with(|p| p.interpret.route));
    let list = element_ref();
    let pending = move || a.active.get() || (empty() && a.record.with(|r| r.audio_ms() == 0));
    view().w_full().items_center().child(surface()
        .when(!compact,|v|v.max_w(px(620.)))
        .p(px(if compact{16.}else{20.}))
        .child(view().flex_row().items_center().gap(px(8.)).pb(px(12.)).border_b_1().border_color(rgb(t.line))
          .child(dynamic(move||{
              let active=a.active.get();
              let has_err = !active && !a.last_error.with(String::is_empty);
              let status=if active{s.status.get()}else if has_err{"连接异常".into()}else{"就绪".into()};
              let dot_color = if active { t.success } else if has_err { t.err } else { t.faint };
              let ms = a.record.with(|r| r.audio_ms());
              let dur = (ms > 0).then(|| {
                  let secs = ms / 1000;
                  format!("{:02}:{:02}", secs / 60, secs % 60)
              });
              view().flex_row().items_center().gap(px(8.)).child(view().w(px(8.)).h(px(8.)).rounded_full().bg(rgb(dot_color)))
               .child(line(status,13.,if has_err { t.err } else { t.fg }).font_weight(FontWeight::MEDIUM))
               .when(count.get()>0,|v|v.child(line(format!("·  {} 句",count.get()),12.,t.subtle)))
               .when_some(dur, |v, d| v.child(line(format!("·  {d}"), 12., t.subtle)))
          }))
          .child(view().flex_1())
          .child(dynamic(move||view().flex_row().gap(px(6.)).items_center()
             .child(glyph(if route.get()==Route::Silent{"M11 5 6 9H3v6h3l5 4zM16 9l6 6M22 9l-6 6"}else{AUDIO_OUT},t.subtle,14.))
             .child(line(ROUTES.iter().find(|v|v.0==route.get()).unwrap().2,12.,t.subtle))))
          .child(copy_button(move||a.copy(),s.message).disabled(empty).tooltip(line("复制全部文本",12.,t.fg)))
          .child(tool("导出译音与字幕","M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5",move||{a.export.set(ExportOptions{kind:if empty(){3}else{0},..Default::default()});s.modal.set(Some(EXPORT))}).disabled(pending))
          .child(tool("清空当前记录","M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 11v5M14 11v5",move||a.clear()).disabled(pending)))
        .child(view().mt(px(14.)).when(!compact,|v|v.min_h(px(220.))).child(dynamic(move||{
            if empty(){
                return view().items_center().py(px(32.)).gap(px(4.))
                    .child(line("开始说话后，这里会实时显示原文与译文",13.,t.muted).text_center())
                    .child(line(if route.get()==Route::Silent{"已关闭声音输出，原文与译文将流式显示在此处并可同步到桌面或 OBS 字幕，结束后可直接导出 SRT 与纯文本。"}else{"译后声音会按下方路由实时输出到 OBS 独立音轨或指定播放设备，可与 Spout2 / 桌面字幕同步呈现，结束后可直接导出音频与对齐字幕。"},12.,t.subtle).max_w(px(360.)).text_center().line_height(nsh_core::LineHeight::Multiple(1.625)))
            }
            let height:f32=if compact{220.}else{340.};
            let extent=signal(0f32);
            view().child(scroll().element_ref(&list).h(move||Length::from(px(height.min(extent.get().max(1.)))))
                .child(view().w_full().gap(px(12.)).on_layout(move|b:&Bounds<Points>|{
                    extent.set(b.size.height.0);
                    if a.active.get_untracked() && b.size.height.0>height{list.scroll_to(point(px(0.),px(b.size.height.0-height)),false)}
                })
                .child(dynamic(move||a.history.with(|v|view().gap(px(12.)).children(v.iter().rev().take(60).rev().map(|t|content(t,false)).collect::<Vec<_>>() ))))
                .child(dynamic(move||a.current.with(|v|if v.empty(){view()}else{content(v,true)})))))
        }))))
}

fn export(s: Studio) {
    let record = s.interpreting.record.get();
    let options = s.interpreting.export.get_untracked();
    let ext = record.files(options.kind)[0];
    s.modal.set(None);
    spawn(async move {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M");
        let dialog = nsh_core::file_dialog::SaveDialog::new()
            .file_name(format!("live-interpret-{stamp}.{ext}"));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => {
                match nsh_core::element::blocking(move || record.export(path, options)).await {
                    Ok(Ok(n)) => s.message.set(format!("已导出 {n} 个文件")),
                    Ok(Err(e)) => s.message.set(format!("导出失败：{e}")),
                    Err(e) => s.message.set(format!("导出失败：{e}")),
                }
            }
            Ok(None) => {}
            Err(e) => s.message.set(e),
        }
    });
}

pub fn dialog(s: Studio, tab: usize) -> View {
    let t = theme();
    if (Page::Assistant, tab) == OBS {
        return broadcast::audio_panel(s);
    }
    let a = s.interpreting;
    let count = a.history.with_untracked(Vec::len);
    let ms = a.record.with(|r| r.audio_ms());
    let label = if ms > 0 {
        let secs = ms / 1000;
        format!(
            "本次共记录 {count} 句，译后音频时长 {:02}:{:02}。直接复用会话译音与分句信息生成，无需额外调用识别或对齐接口。",
            secs / 60,
            secs % 60
        )
    } else {
        format!("本次共记录 {count} 句文字（未录到译后音频），可导出字幕与纯文本。")
    };
    view()
        .gap(px(14.))
        .child(line(label, 13., t.muted))
        .child(
            view()
                .when(count > 0, |v| v.child(field(s, Field::Kind)))
                .when(count == 0, |v| {
                    v.child(row("导出内容", line("仅译后音频（.wav）", 13., t.muted)))
                })
                .child(when(
                    move || a.export.get().kind != 2,
                    move || field(s, Field::Time),
                ))
                .child(when(
                    move || a.export.get().kind != 3,
                    move || field(s, Field::Text),
                )),
        )
}
pub fn dialog_footer(s: Studio, tab: usize) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .border_t_1()
        .border_color(rgb(t.line))
        .px(px(20.))
        .py(px(12.))
        .child(
            button("关闭", false, move || s.modal.set(None))
                .h(px(26.))
                .border_1()
                .border_color(rgb(t.edge)),
        )
        .child(if (Page::Assistant, tab) == OBS {
            broadcast::audio_actions(s)
        } else {
            button("选择位置并导出", true, move || export(s))
                .disabled(s.interpreting.active)
                .h(px(26.))
        })
}
pub fn dialog_height(s: Studio, tab: usize) -> f32 {
    match (Page::Assistant, tab) {
        EXPORT => {
            310. + if s.interpreting.record.with(|r| r.audio_ms() > 0) {
                22.
            } else {
                0.
            } - if s.interpreting.export.get().kind >= 2 {
                44.
            } else {
                0.
            }
        }
        _ => broadcast::audio_height(s),
    }
}

#[cfg(windows)]
pub fn sample(s: Studio, key: &str) {
    use engine::cloud::wire::{Extension, ExtensionModel};
    s.prefs.update(|p| {
        p.execution = application::ExecutionMode::Custom;
        p.extensions = vec![Extension {
            id: "example".into(),
            digest: "test".into(),
            models: vec![ExtensionModel {
                id: "demo".into(),
                label: "LiveTranslate".into(),
                category: "liveInterpret".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        p.interpret.model = "plugin:example:test:demo".into();
        if key == "liverun" || key == "liveexport" {
            p.interpret.route = Route::Silent
        }
        if key == "livepreset" {
            p.interpret.route = Route::Device;
            p.interpret.monitor = true;
            p.interpret.voice = "preset".into()
        }
    });
    if matches!(key, "liveexpand" | "livecollapse") {
        let open = key == "liveexpand";
        s.prefs.update(|p| {
            p.interpret.route = Route::Device;
            if !open {
                p.interpret.voice = "preset".into()
            }
        });
        let devices = stored(Vec::new());
        spawn(async move {
            screenshot::transition().await;
            Field::Voice.choose(s, if open { 2 } else { 0 }, devices);
        });
    }
    if matches!(key, "liverun" | "liveexport") {
        let first = Turn::example("第一句测试", "First test");
        s.interpreting.receive(s, first, true);
        if key == "liverun" {
            s.interpreting.active.set(true);
            s.status.set("同声传译进行中".into());
            s.busy.set(Some((Page::Assistant, Activity::Mic)));
            s.interpreting
                .receive(s, Turn::example("测试中的句子", "Test in progress"), false);
        } else {
            s.modal.set(Some(EXPORT))
        }
    }
    if key == "liveobs" {
        s.modal.set(Some(OBS))
    }
}

pub fn footer(s: Studio, lang: Signal<usize>) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .border_t_1()
        .border_color(rgb(t.line))
        .px(px(20.))
        .py(px(12.))
        .child(
            segments(
                &["中文", "English"],
                move || lang.get(),
                move |i| lang.set(i),
            )
            .w(px(132.)),
        )
        .child(dynamic(move || {
            let is_en = lang.get() == 1;
            let label = if is_en { "Got it" } else { "知道了" };
            action(label, move || s.modal.set(None))
                .label(label)
                .h(px(26.))
                .when(true, crate::widgets::primary_face)
                .child(
                    text(label)
                        .font_family(FONT)
                        .text_size(px(13.))
                        .line_height(nsh_core::LineHeight::Multiple(1.45))
                        .font_weight(FontWeight::MEDIUM),
                )
        }))
}

fn diagram(index: usize, english: bool) -> View {
    let t = theme();
    let scale = signal(1f32);
    let h = if index == 2 { 124. } else { 132. };
    let node = |x: f32, y: f32, w: f32, height: f32, main: &str, sub: &str, active: bool| {
        view()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(height))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if active { t.soft_border } else { t.edge }))
            .bg(if active { rgb(t.soft) } else { t.surface_bg() })
            .items_center()
            .justify_center()
            .child(
                raw_line(main, 12., if active { t.accent } else { t.fg })
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .when(!sub.is_empty(), |v| v.child(raw_line(sub, 10.5, t.subtle)))
    };
    let arrows = match index {
        0 => {
            "M138 66h50m-7-4 7 4-7 4M380 56C406 56 404 38 434 38m-7-4 7 4-7 4M380 76C406 76 404 94 434 94m-7-4 7 4-7 4"
        }
        1 => "M272 38l76 18-6-6m6 6-9 2M272 94l76-18-6 6m6-6-9-2",
        _ => {
            "M158 44H210m-7-4 7 4-7 4M382 44H424m-7-4 7 4-7 4M158 58C180 58 178 92 210 92m-7-4 7 4-7 4"
        }
    };
    let src = nsh_core::element::ImageSrc::svg_markup(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 {h}" width="600" height="{h}"><path fill="none" stroke="#{:06x}" stroke-width="1.5" d="{arrows}"/></svg>"##,
        t.subtle
    ));
    let canvas = view()
        .relative()
        .flex_none()
        .w(px(600.))
        .h(px(h))
        .scale(move || scale.get())
        .child(svg(src).w(px(600.)).h(px(h)));
    let canvas = match index {
        0 => canvas
            .child(node(
                18.,
                42.,
                120.,
                48.,
                if english {
                    "Your Mic"
                } else {
                    "你的麦克风"
                },
                "",
                false,
            ))
            .child(node(
                192.,
                34.,
                188.,
                64.,
                if english {
                    "Bailian LiveTranslate"
                } else {
                    "阿里云百炼同传"
                },
                if english {
                    "Voice Clone + Bilingual"
                } else {
                    "音色复刻 + 双语翻译"
                },
                true,
            ))
            .child(node(
                438.,
                18.,
                144.,
                40.,
                if english {
                    "Cloned Speech"
                } else {
                    "克隆译音流"
                },
                "",
                false,
            ))
            .child(node(
                438.,
                74.,
                144.,
                40.,
                if english {
                    "Live Captions"
                } else {
                    "实时双语字幕"
                },
                "",
                false,
            )),
        1 => canvas
            .child(node(
                20.,
                14.,
                252.,
                48.,
                if english {
                    "OBS Audio Source"
                } else {
                    "OBS 译音浏览器源"
                },
                if english {
                    "1×1 · Control Audio via OBS"
                } else {
                    "1×1 · 通过 OBS 控制音频"
                },
                false,
            ))
            .child(node(
                20.,
                70.,
                252.,
                48.,
                if cfg!(windows) {
                    if english {
                        "Spout2 / OBS Captions"
                    } else {
                        "Spout2 / OBS 字幕源"
                    }
                } else {
                    if english {
                        "OBS Captions"
                    } else {
                        "OBS 字幕浏览器源"
                    }
                },
                if english {
                    "Transparent Overlay"
                } else {
                    "透明双语字幕画面"
                },
                false,
            ))
            .child(node(
                354.,
                36.,
                226.,
                60.,
                if english {
                    "OBS Scene + Dedicated Audio Track"
                } else {
                    "OBS 直播画面 + 独立译语音轨"
                },
                "",
                true,
            )),
        _ => canvas
            .child(node(
                18.,
                20.,
                140.,
                48.,
                if english {
                    "Cloned Speech"
                } else {
                    "克隆译音流"
                },
                "",
                false,
            ))
            .child(node(
                214.,
                16.,
                168.,
                54.,
                if english {
                    "Virtual Cable"
                } else {
                    "虚拟声卡"
                },
                if english {
                    "VB-Cable / BlackHole"
                } else {
                    "VB-Cable / BlackHole"
                },
                true,
            ))
            .child(node(
                428.,
                16.,
                154.,
                54.,
                if english {
                    "Zoom / Discord"
                } else {
                    "会议 / 语音软件"
                },
                if english {
                    "Mic = Virtual Cable"
                } else {
                    "麦克风设为虚拟声卡"
                },
                false,
            ))
            .child(node(
                214.,
                78.,
                168.,
                30.,
                if english {
                    "Optional: Headphones"
                } else {
                    "可选：耳机监听"
                },
                "",
                false,
            )),
    };
    view()
        .w_full()
        .h(move || Length::from(px(h * scale.get() + 2.)))
        .mt(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.stage))
        .items_center()
        .justify_center()
        .overflow_hidden()
        .on_layout(move |b: &Bounds<Points>| scale.set((b.size.width.0 - 2.) / 600.))
        .child(canvas)
}

pub fn guide(english: bool) -> View {
    let t = theme();
    let body =
        |label: &str| raw_line(label, 13., t.muted).line_height(nsh_core::LineHeight::Multiple(1.625));
    let title = |label: &str| raw_line(label, 14., t.fg).font_weight(FontWeight::SEMIBOLD);
    let bullet = |label: &str| {
        view()
            .flex_row()
            .gap(px(8.))
            .pl(px(5.))
            .child(raw_line("•", 13., t.muted))
            .child(body(label).flex_1().min_w(px(0.)))
    };
    let faq = |q: &str, a: &str| {
        view()
            .gap(px(2.))
            .child(raw_line(q, 13., t.fg).font_weight(FontWeight::MEDIUM))
            .child(raw_line(a, 12.5, t.muted))
    };
    view().gap(px(24.))
        .child(raw_line(if english {"Speak naturally to output translated speech in your own cloned voice, with optional live bilingual captions."} else {"边说边翻，用模仿你本人的声音输出外语语音，并可同步输出双语字幕。"},13.,t.fg))
        .child(view().gap(px(6.)).child(title(if english {"1. Install the Plugin & Reuse Your DashScope Key"} else {"1. 准备插件与阿里云百炼密钥"})).child(body(if english {"Import the official Alibaba DashScope LiveTranslate plugin in Models → Plugins. It automatically reuses your existing DashScope API Key with zero duplicate setup. Optionally enter a Workspace ID in DashScope settings if your account requires a dedicated endpoint."} else {"在「模型 → 插件管理」导入官方插件包后，同声传译会自动复用你现有的阿里云百炼 API Key，无需重复配置。如需指定专属业务空间，可在阿里云百炼设置里选填「业务空间 ID（可选）」。"}))
              .child(raw_line(if english {"Tip: Use Voice Clone (Lock Once) for solo streaming/talks, or Voice Clone (Every Turn) when multiple speakers share the mic."} else {"小贴士：单人直播/发言选「声音克隆（首次锁定）」延迟更低；多人同麦轮流发言选「声音克隆（每句跟随）」。"},12.,t.subtle)).child(diagram(0,english)))
        .child(view().gap(px(6.)).child(title(if english {"2. Connect to OBS Studio (No Virtual Cable Needed)"} else {"2. 接入 OBS 直播（推荐，免装虚拟声卡）"})).child(body(if cfg!(windows){if english {"Translated audio and captions run on separate channels, so they work seamlessly whether your captions use Spout2 transparent textures or an OBS Browser Source:"} else {"译音和字幕完全独立，无论你的字幕用 Spout2 透明纹理 还是 OBS 字幕浏览器源，都可以零冲突搭配使用："}}else{if english {"Translated audio and captions run on separate channels, so they work seamlessly alongside an OBS Browser Source for captions:"} else {"译音和字幕完全独立，可与 OBS 字幕浏览器源零冲突搭配使用："}}))
              .child(bullet(if english {"Set Output Routing to OBS Dedicated Audio (Recommended) and click Add to OBS. SayIt adds a 1×1 source with “Control audio via OBS” already enabled."} else {"将「输出路由」设为「OBS 独立译音源（推荐直播）」，点「一键添加到 OBS」自动添加「说吧!同声传译音频」（1×1 不占画面，已自动开启「通过 OBS 控制音频」）。"})).child(bullet(if english {"Or copy the Audio Source URL into a manual OBS Browser Source and check “Control audio via OBS” to get a dedicated audio track in the OBS Mixer."} else {"也可以直接复制译音源地址，在 OBS 中手动新建「浏览器」源并勾选「通过 OBS 控制音频」，混音器里就会多出一条独立译语音轨。"})).child(bullet(if cfg!(windows){if english {"Enable Sync Bilingual Captions to mirror both source and translated text to your current caption target configured in Subtitles → Output (Spout2, OBS Overlay, or Desktop Overlay)."} else {"开启「同步输出双语字幕」后，原文与译文会自动沿用你在「字幕 → 输出」里设好的样式与输出方式（Spout2 / OBS 字幕源 / 桌面悬浮窗）。"}}else{if english {"Enable Sync Bilingual Captions to mirror both source and translated text to your current caption target configured in Subtitles → Output (OBS Overlay or Desktop Overlay)."} else {"开启「同步输出双语字幕」后，原文与译文会自动沿用你在「字幕 → 输出」里设好的样式与输出方式（OBS 字幕源 / 桌面悬浮窗）。"}})).child(diagram(1,english)))
        .child(view().gap(px(6.)).child(title(if english {"3. Connect to Zoom / Teams / Discord (Virtual Audio Cable)"} else {"3. 接入腾讯会议 / Zoom / Discord（虚拟声卡）"})).child(body(if english {"To speak a foreign language in your own voice inside any meeting or voice chat app, route audio through a free virtual cable:"} else {"想在语音通话或会议软件里直接「用你的声音说外语」，只需借助免费虚拟声卡转发即可："}))
              .child(bullet(if english {"Install a virtual audio device: VB-Cable on Windows or BlackHole 2ch on macOS."} else {"安装虚拟声卡：Windows 推荐 VB-Cable（免费），macOS 推荐 BlackHole 2ch（免费）。"})).child(bullet(if english {"Set Output Routing in SayIt to Playback Device / Virtual Cable and pick CABLE Input (Windows) or BlackHole 2ch (macOS)."} else {"在「说吧！」里将「输出路由」改为「本机播放设备 / 虚拟声卡」，目标输出设备选 CABLE Input（Windows）或 BlackHole 2ch（macOS）。"})).child(bullet(if english {"In your meeting app, choose CABLE Output or BlackHole 2ch as your Microphone input."} else {"打开会议软件的音频设置，把「麦克风」切换为 CABLE Output 或 BlackHole 2ch，即可让对方直接听到你的克隆外语声音。"})).child(diagram(2,english)))
        .child(view().border_t_1().border_color(rgb(t.line)).pt(px(16.)).gap(px(12.)).child(title(if english {"Preventing Echo Loops"} else {"避免回声的小提醒"}))
            .child(faq(if english {"Why shouldn't translated speech play through open speakers?"} else {"为什么译音不要外放到电脑扬声器？"},if english {"Your microphone will pick up the translated playback and feed it back into the translator. If you want to monitor your translated voice, turn on Local Headphone Monitor and wear headphones."} else {"外放会被麦克风重新录进去，导致模型反复翻译自己的译音。需要自己听效果时，请开启「本地耳机监听」并佩戴耳机。"})).child(faq(if cfg!(windows){if english {"Does OBS Audio conflict with Spout2 captions?"} else {"同时开启 Spout2 字幕和 OBS 译音会冲突吗？"}}else{if english {"Does OBS Audio conflict with OBS caption sources?"} else {"同时开启 OBS 字幕源和 OBS 译音会冲突吗？"}},if cfg!(windows){if english {"Not at all. Spout2 carries only transparent video frames while the OBS audio browser source carries only audio—they complement each other cleanly."} else {"不会。Spout2 只传透明字幕画面，OBS 独立译音浏览器源只传音频，两者互不干扰、天然互补。"}}else{if english {"Not at all. The caption browser source carries only transparent video overlays while the dedicated OBS audio source carries only audio."} else {"不会。OBS 字幕浏览器源只展示透明字幕画面，OBS 独立译音浏览器源只传输音频，两者互不干扰。"}})))
}
