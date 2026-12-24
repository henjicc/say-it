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

fn pinyin_sort_key(raw_name: &str) -> (u8, u8, String) {
    let stripped = raw_name
        .strip_prefix("专用翻译模型 · ")
        .or_else(|| raw_name.strip_prefix("Dedicated Translation · "))
        .unwrap_or(raw_name)
        .trim();
    let Some(first) = stripped.chars().next() else {
        return (b'~', 2, String::new());
    };
    if first.is_ascii_alphabetic() {
        return (
            first.to_ascii_uppercase() as u8,
            1,
            stripped.to_lowercase(),
        );
    }
    if first.is_ascii_digit() {
        return (b'0', first as u8, stripped.to_lowercase());
    }
    let known = match stripped {
        s if s.starts_with("阿") => Some((b'A', "aliyun")),
        s if s.starts_with("百") | s.starts_with("本") => Some((b'B', "ben")),
        s if s.starts_with("豆") => Some((b'D', "dou")),
        s if s.starts_with("硅") => Some((b'G', "guiji")),
        s if s.starts_with("火") | s.starts_with("华") => Some((b'H', "huoshan")),
        s if s.starts_with("阶") | s.starts_with("京") => Some((b'J', "jie")),
        s if s.starts_with("扣") | s.starts_with("快") => Some((b'K', "kuai")),
        s if s.starts_with("零") => Some((b'L', "ling")),
        s if s.starts_with("魔") | s.starts_with("秘") => Some((b'M', "mo")),
        s if s.starts_with("七") | s.starts_with("千") => Some((b'Q', "qian")),
        s if s.starts_with("商") | s.starts_with("深") => Some((b'S', "shen")),
        s if s.starts_with("天") | s.starts_with("腾") | s.starts_with("通") => Some((b'T', "teng")),
        s if s.starts_with("网") | s.starts_with("文") | s.starts_with("无") => Some((b'W', "wen")),
        s if s.starts_with("小") | s.starts_with("星") | s.starts_with("讯") => Some((b'X', "xiao")),
        s if s.starts_with("月") | s.starts_with("云") => Some((b'Y', "yue")),
        s if s.starts_with("智") | s.starts_with("字") | s.starts_with("自") => Some((b'Z', "zhipu")),
        _ => None,
    };
    if let Some((initial, py)) = known {
        return (initial, 0, format!("{py}:{stripped}"));
    }
    #[cfg(windows)]
    if ('\u{4e00}'..='\u{9fff}').contains(&first) {
        if let Some(initial) = win_pinyin_initial(first) {
            return (initial, 0, stripped.to_owned());
        }
    }
    if ('\u{4e00}'..='\u{9fff}').contains(&first) {
        return (b'Z', 0, stripped.to_owned());
    }
    (b'~', 2, stripped.to_lowercase())
}

#[cfg(windows)]
fn win_pinyin_initial(ch: char) -> Option<u8> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CompareStringEx(
            locale_name: *const u16,
            cmp_flags: u32,
            string1: *const u16,
            cch_count1: i32,
            string2: *const u16,
            cch_count2: i32,
            version_information: *const core::ffi::c_void,
            reserved: *const core::ffi::c_void,
            lparam: isize,
        ) -> i32;
    }
    const CSTR_EQUAL: i32 = 2;
    const CSTR_GREATER_THAN: i32 = 3;
    // "zh-CN_pronnl\0" UTF-16
    const LOCALE: &[u16] = &[
        b'z' as u16, b'h' as u16, b'-' as u16, b'C' as u16, b'N' as u16,
        b'_' as u16, b'p' as u16, b'r' as u16, b'o' as u16, b'n' as u16,
        b'n' as u16, b'l' as u16, 0,
    ];
    const BOUNDARIES: &[(u8, u16)] = &[
        (b'A', '阿' as u16),
        (b'B', '八' as u16),
        (b'C', '擦' as u16),
        (b'D', '哒' as u16),
        (b'E', '妸' as u16),
        (b'F', '发' as u16),
        (b'G', '旮' as u16),
        (b'H', '哈' as u16),
        (b'J', '击' as u16),
        (b'K', '咔' as u16),
        (b'L', '拉' as u16),
        (b'M', '妈' as u16),
        (b'N', '拿' as u16),
        (b'O', '哦' as u16),
        (b'P', '趴' as u16),
        (b'Q', '七' as u16),
        (b'R', '然' as u16),
        (b'S', '仨' as u16),
        (b'T', '他' as u16),
        (b'W', '挖' as u16),
        (b'X', '夕' as u16),
        (b'Y', '丫' as u16),
        (b'Z', '匝' as u16),
    ];
    let target = [ch as u16];
    for &(letter, boundary) in BOUNDARIES.iter().rev() {
        let bound = [boundary];
        let cmp = unsafe {
            CompareStringEx(
                LOCALE.as_ptr(),
                0,
                target.as_ptr(),
                1,
                bound.as_ptr(),
                1,
                core::ptr::null(),
                core::ptr::null(),
                0,
            )
        };
        if cmp == CSTR_GREATER_THAN || cmp == CSTR_EQUAL {
            return Some(letter);
        }
    }
    Some(b'A')
}

// 来源顺序按稳定 ID 保存，增删服务或切换语言都不能改变路由 ID。
fn rank(order: &[String], key: &str, name: &str) -> (usize, (u8, u8, String), String) {
    if let Some(i) = order.iter().position(|saved| saved == key) {
        return (i + 1, (0, 0, String::new()), String::new());
    }
    if key == LOCAL {
        return (0, (0, 0, String::new()), String::new());
    }
    let title = crate::i18n::t(name);
    (usize::MAX, pinyin_sort_key(title.as_ref()), key.to_owned())
}

pub(crate) const OTHER_TAB: usize = usize::MAX - 1;

pub(super) fn picker_sources(p: &Preferences) -> Vec<Source> {
    let fixed = |tab: usize, name: &str| Source {
        key: String::new(),
        tab,
        name: name.into(),
        brand: String::new(),
        ready: None,
    };
    let mut rows = vec![fixed(0, "全部"), fixed(usize::MAX, "默认")];
    rows.extend(sources(p, 0).into_iter().map(|mut src| {
        if src.tab == 1 {
            src.name = "本地".into();
        }
        src
    }));
    rows.push(fixed(OTHER_TAB, "其他"));
    rows.push(fixed(crate::plugins::TAB, "插件"));
    rows
}

fn sources(p: &Preferences, _selected: usize) -> Vec<Source> {
    let mut rows = vec![Source {
        key: LOCAL.into(),
        tab: 1,
        name: "本地模型".into(),
        brand: LOCAL.into(),
        ready: None,
    }];
    for (index, (key, name)) in PROVIDERS.into_iter().enumerate() {
        let ready = p.asr_keys.contains(key)
            || (key == "volcengine" && p.asr_keys.contains("volcengine:arkApiKey"));
        let tab = FIRST + index;
        // 默认仅预置前 4 家（百炼/硅基流动/Groq/火山引擎），其余 5 家仅在已配置密钥/模型且未被显式移除时展示（对齐主分支）。
        let optional_configured = ready
            || p.provider_models.get(key).is_some_and(|v| !v.is_empty())
            || p.provider_config.contains_key(key);
        let hidden = index >= 4
            && (!optional_configured || p.hidden_builtin_providers.iter().any(|h| h == key));
        if !hidden {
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
    // 独立 JS 插件（未通过 credential_provider 合并到内置供应商的）直接列在左侧模型来源中（对齐主分支）。
    for ext in &p.extensions {
        if ext.credential_provider.is_some() {
            continue;
        }
        let name = if !ext.display_name.trim().is_empty() {
            ext.display_name.clone()
        } else {
            ext.provider.clone()
        };
        let ready = ext.all_keys_saved(&p.asr_keys);
        rows.push(Source {
            key: format!("plugin:{}", ext.id),
            tab: crate::plugins::TAB,
            name,
            brand: format!("plugin:{}", ext.id),
            ready: Some(ready),
        });
    }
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
                        let is_plugin_row = tab == crate::plugins::TAB && src.key.starts_with("plugin:");
                        let selected = s.tab.get() == tab
                            && if tab == CUSTOM_TAB || is_plugin_row {
                                s.active_custom_provider.get().as_deref()
                                    == Some(src.key.as_str())
                            } else {
                                true
                            };
                        let key = src.key.clone();
                        let graphic = crate::provider::brand(&src.brand, 15.);
                        workspace::node(&src.name, selected, graphic, move || {
                            if tab == CUSTOM_TAB || is_plugin_row {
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
    p.hidden_builtin_providers.push("llm-deepseek".into());
    let items = sources(&p, 0);
    let index = items.iter().position(|s| s.key == "bailian").unwrap();
    p.model_source_order = vec!["llm-deepseek".into()];
    reorder(&mut p.model_source_order, &items, index, 0);
    assert_eq!(p.model_source_order.last().unwrap(), "llm-deepseek");
    assert_eq!(sources(&p, 0)[0].tab, FIRST);
    let menu = picker_sources(&p);
    assert_eq!(
        [menu[0].tab, menu[1].tab, menu[2].tab, menu[3].tab],
        [0, usize::MAX, FIRST, 1]
    );
}
