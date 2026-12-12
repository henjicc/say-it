use crate::persistence::save_persisted_state_with_app_settings;
use crate::state::RuntimeState;
use serde::Serialize;
use tauri::{AppHandle, State};

pub(crate) const ONBOARDING_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SetupCheckResult {
    id: String,
    status: String,
    title: String,
    message: String,
    action: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SetupStatus {
    onboarding_version: u32,
    required_version: u32,
    complete: bool,
    checks: Vec<SetupCheckResult>,
}

fn check(
    id: &str,
    status: &str,
    title: &str,
    message: impl Into<String>,
    action: Option<&str>,
) -> SetupCheckResult {
    SetupCheckResult {
        id: id.into(),
        status: status.into(),
        title: title.into(),
        message: message.into(),
        action: action.map(str::to_string),
    }
}

fn microphone_check() -> SetupCheckResult {
    match crate::desktop::list_audio_devices() {
        Ok(devices) if !devices.inputs.is_empty() => {
            let ready = format!("检测到 {} 个输入设备", devices.inputs.len());
            #[cfg(target_os = "macos")]
            {
                use crate::macos_native::MicrophoneAuthorization;
                // 没有授权时设备照样列得出来，录到的却全是静音。
                return match crate::macos_native::microphone_authorization() {
                    MicrophoneAuthorization::Allowed => {
                        check("microphone", "ready", "麦克风", ready, None)
                    }
                    // 用户此时无事可做，第一次用麦克风时系统会询问，不算待处理。
                    MicrophoneAuthorization::Undetermined => check(
                        "microphone",
                        "ready",
                        "麦克风",
                        format!("{ready}，第一次使用时系统会询问是否允许"),
                        None,
                    ),
                    MicrophoneAuthorization::Denied => check(
                        "microphone",
                        "blocked",
                        "麦克风",
                        "麦克风权限已被拒绝，需要在系统设置里允许",
                        Some("privacy:microphone"),
                    ),
                    MicrophoneAuthorization::Restricted => check(
                        "microphone",
                        "blocked",
                        "麦克风",
                        "麦克风被这台电脑的管理策略禁用",
                        None,
                    ),
                };
            }
            #[cfg(windows)]
            if crate::desktop::microphone_privacy_denied() {
                return check(
                    "microphone",
                    "blocked",
                    "麦克风",
                    "麦克风访问已在系统隐私设置里关闭，需要打开",
                    Some("privacy:microphone"),
                );
            }
            #[cfg(not(target_os = "macos"))]
            check("microphone", "ready", "麦克风", ready, None)
        }
        Ok(_) => check(
            "microphone",
            "blocked",
            "麦克风",
            "没有检测到输入设备",
            Some("audio"),
        ),
        Err(error) => check("microphone", "blocked", "麦克风", error, Some("audio")),
    }
}

fn permission_check(app: &AppHandle) -> SetupCheckResult {
    #[cfg(target_os = "macos")]
    {
        let permissions = crate::macos_native::context_ocr_permissions(false);
        let ready = permissions.accessibility;
        // 启动时没有权限的话 Caps Lock / Fn 与鼠标手势监听没起来；用户授权后回到软件即补上，不必重启。
        if ready {
            if let Err(error) = crate::hotkey::refresh_keyboard_tap() {
                eprintln!("[hotkey] 授权后启动键盘监听失败：{error}");
            }
            crate::desktop::mouse_gesture::refresh_after_permission_change(app);
        }
        let message = match permissions.accessibility {
            true => "文字输入权限已授予".to_string(),
            false => "需要辅助功能权限，才能把识别文字输入其他软件".to_string(),
        };
        return check(
            "permissions",
            if ready { "ready" } else { "blocked" },
            "文字输入权限",
            message,
            (!ready).then_some("permissions"),
        );
    }
    #[cfg(windows)]
    {
        let _ = app;
        check(
            "permissions",
            "ready",
            "系统权限",
            "Windows 基础语音输入无需额外辅助功能授权",
            None,
        )
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = app;
        check(
            "permissions",
            "warning",
            "系统权限",
            "当前平台未纳入本阶段支持范围",
            None,
        )
    }
}

/// macOS 上用截图读取当前软件上下文，需要屏幕录制权限。
#[cfg(target_os = "macos")]
fn screen_recording_check(_state: &RuntimeState) -> Option<SetupCheckResult> {
    Some(if crate::macos_native::context_ocr_permissions(false).screen_recording {
        check("screenRecording", "ready", "屏幕录制权限", "截图读取软件上下文所需的权限已授予", None)
    } else {
        check(
            "screenRecording",
            "blocked",
            "屏幕录制权限",
            "截图读取软件上下文需要屏幕录制权限，允许后要重启说吧!才生效",
            Some("privacy:screen-recording"),
        )
    })
}

/// 已授予输入监控时始终返回就绪并补齐键盘监听；未授予时仅在绑定了 Caps Lock 时标为阻断。
#[cfg(target_os = "macos")]
fn input_monitoring_check() -> Option<SetupCheckResult> {
    if crate::macos_native::input_monitoring_granted() {
        if let Err(error) = crate::hotkey::refresh_keyboard_tap() {
            eprintln!("[hotkey] 输入监控授权后刷新键盘监听失败：{error}");
        }
        return Some(check(
            "inputMonitoring",
            "ready",
            "输入监控权限",
            "Caps Lock 快捷键所需的权限已授予",
            None,
        ));
    }
    if !crate::hotkey::has_caps_lock_binding() {
        return None;
    }
    Some(check(
        "inputMonitoring",
        "blocked",
        "输入监控权限",
        "没有输入监控权限时 Caps Lock 快捷键无法使用",
        Some("privacy:input-monitoring"),
    ))
}

fn provider_check(state: &RuntimeState) -> SetupCheckResult {
    let (configured, incomplete) = state
        .providers
        .lock()
        .ok()
        .map(|settings| {
            settings
                .profiles
                .iter()
                .filter(|profile| {
                    profile.enabled
                        && profile
                            .capabilities
                            .iter()
                            .any(|capability| capability == "asr")
                        && (profile.kind != crate::providers::apple_speech::PROVIDER_KIND
                            || crate::providers::apple_speech::runtime_available())
                })
                .fold((0usize, 0usize), |(ready, incomplete), profile| {
                    if profile.kind == crate::providers::apple_speech::PROVIDER_KIND {
                        let status = crate::providers::apple_speech::status();
                        return if status.available {
                            (ready + 1, incomplete)
                        } else {
                            (ready, incomplete + 1)
                        };
                    }
                    let requires_key = profile.auth_kind == "api-key";
                    let has_key =
                        crate::providers::credential_store::key_for_profile(profile, "apiKey")
                            .and_then(|key| state.credentials.get(&key))
                            .is_ok_and(|value| value.is_some_and(|value| !value.trim().is_empty()));
                    if !requires_key || has_key || profile.kind.starts_with("plugin:") {
                        (ready + 1, incomplete)
                    } else {
                        (ready, incomplete + 1)
                    }
                })
        })
        .unwrap_or_default();
    if configured > 0 {
        check(
            "provider",
            "ready",
            "识别能力",
            format!("检测到 {configured} 个已启用的语音识别服务或本地引擎"),
            None,
        )
    } else if incomplete > 0 {
        check(
            "provider",
            "blocked",
            "识别能力",
            format!("检测到 {incomplete} 个已启用服务，但认证信息尚未配置完整"),
            Some("model"),
        )
    } else {
        check(
            "provider",
            "blocked",
            "识别能力",
            "尚未启用语音识别服务或本地模型",
            Some("model"),
        )
    }
}

fn shortcut_check(state: &RuntimeState) -> SetupCheckResult {
    match state.dictation.lock() {
        Ok(settings) if !settings.key_code.trim().is_empty() => check(
            "shortcut",
            "ready",
            "主快捷键",
            format!("已设置 {}", settings.key_code),
            None,
        ),
        Ok(_) => check(
            "shortcut",
            "blocked",
            "主快捷键",
            "语音输入的主快捷键尚未设置",
            Some("keys"),
        ),
        Err(_) => check(
            "shortcut",
            "blocked",
            "主快捷键",
            "读取快捷键配置失败",
            Some("keys"),
        ),
    }
}

fn collect(app: &AppHandle, state: &RuntimeState) -> Vec<SetupCheckResult> {
    let mut checks = vec![microphone_check()];
    // Windows 基础听写没有需要用户处理的授权步骤，不在首次引导里展示一条
    // “已通过”的技术性权限检查。macOS 和尚未正式支持的平台仍保留检查。
    #[cfg(not(windows))]
    checks.push(permission_check(app));
    #[cfg(windows)]
    let _ = app;
    #[cfg(target_os = "macos")]
    checks.extend(screen_recording_check(state).into_iter().chain(input_monitoring_check()));
    checks.push(provider_check(state));
    checks.push(shortcut_check(state));
    checks
}

fn persist_result(
    app: &AppHandle,
    state: &State<'_, RuntimeState>,
    result: &SetupCheckResult,
) -> Result<(), String> {
    let checked_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let entry = serde_json::json!({
        "version": ONBOARDING_VERSION,
        "checkedAt": checked_at,
        "result": result,
    });
    let (previous, next) = {
        let mut settings = state.app_settings.lock().map_err(|_| "应用配置锁失败")?;
        let previous = settings.setup_results.clone();
        if !settings.setup_results.is_object() {
            settings.setup_results = serde_json::json!({});
        }
        settings.setup_results[&result.id] = entry;
        (previous, settings.clone())
    };
    if let Err(err) = save_persisted_state_with_app_settings(app, state, Some(&next)) {
        if let Ok(mut settings) = state.app_settings.lock() {
            settings.setup_results = previous;
        }
        return Err(err);
    }
    Ok(())
}

// Windows 上体检会同步查询 WASAPI 音频设备；放到异步命令线程避免阻塞主窗口 UI。
// macOS 上权限检查会刷新键盘监听，保留原有调用方式。
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn get_setup_status(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<SetupStatus, String> {
    let onboarding_version = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败")?
        .onboarding_version;
    let checks = collect(&app, &state);
    Ok(SetupStatus {
        onboarding_version,
        required_version: ONBOARDING_VERSION,
        complete: onboarding_version >= ONBOARDING_VERSION,
        checks,
    })
}

#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn run_setup_check(
    app: AppHandle,
    id: String,
    state: State<'_, RuntimeState>,
) -> Result<SetupCheckResult, String> {
    let result = match id.as_str() {
        "microphone" => Ok(microphone_check()),
        "permissions" => Ok(permission_check(&app)),
        #[cfg(target_os = "macos")]
        "screenRecording" => screen_recording_check(&state)
            .ok_or_else(|| "当前平台无需屏幕录制权限检查".to_string()),
        #[cfg(target_os = "macos")]
        "inputMonitoring" => input_monitoring_check()
            .ok_or_else(|| "当前平台无需输入监控权限检查".to_string()),
        "provider" => Ok(provider_check(&state)),
        "shortcut" => Ok(shortcut_check(&state)),
        _ => Err(format!("未知体检项目：{id}")),
    }?;
    persist_result(&app, &state, &result)?;
    Ok(result)
}

#[tauri::command]
pub(crate) fn request_setup_permissions(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<SetupCheckResult, String> {
    #[cfg(target_os = "macos")]
    {
        let _ = crate::macos_native::prepare_accessibility_permission(true);
    }
    let result = permission_check(&app);
    persist_result(&app, &state, &result)?;
    Ok(result)
}

/// 这台电脑跑本地模型的条件。界面据此提示某个本地模型合不合适，只是参考，不拦着用户用。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HardwareSummary {
    /// 独立显存最大的那块显卡；没有读到时为空。
    gpu_name: Option<String>,
    /// 显卡可用的内存。统一内存的 Mac 上是系统建议给显卡常驻的上限，不是独立显存。
    gpu_memory_mb: u64,
    /// 显卡现在还能用的内存（此刻的读数，随其他程序的占用变化）；读不到为 0。
    gpu_available_mb: u64,
    memory_mb: u64,
    /// 系统现在还能给新程序的内存（此刻的读数）；读不到为 0。
    memory_available_mb: u64,
    /// 显卡与处理器共用内存（Apple 芯片）。
    unified_memory: bool,
}

/// 显卡的本地显存现在还剩多少：系统给本进程的预算减去所有程序已占用的部分。
#[cfg(windows)]
fn free_video_memory_mb(adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1) -> Option<u64> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{
        IDXGIAdapter3, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
    };

    let adapter = adapter.cast::<IDXGIAdapter3>().ok()?;
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
    Some(info.Budget.saturating_sub(info.CurrentUsage) / (1024 * 1024))
}

#[cfg(windows)]
fn hardware_summary() -> HardwareSummary {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut summary = HardwareSummary::default();
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
        summary.memory_mb = memory.ullTotalPhys / (1024 * 1024);
        summary.memory_available_mb = memory.ullAvailPhys / (1024 * 1024);
    }
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return summary;
    };
    let adapters = (0..).map_while(|index| unsafe { factory.EnumAdapters1(index) }.ok());
    for (adapter, description) in adapters
        .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok().map(|description| (adapter, description)))
    {
        let dedicated_mb = description.DedicatedVideoMemory as u64 / (1024 * 1024);
        let software = description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        if software || dedicated_mb <= summary.gpu_memory_mb {
            continue;
        }
        let name = String::from_utf16_lossy(&description.Description);
        summary.gpu_name = Some(name.trim_end_matches(char::from(0)).trim().to_string());
        summary.gpu_memory_mb = dedicated_mb;
        summary.gpu_available_mb = free_video_memory_mb(&adapter).unwrap_or(0);
    }
    summary
}

#[cfg(target_os = "macos")]
fn hardware_summary() -> HardwareSummary {
    let hardware = crate::macos_native::hardware();
    HardwareSummary {
        gpu_name: hardware.gpu_name,
        gpu_memory_mb: hardware.gpu_working_set_bytes / (1024 * 1024),
        // 统一内存里显卡与处理器抢同一份内存，显卡现在能用的受空闲内存限制。
        gpu_available_mb: hardware
            .gpu_working_set_bytes
            .min(hardware.available_memory_bytes)
            / (1024 * 1024),
        memory_mb: hardware.memory_bytes / (1024 * 1024),
        memory_available_mb: hardware.available_memory_bytes / (1024 * 1024),
        unified_memory: hardware.unified_memory,
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn hardware_summary() -> HardwareSummary {
    HardwareSummary::default()
}

#[tauri::command(async)]
pub(crate) fn detect_hardware() -> HardwareSummary {
    hardware_summary()
}

#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn complete_onboarding(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<SetupStatus, String> {
    let checks = collect(&app, &state);
    let (previous_version, previous_results, next) = {
        let mut settings = state.app_settings.lock().map_err(|_| "应用配置锁失败")?;
        let previous_version = settings.onboarding_version;
        let previous_results = settings.setup_results.clone();
        settings.onboarding_version = ONBOARDING_VERSION;
        if !settings.setup_results.is_object() {
            settings.setup_results = serde_json::json!({});
        }
        for result in &checks {
            settings.setup_results[&result.id] = serde_json::json!({
                "version": ONBOARDING_VERSION,
                "result": result,
            });
        }
        (previous_version, previous_results, settings.clone())
    };
    if let Err(err) = save_persisted_state_with_app_settings(&app, &state, Some(&next)) {
        if let Ok(mut settings) = state.app_settings.lock() {
            settings.onboarding_version = previous_version;
            settings.setup_results = previous_results;
        }
        return Err(err);
    }
    Ok(SetupStatus {
        onboarding_version: next.onboarding_version,
        required_version: ONBOARDING_VERSION,
        complete: next.onboarding_version >= ONBOARDING_VERSION,
        checks,
    })
}
