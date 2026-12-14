//! 托盘 / 菜单栏菜单：主窗口入口、实时字幕、悬浮球、智能处理、麦克风和常用页面。
//!
//! 勾选状态、字幕运行状态和麦克风列表在指针移到托盘图标上时重新读取，再整份重建菜单；
//! 枚举音频设备可能要几百毫秒，放在后台线程做，不卡事件循环。
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::state::RuntimeState;

pub(crate) const TRAY_ID: &str = "main";
/// 托盘改了听写设置后通知主窗口合并，主窗口不会用旧值把它覆盖回去。
pub(crate) const DICTATION_PREFS_CHANGED_EVENT: &str = "dictation-prefs-changed-externally";

const SHOW: &str = "show";
const UPDATES: &str = "updates";
const SUBTITLES: &str = "subtitles";
const ORB: &str = "orb";
const SMART: &str = "smart";
const MODE_PREFIX: &str = "mode:";
const MIC_PREFIX: &str = "mic:";
const VIEW_PREFIX: &str = "view:";
const QUIT: &str = "quit";

/// 菜单里直达的页面：菜单 ID 后缀是前端的页面键。
fn tray_views() -> [(&'static str, &'static str); 3] {
    use crate::i18n::tr3;
    [
        ("transcription", tr3("转写录音…", "轉錄錄音…", "Transcribe Audio…")),
        ("history", tr3("历史记录", "歷史紀錄", "History")),
        ("settings", tr3("设置…", "設定…", "Settings…")),
    ]
}

struct MenuState {
    update_label: Option<String>,
    subtitles_running: bool,
    orb_enabled: bool,
    smart_enabled: bool,
    execution_mode: crate::application::execution_mode::ExecutionMode,
    mic: String,
    inputs: Vec<String>,
}

fn dictation_pref<T>(app: &AppHandle, read: impl FnOnce(&Value) -> T) -> T {
    let state = app.state::<RuntimeState>();
    let settings = state.app_settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    read(&settings.dictation_prefs)
}

fn smart_enabled(app: &AppHandle) -> bool {
    dictation_pref(app, |prefs| prefs.get("smartProcessingEnabled").and_then(Value::as_bool).unwrap_or(false))
}

fn read_state(app: &AppHandle, list_microphones: bool) -> MenuState {
    let state = app.state::<RuntimeState>();
    let mic = dictation_pref(app, |prefs| prefs.get("micDeviceId").and_then(Value::as_str).unwrap_or("").to_string());
    let inputs = match list_microphones
        .then(super::audio_devices::list_input_device_names)
        .transpose()
    {
        Ok(list) => list.unwrap_or_default(),
        Err(error) => {
            crate::application::diagnostics::event("warn", "tray.listMicrophonesFailed", json!({ "error": error }));
            Vec::new()
        }
    };
    MenuState {
        update_label: crate::application::updater::tray_update_summary(&state),
        subtitles_running: crate::application::subtitles::is_running(&state),
        orb_enabled: state.floating_orb.lock().map(|orb| orb.enabled).unwrap_or(false),
        smart_enabled: smart_enabled(app),
        execution_mode: crate::application::execution_mode::current_mode(&state),
        mic,
        inputs,
    }
}

fn build(app: &AppHandle, state: &MenuState) -> tauri::Result<Menu<Wry>> {
    use crate::i18n::tr3;
    let mode_menu = SubmenuBuilder::new(app, tr3("运行模式", "執行模式", "Run Mode"))
        .item(
            &CheckMenuItemBuilder::with_id(format!("{MODE_PREFIX}custom"), tr3("自定义", "自訂", "Custom"))
                .checked(state.execution_mode == crate::application::execution_mode::ExecutionMode::Custom)
                .build(app)?,
        )
        .item(
            &CheckMenuItemBuilder::with_id(format!("{MODE_PREFIX}local"), tr3("纯本地", "純本機", "Local Only"))
                .checked(state.execution_mode == crate::application::execution_mode::ExecutionMode::Local)
                .build(app)?,
        )
        .item(
            &CheckMenuItemBuilder::with_id(format!("{MODE_PREFIX}cloud"), tr3("纯云端", "純雲端", "Cloud Only"))
                .checked(state.execution_mode == crate::application::execution_mode::ExecutionMode::Cloud)
                .build(app)?,
        )
        .build()?;
    let mut mic = SubmenuBuilder::new(app, tr3("麦克风", "麥克風", "Microphone")).item(
        &CheckMenuItemBuilder::with_id(MIC_PREFIX, tr3("系统默认", "系統預設", "System Default")).checked(state.mic.is_empty()).build(app)?,
    );
    if !state.inputs.is_empty() {
        mic = mic.separator();
    }
    for name in &state.inputs {
        mic = mic.item(
            &CheckMenuItemBuilder::with_id(format!("{MIC_PREFIX}{name}"), name)
                .checked(*name == state.mic)
                .build(app)?,
        );
    }
    let mut menu = MenuBuilder::new(app).text(SHOW, tr3("打开说吧!", "開啟說吧!", "Open SayIt"));
    if let Some(label) = &state.update_label {
        menu = menu.text(UPDATES, label);
    }
    menu = menu
        .separator()
        .item(&MenuItemBuilder::with_id(
            SUBTITLES,
            if state.subtitles_running {
                tr3("停止实时字幕", "停止即時字幕", "Stop Live Subtitles")
            } else {
                tr3("开始实时字幕", "開始即時字幕", "Start Live Subtitles")
            },
        )
        .build(app)?)
        .item(&CheckMenuItemBuilder::with_id(ORB, tr3("悬浮球", "懸浮球", "Floating Orb")).checked(state.orb_enabled).build(app)?)
        .item(&CheckMenuItemBuilder::with_id(SMART, tr3("智能处理", "智慧處理", "Smart Polish")).checked(state.smart_enabled).build(app)?)
        .item(&mode_menu)
        .item(&mic.build()?)
        .separator();
    for (view, label) in tray_views() {
        menu = menu.text(format!("{VIEW_PREFIX}{view}"), label);
    }
    menu.separator().text(QUIT, tr3("退出说吧!", "結束說吧!", "Quit SayIt")).build()
}

/// 启动时先不列麦克风（枚举设备较慢），托盘建好后由 `refresh` 在后台补上。
pub(crate) fn initial_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    build(app, &read_state(app, false))
}

static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static REFRESH_DIRTY: AtomicBool = AtomicBool::new(false);
static LAST_REFRESH_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
const REFRESH_COOLDOWN: Duration = Duration::from_millis(1200);

fn spawn_refresh(app: &AppHandle, respect_cooldown: bool) {
    if respect_cooldown {
        let last_lock = LAST_REFRESH_AT.get_or_init(|| Mutex::new(None));
        if let Ok(last) = last_lock.lock() {
            if last.is_some_and(|at| at.elapsed() < REFRESH_COOLDOWN) {
                return;
            }
        }
    }
    if REFRESH_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        if !respect_cooldown {
            REFRESH_DIRTY.store(true, Ordering::Release);
        }
        return;
    }
    let app = app.clone();
    if std::thread::Builder::new()
        .name("tray-refresh".into())
        .spawn(move || {
            loop {
                REFRESH_DIRTY.store(false, Ordering::Release);
                let state = read_state(&app, true);
                let result = build(&app, &state).and_then(|menu| match app.tray_by_id(TRAY_ID) {
                    Some(tray) => {
                        let _ = tray.set_tooltip(Some(crate::i18n::app_brand()));
                        tray.set_menu(Some(menu))
                    }
                    None => Ok(()),
                });
                if let Err(error) = result {
                    eprintln!("[tray] 更新托盘菜单失败: {error}");
                }
                if let Ok(mut last) = LAST_REFRESH_AT
                    .get_or_init(|| Mutex::new(None))
                    .lock()
                {
                    *last = Some(Instant::now());
                }
                if !REFRESH_DIRTY.swap(false, Ordering::AcqRel) {
                    REFRESH_IN_FLIGHT.store(false, Ordering::Release);
                    // 避免在清除 IN_FLIGHT 前的一瞬间又被标脏而漏刷一次。
                    if REFRESH_DIRTY.swap(false, Ordering::AcqRel)
                        && !REFRESH_IN_FLIGHT.swap(true, Ordering::AcqRel)
                    {
                        continue;
                    }
                    break;
                }
            }
        })
        .is_err()
    {
        REFRESH_IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// 悬停防抖刷新：避免反复划过托盘图标并发枚举音频设备。
pub(crate) fn refresh(app: &AppHandle) {
    spawn_refresh(app, true);
}

/// 状态变更后的立即刷新：跳过悬停冷却；若正在刷新则记脏并在本轮结束后补刷一次。
pub(crate) fn refresh_now(app: &AppHandle) {
    spawn_refresh(app, false);
}

pub(crate) fn handle(app: &AppHandle, id: &str) {
    let result = match id {
        SHOW => super::ensure_main_window(app),
        UPDATES => super::open_main_view(app, "updates"),
        SUBTITLES => {
            crate::application::subtitles::request_toggle(app.clone());
            Ok(())
        }
        ORB => {
            let enabled = app.state::<RuntimeState>().floating_orb.lock().map(|orb| orb.enabled).unwrap_or(false);
            super::floating_orb::set_floating_orb_enabled(app.clone(), !enabled).map(|_| ())
        }
        SMART => {
            set_dictation_pref(app, "smartProcessingEnabled", Value::Bool(!smart_enabled(app)))
        }
        QUIT => {
            app.exit(0);
            Ok(())
        }
        _ => match (
            id.strip_prefix(MODE_PREFIX),
            id.strip_prefix(MIC_PREFIX),
            id.strip_prefix(VIEW_PREFIX),
        ) {
            (Some(mode_str), _, _) => {
                if let Some(mode) = crate::application::execution_mode::ExecutionMode::parse(mode_str) {
                    crate::application::execution_mode::switch_execution_mode(app, mode).map(|_| ())
                } else {
                    Ok(())
                }
            }
            (_, Some(name), _) => set_dictation_pref(app, "micDeviceId", Value::String(name.to_string())),
            (_, _, Some(view)) => super::open_main_view(app, view),
            _ => Ok(()),
        },
    };
    if let Err(error) = result {
        eprintln!("[tray] 托盘菜单「{id}」失败: {error}");
        crate::application::diagnostics::event("warn", "tray.menuActionFailed", json!({ "id": id, "error": error }));
    }
    refresh(app);
}

fn set_dictation_pref(app: &AppHandle, key: &str, value: Value) -> Result<(), String> {
    let mut prefs = app
        .state::<RuntimeState>()
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败".to_string())?
        .dictation_prefs
        .clone();
    prefs
        .as_object_mut()
        .ok_or("语音输入设置不是对象")?
        .insert(key.to_string(), value.clone());
    crate::application::settings::update_app_settings(app.clone(), app.state(), "dictation".into(), prefs)?;
    app.emit(DICTATION_PREFS_CHANGED_EVENT, json!({ key: value }))
        .map_err(|error| error.to_string())
}
