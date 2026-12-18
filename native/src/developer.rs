use super::*;
use engine::{Source, Stage, Task};
use std::time::Instant;

#[derive(Clone, PartialEq)]
pub struct Run {
    id: u64,
    time: String,
    kind: &'static str,
    outcome: &'static str,
    total: u64,
    wait: Option<u64>,
    phases: Vec<(&'static str, u64)>,
}
impl Run {
    fn label(&self) -> String {
        format!(
            "#{}  {} · {} · {}",
            self.id, self.time, self.kind, self.outcome
        )
    }
}
struct Pending {
    start: Instant,
    run: Run,
}
impl Pending {
    fn mark(&mut self, label: &'static str) {
        let now = self.start.elapsed().as_millis() as u64;
        if let Some((_, duration)) = self.run.phases.last_mut() {
            *duration = now - self.run.total;
        }
        self.run.total = now;
        self.run.phases.push((label, 0));
    }
}

#[derive(Clone, Copy)]
pub struct Tools {
    pub active: Signal<Option<bool>>,
    pub latest: Signal<String>,
    pub bench: [benchmark::Panel; 2],
    pending: Stored<Option<Pending>>,
    pub runs: Signal<Vec<Run>>,
    pub selected: Signal<String>,
    input: Signal<String>,
    context: Signal<String>,
    output: Signal<String>,
    custom: Signal<bool>,
    source: Signal<String>,
}
impl Tools {
    pub fn new() -> Self {
        Self {
            active: signal(None),
            latest: signal(String::new()),
            bench: [benchmark::Panel::new(false), benchmark::Panel::new(true)],
            pending: stored(None),
            runs: signal(Vec::new()),
            selected: signal(String::new()),
            input: signal("嗯，我我觉得这个方案其实可以再简单一点，然后明天发给大家。".into()),
            context: signal(String::new()),
            output: signal(String::new()),
            custom: signal(false),
            source: signal(String::new()),
        }
    }
    pub fn clear(self) {
        self.pending.replace(None);
        self.active.set(None);
        self.latest.set(String::new());
        for b in self.bench {
            b.clear()
        }
        self.runs.set(Vec::new());
        self.selected.set(String::new());
        self.output.set(String::new());
        self.context.set(String::new());
        self.source.set(String::new());
        self.custom.set(false);
        self.input.set(String::new());
    }
    pub fn tracking(self) -> bool {
        self.pending.with(|v| v.is_some())
    }
    pub fn begin(self, page: Page, live: bool) {
        if page == Page::Dictation {
            self.latest.set(String::new());
        }
        let kind = match page {
            Page::Dictation => "听写",
            Page::Assistant => "助手",
            Page::Developer => match self.active.get_untracked() {
                Some(true) => "本地模型对比",
                Some(false) => "模型测速",
                None => "智能处理测试",
            },
            _ => return,
        };
        let id = self
            .runs
            .with_untracked(|v| v.first().map_or(1, |r| r.id + 1));
        let mut current = Pending {
            start: Instant::now(),
            run: Run {
                id,
                time: chrono::Local::now().format("%H:%M:%S").to_string(),
                kind,
                outcome: "未结束",
                total: 0,
                wait: None,
                phases: vec![],
            },
        };
        current.mark(if live { "准备录音" } else { "准备模型" });
        self.pending.replace(Some(current));
    }
    pub fn stop(self) {
        self.pending.with(|p| {
            if let Some(p) = p
                && p.run.wait.is_none()
            {
                p.mark("收尾");
                p.run.wait = Some(p.run.total)
            }
        })
    }
    pub fn stage(self, stage: Stage) {
        self.pending.with(|p| {
            if let Some(p) = p {
                p.mark(stage.status())
            }
        })
    }
    pub fn recording(self) {
        self.pending.with(|p| {
            if let Some(p) = p
                && p.run.wait.is_none()
            {
                p.mark("录音")
            }
        })
    }
    pub fn finish(self, outcome: &'static str) {
        let Some(mut pending) = self.pending.replace(None) else {
            return;
        };
        pending.mark("结束");
        let mut run = pending.run;
        run.phases.pop();
        run.outcome = outcome;
        run.wait = run.wait.map(|when| run.total - when);
        self.runs.update(|v| {
            v.insert(0, run);
            v.truncate(100);
        });
        let selected = self.selected.get_untracked();
        if !selected.is_empty()
            && !self
                .runs
                .with_untracked(|v| v.iter().any(|r| r.label() == selected))
        {
            self.selected.set(String::new());
        }
    }
    pub fn selection(self) -> String {
        let picked = self.selected.get();
        if picked.is_empty() {
            self.runs
                .with(|v| v.first().map(Run::label).unwrap_or_default())
        } else {
            picked
        }
    }
    pub fn labels(self) -> Vec<String> {
        self.runs
            .with_untracked(|v| v.iter().map(Run::label).collect())
    }

    pub fn apply_context(self, p: &mut application::Preferences) {
        let context = self.context.get_untracked();
        if !context.trim().is_empty() {
            p.context.push('\n');
            p.context.push_str(&context);
        }
    }
    fn start(self, s: Studio, replay: bool) {
        let text = if !replay {
            self.input.get_untracked()
        } else if self.custom.get_untracked() {
            self.source.get_untracked()
        } else {
            self.latest.get_untracked()
        };
        if text.trim().is_empty() {
            s.message.set("请先输入测试文本或完成一次语音输入。".into());
            return;
        }

        self.output.set(String::new());
        s.start(
            Page::Developer,
            if replay {
                Source::Replay(text)
            } else {
                Source::Text(Task::Polish, text)
            },
        )
    }
    pub fn measure(self, row: usize, round: usize, sample: engine::bench::Measurement) {
        if let Some(compare) = self.active.get_untracked() {
            self.bench[compare as usize].measure(row, round, sample)
        }
    }
    pub fn complete(self, s: Studio, result: Result<String, String>, cancelled: bool) {
        if !s.developer.get_untracked() {
            return;
        }
        if let Some(compare) = self.active.get_untracked() {
            self.active.set(None);
            self.bench[compare as usize].finish(cancelled);
            if let Err(e) = result {
                s.message.set(e)
            }
            return;
        }
        if cancelled {
            s.message.set("已取消测试".into());
            return;
        }
        match result {
            Ok(text) => self.output.set(text),
            Err(e) => s.message.set(e),
        }
    }
}

pub(crate) fn ms(n: u64) -> String {
    if n < 1000 {
        format!("{n} 毫秒")
    } else {
        format!("{:.2} 秒", n as f64 / 1000.)
    }
}
fn percentiles(mut values: Vec<u64>) -> [u64; 2] {
    if values.is_empty() {
        return [0, 0];
    }
    values.sort_unstable();
    [5, 9].map(|p| values[(values.len() * p).div_ceil(10) - 1])
}
fn stats(s: Studio) -> View {
    let runs = s.tools.runs.get();
    let successful = runs
        .iter()
        .filter(|r| r.kind == "听写" && r.outcome == "成功")
        .collect::<Vec<_>>();
    let metric = |label: &str, values: Vec<u64>| {
        let [p50, p90] = percentiles(values);
        row(
            label,
            line(format!("{} / {}", ms(p50), ms(p90)), 13., theme().muted),
        )
    };
    let mut stats = view()
        .child(group(&format!("最近 {} 次成功的语音输入", successful.len())).pt(px(0.)))
        .child(metric(
            "松开到出字：中位 / 较慢",
            successful.iter().filter_map(|r| r.wait).collect(),
        ));
    for label in [
        "准备录音",
        "录音",
        "收尾",
        Stage::Recognize.status(),
        Stage::Process.status(),
        Stage::Rules.status(),
        Stage::Output.status(),
    ] {
        let values = successful
            .iter()
            .filter_map(|r| {
                r.phases
                    .iter()
                    .find(|(name, _)| *name == label)
                    .map(|v| v.1)
            })
            .collect::<Vec<_>>();
        if !values.is_empty() {
            stats = stats.child(metric(label, values));
        }
    }
    stats
}
fn detail(run: Run) -> View {
    let t = theme();
    let wait = run
        .wait
        .map(|n| format!("，松开后等待 {}", ms(n)))
        .unwrap_or_default();
    let max = run.phases.iter().map(|v| v.1).max().unwrap_or(1).max(1);
    view()
        .child(group("结论").pt(px(0.)))
        .child(line(
            format!(
                "{}{}，总耗时 {}{wait}。",
                run.kind,
                run.outcome,
                ms(run.total)
            ),
            13.,
            t.fg,
        ))
        .child(group("耗时"))
        .children(run.phases.into_iter().map(move |(name, n)| {
            row(
                name,
                view()
                    .w(px(256.))
                    .max_w(relative(0.65))
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        view()
                            .flex_1()
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(t.strong))
                            .child(
                                view()
                                    .rounded_full()
                                    .h_full()
                                    .bg(rgb(t.subtle))
                                    .w(relative(n as f32 / max as f32)),
                            ),
                    )
                    .child(
                        view()
                            .w(px(80.))
                            .items_end()
                            .child(line(ms(n), 12., t.muted)),
                    ),
            )
        }))
}
fn records(s: Studio) -> View {
    let selected = s.tools.selection();
    let run = s
        .tools
        .runs
        .with(|v| v.iter().find(|r| r.label() == selected).cloned());
    match run {
        Some(run) => detail(run),
        None => view().child(line(
            "还没有记录，开发者模式下语音输入一次就会出现。",
            13.,
            theme().muted,
        )),
    }
}
fn smart(s: Studio) -> View {
    let t = theme();
    let tools = s.tools;
    let active = move || s.busy.get().is_some();
    let field = move |label: &'static str, value: Signal<String>, read: bool| {
        view()
            .gap(px(8.))
            .p(px(14.))
            .child(line(label, 12., t.subtle))
            .child(
                editor(
                    label,
                    "",
                    100.,
                    move || value.get(),
                    move |v| value.set(v.into()),
                )
                .readonly(read)
                .disabled(move || !read && active()),
            )
    };
    let run = move |repeat: bool| {
        dynamic(move || {
            if s.busy.get().is_some_and(|v| v.0 == Page::Developer) && tools.active.get().is_none()
            {
                return stop_button("取消测试", 28., move || s.stop());
            }
            button(
                if repeat { "开始测试" } else { "试运行" },
                true,
                move || tools.start(s, repeat),
            )
            .h(px(28.))
            .disabled(move || {
                active()
                    || s.cloud_only()
                    || s.local_status(None) == engine::Model::Missing
                    || repeat && !tools.custom.get() && tools.latest.with(String::is_empty)
            })
        })
    };
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(line("模板试运行", 12., t.muted))
                .child(run(false)),
        )
        .child(dynamic(move || {
            let label = s.prefs.with(|p| p.selection.local_polish.label());
            let message = if s.cloud_only() {
                "纯云端模式已暂停本地处理。".to_owned()
            } else if s.local_status(None) == engine::Model::Missing {
                "请先在模型与服务中安装并选择本地润色模型。".to_owned()
            } else {
                format!("用语音输入当前的智能模型「{label}」处理下面的原文，仅在本机运行。")
            };
            line(message, 12., t.muted).mx(px(14.)).mt(px(12.))
        }))
        .child(field("输入", tools.input, false))
        .child(field("模拟当前软件上下文", tools.context, false))
        .child(field("输出", tools.output, true))
        .child(row(
            "测试内容",
            segments(
                &["重放最近一次语音输入", "自定义文本"],
                move || tools.custom.get() as usize,
                move |i| tools.custom.set(i == 1),
            )
            .w(px(310.))
            .max_w(relative(0.8))
            .disabled(active),
        ))
        .child(when(
            move || tools.custom.get(),
            move || field("测试文本", tools.source, false),
        ))
        .child(row("向当前模型发 3 次本地请求", run(true)))
        .child(dynamic(move || {
            let recent = tools
                .runs
                .with(|v| v.iter().find(|r| r.kind == "智能处理测试").cloned());
            recent.map_or_else(view, detail)
        }))
}

fn windows(s: Studio) -> View {
    let showing = signal(None::<usize>);
    let mut body = view();
    for (group_id, (title, scenes)) in [
        ("语音输入胶囊", &["录音", "处理中", "智能处理"][..]),
        ("悬浮球", &["空闲", "录音"][..]),
        ("实时字幕条", &["原文", "原文和译文"][..]),
        ("会议录制条", &["录制中", "麦克风断开", "电脑声音断开"][..]),
    ]
    .into_iter()
    .enumerate()
    {
        body = body
            .child(group(title).pt(px(if group_id == 0 { 0. } else { 22. })))
            .child(
                view().flex_row().flex_wrap().gap(px(8.)).children(
                    scenes
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| cfg!(windows) || group_id != 3 || *i != 2)
                        .map(move |(i, &label)| {
                            let id = group_id * 10 + i;
                            dynamic(move || {
                                let select = move || showing.set(Some(id));
                                if showing.get() == Some(id) {
                                    button(label, true, select).h(px(28.))
                                } else {
                                    secondary(label, select).h(px(28.))
                                }
                            })
                        }),
                ),
            );
    }
    body = body.child(
        view()
            .items_start()
            .mt(px(20.))
            .child(button("收起", false, move || showing.set(None))),
    );
    if s.preview {
        return body;
    }
    // 独立的预览状态只用于展示，窗口按钮不会操作正在运行的任务。
    body.child(dynamic(move || {
        let Some(id) = showing.get() else {
            return view().into_element();
        };
        let (w, h) = match id / 10 {
            0 => (96., 32.),
            1 => (44., 44.),
            2 => (720., 120.),
            _ => (208., 36.),
        };
        let mut attrs = WindowAttributes::default();
        attrs.level = Some(WindowLevel::Floating);
        attrs.activate = Some(false);
        attrs.transparent = Some(true);
        attrs.resizable = Some(false);
        let mut bar = nsh_core::desktop::TitleBarOptions::default();
        bar.style = nsh_core::desktop::TitleBarStyle::Hidden;
        attrs.title_bar = Some(bar);
        desk::window()
            .id(format!("preview-{id}"))
            .title("窗口测试")
            .kind(WindowKind::Panel)
            .attributes(attrs)
            .default_size(size(px(w), px(h)))
            .open(true)
            .on_open_change(move |e| {
                if !e.open && showing.get_untracked() == Some(id) {
                    showing.set(None)
                }
            })
            .content(move || {
                let sample = Studio::new(false);
                sample.prefs.set(s.prefs.get_untracked());
                sample
                    .peaks
                    .set(std::array::from_fn(|i| (i * 7 % 11) as f32 / 14.));
                sample.elapsed.set(75200);
                sample.meters.set([
                    if id == 31 {
                        None
                    } else {
                        Some([0.45, 0.72, 0.3, 0.8])
                    },
                    if id == 32 {
                        None
                    } else {
                        Some([0.22, 0.38, 0.12, 0.32])
                    },
                ]);
                if id == 1 || id == 2 {
                    sample
                        .busy
                        .set(Some((Page::Dictation, Activity::Processing)));
                    sample.stage.set(if id == 1 {
                        Stage::Recognize
                    } else {
                        Stage::Process
                    });
                }
                sample.prefs.update(|p| p.style.translate = id == 21);
                let child = match id / 10 {
                    0 => demo::live_capsule(sample),
                    1 => orb_button(sample, 44., id == 11, move || showing.set(None)),
                    2 => workspace::caption(sample),
                    _ => workspace::recorder(sample).pointer_events(PointerEvents::None),
                };
                view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .window_drag(true)
                    .on_press(move || showing.set(None))
                    .child(child)
            })
            .into_element()
    }))
}

pub fn page(s: Studio, tab: usize) -> View {
    match tab {
        0 => view().child(dynamic(move || stats(s))),
        1 => view().child(dynamic(move || records(s))),
        2 => smart(s),
        3 => s.tools.bench[0].view(s),
        4 => windows(s),
        _ => s.tools.bench[1].view(s),
    }
}

#[cfg(windows)]
pub fn sample(s: Studio) {
    s.tools.runs.set(vec![Run {
        id: 1,
        time: "10:20:30".into(),
        kind: "听写",
        outcome: "成功",
        total: 3580,
        wait: Some(580),
        phases: vec![
            ("准备录音", 120),
            ("录音", 2880),
            ("收尾", 35),
            (Stage::Recognize.status(), 150),
            (Stage::Process.status(), 390),
            (Stage::Rules.status(), 5),
        ],
    }])
}
#[cfg(test)]
#[test]
fn timing_uses_nearest_rank_for_wait_percentiles() {
    assert_eq!(percentiles(vec![320, 280, 200, 180, 640]), [280, 640]);
}
