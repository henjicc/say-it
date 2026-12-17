use crate::application::Preferences;
use nsh_core::{prelude::*, storage::Storage};

pub fn preferences(persist: bool, message: Signal<String>) -> Signal<Preferences> {
    let loaded = if persist {
        Storage::get_item("preferences")
    } else {
        None
    }
    .map(|value| serde_json::from_str::<Preferences>(&value))
    .transpose();
    let mut prefs = loaded
        .as_ref()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or(Preferences {
            digits: true,
            history: true,
            ..Default::default()
        });
    prefs.theme = prefs.theme.min(2);
    prefs.language = prefs.language.min(2);
    prefs.level = prefs.level.min(2);
    prefs.caption_size = prefs.caption_size.min(2);
    prefs.summary_style = prefs.summary_style.min(2);
    let signal = signal(prefs);
    if let Err(error) = loaded {
        message.set(format!("偏好读取失败，已暂停自动保存：{error}"))
    } else if persist {
        effect(move || {
            let p = signal.get();
            if let Err(error) = Storage::set_item(
                "preferences",
                serde_json::to_string(&p).expect("普通设置可序列化"),
            ) {
                message.set(format!("偏好保存失败：{error}"))
            }
        });
    }
    signal
}
