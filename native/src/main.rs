#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {}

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

#[cfg(any(windows, test))]
fn sayit_file_types() -> Vec<nsh_core::file_type::FileType> {
    nsh_core::file_type::file_types_from_json(&serde_json::json!([
        {
            "name": "说吧! 扩展包",
            "extensions": ["sayit"],
            "mimeTypes": ["application/x-sayit-package"],
        }
    ]))
}

#[cfg(any(windows, target_os = "macos"))]
fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    if let Some(code) = sayit_sdk_host::ime_host::handle_cli_subcommand_if_present_for(sayit_nsh::ID) {
        return std::process::ExitCode::from(code as u8);
    }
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
    let root = nsh_core::element::Root::new::<sayit_nsh::SayIt>(|| ())
        .app_id(sayit_nsh::ID)
        .url_schemes([nsh_core::file_type::FILE_SCHEME]);
    #[cfg(windows)]
    {
        use nsh_platform_windows::{AppOptions, AppSource, Limits, run_app};
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        // 在计算初始窗口尺寸前启用 Per-Monitor V2 DPI 感知，确保工作区与系统缩放按真实 DPI 计算。
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        run_app(
            AppSource::Rust(root),
            AppOptions {
                app_id: sayit_nsh::ID.into(),
                title: sayit_nsh::i18n::t_for(
                    sayit_nsh::i18n::resolve(""),
                    sayit_nsh::identity::APP_TITLE,
                )
                .into_owned(),
                // 可执行文件已通过 build.rs 生成的 Windows 资源嵌入 PE 图标资源 ID 1，nsh-platform-windows 会自动加载。
                icon: None,
                data_dir: sayit_nsh::identity::initial_data_dir(),
                single_instance: sayit_nsh::identity::cli_or_env_data_dir().is_none(),
                file_types: sayit_file_types(),
                size: adaptive_initial_size(),
                limits: Limits::standalone(),
                ..Default::default()
            },
        )
    }
    #[cfg(target_os = "macos")]
    {
        // `nsh-macos-app 0.9.0` 仅暴露 `run_rust(root)`，不接受自定义 `AppOptions::data_dir`；
        // macOS 下 `--data-dir` / `SAYIT_DATA_DIR` 隔离由 `settings.rs` 与 `settings_ext.rs` 直接落盘保障，
        // 常规启动则通过数据目录排他锁防止多开重复创建状态栏图标与全局热键监听。
        if sayit_nsh::acquire_macos_instance_lock().is_err() {
            return std::process::ExitCode::SUCCESS;
        }
        let code = nsh_macos_app::run_rust(root);
        sayit_nsh::release_macos_instance_lock();
        code
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn sayit_file_type_matches_extension_case_insensitively() {
        let types = sayit_file_types();
        assert_eq!(types.len(), 1);
        assert!(types[0].matches(Path::new("demo.sayit")));
        assert!(types[0].matches(Path::new("BUNDLE.SAYIT")));
        assert!(!types[0].matches(Path::new("notes.txt")));
    }
}
