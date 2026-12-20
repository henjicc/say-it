use crate::{
    application::{LocalModelMode, Polish, SpeechModel},
    engine::Model,
    packs::{Command, Pack},
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

const TYPES: [&str; 3] = ["语音识别", "听写整理", "标点补全"];
const HINTS: [&str; 3] = [
    "把声音转成文字，至少装一个",
    "给识别出的文字去口误、纠错、分段，可选",
    "给不带标点的识别结果补标点，可选",
];
const DOWNLOAD: &str = "M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5";

fn describe(pack: Pack) -> (usize, &'static str) {
    match pack {
        Pack::Speech(SpeechModel::Cohere) => (
            0,
            "高精度 14 语种本地识别，自带标点、听写自动去口水词，支持逐字时间和文稿对齐，不支持热词。",
        ),
        Pack::Speech(SpeechModel::Qwen17) => (
            0,
            "自带标点，支持热词和上下文，仅提供分段时间，可按句对齐。",
        ),
        Pack::Speech(SpeechModel::CohereNano) => (
            0,
            "轻量 14 语种本地识别，纯处理器也流畅，自带标点、去口水词与逐字时间，支持字幕与文稿对齐。",
        ),
        Pack::Speech(SpeechModel::Qwen06) => (
            0,
            "1.7B 的轻量版，显存小也能跑，支持热词和上下文，仅提供分段时间，可按句对齐。",
        ),
        Pack::Speech(SpeechModel::FunAsr) => (
            0,
            "没有显卡时的首选，速度快，带逐字时间、能生成字幕，不带标点。",
        ),
        Pack::Speech(SpeechModel::SenseVoice) => (
            0,
            "多语种识别，还能听粤语、日语和韩语，带逐字时间、能生成字幕，不带标点。",
        ),
        Pack::Speech(SpeechModel::Paraformer) => (0, "边说边出字，适合实时字幕，准确率较低。"),
        Pack::Text(Polish::Light) => (
            1,
            "轻量本地听写整理，去口误、补标点、自动分段并保留疑问句，速度极快。",
        ),
        Pack::Text(Polish::Balanced) => (
            1,
            "均衡高精度本地听写整理，去口误、同音纠错与长段重组更稳。",
        ),
        Pack::Text(Polish::Large) => (
            1,
            "旗舰级本地听写整理，复杂口误改口、语境纠错与长段忠实度最高。",
        ),
        Pack::Punctuation => (2, "给不带标点的识别结果自动补标点。"),
    }
}
pub(crate) fn bytes(n: u64) -> String {
    if n < 1_048_576 {
        return format!("{:.1} KB", n as f64 / 1024.);
    }
    let mb = n as f64 / 1_048_576.;
    if mb >= 1024. {
        format!("{:.2} GB", mb / 1024.)
    } else {
        format!("{mb:.1} MB")
    }
}
fn mode(s: Studio, pack: Pack) -> LocalModelMode {
    s.prefs.with(|p| {
        p.local_model_modes
            .get(pack.manifest().id.as_str())
            .copied()
            .unwrap_or_default()
    })
}

fn mode_index(value: LocalModelMode) -> usize {
    match value {
        LocalModelMode::Off => 0,
        LocalModelMode::OnDemand => 1,
        LocalModelMode::Pinned => 2,
    }
}

pub fn item(s: Studio, pack: Pack, recommended: bool) -> View {
    let t = theme();
    let manager = s.downloads;
    let prefs = s.prefs.get_untracked();
    let manifest = pack.manifest_for(&prefs);
    let external_manifest = pack.has_external_manifest(&prefs);
    let size = pack.size_for(&prefs);
    let progress = computed(move || manager.progress.get().filter(|p| p.pack == pack));
    let active = computed(move || progress.get().map(|p| p.command));
    let status = computed(move || pack.status(s.available.get()));
    let present = computed(move || s.prefs.with(|p| pack.directory_present(p)));
    view()
        .flex_col()
        .py(px(12.))
        .gap(px(5.))
        .child(
            view()
                .flex_row()
                .items_center()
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
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    line(&manifest.name, 13., t.fg).font_weight(FontWeight::MEDIUM),
                                )
                                .child(line(format!("v{}", manifest.version), 12., t.muted))
                                .child(line(bytes(size), 12., t.muted))
                                .child(when(
                                    move || recommended,
                                    move || line("推荐", 11., t.accent),
                                )),
                        )
                        .child(line(describe(pack).1, 12., t.muted))
                        .child(when(
                            move || status.get() == Model::Legacy,
                            move || line("已安装旧版，仅支持润色", 12., t.muted),
                        )),
                )
                .child(dynamic(move || {
                    if let Some(cmd) = active.get() {
                        return view()
                            .flex_row()
                            .items_center()
                            .child(button(
                                if cmd == Command::Pause {
                                    "继续"
                                } else {
                                    "暂停"
                                },
                                false,
                                move || {
                                    manager.command(if cmd == Command::Pause {
                                        Command::Run
                                    } else {
                                        Command::Pause
                                    })
                                },
                            ))
                            .child(button("取消", false, move || {
                                manager.command(Command::Cancel)
                            }))
                            .disabled(move || cmd == Command::Cancel);
                    }
                    if manager.queued.with(|q| q.contains(&pack)) {
                        return view().child(line("排队中", 12., t.muted));
                    }
                    if status.get() == Model::Current {
                        let missing =
                            matches!(pack, Pack::Text(_)) && !s.available.get().text_engine;
                        return view().child(line(
                            if missing {
                                "缺少整理引擎"
                            } else if present.get() {
                                "已下载"
                            } else {
                                "已就绪"
                            },
                            12.,
                            if missing { RED } else { t.success },
                        ));
                    }
                    if present.get() {
                        return view().child(line("已下载，版本待校验", 12., t.muted));
                    }
                    if external_manifest {
                        return view().child(line(
                            "正式版模型未完整安装，请在正式版更新",
                            12.,
                            t.muted,
                        ));
                    }
                    let label = if status.get() == Model::Legacy {
                        "更新"
                    } else {
                        "下载"
                    };
                    action(label, move || manager.download(&[pack]))
                        .child(glyph(DOWNLOAD, t.accent, 14.))
                        .child(line(label, 12., t.accent))
                        .disabled(move || manager.progress.get().is_some())
                        .opacity(move || {
                            if manager.progress.get().is_some() {
                                0.45_f32
                            } else {
                                1.
                            }
                        })
                })),
        )
        .child(when(
            move || status.get() == Model::Current,
            move || {
                let selected = computed(move || mode(s, pack));
                view()
                    .mt(px(6.))
                    .child(segments(
                        &["关闭", "按需", "常驻"],
                        move || mode_index(selected.get()),
                        move |id| {
                            let next = match id {
                                0 => LocalModelMode::Off,
                                2 => LocalModelMode::Pinned,
                                _ => LocalModelMode::OnDemand,
                            };
                            s.prefs.update(|p| {
                                p.local_model_modes.insert(pack.manifest().id.clone(), next);
                            });
                        },
                    ))
                    .w(px(210.))
                    .child(dynamic(move || {
                        let _ = s.residency_rev.get();
                        let mode = selected.get();
                        if mode == LocalModelMode::Off {
                            return view().into_element();
                        }
                        let ready = crate::engine::residency::is_ready(pack);
                        let Some(text) = (match (mode, ready) {
                            (LocalModelMode::Pinned, true) => Some("已常驻内存"),
                            (LocalModelMode::OnDemand, true) => Some("已加载待命"),
                            _ => None,
                        }) else {
                            return view().into_element();
                        };
                        line(text, 11., theme().muted).mt(px(4.)).into_element()
                    }))
            },
        ))
        .child(when(
            move || active.get().is_some(),
            move || {
                let count = move || progress.get().map_or(0, |p| p.bytes);
                entrance(
                    view()
                        .gap(px(4.))
                        .child(
                            view().h(px(4.)).rounded(px(2.)).bg(rgb(t.well)).child(
                                view()
                                    .h_full()
                                    .rounded(px(2.))
                                    .bg(rgb(t.accent))
                                    .transition()
                                    .duration(duration(100.))
                                    .w(move || {
                                        Length::from(relative(count() as f32 / size as f32))
                                    }),
                            ),
                        )
                        .child(
                            text(move || {
                                format!(
                                    "{} / {}    {:.0}%",
                                    bytes(count()),
                                    bytes(size),
                                    100. * count() as f64 / size as f64
                                )
                            })
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.muted)),
                        ),
                    0.,
                )
            },
        ))
        .child(dynamic(move || {
            view().when_some(
                manager.error.get().filter(|(p, _)| *p == pack),
                |v, (_, e)| v.child(line(e, 12., RED)),
            )
        }))
}

pub fn list(s: Studio, pro: bool) -> View {
    let t = theme();
    if !pro {
        let (speech, polish, hint) = crate::engine::residency::recommend();
        let recommended = [speech, polish].into_iter().flatten().collect::<Vec<_>>();
        let has_recommendation = { recommended.iter().any(|pack| Pack::ALL.contains(pack)) };
        let mut recommendation = view();
        if !recommended.is_empty() {
            let prefs = s.prefs.get_untracked();
            let footprint = recommended
                .iter()
                .map(|pack| pack.size_for(&prefs))
                .sum::<u64>();
            let mut card = group("推荐给这台电脑").child(line(hint, 12., t.muted));
            for pack in recommended.iter().copied() {
                card = card
                    .child(line(TYPES[describe(pack).0], 12., t.muted))
                    .child(item(s, pack, true));
            }
            recommendation =
                card.child(line(format!("合计约占 {}", bytes(footprint)), 12., t.muted));
        }
        return view()
            .child(recommendation)
            .child(group("全部模型"))
            .children(TYPES.into_iter().enumerate().map(move |(i, name)| {
                let open = signal(!has_recommendation);
                view()
                    .child(row(
                        name,
                        dynamic(move || {
                            tool(
                                if open.get() { "收起" } else { "展开" },
                                if open.get() { DOWN } else { NEXT },
                                move || open.update(|b| *b = !*b),
                            )
                        }),
                    ))
                    .child(when(
                        move || open.get(),
                        move || {
                            let content = view().child(line(HINTS[i], 12., t.muted));
                            entrance(
                                content.children(
                                    Pack::ALL
                                        .into_iter()
                                        .filter(|p| describe(*p).0 == i)
                                        .map(|p| item(s, p, false)),
                                ),
                                0.,
                            )
                        },
                    ))
            }));
    }
    #[cfg(windows)]
    let initial = if s.preview {
        match std::env::args().nth(11).as_deref() {
            Some("polishpacks") => 1,
            Some("punctuation") => 2,
            _ => 0,
        }
    } else {
        0
    };
    #[cfg(not(windows))]
    let initial = 0;
    let initial = s
        .downloads
        .progress
        .get_untracked()
        .map_or(initial, |p| describe(p.pack).0);
    let kind = signal(initial);
    let filter = signal(0usize);
    view()
        .flex_col()
        .items_start()
        .gap(px(12.))
        .child(view().w(px(234.)).max_w(relative(1.)).child(segments(
            &TYPES,
            move || kind.get(),
            move |id| kind.set(id),
        )))
        .child(dynamic(move || line(HINTS[kind.get()], 12., t.muted)))
        .child(when(
            move || kind.get() == 0,
            move || {
                view().w(px(350.)).max_w(relative(1.)).child(segments(
                    &["全部", "能生成字幕", "支持热词", "纯处理器可用"],
                    move || filter.get(),
                    move |id| filter.set(id),
                ))
            },
        ))
        .child(dynamic(move || {
            let models = s.available.get();
            let category = kind.get();
            let items = Pack::ALL
                .into_iter()
                .filter(|&p| {
                    describe(p).0 == category
                        && (category != 0
                            || match filter.get() {
                                1 => p.manifest().word_timing(),
                                2 => p.manifest().hotwords(),
                                3 => matches!(
                                    p,
                                    Pack::Speech(
                                        SpeechModel::Paraformer
                                            | SpeechModel::FunAsr
                                            | SpeechModel::SenseVoice
                                            | SpeechModel::CohereNano
                                    )
                                ),
                                _ => true,
                            })
                })
                .collect::<Vec<_>>();
            let mut body = view().w_full();
            if items.is_empty() {
                body = body.child(group("没有符合筛选条件的模型"))
            }
            for (ready, label) in [(true, "已下载"), (false, "可下载")] {
                let group_items = items
                    .iter()
                    .copied()
                    .filter(|p| {
                        let downloaded = p.status(models) == Model::Current
                            || s.prefs.with(|prefs| p.directory_present(prefs));
                        downloaded == ready
                    })
                    .collect::<Vec<_>>();
                if !group_items.is_empty() {
                    body = body
                        .child(group(label))
                        .children(group_items.into_iter().map(|p| item(s, p, false)))
                }
            }
            entrance(body, 0.)
        }))
}
