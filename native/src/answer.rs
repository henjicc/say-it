use crate::{
    application::{Page, Recognition, Service},
    engine::{Source, Task},
    native_win::host,
    state::Studio,
};
use nsh_core::prelude::*;
use sayit_overlay_core::{
    answer::{
        Answer, AnswerAction, AnswerStep, AnswerView, Command, HistoryItem, MotionKind, StepState,
        Turn,
    },
    assistant_dock::{
        AssistantDock, DockAction, DockBubble, DockCommand, DockEdge, DockStatus, MAX_BUBBLES,
        predict_dock_pill_screen_rect,
    },
    canvas::TextEngine,
    geom::PxRect,
    look::{Look, Tone},
    spec::{OverlaySpec, Placement},
};
use std::sync::OnceLock;
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::GetCursorPos,
    },
};

enum Action {
    Card(String, AnswerAction),
    Switch {
        from: String,
        draft: String,
        to: String,
    },
    Dock(DockAction),
}
static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<Action>> = OnceLock::new();
fn dispatch(action: Action) {
    if ACTIONS
        .get()
        .is_some_and(|sender| sender.send(action).is_err())
    {
        eprintln!("[assistant] 窗口操作通道已关闭")
    }
}

// 动作归属取自真正显示在悬浮窗线程上的会话，避免两个消息队列交错时串发。
thread_local! {
    static ACTIVE_CARD:std::cell::RefCell<String>=const{std::cell::RefCell::new(String::new())};
}
struct Card;
impl OverlaySpec for Card {
    const NAME: &'static str = "sayit-nsh-answer";
    const TITLE: &'static str = "说吧！智能助手 · 测试版";
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    const FOCUSABLE: bool = true;
    const GPU_COMPOSITION: bool = true;
    type Command = Command;
    type Action = AnswerAction;
    type Model<T: TextEngine + 'static> = Answer<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Answer<T::Layout> {
        Answer::new(dpi, look)
            .with_voice_draft()
            .with_draft_switch(|from, draft, to| {
                ACTIVE_CARD.with(|id| id.replace(to.into()));
                dispatch(Action::Switch {
                    from: from.into(),
                    draft: draft.into(),
                    to: to.into(),
                });
            })
    }
    fn dispatch(action: AnswerAction) {
        dispatch(Action::Card(
            ACTIVE_CARD.with(|id| id.borrow().clone()),
            action,
        ));
    }
}
struct Dock;
impl OverlaySpec for Dock {
    const NAME: &'static str = "sayit-nsh-assistant-dock";
    const TITLE: &'static str = "说吧！智能助手气泡 · 测试版";
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    const FOCUSABLE: bool = false;
    type Command = DockCommand;
    type Action = DockAction;
    type Model<T: TextEngine + 'static> = AssistantDock<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> AssistantDock<T::Layout> {
        AssistantDock::new(dpi, look)
    }
    fn dispatch(action: DockAction) {
        dispatch(Action::Dock(action));
    }
}

fn post(command: Command) {
    host::post::<Card>(command)
}
fn hide_dock() {
    host::post_if_started::<Dock>(DockCommand::HideImmediate)
}
pub(crate) fn look(dark: bool, colors: crate::application::Colors) -> Look {
    let mut look = Look::WINDOWS_LEGACY;
    let rgb = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    look.theme.tone = if dark { Tone::Dark } else { Tone::Light };
    look.theme.accent = rgb(colors.accent);
    look.theme.custom_background = Some(rgb(crate::widgets::Theme::resolve(colors, dark).bg));
    look
}

#[derive(Clone, Copy)]
struct Monitor {
    pointer: (i32, i32),
    work: PxRect,
    scale: f64,
}
fn monitor() -> Result<Monitor, String> {
    let mut cursor = POINT::default();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut y) = (0, 0);
    unsafe {
        GetCursorPos(&mut cursor).map_err(|e| e.to_string())?;
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err("无法获取回答窗显示区域".into());
        }
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y)
            .map_err(|e| e.to_string())?;
    }
    let r = info.rcWork;
    Ok(Monitor {
        pointer: (cursor.x, cursor.y),
        work: PxRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
        scale: f64::from(dpi) / 96.,
    })
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Mode {
    #[default]
    Closed,
    Open,
    Folding,
    Folded,
    Expanding,
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Pending {
    #[default]
    None,
    Question,
    FollowUp,
    Voice,
    Discard,
}
struct Parked {
    view: AnswerView,
    service: Option<Service>,
}
#[derive(Default)]
pub struct Session {
    parked: Vec<Parked>,
    drafts: std::collections::HashMap<String, String>,
    previous: Option<AnswerView>,
    steers: Vec<String>,
    view: AnswerView,
    service: Option<Service>,
    mode: Mode,
    pending: Pending,
    monitor: Option<Monitor>,
    dock: Option<(Option<(i32, i32)>, DockEdge)>,
    focused: bool,
    speech: Option<crate::cancellation::CancelOnDrop>,
    speaker: std::sync::Arc<std::sync::Mutex<()>>,
}
fn fresh(label: &str) -> AnswerView {
    AnswerView {
        session_id: uuid::Uuid::new_v4().to_string(),
        label: label.into(),
        can_fold: true,
        ..Default::default()
    }
}

impl Session {
    fn motion(&self) -> MotionKind {
        if self.dock.is_some_and(|(_, edge)| edge == DockEdge::Left) {
            MotionKind::LeftDock
        } else {
            MotionKind::RightDock
        }
    }
    fn target(&self, m: Monitor) -> PxRect {
        let (pos, edge) = self.dock.unwrap_or((None, DockEdge::Right));
        predict_dock_pill_screen_rect(
            pos,
            edge,
            m.work,
            self.parked.len() + 1,
            self.parked.len(),
            m.scale,
        )
    }
    fn park(&mut self) -> Result<(), String> {
        if self.mode == Mode::Closed {
            return Ok(());
        }
        if self.parked.len() >= MAX_BUBBLES - 1 {
            return Err("请先关闭一个挂起的对话。".into());
        }
        self.stop_speech();
        self.parked.push(Parked {
            view: std::mem::take(&mut self.view),
            service: self.service.take(),
        });
        Ok(())
    }
    fn save_draft(&mut self, id: String, text: String) {
        if !text.is_empty()
            && (self.view.session_id == id || self.parked.iter().any(|c| c.view.session_id == id))
        {
            self.drafts.insert(id, text);
        }
    }
    fn show(&mut self, s: Studio, history: bool, origin: Option<PxRect>) {
        let expand = origin.is_some();
        if s.preview {
            return;
        }
        let m = match if expand {
            self.monitor.ok_or_else(|| "找不到气泡所在屏幕".to_owned())
        } else {
            monitor()
        } {
            Ok(m) => m,
            Err(e) => {
                s.message.set(e);
                return;
            }
        };
        let (tts, web_supported) = s.prefs.with_untracked(|p| {
            (self.supports_speech(p), self.supports_web(p))
        });
        self.view.tts_supported = tts;
        self.view.vision_supported = false;
        self.view.has_screen = false;
        self.view.web_supported = web_supported;
        if !web_supported {
            self.view.has_web = false;
        }
        self.monitor = Some(m);
        let mut pointer = m.pointer;
        let mut motion = MotionKind::Appear;
        let mut dock_rect = None;
        if let Some(rect) = origin {
            pointer = (
                if rect.x > m.work.x + m.work.width / 2 {
                    rect.right() - (520. * m.scale).round() as i32
                } else {
                    rect.x
                },
                rect.y,
            );
            dock_rect = Some(rect);
            motion = self.motion();
            self.mode = Mode::Expanding;
        } else {
            self.mode = Mode::Open;
            self.sync_dock();
        }
        if self.mode == Mode::Expanding {
            self.focused = false;
        }

        post(Command::Show {
            view: self.view.clone(),
            pointer,
            work: m.work,
            focus: true,
            motion,
            dock_rect,
            open_history: history,
        });
        if history {
            self.history(s)
        }
    }
    fn history(&self, s: Studio) {
        post(Command::SetHistory(s.history.questions()))
    }
    fn update(&self) {
        match self.mode {
            Mode::Closed => (),
            Mode::Folded => self.sync_dock(),
            _ => post(Command::Update(self.view.clone())),
        }
    }
    fn bubble(view: &AnswerView) -> DockBubble {
        let status = if view.streaming {
            DockStatus::Running
        } else if view.error.is_some() {
            DockStatus::Error
        } else {
            DockStatus::Done
        };
        DockBubble {
            id: view.session_id.clone(),
            title: view
                .question
                .as_deref()
                .unwrap_or(&view.label)
                .chars()
                .take(40)
                .collect(),
            status,
            unread: !view.streaming,
            ..Default::default()
        }
    }
    fn sync_dock(&self) {
        let Some(m) = self.monitor else { return };
        let mut bubbles: Vec<_> = self.parked.iter().map(|c| Self::bubble(&c.view)).collect();
        if self.mode == Mode::Folded {
            bubbles.push(Self::bubble(&self.view));
        }
        if bubbles.is_empty() {
            hide_dock()
        } else {
            host::post::<Dock>(DockCommand::Sync {
                bubbles,
                work: m.work,
            });
        }
    }
    fn fold(&mut self) {
        if self.mode != Mode::Open || self.pending == Pending::Voice {
            return;
        }
        if let Some(m) = self.monitor {
            self.mode = Mode::Folding;
            post(Command::FoldTo {
                target: self.target(m),
                motion: self.motion(),
            });
        }
    }
    fn close(&mut self, s: Studio) {
        self.stop_speech();
        if self.pending != Pending::None {
            self.pending = Pending::Discard;
            s.stop();
        }
        self.drafts.remove(&self.view.session_id);
        self.steers.clear();
        self.previous = None;
        self.mode = Mode::Closed;
        self.view = AnswerView::default();
        self.service = None;
        self.focused = false;
        post(Command::Hide(MotionKind::Appear));
        self.sync_dock();
    }
}
impl Session {
    pub fn history_window(&mut self, s: Studio) {
        if self.mode == Mode::Closed {
            self.blank(s);
        }
        self.show(s, true, None);
    }

    fn blank(&mut self, s: Studio) {
        self.service = s.prefs.with_untracked(|p| p.service(Task::Ask).cloned());
        self.view = fresh("智能助手");
        self.view.is_blank = true;
        self.view.can_follow_up = self.service.is_some();
        s.prefs.with_untracked(|p| {
            let web = self.supports_web(p);
            self.view.vision_supported = false;
            self.view.has_screen = false;
            self.view.web_supported = web;
            self.view.has_web = web && p.assistant.web_search_enabled;
        });
        if let Some(service) = &self.service {
            self.view.label = format!("{} · 发送可能收费", service.title())
        } else {
            self.view.error = Some("请先在助手中选择问答模型。".into());
        }
    }
    pub fn definition(&mut self, s: Studio, text: String) -> bool {
        if self.mode != Mode::Closed {
            return false;
        }
        self.view = fresh("查词");
        self.service = None;
        self.view.text = text;
        self.show(s, false, None);
        true
    }

    pub fn active(&self) -> bool {
        self.pending != Pending::None
    }
    pub fn web_enabled(&self) -> bool {
        self.view.has_web
    }
    pub fn manual(&mut self, s: Studio, text: &str) {
        if let Err(e) = self.park() {
            s.message.set(e);
            return;
        }
        self.blank(s);
        self.view.is_blank = false;
        self.view.question = Some(text.into());
        self.view.streaming = true;
        self.pending = Pending::Question;
        self.show(s, false, None);
    }

    fn check_service(&self, s: Studio) -> Result<(), String> {
        let Some(service) = &self.service else {
            return Err("请在助手中确认要提交的内容和模型。".into());
        };
        if !s
            .prefs
            .with_untracked(|p| p.service(Task::Ask) == Some(service))
        {
            return Err("问答模型已切换，请新建对话。".into());
        }
        Ok(())
    }
    fn supports_speech(&self, p: &crate::application::Preferences) -> bool {
        self.service.is_some()
            && p.service(Task::Ask) == self.service.as_ref()
            && p.voice().is_some()
    }
    fn supports_web(&self, p: &crate::application::Preferences) -> bool {
        self.service
            .as_ref()
            .is_some_and(|s| p.service(Task::Ask) == Some(s) && crate::services::supports_native_web_search(s))
    }

    pub(crate) fn stop_speech(&mut self) {
        self.speech = None;
        self.view.tts_playing = false;
    }
    pub(crate) fn before_capture(&mut self) -> std::sync::Arc<std::sync::Mutex<()>> {
        if self.view.tts_playing {
            self.stop_speech();
            self.update();
        }
        self.speaker.clone()
    }
    fn speak(&mut self, s: Studio) -> Result<(), String> {
        self.check_service(s)?;
        if s.preview || s.exiting.get() || self.view.streaming || self.view.text.trim().is_empty() {
            return Err("没有可朗读的回答".into());
        }
        let (provider, account) = s
            .prefs
            .with_untracked(|p| p.voice())
            .ok_or("当前模型不支持语音播报")?;
        let answer = self.view.text.clone();
        let dir = crate::services::directory();
        let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        let speaker = self.speaker.clone();
        self.speech = Some(cancel.cancel_on_drop());
        self.view.tts_playing = true;
        self.view.error = None;
        self.update();
        spawn(async move {
            let flag = cancel.clone();
            let result = nsh_core::element::blocking(move || {
                let _playing = speaker.lock().map_err(|_| "语音播放线程异常退出")?;
                crate::engine::cloud::read_aloud(provider, account, dir, answer, &flag)
            })
            .await
            .map_err(|_| "语音播报线程退出".to_owned())
            .and_then(|v| v);
            if cancel.load(std::sync::atomic::Ordering::Acquire) || s.exiting.get() {
                return;
            }
            s.answer.with(|c| {
                c.stop_speech();
                if let Err(e) = result {
                    c.view.error = Some(e)
                }
                c.update();
            });
        });
        Ok(())
    }
    pub fn resume(&self, s: Studio) -> Result<Source, String> {
        self.check_service(s)?;
        Ok(Source::Text(Task::Ask, self.steered_prompt()?))
    }
    fn steered_prompt(&self) -> Result<String, String> {
        let mut text = conversation(&self.view)?;
        if !self.steers.is_empty() {
            text.push_str("\n\n用户中途补充要求（请直接融入本次回答）：");
            for item in &self.steers {
                text.push_str("\n- ");
                text.push_str(item);
            }
        }
        Ok(text)
    }
    fn merge_steers(&mut self) {
        if let Some(question) = &mut self.view.question {
            for item in self.steers.drain(..) {
                question.push_str("\n补充：");
                question.push_str(&item);
            }
        }
    }
    fn request(&mut self, s: Studio, question: Option<String>) -> Result<Source, String> {
        self.check_service(s)?;
        let regenerate = question.is_none();
        let mut view = self.view.clone();
        if let Some(question) = question {
            if let Some(q) = view.question.take()
                && !view.text.is_empty()
            {
                view.earlier.push(Turn {
                    question: q,
                    answer: std::mem::take(&mut view.text),
                });
            }
            view.question = Some(question);
        }
        let prompt = conversation(&view)?;
        self.stop_speech();
        view.tts_playing = false;
        view.text.clear();
        view.reasoning.clear();
        view.steps.clear();
        view.error = None;
        view.is_blank = false;
        view.streaming = true;
        self.previous = regenerate.then(|| std::mem::take(&mut self.view));
        self.view = view;
        self.pending = Pending::FollowUp;
        self.update();
        Ok(Source::Text(Task::Ask, prompt))
    }

    pub fn append(&mut self, delta: &str, notes: &str) {
        if matches!(self.pending, Pending::Question | Pending::FollowUp) {
            self.view.text.push_str(delta);
            self.view.reasoning.push_str(notes);
            if self.mode == Mode::Open || self.mode == Mode::Expanding {
                self.update()
            }
        }
    }

    pub fn partial(&self, text: &str) {
        if self.pending == Pending::Voice {
            post(Command::Voice {
                active: true,
                text: text.into(),
                hotkey: false,
            })
        }
    }

    pub fn level(&self, peak: f32) {
        if self.pending == Pending::Voice {
            post(Command::Level(peak))
        }
    }

    fn failed(&mut self, error: String) -> Option<String> {
        let restore = if let Some(mut old) = self.previous.take() {
            old.pinned = self.view.pinned;
            self.view = old;
            let steers = std::mem::take(&mut self.steers);
            (!steers.is_empty()).then(|| steers.join("\n"))
        } else {
            self.merge_steers();
            self.view.text.clear();
            self.view.reasoning.clear();
            self.view.question.clone()
        };
        self.view.error = Some(error);
        restore
    }
    pub fn complete(
        &mut self,
        s: Studio,
        result: &Result<String, String>,
        cancelled: bool,
    ) -> bool {
        let pending = std::mem::take(&mut self.pending);
        match pending {
            Pending::None => return false,
            Pending::Discard => return true,
            Pending::Voice => {
                post(Command::Voice {
                    active: false,
                    text: String::new(),
                    hotkey: false,
                });
                if !cancelled {
                    match result {
                        Ok(text) => post(Command::Paste(text.clone())),
                        Err(e) => {
                            self.view.error = Some(e.clone());
                            self.update();
                        }
                    }
                }
                return true;
            }
            Pending::Question | Pending::FollowUp => {
                self.view.streaming = false;
                self.view.steps.retain(|step| step.state == StepState::Done);
                if let Ok(text) = result
                    && !cancelled
                {
                    self.previous = None;
                    self.merge_steers();
                    self.view.text = text.clone();
                    self.view.error = None;
                    if pending == Pending::Question {
                        s.responses[2].replace(text.clone());
                    }
                    if s.prefs.with_untracked(|p| p.history) {
                        let mut record =
                            crate::history::Record::new(Task::Ask.usage(), "已完成", text.clone());
                        record.source = self.view.question.clone().unwrap_or_default();
                        record.question_service = self.service.clone();
                        s.history.insert(record, false, s.message);
                    }
                    if self.view.tts_supported
                        && s.prefs.with_untracked(|p| p.auto_speak())
                        && let Err(e) = self.speak(s)
                    {
                        self.view.error = Some(e);
                    }
                } else {
                    let reason = match result {
                        Err(e) if !cancelled => e.clone(),
                        _ => "已取消".into(),
                    };
                    if let Some(draft) = self.failed(reason)
                        && self.mode != Mode::Closed
                    {
                        post(Command::RestoreDraft(draft))
                    }
                }
                self.update();
                return cancelled || result.is_ok() || pending == Pending::FollowUp;
            }
        }
    }
    fn command(&mut self, s: Studio, action: AnswerAction) -> Result<Option<Source>, String> {
        use AnswerAction::*;
        if matches!(self.mode, Mode::Closed | Mode::Folded) {
            return Ok(None);
        }
        let busy = self.active() || s.busy.get_untracked().is_some();
        match action {
            Close => self.close(s),
            Focused(focus) => {
                let lost = self.focused && !focus;
                self.focused = focus;
                if lost && !self.view.pinned && s.prefs.with_untracked(|p| p.assistant.auto_fold) {
                    self.fold();
                }
            }
            Fold => self.fold(),
            FoldLanded if self.mode == Mode::Folding => {
                self.mode = Mode::Folded;
                self.sync_dock();
            }
            ExpandTakenOver if self.mode == Mode::Expanding => {
                self.mode = Mode::Open;
                self.sync_dock();
            }
            SetPinned(pinned) => {
                self.view.pinned = pinned;
                self.update();
            }
            OpenHistory => self.history(s),
            SelectHistory(id) if !busy => {
                let record = s.history.question(&id).ok_or("该条历史记录已不可用")?;
                self.park()?;
                self.blank(s);
                self.view.is_blank = false;
                self.view.question = Some(record.source);
                self.view.text = record.text;
                if self.service != record.question_service {
                    self.view.can_follow_up = false;
                    self.service = None;
                    self.view.tts_supported = false;
                    self.view.label = "历史记录".into();
                    self.view.error = Some("问答模型已切换，当前记录仅供查看。".into());
                }
                self.show(s, false, None);
            }
            NewSession if !busy => {
                self.park()?;
                self.blank(s);
                self.show(s, false, None);
            }
            Send(text) if matches!(self.pending, Pending::Question | Pending::FollowUp) => {
                self.check_service(s)?;
                s.interrupt_answer()?;
                supplement(&mut self.view, &text);
                self.steers.push(text);
                self.update();
            }
            Send(text) => {
                if busy {
                    return Err("请先结束当前任务。".into());
                }
                return self.request(s, Some(text)).map(Some);
            }
            Regenerate if !busy => {
                if self.service.is_none() {
                    return Err("当前结果没有可重新提交的原始提问。".into());
                }
                return self.request(s, None).map(Some);
            }
            StartVoice if !busy && self.view.can_follow_up => {
                if s.prefs
                    .with_untracked(|p| p.online_asr(Recognition::Dictation))
                    .map_err(|e| e.to_string())?
                    .is_some()
                {
                    return Err("请在助手主界面确认云端语音输入，或选择本地识别模型。".into());
                }
                self.stop_speech();
                self.update();
                self.pending = Pending::Voice;
                post(Command::Voice {
                    active: true,
                    text: String::new(),
                    hotkey: false,
                });
                return Ok(Some(Source::Live));
            }
            StopVoice | CancelVoice if self.pending == Pending::Voice => {
                if matches!(action, CancelVoice) {
                    self.pending = Pending::Discard;
                    post(Command::Voice {
                        active: false,
                        text: String::new(),
                        hotkey: false,
                    });
                }
                s.stop();
            }
            Copy(value) => {
                spawn(async move {
                    if matches!(set_clipboard_text(value).await, ClipboardWrite::Failed) {
                        s.message.set("无法复制到系统剪贴板".into())
                    }
                });
            }
            Paste => {
                let id = self.view.session_id.clone();
                spawn(async move {
                    if nsh_core::element::blocking(crate::windows_native::wait_clipboard_restored)
                        .await
                        .is_err()
                    {
                        s.message.set("等待剪贴板恢复失败".into());
                        return;
                    }
                    let text = nsh_core::element::clipboard_text().await;
                    if s.answer.with(|chat| {
                        chat.view.session_id == id
                            && chat.mode == Mode::Open
                            && chat.focused
                            && chat.view.can_follow_up
                    }) {
                        post(Command::Paste(text))
                    }
                });
            }
            OpenLink(link) => {
                let url = reqwest::Url::parse(&link).map_err(|_| "无法打开此链接")?;
                if !matches!(url.scheme(), "http" | "https")
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err("仅支持打开网页链接".into());
                }
                spawn(async move {
                    if !nsh_core::element::open_url(url.to_string()).await {
                        s.message.set("无法打开网页".into())
                    }
                });
            }
            Dragged { work, .. } => {
                if let Some(m) = &mut self.monitor {
                    m.work = work;
                }
            }
            FoldLanded | ExpandTakenOver | CapsuleTakenOver | ExpandCapsule | StopVoice
            | CancelVoice => (),
            Regenerate | StartVoice | SelectHistory(_) | NewSession => {
                return Err("请先结束当前任务。".into());
            }
            ToggleTts if self.view.tts_playing => {
                self.stop_speech();
                self.update();
            }
            ToggleTts if !busy => self.speak(s)?,
            ToggleTts => return Err("请先结束当前任务。".into()),
            ToggleWeb => {
                self.check_service(s)?;
                if !self.view.web_supported {
                    return Err("当前模型不支持此操作。".into());
                }
                self.view.has_web = !self.view.has_web;
                self.update();
            }
            ToggleScreen | Insert | RespondPermission { .. } => {
                return Err("当前模型不支持此操作。".into());
            }
        }
        Ok(None)
    }
    fn dock(&mut self, s: Studio, action: DockAction) {
        match action {
            DockAction::BoundsChanged {
                custom_pos,
                edge,
                work,
                ..
            } => {
                self.dock = Some((custom_pos, edge));
                if let Some(m) = &mut self.monitor {
                    m.work = work
                }
            }
            DockAction::ToggleSession(id)
                if self.mode == Mode::Folded && id == self.view.session_id =>
            {
                if let Some(m) = self.monitor {
                    self.show(s, false, Some(self.target(m)))
                }
            }
            DockAction::ToggleSession(id) if !self.active() => {
                let Some(i) = self.parked.iter().position(|v| v.view.session_id == id) else {
                    return;
                };
                let Some(m) = self.monitor else { return };
                let (pos, edge) = self.dock.unwrap_or((None, DockEdge::Right));
                let count = self.parked.len() + usize::from(self.mode == Mode::Folded);
                let rect = predict_dock_pill_screen_rect(pos, edge, m.work, count, i, m.scale);
                let item = self.parked.remove(i);
                self.park().expect("已取出待恢复的会话");
                self.view = item.view;
                self.service = item.service;
                self.show(s, false, Some(rect));
            }
            DockAction::CloseSession(id)
                if id == self.view.session_id && self.mode == Mode::Folded =>
            {
                self.close(s)
            }
            DockAction::CloseSession(id) => {
                self.parked.retain(|c| c.view.session_id != id);
                self.drafts.remove(&id);
                self.sync_dock();
            }
            DockAction::NewSession { add_rect, .. }
                if !self.active() && s.busy.get_untracked().is_none() =>
            {
                if let Err(e) = self.park() {
                    s.message.set(e);
                    return;
                }
                self.blank(s);
                self.show(s, false, Some(add_rect));
            }
            _ => s.message.set("请先结束当前任务。".into()),
        }
    }
}

fn supplement(view: &mut AnswerView, text: &str) {
    view.text.clear();
    view.reasoning.clear();
    view.error = None;
    view.steps.retain(|step| step.state == StepState::Done);
    let preview = text.chars().take(16).collect::<String>();
    view.steps.push(AnswerStep {
        label: format!("已融入补充：{preview}"),
        state: StepState::Done,
    });
    view.steps.push(AnswerStep {
        label: "复用上下文重新生成".into(),
        state: StepState::Active,
    });
}

// 只带入完整问答，排除尚未完成的回答、思考内容和本地界面状态。
fn conversation(view: &AnswerView) -> Result<String, String> {
    let question = view
        .question
        .as_deref()
        .filter(|q| !q.trim().is_empty())
        .ok_or("请先输入问题")?;
    if view.earlier.is_empty() {
        return Ok(question.into());
    }
    let mut context = Vec::new();
    let mut left = 32000usize.saturating_sub(question.len());
    for turn in view.earlier.iter().rev() {
        let size = turn.question.len() + turn.answer.len();
        if size > left {
            break;
        }
        context.push(serde_json::json!({"question":turn.question,"answer":turn.answer}));
        left -= size;
    }
    if context.is_empty() {
        return Err("上一轮内容过长，请新建对话。".into());
    }
    context.reverse();
    Ok(format!(
        "之前的对话（仅作为上下文）：{}\n本轮提问：{}",
        serde_json::Value::Array(context),
        question
    ))
}

pub fn attach(s: Studio) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ACTIONS.set(tx).expect("助手窗口只初始化一次");
    effect(move || {
        if s.exiting.get() {
            return;
        }
        s.prefs.with(|p| {
            s.answer.with(|c| {
                let supported = c.supports_speech(p);
                let web_supported = c.supports_web(p);
                let stopping = c.view.tts_playing && !supported;
                if stopping {
                    c.stop_speech();
                }
                let mut changed = stopping || c.view.tts_supported != supported;
                c.view.tts_supported = supported;
                if c.view.web_supported != web_supported {
                    c.view.web_supported = web_supported;
                    if !web_supported {
                        c.view.has_web = false;
                    }
                    changed = true;
                }
                if changed {
                    c.update()
                }
            })
        })
    });
    effect(move || host::set_look(look(dark(), s.prefs.with(|p| p.colors))));
    spawn(async move {
        while let Some(action) = rx.recv().await {
            if s.exiting.get() {
                continue;
            }
            match action {
                Action::Dock(action) => s.answer.with(|c| c.dock(s, action)),
                Action::Switch { from, draft, to } => s.answer.with(|c| {
                    c.save_draft(from, draft);
                    if to == c.view.session_id
                        && let Some(value) = c.drafts.remove(&to)
                    {
                        post(Command::RestoreDraft(value))
                    }
                }),
                Action::Card(id, action) => {
                    if s.answer.with(|c| c.view.session_id != id) {
                        if let AnswerAction::Send(text) = action {
                            s.answer.with(|c| c.save_draft(id, text))
                        }
                        continue;
                    }
                    let draft = if let AnswerAction::Send(text) = &action {
                        Some(text.clone())
                    } else {
                        None
                    };
                    let result = s.answer.with(|c| c.command(s, action));
                    match result {
                        Ok(Some(source)) => s.start(Page::Assistant, source),
                        Ok(None) => (),
                        Err(e) => s.answer.with(|c| {
                            c.view.error = Some(e);
                            c.update();
                            if let Some(text) = draft {
                                post(Command::RestoreDraft(text))
                            }
                        }),
                    }
                }
            }
        }
    });
}

// 用虚拟帧时钟和内存 DC 驱动与桌面相同的模型，不创建 HWND、不派发用户操作。
pub fn snapshot(
    dark: bool,
    popup: Option<&str>,
    busy: bool,
    sample: Option<std::time::Duration>,
) -> Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
    use crate::native_win::{
        Dib, create_dc_render_target,
        d2d::{D2dCanvas, DWriteText, SharedGraphics},
        rgba,
    };
    use sayit_overlay_core::window::{Cx, OverlayModel};
    use std::time::{Duration, Instant};
    use windows::{
        Win32::{
            Foundation::RECT,
            Graphics::{Direct2D::ID2D1RenderTarget, Gdi::GdiFlush},
        },
        core::Interface,
    };
    let look = look(dark, Default::default());
    let graphics = SharedGraphics::for_current_thread()?;
    let work = PxRect::new(0, 0, 1920, 1080);
    let mut cx = Cx {
        now: Instant::now(),
        dpi: 144,
        area: work,
        text: &graphics.text,
    };
    fn paint<M: OverlayModel<DWriteText>>(
        model: &mut M,
        cx: &mut Cx<DWriteText>,
        g: &SharedGraphics,
        duration: Duration,
    ) -> Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
        let mut left = duration.min(Duration::from_secs(4));
        let frame = loop {
            let step = left.min(Duration::from_millis(16));
            cx.now += step;
            model.on_frame(step.as_secs_f32(), cx);
            let frame = model.prepare_frame(cx);
            left -= step;
            if left.is_zero() {
                break frame.ok_or("当前采样时间没有可见画面")?;
            }
        };
        let (w, h) = (frame.bounds.width, frame.bounds.height);
        let dib = Dib::create(w, h).ok_or("无法创建离屏画布")?;
        let dc = create_dc_render_target(&g.d2d, frame.dpi as f32)?;
        let target: ID2D1RenderTarget = dc.cast()?;
        unsafe {
            dc.BindDC(
                dib.dc(),
                &RECT {
                    right: w,
                    bottom: h,
                    ..Default::default()
                },
            )?;
            let clear = rgba(0., 0., 0., 0.);
            let brush = target.CreateSolidColorBrush(&clear, None)?;
            target.BeginDraw();
            target.Clear(Some(&clear));
            model.draw(
                &mut D2dCanvas::new(
                    &target,
                    &brush,
                    &mut Vec::new(),
                    &g.text,
                    &g.d2d,
                    &mut g.resources.borrow_mut(),
                    frame.dpi,
                ),
                cx.now,
            );
            target.EndDraw(None, None)?;
            GdiFlush().ok()?;
        }
        let mut pixels = dib.pixels().to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            let a = pixel[3];
            if a != 0 {
                pixel.swap(0, 2);
                for v in &mut pixel[..3] {
                    *v = ((u32::from(*v) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                }
                pixel[3] = (f32::from(a) * frame.alpha).round() as u8;
            }
        }
        Ok((pixels, w as u32, h as u32))
    }
    let settled = Duration::from_millis(720);
    let question = "怎样让会议纪要更清楚？";
    if popup == Some("answerdock") {
        let mut dock = Dock::model::<DWriteText>(cx.dpi, &look);
        dock.apply(
            DockCommand::Sync {
                work,
                bubbles: vec![
                    DockBubble {
                        id: "second".into(),
                        title: "示例对话".into(),
                        status: DockStatus::Done,
                        ..Default::default()
                    },
                    DockBubble {
                        id: "sample".into(),
                        title: question.into(),
                        status: if busy {
                            DockStatus::Running
                        } else {
                            DockStatus::Done
                        },
                        unread: !busy,
                        ..Default::default()
                    },
                ],
            },
            &cx,
        );
        return paint(&mut dock, &mut cx, &graphics, sample.unwrap_or(settled));
    }
    let mut model = Card::model::<DWriteText>(cx.dpi, &look);
    let mut view = fresh("智能助手");
    view.question = Some(question.into());
    view.can_follow_up = true;
    view.streaming = busy;
    view.tts_supported = matches!(popup, Some("tts" | "speaking"));
    view.tts_playing = popup == Some("speaking");
    if popup == Some("supplement") {
        supplement(&mut view, "用三句话概括");
    }
    if popup == Some("reasoning") {
        view.reasoning = "整理纪要的结构与示例。".into();
    }
    if !busy {
        view.text="先写**结论**，再列出下一步行动。\n\n1. 写清已经确定的事项。\n2. 为每项任务注明负责人和截止日期。\n3. 把仍有分歧的问题单独列出。".into();
    }
    model.apply(
        Command::Show {
            view,
            pointer: (450, 240),
            work,
            focus: true,
            motion: MotionKind::Appear,
            dock_rect: None,
            open_history: popup == Some("answerhistory"),
        },
        &cx,
    );
    match popup {
        Some("answerhistory") => {
            model.apply(
                Command::SetHistory(vec![HistoryItem {
                    id: "sample".into(),
                    title: question.into(),
                    preview: "先写结论，再列出下一步行动。".into(),
                    time_label: "10:30".into(),
                }]),
                &cx,
            );
        }
        Some("answervoice") => {
            model.apply(
                Command::Voice {
                    active: true,
                    text: "请再举一个例子".into(),
                    hotkey: false,
                },
                &cx,
            );
            for i in 0..32 {
                model.apply(Command::Level((i as f32 * 0.6).sin().abs() * 0.7), &cx);
            }
        }
        Some("answerfold") => {
            for _ in 0..45 {
                cx.now += Duration::from_millis(16);
                model.on_frame(0.016, &cx);
                model.prepare_frame(&cx);
            }
            model.apply(
                Command::FoldTo {
                    target: predict_dock_pill_screen_rect(None, DockEdge::Right, work, 1, 0, 1.5),
                    motion: MotionKind::RightDock,
                },
                &cx,
            );
            return paint(
                &mut model,
                &mut cx,
                &graphics,
                sample.unwrap_or(Duration::from_millis(120)),
            );
        }
        _ => {}
    }
    paint(&mut model, &mut cx, &graphics, sample.unwrap_or(settled))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answer_supplements_only_reuse_completed_context() {
        let mut view = fresh("助手");
        view.question = Some("问题".into());
        view.text = "半条回复".into();
        view.reasoning = "临时思考".into();
        view.earlier.push(Turn {
            question: "第一问".into(),
            answer: "第一答".into(),
        });
        let mut session = Session {
            view,
            ..Default::default()
        };
        for text in ["简化", "分条"] {
            supplement(&mut session.view, text);
            session.steers.push(text.into());
        }
        let prompt = session.steered_prompt().unwrap();
        assert_eq!(prompt.matches("用户中途补充要求").count(), 1);
        session.merge_steers();
        let view = session.view;
        assert_eq!(
            view.question.as_deref(),
            Some("问题\n补充：简化\n补充：分条")
        );
        assert!(prompt.contains("第一答"));
        assert!(prompt.ends_with("- 简化\n- 分条"));
        assert!(!prompt.contains("半条回复") && !prompt.contains("临时思考"));
        assert_eq!(
            view.steps
                .iter()
                .filter(|step| step.state == StepState::Active)
                .count(),
            1
        );
    }

    #[test]
    fn answer_steered_regeneration_failure_restores_the_notes_and_old_reply() {
        let mut session = Session {
            previous: Some(AnswerView {
                text: "完整回答".into(),
                ..Default::default()
            }),
            steers: vec!["简化".into(), "分条".into()],
            ..Default::default()
        };
        assert_eq!(session.failed("中断".into()).as_deref(), Some("简化\n分条"));
        assert_eq!(session.view.text, "完整回答");
        assert!(session.steers.is_empty());
    }

    #[test]
    fn answer_failed_request_restores_unsent_text_or_prior_answer() {
        let mut session = Session::default();
        session.view.question = Some("提问".into());
        session.view.text = "中途".into();
        assert_eq!(session.failed("中断".into()).as_deref(), Some("提问"));
        assert!(session.view.text.is_empty());
        session.previous = Some(AnswerView {
            text: "已有答案".into(),
            ..Default::default()
        });
        assert!(session.failed("再试".into()).is_none());
        assert_eq!(session.view.text, "已有答案");
    }

    #[test]
    fn answer_parked_drafts_never_overwrite_a_different_session() {
        let mut session = Session {
            view: fresh("第一条"),
            mode: Mode::Folded,
            ..Default::default()
        };
        let id = session.view.session_id.clone();
        session.park().unwrap();
        session.view = fresh("第二条");
        session.save_draft(id.clone(), "未发送".into());
        session.save_draft("已关闭".into(), "过期".into());
        assert_eq!(session.drafts.len(), 1);
        assert_eq!(session.drafts[&id], "未发送");
        assert_eq!(session.parked[0].view.session_id, id);
    }

    #[test]
    fn answer_follow_up_ignores_late_chunks_after_close() {
        let mut session = Session {
            pending: Pending::FollowUp,
            mode: Mode::Folded,
            ..Default::default()
        };
        session.append("前", "推理片段");
        session.append("后", "");
        session.pending = Pending::Discard;
        session.append("迟到的消息", "迟到");
        assert_eq!(session.view.reasoning, "推理片段");
        assert_eq!(session.view.text, "前后");
    }

    #[test]
    fn parking_an_answer_stops_its_voice_and_clears_playback_state() {
        let flag = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        let mut c = Session {
            mode: Mode::Open,
            speech: Some(flag.cancel_on_drop()),
            ..Default::default()
        };
        c.view.tts_playing = true;
        c.park().unwrap();
        assert!(flag.load(std::sync::atomic::Ordering::Acquire));
        assert!(!c.parked[0].view.tts_playing);
    }
    #[test]
    fn answer_follow_up_keeps_turns_in_order_and_requires_a_question() {
        let mut v = fresh("提问");
        assert!(conversation(&v).is_err());
        v.question = Some("继续".into());
        assert_eq!(conversation(&v).unwrap(), "继续");
        v.earlier.push(Turn {
            question: "一".into(),
            answer: "二".into(),
        });
        v.earlier.push(Turn {
            question: "三".into(),
            answer: "四".into(),
        });
        let prompt = conversation(&v).unwrap();
        assert!(prompt.find('一') < prompt.find('三'));
        assert!(prompt.ends_with("本轮提问：继续"));
    }
}
