use super::*;
use developer::ms;
use engine::bench::{Measurement, Request, SCENES, STANDARD};
use services::Thinking;

#[derive(Clone, Copy)]
pub struct Panel {
    compare: bool,
    selected: Signal<Vec<String>>,
    initialized: Signal<bool>,
    local: Signal<bool>,
    preload_ms: Signal<Option<u64>>,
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
    provider: String,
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
            initialized: signal(false),
            local: signal(true),
            preload_ms: signal(None),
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
        self.initialized.set(false);
        self.preload_ms.set(None);
        self.input.set(String::new());
        self.text.set(String::new());
    }
    pub fn set_preload_ms(self, ms_val: u64) {
        self.preload_ms.set(Some(ms_val));
    }
    pub fn summary_rows(self) -> Vec<(String, Option<u64>, Option<f64>, Option<u64>)> {
        self.rows.with_untracked(|rows| {
            rows.iter()
                .map(|r| {
                    let s = r.summary();
                    (format!("{} / {}", r.provider, r.title), s.first, s.rate, s.total)
                })
                .collect()
        })
    }
    fn snapshot_json(&self, running: bool) -> serde_json::Value {
        let rounds = self.rounds();
        let models: Vec<serde_json::Value> = self.rows.with_untracked(|rows| {
            rows.iter()
                .map(|r| {
                    let s = r.summary();
                    let samples: Vec<serde_json::Value> = r
                        .samples
                        .iter()
                        .map(|m| {
                            serde_json::json!({
                                "firstTokenMs": m.first,
                                "firstOutputMs": m.visible,
                                "lastTokenMs": m.total,
                                "outputChars": m.output.chars().count(),
                                "reasoningChars": m.reasoning_chars,
                                "outputTokens": m.tokens,
                                "tokensEstimated": m.estimated,
                                "tokensPerSec": m.rate,
                                "finished": m.finished,
                                "error": m.error,
                            })
                        })
                        .collect();
                    serde_json::json!({
                        "providerId": r.provider,
                        "providerName": r.provider,
                        "modelId": r.title,
                        "samples": samples,
                        "summary": {
                            "firstTokenMs": s.first,
                            "firstOutputMs": s.visible,
                            "lastTokenMs": s.total,
                            "tokensPerSec": s.rate,
                            "outputTokens": s.tokens,
                            "tokensEstimated": s.estimated,
                            "failures": r.samples.iter().filter(|m| m.error.is_some()).count(),
                        }
                    })
                })
                .collect()
        });
        serde_json::json!({
            "running": running,
            "rounds": rounds,
            "models": models,
        })
    }
    fn local_available(self, s: Studio) -> bool {
        !s.cloud_only()
            && (engine::bench::ft_local_available() || s.local_status(None) != engine::Model::Missing)
    }
    fn local_enabled(self, s: Studio) -> bool {
        self.compare && self.local.get() && self.local_available(s)
    }
    fn services(self, s: Studio) -> Vec<application::Service> {
        s.prefs.with(engine::bench::benchmarkable_services)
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
        if s.preview || s.busy.get_untracked().is_some() || s.tools.active.get_untracked().is_some() {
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
                None,
                Some(Thinking::Off),
                Some(Thinking::Low),
                Some(Thinking::High),
            ][self.effort.get_untracked()],
            scene,
            local,
            trained: self.format.get_untracked() == 1,
        };
        if let Err(e) = s.prefs.with_untracked(|p| request.validate(p)) {
            s.message.set(e.into());
            return;
        }
        if let Err(err) = crate::developer::try_acquire_ui_dev_op("model-bench") {
            s.message.set(err.into());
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
                    (
                        "本地模型".to_owned(),
                        if engine::bench::ft_local_available() {
                            "本地微调 0.8B".to_owned()
                        } else {
                            s.prefs.with_untracked(|p| {
                                if let Some(extra_id) = p
                                    .selection
                                    .extra_local_polish_for(crate::services::DICTATION_POLISH)
                                    && let Some(extra) =
                                        crate::packs::find_installed_extra_pack(extra_id)
                                    && extra.kind() == crate::packs::ExtraPackKind::Polish
                                    && extra.mode(p) != crate::application::LocalModelMode::Off
                                {
                                    extra.display_name()
                                } else {
                                    p.selection.local_polish.label().to_owned()
                                }
                            })
                        },
                    )
                })
                .into_iter()
                .chain(services.iter().map(|m| {
                    let pname = s.prefs.with_untracked(|p| service_provider_name(p, m));
                    (pname, m.title())
                }))
                .map(|(provider, title)| ResultRow {
                    provider,
                    title,
                    samples: vec![Measurement::default(); rounds],
                })
                .collect(),
        );
        if !self.compare {
            crate::developer::sync_ui_bench_snapshot(self.snapshot_json(true));
        }
        s.tools.active.set(Some(self.compare));
        s.start_benchmark(request);
    }
    pub fn measure(self, row: usize, round: usize, mut sample: Measurement) {
        if !self.compare {
            sample.output.clear();
        }
        self.rows.update(|rows| {
            if let Some(slot) = rows.get_mut(row).and_then(|r| r.samples.get_mut(round)) {
                *slot = sample;
            }
        });
        if !self.compare {
            crate::developer::sync_ui_bench_snapshot(self.snapshot_json(true));
        }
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
        });
        if !self.compare {
            crate::developer::sync_ui_bench_snapshot(self.snapshot_json(false));
        }
    }
    fn models(self, s: Studio) -> View {
        let t = theme();
        let options = self.services(s);
        let default_id = s.prefs.with(|p| {
            p.dictation_service()
                .or_else(|| p.default_service())
                .map(|v| v.id.clone())
        });
        if !self.initialized.get_untracked() && !options.is_empty() {
            self.initialized.set(true);
            if self.selected.with_untracked(Vec::is_empty)
                && let Some(ref def_id) = default_id
                && options.iter().any(|m| &m.id == def_id)
            {
                self.selected.set(vec![def_id.clone()]);
            }
        }
        let count = self.selected(s).len();
        let all = !options.is_empty() && count == options.len();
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
            let ft_ready = engine::bench::ft_local_available();
            let available = self.local_available(s);
            let model = if ft_ready {
                "本地微调 0.8B".to_owned()
            } else {
                s.prefs.with(|p| {
                    if let Some(extra_id) = p
                        .selection
                        .extra_local_polish_for(crate::services::DICTATION_POLISH)
                        && let Some(extra) = crate::packs::find_installed_extra_pack(extra_id)
                        && extra.kind() == crate::packs::ExtraPackKind::Polish
                        && extra.mode(p) != crate::application::LocalModelMode::Off
                    {
                        extra.display_name()
                    } else {
                        p.selection.local_polish.label().to_owned()
                    }
                })
            };
            let load_note = if s.cloud_only() {
                "纯云端模式已暂停本地处理。".to_owned()
            } else if available {
                let resident = crate::engine::residency::ready_models();
                if let Some(ms_val) = self.preload_ms.get() {
                    format!("已预载（加载耗时 {}）", ms(ms_val))
                } else if !resident.is_empty() && !ft_ready {
                    format!("已驻留就绪（{resident}）")
                } else {
                    "已安装，对比时将自动加载（加载时间不计入速度）".to_owned()
                }
            } else {
                "请先安装本地润色模型。".to_owned()
            };
            body = body
                .child(row(
                    &model,
                    checkbox(
                        &model,
                        move || self.local_enabled(s),
                        move || self.local.update(|v| *v = !*v),
                    )
                    .disabled(!available),
                ))
                .child(line(load_note, 12., t.muted));
            let last_app = s.tools.latest_app.get();
            let last_scene = s.tools.latest_scene.get();
            if !last_app.is_empty() || !last_scene.is_empty() {
                body = body.child(line(
                    format!(
                        "最近听写来源：{}{}",
                        if last_app.is_empty() {
                            "本机".to_owned()
                        } else {
                            last_app
                        },
                        if last_scene.is_empty() {
                            String::new()
                        } else {
                            format!(" · 场景：{last_scene}")
                        }
                    ),
                    11.5,
                    t.subtle,
                ));
            }
        } else if options.is_empty() {
            body = body.child(
                line(
                    "没有可测的大模型。在「模型与服务」页填好密钥后再来。",
                    13.,
                    t.muted,
                )
                .p(px(14.)),
            );
        }
        // 按供应商分组展示，附带品牌图标、参考价格与「当前」徽章。
        let mut groups: Vec<(String, String, Vec<application::Service>)> = Vec::new();
        for service in options {
            let (brand_key, pname) = s.prefs.with(|p| {
                (
                    service_brand_key(p, &service),
                    service_provider_name(p, &service),
                )
            });
            if let Some(entry) = groups.iter_mut().find(|(_, name, _)| *name == pname) {
                entry.2.push(service);
            } else {
                groups.push((brand_key, pname, vec![service]));
            }
        }
        for (brand_key, pname, svcs) in groups {
            body = body.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(crate::provider::brand(&brand_key, 15.))
                            .child(line(&pname, 12., t.muted).font_weight(FontWeight::MEDIUM)),
                    )
                    .child(line("每百万 token 输入 / 输出", 11., t.subtle)),
            );
            for service in svcs {
                let title = service.title();
                let id = service.id.clone();
                let is_current = default_id.as_deref() == Some(service.id.as_str());
                let price = crate::provider::llm_price(
                    services::service_adapter(&service),
                    &service.model,
                );
                let id_for_toggle = service.id.clone();
                body = body.child(
                    view()
                        .flex_row()
                        .items_center()
                        .min_h(px(36.))
                        .gap(px(8.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .hover(move |v| v.bg(rgb(t.row_hover)))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .flex_1()
                                .min_w(px(0.))
                                .child(line(&title, 13., t.fg).truncate())
                                .when(is_current, |v| {
                                    v.child(
                                        view()
                                            .flex_none()
                                            .rounded(px(4.))
                                            .bg(rgb(t.soft))
                                            .px(px(5.))
                                            .py(px(1.))
                                            .child(line("当前", 10.5, t.accent)),
                                    )
                                }),
                        )
                        .when_some(price, |v, p_str| {
                            v.child(line(p_str, 11.5, t.subtle).flex_none())
                        })
                        .child(checkbox(
                            &title,
                            move || self.selected.with(|ids| ids.contains(&id)),
                            move || {
                                self.selected.update(|ids| {
                                    if ids.contains(&id_for_toggle) {
                                        ids.retain(|v| v != &id_for_toggle)
                                    } else {
                                        ids.push(id_for_toggle.clone())
                                    }
                                })
                            },
                        )),
                );
            }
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
            stop_button("取消测试", 28., move || s.tools.cancel_bench())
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
                    || s.tools.active.get().is_some()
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
        let busy = move || s.busy.get().is_some() || s.tools.active.get().is_some();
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
                    .child(picker::dropdown(s, picker::Picker::BenchScene))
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
            let fastest_rate = summaries
                .iter()
                .enumerate()
                .filter_map(|(i, v)| Some((v.rate?, i)))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            let mut parts = Vec::new();
            if let Some((at, index)) = quickest {
                parts.push(format!(
                    "首字最快的是 {} / {}（{}）",
                    rows[index].provider,
                    rows[index].title,
                    ms(at)
                ));
            }
            if let Some((rate, index)) = fastest_rate {
                parts.push(format!(
                    "生成最快的是 {} / {}（{rate:.0} token/秒）",
                    rows[index].provider, rows[index].title
                ));
            }
            let summary_text = if parts.is_empty() {
                "所有模型都没有测出结果".to_owned()
            } else {
                parts.join("，")
            };
            let failed_models = rows
                .iter()
                .filter(|r| r.samples.iter().any(|m| m.error.is_some()))
                .count();
            body = body
                .child(group("结论"))
                .child(line(summary_text, 13., t.fg));
            if failed_models > 0 {
                body = body.child(line(
                    format!("{failed_models} 个模型有失败的轮次，详情见每轮明细"),
                    12.,
                    t.muted,
                ));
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
        let best = BestMetrics {
            first: summaries.iter().filter_map(|v| v.first).min(),
            max_first: summaries.iter().filter_map(|v| v.first).max().unwrap_or(1).max(1),
            visible: summaries.iter().filter_map(|v| v.visible).min(),
            rate: summaries
                .iter()
                .filter_map(|v| v.rate)
                .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)),
            max_rate: summaries
                .iter()
                .filter_map(|v| v.rate)
                .fold(0.0_f64, f64::max)
                .max(1.0),
            total: summaries.iter().filter_map(|v| v.total).min(),
        };
        let mut grid = view()
            .child(title)
            .child(metric_line("模型", None, None, self.compare));
        for (row, summary) in rows.iter().zip(summaries.iter()) {
            let done = row.samples.iter().filter(|v| v.finished).count();
            let label = if running && done < row.samples.len() {
                format!("{} · 第 {}/{} 轮", row.title, done + 1, row.samples.len())
            } else {
                row.title.clone()
            };
            grid = grid.child(metric_line(&label, Some(summary), Some(&best), self.compare));
            if !self.compare
                && let Some(error) = row.samples.iter().rev().find_map(|v| v.error.as_ref())
            {
                grid = grid.child(line(error, 12., t.err));
            }
        }
        body = body.child(grid);
        if self.compare {
            for row in rows {
                let result = &row.samples[0];
                body = body
                    .child(group(&row.title))
                    .child(if let Some(error) = &result.error {
                        line(error, 13., t.err)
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
                body = body.child(metric_line("模型 · 轮次", None, None, false));
                for row in rows {
                    for (i, v) in row.samples.iter().enumerate() {
                        let label = format!("{} · {}", row.title, i + 1);
                        body = body.child(if let Some(error) = &v.error {
                            widgets::row(&label, line(error, 12., t.err).max_w(relative(0.6)))
                        } else {
                            metric_line(&label, Some(v), None, false)
                        });
                    }
                }
            }
        }
        body
    }
}

struct BestMetrics {
    first: Option<u64>,
    max_first: u64,
    visible: Option<u64>,
    rate: Option<f64>,
    max_rate: f64,
    total: Option<u64>,
}

fn service_brand_key(p: &application::Preferences, svc: &application::Service) -> String {
    if svc.endpoint.starts_with("plugin:") {
        return p
            .find_plugin_llm(svc)
            .map(|(ext, _)| {
                ext.credential_provider
                    .clone()
                    .unwrap_or_else(|| ext.provider.clone())
            })
            .unwrap_or_else(|| "plugin".into());
    }
    if svc.endpoint.starts_with("acp:") {
        return p
            .find_acp_provider(svc)
            .map(|cp| cp.kind.clone())
            .unwrap_or_else(|| svc.endpoint.clone());
    }
    if let Some(pid) = svc.provider_id.as_deref() {
        return p
            .custom_providers
            .iter()
            .find(|cp| cp.id == pid)
            .map(|cp| cp.kind.clone())
            .unwrap_or_else(|| pid.to_owned());
    }
    services::service_adapter(svc).to_owned()
}

pub(crate) fn service_provider_name(p: &application::Preferences, svc: &application::Service) -> String {
    if let Some(pid) = svc.provider_id.as_deref() {
        if let Some((_, name)) = engine::cloud::PROVIDERS.iter().find(|(id, _)| *id == pid) {
            return (*name).to_owned();
        }
        if let Some(cp) = p.custom_providers.iter().find(|c| c.id == pid) {
            return cp.display_name.clone();
        }
        if let Some((ext, _)) = p.find_plugin_llm(svc) {
            return ext.display_name.clone();
        }
    }
    let adapter = services::service_adapter(svc);
    engine::cloud::PROVIDERS
        .iter()
        .find(|(id, _)| services::provider_adapter(id) == Some(adapter) || *id == adapter)
        .map(|(_, name)| (*name).to_owned())
        .unwrap_or_else(|| adapter.to_owned())
}

fn metric_line(
    label: &str,
    sample: Option<&Measurement>,
    best: Option<&BestMetrics>,
    compare: bool,
) -> View {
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
    let first_ratio = sample
        .and_then(|v| v.first)
        .zip(best.map(|b| b.max_first))
        .map(|(cur, max)| (cur as f32 / max as f32).clamp(0.06, 1.0));
    let rate_ratio = sample
        .and_then(|v| v.rate)
        .zip(best.map(|b| b.max_rate))
        .map(|(cur, max)| (cur as f32 / max as f32).clamp(0.06, 1.0));
    let mut grid = view()
        .flex_row()
        .items_center()
        .min_h(px(40.))
        .gap(px(6.))
        .py(px(5.))
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .child(line(label, 13., t.fg).truncate()),
        );
    for (i, v) in values.into_iter().enumerate() {
        if compare && (i == 1 || i == 4) {
            continue;
        }
        let is_best = sample.zip(best).is_some_and(|(m, b)| match i {
            0 => m.first.is_some() && m.first == b.first,
            1 => m.visible.is_some() && m.visible == b.visible,
            2 => m.rate.zip(b.rate).is_some_and(|(a, bm)| (a - bm).abs() < 0.01),
            3 => m.total.is_some() && m.total == b.total,
            _ => false,
        });
        let col_bar = match i {
            0 => first_ratio,
            2 => rate_ratio,
            _ => None,
        };
        grid = grid.child(
            view()
                .items_end()
                .gap(px(3.))
                .w(relative(if compare { 0.17 } else { 0.133 }))
                .child(
                    line(v, 12., if is_best { t.fg } else { t.muted })
                        .when(is_best, |el| el.font_weight(FontWeight::SEMIBOLD)),
                )
                .when_some(col_bar, |cell, r| {
                    cell.child(
                        view()
                            .h(px(3.))
                            .w_full()
                            .rounded_full()
                            .bg(t.strong_bg())
                            .child(
                                view()
                                    .h_full()
                                    .w(relative(r))
                                    .rounded_full()
                                    .bg(rgb(if is_best { t.accent } else { t.subtle })),
                            ),
                    )
                }),
        )
    }
    grid
}
fn table(rows: &[ResultRow]) -> String {
    let mut result = crate::i18n::t(
        "供应商\t模型\t首字(毫秒)\t正文首字(毫秒)\ttoken/秒\t总耗时(毫秒)\t输出token\t失败轮数",
    )
    .into_owned();
    let sanitize = |raw: &str| {
        let mut s = raw.replace(['\t', '\r', '\n'], " ");
        if s.trim_start().starts_with(['=', '+', '-', '@']) {
            s.insert(0, '\'');
        }
        s
    };
    for row in rows {
        let s = row.summary();
        let cell = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_default();
        let prov = sanitize(&row.provider);
        let title = sanitize(&row.title);
        result.push_str(&format!(
            "\n{prov}\t{title}\t{}\t{}\t{}\t{}\t{}\t{}",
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
                provider: "自定义".into(),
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
        provider: "测试供应商".into(),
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
    assert!(table(&[row]).contains("\n测试供应商\t'=demo\t45\t"));
}
