//! 应用产品身份与运行目录单一事实源。
//!
//! 默认构建为正式版身份（`com.henjicc.sayit`），复用正式版数据目录、端口、热词前缀与官方更新通道；
//! 启用 Cargo 特性 `beta-isolated` 时回退到独立测试版隔离身份（`com.henjicc.sayit.nshbeta`）。
//! 任何构建均可通过命令行 `--data-dir <abs>` 或环境变量 `SAYIT_DATA_DIR` 显式指定隔离数据目录。

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub const IS_BETA: bool = cfg!(feature = "beta-isolated");

pub const PRODUCT_ID: &str = if IS_BETA {
    "com.henjicc.sayit.nshbeta"
} else {
    "com.henjicc.sayit"
};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const DISPLAY_VERSION: &str = if IS_BETA {
    concat!(env!("CARGO_PKG_VERSION"), "-nsh-beta")
} else {
    env!("CARGO_PKG_VERSION")
};

pub fn is_prerelease_version(version: &str) -> bool {
    version.contains('-')
}

pub const APP_TITLE: &str = if IS_BETA {
    "说吧！测试版"
} else {
    "说吧！"
};

#[cfg(target_os = "macos")]
pub const AUTOSTART_APP_NAME: &str = if IS_BETA {
    "com.henjicc.sayit.nshbeta"
} else {
    "com.henjicc.sayit.autostart"
};

#[cfg(not(target_os = "macos"))]
pub const AUTOSTART_APP_NAME: &str = if IS_BETA {
    "SayIt-NSH-Beta"
} else {
    "说吧!"
};

pub const OBS_PORT: u16 = if IS_BETA { 57322 } else { 57321 };

pub const OBS_CAPTION_SOURCE: &str = if IS_BETA {
    "说吧!实时字幕 · 测试版"
} else {
    "说吧!实时字幕"
};

pub const OBS_INTERPRET_AUDIO_SOURCE: &str = if IS_BETA {
    "说吧!同声传译音频 · 测试版"
} else {
    "说吧!同声传译音频"
};

pub const SPOUT_SENDER_NAME: &str = if IS_BETA {
    "SayIt Live Captions (NSH Beta)"
} else {
    "SayIt Live Captions"
};

pub const SPOUT_PRESERVE_ACTIVE_SENDER: bool = IS_BETA;

pub const UPDATER_DEFAULT_CHANNEL: &str = if IS_BETA { "nsh-beta" } else { "stable" };

pub const UPDATER_INSTALL_SUPPORTED: bool = !IS_BETA;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyRollbackAsset {
    pub version: &'static str,
    pub tag: &'static str,
    pub release_url: &'static str,
    pub filename: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub urls: &'static [&'static str],
}

pub const LEGACY_ROLLBACK_VERSION: &str = "2.2.12";
pub const LEGACY_ROLLBACK_TAG: &str = "v2.2.12";
pub const LEGACY_ROLLBACK_RELEASE_URL: &str =
    "https://github.com/henjicc/say-it/releases/tag/v2.2.12";

/// 最后一个旧版（v2.2.12）的 Windows 安装包元数据，校验值与大小取自 GitHub v2.2.12 发布页 SHA256SUMS.txt。
pub const LEGACY_ROLLBACK_WINDOWS: LegacyRollbackAsset = LegacyRollbackAsset {
    version: LEGACY_ROLLBACK_VERSION,
    tag: LEGACY_ROLLBACK_TAG,
    release_url: LEGACY_ROLLBACK_RELEASE_URL,
    filename: "SayIt_2.2.12_x64-setup.exe",
    size_bytes: 38_978_205,
    sha256: "8c58bb3bce64ba9699801e3e90fe7029f0ea4c6d0e24dd2968ff3173bc35e314",
    urls: &[
        "https://cnb.cool/henjicc/say-it/-/releases/download/v2.2.12/SayIt_2.2.12_x64-setup.exe",
        "https://github.com/henjicc/say-it/releases/download/v2.2.12/SayIt_2.2.12_x64-setup.exe",
    ],
};

/// 最后一个旧版（v2.2.12）的 macOS 安装包元数据，校验值与大小取自 GitHub v2.2.12 发布页 SHA256SUMS.txt。
pub const LEGACY_ROLLBACK_MACOS: LegacyRollbackAsset = LegacyRollbackAsset {
    version: LEGACY_ROLLBACK_VERSION,
    tag: LEGACY_ROLLBACK_TAG,
    release_url: LEGACY_ROLLBACK_RELEASE_URL,
    filename: "SayIt_2.2.12_arm64.dmg",
    size_bytes: 38_092_126,
    sha256: "6b33b7ebe19b57bd3f9b255ed2a0d29fa4e231ce8a6f943ba3e1cfc91076eb02",
    urls: &[
        "https://cnb.cool/henjicc/say-it/-/releases/download/v2.2.12/SayIt_2.2.12_arm64.dmg",
        "https://github.com/henjicc/say-it/releases/download/v2.2.12/SayIt_2.2.12_arm64.dmg",
    ],
};

pub fn legacy_rollback_asset() -> Option<&'static LegacyRollbackAsset> {
    #[cfg(windows)]
    {
        Some(&LEGACY_ROLLBACK_WINDOWS)
    }
    #[cfg(target_os = "macos")]
    {
        Some(&LEGACY_ROLLBACK_MACOS)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

pub const CUSTOM_ROOT_SUBDIR: &str = if IS_BETA {
    "SayItBetaData"
} else {
    "SayItData"
};

pub const TITLE_ANSWER: &str = if IS_BETA {
    "说吧！智能助手 · 测试版"
} else {
    "说吧!智能助手"
};

pub const TITLE_ANSWER_BUBBLE: &str = if IS_BETA {
    "说吧！智能助手气泡 · 测试版"
} else {
    "说吧!智能助手气泡"
};

pub const TITLE_INDICATOR: &str = if IS_BETA {
    "说吧！语音输入 · 测试版"
} else {
    "说吧!语音输入"
};

pub const TITLE_ORB: &str = if IS_BETA {
    "说吧！语音输入悬浮球 · 测试版"
} else {
    "说吧!语音输入悬浮球"
};

pub const TITLE_ORB_MENU: &str = if IS_BETA {
    "说吧！悬浮球设置 · 测试版"
} else {
    "说吧！悬浮球设置"
};

pub const TITLE_RECORDER: &str = if IS_BETA {
    "说吧！会议录制 · 测试版"
} else {
    "说吧!会议录制"
};

pub const TITLE_SUBTITLE: &str = if IS_BETA {
    "说吧！实时字幕 · 测试版"
} else {
    "说吧!实时字幕"
};

#[cfg(target_os = "macos")]
fn is_macos_system_root_symlink(ancestor: &Path) -> bool {
    let expected_suffix = match ancestor.to_str() {
        Some("/var") => "private/var",
        Some("/tmp") => "private/tmp",
        Some("/etc") => "private/etc",
        _ => return false,
    };
    std::fs::read_link(ancestor).ok().is_some_and(|target| {
        let s = target.to_string_lossy();
        s.trim_start_matches('/') == expected_suffix
    })
}

#[cfg(not(target_os = "macos"))]
fn is_macos_system_root_symlink(_ancestor: &Path) -> bool {
    false
}

fn trim_os_path(raw: &OsStr) -> Option<PathBuf> {
    if let Some(s) = raw.to_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        return Some(PathBuf::from(trimmed));
    }
    (!raw.is_empty()).then(|| PathBuf::from(raw))
}

fn strip_data_dir_eq(arg: &OsStr) -> Option<PathBuf> {
    let bytes = arg.as_encoded_bytes();
    let prefix = b"--data-dir=";
    if bytes.len() > prefix.len() && &bytes[..prefix.len()] == prefix {
        // SAFETY: `prefix` 为纯 ASCII 且位于 `arg` 起始有效边界。
        let rest = unsafe { OsStr::from_encoded_bytes_unchecked(&bytes[prefix.len()..]) };
        trim_os_path(rest)
    } else {
        None
    }
}

fn validate_override_data_dir(candidate: PathBuf) -> Option<PathBuf> {
    if !candidate.is_absolute() {
        return None;
    }
    for ancestor in candidate.ancestors() {
        let Ok(meta) = std::fs::symlink_metadata(ancestor) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            if is_macos_system_root_symlink(ancestor) {
                continue;
            }
            return None;
        }
        if ancestor == candidate.as_path() && !meta.is_dir() {
            return None;
        }
    }
    Some(candidate)
}

fn parse_cli_or_env_data_dir<I>(args: I, env_val: Option<OsString>) -> Option<PathBuf>
where
    I: IntoIterator<Item = OsString>,
{
    let mut cli_candidate: Option<PathBuf> = None;
    let mut iter = args.into_iter().skip(1).peekable();
    while let Some(arg) = iter.next() {
        if arg == OsStr::new("--data-dir") {
            if let Some(next) = iter.peek() {
                let is_flag = next.to_str().is_some_and(|s| s.starts_with("--"));
                if !is_flag {
                    let val = iter.next().unwrap();
                    cli_candidate = trim_os_path(&val);
                }
            }
        } else if let Some(val) = strip_data_dir_eq(&arg) {
            cli_candidate = Some(val);
        }
    }
    if let Some(candidate) = cli_candidate {
        return validate_override_data_dir(candidate);
    }
    env_val
        .and_then(|v| trim_os_path(&v))
        .and_then(validate_override_data_dir)
}

/// 解析命令行 `--data-dir <abs>` / `--data-dir=<abs>` 或环境变量 `SAYIT_DATA_DIR`。
/// 仅接受绝对路径，并拒绝已存在的符号链接、目录联接点或非目录文件。
pub fn cli_or_env_data_dir() -> Option<PathBuf> {
    parse_cli_or_env_data_dir(std::env::args_os(), std::env::var_os("SAYIT_DATA_DIR"))
}

/// 是否处于通过 `--data-dir` 或 `SAYIT_DATA_DIR` 显式指定的隔离数据目录模式。
pub fn is_isolated_data_dir() -> bool {
    cli_or_env_data_dir().is_some()
}

#[cfg(windows)]
fn windows_local_app_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .and_then(|v| trim_os_path(&v))
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .and_then(|v| trim_os_path(&v))
                .filter(|p| p.is_absolute())
                .map(|home| home.join("AppData").join("Local"))
        })
}

/// 返回启动时传给平台层的初始默认数据目录：
/// - 显式指定 `--data-dir` / `SAYIT_DATA_DIR` 时优先使用该隔离目录；
/// - Windows 正式版使用 `%LOCALAPPDATA%\com.henjicc.sayit`（与 WebView 正式版一致）；
/// - Windows 测试版与 macOS 返回 `None`（沿用平台层默认目录解析）。
pub fn initial_data_dir() -> Option<PathBuf> {
    if let Some(dir) = cli_or_env_data_dir() {
        return Some(dir);
    }
    #[cfg(windows)]
    if !IS_BETA {
        return windows_local_app_data_dir().map(|base| base.join(PRODUCT_ID));
    }
    None
}

#[cfg(any(windows, target_os = "macos"))]
pub fn filter_bailian_vocab_ids(
    ids: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    sayit_sdk_host::host::filter_bailian_vocab_ids(PRODUCT_ID, ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_identity_matches_formal_production_or_beta_feature() {
        if IS_BETA {
            assert_eq!(PRODUCT_ID, "com.henjicc.sayit.nshbeta");
            assert_eq!(OBS_PORT, 57322);
            assert_eq!(SPOUT_SENDER_NAME, "SayIt Live Captions (NSH Beta)");
            assert!(SPOUT_PRESERVE_ACTIVE_SENDER);
            assert_eq!(UPDATER_DEFAULT_CHANNEL, "nsh-beta");
            assert!(!UPDATER_INSTALL_SUPPORTED);
            assert_eq!(CUSTOM_ROOT_SUBDIR, "SayItBetaData");
            assert!(DISPLAY_VERSION.ends_with("-nsh-beta"));
            assert!(APP_TITLE.contains("测试版"));
        } else {
            assert_eq!(PRODUCT_ID, "com.henjicc.sayit");
            assert_eq!(OBS_PORT, 57321);
            assert_eq!(OBS_CAPTION_SOURCE, "说吧!实时字幕");
            assert_eq!(OBS_INTERPRET_AUDIO_SOURCE, "说吧!同声传译音频");
            assert_eq!(SPOUT_SENDER_NAME, "SayIt Live Captions");
            assert!(!SPOUT_PRESERVE_ACTIVE_SENDER);
            assert_eq!(UPDATER_DEFAULT_CHANNEL, "stable");
            assert!(UPDATER_INSTALL_SUPPORTED);
            assert_eq!(CUSTOM_ROOT_SUBDIR, "SayItData");
            assert_eq!(DISPLAY_VERSION, APP_VERSION);
            assert_eq!(APP_TITLE, "说吧！");
            assert_eq!(TITLE_ANSWER, "说吧!智能助手");
            assert_eq!(TITLE_ANSWER_BUBBLE, "说吧!智能助手气泡");
            assert_eq!(TITLE_INDICATOR, "说吧!语音输入");
            assert_eq!(TITLE_ORB, "说吧!语音输入悬浮球");
            assert_eq!(TITLE_ORB_MENU, "说吧！悬浮球设置");
            assert_eq!(TITLE_RECORDER, "说吧!会议录制");
            assert_eq!(TITLE_SUBTITLE, "说吧!实时字幕");
            #[cfg(target_os = "macos")]
            assert_eq!(AUTOSTART_APP_NAME, "com.henjicc.sayit.autostart");
            #[cfg(not(target_os = "macos"))]
            assert_eq!(AUTOSTART_APP_NAME, "说吧!");
        }
        assert!(is_prerelease_version("3.0.0-beta.1"));
        assert!(is_prerelease_version("2.3.0-rc.1"));
        assert!(!is_prerelease_version("2.3.0"));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn filter_bailian_vocab_ids_matches_active_product_prefix() {
        use std::collections::BTreeMap;
        let mut ids = BTreeMap::new();
        ids.insert(
            "fun-asr-realtime-2026-02-28".into(),
            "vocab-deskhwrl-prod1".into(),
        );
        ids.insert("fun-asr".into(), "vocab-nshbhwfa-beta1".into());
        let filtered = filter_bailian_vocab_ids(&ids);
        if IS_BETA {
            assert!(!filtered.contains_key("fun-asr-realtime-2026-02-28"));
            assert_eq!(
                filtered.get("fun-asr").map(String::as_str),
                Some("vocab-nshbhwfa-beta1")
            );
        } else {
            assert_eq!(
                filtered
                    .get("fun-asr-realtime-2026-02-28")
                    .map(String::as_str),
                Some("vocab-deskhwrl-prod1")
            );
            assert!(!filtered.contains_key("fun-asr"));
        }
    }

    #[test]
    fn cli_and_env_data_dir_parsing_enforces_absolute_and_rejects_links_and_files() {
        let base = std::env::temp_dir().join(format!(
            "sayit-identity-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let dir_cli = base.join("cli-dir");
        let dir_env = base.join("env-dir");
        let regular_file = base.join("not-a-dir.txt");
        std::fs::create_dir_all(&dir_cli).unwrap();
        std::fs::create_dir_all(&dir_env).unwrap();
        std::fs::write(&regular_file, b"x").unwrap();

        // --data-dir <abs> 优先于 SAYIT_DATA_DIR
        let parsed = parse_cli_or_env_data_dir(
            vec![
                OsString::from("SayIt"),
                OsString::from("--data-dir"),
                dir_cli.clone().into_os_string(),
            ],
            Some(dir_env.clone().into_os_string()),
        );
        assert_eq!(parsed.as_deref(), Some(dir_cli.as_path()));

        // --data-dir=<abs> 形式
        let mut eq_arg = OsString::from("--data-dir=");
        eq_arg.push(&dir_cli);
        let parsed_eq = parse_cli_or_env_data_dir(
            vec![OsString::from("SayIt"), eq_arg],
            None,
        );
        assert_eq!(parsed_eq.as_deref(), Some(dir_cli.as_path()));

        // 未传命令行参数时回退 SAYIT_DATA_DIR
        let from_env = parse_cli_or_env_data_dir(
            vec![OsString::from("SayIt")],
            Some(dir_env.clone().into_os_string()),
        );
        assert_eq!(from_env.as_deref(), Some(dir_env.as_path()));

        // 尚未创建但祖先干净的绝对路径允许通过
        let future_dir = base.join("future-bench-dir");
        assert_eq!(
            parse_cli_or_env_data_dir(
                vec![
                    OsString::from("SayIt"),
                    OsString::from("--data-dir"),
                    future_dir.clone().into_os_string(),
                ],
                None,
            )
            .as_deref(),
            Some(future_dir.as_path())
        );

        // 拒绝相对路径与已存在的普通文件
        assert!(
            parse_cli_or_env_data_dir(
                vec![
                    OsString::from("SayIt"),
                    OsString::from("--data-dir"),
                    OsString::from("relative/data"),
                ],
                Some(dir_env.clone().into_os_string()),
            )
            .is_none()
        );
        assert!(
            parse_cli_or_env_data_dir(
                vec![OsString::from("SayIt")],
                Some(regular_file.clone().into_os_string()),
            )
            .is_none()
        );

        // Windows NTFS 目录联接点必须被拒绝
        #[cfg(windows)]
        {
            let junc_link = base.join("junc-dir");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    junc_link.to_string_lossy().as_ref(),
                    dir_cli.to_string_lossy().as_ref(),
                ])
                .status();
            if status.is_ok_and(|s| s.success()) {
                assert!(
                    parse_cli_or_env_data_dir(
                        vec![
                            OsString::from("SayIt"),
                            OsString::from("--data-dir"),
                            junc_link.clone().into_os_string(),
                        ],
                        None,
                    )
                    .is_none()
                );
                let _ = std::fs::remove_dir(&junc_link);
            }
        }

        // Unix 符号链接必须被拒绝
        #[cfg(unix)]
        {
            let sym_link = base.join("sym-dir");
            if std::os::unix::fs::symlink(&dir_cli, &sym_link).is_ok() {
                assert!(
                    parse_cli_or_env_data_dir(
                        vec![
                            OsString::from("SayIt"),
                            OsString::from("--data-dir"),
                            sym_link.clone().into_os_string(),
                        ],
                        None,
                    )
                    .is_none()
                );
                let _ = std::fs::remove_file(&sym_link);
            }
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
