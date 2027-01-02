use crate::{
    application::{LocalModelMode, Polish, SpeechModel},
    engine::{Model, residency},
    packs::{Command, Pack},
    state::Studio,
    widgets::*,
};
use nsh_core::prelude::*;

const TYPES: [&str; 4] = ["语音识别", "听写整理", "标点补全", "其他"];
const HINTS: [&str; 4] = [
    "把声音转成文字，至少装一个",
    "给识别出的文字去口误、纠错、分段，可选",
    "给不带标点的识别结果补标点，可选",
    "通过 .sayit 模型包安装的扩展本地模型",
];
const DOWNLOAD: &str = "M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5";

fn pack_category(pack: Pack) -> usize {
    match pack {
        Pack::Speech(_) => 0,
        Pack::Text(_) => 1,
        Pack::Punctuation => 2,
    }
}

fn describe(pack: Pack, unified_memory: bool) -> &'static str {
    match pack {
        Pack::Speech(SpeechModel::Cohere) => {
            "高精度 14 语种本地识别，自带标点、听写自动去口水词，支持逐字时间和文稿对齐，不支持热词。"
        }
        Pack::Speech(SpeechModel::Qwen17) => {
            "自带标点，支持热词和上下文，仅提供分段时间，可按句对齐。"
        }
        Pack::Speech(SpeechModel::CohereNano) => {
            "轻量 14 语种本地识别，纯处理器也流畅，自带标点、去口水词与逐字时间，支持字幕与文稿对齐。"
        }
        Pack::Speech(SpeechModel::Qwen06) => {
            if unified_memory {
                "1.7B 的轻量版，内存小也能跑，支持热词和上下文，仅提供分段时间，可按句对齐。"
            } else {
                "1.7B 的轻量版，显存小也能跑，支持热词和上下文，仅提供分段时间，可按句对齐。"
            }
        }
        Pack::Speech(SpeechModel::FunAsr) => {
            "没有显卡时的首选，速度快，带逐字时间、能生成字幕，不带标点。"
        }
        Pack::Speech(SpeechModel::SenseVoice) => {
            "多语种识别，还能听粤语、日语和韩语，带逐字时间、能生成字幕，不带标点。"
        }
        Pack::Speech(SpeechModel::Paraformer) => "边说边出字，适合实时字幕，准确率较低。",
        Pack::Text(Polish::Light) => {
            "轻量本地听写整理，去口误、补标点、自动分段并保留疑问句，速度极快。"
        }
        Pack::Text(Polish::Balanced) => {
            "均衡高精度本地听写整理，去口误、同音纠错与长段重组更稳。"
        }
        Pack::Text(Polish::Large) => {
            "旗舰级本地听写整理，复杂口误改口、语境纠错与长段忠实度最高。"
        }
        Pack::Punctuation => "给不带标点的识别结果自动补标点。",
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

fn mode_index(value: LocalModelMode) -> usize {
    match value {
        LocalModelMode::Off => 0,
        LocalModelMode::OnDemand => 1,
        LocalModelMode::Pinned => 2,
    }
}

#[derive(Clone, PartialEq)]
enum UninstallModal {
    Builtin(Pack, String),
    Extra(String, String),
}

#[derive(Clone, PartialEq)]
enum UnpinModal {
    Builtin(Pack, String, LocalModelMode),
    Extra(String, String, LocalModelMode),
}

fn mode_control(
    s: Studio,
    pack: Pack,
    unified_memory: bool,
    unpin_modal: Signal<Option<UnpinModal>>,
) -> View {
    let selected = computed(move || s.prefs.with(|p| pack.mode(p)));
    let apply = move |next, release| {
        s.prefs.update(|p| {
            p.local_model_modes.insert(pack.manifest().id.clone(), next);
        });
        if !s.preview {
            residency::mode_changed(pack, next, release);
        }
    };
    let pinned_hint = if pack == Pack::Punctuation {
        "始终常驻：标点模型一直留在内存中，不因其他程序吃紧而主动释放。"
    } else if unified_memory {
        "始终常驻：模型一直留在统一内存中，不因其他程序吃紧而主动释放。"
    } else {
        "始终常驻：模型一直留在显存/内存中，不因其他程序吃紧而主动释放。"
    };
    let on_demand_hint = if unified_memory {
        "智能按需：统一内存充裕时后台自动待命以秒出字；其他软件内存吃紧时自动释放让路，空闲后自动恢复。"
    } else {
        "智能按需：显存与内存充裕时后台自动待命以秒出字；玩游戏或其他软件吃紧时自动释放让路，空闲后自动恢复。"
    };
    let hints = [
        "停用该模型，不出现在可用模型列表中",
        on_demand_hint,
        pinned_hint,
    ];
    let modes = model_modes(
        hints,
        move || mode_index(selected.get()),
        move |id| {
            let next = [
                LocalModelMode::Off,
                LocalModelMode::OnDemand,
                LocalModelMode::Pinned,
            ][id];
            if selected.get_untracked() == next {
                return;
            }
            if selected.get_untracked() == LocalModelMode::Pinned {
                unpin_modal.set(Some(UnpinModal::Builtin(
                    pack,
                    pack.manifest().name.clone(),
                    next,
                )));
            } else {
                apply(next, false);
            }
        },
    );
    view().flex_none().child(modes)
}

fn warn_color() -> u32 {
    if dark() { 0xfbbf24 } else { 0xd97706 }
}

fn format_gb(mb: u64) -> String {
    let gb = mb as f64 / 1024.0;
    if (gb - gb.round()).abs() < 0.05 {
        format!("{} GB", gb.round() as u64)
    } else {
        format!("{gb:.1} GB")
    }
}

fn status_line(s: Studio, pack: Pack, unified_memory: bool) -> View {
    use residency::Status::*;
    let mode = s.prefs.with(|p| pack.mode(p));
    let status = s.residency.with(|items| {
        items
            .iter()
            .find(|(kind, _)| *kind == pack)
            .map(|(_, state)| *state)
    });
    let muted = theme().muted;
    let (text, color): (String, u32) = match (mode, status) {
        (LocalModelMode::Off, _) => return view(),
        (LocalModelMode::Pinned, Some(Loading)) => ("正在加载到内存…".into(), theme().accent),
        (LocalModelMode::OnDemand, Some(Loading)) => ("正在后台自动预热…".into(), theme().accent),
        (_, Some(Failed)) => (
            residency::failure_reason(pack)
                .map(|r| format!("常驻加载失败：{r}"))
                .unwrap_or_else(|| "常驻加载失败，请检查模型文件和可用内存。".into()),
            theme().err,
        ),
        (LocalModelMode::Pinned, None) => ("没有功能在用这个模型，暂不加载".into(), muted),
        (LocalModelMode::OnDemand, Some(Ready)) => (
            if unified_memory {
                "已自动待命，其他软件内存吃紧时会自动释放"
            } else {
                "已自动待命，其他软件显存吃紧时会自动释放"
            }
            .into(),
            muted,
        ),
        (LocalModelMode::OnDemand, Some(Yielded)) => (
            if unified_memory {
                "已为其他应用暂让内存，空闲后将自动恢复"
            } else {
                "已为其他应用暂让显存，空闲后将自动恢复"
            }
            .into(),
            warn_color(),
        ),
        _ => return view(),
    };
    view().child(line(text, 12., color))
}

const TRASH_ICON: &str = "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7";

fn item_with_modals(
    s: Studio,
    pack: Pack,
    plan: residency::Recommendation,
    compact: bool,
    uninstall_modal: Signal<Option<UninstallModal>>,
    unpin_modal: Signal<Option<UnpinModal>>,
    uninstalling: Signal<bool>,
) -> View {
    let t = theme();
    let manager = s.downloads;
    let prefs = s.prefs.get_untracked();
    let manifest = pack.manifest_for(&prefs);
    let external_manifest = pack.has_external_manifest(&prefs);
    let size = pack.size_for(&prefs);
    let progress = computed(move || manager.progress_for(pack));
    let active = computed(move || progress.get().map(|p| p.command));
    let status = computed(move || pack.status(s.installed.get()));
    let present = computed(move || {
        status.get() != Model::Current && s.prefs.with_untracked(|p| pack.directory_present(p))
    });
    let online_update = computed(move || {
        let installed = s.installed.get();
        s.prefs
            .with(|p| manager.visible_update_for(pack, p, installed))
    });
    let partial_bytes = computed(move || {
        let _ = manager.partial_rev.get();
        if active.get().is_some() {
            0
        } else if status.get() == Model::Current {
            online_update
                .get()
                .map(|u| pack.partial_bytes_for_version(&u.version))
                .unwrap_or(0)
        } else {
            s.prefs.with_untracked(|p| pack.partial_bytes(p))
        }
    });
    let pack_name = manifest.name.clone();
    let cur_version = computed(move || {
        let _ = s.installed.get();
        let _ = manager.partial_rev.get();
        s.prefs.with(|p| pack.manifest_for(p).version.clone())
    });
    let cur_size = computed(move || {
        let _ = s.installed.get();
        let _ = manager.partial_rev.get();
        s.prefs.with(|p| pack.size_for(p))
    });
    let name_for_cur = pack_name.clone();
    let name_for_pre = pack_name;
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
                        .transition()
                        .duration(duration(FAST))
                        .opacity(move || {
                            if s.prefs.with(|p| pack.mode(p)) == LocalModelMode::Off {
                                0.55_f32
                            } else {
                                1.
                            }
                        })
                        .gap(px(4.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    line(&manifest.name, 13.5, t.fg)
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(dynamic(move || {
                                    let ver_now = cur_version.get();
                                    if let Some(upd) = online_update.get() {
                                        line(
                                            format!("v{ver_now} → v{}", upd.version),
                                            12.,
                                            t.accent,
                                        )
                                    } else {
                                        line(format!("v{ver_now}"), 12., t.muted)
                                    }
                                }))
                                .child(dynamic(move || line(bytes(cur_size.get()), 12., t.muted)))
                                .child(when(
                                    move || plan.picks.contains(&Some(pack)),
                                    move || {
                                        view()
                                            .rounded(px(4.))
                                            .bg(rgb(t.soft))
                                            .px(px(8.))
                                            .py(px(1.))
                                            .child(line("推荐", 11., t.accent))
                                    },
                                )),
                        )
                        .when(!compact, |v| {
                            v.child(line(describe(pack, plan.unified_memory), 12., t.muted))
                        })
                        .when_some(plan.insufficient(pack), |v, gb| {
                            let text = if plan.unified_memory {
                                if cfg!(target_os = "macos") {
                                    if matches!(pack, Pack::Text(_)) {
                                        format!(
                                            "这台 Mac 的内存偏小，显卡最多可用 {}，建议至少 {gb} GB",
                                            format_gb(plan.gpu_mb)
                                        )
                                    } else {
                                        "这台 Mac 的内存偏小，能用，但可能比较慢".to_owned()
                                    }
                                } else if matches!(pack, Pack::Text(_)) {
                                    format!("这台电脑的统一内存不够，建议至少 {gb} GB 统一内存")
                                } else {
                                    "这台电脑的统一内存偏小，能用，但可能比较慢".to_owned()
                                }
                            } else if matches!(pack, Pack::Text(_)) {
                                format!("这台电脑的显卡不够，建议至少 {gb} GB 显存")
                            } else {
                                "这台电脑的显存偏小，能用，但可能比较慢".to_owned()
                            };
                            v.child(line(text, 12., warn_color()))
                        })
                        .child(when(
                            move || status.get() == Model::Legacy,
                            move || line("已安装旧版，仅支持润色", 12., warn_color()),
                        )),
                )
                .child(dynamic(move || {
                    if let Some(cmd) = active.get() {
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(button(
                                if cmd == Command::Pause {
                                    "暂停中…"
                                } else {
                                    "暂停"
                                },
                                false,
                                move || manager.pause_pack(pack),
                            ))
                            .child(button("取消", false, move || {
                                manager.cancel_pack(pack)
                            }))
                            .disabled(move || cmd != Command::Run);
                    }
                    if manager.queued.with(|q| q.contains(&pack)) {
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(line("排队中", 12., t.muted))
                            .child(button("取消", false, move || {
                                manager.cancel_queued(pack)
                            }));
                    }
                    if status.get() == Model::Current {
                        let missing =
                            matches!(pack, Pack::Text(_)) && !s.installed.get().text_engine;
                        let upd = online_update.get();
                        let paused_upd = partial_bytes.get() > 0;
                        let nm = name_for_cur.clone();
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .when_some(upd, |v, upd_btn| {
                                if paused_upd {
                                    v.child(
                                        action("继续下载", move || {
                                            manager.update_pack(pack, upd_btn.clone())
                                        })
                                        .child(glyph(DOWNLOAD, t.accent, 14.))
                                        .child(line("继续下载", 12., t.accent)),
                                    )
                                    .child(button("取消", false, move || {
                                        manager.cancel_pack(pack)
                                    }))
                                } else {
                                    v.child(button("更新", false, move || {
                                        manager.update_pack(pack, upd_btn.clone())
                                    }))
                                }
                            })
                            .child(if missing {
                                view().child(line("缺少整理引擎", 12., t.err))
                            } else {
                                mode_control(s, pack, plan.unified_memory, unpin_modal)
                            })
                            .child(
                                crate::widgets::danger_icon_button(
                                    "卸载本地模型",
                                    TRASH_ICON,
                                    16.,
                                    move || {
                                        uninstall_modal
                                            .set(Some(UninstallModal::Builtin(pack, nm.clone())))
                                    },
                                )
                                .disabled(move || {
                                    s.busy.get().is_some()
                                        || s.file_busy.get().is_some()
                                        || uninstalling.get()
                                }),
                            );
                    }
                    if present.get() {
                        let nm = name_for_pre.clone();
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(line("已下载，版本待校验", 12., warn_color()))
                            .when(!external_manifest, |v| {
                                v.child(
                                    action("重新下载", move || manager.download(&[pack]))
                                        .child(glyph(DOWNLOAD, t.accent, 14.))
                                        .child(line("重新下载", 12., t.accent))
                                        .disabled(move || {
                                            s.busy.get().is_some()
                                                || s.file_busy.get().is_some()
                                                || uninstalling.get()
                                        }),
                                )
                            })
                            .child(
                                crate::widgets::danger_icon_button(
                                    "卸载本地模型",
                                    TRASH_ICON,
                                    16.,
                                    move || {
                                        uninstall_modal
                                            .set(Some(UninstallModal::Builtin(pack, nm.clone())))
                                    },
                                )
                                .disabled(move || {
                                    s.busy.get().is_some()
                                        || s.file_busy.get().is_some()
                                        || uninstalling.get()
                                }),
                            );
                    }
                    if external_manifest {
                        return view().child(line(
                            if crate::identity::IS_BETA {
                                "正式版模型未完整安装，请在正式版更新"
                            } else {
                                "外部模型目录中的该模型未完整安装，请检查或重新下载"
                            },
                            12.,
                            t.muted,
                        ));
                    }
                    if partial_bytes.get() > 0 {
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                action("继续下载", move || manager.download(&[pack]))
                                    .child(glyph(DOWNLOAD, t.accent, 14.))
                                    .child(line("继续下载", 12., t.accent)),
                            )
                            .child(button("取消", false, move || manager.cancel_pack(pack)));
                    }
                    let label = if status.get() == Model::Legacy {
                        "更新"
                    } else {
                        "下载"
                    };
                    action(label, move || manager.download(&[pack]))
                        .child(glyph(DOWNLOAD, t.accent, 14.))
                        .child(line(label, 12., t.accent))
                })),
        )
        .child(dynamic(move || {
            if status.get() == Model::Current {
                status_line(s, pack, plan.unified_memory)
            } else {
                view()
            }
        }))
        .child(when(
            move || active.get().is_some() || partial_bytes.get() > 0,
            move || {
                let count = move || {
                    progress
                        .get()
                        .map(|p| p.bytes)
                        .unwrap_or_else(|| partial_bytes.get())
                };
                let total_bytes = move || {
                    progress
                        .get()
                        .map(|p| p.total)
                        .filter(|&v| v > 0)
                        .or_else(|| {
                            (status.get() == Model::Current)
                                .then(|| online_update.get().map(|u| u.size_bytes))
                                .flatten()
                                .filter(|&v| v > 0)
                        })
                        .unwrap_or_else(|| cur_size.get().max(size))
                };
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
                                        let den = total_bytes().max(1);
                                        Length::from(relative(
                                            (count() as f32 / den as f32).clamp(0., 1.),
                                        ))
                                    }),
                            ),
                        )
                        .child(
                            text(move || {
                                let den = total_bytes().max(1);
                                format!(
                                    "{} / {}    {:.0}%",
                                    bytes(count()),
                                    bytes(den),
                                    (100. * count() as f64 / den as f64).clamp(0., 100.)
                                )
                            })
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.muted)),
                        ),
                    0.,
                )
            },
        ))
        .child(dynamic(move || {
            view().when_some(manager.error_for(pack), |v, e| v.child(line(e, 12., t.err)))
        }))
}

fn infer_extra_category(upd: &crate::packs::OnlineModelUpdate) -> usize {
    let id = upd.id.to_ascii_lowercase();
    let desc = upd.description.to_ascii_lowercase();
    if id.contains("polish") || id.contains("llama") || desc.contains("llama") {
        1
    } else if id.contains("punct") || desc.contains("punct") {
        2
    } else if id.contains("asr")
        || id.contains("whisper")
        || id.contains("paraformer")
        || id.contains("funasr")
        || id.contains("sensevoice")
        || id.contains("cohere")
        || id.contains("transcribe")
        || id.contains("speech")
        || desc.contains("asr")
    {
        0
    } else {
        3
    }
}

fn extra_mode_control(
    s: Studio,
    id: String,
    name: String,
    unified_memory: bool,
    unpin_modal: Signal<Option<UnpinModal>>,
) -> View {
    let id_read = stored(id.clone());
    let id_write = stored(id);
    let name_stored = stored(name);
    let selected = computed(move || {
        s.prefs.with(|p| {
            p.local_model_modes
                .get(&id_read.get())
                .copied()
                .unwrap_or_default()
        })
    });
    let apply = move |next: LocalModelMode| {
        let key = id_write.get();
        s.prefs.update(|p| {
            if next == LocalModelMode::OnDemand {
                p.local_model_modes.remove(&key);
            } else {
                p.local_model_modes.insert(key.clone(), next);
            }
        });
        crate::engine::residency::mode_changed_extra(&key, next, false);
    };
    let hints = [
        "停用该模型，不出现在可用模型列表中",
        if unified_memory {
            "智能按需：统一内存充裕时后台自动待命以秒出字；其他软件内存吃紧时自动释放让路，空闲后自动恢复。"
        } else {
            "智能按需：显存与内存充裕时后台自动待命以秒出字；玩游戏或其他软件吃紧时自动释放让路，空闲后自动恢复。"
        },
        if unified_memory {
            "始终常驻：模型一直留在统一内存中，不因其他程序吃紧而主动释放。"
        } else {
            "始终常驻：模型一直留在显存/内存中，不因其他程序吃紧而主动释放。"
        },
    ];
    let modes = model_modes(
        hints,
        move || mode_index(selected.get()),
        move |idx| {
            let next = match idx {
                0 => LocalModelMode::Off,
                2 => LocalModelMode::Pinned,
                _ => LocalModelMode::OnDemand,
            };
            if selected.get_untracked() == next {
                return;
            }
            if selected.get_untracked() == LocalModelMode::Pinned {
                unpin_modal.set(Some(UnpinModal::Extra(
                    id_write.get(),
                    name_stored.get(),
                    next,
                )));
            } else {
                apply(next);
            }
        },
    );
    view().flex_none().child(modes)
}

fn extra_item(
    s: Studio,
    upd: crate::packs::OnlineModelUpdate,
    unified_memory: bool,
    uninstall_modal: Signal<Option<UninstallModal>>,
    unpin_modal: Signal<Option<UnpinModal>>,
    uninstalling: Signal<bool>,
) -> View {
    let t = theme();
    let manager = s.downloads;
    let id = upd.id.clone();
    let ver = upd.version.clone();
    let size = upd.size_bytes;
    let id_inst = id.clone();
    let id_prog = id.clone();
    let id_err = id.clone();
    let id_act = id.clone();
    let ver_act = ver.clone();
    let id_partial = id.clone();
    let id_partial_bar = id.clone();
    let id_opacity = id.clone();
    let id_status = id.clone();
    let extra_name = upd.name.clone();
    let extra_name_un = upd.name.clone();
    let ver_partial = ver.clone();
    let partial_bytes = computed(move || {
        let _ = manager.partial_rev.get();
        if manager.extra_progress.with(|m| m.contains_key(&id_partial)) {
            return 0;
        }
        let installed_ver = manager.extra_installed.with(|m| m.get(&id_partial).cloned());
        if let Some(cur) = installed_ver
            && !crate::packs::is_version_newer(&ver_partial, &cur)
        {
            return 0;
        }
        manager.extra_partial_bytes(&id_partial)
    });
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
                        .transition()
                        .duration(duration(FAST))
                        .opacity(move || {
                            if s.prefs.with(|p| {
                                p.local_model_modes
                                    .get(&id_opacity)
                                    .copied()
                                    .unwrap_or_default()
                            }) == LocalModelMode::Off
                            {
                                0.55_f32
                            } else {
                                1.
                            }
                        })
                        .gap(px(4.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    line(&upd.name, 13.5, t.fg).font_weight(FontWeight::MEDIUM),
                                )
                                .child(dynamic(move || {
                                    let installed_ver = manager
                                        .extra_installed
                                        .with(|m| m.get(&id_inst).cloned());
                                    if let Some(cur) = installed_ver {
                                        if crate::packs::is_version_newer(&ver, &cur) {
                                            line(format!("v{cur} → v{ver}"), 12., t.accent)
                                        } else {
                                            line(format!("v{cur}"), 12., t.muted)
                                        }
                                    } else {
                                        line(format!("v{ver}"), 12., t.muted)
                                    }
                                }))
                                .when(size > 0, |v| v.child(line(bytes(size), 12., t.muted))),
                        )
                        .when(!upd.description.is_empty(), |v| {
                            v.child(line(&upd.description, 12., t.muted))
                        }),
                )
                .child(dynamic(move || {
                    let prog = manager.extra_progress.with(|m| m.get(&id_prog).copied());
                    if prog.is_some() {
                        let id_p = id_prog.clone();
                        let id_c = id_prog.clone();
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(button("暂停", false, move || manager.pause_extra(&id_p)))
                            .child(button("取消", false, move || manager.cancel_extra(&id_c)));
                    }
                    if manager
                        .extra_queued
                        .with(|q| q.iter().any(|x| x == &id_prog))
                    {
                        let id_c = id_prog.clone();
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(line("排队中", 12., t.muted))
                            .child(button("取消", false, move || manager.cancel_extra(&id_c)));
                    }
                    let installed_ver = manager
                        .extra_installed
                        .with(|m| m.get(&id_act).cloned());
                    if let Some(cur) = installed_ver {
                        let need_upd = crate::packs::is_version_newer(&ver_act, &cur);
                        let paused_upd = partial_bytes.get() > 0;
                        let id_dl = id_act.clone();
                        let ver_dl = ver_act.clone();
                        let id_cancel = id_act.clone();
                        let id_rm = id_act.clone();
                        let nm_rm = extra_name_un.clone();
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .when(need_upd, |v| {
                                if paused_upd {
                                    v.child(
                                        action("继续下载", move || {
                                            manager
                                                .download_extra_catalog(id_dl.clone(), ver_dl.clone())
                                        })
                                        .child(glyph(DOWNLOAD, t.accent, 14.))
                                        .child(line("继续下载", 12., t.accent)),
                                    )
                                    .child(button("取消", false, move || {
                                        manager.cancel_extra(&id_cancel)
                                    }))
                                } else {
                                    v.child(button("更新", false, move || {
                                        manager
                                            .download_extra_catalog(id_dl.clone(), ver_dl.clone())
                                    }))
                                }
                            })
                            .child(extra_mode_control(
                                s,
                                id_act.clone(),
                                extra_name.clone(),
                                unified_memory,
                                unpin_modal,
                            ))
                            .child(
                                crate::widgets::danger_icon_button(
                                    "卸载本地模型",
                                    TRASH_ICON,
                                    16.,
                                    move || {
                                        uninstall_modal.set(Some(UninstallModal::Extra(
                                            id_rm.clone(),
                                            nm_rm.clone(),
                                        )))
                                    },
                                )
                                .disabled(move || {
                                    s.busy.get().is_some()
                                        || s.file_busy.get().is_some()
                                        || uninstalling.get()
                                }),
                            );
                    }
                    if partial_bytes.get() > 0 {
                        let id_dl = id_act.clone();
                        let ver_dl = ver_act.clone();
                        let id_c = id_act.clone();
                        return view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                action("继续下载", move || {
                                    manager.download_extra_catalog(id_dl.clone(), ver_dl.clone())
                                })
                                .child(glyph(DOWNLOAD, t.accent, 14.))
                                .child(line("继续下载", 12., t.accent)),
                            )
                            .child(button("取消", false, move || manager.cancel_extra(&id_c)));
                    }
                    let id_dl = id_act.clone();
                    let ver_dl = ver_act.clone();
                    action("下载", move || {
                        manager.download_extra_catalog(id_dl.clone(), ver_dl.clone())
                    })
                    .child(glyph(DOWNLOAD, t.accent, 14.))
                    .child(line("下载", 12., t.accent))
                })),
        )
        .child(dynamic(move || {
            let _tick = s.extra_residency.get();
            let installed_now = manager.extra_installed.with(|m| m.contains_key(&id_status));
            let mode_now = s.prefs.with(|p| {
                p.local_model_modes
                    .get(&id_status)
                    .copied()
                    .unwrap_or_default()
            });
            if !installed_now || mode_now == LocalModelMode::Off {
                return view();
            }
            match residency::extra_status(&id_status) {
                Some(residency::Status::Ready) => {
                    let msg = if mode_now == LocalModelMode::Pinned {
                        "已常驻内存，随时响应"
                    } else {
                        "已自动待命，随时响应"
                    };
                    view().child(line(msg, 12., t.success))
                }
                Some(residency::Status::Loading) => {
                    view().child(line("正在预热加载模型…", 12., t.accent))
                }
                Some(residency::Status::Yielded) => view().child(line(
                    if unified_memory {
                        "内存紧张，已暂让内存"
                    } else {
                        "显存紧张，已暂让显存"
                    },
                    12.,
                    t.muted,
                )),
                Some(residency::Status::Failed) => {
                    let reason = residency::failure_reason_id(&id_status)
                        .unwrap_or_else(|| "模型加载失败".into());
                    view().child(line(format!("常驻加载失败：{reason}"), 12., t.err))
                }
                Some(residency::Status::Waiting) => {
                    view().child(line("等待加载…", 12., t.muted))
                }
                None if mode_now == LocalModelMode::Pinned => {
                    view().child(line("没有功能在用这个模型，暂不加载", 12., t.muted))
                }
                None => view(),
            }
        }))
        .child(dynamic(move || {
            if let Some((done, total)) = manager.extra_progress.with(|m| m.get(&id).copied()) {
                let ratio = if total > 0 {
                    (done as f32 / total as f32).clamp(0., 1.)
                } else {
                    0.08
                };
                return view()
                    .gap(px(4.))
                    .child(
                        view()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(rgb(t.well))
                            .child(view().h_full().rounded(px(2.)).bg(rgb(t.accent)).w(relative(ratio))),
                    )
                    .when(total > 0, |v| {
                        v.child(
                            text(format!(
                                "{} / {}    {:.0}%",
                                bytes(done),
                                bytes(total),
                                (100. * done as f64 / total as f64).clamp(0., 100.)
                            ))
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.muted)),
                        )
                    });
            }
            let _ = &id_partial_bar;
            let partial = partial_bytes.get();
            if partial > 0 {
                let text_lbl = if size > 0 {
                    format!(
                        "{} · {} / {}",
                        crate::i18n::t("已暂停"),
                        bytes(partial),
                        bytes(size)
                    )
                } else {
                    format!("{} · {}", crate::i18n::t("已暂停"), bytes(partial))
                };
                return view().child(raw_line(text_lbl, 12., t.muted));
            }
            view()
        }))
        .child(dynamic(move || {
            view().when_some(
                manager.extra_errors.with(|m| m.get(&id_err).cloned()),
                |v, e| v.child(line(e, 12., t.err)),
            )
        }))
}

fn model_modals_overlay(
    s: Studio,
    plan_sig: Signal<residency::Recommendation>,
    uninstall_modal: Signal<Option<UninstallModal>>,
    unpin_modal: Signal<Option<UnpinModal>>,
    uninstalling: Signal<bool>,
) -> View {
    let t = theme();
    let backdrop_color = if dark() { 0x000000ad } else { 0x0f172a4d };
    let uninstall_error: Signal<Option<String>> = signal(None);
    let unpinning = signal(false);
    let unpin_error: Signal<Option<String>> = signal(None);
    effect(move || {
        let _ = uninstall_modal.get();
        uninstall_error.set(None);
    });
    effect(move || {
        let _ = unpin_modal.get();
        unpin_error.set(None);
    });
    view()
        .child(dynamic(move || {
            let Some(target) = uninstall_modal.get() else {
                return view().into_element();
            };
            let close = move || {
                if !uninstalling.get_untracked() {
                    uninstall_error.set(None);
                    uninstall_modal.set(None);
                }
            };
            let unified_memory = plan_sig.get_untracked().unified_memory;
            let (prompt, on_confirm): (String, std::rc::Rc<dyn Fn()>) = match target {
                UninstallModal::Builtin(pack, name) => (
                    if unified_memory {
                        format!(
                            "确认卸载“{name}”吗？卸载后会立即释放统一内存并删除本地模型文件，下次使用需重新下载。"
                        )
                    } else {
                        format!(
                            "确认卸载“{name}”吗？卸载后会立即释放内存/显存并删除本地模型文件，下次使用需重新下载。"
                        )
                    },
                    std::rc::Rc::new(move || {
                        if uninstalling.get_untracked() {
                            return;
                        }
                        uninstall_error.set(None);
                        uninstalling.set(true);
                        let prefs = s.prefs.get_untracked();
                        let name_done = name.clone();
                        s.spawn_app(async move {
                            let res = nsh_core::element::blocking(move || {
                                pack.uninstall(&prefs)
                                    .map(|()| crate::engine::Models::detect(&prefs))
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            let _ = uninstalling.try_set(false);
                            match res {
                                Ok(detected) => {
                                    let _ = uninstall_modal.try_set(None);
                                    let _ = s.installed.try_set(detected);
                                    s.downloads.partial_rev.update(|v| *v = v.wrapping_add(1));
                                    let still_present = pack.status(detected) != Model::Missing;
                                    if !still_present {
                                        s.prefs.update(|p| {
                                            p.local_model_modes.remove(&pack.manifest().id);
                                        });
                                    }
                                    let _ = s.message.try_set(if still_present {
                                        if crate::identity::IS_BETA {
                                            "已清理测试版副本（正式版共享目录仍有此模型）"
                                        } else {
                                            "已清理当前目录副本（外部模型目录仍有此模型）"
                                        }
                                        .into()
                                    } else {
                                        format!("已卸载 {name_done}")
                                    });
                                }
                                Err(e) => {
                                    let _ = uninstall_error.try_set(Some(e));
                                }
                            }
                        });
                    }),
                ),
                UninstallModal::Extra(id_rm, name) => (
                    format!("确认卸载“{name}”吗？模型文件与该模型包的设置会被删除。"),
                    std::rc::Rc::new(move || {
                        if uninstalling.get_untracked() {
                            return;
                        }
                        if let Err(e) = s.downloads.validate_uninstall_extra_pack(&id_rm) {
                            uninstall_error.set(Some(e));
                            return;
                        }
                        uninstall_error.set(None);
                        uninstalling.set(true);
                        let id_bg = id_rm.clone();
                        let id_done = id_rm.clone();
                        let name_done = name.clone();
                        s.spawn_app(async move {
                            let res = nsh_core::element::blocking(move || {
                                crate::packs::Manager::remove_extra_pack_files(&id_bg)
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            let _ = uninstalling.try_set(false);
                            match res {
                                Ok(()) => {
                                    let _ = uninstall_modal.try_set(None);
                                    s.downloads.finish_uninstall_extra_pack();
                                    s.prefs.update(|p| {
                                        p.local_model_modes.remove(&id_done);
                                        p.selection.extra_local_asr.retain(|_, v| v != &id_done);
                                        p.selection.extra_local_polish.retain(|_, v| v != &id_done);
                                        for slot in &mut p.comparison.slots {
                                            if slot.as_deref() == Some(id_done.as_str()) {
                                                *slot = None;
                                            }
                                        }
                                    });
                                    let _ = s.message.try_set(format!("已卸载 {name_done}"));
                                }
                                Err(e) => {
                                    let _ = uninstall_error.try_set(Some(e));
                                }
                            }
                        });
                    }),
                ),
            };
            let prev_focus = capture_focus_origin();
            let modal_overlay_ref = element_ref();
            restore_focus_on_unmount(modal_overlay_ref, prev_focus);
            let start = if reduce_motion() { 1. } else { 0. };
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
                .z_index(90)
                .p(px(20.))
                .items_center()
                .justify_center()
                .child(
                    view()
                        .absolute()
                        .inset(px(0.))
                        .bg(rgba(backdrop_color))
                        .bind_opacity(&scrim)
                        .on_press(close),
                )
                .child(
                    view()
                        .w(px(430.))
                        .max_w(relative(1.))
                        .rounded(px(10.))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .shadow(menu_shadow())
                        .role(AccessibilityRole::AlertDialog)
                        .label(crate::i18n::t("确认卸载模型").into_owned())
                        .bind_opacity(&phase)
                        .bind_scale(&scale)
                        .bind_translate_y(&offset)
                        .child(
                            view()
                                .px(px(20.))
                                .py(px(14.))
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(
                                    line("确认卸载模型", 15., t.fg)
                                        .font_weight(FontWeight::SEMIBOLD),
                                ),
                        )
                        .child(
                            view()
                                .px(px(20.))
                                .py(px(16.))
                                .gap(px(8.))
                                .child(
                                    line(prompt, 13., t.subtle)
                                        .line_height(nsh_core::LineHeight::Multiple(1.6)),
                                )
                                .child(dynamic(move || {
                                    view().when_some(uninstall_error.get(), |v, err| {
                                        v.child(line(err, 12., t.err))
                                    })
                                })),
                        )
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .items_center()
                                .gap(px(8.))
                                .px(px(20.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .child(
                                    danger_hover_dynamic(
                                        "卸载",
                                        move || {
                                            if uninstalling.get() {
                                                "正在卸载…"
                                            } else {
                                                "卸载"
                                            }
                                        },
                                        move || on_confirm(),
                                    )
                                    .h(px(26.))
                                    .disabled(move || uninstalling.get()),
                                )
                                .child(
                                    cancel_primary_button("取消", !s.preview, close)
                                        .h(px(26.))
                                        .disabled(move || uninstalling.get()),
                                ),
                        ),
                )
                .into_element()
        }))
        .child(dynamic(move || {
            let Some(target) = unpin_modal.get() else {
                return view().into_element();
            };
            let close = move || {
                if !unpinning.get_untracked() {
                    unpin_error.set(None);
                    unpin_modal.set(None);
                }
            };
            let (name, next, apply_fn): (
                String,
                LocalModelMode,
                std::rc::Rc<dyn Fn(bool)>,
            ) = match target {
                UnpinModal::Builtin(pack, name, next) => (
                    name,
                    next,
                    std::rc::Rc::new(move |release: bool| {
                        if unpinning.get_untracked() {
                            return;
                        }
                        unpin_error.set(None);
                        unpinning.set(true);
                        s.prefs.update(|p| {
                            p.local_model_modes.insert(pack.manifest().id.clone(), next);
                        });
                        if s.preview {
                            unpinning.set(false);
                            unpin_modal.set(None);
                            return;
                        }
                        s.spawn_app(async move {
                            let res = nsh_core::element::blocking(move || {
                                residency::mode_changed(pack, next, release);
                            })
                            .await;
                            let _ = unpinning.try_set(false);
                            match res {
                                Ok(()) => {
                                    let _ = unpin_modal.try_set(None);
                                }
                                Err(e) => {
                                    let _ = unpin_error.try_set(Some(e.to_string()));
                                }
                            }
                        });
                    }),
                ),
                UnpinModal::Extra(id, name, next) => (
                    name,
                    next,
                    std::rc::Rc::new(move |release: bool| {
                        if unpinning.get_untracked() {
                            return;
                        }
                        unpin_error.set(None);
                        unpinning.set(true);
                        let id_run = id.clone();
                        s.prefs.update(|p| {
                            if next == LocalModelMode::OnDemand {
                                p.local_model_modes.remove(&id);
                            } else {
                                p.local_model_modes.insert(id.clone(), next);
                            }
                        });
                        if s.preview {
                            unpinning.set(false);
                            unpin_modal.set(None);
                            return;
                        }
                        s.spawn_app(async move {
                            let res = nsh_core::element::blocking(move || {
                                residency::mode_changed_extra(&id_run, next, release);
                            })
                            .await;
                            let _ = unpinning.try_set(false);
                            match res {
                                Ok(()) => {
                                    let _ = unpin_modal.try_set(None);
                                }
                                Err(e) => {
                                    let _ = unpin_error.try_set(Some(e.to_string()));
                                }
                            }
                        });
                    }),
                ),
            };
            let off = next == LocalModelMode::Off;
            let title = if off { "停用并取消常驻" } else { "取消常驻" };
            let unified_memory = plan_sig.get_untracked().unified_memory;
            let prompt = if unified_memory {
                format!(
                    "要立即释放“{name}”占用的统一内存吗？模型文件会保留，下次使用时重新加载。正在使用的识别模型会在任务结束后释放。"
                )
            } else {
                format!(
                    "要立即释放“{name}”占用的内存和显存吗？模型文件会保留，下次使用时重新加载。正在使用的识别模型会在任务结束后释放。"
                )
            };
            let a1 = apply_fn.clone();
            let a2 = apply_fn;
            let prev_focus = capture_focus_origin();
            let unpin_overlay_ref = element_ref();
            restore_focus_on_unmount(unpin_overlay_ref, prev_focus);
            let start = if reduce_motion() { 1. } else { 0. };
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
                .element_ref(&unpin_overlay_ref)
                .on_cancel(close)
                .absolute()
                .inset(px(0.))
                .z_index(90)
                .p(px(20.))
                .items_center()
                .justify_center()
                .child(
                    view()
                        .absolute()
                        .inset(px(0.))
                        .bg(rgba(backdrop_color))
                        .bind_opacity(&scrim)
                        .on_press(close),
                )
                .child(
                    view()
                        .w(px(430.))
                        .max_w(relative(1.))
                        .rounded(px(10.))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .shadow(menu_shadow())
                        .role(AccessibilityRole::AlertDialog)
                        .label(crate::i18n::t(title).into_owned())
                        .bind_opacity(&phase)
                        .bind_scale(&scale)
                        .bind_translate_y(&offset)
                        .child(
                            view()
                                .px(px(20.))
                                .py(px(14.))
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(
                                    line(title, 15., t.fg).font_weight(FontWeight::SEMIBOLD),
                                ),
                        )
                        .child(
                            view()
                                .px(px(20.))
                                .py(px(16.))
                                .gap(px(8.))
                                .child(
                                    line(prompt, 13., t.subtle)
                                        .line_height(nsh_core::LineHeight::Multiple(1.6)),
                                )
                                .child(dynamic(move || {
                                    view().when_some(unpin_error.get(), |v, err| {
                                        v.child(line(err, 12., t.err))
                                    })
                                })),
                        )
                        .child({
                            let cancel_ref = element_ref();
                            let focused = stored(false);
                            view()
                                .flex_row()
                                .flex_wrap()
                                .justify_end()
                                .gap(px(8.))
                                .px(px(20.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(rgb(t.line))
                                .child(
                                    secondary("取消", close)
                                        .h(px(26.))
                                        .disabled(move || unpinning.get())
                                        .element_ref(&cancel_ref)
                                        .when(!s.preview, |v| {
                                            v.on_layout(move |_: &Bounds<Points>| {
                                                if !focused.replace(true) {
                                                    cancel_ref.focus();
                                                }
                                            })
                                        }),
                                )
                                .child(dynamic(move || {
                                    let busy = unpinning.get();
                                    let run = a1.clone();
                                    secondary(
                                        if busy {
                                            "处理中…"
                                        } else if off {
                                            "仅停用"
                                        } else {
                                            "仅取消常驻"
                                        },
                                        move || run(false),
                                    )
                                    .h(px(26.))
                                    .disabled(busy)
                                }))
                                .child(dynamic(move || {
                                    let busy = unpinning.get();
                                    let run = a2.clone();
                                    button(
                                        if busy {
                                            "处理中…"
                                        } else if off {
                                            "停用并释放"
                                        } else {
                                            "立即释放"
                                        },
                                        true,
                                        move || run(true),
                                    )
                                    .h(px(26.))
                                    .disabled(busy)
                                }))
                        }),
                )
                .into_element()
        }))
}

fn catalog_status_banner(s: Studio) -> View {
    let t = theme();
    view().child(dynamic(move || {
        if s.downloads.online_loading.get() {
            return view()
                .pb(px(6.))
                .child(line("正在读取官方模型列表…", 12., t.muted))
                .into_element();
        }
        if let Some(err) = s.downloads.online_error.get() {
            return view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .pb(px(6.))
                .child(
                    line(format!("读取官方模型列表失败：{err}"), 12., t.err).flex_1(),
                )
                .child(secondary("重试", move || s.downloads.refresh_online_catalog()).h(px(26.)))
                .into_element();
        }
        view().into_element()
    }))
}

pub fn list(s: Studio, pro: bool) -> View {
    let t = theme();
    let plan_sig = signal(residency::recommend());
    let uninstall_modal = signal(None::<UninstallModal>);
    let unpin_modal = signal(None::<UnpinModal>);
    let uninstalling = signal(false);
    #[cfg(windows)]
    if s.preview && std::env::args().nth(11).as_deref() == Some("unpin") {
        let pack = Pack::Speech(SpeechModel::Qwen17);
        unpin_modal.set(Some(UnpinModal::Builtin(
            pack,
            pack.manifest().name.clone(),
            LocalModelMode::OnDemand,
        )));
    }
    if !s.preview {
        let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let alive_task = alive.clone();
        cleanup(move || alive.store(false, std::sync::atomic::Ordering::Release));
        spawn(async move {
            loop {
                nsh_core::element::timer(std::time::Duration::from_secs(10)).await;
                if !alive_task.load(std::sync::atomic::Ordering::Acquire) || s.exiting.get() {
                    break;
                }
                let next = nsh_core::element::blocking(residency::recommend).await;
                if let Ok(rec) = next
                    && alive_task.load(std::sync::atomic::Ordering::Acquire)
                    && plan_sig.try_get().is_some_and(|cur| cur != rec)
                {
                    let _ = plan_sig.try_set(rec);
                }
            }
        });
    }
    let modals = model_modals_overlay(s, plan_sig, uninstall_modal, unpin_modal, uninstalling);
    if !pro {
        let initial_plan = plan_sig.get_untracked();
        return view()
            .child(modals)
            .child(catalog_status_banner(s))
            .child(dynamic(move || {
                let plan = plan_sig.get();
                let _ = s.installed.get();
                if plan.picks[0].is_none() {
                    return view();
                }
                let mut rec_body = view().child(group("为这台电脑推荐").pt(px(0.)));
                for pack in plan.picks.into_iter().flatten() {
                    rec_body = rec_body
                        .child(line(TYPES[pack_category(pack)], 12., t.muted).mt(px(4.)))
                        .child(item_with_modals(
                            s,
                            pack,
                            plan,
                            true,
                            uninstall_modal,
                            unpin_modal,
                            uninstalling,
                        ));
                }
                let mb = plan.footprint_mb;
                let size = if mb >= 1024 {
                    format!("{:.1} GB", mb as f32 / 1024.)
                } else {
                    format!("{mb} MB")
                };
                let memory = if plan.unified { "内存" } else { "显存" };
                let eased = if plan.eased {
                    " · 当前空闲偏少，已选更轻的组合"
                } else {
                    ""
                };
                rec_body.child(
                    line(format!("合计约占 {size} {memory}{eased}"), 12., t.muted).mt(px(4.)),
                )
            }))
            .child(group("全部模型").pt(px(if initial_plan.picks[0].is_none() { 0. } else { 22. })))
            .children(TYPES.into_iter().enumerate().map(move |(i, name)| {
                let open = signal(initial_plan.picks[0].is_none());
                let visible = move || {
                    i != 3
                        || s.downloads
                            .extra_catalog_packs()
                            .into_iter()
                            .any(|u| infer_extra_category(&u) == 3)
                };
                view().child(when(visible, move || {
                    view()
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .child(
                            action(name, move || open.update(|b| *b = !*b))
                                .w_full()
                                .h(px(44.))
                                .px(px(0.))
                                .gap(px(8.))
                                .child(line(name, 13.5, t.fg).font_weight(FontWeight::MEDIUM))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .overflow_hidden()
                                        .child(line(HINTS[i], 12., t.muted)),
                                )
                                .child(
                                    view()
                                        .flex_none()
                                        .transition_transform()
                                        .duration(duration(200.))
                                        .rotate(move || deg(if open.get() { 180. } else { 0. }))
                                        .child(glyph(DOWN, t.muted, 16.)),
                                ),
                        )
                        .child(when(
                            move || open.get(),
                            move || {
                                let plan = plan_sig.get();
                                let extras = s
                                    .downloads
                                    .extra_catalog_packs()
                                    .into_iter()
                                    .filter(|u| infer_extra_category(u) == i)
                                    .collect::<Vec<_>>();
                                entrance(
                                    view()
                                        .pb(px(8.))
                                        .children(
                                            Pack::ALL
                                                .into_iter()
                                                .filter(|p| pack_category(*p) == i)
                                                .map(|p| {
                                                    item_with_modals(
                                                        s,
                                                        p,
                                                        plan,
                                                        false,
                                                        uninstall_modal,
                                                        unpin_modal,
                                                        uninstalling,
                                                    )
                                                }),
                                        )
                                        .children(extras.into_iter().map(|u| {
                                            extra_item(
                                                s,
                                                u,
                                                plan.unified_memory,
                                                uninstall_modal,
                                                unpin_modal,
                                                uninstalling,
                                            )
                                        })),
                                    0.,
                                )
                            },
                        ))
                }))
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
        .first_active()
        .map_or(initial, |p| pack_category(p.pack));
    let kind = signal(initial);
    let filter = signal(0usize);
    let previous_filter = stored(None);
    let root = computed(move || s.prefs.with(|prefs| prefs.models.clone()));
    let has_other = computed(move || {
        s.downloads
            .extra_catalog_packs()
            .into_iter()
            .any(|u| infer_extra_category(&u) == 3)
    });
    view()
        .flex_col()
        .items_start()
        .gap(px(12.))
        .child(modals)
        .child(catalog_status_banner(s))
        .child(dynamic(move || {
            let show_other = has_other.get();
            if !show_other && kind.get_untracked() == 3 {
                kind.set(0);
            }
            let tabs: &[&str] = if show_other { &TYPES } else { &TYPES[..3] };
            fitted_segments(
                tabs,
                move || kind.get().min(tabs.len() - 1),
                move |id| kind.set(id),
            )
        }))
        .child(dynamic(move || line(HINTS[kind.get()], 12., t.muted)))
        .child(when(
            move || kind.get() == 0,
            move || {
                fitted_segments(
                    &["全部", "能生成字幕", "支持热词", "纯处理器可用"],
                    move || filter.get(),
                    move |id| filter.set(id),
                )
            },
        ))
        .child(dynamic(move || {
            let plan = plan_sig.get();
            let models = s.installed.get();
            let _ = root.get();
            let category = kind.get();
            let selected = (category, if category == 0 { filter.get() } else { 0 });
            let changed = previous_filter.get().is_some_and(|last| last != selected);
            previous_filter.replace(Some(selected));
            let items = Pack::ALL
                .into_iter()
                .filter(|&p| {
                    pack_category(p) == category
                        && (category != 0
                            || match selected.1 {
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
            let extras: Vec<_> = if category == 0 && selected.1 != 0 {
                Vec::new()
            } else {
                s.downloads
                    .extra_catalog_packs()
                    .into_iter()
                    .filter(|u| infer_extra_category(u) == category)
                    .collect()
            };
            let mut body = view().w_full();
            if items.is_empty() && extras.is_empty() {
                body = body.child(group("没有符合筛选条件的模型"))
            }
            for (ready, label) in [(true, "已下载"), (false, "可下载")] {
                let group_items = items
                    .iter()
                    .copied()
                    .filter(|p| {
                        let downloaded = p.status(models) == Model::Current
                            || s.prefs.with_untracked(|prefs| p.directory_present(prefs));
                        downloaded == ready
                    })
                    .collect::<Vec<_>>();
                let group_extras = extras
                    .iter()
                    .filter(|u| {
                        let installed = s
                            .downloads
                            .extra_installed
                            .with(|m| m.contains_key(&u.id));
                        installed == ready
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if !group_items.is_empty() || !group_extras.is_empty() {
                    body = body
                        .child(group(label))
                        .children(group_items.into_iter().map(|p| {
                            item_with_modals(
                                s,
                                p,
                                plan,
                                false,
                                uninstall_modal,
                                unpin_modal,
                                uninstalling,
                            )
                        }))
                        .children(group_extras.into_iter().map(|u| {
                            extra_item(
                                s,
                                u,
                                plan.unified_memory,
                                uninstall_modal,
                                unpin_modal,
                                uninstalling,
                            )
                        }))
                }
            }
            // 首屏随检查器一起显示，只有切换筛选条件时才单独淡入。
            if changed { entrance(body, 0.) } else { body }
        }))
}
