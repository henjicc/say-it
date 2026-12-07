use crate::ime::ImeStatusSnapshot;
use crate::state::{ImeSettings, RuntimeState};

#[tauri::command]
pub(crate) fn get_ime_status(state: tauri::State<'_, RuntimeState>) -> ImeStatusSnapshot {
    crate::ime::build_status_snapshot(&state)
}

#[tauri::command]
pub(crate) async fn enable_ime(app: tauri::AppHandle) -> Result<ImeStatusSnapshot, String> {
    crate::ime::enable_ime(&app).await
}

#[tauri::command]
pub(crate) async fn disable_ime(
    app: tauri::AppHandle,
    unregister: Option<bool>,
) -> Result<ImeStatusSnapshot, String> {
    crate::ime::disable_ime(&app, unregister.unwrap_or(true)).await
}

#[tauri::command]
pub(crate) fn update_ime_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, RuntimeState>,
    settings: ImeSettings,
) -> Result<ImeStatusSnapshot, String> {
    crate::ime::update_settings(&app, &state, settings)
}

#[tauri::command]
pub(crate) async fn set_ime_grammar_model(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<ImeStatusSnapshot, String> {
    crate::ime::set_grammar_model_enabled(&app, enabled).await
}
