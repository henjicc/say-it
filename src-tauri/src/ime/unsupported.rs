use crate::ime::ImeStatusSnapshot;
use crate::state::ImeSettings;

pub(crate) fn unsupported_status(settings: ImeSettings) -> ImeStatusSnapshot {
    ImeStatusSnapshot {
        supported: false,
        enabled: settings.enabled,
        registered: false,
        ipc_running: false,
        pipe_name: None,
        phase: "unsupported".to_string(),
        active_sessions: 0,
        focused_app: None,
        ascii_mode: false,
        protected_field: false,
        download_progress: None,
        last_error: Some("当前平台暂未提供系统级内置输入法外壳".to_string()),
        dedicated_model: None,
        neural_model: None,
        neural_error: None,
        settings,
    }
}
