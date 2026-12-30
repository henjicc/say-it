use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

pub const PROVIDER_ID: &str = "apple-speech";
pub const PROVIDER_KIND: &str = "builtin-macos-speech";
pub const PROTOCOL: &str = "builtin-macos-speech";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppleSpeechStatus {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub locale: String,
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub authorization: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub identity_valid: bool,
    #[serde(default)]
    pub bundle_identifier: String,
    #[serde(default)]
    pub usage_description_present: bool,
}

#[cfg(target_os = "macos")]
const STATUS_CACHE_TTL: Duration = Duration::from_secs(2);
#[cfg(target_os = "macos")]
const ASYNC_AVAILABLE_CACHE_TTL: Duration = Duration::from_secs(30);

#[cfg(target_os = "macos")]
type ReadyCallback = Arc<dyn Fn() + Send + Sync>;

#[cfg(target_os = "macos")]
static STATUS_CACHE: OnceLock<Mutex<Option<(Instant, AppleSpeechStatus)>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static READY_CALLBACK: OnceLock<Mutex<Option<ReadyCallback>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static ASYNC_REFRESH_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "macos")]
fn running_from_app_bundle() -> bool {
    std::env::current_exe().is_ok_and(|path| {
        path.ancestors().any(|ancestor| {
            ancestor
                .extension()
                .is_some_and(|extension| extension == "app")
        })
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn development_bundle_path() -> std::path::PathBuf {
    #[cfg(debug_assertions)]
    {
        let binaries_dir = if cfg!(sayit_sdk_host) {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join("binaries")
        } else {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries")
        };
        binaries_dir.join("SayItAppleSpeech.app")
    }
    #[cfg(not(debug_assertions))]
    {
        std::path::PathBuf::new()
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn uses_development_bundle() -> bool {
    cfg!(debug_assertions) && !running_from_app_bundle()
}

#[cfg(target_os = "macos")]
fn helper_path() -> std::path::PathBuf {
    let installed = (!uses_development_bundle())
        .then(|| {
            std::env::current_exe()
                .ok()
                .and_then(|path| path.parent().map(|parent| parent.join("sayit-apple-speech")))
        })
        .flatten();
    if let Some(path) = installed.filter(|path| path.is_file()) {
        return path;
    }
    #[cfg(debug_assertions)]
    {
        development_bundle_path()
            .join("Contents")
            .join("MacOS")
            .join("sayit-apple-speech")
    }
    #[cfg(not(debug_assertions))]
    {
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.join("sayit-apple-speech")))
            .unwrap_or_else(|| std::path::PathBuf::from("sayit-apple-speech"))
    }
}

#[cfg(target_os = "macos")]
fn parse_last_status(stdout: &[u8]) -> Result<AppleSpeechStatus, String> {
    let text = String::from_utf8_lossy(stdout);
    text.lines()
        .rev()
        .find_map(|line| serde_json::from_str::<AppleSpeechStatus>(line).ok())
        .ok_or_else(|| "Apple 系统语音识别助手没有返回有效状态".to_string())
}

#[cfg(target_os = "macos")]
fn probe_status() -> AppleSpeechStatus {
    let helper = helper_path();
    if !helper.is_file() {
        return AppleSpeechStatus {
            message: "缺少 Apple 系统语音识别原生助手，请重新安装应用".into(),
            ..Default::default()
        };
    }
    let development = uses_development_bundle();
    let arguments = if development {
        vec!["--self-check"]
    } else {
        vec!["--probe", "--locale", ""]
    };
    match std::process::Command::new(helper).args(arguments).output() {
        Ok(output) => parse_last_status(&output.stdout)
            .map(|mut status| {
                if development && status.identity_valid {
                    status.available = true;
                    status.installed = true;
                    status.backend = "DevelopmentBundle".into();
                    status.authorization = "managedAtUse".into();
                }
                status
            })
            .unwrap_or_else(|message| {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let detail = stderr.trim();
                AppleSpeechStatus {
                    message: if !detail.is_empty() {
                        format!("Apple 系统语音识别助手启动失败：{detail}")
                    } else {
                        format!("{message}（进程状态：{}）", output.status)
                    },
                    ..Default::default()
                }
            }),
        Err(error) => AppleSpeechStatus {
            message: format!("启动 Apple 系统语音识别原生助手失败：{error}"),
            ..Default::default()
        },
    }
}

#[cfg(target_os = "macos")]
fn cache() -> &'static Mutex<Option<(Instant, AppleSpeechStatus)>> {
    STATUS_CACHE.get_or_init(|| Mutex::new(None))
}

#[cfg(target_os = "macos")]
fn ready_callback() -> &'static Mutex<Option<ReadyCallback>> {
    READY_CALLBACK.get_or_init(|| Mutex::new(None))
}

#[cfg(target_os = "macos")]
fn notify_ready_callback() {
    let cb = ready_callback()
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    if let Some(cb) = cb {
        cb();
    }
}

/// 注册后台状态就绪回调：当状态缓存首次由冷变可用或可用性发生变化时触发通知；
/// 若注册时缓存已热且可用，也会立即通知一次避免首帧漏刷。
#[cfg(target_os = "macos")]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn set_ready_callback(cb: ReadyCallback) {
    if let Ok(mut slot) = ready_callback().lock() {
        *slot = Some(Arc::clone(&cb));
    }
    let already_available = cache().lock().ok().is_some_and(|guard| {
        guard
            .as_ref()
            .is_some_and(|(_, status)| is_status_runtime_available(status))
    });
    if already_available {
        cb();
    }
}

#[cfg(target_os = "macos")]
fn cache_status(status: AppleSpeechStatus) -> AppleSpeechStatus {
    let next_available = is_status_runtime_available(&status);
    let should_notify = if let Ok(mut cache) = cache().lock() {
        let prev_available = cache
            .as_ref()
            .is_some_and(|(_, prev)| is_status_runtime_available(prev));
        *cache = Some((Instant::now(), status.clone()));
        prev_available != next_available
    } else {
        false
    };
    if should_notify {
        notify_ready_callback();
    }
    status
}

#[cfg(target_os = "macos")]
pub fn refresh_status() -> AppleSpeechStatus {
    cache_status(probe_status())
}

#[cfg(target_os = "macos")]
pub fn status() -> AppleSpeechStatus {
    if let Ok(cache) = cache().lock() {
        if let Some((checked_at, status)) = cache.as_ref() {
            if checked_at.elapsed() < STATUS_CACHE_TTL {
                return status.clone();
            }
        }
    }
    refresh_status()
}

#[cfg(not(target_os = "macos"))]
pub fn status() -> AppleSpeechStatus {
    AppleSpeechStatus {
        message: "Apple 系统本地识别仅支持 macOS".into(),
        ..Default::default()
    }
}

#[cfg(not(target_os = "macos"))]
pub fn refresh_status() -> AppleSpeechStatus {
    status()
}

fn is_status_runtime_available(status: &AppleSpeechStatus) -> bool {
    status.identity_valid && !status.backend.is_empty()
}

pub fn runtime_available() -> bool {
    let status = status();
    is_status_runtime_available(&status)
}

/// 在后台线程异步预热/刷新状态缓存，避免在 UI 线程同步阻塞启动子进程。
#[cfg(target_os = "macos")]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn prewarm_status_async() {
    use std::sync::atomic::Ordering;
    if ASYNC_REFRESH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("sayit-apple-speech-probe".into())
        .spawn(|| {
            struct ResetGuard;
            impl Drop for ResetGuard {
                fn drop(&mut self) {
                    ASYNC_REFRESH_IN_FLIGHT.store(false, Ordering::Release);
                }
            }
            let _guard = ResetGuard;
            let _ = refresh_status();
        });
    if spawned.is_err() {
        ASYNC_REFRESH_IN_FLIGHT.store(false, Ordering::Release);
    }
}

#[cfg(not(target_os = "macos"))]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn prewarm_status_async() {}

#[cfg(target_os = "macos")]
fn cached_availability_state(
    entry: Option<&(Instant, AppleSpeechStatus)>,
    ttl: Duration,
) -> Option<(bool, bool)> {
    entry.map(|(checked_at, status)| {
        (
            is_status_runtime_available(status),
            checked_at.elapsed() >= ttl,
        )
    })
}

/// 仅读取内存缓存判断可用性；缓存为空或超过 30 秒时在后台异步刷新，绝不阻塞调用线程。
#[cfg(target_os = "macos")]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn runtime_available_cached() -> bool {
    let state = match cache().lock() {
        Ok(guard) => cached_availability_state(guard.as_ref(), ASYNC_AVAILABLE_CACHE_TTL),
        Err(_) => return false,
    };
    match state {
        Some((available, needs_refresh)) => {
            if needs_refresh {
                prewarm_status_async();
            }
            available
        }
        None => {
            prewarm_status_async();
            false
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn runtime_available_cached() -> bool {
    false
}

/// 供关键业务路由判断可用性：缓存已热则 O(1) 返回（过期时后台异步刷新），
/// 冷缓存尚未就绪时同步探测一次并写缓存，避免空窗期误判或清空已选路由。
#[cfg(target_os = "macos")]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn runtime_available_or_probe() -> bool {
    let state = match cache().lock() {
        Ok(guard) => cached_availability_state(guard.as_ref(), ASYNC_AVAILABLE_CACHE_TTL),
        Err(_) => None,
    };
    match state {
        Some((available, needs_refresh)) => {
            if needs_refresh {
                prewarm_status_async();
            }
            available
        }
        None => is_status_runtime_available(&refresh_status()),
    }
}

#[cfg(not(target_os = "macos"))]
#[cfg_attr(not(sayit_sdk_host), allow(dead_code))]
pub fn runtime_available_or_probe() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub async fn prepare() -> Result<AppleSpeechStatus, String> {
    if uses_development_bundle() {
        let status = refresh_status();
        return status
            .available
            .then_some(status)
            .ok_or_else(|| "Apple 开发语音辅助进程不可用".to_string());
    }
    let child = tokio::process::Command::new(helper_path())
        .args(["--prepare", "--locale", ""])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("启动 macOS 语音资源准备失败：{error}"))?;
    let output = child
        .wait_with_output()
        .await
        .map_err(|error| format!("等待 macOS 语音资源准备失败：{error}"))?;
    let status = cache_status(parse_last_status(&output.stdout)?);
    if output.status.success() && status.available && status.installed {
        Ok(status)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = if !status.message.trim().is_empty() {
            status.message
        } else if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            "macOS 本地语音识别资源准备失败".to_string()
        };
        Err(message)
    }
}

#[cfg(not(target_os = "macos"))]
pub async fn prepare() -> Result<AppleSpeechStatus, String> {
    Err("Apple 系统本地识别仅支持 macOS".into())
}

#[cfg(target_os = "macos")]
pub(crate) fn command(sample_rate: u32) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(helper_path());
    command.args(["--locale", "", "--sample-rate", &sample_rate.to_string()]);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_payload_defaults_optional_fields() {
        let status: AppleSpeechStatus =
            serde_json::from_str(
                r#"{"available":true,"installed":true,"locale":"zh-CN","backend":"SFSpeechRecognizer","authorization":"notDetermined","identityValid":true,"bundleIdentifier":"com.henjicc.sayit","usageDescriptionPresent":true}"#,
            )
            .unwrap();
        assert!(status.available);
        assert!(status.installed);
        assert_eq!(status.locale, "zh-CN");
        assert_eq!(status.backend, "SFSpeechRecognizer");
        assert_eq!(status.authorization, "notDetermined");
        assert!(status.identity_valid);
        assert_eq!(status.bundle_identifier, "com.henjicc.sayit");
        assert!(status.usage_description_present);
    }

    #[cfg(all(target_os = "macos", debug_assertions))]
    #[test]
    fn development_bundle_path_points_to_src_tauri_binaries() {
        let path = development_bundle_path();
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("SayItAppleSpeech.app")
        );
        let binaries = path.parent().expect("binaries directory");
        assert_eq!(binaries.file_name().and_then(|n| n.to_str()), Some("binaries"));
        let tauri_root = binaries.parent().expect("src-tauri root");
        let canonical =
            std::fs::canonicalize(tauri_root).unwrap_or_else(|_| tauri_root.to_path_buf());
        assert_eq!(
            canonical.file_name().and_then(|n| n.to_str()),
            Some("src-tauri")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cached_availability_state_handles_cold_fresh_and_stale_entries() {
        let valid = AppleSpeechStatus {
            available: true,
            installed: true,
            backend: "SFSpeechRecognizer".into(),
            identity_valid: true,
            ..Default::default()
        };
        let invalid = AppleSpeechStatus::default();
        assert_eq!(
            cached_availability_state(None, ASYNC_AVAILABLE_CACHE_TTL),
            None
        );
        let fresh_valid = (Instant::now(), valid.clone());
        assert_eq!(
            cached_availability_state(Some(&fresh_valid), ASYNC_AVAILABLE_CACHE_TTL),
            Some((true, false))
        );
        let stale_valid = (
            Instant::now()
                .checked_sub(ASYNC_AVAILABLE_CACHE_TTL + Duration::from_secs(1))
                .unwrap(),
            valid,
        );
        assert_eq!(
            cached_availability_state(Some(&stale_valid), ASYNC_AVAILABLE_CACHE_TTL),
            Some((true, true))
        );
        let fresh_invalid = (Instant::now(), invalid);
        assert_eq!(
            cached_availability_state(Some(&fresh_invalid), ASYNC_AVAILABLE_CACHE_TTL),
            Some((false, false))
        );
    }
}
