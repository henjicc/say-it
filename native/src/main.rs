#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {}

#[cfg(windows)]
fn embedded_icon_path() -> Option<std::path::PathBuf> {
    static ICON_BYTES: &[u8] = include_bytes!("../../src-tauri/icons/icon.ico");
    let path = std::env::temp_dir().join("sayit-nsh-icon-v1.ico");
    let needs_write = std::fs::metadata(&path)
        .map(|m| m.len() != ICON_BYTES.len() as u64)
        .unwrap_or(true);
    if needs_write {
        let _ = std::fs::write(&path, ICON_BYTES);
    }
    path.is_file().then_some(path)
}

#[cfg(windows)]
fn adaptive_initial_size() -> (i32, i32) {
    use windows::Win32::{
        Foundation::RECT,
        UI::{
            HiDpi::GetDpiForSystem,
            WindowsAndMessaging::{
                SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
            },
        },
    };
    let mut work = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if ok {
        let dpi = unsafe { GetDpiForSystem() }.max(96) as f64;
        let scale = (dpi / 96.0).max(1.0);
        let work_w = (work.right - work.left).max(0) as f64 / scale;
        let work_h = (work.bottom - work.top).max(0) as f64 / scale;
        if work_w > 0.0 && work_h > 0.0 {
            let (w, h) = sayit_nsh::compute_initial_main_window_size(work_w, work_h);
            return (w as i32, h as i32);
        }
    }
    (1060, 720)
}

#[cfg(any(windows, target_os = "macos"))]
fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    let entry = std::time::Instant::now();
    #[cfg(windows)]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--screenshot")
    {
        return match sayit_nsh::render_snapshot(entry) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    let root = nsh_core::element::Root::new::<sayit_nsh::SayIt>(|| ()).app_id(sayit_nsh::ID);
    #[cfg(windows)]
    {
        use nsh_platform_windows::{AppOptions, AppSource, Limits, run_app};
        run_app(
            AppSource::Rust(root),
            AppOptions {
                app_id: sayit_nsh::ID.into(),
                title: sayit_nsh::i18n::t_for(sayit_nsh::i18n::resolve(""), "说吧！测试版")
                    .into_owned(),
                icon: embedded_icon_path(),
                single_instance: true,
                size: adaptive_initial_size(),
                limits: Limits::standalone(),
                ..Default::default()
            },
        )
    }
    #[cfg(target_os = "macos")]
    nsh_macos_app::run_rust(root)
}
