#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {}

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
                title: "说吧！测试版".into(),
                icon: Some(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../src-tauri/icons/icon.ico"),
                ),
                single_instance: true,
                size: (1060, 720),
                limits: Limits::standalone(),
                ..Default::default()
            },
        )
    }
    #[cfg(target_os = "macos")]
    nsh_macos_app::run_rust(root)
}
