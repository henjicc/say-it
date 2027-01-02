use crate::{
    application::Page,
    scene_settings::{Group, defaults, identity},
    state::Studio,
    widgets::*,
};
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog},
    prelude::*,
};
use std::collections::HashSet;

pub const DIALOG: (Page, usize) = (Page::Dictation, usize::MAX);
const GRIP: &str = "M9 5h.1M9 12h.1M9 19h.1M15 5h.1M15 12h.1M15 19h.1";
const PLUS: &str = "M12 5v14M5 12h14";
pub const FOLDER: &str = "M3 19V5h6l2 3h8v3M3 19l4-8h15l-4 8z";
pub const REFRESH: &str = "M20 11a8 8 0 0 0-14-4L4 10m0-6v6h6M4 13a8 8 0 0 0 14 4l2-3m0 6v-6h-6";

pub fn levels(s: Studio) -> View {
    let t = theme();
    view().pt(px(17.)).child(view().flex_row().items_center().justify_between()
        .child(line("整理程度",12.,t.muted).font_weight(FontWeight::MEDIUM)
            .tooltip(tip("按前台软件自动匹配场景。轻：保留原话，只加标点和去语气词。中：去掉口头禅和改口。高：重组语序，多件事分点。")))
        .child(button("编辑软件名单",false,move||s.modal.set(Some(DIALOG)))))
    .children(Group::ALL.map(|group|level_row(s,group.name(),Some(group))))
}

pub fn intensity(s: Studio) -> View {
    level_row(s, "整理程度", None)
}

pub fn manual(s: Studio) -> View {
    level_row(s, "整理程度", Some(Group::General))
}

fn level_row(s: Studio, label: &str, group: Option<Group>) -> View {
    let levels = [1, 0, 2];
    row(
        label,
        fitted_segments(
            &["轻", "中", "高"],
            move || {
                s.prefs
                    .with(|p| levels[p.scene_level(group.unwrap_or(Group::Dev))])
            },
            move |index| {
                s.prefs.update(|p| {
                    if let Some(g) = group {
                        p.set_scene_level(g, levels[index])
                    } else {
                        p.set_all_levels(levels[index])
                    }
                })
            },
        )
        .max_w(relative(0.72)),
    )
    .tooltip(tip("轻度去语气词、加标点，中度去口头禅和改口，高度重组语序、分点。"))
}

#[derive(Clone, Copy)]
struct Editor {
    studio: Studio,
    search: Signal<String>,
    running: Signal<Vec<(String, String)>>,
    picker: Signal<String>,
    loading: Signal<bool>,
    error: Signal<String>,
    columns: [ElementRef; 2],
    target: Signal<Option<Group>>,
}

pub fn refresh_apps(
    s: Studio,
    loading: Signal<bool>,
    error: Signal<String>,
    apply: impl FnOnce(Vec<String>) + 'static,
) {
    if s.preview {
        apply(
            ["Code.exe", "WeChat.exe", "Chrome.exe"]
                .map(str::to_owned)
                .into(),
        );
        return;
    }
    loading.set(true);
    error.set(String::new());
    s.spawn_app(async move {
        let result = nsh_core::element::blocking(crate::scene_settings::running_apps).await;
        if !loading.try_set(false) {
            return;
        }
        match result {
            Ok(Ok(names)) => apply(names),
            Ok(Err(e)) => {
                let _ = error.try_set(e);
            }
            Err(e) => {
                let _ = error.try_set(format!("读取正在运行的软件失败：{e:?}"));
            }
        }
    });
}

pub fn browse_app(s: Studio, error: Signal<String>, apply: impl FnOnce(&str) + 'static) {
    if s.preview {
        return;
    }
    let owner = s.modal.get_untracked();
    s.spawn_app(async move {
        let ext = if cfg!(windows) { "exe" } else { "app" };
        let dialog = OpenDialog::files().filter(FileFilter::new("应用程序", [ext]));
        match pick_paths(dialog).await {
            Ok(Some(files))
                if s.modal.try_get() == Some(owner) && error.try_get().is_some() =>
            {
                if let Some(name) = files
                    .first()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                {
                    apply(name.strip_suffix(".app").unwrap_or(name));
                }
            }
            Ok(_) => {}
            Err(e) => {
                let _ = error.try_set(format!("选择软件失败：{e}"));
            }
        }
    });
}

impl Editor {
    fn assign(self, key: &str, group: Group) {
        self.studio.prefs.update(|p| p.assign_app(key, group));
        let _ = self.picker.try_set(String::new());
    }

    fn refresh(self) {
        refresh_apps(self.studio, self.loading, self.error, move |names| {
            let mut seen = HashSet::new();
            let _ = self.running.try_set(
                names
                    .iter()
                    .map(|name| identity(name))
                    .filter(|(key, _)| seen.insert(key.clone()))
                    .collect(),
            );
        });
    }
    fn browse(self) {
        browse_app(self.studio, self.error, move |stem| {
            let (key, _label) = identity(stem);
            if key.is_empty() {
                return;
            }
            self.assign(&key, Group::Dev);
        });
    }

    fn draggable(self, v: View, key: String) -> View {
        let areas = stored([None; 2]);
        let locate = move |e: &ResponderEvent| {
            let x = e.page.x.0;
            let y = e.page.y.0;
            areas
                .get()
                .into_iter()
                .zip(Group::COLUMNS)
                .find_map(|(area, g)| {
                    let (l, t, r, b) = area?;
                    (x >= l && x < r && y >= t && y < b).then_some(g)
                })
        };
        v.claim_touches(TouchClaim::on_move())
            .on_responder_grant(move |_: &ResponderEvent| {
                spawn(async move {
                    let mut bounds = [None; 2];
                    for (i, anchor) in self.columns.into_iter().enumerate() {
                        if let Some(m) = anchor.measure().await {
                            let (x, y) = (m.page.x.0, m.page.y.0);
                            bounds[i] =
                                Some((x, y, x + m.frame.size.width.0, y + m.frame.size.height.0));
                        }
                    }
                    areas.replace(bounds);
                });
            })
            .on_responder_move(move |e: &ResponderEvent| self.target.set(locate(e)))
            .on_responder_terminate(move |_: &ResponderEvent| self.target.set(None))
            .on_responder_release(move |e: &ResponderEvent| {
                self.target.set(None);
                if let Some(g) = locate(e) {
                    self.assign(&key, g)
                }
            })
    }

    fn chip(self, key: String, label: String) -> View {
        let t = theme();
        let group = self.studio.prefs.with(|p| p.group_of(&key));
        let expanded = self.picker.with(|k| *k == key);
        let id = key.clone();
        let btn = action(&label, move || {
            self.picker
                .set(if expanded { String::new() } else { id.clone() })
        })
        .h(px(26.))
        .border_1()
        .border_color(rgb(if expanded { t.accent } else { t.edge }))
        .bg(if expanded { rgb(t.soft) } else { t.surface_bg() })
        .hover(move |v| v.border_color(rgb(t.accent)))
        .child(line(label, 12., t.fg).max_w(px(162.)).truncate())
        .child(line(group.name(), 11., t.muted));
        view()
            .flex_row()
            .gap(px(4.))
            .items_center()
            .child(self.draggable(btn, key.clone()))
            .when(expanded, |v| {
                v.child(
                    view()
                        .flex_row()
                        .gap(px(2.))
                        .p(px(2.))
                        .border_1()
                        .rounded(px(6.))
                        .border_color(rgb(t.edge))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .children(Group::ALL.map(|g| {
                            let id = key.clone();
                            action(g.name(), move || self.assign(&id, g))
                                .h(px(21.))
                                .px(px(8.))
                                .rounded(px(4.))
                                .when(g == group, |v| {
                                    v.bg(rgb(t.accent)).hover(move |v| v.bg(rgb(t.accent)))
                                })
                                .child(line(
                                    g.name(),
                                    11.,
                                    if g == group { on_accent() } else { t.muted },
                                ))
                        })),
                )
            })
    }

    fn item(self, key: String, label: String, modified: bool, group: Group) -> View {
        let t = theme();
        let hover = signal(false);
        let focused = signal(false);
        let other = if group == Group::Dev {
            Group::Chat
        } else {
            Group::Dev
        };
        let id = key.clone();
        let remove = key.clone();
        let card = view()
            .flex_row()
            .items_center()
            .h(px(39.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.line))
            .bg(t.surface_bg())
            .tooltip(tip(&key))
            .transition_colors()
            .duration(duration(140.))
            .hover(move |v| v.border_color(rgb(t.edge)))
            .on_mouse_enter(move |_: &MouseEvent| hover.set(true))
            .on_mouse_leave(move |_: &MouseEvent| hover.set(false))
            .child(glyph(GRIP, t.faint, 14.))
            .child(line(label, 12., t.fg).flex_1().min_w(px(0.)).truncate())
            .when(modified, |v| {
                v.child(view().w(px(6.)).h(px(6.)).rounded(px(3.)).bg(rgb(t.accent)))
            })
            .child(
                view()
                    .flex_row()
                    .gap(px(2.))
                    .items_center()
                    .transition()
                    .duration(duration(130.))
                    .opacity(move || {
                        if hover.get() || focused.get() {
                            1_f32
                        } else {
                            0.
                        }
                    })
                    .child(
                        action(&format!("移至{}", other.name()), move || {
                            self.assign(&id, other)
                        })
                        .on_focus(move || focused.set(true))
                        .on_blur(move || focused.set(false))
                        .px(px(6.))
                        .h(px(22.))
                        .child(line(other.name(), 11., t.muted)),
                    )
                    .child(
                        crate::widgets::danger_icon_button("移出名单（归入通用）", CLOSE, 16., move || {
                            self.assign(&remove, Group::General)
                        })
                        .on_focus(move || focused.set(true))
                        .on_blur(move || focused.set(false))
                        .w(px(24.))
                        .h(px(24.)),
                    ),
            );
        self.draggable(card, key)
    }

    fn column(self, index: usize) -> View {
        let t = theme();
        let group = Group::COLUMNS[index];
        let draft = signal(String::new());
        let add = move || {
            let name = draft.get_untracked();
            if !name.trim().is_empty() {
                let app = name
                    .trim()
                    .trim_matches('"')
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default();
                if identity(app).0.is_empty() {
                    self.error.set("请输入软件名称".into());
                    return;
                }
                self.error.set(String::new());
                self.assign(app, group);
                draft.set(String::new());
            }
        };
        let items = computed(move || {
            let q = self.search.get().trim().to_lowercase();
            self.studio.prefs.with(|p| {
                let mut list = defaults()
                    .iter()
                    .filter(|a| {
                        p.group_of(a.key) == group
                            && (q.is_empty()
                                || a.key.contains(&q)
                                || a.label.to_lowercase().contains(&q)
                                || a.aliases.iter().any(|s| s.contains(&q)))
                    })
                    .map(|a| {
                        (
                            a.key.to_owned(),
                            a.label.to_owned(),
                            p.scene_overrides.contains_key(a.key),
                        )
                    })
                    .collect::<Vec<_>>();
                list.extend(
                    p.scene_overrides
                        .keys()
                        .filter(|key| {
                            key.contains(&q)
                                && !defaults().iter().any(|a| a.key == *key)
                                && p.group_of(key) == group
                        })
                        .map(|k| (k.clone(), k.clone(), true)),
                );
                list
            })
        });
        let active = move || self.target.get() == Some(group);
        view()
            .element_ref(&self.columns[index])
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .rounded(px(8.))
            .border_1()
            .transition_colors()
            .duration(duration(140.))
            .border_color(move || rgb(if active() { t.accent } else { t.line }))
            .bg(move || {
                rgb(if active() {
                    t.soft
                } else {
                    if dark() {
                        blend(t.overlay, t.bg, 70)
                    } else {
                        t.overlay
                    }
                })
            })
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .h(px(40.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(line(group.name(), 13., t.fg).font_weight(FontWeight::MEDIUM))
                    .child(dynamic(move || {
                        line(items.with(|v| v.len()).to_string(), 12., t.faint)
                    })),
            )
            .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
                let entries = items.get();
                view()
                    .p(px(10.))
                    .gap(px(4.))
                    .when(entries.is_empty(), |v| {
                        v.child(view().py(px(40.)).items_center().child(line(
                            if self.search.with(|q| q.trim().is_empty()) {
                                "拖入软件或下方添加"
                            } else {
                                "无匹配软件"
                            },
                            12.,
                            t.faint,
                        )))
                    })
                    .children(
                        entries
                            .into_iter()
                            .map(|(key, label, custom)| self.item(key, label, custom, group)),
                    )
            })))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .p(px(10.))
                    .child(
                        editor(
                            &format!("添加软件到{}", group.name()),
                            "添加软件名…",
                            28.,
                            move || draft.get(),
                            move |v| draft.set(v.into()),
                        )
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .py(px(2.))
                        .px(px(10.))
                        .on_submit(move |_: &str| add()),
                    )
                    .child(
                        tool(&format!("添加到{}", group.name()), PLUS, add)
                            .w(px(26.))
                            .h(px(26.))
                            .disabled(move || draft.with(|s| s.trim().is_empty())),
                    ),
            )
    }
}

pub fn dialog(s: Studio) -> View {
    let t = theme();
    let edit = Editor {
        studio: s,
        search: signal(String::new()),
        running: signal(Vec::new()),
        picker: signal(String::new()),
        loading: signal(false),
        error: signal(String::new()),
        columns: [element_ref(), element_ref()],
        target: signal(None),
    };
    let reset = signal(false);
    edit.refresh();
    if s.preview && std::env::args().nth(11).as_deref() == Some("scenelist") {
        edit.picker.set("chrome".into());
        edit.search.set("code".into());
    }
    view()
        .flex_1()
        .min_h(px(0.))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(6.))
                .px(px(20.))
                .py(px(12.))
                .border_b_1()
                .border_color(rgb(t.line))
                .child(
                    view()
                        .relative()
                        .w(px(224.))
                        .max_w(relative(0.5))
                        .child(
                            editor(
                                "搜索软件",
                                "搜索软件…",
                                28.,
                                move || edit.search.get(),
                                move |s| edit.search.set(s.into()),
                            )
                            .text_size(px(12.))
                            .py(px(2.))
                            .pl(px(32.)),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(10.))
                                .top(px(7.))
                                .pointer_events(PointerEvents::None)
                                .child(glyph(
                                    "M17 17l5 5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0",
                                    t.faint,
                                    14.,
                                )),
                        ),
                )
                .child(view().flex_1())
                .child({
                    let browse_label = if cfg!(target_os = "macos") {
                        "选择应用"
                    } else {
                        "选择程序"
                    };
                    secondary_face(action(browse_label, move || edit.browse()).h(px(28.)))
                        .child(glyph(FOLDER, t.fg, 14.))
                        .child(line(browse_label, 12., t.fg))
                })
                .child(
                    tool("刷新正在运行的软件", REFRESH, move || {
                        edit.refresh()
                    })
                    .w(px(26.))
                    .h(px(26.))
                    .disabled(move || edit.loading.get()),
                )
                .child(when(
                    move || s.prefs.with(|p| !p.scene_overrides.is_empty()),
                    move || button("恢复默认", false, move || reset.set(true)),
                )),
        )
        .child(when(
            move || edit.running.with(|list| !list.is_empty()),
            move || {
                view()
                    .px(px(20.))
                    .py(px(10.))
                    .gap(px(6.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(line("正在运行", 12., t.muted))
                    .child(scroll().max_h(px(90.)).child(dynamic(move || {
                        view().flex_row().flex_wrap().gap(px(6.)).children(
                            edit.running
                                .get()
                                .into_iter()
                                .map(|(key, label)| edit.chip(key, label)),
                        )
                    })))
            },
        ))
        .child(when(
            move || !edit.error.with(String::is_empty),
            move || view().px(px(20.)).child(line(edit.error.get(), 12., t.err)),
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .gap(px(16.))
                .px(px(20.))
                .py(px(16.))
                .child(edit.column(0))
                .child(edit.column(1)),
        )
        .child(dynamic(move || {
            if !reset.get() {
                return view().into_element();
            }
            confirm_modal_overlay(
                "恢复默认软件分类",
                "将清除你对开发工具与聊天软件的自定义分类，恢复为内置默认名单。",
                "恢复默认",
                true,
                move || {
                    reset.set(false);
                    s.prefs.update(|p| p.scene_overrides.clear());
                },
                move || reset.set(false),
            )
            .into_element()
        }))
        .child(
            view()
                .border_t_1()
                .border_color(rgb(t.line))
                .px(px(20.))
                .py(px(8.))
                .child(line(
                    "未在「开发 / 聊天」中的软件自动归入「通用」。",
                    12.,
                    t.muted,
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn refresh_apps_survives_button_owner_disposal_and_guards_destroyed_page() {
        static APPLIED_AFTER_BTN_DISPOSE: AtomicBool = AtomicBool::new(false);
        static LOADING_CLEARED: AtomicBool = AtomicBool::new(false);
        static APPLIED_AFTER_PAGE_DISPOSE: AtomicBool = AtomicBool::new(false);
        APPLIED_AFTER_BTN_DISPOSE.store(false, Ordering::Release);
        LOADING_CLEARED.store(false, Ordering::Release);
        APPLIED_AFTER_PAGE_DISPOSE.store(false, Ordering::Release);

        #[component]
        fn RefreshAppsScopeProbe() -> impl IntoElement {
            let mut s = Studio::new(false);
            s.preview = false;
            let loading = signal(false);
            let error = signal(String::new());

            // 场景 1：仅按钮所在子 Owner 销毁（模拟动态按钮重建），任务应继续完成并复位 loading。
            let (btn_owner, _) = nsh_core::element::create_root(|| {
                refresh_apps(s, loading, error, move |_names| {
                    APPLIED_AFTER_BTN_DISPOSE.store(true, Ordering::Release);
                    LOADING_CLEARED.store(!loading.get_untracked(), Ordering::Release);
                });
            });
            btn_owner.dispose();

            // 场景 2：连同页面信号所属 Owner 一起销毁，回写不得 panic 且不得再回调 apply。
            let (page_owner, _) = nsh_core::element::create_root(|| {
                let dead_loading = signal(false);
                let dead_error = signal(String::new());
                refresh_apps(s, dead_loading, dead_error, move |_names| {
                    APPLIED_AFTER_PAGE_DISPOSE.store(true, Ordering::Release);
                });
            });
            page_owner.dispose();
            view()
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("scenes 测试 tokio 运行时");
        let _rt_guard = rt.enter();
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(640.), px(480.)));
        core.mount_root(&nsh_core::element::Root::new::<RefreshAppsScopeProbe>(|| ()));
        core.commit().expect("scenes::refresh_apps 作用域测试");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            core.run_component_tasks();
            if APPLIED_AFTER_BTN_DISPOSE.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // 多推进几轮确保场景 2 后台任务也完成且未触发 panic。
        for _ in 0..10 {
            core.run_component_tasks();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            APPLIED_AFTER_BTN_DISPOSE.load(Ordering::Acquire),
            "refresh_apps 挂到根 Owner 后，按钮子 Owner 销毁不应取消刷新"
        );
        assert!(
            LOADING_CLEARED.load(Ordering::Acquire),
            "refresh_apps 完成后 loading 应复位为 false"
        );
        assert!(
            !APPLIED_AFTER_PAGE_DISPOSE.load(Ordering::Acquire),
            "页面信号已销毁时不得调用 apply 写已释放的局部信号"
        );
    }
}
