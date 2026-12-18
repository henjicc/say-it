//! 测试版使用独立的系统登录项。只有用户在设置中主动切换时才写入。
use super::*;
use auto_launch::{AutoLaunch, AutoLaunchBuilder};

const AUTOSTART: &str = "--autostarted";

fn hidden(tray: bool, login: bool, silent: bool) -> bool {
    tray || login && silent
}
pub fn tray_only(s: Studio) -> bool {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    hidden(
        args.iter().any(|a| a == "--tray"),
        args.iter().any(|a| a == AUTOSTART),
        s.prefs.with_untracked(|p| p.silent_start),
    )
}

fn launcher() -> Result<AutoLaunch, String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = path.to_str().ok_or("程序路径无法用于开机自启")?;
    // auto-launch 0.5 直接拼接 Windows 命令行，macOS 则将路径原样写入 plist。
    #[cfg(windows)]
    let path = &format!("\"{path}\"");
    #[cfg(target_os = "macos")]
    if path.contains(['&', '<', '>']) {
        return Err("程序路径包含登录项不支持的字符".into());
    }
    AutoLaunchBuilder::new()
        .set_app_name(ID)
        .set_app_path(path)
        .set_use_launch_agent(true)
        .set_args(&[AUTOSTART])
        .build()
        .map_err(|e| e.to_string())
}

pub fn panel(s: Studio, pro: bool) -> View {
    let t = theme();
    let status = if s.preview {
        #[cfg(windows)]
        let enabled = std::env::args_os().nth(11).is_some_and(|a| a == "startup");
        #[cfg(not(windows))]
        let enabled = false;
        Ok(enabled)
    } else {
        launcher().and_then(|app| app.is_enabled().map_err(|e| e.to_string()))
    };
    let enabled = signal(status.as_ref().copied().unwrap_or(false));
    let error = signal(
        status
            .as_ref()
            .err()
            .map(|e| format!("读取启动设置失败：{e}"))
            .unwrap_or_default(),
    );
    let label = if pro {
        "开机自启"
    } else {
        "开机自动启动"
    };
    let silent = if pro {
        "静默启动"
    } else {
        "静默启动到托盘"
    };
    view()
        .flex_col()
        .child(
            group(if pro { "启动设置" } else { "启动" })
                .pt(px(if pro { 5. } else { 26. }))
                .pb(px(10.)),
        )
        .child(
            row(
                label,
                switch(
                    label,
                    move || enabled.get(),
                    move || {
                        if s.preview {
                            return;
                        }
                        let next = !enabled.get_untracked();
                        let result = launcher().and_then(|app| {
                            let write = if next { app.enable() } else { app.disable() };
                            let actual = app.is_enabled().map_err(|e| e.to_string())?;
                            enabled.set(actual);
                            write.map_err(|e| e.to_string())?;
                            if actual != next {
                                return Err("系统未应用更改，请检查登录项权限".to_owned());
                            }
                            Ok(())
                        });
                        error.set(match result {
                            Ok(()) => String::new(),
                            Err(e) => format!("保存启动设置失败：{e}"),
                        })
                    },
                )
                .disabled(status.is_err()),
            )
            .tooltip(line("登录系统后自动运行本程序。", 12., t.fg)),
        )
        .child(dynamic(move || {
            let on = enabled.get();
            if !pro && !on {
                return view();
            }
            row(
                silent,
                switch(
                    silent,
                    move || s.prefs.with(|p| p.silent_start),
                    move || s.prefs.update(|p| p.silent_start = !p.silent_start),
                )
                .disabled(!on),
            )
            .opacity(if on { 1_f32 } else { 0.6 })
            .when(!pro, |v| v.ml(px(10.)))
            .tooltip(line(
                "仅开机自启时生效：启动后不弹出窗口，直接驻留托盘。",
                12.,
                t.fg,
            ))
        }))
        .child(dynamic(move || {
            if error.get().is_empty() {
                view()
            } else {
                view().child(line(error.get(), 12., RED))
            }
        }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silent_only_applies_to_login_launch() {
        assert!(!hidden(false, false, true));
        assert!(!hidden(false, true, false));
        assert!(hidden(false, true, true));
        assert!(hidden(true, false, false));
    }
}
