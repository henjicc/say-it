use super::*;
use crate::{
    application::Preferences,
    engine::cloud::PROVIDERS,
    provider::{CUSTOM_TAB, FIRST},
};

const LOCAL: &str = "local";
const ROW: f32 = 36.;

#[derive(Clone, PartialEq)]
pub(super) struct Source {
    pub key: String,
    pub tab: usize,
    pub name: String,
    pub brand: String,
    ready: Option<bool>,
}

// 来源顺序按稳定 ID 保存，增删服务或切换语言都不能改变路由 ID。
fn rank(order: &[String], key: &str, name: &str) -> (usize, String) {
    if let Some(i) = order.iter().position(|saved| saved == key) {
        return (i + 1, String::new());
    }
    if key == LOCAL {
        return (0, String::new());
    }
    let title = crate::i18n::t(name);
    let sort = match title.as_ref() {
        "阿里云百炼" => "aliyun",
        "硅基流动" => "guiji",
        "火山引擎" => "huoshan",
        "小米 MiMo" => "xiaomi",
        "智谱 AI" => "zhipu",
        _ => title.as_ref(),
    };
    (usize::MAX, sort.to_lowercase())
}

pub(super) fn picker_sources(p: &Preferences) -> Vec<Source> {
    let fixed = |tab: usize, name: &str| Source {
        key: String::new(),
        tab,
        name: name.into(),
        brand: String::new(),
        ready: None,
    };
    let mut rows = vec![fixed(0, "全部")];
    rows.extend(sources(p, 0));
    rows.push(fixed(2, "大模型服务"));
    rows.push(fixed(crate::plugins::TAB, "插件"));
    rows
}

fn sources(p: &Preferences, selected: usize) -> Vec<Source> {
    let mut rows = vec![Source {
        key: LOCAL.into(),
        tab: 1,
        name: "本地模型".into(),
        brand: LOCAL.into(),
        ready: None,
    }];
    let pending = p.pending_default().map(|(id, _)| id);
    for (index, (key, name)) in PROVIDERS.into_iter().enumerate() {
        let ready = p.asr_keys.contains(key)
            || (key == "volcengine" && p.asr_keys.contains("volcengine:arkApiKey"));
        let tab = FIRST + index;
        if index < 4 || ready || tab == selected || pending == Some(key) {
            rows.push(Source {
                key: key.into(),
                tab,
                name: name.into(),
                brand: key.into(),
                ready: Some(ready),
            });
        }
    }
    rows.extend(p.custom_providers.iter().map(|cp| Source {
        key: cp.id.clone(),
        tab: CUSTOM_TAB,
        name: cp.display_name.clone(),
        brand: cp.kind.clone(),
        ready: Some(p.provider_llm_ready(&cp.id)),
    }));
    rows.sort_by_cached_key(|src| rank(&p.model_source_order, &src.key, &src.name));
    rows
}

fn reorder(order: &mut Vec<String>, visible: &[Source], from: usize, gap: usize) {
    let mut next: Vec<_> = visible.iter().map(|row| row.key.clone()).collect();
    let key = next.remove(from);
    next.insert(if gap > from { gap - 1 } else { gap }, key);
    // 暂时隐藏的服务保留相对顺序，重新启用时能找回。
    order.retain(|key| !next.contains(key));
    next.append(order);
    *order = next;
}

pub(super) fn rank_tab(s: Studio, tab: usize) -> usize {
    match tab {
        0 => 0,
        2 => usize::MAX - 2,
        crate::plugins::TAB => usize::MAX - 1,
        3 => usize::MAX,
        _ => s.prefs.with_untracked(|p| {
            let custom = s.active_custom_provider.get_untracked();
            sources(p, tab)
                .iter()
                .position(|src| {
                    src.tab == tab
                        && (tab != CUSTOM_TAB || custom.as_deref() == Some(src.key.as_str()))
                })
                .unwrap_or(0)
                + 1
        }),
    }
}

pub(super) fn list(s: Studio, open: Signal<bool>) -> View {
    let t = theme();
    let rows = computed(move || s.prefs.with(|p| sources(p, s.tab.get())));
    view()
        .child(
            view()
                .flex_row()
                .mt(px(8.))
                .px(px(10.))
                .items_center()
                .justify_between()
                .child(line("模型来源", 12., t.faint))
                .child(tool(
                    "添加大模型服务",
                    "M12 5v14M5 12h14",
                    move || {
                        open.set(false);
                        s.modal.set(Some((Page::Models, 0)));
                    },
                )),
        )
        .child(dynamic(move || {
            let items = rows.get();
            let count = items.len();
            let dragging = signal(None::<(usize, usize)>);
            view().children(items.into_iter().enumerate().map(move |(index, src)| {
                let tab = src.tab;
                let marker = move |gap| {
                    when(
                        move || dragging.get().is_some_and(|(_, target)| target == gap),
                        move || {
                            view()
                                .absolute()
                                .top(px(if gap == index { -1. } else { ROW - 1. }))
                                .left(px(8.))
                                .right(px(8.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(rgb(t.accent))
                                .pointer_events(PointerEvents::None)
                        },
                    )
                };
                view()
                    .relative()
                    .claim_touches(TouchClaim::on_move().ask(|request: &ClaimRequest| {
                        if request.event.gesture.delta.y.0.abs() >= 4. {
                            request.claim();
                        }
                    }))
                    .on_responder_grant(move |_: &ResponderEvent| {
                        dragging.set(Some((index, index)))
                    })
                    .on_responder_move(move |event: &ResponderEvent| {
                        let gap = ((event.location.y.0 / ROW).round() as isize + index as isize)
                            .clamp(0, count as isize);
                        dragging.set(Some((index, gap as usize)));
                    })
                    .on_responder_terminate(move |_: &ResponderEvent| dragging.set(None))
                    .on_responder_release(move |_: &ResponderEvent| {
                        let current = dragging.get_untracked();
                        dragging.set(None);
                        if let Some((from, gap)) = current
                            && gap != from
                            && gap != from + 1
                        {
                            let visible = rows.get_untracked();
                            s.prefs.update(|p| {
                                reorder(&mut p.model_source_order, &visible, from, gap)
                            });
                        }
                    })
                    .child(dynamic(move || {
                        let selected = s.tab.get() == tab
                            && (tab != CUSTOM_TAB
                                || s.active_custom_provider.get().as_deref()
                                    == Some(src.key.as_str()));
                        let key = src.key.clone();
                        let graphic = if tab == 1 {
                            view().child(glyph(
                                "M3 4h18v6H3zM3 14h18v6H3zM6 7h1M6 17h1",
                                if selected { t.accent } else { t.muted },
                                15.,
                            ))
                        } else {
                            crate::provider::brand(&src.brand, 15.)
                        };
                        workspace::node(&src.name, selected, graphic, move || {
                            if tab == CUSTOM_TAB {
                                s.active_custom_provider.set(Some(key.clone()));
                            }
                            open.set(false);
                            workspace::select_tab(s, tab);
                        })
                        .opacity(move || {
                            if dragging.get().is_some_and(|(i, _)| i == index) {
                                0.45_f32
                            } else {
                                1.
                            }
                        })
                        .when_some(src.ready, |v, ready| {
                            v.child(view().flex_1()).child(
                                view()
                                    .size(px(8.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(if ready { t.success } else { t.faint }))
                                    .when(ready, |v| v.bg(rgb(t.success))),
                            )
                        })
                    }))
                    .child(marker(index))
                    .when(index + 1 == count, |v| v.child(marker(count)))
            }))
        }))
}

#[test]
fn dragged_source_order_preserves_hidden_providers_and_picker_ids() {
    let mut p = Preferences::default();
    let items = sources(&p, 0);
    let index = items.iter().position(|s| s.key == "bailian").unwrap();
    p.model_source_order = vec!["llm-deepseek".into()];
    reorder(&mut p.model_source_order, &items, index, 0);
    assert_eq!(p.model_source_order.last().unwrap(), "llm-deepseek");
    assert_eq!(sources(&p, 0)[0].tab, FIRST);
    let menu = picker_sources(&p);
    assert_eq!([menu[0].tab, menu[1].tab, menu[2].tab], [0, FIRST, 1]);
}
