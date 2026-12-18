use super::*;
use engine::cloud::{self, PROVIDERS};

pub const FIRST: usize = 4;
pub fn provider(tab: usize) -> Option<(&'static str, &'static str)> {
    PROVIDERS.get(tab.checked_sub(FIRST)?).copied()
}
fn url(id: &str) -> &'static str {
    match id {
        "bailian" => "https://bailian.console.aliyun.com/cn-beijing?tab=globalset#/efm/api_key",
        "volcengine" => "https://console.volcengine.com/speech/new/setting/apikeys",
        "siliconflow" => "https://cloud.siliconflow.cn/account/ak",
        "llm-groq" => "https://console.groq.com/keys",
        "llm-gemini" => "https://aistudio.google.com/app/apikey",
        "llm-bigmodel" => "https://open.bigmodel.cn/usercenter/apikeys",
        "llm-deepseek" => "https://platform.deepseek.com/api_keys",
        "llm-mimo" => "https://platform.xiaomimimo.com/",
        "llm-minimax" => "https://platform.minimaxi.com/console/access?tab=api-keys",
        _ => unreachable!(),
    }
}
pub(crate) fn api_key(
    s: Studio,
    owner: String,
    account: String,
    builtin: Option<&'static str>,
) -> View {
    let id = stored(owner);
    let account = stored(account);
    let t = theme();
    let draft = signal(String::new());
    let generation = signal(0u64);
    let visible = signal(false);
    let field = element_ref();
    let reveal = signal(String::new());
    let saved = move || s.prefs.with(|p| p.asr_keys.contains(&id.get()));
    let commit = move || {
        let key = zeroize::Zeroizing::new(draft.get_untracked());
        if key.trim().is_empty() {
            return;
        }
        generation.update(|n| *n += 1);
        let mut next = s.prefs.get_untracked();
        next.asr_keys.insert(id.get());
        match services::save_credential(s, next, &account.get(), key.trim()) {
            Ok(()) => {
                draft.set(String::new());
                visible.set(false);
            }
            Err(e) => s.message.set(e),
        }
    };
    view()
        .flex_row()
        .min_h(px(42.))
        .items_center()
        .gap(px(8.))
        .child(line("API Key", 13.5, t.fg))
        .when_some(builtin, |v, id| {
            v.child(
                action("获取密钥", move || {
                    spawn(async move {
                        if !nsh_core::element::open_url(url(id)).await {
                            s.message.set("无法打开密钥页面".into())
                        }
                    });
                })
                .px(px(3.))
                .child(line("获取密钥 ↗", 12., t.accent)),
            )
        })
        .child(view().flex_1())
        .child(
            view()
                .relative()
                .justify_center()
                .min_w(px(110.))
                .w(px(256.))
                .child(
                    editor(
                        "API Key",
                        move || {
                            if saved() {
                                "••••••••••••••••".to_owned()
                            } else {
                                "粘贴 API Key".to_owned()
                            }
                        },
                        32.,
                        move || {
                            if visible.get() && !reveal.with(String::is_empty) {
                                reveal.get()
                            } else {
                                draft.get()
                            }
                        },
                        move |v| {
                            if !reveal.with_untracked(String::is_empty) {
                                return;
                            }
                            draft.set(v.to_owned());
                            generation.update(|n| *n += 1);
                            let token = generation.get_untracked();
                            spawn(async move {
                                timer(std::time::Duration::from_millis(650)).await;
                                if generation.get_untracked() == token {
                                    commit()
                                }
                            });
                        },
                    )
                    .element_ref(&field)
                    .masked(move || !visible.get())
                    .readonly(move || s.mode_locked() || !reveal.with(String::is_empty))
                    .on_blur(move || {
                        commit();
                        visible.set(false);
                        reveal.set(String::new());
                    })
                    .pr(px(40.))
                    .text_size(px(13.)),
                )
                .child(
                    tool(
                        "显示或隐藏密钥",
                        "M2 12Q6 4 12 4T22 12Q18 20 12 20T2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
                        move || {
                            if visible.get_untracked() {
                                visible.set(false);
                                reveal.set(String::new());
                                return;
                            }
                            if !draft.with_untracked(String::is_empty) {
                                visible.set(true);
                                field.focus();
                                return;
                            }
                            if untracked(saved) && !s.preview {
                                match services::credential(services::directory(), &account.get()) {
                                    Ok(Some(v)) => {
                                        reveal.set(v);
                                        visible.set(true);
                                        field.focus();
                                        spawn(async move {
                                            timer(std::time::Duration::from_secs(10)).await;
                                            reveal.set(String::new());
                                            visible.set(false);
                                        });
                                    }
                                    _ => s.message.set("无法读取已保存的密钥".into()),
                                }
                            }
                        },
                    )
                    .absolute()
                    .right(px(5.)),
                ),
        )
}
fn matches(m: &cloud::registry::ModelInfo, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    m.label.to_lowercase().contains(&q) || m.id.to_lowercase().contains(&q)
}
fn model_row(s: Studio, m: &'static cloud::registry::ModelInfo) -> View {
    let t = theme();
    let disabled =
        move || s.mode_locked() || !s.prefs.with(|p| p.asr_keys.contains(&m.provider_id));
    view()
        .flex_row()
        .items_center()
        .min_h(px(42.))
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .rounded(px(6.))
        .hover(move |v| v.bg(rgb(t.hover)))
        .opacity(move || if disabled() { 0.5_f32 } else { 1. })
        .child(
            line(&m.label, 13.5, t.fg)
                .truncate()
                .min_w(px(0.))
                .flex_1()
                .tooltip(line(&m.label, 13., t.fg)),
        )
        .child(
            view()
                .bg(rgb(t.soft))
                .rounded(px(4.))
                .px(px(6.))
                .py(px(2.))
                .child(line(
                    if m.category == "realtime" {
                        "实时"
                    } else {
                        "非实时"
                    },
                    11.,
                    t.muted,
                )),
        )
        .child(
            switch(
                &m.label,
                move || s.prefs.with(|p| p.visible_asr(m)),
                move || {
                    if !untracked(disabled) {
                        s.prefs.update(|p| {
                            p.asr_visibility.insert(m.id.clone(), !p.visible_asr(m));
                        })
                    }
                },
            )
            .disabled(disabled),
        )
}
pub fn panel(s: Studio, tab: usize, all: bool) -> View {
    let (id, _) = provider(tab).expect("供应商目录");
    let t = theme();
    let query = signal(String::new());
    let category = signal(0usize);
    let translation_count = cloud::translations().filter(|m| m.provider == id).count();
    let select = !all && translation_count > 0;
    let count = move || {
        s.prefs.with(|p| {
            cloud::models()
                .filter(|m| m.provider_id == id && !p.visible_asr(m))
                .count()
        })
    };
    let filter = signal(usize::from(all && untracked(count) == 0));
    let multiple = cloud::models().filter(|m| m.provider_id == id).count() > 1;
    let both = cloud::models().any(|m| m.provider_id == id && m.category == "realtime")
        && cloud::models().any(|m| m.provider_id == id && m.category == "file");
    let sections = move || {
        let q = query.get();
        let which = filter.get();
        let list = cloud::models()
            .filter(|m| {
                m.provider_id == id
                    && matches(m, &q)
                    && if all {
                        match which {
                            0 => !s.prefs.with(|p| p.visible_asr(m)),
                            2 => m.category == "realtime",
                            3 => m.category == "file",
                            _ => true,
                        }
                    } else {
                        !q.trim().is_empty() || s.prefs.with(|p| p.visible_asr(m))
                    }
            })
            .collect::<Vec<_>>();
        if list.is_empty() {
            return view()
                .pt(px(14.))
                .child(line("没有匹配的模型", 13., t.muted));
        }
        view().children(list.into_iter().map(move |m| model_row(s, m)))
    };
    view()
        .when(!all, |v| {
            v.child(api_key(s, id.into(), cloud::account(id), Some(id)))
        })
        .child(
            view()
                .flex_row()
                .gap(px(10.))
                .items_center()
                .mt(px(if all { 0. } else { 28. }))
                .when(select, |v| {
                    v.child(dynamic(move || {
                        let n = s.prefs.with(|p| {
                            cloud::models()
                                .filter(|m| m.provider_id == id && p.visible_asr(m))
                                .count()
                        });
                        let shown = s.prefs.with(|p| {
                            cloud::translations()
                                .filter(|m| {
                                    m.provider == id
                                        && p.asr_visibility.get(m.id).copied().unwrap_or(true)
                                })
                                .count()
                        });
                        view().w(px(190.)).max_w(relative(0.54)).child(segments(
                            &["全部", &format!("识别 {n}"), &format!("翻译 {shown}")],
                            move || category.get(),
                            move |i| category.set(i),
                        ))
                    }))
                })
                .when(all, |v| {
                    v.child(
                        segments(
                            if both {
                                &["已隐藏", "全部", "实时", "非实时"]
                            } else {
                                &["已隐藏", "全部"]
                            },
                            move || filter.get(),
                            move |i| filter.set(i),
                        )
                        .w(px(if both { 242. } else { 136. })),
                    )
                })
                .child(
                    view()
                        .relative()
                        .justify_center()
                        .min_w(px(0.))
                        .flex_1()
                        .child(
                            editor(
                                "搜索模型",
                                "搜索模型",
                                32.,
                                move || query.get(),
                                move |v| query.set(v.into()),
                            )
                            .text_size(px(13.))
                            .pl(px(36.))
                            .w_full(),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(12.))
                                .pointer_events(PointerEvents::None)
                                .child(glyph(
                                    "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                                    t.faint,
                                    16.,
                                )),
                        ),
                ),
        )
        .child(when(
            move || {
                category.get() != 2
                    && (query.with(|v| v.trim().is_empty())
                        || cloud::models().any(|m| m.provider_id == id && matches(m, &query.get())))
            },
            move || {
                view()
                    .when(!all, |v| {
                        v.child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .pt(px(24.))
                                .pb(px(4.))
                                .child(group("识别模型").pt(px(0.)).pb(px(0.)))
                                .child(when(
                                    move || multiple || count() > 0,
                                    move || {
                                        action("添加模型", move || {
                                            s.modal.set(Some((Page::Models, tab + PROVIDERS.len())))
                                        })
                                        .disabled(move || {
                                            !s.prefs.with(|p| p.asr_keys.contains(id))
                                        })
                                        .child(
                                            text(move || {
                                                if count() == 0 {
                                                    "＋ 添加模型".into()
                                                } else {
                                                    format!("＋ 添加模型 · {}", count())
                                                }
                                            })
                                            .font_family(FONT)
                                            .text_color(rgb(t.muted))
                                            .text_size(px(12.)),
                                        )
                                    },
                                )),
                        )
                    })
                    .child(dynamic(sections))
            },
        ))
        .when(select, |v| {
            v.child(when(
                move || {
                    category.get() != 1
                        && cloud::translations().any(|m| {
                            m.provider == id
                                && m.label
                                    .to_lowercase()
                                    .contains(&query.get().trim().to_lowercase())
                        })
                },
                move || {
                    view()
                        .child(group("翻译模型").pt(px(32.)))
                        .child(dynamic(move || {
                            let needle = query.get().trim().to_lowercase();
                            view().children(
                                cloud::translations()
                                    .filter(|m| {
                                        m.provider == id && m.label.to_lowercase().contains(&needle)
                                    })
                                    .map(|m| {
                                        let disabled = move || {
                                            s.mode_locked()
                                                || !s.prefs.with(|p| p.asr_keys.contains(id))
                                        };
                                        let checked = move || {
                                            s.prefs.with(|p| {
                                                p.asr_visibility.get(m.id).copied().unwrap_or(true)
                                            })
                                        };
                                        row(
                                            m.label,
                                            switch(m.label, checked, move || {
                                                let value = !untracked(checked);
                                                s.prefs.update(|p| {
                                                    p.asr_visibility.insert(m.id.into(), value);
                                                })
                                            })
                                            .disabled(disabled),
                                        )
                                        .opacity(move || if disabled() { 0.5_f32 } else { 1. })
                                    }),
                            )
                        }))
                },
            ))
        })
        .when(!all && id == "bailian", |v| v.child(advanced(s)))
}
pub fn directory(s: Studio) -> View {
    view()
        .child(group("模型来源"))
        .children(
            PROVIDERS
                .into_iter()
                .enumerate()
                .map(move |(i, (_, name))| {
                    row(
                        name,
                        button("配置", false, move || {
                            s.modal.set(Some((Page::Models, FIRST + i)))
                        }),
                    )
                }),
        )
}

pub fn brand(id: &str, size: f32) -> View {
    static ICONS: std::sync::LazyLock<std::collections::HashMap<String, [String; 2]>> =
        std::sync::LazyLock::new(|| {
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/providers.json")))
                .expect("SDK 供应商图标")
        });
    let v = view().size(px(size)).flex_none();
    if let Some(pair) = ICONS.get(id) {
        v.child(
            svg(nsh_core::element::ImageSrc::svg_markup(
                &pair[usize::from(dark())],
            ))
            .size(px(size)),
        )
    } else {
        v.child(icon(Page::Models, theme().muted, size))
    }
}
fn advanced(s: Studio) -> View {
    let t = theme();
    let open = signal(false);
    let noise = signal(s.prefs.with_untracked(|p| {
        p.bailian
            .speech_noise_threshold
            .map(|n| n.to_string())
            .unwrap_or_default()
    }));
    let apply = move || {
        let value = noise.get_untracked();
        let value = if value.trim().is_empty() {
            None
        } else if let Some(n) = value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| (-1.0..=1.0).contains(n))
        {
            Some(n)
        } else {
            s.message.set("噪声阈值须在 -1 到 1 之间，或留空".into());
            noise.set(s.prefs.with_untracked(|p| {
                p.bailian
                    .speech_noise_threshold
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            }));
            return;
        };
        s.prefs.update(|p| p.bailian.speech_noise_threshold = value);
    };
    let semantic = move || s.prefs.with(|p| p.bailian.semantic_punctuation_enabled);
    view()
        .mt(px(32.))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            action("识别高级设置", move || open.update(|v| *v = !*v))
                .h(px(44.))
                .px(px(0.))
                .justify_between()
                .child(line("识别高级设置", 13., t.fg))
                .child(dynamic(move || {
                    view().child(glyph(
                        if open.get() {
                            "M6 15l6-6 6 6"
                        } else {
                            "M6 9l6 6 6-6"
                        },
                        t.muted,
                        14.,
                    ))
                })),
        )
        .child(when(
            move || open.get(),
            move || {
                slide(
                    view()
                        .child(row(
                            "语种提示",
                            view().flex_row().gap(px(12.)).children(
                                [("zh", "中文"), ("en", "英文"), ("ja", "日文")].map(
                                    move |(code, name)| {
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .child(checkbox(
                                                name,
                                                move || {
                                                    s.prefs.with(|p| {
                                                        p.bailian
                                                            .language_hints
                                                            .iter()
                                                            .any(|v| v == code)
                                                    })
                                                },
                                                move || {
                                                    s.prefs.update(|p| {
                                                        let hints = &mut p.bailian.language_hints;
                                                        if hints.iter().any(|v| v == code) {
                                                            hints.retain(|v| v != code)
                                                        } else {
                                                            hints.push(code.into())
                                                        }
                                                    })
                                                },
                                            ))
                                            .child(line(name, 13., t.fg))
                                    },
                                ),
                            ),
                        ))
                        .child(toggle("语义断句", semantic, move || {
                            s.prefs.update(|p| {
                                p.bailian.semantic_punctuation_enabled =
                                    !p.bailian.semantic_punctuation_enabled
                            })
                        }))
                        .child(panels::slider(
                            "最大静音时长",
                            (200, 6000, 100),
                            1300,
                            move || {
                                s.prefs
                                    .with(|p| p.bailian.max_sentence_silence.unwrap_or(1300) as i32)
                            },
                            move |v| {
                                s.prefs
                                    .update(|p| p.bailian.max_sentence_silence = Some(v as u32))
                            },
                            1,
                            |v| format!("{v} ms"),
                        ))
                        .child(
                            row(
                                "多阈值模式",
                                switch(
                                    "多阈值模式",
                                    move || {
                                        s.prefs.with(|p| p.bailian.multi_threshold_mode_enabled)
                                    },
                                    move || {
                                        s.prefs.update(|p| {
                                            p.bailian.multi_threshold_mode_enabled =
                                                !p.bailian.multi_threshold_mode_enabled
                                        })
                                    },
                                )
                                .disabled(semantic),
                            )
                            .opacity(move || if semantic() { 0.5_f32 } else { 1. }),
                        )
                        .child(toggle(
                            "心跳保活",
                            move || s.prefs.with(|p| p.bailian.heartbeat),
                            move || {
                                s.prefs
                                    .update(|p| p.bailian.heartbeat = !p.bailian.heartbeat)
                            },
                        ))
                        .child(row(
                            "噪声阈值",
                            editor(
                                "噪声阈值",
                                "",
                                32.,
                                move || noise.get(),
                                move |v| noise.set(v.into()),
                            )
                            .w(px(128.))
                            .on_blur(apply),
                        )),
                    -6.,
                    true,
                    180.,
                )
            },
        ))
}
