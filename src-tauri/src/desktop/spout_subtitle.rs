//! 实时字幕 Spout2 输出的跨平台薄封装（仅 Windows 启用，其他平台为零开销空实现）。

#[cfg(not(windows))]
use serde::Serialize;

#[cfg(windows)]
pub(crate) use super::native_win::spout::{
    clear, ensure_started, set_config, set_layout, set_text, set_translation, show, shutdown,
    status, SpoutSubtitleStatus,
};

#[cfg(not(windows))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpoutSubtitleStatus {
    pub(crate) supported: bool,
    pub(crate) active: bool,
    pub(crate) sender_name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

#[cfg(not(windows))]
pub(crate) fn ensure_started() {}
#[cfg(not(windows))]
pub(crate) fn shutdown() {}
#[cfg(not(windows))]
pub(crate) fn set_config(_config: serde_json::Value) {}
#[cfg(not(windows))]
pub(crate) fn set_layout(_width: f64, _height: f64, _anchor: &str, _offset_y: f64) {}
#[cfg(not(windows))]
pub(crate) fn show() {}
#[cfg(not(windows))]
pub(crate) fn clear() {}
#[cfg(not(windows))]
pub(crate) fn set_text(_text: String, _fade: bool) {}
#[cfg(not(windows))]
pub(crate) fn set_translation(_text: String) {}
#[cfg(not(windows))]
pub(crate) fn status() -> SpoutSubtitleStatus {
    SpoutSubtitleStatus {
        supported: false,
        active: false,
        sender_name: "SayIt Live Captions".to_string(),
        width: 0,
        height: 0,
        error: None,
    }
}
