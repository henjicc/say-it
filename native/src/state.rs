use crate::application::{Cue, Export, Layout, Page, Preferences};
use crate::engine::{Event as Update, Job, Source, Task};
use nsh_core::prelude::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Activity {
    Mic,
    File,
    Processing,
}

#[derive(Clone, PartialEq)]
struct Draft {
    text: String,
    original: String,
    track: Vec<Cue>,
}

#[derive(Clone, Copy)]
pub struct Document {
    pub text: Signal<String>,
    pub original: Signal<String>,
    track: Stored<Vec<Cue>>,
    previous: Signal<Option<Draft>>,
}

impl Document {
    fn new() -> Self {
        Self {
            text: signal(String::new()),
            original: signal(String::new()),
            track: stored(Vec::new()),
            previous: signal(None),
        }
    }

    // 只在任务真正产出第一段时接管编辑器。字幕时间轴必须跟着稿件一起切换。
    fn snapshot(self) -> Draft {
        Draft {
            text: self.text.get_untracked(),
            original: self.original.get_untracked(),
            track: self.track.replace(Vec::new()),
        }
    }
    pub fn replace(self, text: String) {
        let old = self.snapshot();
        if !old.text.is_empty() || !old.original.is_empty() {
            self.previous.set(Some(old))
        }
        self.original.set(text.clone());
        self.text.set(text);
    }
    pub fn has_previous(self) -> bool {
        self.previous.with(Option::is_some)
    }
    pub fn swap(self) {
        if let Some(draft) = self.previous.get_untracked() {
            self.previous.set(Some(self.snapshot()));
            self.text.set(draft.text);
            self.original.set(draft.original);
            self.track.replace(draft.track);
        }
    }
}

#[derive(Clone, Copy)]
pub struct Studio {
    pub page: Signal<Page>,
    pub layout: Signal<Layout>,
    pub width: Signal<f32>,
    pub prefs: Signal<Preferences>,
    pub tab: Signal<usize>,
    pub draft: Document,
    pub captions: Document,
    pub transcript: Document,
    pub assistant: Document,
    pub response: Document,
    pub preview: bool,
    pub live_caption: Signal<String>,
    pub partial: Signal<String>,
    pub status: Signal<String>,
    pub message: Signal<String>,
    pub busy: Signal<Option<(Page, Activity)>>,
    pub elapsed: Signal<u64>,
    pub peaks: Signal<[f32; 32]>,
    pub cues: Stored<Vec<Cue>>,
    pub history: Signal<Vec<(Page, String)>>,
    pub floating: Signal<bool>,
    pub orb: Signal<bool>,
    caption_media: Signal<Option<std::path::PathBuf>>,
    transcript_media: Signal<Option<std::path::PathBuf>>,
    pub modal: Signal<Option<(Page, usize)>>,
    pub trying: Signal<bool>,
    pub more: Signal<bool>,

    pub available: Signal<(bool, crate::engine::Model)>,
    pub exiting: Stored<bool>,
    pub global_key: Signal<bool>,
    #[cfg(windows)]
    pub held: Signal<Option<(u16, bool)>>,
    pub recording_key: Signal<Option<usize>>,

    tx: Stored<tokio::sync::mpsc::UnboundedSender<Update>>,
    stop: Stored<Arc<AtomicBool>>,
    cancel: Stored<Arc<crate::cancellation::CancellationFlag>>,
}

impl Studio {
    pub fn new(persist: bool) -> Self {
        let message = signal(String::new());
        let prefs = crate::settings::preferences(persist, message);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let s = Self {
            width: signal(1060.),
            layout: signal(Layout::default().resolve(
                1060.,
                prefs.with_untracked(|p| p.pro),
                is_desktop(),
            )),
            page: signal(Page::Dictation),
            prefs,
            tab: signal(0),
            draft: Document::new(),
            captions: Document::new(),
            transcript: Document::new(),
            assistant: Document::new(),
            response: Document::new(),
            preview: !persist,
            live_caption: signal(String::new()),
            partial: signal(String::new()),
            status: signal(String::new()),
            message,
            busy: signal(None),
            elapsed: signal(0),
            peaks: signal([0.; 32]),
            cues: stored(Vec::new()),
            history: signal(Vec::new()),
            floating: signal(false),
            orb: signal(false),
            caption_media: signal(None),
            transcript_media: signal(None),
            modal: signal(None),
            trying: signal(false),
            more: signal(false),

            exiting: stored(false),
            global_key: signal(false),
            #[cfg(windows)]
            held: signal(None),
            recording_key: signal(None),
            available: signal((false, crate::engine::Model::Missing)),

            tx: stored(tx),
            cancel: stored(Arc::default()),
            stop: stored(Arc::new(AtomicBool::new(false))),
        };
        effect(move || {
            let width = s.width.get();
            let preferred = s.prefs.with(|p| p.pro);
            s.layout.set(
                s.layout
                    .get_untracked()
                    .resolve(width, preferred, is_desktop()),
            );
        });
        effect(move || {
            set_color_scheme(match s.prefs.with(|p| p.theme) {
                1 => Appearance::Light,
                2 => Appearance::Dark,
                _ => Appearance::System,
            })
        });
        spawn(async move {
            while let Some(update) = rx.recv().await {
                s.receive(update)
            }
        });
        let models = computed(move || s.prefs.with(|p| p.models.clone()));
        effect(move || {
            let p = Preferences {
                models: models.get(),
                ..Default::default()
            };
            s.available.set((
                crate::engine::asr_available(&p),
                crate::engine::polish_available(&p),
            ));
        });
        #[cfg(windows)]
        effect(move || {
            if let Some((key, paired)) = s.held.get() {
                s.press(key, paired)
            }
        });
        cleanup(move || {
            s.stop.get().store(true, Ordering::Release);
            s.cancel.get().store(true, Ordering::Release)
        });
        s
    }

    pub fn go(self, page: Page) {
        self.modal.set(None);
        self.more.set(false);
        if self.page.get_untracked() != page {
            self.tab.set(0);
            self.trying.set(false);
        }
        self.page.set(page);
    }

    pub fn document(self, page: Page) -> Document {
        match page {
            Page::Captions => self.captions,
            Page::Transcript => self.transcript,
            Page::Assistant => self.response,
            _ => self.draft,
        }
    }

    pub fn assistant_input(self, text: String) {
        if self.assistant.text.with_untracked(|v| v != &text) {
            self.assistant.replace(text)
        }
        self.go(Page::Assistant);
        self.more.set(true);
    }

    pub fn start(self, page: Page, source: Source) {
        if self.busy.get_untracked().is_some() {
            self.message.set("请先结束当前任务".into());
            return;
        }
        let activity = match &source {
            Source::Text(_, s) if s.trim().is_empty() => {
                self.message.set("请先输入文本".into());
                return;
            }
            Source::Text(..) => Activity::Processing,
            Source::Microphone => Activity::Mic,
            Source::File(_) => Activity::File,
        };
        self.live_caption.set(String::new());
        if page == Page::Dictation {
            self.trying.set(true)
        }
        self.busy.set(Some((page, activity)));
        self.message.set(String::new());
        self.partial.set(String::new());
        self.status.set("准备中".into());
        self.elapsed.set(0);
        self.peaks.set([0.; 32]);
        let stop = Arc::new(AtomicBool::new(false));
        self.stop.replace(stop.clone());
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
        self.cancel.replace(cancel.clone());
        let job = Job {
            page,
            cancel,
            settings: self.prefs.get_untracked(),
            source,
            stop,
            tx: self.tx.get(),
        };
        let result = std::thread::Builder::new()
            .name("sayit-local".into())
            .spawn(move || {
                let result = job.run();
                let _ = job.tx.send(Update::Complete(result));
            });
        if let Err(e) = result {
            self.receive(Update::Complete(Err(e.to_string())))
        }
    }

    pub fn quit(self) {
        if self.busy.get_untracked().is_none() {
            nsh_core::element::desktop::quit();
            return;
        }
        self.exiting.replace(true);
        self.cancel.get().store(true, Ordering::Release);
        self.stop();
    }

    #[cfg(windows)]
    fn press(self, key: u16, paired: bool) {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let started = std::time::Instant::now();
        let delay = if paired { 260 } else { 15 };
        // 仅在已绑定的按键触发后确认该键的松开。任务完成时清空 held，结束对应的轮询。
        spawn(async move {
            let mut recording = self.busy.get_untracked() == Some((Page::Dictation, Activity::Mic));
            loop {
                if !recording
                    && (self.recording_key.get_untracked().is_some()
                        || self.busy.get_untracked().is_some())
                {
                    self.held.set(None);
                    break;
                }
                let down = unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
                if !down {
                    if recording
                        && self.busy.get_untracked() == Some((Page::Dictation, Activity::Mic))
                    {
                        self.stop()
                    } else if !recording && paired && self.busy.get_untracked().is_none() {
                        crate::toggle_dictation(self)
                    }
                    self.held.set(None);
                    break;
                }
                if !recording && started.elapsed().as_millis() >= delay {
                    crate::toggle_dictation(self);
                    recording = true;
                }
                timer(std::time::Duration::from_millis(8)).await;
            }
        });
    }

    pub fn stop(self) {
        if self
            .busy
            .get_untracked()
            .is_some_and(|v| v.1 == Activity::Processing)
        {
            self.cancel.get().store(true, Ordering::Release);
        }
        self.stop.get().store(true, Ordering::Release);
        self.status.set("正在结束".into());
    }

    fn receive(self, event: Update) {
        let Some((page, activity)) = self.busy.get_untracked() else {
            return;
        };
        let doc = self.document(page);
        match event {
            Update::Status(label) => self.status.set(label.into()),
            Update::Processing => {
                self.busy.set(Some((page, Activity::Processing)));
                self.status.set("正在本地处理".into())
            }
            Update::Level(peak, time) => {
                self.elapsed.set(time);
                self.peaks.update(|a| {
                    a.rotate_left(1);
                    a[31] = peak;
                });
            }
            Update::Partial(text) => {
                if page == Page::Captions {
                    self.live_caption.set(text.clone());
                }
                self.partial.set(text)
            }
            Update::Sentence(cue) => {
                self.partial.set(String::new());
                if self.cues.with(|v| v.is_empty()) {
                    doc.replace(String::new());
                }
                if page == Page::Captions {
                    self.live_caption.set(cue.text.clone());
                }
                doc.text.update(|text| {
                    if !text.is_empty() {
                        text.push(if page == Page::Dictation { ' ' } else { '\n' })
                    }
                    text.push_str(&cue.text);
                });
                self.cues.with(|v| v.push(cue));
            }
            Update::Complete(_) if self.exiting.get() => nsh_core::element::desktop::quit(),
            Update::Complete(result) => {
                self.live_caption.set(String::new());
                self.busy.set(None);
                #[cfg(windows)]
                self.held.set(None);
                self.status.set(String::new());
                self.partial.set(String::new());
                match result {
                    Ok(text) => {
                        if page == Page::Assistant {
                            doc.replace(text.clone())
                        } else {
                            doc.original.set(if page == Page::Dictation {
                                doc.text.get_untracked()
                            } else {
                                text.clone()
                            });
                            doc.text.set(text.clone());
                        }
                        if self.prefs.with_untracked(|p| p.history) {
                            self.history.update(|items| {
                                items.insert(0, (page, text));
                                items.truncate(100);
                            });
                        }
                    }
                    Err(e) => self.message.set(e),
                }
                if activity != Activity::Processing
                    && matches!(page, Page::Transcript | Page::Captions)
                    && self.cues.with(|v| !v.is_empty())
                {
                    doc.track.replace(self.cues.replace(Vec::new()));
                } else {
                    self.cues.with(|v| v.clear());
                }
            }
        }
    }

    pub fn transform(self, task: Task, source: Signal<String>) {
        if self.busy.get_untracked().is_some() {
            self.message.set("请先结束当前任务".into());
            return;
        }
        let text = source.get_untracked();
        if text.trim().is_empty() {
            self.message.set("请先输入文本".into());
            return;
        }
        self.assistant_input(text.clone());
        self.tab.set(task as usize);
        self.start(Page::Assistant, Source::Text(task, text));
    }

    pub fn media(self, page: Page) -> Signal<Option<std::path::PathBuf>> {
        if page == Page::Captions {
            self.caption_media
        } else {
            self.transcript_media
        }
    }

    pub fn clean_captions(self) {
        let prefs = self.prefs.get_untracked();
        let result = self.captions.text.with_untracked(|value| {
            value
                .lines()
                .map(|line| {
                    let text = prefs.process(line)?;
                    if text.trim().is_empty() || text.contains('\n') {
                        return Err("清理后有空行或多行，无法保留时间轴，请调整本地规则".to_owned());
                    }
                    Ok(text)
                })
                .collect::<Result<Vec<_>, String>>()
        });
        match result {
            Ok(lines) => self.captions.text.set(lines.join("\n")),
            Err(e) => self.message.set(e),
        }
    }

    pub fn import_captions(self) {
        use nsh_core::file_dialog::{FileFilter, OpenDialog};
        spawn(async move {
            let dialog = OpenDialog::files().filter(FileFilter::new("字幕文件", ["srt", "vtt"]));
            let files = match pick_paths(dialog).await {
                Ok(Some(files)) => files,
                Ok(None) => return,
                Err(e) => {
                    self.message.set(e);
                    return;
                }
            };
            let Some(file) = files.into_iter().next() else {
                return;
            };
            if self.busy.get_untracked().is_some() {
                self.message.set("请先结束当前任务".into());
                return;
            }
            let before = self.captions.text.get_untracked();
            let result = nsh_core::element::blocking(move || {
                std::fs::read_to_string(file)
                    .map_err(|e| format!("读取字幕失败：{e}"))
                    .and_then(|text| crate::application::parse_subtitles(&text))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if self.busy.get_untracked().is_some()
                || self.captions.text.with_untracked(|text| *text != before)
            {
                self.message.set("字幕正在处理或已更改，请重新导入".into());
                return;
            }
            match result {
                Ok(cues) => {
                    self.captions.replace(
                        cues.iter()
                            .map(|v| v.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                    self.captions.track.replace(cues);
                }
                Err(e) => self.message.set(e),
            }
        });
    }

    pub fn file(self, page: Page) {
        spawn(async move {
            match pick_paths(nsh_core::file_dialog::OpenDialog::files()).await {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        self.media(page).set(Some(path))
                    }
                }
                Ok(None) => {}
                Err(e) => self.message.set(e),
            }
        });
    }

    pub fn export(self, page: Page, format: Export) {
        if self.busy.get_untracked().is_some_and(|v| v.0 == page) {
            self.message.set("请在任务结束后导出".into());
            return;
        }
        let doc = self.document(page);
        let text = doc.text.get_untracked();
        let track = doc.track;
        let data = {
            match track.with(|cues| crate::application::export_text(cues, &text, format)) {
                Ok(v) => v,
                Err(e) => {
                    self.message.set(e);
                    return;
                }
            }
        };
        if data.is_empty() {
            self.message.set("请先转写音频".into());
            return;
        }
        spawn(async move {
            let dialog = nsh_core::file_dialog::SaveDialog::new().file_name(match format {
                Export::Srt => "字幕.srt",
                Export::Vtt => "字幕.vtt",
                Export::Text => "转写.txt",
            });
            match pick_save_path(dialog).await {
                Ok(Some(path)) => {
                    if let Err(e) = std::fs::write(path, data) {
                        self.message.set(format!("导出失败：{e}"))
                    }
                }
                Ok(None) => {}
                Err(e) => self.message.set(e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_drafts_keeps_edits_and_the_matching_timeline() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            doc.replace("原句".into());
            doc.track.replace(vec![Cue {
                start: 1000,
                end: 2000,
                text: "原句".into(),
            }]);
            doc.text.set("手改稿".into());
            doc.replace("下一段".into());
            assert!(doc.track.with(|v| v.is_empty()));
            doc.swap();
            assert_eq!(doc.text.get(), "手改稿");
            assert_eq!(doc.original.get(), "原句");
            assert_eq!(doc.track.with(|v| v[0].start), 1000);
            doc.swap();
            assert_eq!(doc.text.get(), "下一段");
        });
        owner.dispose();
    }
}
