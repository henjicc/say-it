//! 系统登录自启项管理。仅在用户在设置中主动切换时写入。
use super::*;
use auto_launch::{AutoLaunch, AutoLaunchBuilder};

const AUTOSTART: &str = "--autostarted";
const DEBUG_AUTOSTART_NOTICE: &str = "开发构建不会写入系统登录项，请使用正式安装包测试开机自启。";

#[cfg(any(target_os = "macos", test))]
const LEGACY_MACOS_AUTOSTART_LABELS: [&str; 3] = ["说吧!", "说吧！", "SayIt"];

#[cfg(any(target_os = "macos", test))]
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

#[cfg(any(target_os = "macos", test))]
fn decode_xml_entities(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(any(target_os = "macos", test))]
fn parse_plist_program_arg0(xml: &str) -> Option<String> {
    let key_idx = xml.find("<key>ProgramArguments</key>")?;
    let after_key = &xml[key_idx + "<key>ProgramArguments</key>".len()..];
    let array_start = after_key.find("<array>")?;
    let after_array = &after_key[array_start + "<array>".len()..];
    let array_end = after_array.find("</array>")?;
    let array_body = &after_array[..array_end];
    let str_start = array_body.find("<string>")?;
    let after_str = &array_body[str_start + "<string>".len()..];
    let str_end = after_str.find("</string>")?;
    let value = decode_xml_entities(after_str[..str_end].trim());
    (!value.is_empty()).then_some(value)
}

#[cfg(any(target_os = "macos", test))]
fn migrate_legacy_macos_autostart_in(
    launch_agents: &std::path::Path,
    canonical_exe: &std::path::Path,
    current_label: &str,
    migrate_legacy_labels: bool,
    mut enable_current: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    if !is_macos_app_executable(canonical_exe) {
        return Ok(());
    }
    let current_exe_str = canonical_exe
        .to_str()
        .ok_or("程序路径无法用于开机自启")?;
    let current_file = launch_agents.join(format!("{current_label}.plist"));
    let mut refreshed = false;

    if migrate_legacy_labels {
        for legacy_label in LEGACY_MACOS_AUTOSTART_LABELS {
            if legacy_label == current_label {
                continue;
            }
            let legacy_file = launch_agents.join(format!("{legacy_label}.plist"));
            if !legacy_file.exists() {
                continue;
            }
            if !current_file.exists() && !refreshed {
                enable_current()?;
                refreshed = true;
            }
            std::fs::remove_file(&legacy_file).map_err(|error| {
                format!(
                    "清理旧版 macOS 开机自启项 {} 失败：{error}",
                    legacy_file.display()
                )
            })?;
        }
    }

    if !refreshed && current_file.exists() {
        let existing_matches = std::fs::read_to_string(&current_file)
            .ok()
            .and_then(|xml| parse_plist_program_arg0(&xml))
            .is_some_and(|arg0| arg0 == current_exe_str);
        if !existing_matches {
            enable_current()?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn migrate_legacy_macos_autostart() {
    static MIGRATED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    // 开发态经 SayItDev.app 启动时也是 .app 包，不能把正式安装版的自启项迁移到开发包。
    if cfg!(debug_assertions) {
        return;
    }
    if MIGRATED.set(()).is_err() {
        return;
    }
    let result = (|| -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| format!("定位 macOS 应用程序失败：{e}"))?;
        let canonical = std::fs::canonicalize(&exe).unwrap_or(exe);
        if !is_macos_app_executable(&canonical) {
            return Ok(());
        }
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .ok_or_else(|| "定位 macOS 用户目录失败".to_owned())?;
        let launch_agents = home.join("Library").join("LaunchAgents");
        migrate_legacy_macos_autostart_in(
            &launch_agents,
            &canonical,
            crate::identity::AUTOSTART_APP_NAME,
            !crate::identity::IS_BETA,
            || launcher()?.enable().map_err(|e| format!("更新 macOS 开机自启项失败：{e}")),
        )
    })();
    if let Err(err) = result {
        crate::dlog!("[autostart] {err}");
    }
}

fn apply_autostart(
    debug_build: bool,
    next: bool,
    write: impl FnOnce(bool) -> Result<bool, String>,
) -> Result<bool, String> {
    if debug_build {
        return Err(DEBUG_AUTOSTART_NOTICE.to_owned());
    }
    let actual = write(next)?;
    if actual != next {
        return Err("系统未应用更改，请检查登录项权限".to_owned());
    }
    Ok(actual)
}

fn hidden(tray: bool, login: bool, silent: bool) -> bool {
    tray || login && silent
}
pub fn tray_only(s: Studio) -> bool {
    #[cfg(target_os = "macos")]
    if !s.preview {
        migrate_legacy_macos_autostart();
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    hidden(
        args.iter().any(|a| a == "--tray"),
        args.iter().any(|a| a == AUTOSTART),
        s.prefs.with_untracked(|p| p.silent_start),
    )
}

fn launcher() -> Result<AutoLaunch, String> {
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let path = path.to_str().ok_or("程序路径无法用于开机自启")?;
    // auto-launch 0.5 直接拼接 Windows 命令行，macOS 则将路径原样写入 plist。
    #[cfg(windows)]
    let path = &format!("\"{path}\"");
    #[cfg(target_os = "macos")]
    if path.contains(['&', '<', '>']) {
        return Err("程序路径包含登录项不支持的字符".into());
    }
    AutoLaunchBuilder::new()
        .set_app_name(crate::identity::AUTOSTART_APP_NAME)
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
    } else if cfg!(target_os = "macos") {
        "静默启动到菜单栏"
    } else {
        "静默启动到托盘"
    };
    let silent_hint = if cfg!(target_os = "macos") {
        "仅开机自启时生效：启动后不弹出窗口，直接驻留菜单栏。"
    } else {
        "仅开机自启时生效：启动后不弹出窗口，直接驻留托盘。"
    };
    view()
        .flex_col()
        .child(
            group(if pro { "启动设置" } else { "启动" })
                .pt(px(if pro { 5. } else { 26. }))
                .pb(px(10.)),
        )
        .child(row_hint(
            label,
            "登录系统后自动运行本程序。",
            switch(
                label,
                move || enabled.get(),
                move || {
                    if s.preview {
                        return;
                    }
                    let next = !enabled.get_untracked();
                    let debug_build = cfg!(all(debug_assertions, not(test)));
                    let result = apply_autostart(debug_build, next, |target| {
                        launcher().and_then(|app| {
                            let write = if target { app.enable() } else { app.disable() };
                            let actual = app.is_enabled().map_err(|e| e.to_string())?;
                            enabled.set(actual);
                            write.map_err(|e| e.to_string())?;
                            Ok(actual)
                        })
                    });
                    error.set(match result {
                        Ok(actual) => {
                            enabled.set(actual);
                            String::new()
                        }
                        Err(e) if debug_build => e,
                        Err(e) => format!("保存启动设置失败：{e}"),
                    })
                },
            ),
        ))
        .child(dynamic(move || {
            let on = enabled.get();
            if !pro && !on {
                return view();
            }
            row_hint(
                silent,
                silent_hint,
                switch(
                    silent,
                    move || s.prefs.with(|p| p.silent_start),
                    move || s.prefs.update(|p| p.silent_start = !p.silent_start),
                )
                .disabled(!on),
            )
            .opacity(if on { 1_f32 } else { 0.6 })
        }))
        .child(dynamic(move || {
            if error.get().is_empty() {
                view()
            } else {
                view().child(line(error.get(), 12., t.err))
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

    #[test]
    fn debug_build_skips_os_autostart_writes() {
        let mut called = false;
        let err = apply_autostart(true, true, |_| {
            called = true;
            Ok(true)
        })
        .unwrap_err();
        assert!(!called);
        assert_eq!(err, DEBUG_AUTOSTART_NOTICE);

        assert_eq!(apply_autostart(false, true, |target| Ok(target)), Ok(true));
        assert!(apply_autostart(false, true, |_| Ok(false)).is_err());
    }

    #[test]
    fn macos_autostart_migrates_legacy_plists_and_refreshes_moved_app_path() {
        assert!(is_macos_app_executable(std::path::Path::new(
            "/Applications/SayIt.app/Contents/MacOS/SayIt"
        )));
        assert!(!is_macos_app_executable(std::path::Path::new(
            "/tmp/target/release/sayit-nsh"
        )));

        let dir = std::env::temp_dir().join(format!(
            "sayit-autostart-mig-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let current_label = "com.henjicc.sayit.autostart";
        let current_plist = dir.join(format!("{current_label}.plist"));
        let canonical_exe = std::path::PathBuf::from("/Applications/SayIt.app/Contents/MacOS/SayIt");

        // 1. 旧版三个 plist 存在时，自动迁移生成新版 plist 并删除全部旧 plist。
        for legacy in LEGACY_MACOS_AUTOSTART_LABELS {
            std::fs::write(dir.join(format!("{legacy}.plist")), b"<plist/>").unwrap();
        }
        let mut enable_calls = 0usize;
        migrate_legacy_macos_autostart_in(&dir, &canonical_exe, current_label, true, || {
            enable_calls += 1;
            std::fs::write(
                &current_plist,
                format!(
                    "<plist><dict><key>ProgramArguments</key><array><string>{}</string><string>--autostarted</string></array></dict></plist>",
                    canonical_exe.display()
                ),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(enable_calls, 1);
        assert!(current_plist.is_file());
        for legacy in LEGACY_MACOS_AUTOSTART_LABELS {
            assert!(!dir.join(format!("{legacy}.plist")).exists());
        }

        // 2. 路径一致时再次调用不重复重写。
        migrate_legacy_macos_autostart_in(&dir, &canonical_exe, current_label, true, || {
            enable_calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(enable_calls, 1);

        // 3. .app 移动过位置后，ProgramArguments[0] 不一致则自动刷新为当前 canonical 路径。
        let moved_exe =
            std::path::PathBuf::from("/Users/example/Applications/SayIt.app/Contents/MacOS/SayIt");
        migrate_legacy_macos_autostart_in(&dir, &moved_exe, current_label, true, || {
            enable_calls += 1;
            std::fs::write(
                &current_plist,
                format!(
                    "<plist><dict><key>ProgramArguments</key><array><string>{}</string></array></dict></plist>",
                    moved_exe.display()
                ),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(enable_calls, 2);
        assert_eq!(
            parse_plist_program_arg0(&std::fs::read_to_string(&current_plist).unwrap()).as_deref(),
            Some("/Users/example/Applications/SayIt.app/Contents/MacOS/SayIt")
        );
        assert_eq!(
            decode_xml_entities("&amp;lt;tag&amp;gt; &lt;ok&gt; &quot;q&quot; &apos;a&apos;"),
            "&lt;tag&gt; <ok> \"q\" 'a'"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
