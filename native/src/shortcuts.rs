use super::*;
use application::{Binding, Shortcuts};
use nsh_core::keymap::{Key, Keystroke, When};
use nsh_core::platform::Os;

fn is_caps_lock(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "capslock" | "caps_lock" | "caps lock"
    )
}

fn contains_caps_lock(key: &str) -> bool {
    key.split('+').any(is_caps_lock)
}

fn normalize_recorded_key(key: &str, code: &str) -> String {
    if key.eq_ignore_ascii_case("capslock") || code.eq_ignore_ascii_case("capslock") {
        "capslock".into()
    } else {
        code.strip_prefix("Key")
            .or_else(|| code.strip_prefix("Digit"))
            .unwrap_or(if key == " " { "space" } else { key })
            .to_ascii_lowercase()
    }
}

pub const NAVIGATION: [(&str, Page); 5] = [
    ("mod+1", Page::Dictation),
    ("mod+2", Page::Captions),
    ("mod+3", Page::Transcript),
    ("mod+4", Page::Assistant),
    ("mod+,", Page::Settings),
];

fn parse(key: &str, platform: Os) -> Result<Keystroke, String> {
    if contains_caps_lock(key) {
        return Err("大写锁定键只能作为全局听写快捷键".into());
    }
    let k = Keystroke::parse(key, platform).map_err(|_| "无法识别这个组合键")?;
    if k.reserved(platform).is_some()
        || ["mod+shift+h", "mod+shift+m"]
            .into_iter()
            .chain(NAVIGATION.map(|(name, _)| name))
            .any(|name| Keystroke::parse(name, platform).ok() == Some(k))
    {
        return Err("这个快捷键已用于系统或窗口操作".into());
    }
    if !matches!(k.key, Key::F(_))
        && (!matches!(k.key, Key::Char(_))
            || !(k.modifiers.ctrl || k.modifiers.alt || k.modifiers.cmd))
    {
        return Err("请使用功能键，或搭配 Ctrl、Alt 或 Command 的组合键".into());
    }
    Ok(k)
}

#[derive(Default)]
struct Triggers {
    tap: bool,
    hold: bool,
}

fn bindings(entries: &Shortcuts, platform: Os) -> Result<Vec<(Keystroke, Triggers)>, String> {
    let mut groups: Vec<(Keystroke, Triggers)> = Vec::new();
    let mut caps_tap = false;
    let mut caps_hold = false;
    for entry in &entries.0 {
        if entry.key.is_empty() {
            continue;
        }
        if is_caps_lock(&entry.key) {
            let flag = if entry.hold { &mut caps_hold } else { &mut caps_tap };
            if *flag {
                return Err("该组合键已使用相同触发方式".into());
            }
            *flag = true;
            continue;
        }
        let key = parse(&entry.key, platform)?;
        let idx = groups
            .iter()
            .position(|(k, _)| *k == key)
            .unwrap_or_else(|| {
                groups.push((key, Triggers::default()));
                groups.len() - 1
            });
        let mode = &mut groups[idx].1;
        let flag = if entry.hold {
            &mut mode.hold
        } else {
            &mut mode.tap
        };
        if *flag {
            return Err("该组合键已使用相同触发方式".into());
        }
        *flag = true;
    }
    Ok(groups)
}

fn caps_lock_mode(entries: &Shortcuts) -> Result<Option<bool>, String> {
    let mut mode = None;
    for entry in entries.0.iter().filter(|entry| is_caps_lock(&entry.key)) {
        if let Some(previous) = mode {
            if previous != entry.hold {
                return Err("大写锁定键不能同时设置按一下和按住".into());
            }
            return Err("该组合键已使用相同触发方式".into());
        }
        mode = Some(entry.hold);
    }
    Ok(mode)
}

const CAPTION_KEY: usize = Shortcuts::LIMIT + 3;

fn validate_hotkeys(
    dictation: &Shortcuts,
    assistant: &[String; 3],
    caption: &str,
    profiles: &[crate::application::Profile],
    platform: Os,
) -> Result<(), String> {
    caps_lock_mode(dictation)?;
    let mut used = bindings(dictation, platform)?
        .into_iter()
        .map(|v| v.0)
        .collect::<Vec<_>>();
    for entry in assistant
        .iter()
        .map(String::as_str)
        .chain([caption])
        .chain(profiles.iter().map(|p| p.shortcut_key.trim()))
        .filter(|s| !s.is_empty())
    {
        if is_caps_lock(entry) {
            return Err("大写锁定键只能作为全局听写快捷键".into());
        }
        let key = parse(entry, platform)?;
        if used.contains(&key) {
            return Err("这个组合键已分配给其他功能".into());
        }
        used.push(key);
    }
    Ok(())
}

fn has_any_dictation_key(
    shortcuts: &Shortcuts,
    profiles: &[crate::application::Profile],
) -> bool {
    shortcuts.0.iter().any(|v| !v.key.is_empty())
        || profiles
            .iter()
            .any(|p| p.enabled && !p.shortcut_key.trim().is_empty())
}

fn set_binding(s: Studio, i: usize, update: impl FnOnce(&mut Binding)) -> bool {
    let mut next = s.prefs.with_untracked(|p| p.shortcuts.clone());
    update(&mut next.0[i]);
    let (valid, any_key) = s.prefs.with_untracked(|p| {
        (
            validate_hotkeys(&next, &p.assistant_keys, &p.caption_key, &p.profiles, os()),
            has_any_dictation_key(&next, &p.profiles),
        )
    });
    match valid {
        Ok(()) => {
            if !any_key {
                s.global_key.set(false)
            }
            s.prefs.update(|p| p.shortcuts = next);
            s.message.set(String::new());
            true
        }
        Err(message) => {
            s.message.set(message);
            false
        }
    }
}

pub fn format_key(key: &str) -> String {
    if key.trim().is_empty() {
        return String::new();
    }
    if is_caps_lock(key) {
        return "Caps Lock".into();
    }
    match parse(key, os()) {
        Ok(k) => k.label(os(), cfg!(target_os = "macos")).replace('+', " + "),
        Err(_) => key.to_owned(),
    }
}

pub fn validate_profile_key(
    p: &crate::application::Preferences,
    profile_id: &str,
    raw: &str,
) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let key = parse(trimmed, os())?;
    let global_keys = bindings(&p.shortcuts, os())?
        .into_iter()
        .map(|v| v.0)
        .collect::<Vec<_>>();
    if global_keys.contains(&key) {
        return Err("这个组合键已分配给全局听写快捷键".into());
    }
    for entry in p
        .assistant_keys
        .iter()
        .map(String::as_str)
        .chain([p.caption_key.as_str()])
        .filter(|s| !s.is_empty())
    {
        if parse(entry, os()).ok() == Some(key) {
            return Err("这个组合键已分配给其他功能".into());
        }
    }
    for other in &p.profiles {
        if other.id == profile_id || other.shortcut_key.trim().is_empty() {
            continue;
        }
        if parse(&other.shortcut_key, os()).ok() == Some(key) {
            return Err("这个组合键已分配给其他听写方案".into());
        }
    }
    Ok(())
}

pub fn profile_recorder(
    s: Studio,
    slot: usize,
    current_key: impl Fn() -> String + Copy + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_save: impl Fn(String) + Copy + 'static,
) -> View {
    let t = theme();
    let anchor = element_ref();
    let active = computed(move || s.recording_key.get() == Some(slot));
    let preview = signal(String::new());
    let cancel = move || {
        if s.recording_key.get_untracked() == Some(slot) {
            s.recording_key.set(None);
        }
        preview.set(String::new());
    };
    cleanup(move || {
        if s.recording_key.try_get() == Some(Some(slot)) {
            s.recording_key.set(None);
        }
    });
    let down = move |e: &KeyEvent| {
        if e.repeat || e.modifiers.alt_graph {
            return;
        }
        let key = e.key.as_ref();
        if !active.get_untracked() {
            if matches!(key, "Delete" | "Backspace") && e.modifiers == Default::default() {
                on_save(String::new());
            }
            return;
        }
        if key == "Escape" {
            cancel();
            return;
        }
        let m = e.modifiers;
        let mut parts = Vec::<String>::new();
        for (held, name) in [
            (m.ctrl, "ctrl"),
            (m.alt, "alt"),
            (m.shift, "shift"),
            (m.cmd, "cmd"),
        ] {
            if held {
                parts.push(name.into());
            }
        }
        if matches!(key, "Control" | "Meta" | "Shift" | "Alt") {
            preview.set(
                parts
                    .into_iter()
                    .map(|v| match v.as_str() {
                        "ctrl" => "Ctrl",
                        "alt" => "Alt",
                        "cmd" => "Cmd",
                        _ => "Shift",
                    })
                    .collect::<Vec<_>>()
                    .join(" + ")
                    + " + …",
            );
            return;
        }
        parts.push(normalize_recorded_key(key, e.code.as_ref()));
        on_save(parts.join("+").to_ascii_lowercase());
        cancel();
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(
            action("录制方案快捷键", move || {
                if disabled() {
                    return;
                }
                if active.get_untracked() {
                    cancel();
                    return;
                }
                anchor.focus();
                s.recording_key.set(Some(slot));
            })
            .element_ref(&anchor)
            .on_key_down(down)
            .on_blur(cancel)
            .disabled(disabled)
            .h(px(28.))
            .min_w(px(124.))
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(move || rgb(if active.get() { t.accent } else { t.edge }))
            .bg(move || rgb(if active.get() { t.soft } else { t.surface }))
            .hover(move |v| v.border_color(rgb(t.accent)))
            .child(dynamic(move || {
                let raw = current_key();
                let txt = if active.get() {
                    let pv = preview.get();
                    if pv.is_empty() {
                        "按下组合键…".to_owned()
                    } else {
                        pv
                    }
                } else if raw.is_empty() {
                    "点击设置".to_owned()
                } else {
                    format_key(&raw)
                };
                line(
                    txt,
                    12.,
                    if active.get() {
                        t.accent
                    } else if raw.is_empty() {
                        t.subtle
                    } else {
                        t.fg
                    },
                )
            })),
        )
        .child(when(
            move || !current_key().is_empty(),
            move || {
                tool("清除快捷键", CLOSE, move || {
                    cancel();
                    on_save(String::new());
                })
                .w(px(26.))
                .h(px(26.))
            },
        ))
}

fn label(key: &str) -> String {
    if key.is_empty() {
        return "点击设置".into();
    }
    if is_caps_lock(key) {
        return "Caps Lock".into();
    }
    match parse(key, os()) {
        Ok(k) => k.label(os(), cfg!(target_os = "macos")).replace('+', " + "),
        Err(_) => "请重新设置".into(),
    }
}
pub fn primary(s: Studio) -> Option<Binding> {
    s.prefs.with(|p| {
        p.shortcuts
            .0
            .iter()
            .find(|b| !b.key.is_empty() && (cfg!(windows) || !b.hold))
            .cloned()
    })
}
pub fn key_label(s: Studio) -> String {
    primary(s).map_or_else(|| "未设置".into(), |entry| label(&entry.key))
}
pub fn hold(s: Studio) -> bool {
    primary(s).is_some_and(|b| b.hold)
}
pub fn prompt(s: Studio) -> String {
    if primary(s).is_none() {
        return "请先设置快捷键".into();
    }
    format!(
        "{} {}",
        if hold(s) { "按住" } else { "按一下" },
        key_label(s)
    )
}

fn caption_enabled(s: Studio, bound: &str, global: bool) -> bool {
    !s.exiting.get()
        && s.recording_key.get_untracked().is_none()
        && s.modal.get_untracked().is_none()
        && global == s.global_caption.get_untracked()
        && s.prefs.with_untracked(|p| p.caption_key == bound)
}

#[cfg(windows)]
static CAPS_TASK_STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

#[cfg(windows)]
fn disable_capslock(s: Studio) {
    capslock::set_binding(false, false);
    if s.held
        .get_untracked()
        .as_ref()
        .is_some_and(|held| held.vk == 0x14)
    {
        s.held.set(None);
    }
}

#[cfg(windows)]
fn start_capslock_task(s: Studio) {
    if CAPS_TASK_STARTED.set(()).is_err() {
        return;
    }
    let Some(mut events) = capslock::events() else {
        return;
    };
    spawn(async move {
        while let Some(event) = events.recv().await {
            if s.exiting.get()
                || !s.global_key.get_untracked()
                || s.recording_key.get_untracked().is_some()
                || s.modal.get_untracked().is_some()
            {
                continue;
            }
            let target = delivery::Target::foreground();
            if target.is_none()
                && s.busy.get_untracked().is_none()
                && !delivery::local_window()
            {
                continue;
            }
            match event {
                capslock::Event::Toggle => delivery::trigger(s, target),
                capslock::Event::Start => {
                    if s.held.get_untracked().is_none()
                        && matches!(
                            s.busy.get_untracked(),
                            None | Some((Page::Dictation, Activity::Mic))
                        )
                    {
                        s.held.set(Some(crate::state::HeldKey {
                            vk: 0x14,
                            paired: false,
                            target,
                            profile_id: None,
                        }));
                    }
                }
                capslock::Event::Stop => {}
            }
        }
    });
}

pub fn bind(s: Studio, global: bool) {
    if s.preview {
        return;
    }
    let keys = computed(move || s.prefs.with(|p| p.shortcuts.clone()));
    let assistants = computed(move || s.prefs.with(|p| p.assistant_keys.clone()));
    let caption = computed(move || s.prefs.with(|p| p.caption_key.clone()));
    effect(move || {
        if s.recording_key.get().is_some() || s.modal.get().is_some() {
            #[cfg(windows)]
            if global {
                disable_capslock(s);
            }
            return;
        }
        let dictation_keys = keys.get();
        #[cfg(windows)]
        if global {
            let caps_mode = caps_lock_mode(&dictation_keys).ok().flatten();
            let enabled = s.global_key.get() && caps_mode.is_some();
            if enabled {
                capslock::set_binding(true, caps_mode.unwrap_or(false));
                start_capslock_task(s);
            } else {
                disable_capslock(s);
            }
        }
        let entries = assistants.get();
        let subtitle = caption.get();
        let profiles = s.prefs.with(|p| p.profiles.clone());
        if let Err(e) = validate_hotkeys(&dictation_keys, &entries, &subtitle, &profiles, os()) {
            s.message.set(e);
            return;
        }
        if !subtitle.is_empty() && global == s.global_caption.get() {
            let bound = subtitle.clone();
            let press = move || {
                if !caption_enabled(s, &bound, global) {
                    return;
                }
                match s.busy.get_untracked() {
                    Some((Page::Captions, Activity::Mic)) => s.stop(),
                    None => s.start(Page::Captions, engine::Source::Live),
                    _ => {}
                }
            };
            if global {
                let registered = desk::register_global_shortcut(&subtitle, press);
                spawn(async move {
                    if !registered.await
                        && caption.get_untracked() == subtitle
                        && s.global_caption.get_untracked()
                    {
                        s.global_caption.set(false);
                        s.message
                            .set("字幕快捷键已被占用，仅在测试版窗口内生效".into())
                    }
                });
            } else {
                on_key_with(
                    &subtitle,
                    KeyOptions {
                        when: When::Always,
                        ..Default::default()
                    },
                    move |_| press(),
                )
            }
        }
        for (i, key) in entries.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
            #[cfg(windows)]
            if delivery::Origin::Assistant(i).enabled(s) {
                if global {
                    let registered = desk::register_global_shortcut(key, move || {
                        delivery::trigger_assistant(s, i)
                    });
                    spawn(async move {
                        if !registered.await {
                            s.global_assistant.update(|enabled| enabled[i] = false);
                            s.message.set("助手快捷键已被占用，请换一个组合键".into());
                        }
                    });
                }
                continue;
            }
            if global {
                continue;
            }
            on_key_with(
                key,
                KeyOptions {
                    when: When::Always,
                    ..Default::default()
                },
                move |_| s.voice_input(i),
            )
        }
    });
    let profile_keys = computed(move || {
        s.prefs.with(|p| {
            p.profiles
                .iter()
                .filter(|item| item.enabled && !item.shortcut_key.trim().is_empty())
                .map(|item| (item.id.clone(), item.shortcut_key.clone(), item.shortcut_hold))
                .collect::<Vec<_>>()
        })
    });
    effect(move || {
        if global != s.global_key.get() || s.recording_key.get().is_some() {
            return;
        }
        let groups = match bindings(&keys.get(), os()) {
            Ok(groups) => groups,
            Err(err) => {
                s.message.set(err);
                return;
            }
        };
        let mut used_profile_keys = groups.iter().map(|(k, _)| *k).collect::<Vec<_>>();
        for reserved in assistants
            .get()
            .into_iter()
            .chain(std::iter::once(caption.get()))
            .filter(|v| !v.is_empty())
        {
            if let Ok(parsed) = parse(&reserved, os()) {
                used_profile_keys.push(parsed);
            }
        }
        for (pid, raw_key, hold) in profile_keys.get() {
            let Ok(parsed) = parse(&raw_key, os()) else {
                continue;
            };
            if used_profile_keys.contains(&parsed) {
                continue;
            }
            used_profile_keys.push(parsed);
            let name = parsed.to_string();
            let display_key = format_key(&raw_key);
            let pid_press = pid.clone();
            let press = move || {
                if s.recording_key.get_untracked().is_some()
                    || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                        && s.busy.get_untracked().is_none()
                    || global != s.global_key.get_untracked()
                {
                    return;
                }
                #[cfg(windows)]
                let target = if global {
                    let target = delivery::Target::foreground();
                    if target.is_none()
                        && s.busy.get_untracked().is_none()
                        && !delivery::local_window()
                    {
                        return;
                    }
                    target
                } else {
                    None
                };
                #[cfg(windows)]
                if hold {
                    if let Some(vk) = parsed.key.virtual_key()
                        && s.held.get_untracked().is_none()
                        && matches!(
                            s.busy.get_untracked(),
                            None | Some((Page::Dictation, Activity::Mic))
                        )
                    {
                        s.held.set(Some(crate::state::HeldKey {
                            vk,
                            paired: false,
                            target,
                            profile_id: Some(pid_press.clone()),
                        }));
                    }
                    return;
                }
                #[cfg(windows)]
                delivery::trigger_profile(s, target, pid_press.clone());
                #[cfg(not(windows))]
                {
                    let _ = hold;
                    if s.busy.get_untracked().is_none() {
                        s.active_profile_id.replace(Some(pid_press.clone()));
                    }
                    toggle_dictation(s);
                    if s.busy.get_untracked().is_none() {
                        s.active_profile_id.replace(None);
                    }
                }
            };
            if global {
                let registered = desk::register_global_shortcut(&name, press);
                spawn(async move {
                    if !registered.await {
                        s.message.set(format!(
                            "听写方案快捷键「{display_key}」不可用，可能已被其他程序占用"
                        ));
                    }
                });
            } else {
                on_key_with(
                    &name,
                    KeyOptions {
                        when: When::Always,
                        ..Default::default()
                    },
                    move |_| press(),
                );
            }
        }
        for (key, mode) in groups {
            let name = key.to_string();
            #[cfg(not(windows))]
            if mode.hold {
                s.message
                    .set("此平台暂不支持按住听写，请重新设置触发方式".into());
                if !mode.tap {
                    continue;
                }
            }
            let press = move || {
                if s.recording_key.get_untracked().is_some()
                    || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                        && s.busy.get_untracked().is_none()
                    || global != s.global_key.get_untracked()
                {
                    return;
                }
                #[cfg(windows)]
                let target = if global {
                    let target = delivery::Target::foreground();
                    if target.is_none()
                        && s.busy.get_untracked().is_none()
                        && !delivery::local_window()
                    {
                        return;
                    }
                    target
                } else {
                    None
                };
                #[cfg(windows)]
                if mode.hold {
                    if let Some(vk) = key.key.virtual_key() {
                        if s.held.get_untracked().is_none()
                            && matches!(
                                s.busy.get_untracked(),
                                None | Some((Page::Dictation, Activity::Mic))
                            )
                        {
                            s.held.set(Some(crate::state::HeldKey {
                                vk,
                                paired: mode.tap,
                                target,
                                profile_id: None,
                            }));
                        }
                    }
                    return;
                }
                #[cfg(windows)]
                delivery::trigger(s, target);
                #[cfg(not(windows))]
                toggle_dictation(s)
            };
            if global {
                let result = desk::register_global_shortcut(&name, press);
                spawn(async move {
                    if !result.await {
                        s.global_key.set(false);
                        s.message
                            .set("全局听写快捷键不可用，可能已被其他程序占用".into());
                    }
                });
            } else {
                on_key_with(
                    &name,
                    KeyOptions {
                        when: When::Always,
                        ..Default::default()
                    },
                    move |_| press(),
                );
            }
        }
    });
}

pub fn assistant_label(s: Studio, index: usize) -> Option<String> {
    s.prefs.with(|p| {
        p.assistant_keys
            .get(index)
            .filter(|v| !v.is_empty())
            .map(|v| label(v))
    })
}
pub fn caption_row(s: Studio) -> View {
    let key = row("快捷键", recorder(s, CAPTION_KEY, false)).tooltip(line(
        "按一下开始实时字幕，再按一下结束。默认仅在测试版窗口内生效。",
        12.,
        theme().fg,
    ));
    view().child(key).child(when(
        move || s.prefs.with(|p| !p.caption_key.is_empty()),
        move || {
            let label = "全局快捷键";
            row(
                label,
                switch(
                    label,
                    move || s.global_caption.get(),
                    move || s.global_caption.update(|v| *v = !*v),
                )
                .disabled(move || s.busy.get().is_some() || s.recording_key.get().is_some()),
            )
            .tooltip(line(
                "仅本次运行有效。开启后可在其他应用中启动或结束实时字幕。",
                12.,
                theme().fg,
            ))
        },
    ))
}
pub fn assistant_row(s: Studio, index: usize, title: &str) -> View {
    row(title, recorder(s, Shortcuts::LIMIT + index, false))
}
#[cfg(windows)]
pub fn assistant_access(s: Studio, index: usize) -> View {
    let label = "全局快捷键";
    let unavailable = move || !s.external_ready(index);
    let name = match index {
        0 => "仅本次运行。本地翻译将单行译文输入原输入框，云端翻译需手动提交。",
        1 => {
            "仅本次运行。选中文字后说出修改要求，未选中时修改原输入框内的上一次输入。云端编辑需手动提交。"
        }
        _ => "仅本次运行。读取输入框中的选区作为提问上下文，需手动提交。",
    };
    view()
        .child(row(
            label,
            switch(
                label,
                move || s.global_assistant.get()[index] && !unavailable(),
                move || s.global_assistant.update(|a| a[index] = !a[index]),
            )
            .disabled(move || {
                unavailable() || s.busy.get().is_some() || assistant_label(s, index).is_none()
            }),
        ))
        .child(dynamic(move || {
            line(
                if unavailable() {
                    "请先配置语音识别和助手模型。"
                } else {
                    name
                },
                12.,
                theme().subtle,
            )
        }))
}
pub fn guide_key(key: &str) -> String {
    if key.is_empty() {
        "未设置".into()
    } else {
        label(key)
    }
}
fn presets() -> [String; 3] {
    [
        Shortcuts::default().0[0].key.clone(),
        "alt+space".into(),
        "ctrl+space".into(),
    ]
}
pub fn guide(s: Studio) -> View {
    let t = theme();
    let selected = computed(move || s.prefs.with(|p| p.shortcuts.0[0].key.clone()));
    view()
        .py(px(16.))
        .gap(px(14.))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(12.))
                .items_center()
                .justify_between()
                .child(line("选择或自定义按键", 13., t.fg).font_weight(FontWeight::MEDIUM))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.))
                        .items_center()
                        .max_w(relative(1.))
                        .children(presets().map(move |key| {
                            let caption = label(&key);
                            let name = caption.clone();
                            let selected = computed(move || {
                                s.recording_key.get().is_none() && label(&selected.get()) == name
                            });
                            action(&caption, move || {
                                set_binding(s, 0, |b| b.key = key.clone());
                            })
                            .h(px(28.))
                            .rounded(px(5.))
                            .px(px(12.))
                            .border_1()
                            .border_color(move || {
                                rgb(if selected.get() { t.control.bg } else { t.edge })
                            })
                            .bg(move || {
                                rgb(if selected.get() {
                                    t.control.bg
                                } else {
                                    t.surface
                                })
                            })
                            .hover(move |v| v.border_color(rgb(t.accent)))
                            .child(
                                text(crate::i18n::t(&caption).into_owned())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(move || {
                                        rgb(if selected.get() {
                                            t.control.fg
                                        } else {
                                            t.muted
                                        })
                                    }),
                            )
                        }))
                        .child(recorder(s, 0, true).flex_none()),
                ),
        )
        .when(cfg!(windows), |v| {
            v.child(
                view()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .pt(px(14.))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(line("触发方式", 13., t.fg).font_weight(FontWeight::MEDIUM))
                    .child(mode(s, 0, true)),
            )
        })
}

fn recorder(s: Studio, i: usize, guide: bool) -> View {
    let t = theme();
    let anchor = element_ref();
    let active = computed(move || s.recording_key.get() == Some(i));
    let preview = signal(String::new());
    let cancel = move || {
        if s.recording_key.get_untracked() == Some(i) {
            s.recording_key.set(None)
        }
        preview.set(String::new());
    };
    cleanup(move || {
        if s.recording_key.try_get() == Some(Some(i)) {
            s.recording_key.set(None)
        }
    });
    let save = move |key: String| {
        if i >= Shortcuts::LIMIT {
            let (mut keys, mut caption) = s
                .prefs
                .with_untracked(|p| (p.assistant_keys.clone(), p.caption_key.clone()));
            if i == CAPTION_KEY {
                caption = key
            } else {
                keys[i - Shortcuts::LIMIT] = key
            }
            match s.prefs.with_untracked(|p| {
                validate_hotkeys(&p.shortcuts, &keys, &caption, &p.profiles, os())
            }) {
                Err(e) => s.message.set(e),
                Ok(()) => {
                    if i == CAPTION_KEY {
                        s.global_caption.set(false);
                    }
                    #[cfg(windows)]
                    if i != CAPTION_KEY {
                        s.global_assistant
                            .update(|a| a[i - Shortcuts::LIMIT] = false)
                    }
                    s.prefs.update(|p| {
                        p.assistant_keys = keys;
                        p.caption_key = caption;
                    });
                    s.message.set(String::new());
                    cancel()
                }
            }
        } else if set_binding(s, i, |b| b.key = key) {
            cancel()
        }
    };
    effect(move || {
        if !s.preview && active.get() && desk::window_state().is_some_and(|w| !w.focused) {
            cancel()
        }
    });
    let down = move |e: &KeyEvent| {
        if e.repeat || e.modifiers.alt_graph {
            return;
        }
        let key = e.key.as_ref();
        if !active.get_untracked() {
            if matches!(key, "Delete" | "Backspace") && e.modifiers == Default::default() {
                save(String::new())
            }
            return;
        }
        if key == "Escape" {
            cancel();
            return;
        }
        let m = e.modifiers;
        let mut parts = Vec::<String>::new();
        for (held, name) in [
            (m.ctrl, "ctrl"),
            (m.alt, "alt"),
            (m.shift, "shift"),
            (m.cmd, "cmd"),
        ] {
            if held {
                parts.push(name.into())
            }
        }
        if matches!(key, "Control" | "Meta" | "Shift" | "Alt") {
            preview.set(
                parts
                    .into_iter()
                    .map(|v| match v.as_str() {
                        "ctrl" => "Ctrl",
                        "alt" => "Alt",
                        "cmd" => "Cmd",
                        _ => "Shift",
                    })
                    .collect::<Vec<_>>()
                    .join(" + ")
                    + " + …",
            );
            return;
        }
        parts.push(normalize_recorded_key(key, e.code.as_ref()));
        save(parts.join("+").to_ascii_lowercase())
    };
    view()
        .flex_row()
        .items_center()
        .max_w(relative(if !guide && i == 0 { 0.68 } else { 1. }))
        .min_w(px(0.))
        .child(
            action("录制快捷键", move || {
                if active.get_untracked() {
                    cancel();
                    return;
                }
                anchor.focus();
                s.recording_key.set(Some(i))
            })
            .element_ref(&anchor)
            .on_key_down(down)
            .on_blur(cancel)
            .when(guide, |v| v.h(px(28.)).bg(rgb(t.surface)).rounded(px(5.)))
            .min_w(px(0.))
            .border_1()
            .border_color(move || -> AdaptiveColor {
                if active.get() {
                    rgb(t.accent).into()
                } else if guide {
                    rgb(t.edge).into()
                } else {
                    rgba(0).into()
                }
            })
            .child(
                text(move || {
                    let raw = if active.get() {
                        let v = preview.get();
                        if v.is_empty() {
                            "请按下按键…".into()
                        } else {
                            v
                        }
                    } else if guide {
                        s.prefs.with(|p| {
                            let key = &p.shortcuts.0[0].key;
                            if key.is_empty() || presets().iter().any(|k| label(k) == label(key)) {
                                "自定义录制".into()
                            } else {
                                format!("{}（重录）", label(key))
                            }
                        })
                    } else if i == CAPTION_KEY {
                        s.prefs.with(|p| label(&p.caption_key))
                    } else if i >= Shortcuts::LIMIT {
                        assistant_label(s, i - Shortcuts::LIMIT)
                            .unwrap_or_else(|| "点击设置".into())
                    } else {
                        s.prefs.with(|p| {
                            p.shortcuts
                                .0
                                .get(i)
                                .map_or(String::new(), |b| label(&b.key))
                        })
                    };
                    crate::i18n::t(&raw).into_owned()
                })
                .font_family(FONT)
                .text_size(px(13.))
                .min_w(px(0.))
                .truncate()
                .text_color(move || -> AdaptiveColor {
                    rgb(if active.get() { t.accent } else { t.fg }).into()
                }),
            ),
        )
        .child(when(
            move || {
                !guide
                    && !active.get()
                    && if i == CAPTION_KEY {
                        s.prefs.with(|p| !p.caption_key.is_empty())
                    } else if i >= Shortcuts::LIMIT {
                        assistant_label(s, i - Shortcuts::LIMIT).is_some()
                    } else {
                        s.prefs
                            .with(|p| p.shortcuts.0.get(i).is_some_and(|b| !b.key.is_empty()))
                    }
            },
            move || tool("清除快捷键", CLOSE, move || save(String::new())).w(px(24.)),
        ))
}
fn mode(s: Studio, i: usize, guide: bool) -> View {
    segments(
        &["按一下", if guide { "按住说话" } else { "按住" }],
        move || {
            s.prefs
                .with(|p| usize::from(p.shortcuts.0.get(i).is_some_and(|b| b.hold)))
        },
        move |value| {
            if !cfg!(windows) && value == 1 {
                s.message.set("此平台暂不支持按住听写".into());
                return;
            }
            set_binding(s, i, |b| b.hold = value == 1);
        },
    )
    .w(px(if guide { 146. } else { 130. }))
}

pub fn rows(s: Studio) -> View {
    let count = computed(move || s.prefs.with(|p| p.shortcuts.0.len()));
    view()
        .child(row("快捷键", recorder(s, 0, false)))
        .when(
            cfg!(windows) || s.prefs.with_untracked(|p| p.shortcuts.0[0].hold),
            |v| v.child(row("触发方式", mode(s, 0, false))),
        )
        .child(row(
            "备用快捷键",
            secondary("＋  添加备用快捷键", move || {
                reveal();
                s.prefs.update(|p| {
                    let hold = p.shortcuts.0[0].hold;
                    p.shortcuts.0.push(Binding {
                        key: String::new(),
                        hold,
                    })
                })
            })
            .disabled(move || count.get() >= Shortcuts::LIMIT),
        ))
        .child(dynamic(move || {
            view().children((1..count.get()).map(move |i| {
                view()
                    .flex_row()
                    .items_center()
                    .min_h(px(42.))
                    .gap(px(4.))
                    .child(line(format!("备用 {i}"), 12., theme().muted))
                    .when(
                        cfg!(windows) || s.prefs.with_untracked(|p| p.shortcuts.0[i].hold),
                        |v| v.child(mode(s, i, false)),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .items_end()
                            .child(recorder(s, i, false)),
                    )
                    .child(tool(
                        "删除备用快捷键",
                        "M3 6H21M9 6V3H15V6M5 6L6 21H18L19 6M10 10V17M14 10V17",
                        move || {
                            s.recording_key.set(None);
                            reveal();
                            s.prefs.update(|p| {
                                p.shortcuts.0.remove(i);
                            });
                            if !s.prefs
                                .with_untracked(|p| has_any_dictation_key(&p.shortcuts, &p.profiles))
                            {
                                s.global_key.set(false)
                            }
                        },
                    ))
            }))
        }))
}

pub fn overview(s: Studio) -> View {
    let t = theme();
    let count = computed(move || s.prefs.with(|p| p.shortcuts.0.len()));
    let profiles = computed(move || {
        s.prefs.with(|p| {
            p.profiles
                .iter()
                .enumerate()
                .filter(|(_, prof)| !prof.shortcut_key.trim().is_empty())
                .map(|(idx, prof)| {
                    let title = if prof.name.trim().is_empty() {
                        format!("听写方案 {}", idx + 1)
                    } else {
                        prof.name.clone()
                    };
                    (prof.id.clone(), idx, title)
                })
                .collect::<Vec<_>>()
        })
    });
    let toggle_badge = move |has_key: bool| {
        if has_key {
            line("按一下", 12., t.subtle).flex_none().into_element()
        } else {
            view().into_element()
        }
    };
    let mode_select = move |read_hold: Box<dyn Fn() -> bool>, set_hold: Box<dyn Fn(bool)>| {
        let open = signal(false);
        let anchor = element_ref();
        let read_cur = std::rc::Rc::new(read_hold);
        let read_menu = read_cur.clone();
        let write_fn = std::rc::Rc::new(set_hold);
        view()
            .child(
                action("触发方式", move || open.update(|b| *b = !*b))
                    .element_ref(&anchor)
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(6.))
                    .hover(move |v| v.bg(rgb(t.well)))
                    .child(dynamic(move || {
                        line(if read_cur() { "按住" } else { "按一下" }, 13., t.fg)
                    }))
                    .child(glyph(DOWN, t.muted, 14.)),
            )
            .child(dynamic(move || {
                if !open.get() || outgoing() {
                    return view().h(px(0.)).into_element();
                }
                let cur_hold = read_menu();
                let w1 = write_fn.clone();
                let w2 = write_fn.clone();
                overlay()
                    .anchor(&anchor)
                    .align(nsh_core::overlay::Align::End)
                    .placement(nsh_core::overlay::Placement::Bottom)
                    .offset(px(4.))
                    .w(px(108.))
                    .on_press_outside(move |_: &Point<Points>| open.set(false))
                    .on_cancel(move || open.set(false))
                    .child(
                        view()
                            .p(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(t.edge))
                            .bg(rgb(t.overlay))
                            .shadow(menu_shadow())
                            .children([(false, "按一下"), (true, "按住")].map(|(hold_val, lbl)| {
                                let active = cur_hold == hold_val;
                                let wf = if hold_val { w2.clone() } else { w1.clone() };
                                action(lbl, move || {
                                    if !cfg!(windows) && hold_val {
                                        s.message.set("此平台暂不支持按住听写".into());
                                        open.set(false);
                                        return;
                                    }
                                    wf(hold_val);
                                    open.set(false);
                                })
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(5.))
                                .justify_between()
                                .when(active, |v| {
                                    v.bg(rgb(accent())).hover(|v| v.bg(rgb(accent())))
                                })
                                .when(!active, |v| v.hover(move |v| v.bg(rgb(t.hover))))
                                .child(line(lbl, 13., if active { on_accent() } else { t.fg }))
                            })),
                    )
                    .into_element()
            }))
    };
    view()
        .child(group("语音输入"))
        .child(row(
            "语音输入",
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(when(
                    move || {
                        s.prefs.with(|p| !p.shortcuts.0[0].key.is_empty())
                            && (cfg!(windows) || s.prefs.with(|p| p.shortcuts.0[0].hold))
                    },
                    move || {
                        mode_select(
                            Box::new(move || s.prefs.with(|p| p.shortcuts.0[0].hold)),
                            Box::new(move |hold| {
                                let _ = set_binding(s, 0, |b| b.hold = hold);
                            }),
                        )
                    },
                ))
                .child(recorder(s, 0, false)),
        ))
        .child(dynamic(move || {
            view().children((1..count.get()).map(move |i| {
                row(
                    &format!("备用 {i}"),
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(when(
                            move || {
                                s.prefs
                                    .with(|p| p.shortcuts.0.get(i).is_some_and(|b| !b.key.is_empty()))
                                    && (cfg!(windows)
                                        || s.prefs.with(|p| {
                                            p.shortcuts.0.get(i).is_some_and(|b| b.hold)
                                        }))
                            },
                            move || {
                                mode_select(
                                    Box::new(move || {
                                        s.prefs
                                            .with(|p| p.shortcuts.0.get(i).is_some_and(|b| b.hold))
                                    }),
                                    Box::new(move |hold| {
                                        let _ = set_binding(s, i, |b| b.hold = hold);
                                    }),
                                )
                            },
                        ))
                        .child(recorder(s, i, false)),
                )
            }))
        }))
        .child(dynamic(move || {
            view().children(profiles.get().into_iter().map(move |(pid, idx, title)| {
                let id_for_read = stored(pid.clone());
                let id_for_mode = stored(pid.clone());
                let id_for_save = stored(pid);
                row(
                    &title,
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .when(cfg!(windows), |v| {
                            v.child(mode_select(
                                Box::new(move || {
                                    s.prefs.with(|p| {
                                        p.profiles
                                            .iter()
                                            .find(|v| v.id == id_for_mode.get())
                                            .is_some_and(|v| v.shortcut_hold)
                                    })
                                }),
                                Box::new(move |hold| {
                                    s.prefs.update(|p| {
                                        if let Some(prof) =
                                            p.profiles.iter_mut().find(|v| v.id == id_for_mode.get())
                                        {
                                            prof.shortcut_hold = hold;
                                        }
                                    });
                                }),
                            ))
                        })
                        .child(profile_recorder(
                            s,
                            1000 + idx,
                            move || {
                                s.prefs.with(|p| {
                                    p.profiles
                                        .iter()
                                        .find(|v| v.id == id_for_read.get())
                                        .map(|v| v.shortcut_key.clone())
                                        .unwrap_or_default()
                                })
                            },
                            || false,
                            move |key| {
                                let target = id_for_save.get();
                                if let Err(err) =
                                    s.prefs.with_untracked(|p| validate_profile_key(p, &target, &key))
                                {
                                    s.message.set(err);
                                    return;
                                }
                                s.prefs.update(|p| {
                                    if let Some(prof) = p.profiles.iter_mut().find(|v| v.id == target) {
                                        prof.shortcut_key = key;
                                    }
                                });
                            },
                        )),
                )
            }))
        }))
        .child(group("助手"))
        .children((0..3).map(move |i| {
            let title = crate::panels::tabs(Page::Assistant)[i];
            row(
                title,
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(dynamic(move || {
                        toggle_badge(s.prefs.with(|p| !p.assistant_keys[i].is_empty()))
                    }))
                    .child(recorder(s, Shortcuts::LIMIT + i, false)),
            )
        }))
        .child(group("字幕"))
        .child(row(
            "实时字幕",
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(dynamic(move || {
                    toggle_badge(s.prefs.with(|p| !p.caption_key.is_empty()))
                }))
                .child(recorder(s, CAPTION_KEY, false)),
        ))
}

pub fn global(s: Studio) -> View {
    let label = "全局听写";
    row(
        label,
        switch(
            label,
            move || s.global_key.get(),
            move || {
                if !s.prefs
                    .with_untracked(|p| has_any_dictation_key(&p.shortcuts, &p.profiles))
                {
                    s.message.set("请先设置听写快捷键".into());
                    return;
                }
                s.global_key.update(|v| *v = !*v)
            },
        )
        .disabled(move || s.busy.get().is_some()),
    )
    .tooltip(line("仅本次运行有效", 12., theme().fg))
    .when(cfg!(windows), |v| {
        view().child(v).child(line(
            "仅本次运行有效。全局快捷键会将单行文字输入原输入框。无法确认目标时，请到试说区复制。",
            12.,
            theme().muted,
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_caption_key_stays_local_until_enabled_for_this_run() {
        use nsh_core::{Command, MountItem, desktop::DesktopCommand};
        #[derive(Clone, PartialEq, Props)]
        struct ProbeProps {
            enabled: bool,
        }
        #[component]
        fn Probe(props: ProbeProps) -> impl IntoElement {
            let mut s = Studio::new(false);
            // 仅交给离屏 Core 收集命令，不启动桌面后端。
            s.preview = false;
            s.prefs.update(|p| p.caption_key = "mod+alt+k".into());
            if props.enabled {
                s.global_caption.set(true)
            }
            bind(s, true);
            view()
        }
        for enabled in [false, true] {
            let mut core =
                nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
            core.set_environment(nsh_core::element::Environment {
                os: Os::Windows,
                ..Default::default()
            });
            core.mount_root(&nsh_core::element::Root::new::<Probe>(move || ProbeProps {
                enabled,
            }));
            let batch = core.commit().expect("离屏快捷键状态");
            let registered = batch
                .items
                .iter()
                .filter_map(|item| match item {
                    MountItem::Command {
                        command: Command::Desktop(cmd),
                        ..
                    } => match cmd.as_ref() {
                        DesktopCommand::RegisterGlobalShortcut { shortcut, .. } => Some(*shortcut),
                        _ => None,
                    },
                    _ => None,
                })
                .collect::<Vec<_>>();
            let expected = nsh_core::desktop::Shortcut::parse("ctrl+alt+k", false).unwrap();
            assert_eq!(registered, enabled.then_some(expected).as_slice());
        }
    }
    #[test]
    fn shortcuts_keep_the_default_for_existing_preferences_and_reject_conflicts() {
        assert!(serde_json::from_str::<application::Preferences>(r#"{"shortcuts":[]}"#).is_err());
        let mut p: application::Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(p.shortcuts.0[0].key, "mod+shift+d");
        p.shortcuts.0.push(Binding {
            key: "ctrl+shift+d".into(),
            hold: true,
        });
        let groups = bindings(&p.shortcuts, Os::Windows).unwrap();
        assert_eq!(groups.len(), 1);
        assert!(groups[0].1.hold && groups[0].1.tap);
        p.shortcuts.0[1].hold = false;
        assert!(bindings(&p.shortcuts, Os::Windows).is_err());
        assert!(parse("ctrl+shift+m", Os::Windows).is_err());
        assert!(parse("d", Os::Windows).is_err());
        p.shortcuts.0[1].key = "ctrl+alt+k".into();
        assert!(bindings(&p.shortcuts, Os::Windows).is_ok());
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                "mod+alt+k",
                &p.profiles,
                Os::Windows
            )
            .is_err()
        );
        p.assistant_keys[1] = "mod+alt+k".into();
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                &p.caption_key,
                &p.profiles,
                Os::Windows
            )
            .is_err()
        );
        p.assistant_keys[1].clear();
        let mut prof = application::Profile::preset_raw();
        prof.shortcut_key = "ctrl+alt+p".into();
        p.profiles.push(prof);
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                "ctrl+alt+p",
                &p.profiles,
                Os::Windows
            )
            .is_err()
        );
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                &p.caption_key,
                &p.profiles,
                Os::Windows
            )
            .is_ok()
        );
    }

    #[test]
    fn caps_lock_is_normalized_and_allowed_only_for_dictation() {
        assert!(is_caps_lock("CapsLock"));
        assert!(is_caps_lock("caps_lock"));
        assert_eq!(normalize_recorded_key("CapsLock", "CapsLock"), "capslock");

        let mut p: application::Preferences = serde_json::from_str("{}").unwrap();
        p.shortcuts.0[0].key = "capslock".into();
        assert_eq!(caps_lock_mode(&p.shortcuts), Ok(Some(false)));
        assert!(validate_hotkeys(
            &p.shortcuts,
            &p.assistant_keys,
            &p.caption_key,
            &p.profiles,
            Os::Windows
        )
        .is_ok());
        assert_eq!(parse("capslock", Os::Windows).unwrap_err(), "大写锁定键只能作为全局听写快捷键");
    }

    #[test]
    fn caps_lock_cannot_mix_tap_and_hold_or_be_reused() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.0[0].key = "capslock".into();
        shortcuts.0[0].hold = true;
        shortcuts.0.push(Binding {
            key: "CAPS_LOCK".into(),
            hold: false,
        });
        assert_eq!(
            caps_lock_mode(&shortcuts),
            Err("大写锁定键不能同时设置按一下和按住".into())
        );
        shortcuts.0[1].hold = true;
        assert_eq!(
            caps_lock_mode(&shortcuts),
            Err("该组合键已使用相同触发方式".into())
        );
    }
}
