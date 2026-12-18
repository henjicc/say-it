use super::*;
use application::ExecutionMode;
use developer::ms;
use engine::Source;
use engine::bench::{Measurement, Request, SCENES, STANDARD};
use services::Thinking;

#[derive(Clone, Copy)]
pub struct Panel {
    compare: bool,
    selected: Signal<Vec<String>>,
    local: Signal<bool>,
    source: Signal<usize>,
    format: Signal<usize>,
    effort: Signal<usize>,
    rounds: Signal<usize>,
    text: Signal<String>,
    pub scene: Signal<usize>,
    input: Signal<String>,
    rows: Signal<Vec<ResultRow>>,
}

#[derive(Clone, PartialEq)]
struct ResultRow {
    title: String,
    samples: Vec<Measurement>,
}
fn median<T: PartialOrd + Copy>(mut values: Vec<T>) -> Option<T> {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values.get(values.len().checked_sub(1)? / 2).copied()
}
impl ResultRow {
    fn summary(&self) -> Measurement {
        let valid = || {
            self.samples
                .iter()
                .filter(|s| s.finished && s.error.is_none())
        };
        if valid().next().is_none() {
            return self
                .samples
                .iter()
                .find(|s| !s.finished)
                .cloned()
                .unwrap_or_default();
        }
        Measurement {
            first: median(valid().filter_map(|s| s.first).collect()),
            visible: median(valid().filter_map(|s| s.visible).collect()),
            total: median(valid().filter_map(|s| s.total).collect()),
            rate: median(valid().filter_map(|s| s.rate).collect()),
            tokens: median(valid().filter_map(|s| s.tokens).collect()),
            estimated: valid().any(|s| s.estimated),
            finished: true,
            ..Default::default()
        }
    }
}
impl Panel {
    pub fn new(compare: bool) -> Self {
        Self {
            compare,
            selected: signal(vec![]),
            local: signal(true),
            source: signal(if compare { 1 } else { 0 }),
            format: signal(0),
            effort: signal(0),
            rounds: signal(1),
            text: signal(String::new()),
            scene: signal(0),
            input: signal(String::new()),
            rows: signal(Vec::new()),
        }
    }
    pub fn clear(self) {
        self.rows.set(Vec::new());
        self.selected.set(vec![]);
        self.input.set(String::new());
        self.text.set(String::new());
    }
    fn local_enabled(self, s: Studio) -> bool {
        self.compare && self.local.get() && s.local_status(None) != engine::Model::Missing
    }
    fn services(self, s: Studio) -> Vec<application::Service> {
        s.prefs.with(|p| {
            if p.execution == ExecutionMode::Local {
                vec![]
            } else {
                p.services.clone()
            }
        })
    }
    fn selected(self, s: Studio) -> Vec<application::Service> {
        let selected = self.selected.get();
        self.services(s)
            .into_iter()
            .filter(|m| selected.contains(&m.id))
            .collect()
    }
    fn rounds(self) -> usize {
        if self.compare {
            1
        } else {
            [1, 3, 5][self.rounds.get()]
        }
    }
    fn start(self, s: Studio) {
        if s.preview || s.busy.get_untracked().is_some() {
            return;
        }
        let text = match self.source.get_untracked() {
            0 => STANDARD.to_owned(),
            1 => s.tools.latest.get_untracked(),
            _ => self.text.get_untracked(),
        };
        let services = self.selected(s);
        let local = self.local_enabled(s);
        let rounds = self.rounds();
        let scene = (self.compare || self.source.get_untracked() == 1).then(|| {
            SCENES[if self.source.get_untracked() == 1 {
                5
            } else {
                self.scene.get_untracked()
            }]
            .0
        });
        let request = Request {
            services: services.iter().map(|m| m.id.clone()).collect(),
            text,
            rounds,
            thinking: [
                Thinking::Model,
                Thinking::Off,
                Thinking::Low,
                Thinking::High,
            ][self.effort.get_untracked()],
            scene,
            local,
            trained: self.format.get_untracked() == 1,
        };
        if let Err(e) = s.prefs.with_untracked(|p| request.validate(p)) {
            s.message.set(e.into());
            return;
        }
        self.input.set(if self.compare {
            request.text.clone()
        } else {
            String::new()
        });
        self.rows.set(
            local
                .then(|| {
                    s.prefs
                        .with_untracked(|p| p.selection.local_polish.label().to_owned())
                })
                .into_iter()
                .chain(services.iter().map(|m| m.title()))
                .map(|title| ResultRow {
                    title,
                    samples: vec![Measurement::default(); rounds],
                })
                .collect(),
        );
        s.tools.active.set(Some(self.compare));
        s.start(Page::Developer, Source::Benchmark(request))
    }
    pub fn measure(self, row: usize, round: usize, mut sample: Measurement) {
        if !self.compare {
            sample.output.clear();
        }
        self.rows.update(|rows| rows[row].samples[round] = sample)
    }
    pub fn finish(self, cancelled: bool) {
        self.rows.update(|rows| {
            for sample in rows
                .iter_mut()
                .flat_map(|r| &mut r.samples)
                .filter(|s| !s.finished)
            {
                sample.error = Some(if cancelled { "已取消" } else { "未完成" }.into());
                sample.finished = true;
            }
            if !self.compare {
                rows.sort_by_key(|r| r.summary().first.unwrap_or(u64::MAX))
            }
        })
    }
    fn models(self, s: Studio) -> View {
        let t = theme();
        let options = self.services(s);
        let count = self.selected(s).len();
        let all = count == options.len();
        let title = if self.compare || count == 0 {
            "模型".to_owned()
        } else {
            format!("模型（已选 {count}）")
        };
        let mut header = view()
            .flex_row()
            .items_center()
            .justify_between()
            .child(group(&title).pt(px(0.)));
        if !self.compare && !options.is_empty() {
            let ids = options.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
            header = header.child(
                secondary(if all { "全不选" } else { "全选" }, move || {
                    self.selected.set(if all { vec![] } else { ids.clone() })
                })
                .h(px(28.)),
            )
        }
        let mut body = view().child(header);
        if self.compare {
            let available = s.local_status(None) != engine::Model::Missing;
            let model = s.prefs.with(|p| p.selection.local_polish.label());
            body = body
                .child(row(
                    model,
                    checkbox(
                        model,
                        move || self.local_enabled(s),
                        move || self.local.update(|v| *v = !*v),
                    )
                    .disabled(!available),
                ))
                .child(line(
                    if s.cloud_only() {
                        "纯云端模式已暂停本地处理。"
                    } else if available {
                        "已就绪"
                    } else {
                        "请先安装本地润色模型。"
                    },
                    12.,
                    t.muted,
                ));
        } else if options.is_empty() {
            body = body.child(
                line(
                    if s.prefs.with(|p| p.execution == ExecutionMode::Local) {
                        "纯本地模式已暂停云端服务。"
                    } else {
                        "没有可测的大模型。在「模型与服务」页填好密钥后再来。"
                    },
                    13.,
                    t.muted,
                )
                .p(px(14.)),
            );
        }
        for service in options {
            let title = service.title();
            let id = service.id.clone();
            body = body.child(row(
                &title,
                checkbox(
                    &title,
                    move || self.selected.with(|ids| ids.contains(&id)),
                    move || {
                        self.selected.update(|ids| {
                            if ids.contains(&service.id) {
                                ids.retain(|v| v != &service.id)
                            } else {
                                ids.push(service.id.clone())
                            }
                        })
                    },
                ),
            ));
        }
        body
    }
    fn run(self, s: Studio) -> View {
        let selected = self.selected(s).len();
        let requests = selected * self.rounds();
        let title = if self.compare {
            format!("同时请求，云端 {requests} 次")
        } else if selected == 0 {
            "先勾选要测的模型".into()
        } else {
            format!("{selected} 个模型同时测速，共 {requests} 次真实请求")
        };
        let button = if s.tools.active.get() == Some(self.compare) {
            stop_button("取消测试", 28., move || s.stop())
        } else {
            button(
                if self.compare {
                    "开始对比"
                } else {
                    "开始测速"
                },
                true,
                move || self.start(s),
            )
            .h(px(28.))
            .disabled(move || {
                s.busy.get().is_some()
                    || selected == 0 && !self.local_enabled(s)
                    || self.source.get() == 1 && s.tools.latest.with(String::is_empty)
                    || self.source.get() == 2 && self.text.with(|v| v.trim().is_empty())
            })
        };
        let message = if self.source.get() == 1 && s.tools.latest.with(String::is_empty) {
            "请在开发者模式下先完成一次语音输入。"
        } else if selected > 0 && self.source.get() == 1 {
            "将向所选服务发送最近一次听写原文，按量计费的模型会产生费用。"
        } else if self.compare {
            "云端按量计费的模型会产生费用，本地模型的加载时间不计入。"
        } else {
            "按量计费的模型会产生费用。"
        };
        view()
            .child(row(&title, button))
            .child(line(message, 12., theme().muted))
    }
    pub fn view(self, s: Studio) -> View {
        let busy = move || s.busy.get().is_some();
        let options = |label: &str, items: &[&str], width: f32, sig: Signal<usize>| {
            row(
                label,
                segments(items, move || sig.get(), move |i| sig.set(i))
                    .w(px(width))
                    .max_w(relative(0.78)),
            )
        };
        let mut form = view().gap(px(31.)).child(dynamic(move || self.models(s)));
        let mut settings = view();
        if self.compare {
            settings = settings
                .child(options(
                    "本地模型输入",
                    &["与云端相同", "训练格式"],
                    238.,
                    self.format,
                ))
                .child(row(
                    "测试内容",
                    segments(
                        &["重放最近一次语音输入", "自定义文本"],
                        move || self.source.get() - 1,
                        move |i| self.source.set(i + 1),
                    )
                    .w(px(300.))
                    .max_w(relative(0.8)),
                ));
        } else {
            settings = settings.child(options(
                "测试内容",
                &["标准文本", "重放最近语音输入", "自定义"],
                324.,
                self.source,
            ));
        }
        settings = settings.child(when(
            move || {
                self.source.get() == 1
                    && !self.selected(s).is_empty()
                    && !s.tools.latest.with(String::is_empty)
            },
            move || {
                editor(
                    "将发送的听写原文",
                    "",
                    74.,
                    move || s.tools.latest.get(),
                    |_| {},
                )
                .readonly(true)
                .m(px(12.))
            },
        ));
        settings = settings.child(when(
            move || self.source.get() == 2,
            move || {
                view()
                    .child(when(
                        move || self.local_enabled(s) && self.format.get() == 1,
                        move || picker::dropdown(s, picker::Picker::BenchScene),
                    ))
                    .child(
                        editor(
                            "测试文本",
                            "",
                            94.,
                            move || self.text.get(),
                            move |v| self.text.set(v.into()),
                        )
                        .m(px(12.)),
                    )
            },
        ));
        if !self.compare {
            settings = settings
                .child(
                    options(
                        "思考程度",
                        &["按模型设置", "关闭", "低", "高"],
                        282.,
                        self.effort,
                    )
                    .tooltip(line(
                        "仅用于本次测速，所选模型须支持相应的思考程度。",
                        12.,
                        theme().fg,
                    )),
                )
                .child(
                    options("轮数", &["1", "3", "5"], 186., self.rounds).tooltip(line(
                        "每个模型重复测几次，结果取中位数。",
                        12.,
                        theme().fg,
                    )),
                );
        }
        form = form.child(settings);
        let details = signal(false);
        view()
            .child(form.disabled(busy))
            .child(dynamic(move || self.run(s)))
            .child(dynamic(move || self.results(s, details)))
    }

    fn results(self, s: Studio, details: Signal<bool>) -> View {
        let rows = self.rows.get();
        if rows.is_empty() {
            return view();
        }
        let running = s.tools.active.get() == Some(self.compare);
        let t = theme();
        let summaries = rows.iter().map(ResultRow::summary).collect::<Vec<_>>();
        let mut body = view();
        if self.compare {
            body = body
                .child(group("识别原文"))
                .child(line(self.input.get(), 13., t.muted));
        } else if !running {
            let quickest = summaries
                .iter()
                .enumerate()
                .filter_map(|(i, v)| Some((v.first?, i)))
                .min();
            if let Some((at, index)) = quickest {
                body = body.child(group("结论")).child(line(
                    format!("首字最快的是 {}（{}）", rows[index].title, ms(at)),
                    13.,
                    t.fg,
                ))
            }
        }
        let mut title = view()
            .flex_row()
            .items_center()
            .justify_between()
            .child(group(if self.compare {
                "速度"
            } else if running {
                "测速中"
            } else {
                "对比"
            }));
        if !running && !self.compare {
            title = title.child(
                view()
                    .flex_row()
                    .items_center()
                    .mt(px(14.))
                    .child(line("复制表格", 12., t.muted))
                    .child(copy_button(
                        move || self.rows.with(|rows| table(rows)),
                        s.message,
                    )),
            );
        }
        let mut grid = view()
            .child(title)
            .child(metric_line("模型", None, self.compare));
        for (row, summary) in rows.iter().zip(summaries.iter()) {
            let done = row.samples.iter().filter(|v| v.finished).count();
            let label = if running && done < row.samples.len() {
                format!("{} · 第 {}/{} 轮", row.title, done + 1, row.samples.len())
            } else {
                row.title.clone()
            };
            grid = grid.child(metric_line(&label, Some(summary), self.compare));
            if !self.compare
                && let Some(error) = row.samples.iter().rev().find_map(|v| v.error.as_ref())
            {
                grid = grid.child(line(error, 12., RED));
            }
        }
        body = body.child(grid);
        if self.compare {
            for row in rows {
                let result = &row.samples[0];
                body = body
                    .child(group(&row.title))
                    .child(if let Some(error) = &result.error {
                        line(error, 13., RED)
                    } else {
                        line(&result.output, 13., t.fg)
                    });
            }
        } else {
            body = body.child(view().items_start().child(value(
                "每轮明细",
                if details.get() { DOWN } else { NEXT },
                move || {
                    reveal();
                    details.update(|v| *v = !*v)
                },
            )));
            if details.get() {
                for row in rows {
                    for (i, v) in row.samples.iter().enumerate() {
                        let label = format!("{} · {}", row.title, i + 1);
                        body = body.child(if let Some(error) = &v.error {
                            widgets::row(&label, line(error, 12., RED).max_w(relative(0.6)))
                        } else {
                            metric_line(&label, Some(v), false)
                        });
                    }
                }
            }
        }
        body
    }
}

fn metric_line(label: &str, sample: Option<&Measurement>, compare: bool) -> View {
    let t = theme();
    let values = if let Some(v) = sample {
        let time = |n: Option<u64>| n.map_or_else(|| "—".to_owned(), ms);
        let count = |n: Option<f64>| {
            n.map_or_else(
                || "—".to_owned(),
                |n| format!("{}{n:.0}", if v.estimated { "≈" } else { "" }),
            )
        };
        [
            time(v.first),
            time(v.visible),
            count(v.rate),
            time(v.total),
            count(v.tokens),
        ]
    } else {
        ["首字", "正文首字", "token/秒", "总耗时", "输出 token"].map(str::to_string)
    };
    let mut grid = view()
        .flex_row()
        .items_center()
        .min_h(px(40.))
        .gap(px(6.))
        .py(px(5.))
        .border_b_1()
        .border_color(rgb(t.line))
        .child(view().flex_1().min_w(px(0.)).child(line(label, 13., t.fg)));
    for (i, v) in values.into_iter().enumerate() {
        if compare && (i == 1 || i == 4) {
            continue;
        }
        grid = grid.child(
            view()
                .items_end()
                .w(relative(if compare { 0.17 } else { 0.133 }))
                .child(line(v, 12., t.muted)),
        )
    }
    grid
}
fn table(rows: &[ResultRow]) -> String {
    let mut result = String::from(
        "模型\t首字(毫秒)\t正文首字(毫秒)\ttoken/秒\t总耗时(毫秒)\t输出token\t失败轮数",
    );
    for row in rows {
        let s = row.summary();
        let cell = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_default();
        let mut title = row.title.replace(['\t', '\r', '\n'], " ");
        if title.trim_start().starts_with(['=', '+', '-', '@']) {
            title.insert(0, '\'');
        }
        result.push_str(&format!(
            "\n{title}\t{}\t{}\t{}\t{}\t{}\t{}",
            cell(s.first),
            cell(s.visible),
            cell(s.rate.map(|n| n.round() as u64)),
            cell(s.total),
            cell(s.tokens.map(|n| n.round() as u64)),
            row.samples.iter().filter(|v| v.error.is_some()).count()
        ));
    }
    result
}

#[cfg(windows)]
pub fn sample(s: Studio, compare: bool) {
    let panel = s.tools.bench[compare as usize];
    s.prefs.update(|p| {
        p.services = vec![application::Service {
            id: "demo".into(),
            model: "测试模型".into(),
            endpoint: "https://example.org/v1".into(),
            ..Default::default()
        }]
    });
    panel.selected.set(vec!["demo".into()]);
    if compare {
        panel.format.set(1);
        panel.source.set(2);
        panel.text.set("明天下午开会，讨论新方案。".into());
    }
    panel.input.set("明天下午开会，讨论新方案。".into());
    panel.rows.set(
        [("测试模型 A", 218), ("测试模型 B", 350)]
            .map(|(title, first)| ResultRow {
                title: title.into(),
                samples: vec![
                    Measurement {
                        first: Some(first),
                        visible: Some(first + 42),
                        total: Some(first + 660),
                        rate: Some(50.),
                        tokens: Some(33.),
                        output: "明天下午开会，讨论新方案。".into(),
                        finished: true,
                        ..Default::default()
                    };
                    panel.rounds()
                ],
            })
            .to_vec(),
    );
}
#[cfg(test)]
#[test]
fn benchmark_excludes_failures_and_incomplete_rounds() {
    let row = ResultRow {
        title: "=demo".into(),
        samples: vec![
            Measurement {
                first: Some(1),
                ..Default::default()
            },
            Measurement {
                first: Some(2),
                finished: true,
                error: Some("失败".into()),
                ..Default::default()
            },
            Measurement {
                first: Some(45),
                finished: true,
                ..Default::default()
            },
        ],
    };
    assert_eq!(row.summary().first, Some(45));
    assert!(table(&[row]).contains("\n'=demo\t45\t"));
}
