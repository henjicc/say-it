#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod active_app_context;
mod application;
pub(crate) mod atomic_file;
mod asr_input;
pub(crate) mod async_rt;
mod audio_dsp;
mod audio_prep;
mod audio_storage;
mod temporary_audio;
mod audio_wav;
mod cancellation;
mod commands;
mod desktop;
#[cfg(windows)]
mod hotkey;
#[cfg(not(windows))]
#[path = "hotkey_portable.rs"]
mod hotkey;
mod i18n;
mod ime;
#[cfg(target_os = "macos")]
mod macos_native;
mod obs_overlay;
mod nsh_sdk;
mod nsh_wire;
mod ocr;
mod persistence;
#[cfg(all(test, windows))]
mod performance_test_support;
#[cfg(all(test, windows))]
mod runtime_performance_tests;
mod prelude;
mod providers;
mod stack_diagnostics;
mod state;
mod text_align;
#[cfg(windows)]
mod windows_native;

use prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

use application::assistant::{
    assistant_cancel, assistant_start, assistant_stop, capture_current_selection,
    close_assistant_answer, continue_assistant_answer, get_assistant_answer,
    get_assistant_capabilities, get_default_assistant_preferences, insert_assistant_answer,
    open_assistant_history, preview_assistant,
    regenerate_assistant_answer, respond_assistant_permission, set_assistant_answer_pinned,
    start_assistant_follow_up_voice, stop_assistant_follow_up_voice,
};
use application::audio_lab::{
    audio_lab_audio_path, audio_lab_reprocess, audio_lab_start, audio_lab_stop,
    get_audio_lab_runtime,
};
use application::catalog::get_model_catalog;
use application::meeting::{
    get_meeting_status, meeting_start, meeting_stop, open_meeting_recordings,
};
use application::compare::{compare_cancel, compare_start, compare_stop, get_compare_runtime};
use application::contract::get_app_snapshot;
use application::data_root::{
    get_data_root_status, migrate_data_root, request_data_reset, restart_app,
};
use application::execution_mode::set_execution_mode;
use application::diagnostics::{
    clear_diagnostic_logs, export_diagnostic_bundle, get_diagnostic_status, get_diagnostic_summary,
    open_diagnostic_directory, set_content_diagnostics,
};
use application::dictation::{
    dictation_cancel, dictation_start, dictation_stop, dictation_toggle, dictation_use_raw_text,
    get_dictation_runtime, list_running_apps, preview_dictation_cue, set_dictation_inline_demo,
};
use application::history::{
    clear_history, clear_usage_summary, confirm_history_final_text, delete_history_entry,
    get_history_audio_path,
    discard_history_final_text, get_usage_summary, open_history_window, query_history,
    retry_history_injection, update_history_text,
};
use application::learning::{
    clear_learning_memory, confirm_history_learning, confirm_preference_summary,
    delete_learning_rule, generate_preference_summary, get_learning_overview, query_learning_rules,
    reject_history_learning, set_learning_rule_enabled, set_learning_rule_scope,
};
use application::llm_models::refresh_llm_models;
use application::performance::get_performance_metrics;
use application::official_models::{
    cached_official_model_packs, cached_official_provider_plugins, install_official_model_pack,
    install_official_provider_plugin, list_official_model_packs, list_official_provider_plugins,
};
use application::plugin_management::{
    cancel_provider_model_download, download_provider_model_pack, install_provider_plugin,
    list_provider_plugins, preview_provider_plugin, reload_provider_plugins,
    run_provider_plugin_action, set_provider_model_keep_loaded, set_provider_plugin_enabled,
    take_pending_provider_plugin_imports, uninstall_provider_plugin,
};
use application::settings::{import_legacy_settings, update_app_settings, update_custom_cue};
use application::setup::{
    complete_onboarding, detect_hardware, get_setup_status, request_setup_permissions, run_setup_check,
};
use application::smart_text::preview_smart_text;
use application::subtitles::{
    apply_subtitle_obs_routing, clear_subtitle_transcript, get_spout_subtitle_status,
    get_subtitle_filter_config, get_subtitle_runtime, get_subtitle_transcript,
    hide_subtitle_preview, save_subtitle_filter_config, show_subtitle_preview, subtitle_stop,
    subtitle_toggle, sync_subtitle_presentation,
};
use application::live_interpret::{
    clear_live_interpret_history, export_live_interpret_recording, get_live_interpret_state,
    list_live_interpret_models, start_live_interpret, stop_live_interpret, toggle_live_interpret,
};
use application::transcription::{
    get_transcript_summary, get_transcription_runtime, summarize_transcript,
};
use application::updater::{
    cancel_app_update_download, check_for_updates, dismiss_app_update_prompt, download_app_update,
    get_updater_status, install_app_update, reveal_app_update_file,
};
use commands::*;
use desktop::*;
use obs_overlay::*;
use persistence::*;
use state::*;

static DEBUG_LOG: AtomicBool = AtomicBool::new(false);
// 持有自定义 tokio 运行时，防止其被提前 drop 导致 tauri::async_runtime::set 的 handle 失效。
static ASYNC_RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
const MACOS_AUTOSTART_LABEL: &str = "com.henjicc.sayit.autostart";

#[cfg(debug_assertions)]
const DEV_SILENT_ENV: &str = "SAYIT_DEV_SILENT";

fn should_start_hidden(launched_via_autostart: bool, silent_start: bool) -> bool {
    launched_via_autostart && silent_start
}

#[cfg(debug_assertions)]
fn dev_silent_flag_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        let trimmed = raw.trim();
        trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
    })
}

#[cfg(target_os = "macos")]
fn is_macos_app_executable(path: &std::path::Path) -> bool {
    path.parent().is_some_and(|directory| {
        directory.file_name().is_some_and(|name| name == "MacOS")
            && directory.parent().is_some_and(|contents| {
                contents.file_name().is_some_and(|name| name == "Contents")
                    && contents
                        .parent()
                        .is_some_and(|bundle| bundle.extension().is_some_and(|ext| ext == "app"))
            })
    })
}

#[cfg(target_os = "macos")]
fn migrate_legacy_macos_autostart(app: &tauri::AppHandle) -> Result<(), String> {
    // 开发态经 SayItDev.app 启动时也是 .app 包，不能把正式安装版的自启项迁移到开发包。
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let executable =
        std::env::current_exe().map_err(|error| format!("定位 macOS 应用程序失败：{error}"))?;
    if !is_macos_app_executable(&executable) {
        return Ok(());
    }
    let launch_agents = app
        .path()
        .home_dir()
        .map_err(|error| format!("定位 macOS 用户目录失败：{error}"))?
        .join("Library")
        .join("LaunchAgents");
    let current_file = launch_agents.join(format!("{MACOS_AUTOSTART_LABEL}.plist"));
    let legacy_labels = [app.package_info().name.as_str(), "说吧！"];
    for legacy_label in legacy_labels {
        if legacy_label == MACOS_AUTOSTART_LABEL {
            continue;
        }
        let legacy_file = launch_agents.join(format!("{legacy_label}.plist"));
        if !legacy_file.exists() {
            continue;
        }
        if !current_file.exists() {
            app.autolaunch()
                .enable()
                .map_err(|error| format!("迁移 macOS 开机自启项失败：{error}"))?;
        }
        fs::remove_file(&legacy_file).map_err(|error| {
            format!(
                "清理旧版 macOS 开机自启项 {} 失败：{error}",
                legacy_file.display()
            )
        })?;
    }
    Ok(())
}

pub fn debug_log_enabled() -> bool {
    DEBUG_LOG.load(Ordering::Relaxed)
}

// 上下文和提示词可能包含用户正在编辑的内容，只在开发者模式下记录，
// 避免把这类数据写进普通用户机器上的日志。
pub(crate) fn development_debug_log(component: &str, message: impl std::fmt::Display) {
    if application::diagnostics::developer_mode() {
        application::diagnostics::legacy_debug_log(component, &message.to_string());
    }
}

#[tauri::command]
fn set_debug_log(enabled: bool) {
    DEBUG_LOG.store(enabled, Ordering::Relaxed);
    application::diagnostics::set_verbose(enabled);
}

#[tauri::command]
fn set_hotkey_capturing(active: bool) {
    hotkey::set_capturing(active);
}

const MODEL_CALL_DEBUG_ENABLED: bool = false;

#[tauri::command]
fn debug_model_call_state(message: String) {
    if MODEL_CALL_DEBUG_ENABLED {
        eprintln!("[model-call] {message}");
    }
}

#[macro_export]
macro_rules! dlog {
    ($($arg:tt)*) => {{
        if $crate::debug_log_enabled() {
            let message = format!($($arg)*);
            $crate::application::diagnostics::legacy_debug_log("dlog", &message);
        }
    }};
}

/// tauri:dev 经 `scripts/macos-dev-launcher.c` 拉起时，启动器被强制结束后开发版也随之退出，
/// 否则旧实例会占着单实例锁，重编出的新实例启动后直接把自己转交给它。
#[cfg(target_os = "macos")]
fn exit_with_dev_launcher() {
    if std::env::var_os("SAYIT_DEV_LAUNCHER").is_none() {
        return;
    }
    // 开发版自己重启（app.restart）拉起的新进程不能继承它，否则会把旧实例当成启动器，旧实例一退出就跟着退出。
    std::env::remove_var("SAYIT_DEV_LAUNCHER");
    let launcher = std::os::unix::process::parent_id();
    std::thread::Builder::new()
        .name("dev-launcher-watch".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if std::os::unix::process::parent_id() != launcher {
                std::process::exit(0);
            }
        })
        .expect("启动开发启动器监视线程失败");
}

pub(crate) fn app_context() -> tauri::Context {
    tauri::generate_context!()
}

fn main() {
    let worker = std::env::current_exe().ok().is_some_and(|path| {
        path.file_stem().is_some_and(|name| name.eq_ignore_ascii_case("sayit-sdk"))
    });
    let sdk_arg = std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(nsh_wire::ARG));
    // sayit-sdk 工作进程只允许经由匿名管道协议启动，绝不允许通过提权 CLI 子命令操作正式版 TSF 输入法。
    if worker != sdk_arg {
        std::process::exit(2);
    }
    #[cfg(windows)]
    if !worker {
        if let Some(code) = ime::installer_windows::handle_cli_subcommand_if_present() {
            std::process::exit(code);
        }
    }
    #[cfg(target_os = "macos")]
    exit_with_dev_launcher();
    #[cfg(all(windows, feature = "performance-acceptance"))]
    application::performance_acceptance::configure_process();
    // 保留 tokio 默认栈，只用自定义 runtime 为工作线程注册可符号化的栈溢出取证。
    // 深度不可控的 QuickJS 有自己的线程边界，不能再靠放大全局 worker 栈兜底。
    let mut runtime_builder = tokio::runtime::Builder::new_multi_thread();
    #[cfg(windows)]
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
        // 音频处理与 QuickJS 有独立工作边界，异步线程不必随桌面逻辑核心数无限增加。
        // Windows 发布版对照选择 8：取得主要闲置收益，并为并行 I/O 和短计算留出余量。
        let workers = std::thread::available_parallelism().map_or(1, |count| count.get()).min(8);
        runtime_builder.worker_threads(workers);
    }
    let async_runtime = runtime_builder
        .enable_all()
        .thread_name_fn(|| {
            static INDEX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            format!("sayit-tokio-{}", INDEX.fetch_add(1, Ordering::Relaxed))
        })
        .on_thread_start(stack_diagnostics::prepare_current_thread)
        .on_thread_stop(stack_diagnostics::forget_current_thread)
        .build()
        .expect("创建异步运行时失败");
    tauri::async_runtime::set(async_runtime.handle().clone());
    let _ = ASYNC_RUNTIME.set(async_runtime);

    let _ = rustls::crypto::ring::default_provider().install_default();

    // 无界面工作进程只使用匿名管道，不初始化 WebView、托盘、设置或系统快捷键。
    if worker {
        nsh_sdk::run();
        return;
    }

    #[cfg(windows)]
    {
        // 追加而不是覆盖：外部（如本地调试需要 --remote-debugging-port 时）
        // 预先设置的参数必须保留，否则 CDP 等调试通道会被静默抹掉。
        const REQUIRED_ARGS: &str = "--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows --autoplay-policy=no-user-gesture-required";
        let existing = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
        let merged = if existing.trim().is_empty() {
            REQUIRED_ARGS.to_string()
        } else {
            format!("{} {}", existing.trim(), REQUIRED_ARGS)
        };
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", merged);
    }

    // Windows 的听写与字幕快捷键走 hotkey.rs 的低级钩子，智能助手快捷键在所有平台都走这个插件。
    let builder =
        tauri::Builder::default().plugin(tauri_plugin_global_shortcut::Builder::new().build());
    let autostart = tauri_plugin_autostart::Builder::new().args([AUTOSTART_ARG]);
    // LaunchAgent 的 Label 和 plist 文件名应使用稳定、唯一的反向域名标识，不能跟随
    // 本地化 productName（当前为“说吧!”）变化。
    #[cfg(target_os = "macos")]
    let autostart = autostart.app_name(MACOS_AUTOSTART_LABEL);

    let app = builder
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            match application::plugin_management::queue_provider_plugin_imports(
                app,
                &args,
                std::path::Path::new(&cwd),
            ) {
                Ok(count) if count > 0 => {
                    let _ = app.emit(
                        application::plugin_management::PLUGIN_IMPORT_REQUESTED_EVENT,
                        (),
                    );
                }
                Ok(_) => {}
                Err(error) => eprintln!("[plugin-import] 接收双击导入路径失败: {error}"),
            }
            if let Err(error) = ensure_main_window(app) {
                eprintln!("[window] 单实例唤起主窗口失败: {error}");
            }
        }))
        .plugin(autostart.build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(RuntimeState::default())
        .setup(|app| {
            #[cfg(any(windows, target_os = "macos"))]
            crate::ocr::ppocr::configure_resources(app.handle())?;
            #[cfg(feature = "performance-acceptance")]
            application::performance_acceptance::validate(app.handle())
                .map_err(std::io::Error::other)?;
            // 必须在任何模块打开状态文件/历史数据库之前执行，否则 Windows 下删除会因文件
            // 被占用而失败；失败不阻断启动。标记已被无条件消费，不会重复清空，所以
            // 未删掉的条目只能靠下面的诊断事件告知用户手动清理——release 是
            // windows_subsystem="windows"，eprintln 用户看不到。
            let reset_outcome = application::data_root::consume_pending_reset(&app.handle());
            application::data_root::initialize(&app.handle()).map_err(std::io::Error::other)?;
            application::diagnostics::initialize(&app.handle()).map_err(std::io::Error::other)?;
            if let Err(error) = reset_outcome {
                application::diagnostics::event(
                    "error",
                    "dataRoot.resetIncomplete",
                    json!({ "message": error }),
                );
                eprintln!("[data-root] 重置数据未完全成功：{error}");
            }
            if let Err(error) = stack_diagnostics::install(&app.handle()) {
                application::diagnostics::event(
                    "error",
                    "diagnostics.stackOverflowHandlerFailed",
                    json!({"message":error}),
                );
            }
            #[cfg(target_os = "macos")]
            if let Err(error) = migrate_legacy_macos_autostart(&app.handle()) {
                eprintln!("[autostart] {error}");
            }

            #[cfg(windows)]
            {
                let installed_probe = std::env::current_exe()
                    .ok()
                    .and_then(|path| path.parent().map(|parent| parent.join("context-probe.exe")));
                #[cfg(debug_assertions)]
                let probe_path = installed_probe.filter(|path| path.is_file()).unwrap_or_else(|| {
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("binaries")
                        .join("context-probe-x86_64-pc-windows-msvc.exe")
                });
                #[cfg(not(debug_assertions))]
                let probe_path = installed_probe.unwrap_or_else(|| {
                    std::path::PathBuf::from("context-probe.exe")
                });
                active_app_context::configure_native_probe_path(probe_path);
            }
            #[cfg(any(windows, target_os = "macos"))]
            providers::local_llm::configure_engine_path(
                providers::local_llm::bundled_engine_path(),
            );
            if let Some(persisted) = load_persisted_state(&app.handle())? {
                let state = app.state::<RuntimeState>();
                {
                    let mut settings = state.app_settings.lock().map_err(|_| std::io::Error::other("app settings lock failed while loading persisted data"))?;
                    *settings = persisted.app_settings.clone();
                }
                {
                    let mut providers = state.providers.lock().map_err(|_| {
                        std::io::Error::other(
                            "provider settings lock failed while loading persisted data",
                        )
                    })?;
                    *providers = normalize_settings(persisted.providers);
                }
                {
                    let mut dictation = state.dictation.lock().map_err(|_| {
                        std::io::Error::other("dictation lock failed while loading persisted data")
                    })?;
                    *dictation = persisted.dictation;
                }
                {
                    let mut subtitle_shortcut = state.subtitle_shortcut.lock().map_err(|_| {
                        std::io::Error::other(
                            "subtitle shortcut lock failed while loading persisted data",
                        )
                    })?;
                    *subtitle_shortcut = persisted.subtitle_shortcut;
                }
                {
                    let mut assistant_shortcuts = state.assistant_shortcuts.lock().map_err(|_| {
                        std::io::Error::other("assistant shortcut lock failed while loading persisted data")
                    })?;
                    *assistant_shortcuts = persisted.assistant_shortcuts;
                }
                {
                    let mut startup = state.startup.lock().map_err(|_| {
                        std::io::Error::other("startup lock failed while loading persisted data")
                    })?;
                    *startup = persisted.startup;
                }
                {
                    let mut obs_overlay = state.obs_overlay_settings.lock().map_err(|_| {
                        std::io::Error::other(
                            "OBS overlay settings lock failed while loading persisted data",
                        )
                    })?;
                    *obs_overlay = persisted.obs_overlay;
                }
                {
                    let mut floating_orb = state.floating_orb.lock().map_err(|_| {
                        std::io::Error::other("floating orb settings lock failed while loading persisted data")
                    })?;
                    *floating_orb = persisted.floating_orb;
                }
                {
                    let mut mouse_gesture = state.mouse_gesture.lock().map_err(|_| {
                        std::io::Error::other("mouse gesture settings lock failed while loading persisted data")
                    })?;
                    *mouse_gesture = persisted.mouse_gesture.normalized();
                }
                {
                    let mut ime = state.ime.lock().map_err(|_| {
                        std::io::Error::other("IME settings lock failed while loading persisted data")
                    })?;
                    *ime = persisted.ime.normalized();
                }
                {
                    let mut position = state.meeting_bar_position.lock().map_err(|_| {
                        std::io::Error::other("meeting bar position lock failed while loading persisted data")
                    })?;
                    *position = persisted.meeting_bar_position;
                }
            }

            let (initial_theme, initial_ui_prefs) = app
                .state::<RuntimeState>()
                .app_settings
                .lock()
                .map(|settings| (settings.theme.clone(), settings.ui_prefs.clone()))
                .unwrap_or_default();
            i18n::init_from_ui_prefs(&initial_ui_prefs);
            desktop::floating_orb::sync_floating_orb_theme(app.handle(), &initial_theme);
            let initial_execution_mode =
                application::execution_mode::current_mode(&app.state::<RuntimeState>());
            desktop::floating_orb::sync_execution_mode(app.handle(), initial_execution_mode);
            #[cfg(target_os = "macos")]
            {
                static THEME_SYNC_APP: std::sync::OnceLock<tauri::AppHandle> =
                    std::sync::OnceLock::new();
                unsafe extern "C" fn on_macos_theme_changed(_context: *mut std::ffi::c_void) {
                    if let Some(handle) = THEME_SYNC_APP.get() {
                        desktop::floating_orb::sync_system_glass_windows(handle);
                    }
                }
                let _ = THEME_SYNC_APP.set(app.handle().clone());
                macos_native::observe_system_theme_changes(on_macos_theme_changed);
            }

            let verbose_logging = app
                .state::<RuntimeState>()
                .app_settings
                .lock()
                .ok()
                .and_then(|settings| {
                    settings
                        .diagnostics_prefs
                        .get("verboseLogging")
                        .and_then(serde_json::Value::as_bool)
                })
                .unwrap_or(false);
            DEBUG_LOG.store(verbose_logging, Ordering::Relaxed);
            application::diagnostics::set_verbose(verbose_logging);
            let diagnostics_prefs = app
                .state::<RuntimeState>()
                .app_settings
                .lock()
                .map_err(|_| std::io::Error::other("app settings lock failed"))?
                .diagnostics_prefs
                .clone();
            // 开发者模式只是排障工具，准备失败不能挡住应用启动；开发者页会显示未开启。
            if let Err(error) =
                application::diagnostics::apply_developer_mode(app.handle(), &diagnostics_prefs)
            {
                application::diagnostics::event(
                    "warn",
                    "diagnostics.developerModeFailed",
                    serde_json::json!({"detail":error}),
                );
            }

            application::history::initialize(&app.handle()).map_err(std::io::Error::other)?;
            application::plugin_management::initialize(&app.handle())?;
            let initial_args = std::env::args().collect::<Vec<_>>();
            let initial_cwd = std::env::current_dir().unwrap_or_default();
            if let Err(error) = application::plugin_management::queue_provider_plugin_imports(
                &app.handle(),
                &initial_args,
                &initial_cwd,
            ) {
                eprintln!("[plugin-import] 接收启动导入路径失败: {error}");
            }

            let state = app.state::<RuntimeState>();
            if ensure_obs_overlay_settings(&state)? {
                save_persisted_state(&app.handle(), &state)?;
            }
            // OBS 接入是可选能力；本地端口被占用时不影响既有桌面字幕功能，状态会在前端显示。
            let _ = start_obs_overlay_server(&state);

            hotkey::init(app.handle().clone());
            application::dictation::initialize(app.handle().clone());
            if let Err(error) = crate::desktop::mouse_gesture::initialize(&app.handle()) {
                eprintln!("[mouse-gesture] 启动监听失败: {error}");
            }
            crate::desktop::floating_orb::start_floating_orb_hover_watcher(app.handle().clone());
            application::subtitles::initialize(app.handle().clone());
            application::compare::initialize(app.handle().clone());
            ime::initialize_if_enabled(&app.handle());
            // 默认主窗口按需创建；若外部配置显式预创建窗口，仍在设置加载后同步材质。
            // 后续创建的窗口由 `ensure_main_window` 同步。
            crate::desktop::floating_orb::sync_system_glass_windows(&app.handle());
            let dictation_settings = {
                let state = app.state::<RuntimeState>();
                let guard = state.dictation.lock().map_err(|_| {
                    std::io::Error::other("dictation lock failed while registering shortcut")
                })?;
                guard.clone()
            };
            if let Err(err) = apply_dictation_hotkey(&dictation_settings) {
                let _ = app.handle().emit(
                    "dictation-shortcut-error",
                    json!({ "message": err, "key_code": dictation_settings.key_code }),
                );
            }

            let subtitle_shortcut_settings = {
                let state = app.state::<RuntimeState>();
                let guard = state.subtitle_shortcut.lock().map_err(|_| {
                    std::io::Error::other(
                        "subtitle shortcut lock failed while registering shortcut",
                    )
                })?;
                guard.clone()
            };
            if let Err(err) = apply_subtitle_hotkey(&subtitle_shortcut_settings) {
                let _ = app.handle().emit(
                    "subtitle-shortcut-error",
                    json!({ "message": err, "key_code": subtitle_shortcut_settings.key_code }),
                );
            }

            let assistant_shortcuts = state
                .assistant_shortcuts
                .lock()
                .map_err(|_| std::io::Error::other("assistant shortcut lock failed while registering"))?
                .clone();
            // 注册是全有全无的（见 assistant::set_shortcuts 的说明），失败原因由
            // set_shortcuts 留在运行时状态里，快捷键设置页会把受影响的条目标注成
            // 「当前未生效」。这里只留一条开发期日志——release 版没有控制台，
            // 单靠它等于彻底静默。
            if let Err(error) = application::assistant::set_shortcuts(&app.handle(), &assistant_shortcuts) {
                eprintln!("[assistant-shortcut] {error}");
            }

            // 原生听写指示器启用时不再预创建 WebView 指示窗；
            // error/字幕态用到时仍由各路径按需创建。
            if !crate::desktop::native_dictation_indicator_enabled() {
                let _ = ensure_indicator_window(&app.handle());
            }
            if let Err(error) = sync_floating_orb_window(&app.handle()) {
                eprintln!("[floating-orb] 启动悬浮球失败: {error}");
            }
            application::subtitles::init_spout_from_settings(&app.handle());

            let tray_menu = crate::desktop::tray_menu::initial_menu(app.handle())?;
            let mut tray = TrayIconBuilder::with_id(crate::desktop::tray_menu::TRAY_ID)
                .tooltip(i18n::app_brand())
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| crate::desktop::tray_menu::handle(app, event.id().as_ref()))
                .on_tray_icon_event(|tray, event| {
                    if matches!(event, TrayIconEvent::Enter { .. }) {
                        crate::desktop::tray_icon::refresh(tray);
                        crate::desktop::tray_menu::refresh(tray.app_handle());
                    }
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Err(error) = ensure_main_window(tray.app_handle()) {
                            eprintln!("[window] 托盘点击打开主窗口失败: {error}");
                        }
                    }
                });
            tray = crate::desktop::tray_icon::apply(tray)?;
            tray.build(app)?;
            crate::desktop::tray_menu::refresh(app.handle());

            let launched_via_autostart = std::env::args().any(|arg| arg == AUTOSTART_ARG);
            let silent_start = {
                let state = app.state::<RuntimeState>();
                let guard = state
                    .startup
                    .lock()
                    .map_err(|_| std::io::Error::other("startup lock failed while reading"))?;
                guard.silent_start
            };
            #[cfg(feature = "performance-acceptance")]
            {
                // 窗口验收不进入首次使用向导：向导会自动验证真实麦克风，污染资源对照。
                app.state::<RuntimeState>()
                    .app_settings
                    .lock()
                    .map_err(|_| std::io::Error::other("验收配置锁失败"))?
                    .onboarding_version = 1;
            }
            #[cfg(debug_assertions)]
            let dev_silent =
                dev_silent_flag_enabled(std::env::var(DEV_SILENT_ENV).ok().as_deref());
            #[cfg(not(debug_assertions))]
            let dev_silent = false;
            let start_hidden = cfg!(feature = "performance-acceptance")
                || dev_silent
                || should_start_hidden(launched_via_autostart, silent_start);
            #[cfg(debug_assertions)]
            if dev_silent {
                eprintln!("[dev] 静默启动到托盘（设置 {DEV_SILENT_ENV}=0 可恢复启动弹窗）");
            }

            // macOS 的普通应用即使没有窗口仍会留在 Dock。静默自启的产品语义是只驻留
            // 状态栏，因此必须在事件循环启动前隐藏 Dock 图标；用户从状态栏重新打开时，
            // `ensure_main_window` 会恢复 Dock 身份。
            #[cfg(target_os = "macos")]
            if start_hidden {
                app.set_dock_visibility(false);
            }

            if app.get_webview_window("main").is_some() {
                remember_main_window_placement(&app.handle());
            }
            register_initial_main_window(&app.handle(), !start_hidden)
                .map_err(std::io::Error::other)?;
            if start_hidden {
                if let Err(error) = destroy_main_window(&app.handle()) {
                    eprintln!("[window] 静默启动销毁主窗口失败: {error}");
                }
            }
            application::dictation::apply_cue_output(app.handle());
            application::dictation::apply_mic_keep_alive(app.handle());
            ime::sync_snippets(&app.state::<RuntimeState>());
            application::updater::schedule_startup_check(app.handle().clone());
            #[cfg(feature = "performance-acceptance")]
            application::performance_acceptance::start(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::ThemeChanged(_)) {
                desktop::floating_orb::sync_system_glass_windows(&window.app_handle());
                return;
            }
            if window.label() == "main" {
                match event {
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        remember_main_window_placement(&window.app_handle());
                    }
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        // 快捷键录入态只能由前端发 set_hotkey_capturing{active:false} 复位，
                        // 而下面的 destroy_main_window 直接销毁 webview，React 的清理回调
                        // 根本不会执行。不在这里兜底的话，用户在「录入」状态下关掉主窗口，
                        // CAPTURING 会一直为真，钩子从此吞掉 CapsLock/NumLock/ScrollLock
                        // ——影响的是整个系统，且重开主窗口也不会恢复。
                        hotkey::set_capturing(false);
                        if let Err(error) = destroy_main_window(&window.app_handle()) {
                            eprintln!("[window] 关闭主窗口失败: {error}");
                        }
                    }
                    _ => {}
                }
            } else if window.label() == CONTEXT_DEBUG_WINDOW_LABEL {
                if matches!(event, WindowEvent::CloseRequested { .. }) {
                    let _ = hotkey::set_context_debug_active(false);
                    active_app_context::reset_debug_capture();
                }
            } else if window.label() == FLOATING_ORB_LABEL
                && matches!(event, WindowEvent::Moved(_))
            {
                schedule_remember_floating_orb_position(window.app_handle().clone());
            } else if window.label() == FLOATING_ORB_MENU_LABEL
                && matches!(event, WindowEvent::Focused(false))
            {
                let _ = hide_floating_orb_menu(window.app_handle().clone());
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_app_snapshot,
            main_window_ready,
            get_model_catalog,
            list_provider_plugins,
            reload_provider_plugins,
            preview_provider_plugin,
            install_provider_plugin,
            take_pending_provider_plugin_imports,
            download_provider_model_pack,
            cancel_provider_model_download,
            list_official_model_packs,
            cached_official_model_packs,
            install_official_model_pack,
            list_official_provider_plugins,
            cached_official_provider_plugins,
            install_official_provider_plugin,
            set_provider_model_keep_loaded,
            set_provider_plugin_enabled,
            uninstall_provider_plugin,
            run_provider_plugin_action,
            import_legacy_settings,
            get_data_root_status,
            migrate_data_root,
            restart_app,
            request_data_reset,
            update_app_settings,
            application::snippets::test_quick_snippet_match,
            set_execution_mode,
            update_custom_cue,
            get_session_status,
            list_providers,
            set_default_provider,
            update_provider_config,
            rename_provider,
            add_llm_provider,
            detect_acp_presets,
            add_acp_provider,
            probe_acp_provider,
            launch_acp_login,
            set_provider_keep_loaded,
            refresh_llm_models,
            remove_llm_provider,
            preview_smart_text,
            customization_sync_providers,
            customization_pull_from_provider,
            customization_clear_providers,
            start_backend_mic,
            get_backend_mic_level,
            release_backend_mic,
            start_backend_system_audio,
            get_backend_system_audio_level,
            release_backend_system_audio,
            open_external_link,
            microphone_permission_denied,
            open_privacy_settings,
            get_dictation_settings,
            get_default_scene_apps,
            get_dictation_runtime,
            resolve_application_identity,
            list_running_apps,
            audio_lab_start,
            audio_lab_stop,
            audio_lab_reprocess,
            audio_lab_audio_path,
            get_audio_lab_runtime,
            get_meeting_status,
            meeting_start,
            meeting_stop,
            open_meeting_recordings,
            summarize_transcript,
            compare_start,
            compare_stop,
            compare_cancel,
            get_compare_runtime,
            get_transcription_runtime,
            get_transcript_summary,
            dictation_toggle,
            dictation_start,
            dictation_stop,
            dictation_cancel,
            dictation_use_raw_text,
            preview_dictation_cue,
            set_dictation_inline_demo,
            set_dictation_settings,
            get_shortcut_bindings,
            update_shortcut_binding,
            clear_shortcut_binding,
            get_subtitle_shortcut,
            set_subtitle_shortcut,
            get_startup_settings,
            set_startup_settings,
            set_indicator_state,
            set_indicator_text,
            set_indicator_translation,
            set_indicator_layout,
            get_indicator_monitor_metrics,
            set_floating_orb_enabled,
            set_floating_orb_auto_enter,
            get_floating_orb_settings,
            show_floating_orb_menu,
            hide_floating_orb_menu,
            floating_orb_open_main_window,
            set_floating_orb_appearance,
            set_mouse_gesture_settings,
            floating_orb_start_dragging,
            floating_orb_activate,
            floating_orb_stop,
            floating_orb_cancel,
            floating_orb_dismiss_submit_enter,
            floating_orb_dismiss_error,
            floating_orb_submit_enter,
            open_active_app_context_debug,
            close_active_app_context_debug,
            set_active_app_context_debug_overrides,
            subtitle_toggle,
            subtitle_stop,
            get_subtitle_runtime,
            get_subtitle_transcript,
            clear_subtitle_transcript,
            sync_subtitle_presentation,
            show_subtitle_preview,
            hide_subtitle_preview,
            apply_subtitle_obs_routing,
            get_spout_subtitle_status,
            get_subtitle_filter_config,
            save_subtitle_filter_config,
            set_debug_log,
            set_hotkey_capturing,
            debug_model_call_state,
            get_local_file_info,
            read_text_file,
            save_text_file,
            save_subtitle_srt,
            extract_audio_waveform,
            transcription_start,
            transcription_cancel,
            align_transcript,
            optimize_subtitles,
            cancel_subtitle_optimize,
            list_system_fonts,
            list_audio_devices,
            get_obs_overlay_status,
            get_obs_interpret_audio_status,
            get_obs_connection_settings,
            connect_obs,
            install_obs_overlay,
            uninstall_obs_overlay,
            install_obs_interpret_audio,
            uninstall_obs_interpret_audio,
            get_live_interpret_state,
            list_live_interpret_models,
            start_live_interpret,
            stop_live_interpret,
            toggle_live_interpret,
            export_live_interpret_recording,
            clear_live_interpret_history,
            get_ime_status,
            enable_ime,
            disable_ime,
            update_ime_settings,
            set_ime_grammar_model,
            query_history,
            update_history_text,
            confirm_history_final_text,
            discard_history_final_text,
            retry_history_injection,
            delete_history_entry,
            get_history_audio_path,
            clear_history,
            get_diagnostic_status,
            get_diagnostic_summary,
            set_content_diagnostics,
            clear_diagnostic_logs,
            open_diagnostic_directory,
            export_diagnostic_bundle,
            get_usage_summary,
            clear_usage_summary,
            open_history_window,
            crate::desktop::take_pending_main_view,
            get_learning_overview,
            query_learning_rules,
            confirm_history_learning,
            reject_history_learning,
            set_learning_rule_scope,
            set_learning_rule_enabled,
            delete_learning_rule,
            generate_preference_summary,
            confirm_preference_summary,
            clear_learning_memory,
            get_setup_status,
            run_setup_check,
            request_setup_permissions,
            complete_onboarding,
            detect_hardware,
            capture_current_selection,
            assistant_start,
            assistant_stop,
            assistant_cancel,
            preview_assistant,
            get_assistant_capabilities,
            open_assistant_history,
            get_default_assistant_preferences,
            get_assistant_answer,
            insert_assistant_answer,
            regenerate_assistant_answer,
            continue_assistant_answer,
            start_assistant_follow_up_voice,
            stop_assistant_follow_up_voice,
            set_assistant_answer_pinned,
            close_assistant_answer,
            respond_assistant_permission,
            get_performance_metrics,
            get_updater_status,
            check_for_updates,
            download_app_update,
            cancel_app_update_download,
            dismiss_app_update_prompt,
            install_app_update,
            reveal_app_update_file,
            crate::application::mcp_bridge::get_mcp_status,
            crate::application::mcp_bridge::set_mcp_enabled,
            crate::application::mcp_bridge::get_persona_proposal,
            crate::application::mcp_bridge::dismiss_persona_proposal,
            dev_show_indicator_notice,
            dev_indicator_waveform,
            desktop::native_test::dev_native_window_test,
            desktop::native_test::dev_native_window_test_stop,
            application::dev_trace::dev_trace_status,
            application::dev_trace::dev_audio_recording,
            application::dev_trace::dev_training_samples,
            application::dev_trace::dev_trace_runs,
            application::dev_trace::dev_trace_run,
            application::dev_trace::dev_trace_stats,
            application::dev_trace::dev_trace_smart_test,
            application::dev_bench::dev_bench_models,
            application::dev_bench::dev_bench_state,
            application::dev_bench::dev_bench_run,
            application::dev_pointer::dev_pointer_probe_start,
            application::dev_pointer::dev_pointer_probe_state,
            application::dev_pointer::dev_pointer_probe_cancel,
            #[cfg(debug_assertions)]
            application::dev_local_model::dev_local_compare,
            #[cfg(debug_assertions)]
            application::dev_local_model::dev_local_preload,
            #[cfg(debug_assertions)]
            application::dev_local_model::dev_local_status
        ])
        .build(app_context())
        .expect("error while building tauri application");
    #[cfg(target_os = "macos")]
    {
        let exit_code = app.run_return(|app, event| match event {
            tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } if !has_visible_windows && !should_suppress_main_reopen(app) => {
                if let Err(error) = ensure_main_window(app) {
                    eprintln!("[window] Dock 重开主窗口失败: {error}");
                }
            }
            tauri::RunEvent::Opened { urls } => {
                match application::plugin_management::queue_provider_plugin_opened_urls(app, &urls)
                {
                    Ok(count) if count > 0 => {
                        if let Err(error) = ensure_main_window(app) {
                            eprintln!("[window] 打开扩展包时唤起主窗口失败: {error}");
                        }
                        let _ = app.emit(
                            application::plugin_management::PLUGIN_IMPORT_REQUESTED_EVENT,
                            (),
                        );
                    }
                    Ok(_) => {}
                    Err(error) => {
                        eprintln!("[plugin-import] 接收 macOS 文件打开事件失败: {error}")
                    }
                }
            }
            event => handle_exit_events(app, event),
        });
        active_app_context::shutdown();
        std::process::exit(exit_code);
    }
    #[cfg(not(target_os = "macos"))]
    {
        app.run(|app, event| handle_exit_events(app, event));
        active_app_context::shutdown();
    }
}

/// 主窗口「关闭即销毁」，原生悬浮窗又不是 Tauri 窗口，关掉主窗口后应用可能一个窗口都不剩，运行时会请求退出
/// （`code` 为 None，只在最后一个窗口销毁时发出）——阻止它，应用留在托盘 / 菜单栏。托盘「退出」、
/// `app.restart()` 带退出码，macOS 的 Cmd+Q 走系统的终止流程，都不受影响。
fn handle_exit_events(app: &tauri::AppHandle, event: tauri::RunEvent) {
    match event {
        tauri::RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        tauri::RunEvent::Exit => {
            desktop::restore_system_mute_if_active();
            desktop::spout_subtitle::shutdown();
            ime::shutdown(app);
            application::model_residency::disable_until_restart();
            providers::local_llm::release(None);
            application::history::close_wal_anchor();
            app.state::<RuntimeState>().acp_runtime.shutdown_all();
            #[cfg(debug_assertions)]
            application::dev_local_model::shutdown();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::should_start_hidden;

    #[cfg(debug_assertions)]
    use super::dev_silent_flag_enabled;

    #[cfg(target_os = "macos")]
    use super::is_macos_app_executable;

    #[test]
    fn silent_start_only_hides_an_autostart_launch() {
        assert!(should_start_hidden(true, true));
        assert!(!should_start_hidden(true, false));
        assert!(!should_start_hidden(false, true));
        assert!(!should_start_hidden(false, false));
    }

    #[test]
    #[cfg(debug_assertions)]
    fn dev_silent_flag_parses_truthy_values_only() {
        assert!(dev_silent_flag_enabled(Some("1")));
        assert!(dev_silent_flag_enabled(Some(" true ")));
        assert!(!dev_silent_flag_enabled(Some("0")));
        assert!(!dev_silent_flag_enabled(Some("false")));
        assert!(!dev_silent_flag_enabled(None));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn autostart_migration_only_touches_packaged_apps() {
        assert!(is_macos_app_executable(std::path::Path::new(
            "/Applications/说吧!.app/Contents/MacOS/say-it"
        )));
        assert!(!is_macos_app_executable(std::path::Path::new(
            "/workspace/src-tauri/target/debug/say-it"
        )));
    }
}
