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
    use crate::i18n::{current, tr3, Locale};
    let title = tr3("麦克风", "麥克風", "Microphone");
    match crate::desktop::list_audio_devices() {
        Ok(devices) if !devices.inputs.is_empty() => {
            let count = devices.inputs.len();
            let ready = match current() {
                Locale::En => format!("{count} input device(s) detected"),
                Locale::ZhHant => format!("偵測到 {count} 個輸入裝置"),
                Locale::ZhHans => format!("检测到 {count} 个输入设备"),
            };
            #[cfg(target_os = "macos")]
            {
                use crate::macos_native::MicrophoneAuthorization;
                // 没有授权时设备照样列得出来，录到的却全是静音。
                return match crate::macos_native::microphone_authorization() {
                    MicrophoneAuthorization::Allowed => check("microphone", "ready", title, ready, None),
                    // 用户此时无事可做，第一次用麦克风时系统会询问，不算待处理。
                    MicrophoneAuthorization::Undetermined => check(
                        "microphone",
                        "ready",
                        title,
                        match current() {
                            Locale::En => format!("{ready}; macOS will ask for permission on first use"),
                            Locale::ZhHant => format!("{ready}，首次使用時系統會詢問是否允許"),
                            Locale::ZhHans => format!("{ready}，第一次使用时系统会询问是否允许"),
                        },
                        None,
                    ),
                    MicrophoneAuthorization::Denied => check(
                        "microphone",
                        "blocked",
                        title,
                        tr3(
                            "麦克风权限已被拒绝，需要在系统设置里允许",
                            "麥克風權限已被拒絕，需要在系統設定中允許",
                            "Microphone access was denied; allow it in System Settings",
                        ),
                        Some("privacy:microphone"),
                    ),
                    MicrophoneAuthorization::Restricted => check(
                        "microphone",
                        "blocked",
                        title,
                        tr3(
                            "麦克风被这台电脑的管理策略禁用",
                            "麥克風受到這台電腦的管理原則限制",
                            "Microphone access is restricted by device policy",
                        ),
                        None,
                    ),
                };
            }
            #[cfg(windows)]
            if crate::desktop::microphone_privacy_denied() {
                return check(
                    "microphone",
                    "blocked",
                    title,
                    tr3(
                        "麦克风访问已在系统隐私设置里关闭，需要打开",
                        "麥克風存取已在系統隱私權設定中關閉，請重新開啟",
                        "Microphone access is turned off in Windows Privacy Settings",
                    ),
                    Some("privacy:microphone"),
                );
            }
            #[cfg(not(target_os = "macos"))]
            check("microphone", "ready", title, ready, None)
        }
        Ok(_) => check(
            "microphone",
            "blocked",
            title,
            tr3("没有检测到输入设备", "未偵測到輸入裝置", "No input devices detected"),
            Some("audio"),
        ),
        Err(error) => check("microphone", "blocked", title, error, Some("audio")),
    }
}

fn permission_check(app: &AppHandle) -> SetupCheckResult {
    use crate::i18n::tr3;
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
        let message = if permissions.accessibility {
            tr3("文字输入权限已授予", "文字輸入權限已授與", "Accessibility permission granted").to_string()
        } else if crate::macos_native::running_from_translocated_or_volume() {
            tr3(
                "当前从安装包或临时目录运行，请先将「说吧!」拖入「应用程序」文件夹后打开再授权",
                "目前從安裝檔或暫存目錄執行，請先將「說吧!」拖入「應用程式」資料夾後開啟再授權",
                "Running from a disk image or temporary folder; move SayIt to Applications before granting Accessibility",
            )
            .to_string()
        } else {
            tr3(
                "需要辅助功能权限，才能把识别文字输入其他软件",
                "需要輔助使用權限，才能將辨識文字輸入到其他應用程式",
                "Accessibility permission is required to type dictated text into other apps",
            )
            .to_string()
        };
        return check(
            "permissions",
            if ready { "ready" } else { "blocked" },
            tr3("文字输入权限", "文字輸入權限", "Text Input Permission"),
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
            tr3("系统权限", "系統權限", "System Permissions"),
            tr3(
                "Windows 基础语音输入无需额外辅助功能授权",
                "Windows 基礎語音輸入無需額外輔助使用授權",
                "Basic dictation on Windows requires no extra accessibility permission",
            ),
            None,
        )
    }
    #[cfg(target_os = "linux")]
    {
        let _ = app;
        check(
            "permissions",
            "ready",
            tr3("系统权限", "系統權限", "System Permissions"),
            tr3(
                "Linux 基础语音输入无需额外授权（X11 会话需允许合成键鼠事件）",
                "Linux 基礎語音輸入無需額外授權（X11 工作階段需允許合成鍵鼠事件）",
                "Basic dictation on Linux requires no extra permission (X11 sessions must allow synthetic input)",
            ),
            None,
        )
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = app;
        check(
            "permissions",
            "warning",
            tr3("系统权限", "系統權限", "System Permissions"),
            tr3("当前平台未纳入本阶段支持范围", "目前平台尚未納入支援範圍", "Current platform is not yet supported"),
            None,
        )
    }
}

/// macOS 上用截图读取当前软件上下文，需要屏幕录制权限。
#[cfg(target_os = "macos")]
fn screen_recording_check(_state: &RuntimeState) -> Option<SetupCheckResult> {
    use crate::i18n::tr3;
    let title = tr3("屏幕录制权限", "螢幕錄製權限", "Screen Recording Permission");
    Some(if crate::macos_native::context_ocr_permissions(false).screen_recording {
        check(
            "screenRecording",
            "ready",
            title,
            tr3(
                "截图读取软件上下文所需的权限已授予",
                "螢幕截圖讀取應用程式脈絡所需的權限已授與",
                "Screen recording permission for app context is granted",
            ),
            None,
        )
    } else {
        check(
            "screenRecording",
            "blocked",
            title,
            tr3(
                "截图读取软件上下文需要屏幕录制权限，允许后要重启说吧!才生效",
                "螢幕截圖讀取應用程式脈絡需要螢幕錄製權限，允許後需重新啟動說吧!才會生效",
                "Screen recording permission is required for screen context; restart SayIt after granting",
            ),
            Some("privacy:screen-recording"),
        )
    })
}

/// 已授予输入监控时始终返回就绪并补齐键盘监听；未授予时仅在绑定了 Caps Lock 时标为阻断。
#[cfg(target_os = "macos")]
fn input_monitoring_check() -> Option<SetupCheckResult> {
    use crate::i18n::tr3;
    let title = tr3("输入监控权限", "輸入監控權限", "Input Monitoring Permission");
    if crate::macos_native::input_monitoring_granted() {
        if let Err(error) = crate::hotkey::refresh_keyboard_tap() {
            eprintln!("[hotkey] 输入监控授权后刷新键盘监听失败：{error}");
        }
        return Some(check(
            "inputMonitoring",
            "ready",
            title,
            tr3(
                "Caps Lock 快捷键所需的权限已授予",
                "Caps Lock 快捷鍵所需的權限已授與",
                "Input monitoring permission for Caps Lock hotkey is granted",
            ),
            None,
        ));
    }
    if !crate::hotkey::has_caps_lock_binding() {
        return None;
    }
    Some(check(
        "inputMonitoring",
        "blocked",
        title,
        tr3(
            "没有输入监控权限时 Caps Lock 快捷键无法使用",
            "沒有輸入監控權限時無法使用 Caps Lock 快捷鍵",
            "Caps Lock hotkey requires Input Monitoring permission",
        ),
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
    let title = crate::i18n::tr3("识别能力", "語音辨識", "Speech Recognition");
    if configured > 0 {
        check(
            "provider",
            "ready",
            title,
            match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{configured} enabled speech service(s) or local engine(s) detected"),
                crate::i18n::Locale::ZhHant => format!("偵測到 {configured} 個已啟用的語音辨識服務或本機引擎"),
                crate::i18n::Locale::ZhHans => format!("检测到 {configured} 个已启用的语音识别服务或本地引擎"),
            },
            None,
        )
    } else if incomplete > 0 {
        check(
            "provider",
            "blocked",
            title,
            match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{incomplete} enabled service(s) found, but credentials are incomplete"),
                crate::i18n::Locale::ZhHant => format!("偵測到 {incomplete} 個已啟用服務，但驗證資訊尚未設定完成"),
                crate::i18n::Locale::ZhHans => format!("检测到 {incomplete} 个已启用服务，但认证信息尚未配置完整"),
            },
            Some("model"),
        )
    } else {
        check(
            "provider",
            "blocked",
            title,
            crate::i18n::tr3(
                "尚未启用语音识别服务或本地模型",
                "尚未啟用語音辨識服務或本機模型",
                "No speech recognition service or local model enabled",
            ),
            Some("model"),
        )
    }
}

fn shortcut_check(state: &RuntimeState) -> SetupCheckResult {
    use crate::i18n::{current, tr3, Locale};
    let title = tr3("主快捷键", "主快捷鍵", "Primary Shortcut");
    match state.dictation.lock() {
        Ok(settings) if !settings.key_code.trim().is_empty() => check(
            "shortcut",
            "ready",
            title,
            match current() {
                Locale::En => format!("Set to {}", settings.key_code),
                Locale::ZhHant => format!("已設定 {}", settings.key_code),
                Locale::ZhHans => format!("已设置 {}", settings.key_code),
            },
            None,
        ),
        Ok(_) => check(
            "shortcut",
            "blocked",
            title,
            tr3(
                "语音输入的主快捷键尚未设置",
                "語音輸入的主快捷鍵尚未設定",
                "Primary dictation shortcut is not set",
            ),
            Some("keys"),
        ),
        Err(_) => check(
            "shortcut",
            "blocked",
            title,
            tr3("读取快捷键配置失败", "讀取快捷鍵設定失敗", "Failed to read shortcut configuration"),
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

#[tauri::command(async)]
pub(crate) fn request_setup_permissions(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<SetupCheckResult, String> {
    #[cfg(target_os = "macos")]
    {
        if crate::macos_native::prepare_accessibility_permission(false).is_err() {
            // 先清理失效旧 TCC 记录并触发系统辅助功能注册，再打开辅助功能列表页并在旁侧显示可拖拽小窗。
            if let Err(error) = crate::commands::common::open_privacy_settings_inner(
                &app,
                "accessibility",
            ) {
                eprintln!("[setup] 打开辅助功能系统设置失败：{error}");
            }
        } else {
            crate::macos_native::hide_permission_drag_helper();
        }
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
    pub(crate) gpu_name: Option<String>,
    /// 显卡可用的内存。统一内存的 Mac 上是系统建议给显卡常驻的上限，不是独立显存。
    pub(crate) gpu_memory_mb: u64,
    /// 显卡现在还能用的内存（此刻的读数，随其他程序的占用变化）；读不到为 0。
    pub(crate) gpu_available_mb: u64,
    pub(crate) memory_mb: u64,
    /// 系统现在还能给新程序的内存（此刻的读数）；读不到为 0。
    pub(crate) memory_available_mb: u64,
    /// 显卡与处理器共用内存（Apple 芯片）。
    pub(crate) unified_memory: bool,
}

/// 包含「读不到（None）」与「真实剩余 0 MB（Some(0)）」区分的硬件探针结果，供弹性驻留托管做准确压力判定。
#[derive(Clone, Debug, Default)]
pub(crate) struct HardwareProbe {
    pub(crate) summary: HardwareSummary,
    pub(crate) gpu_available_mb: Option<u64>,
    pub(crate) memory_available_mb: Option<u64>,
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
fn hardware_probe() -> HardwareProbe {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut summary = HardwareSummary::default();
    let mut gpu_available_mb = None;
    let mut memory_available_mb = None;
    let mut memory = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
        summary.memory_mb = memory.ullTotalPhys / (1024 * 1024);
        let avail = memory.ullAvailPhys / (1024 * 1024);
        summary.memory_available_mb = avail;
        memory_available_mb = Some(avail);
    }
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return HardwareProbe {
            summary,
            gpu_available_mb,
            memory_available_mb,
        };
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
        gpu_available_mb = free_video_memory_mb(&adapter);
        summary.gpu_available_mb = gpu_available_mb.unwrap_or(0);
    }
    HardwareProbe {
        summary,
        gpu_available_mb,
        memory_available_mb,
    }
}

#[cfg(target_os = "macos")]
fn hardware_probe() -> HardwareProbe {
    let hardware = crate::macos_native::hardware();
    let gpu_avail = hardware
        .gpu_working_set_bytes
        .min(hardware.available_memory_bytes)
        / (1024 * 1024);
    let mem_avail = hardware.available_memory_bytes / (1024 * 1024);
    let summary = HardwareSummary {
        gpu_name: hardware.gpu_name,
        gpu_memory_mb: hardware.gpu_working_set_bytes / (1024 * 1024),
        // 统一内存里显卡与处理器抢同一份内存，显卡现在能用的受空闲内存限制。
        gpu_available_mb: gpu_avail,
        memory_mb: hardware.memory_bytes / (1024 * 1024),
        memory_available_mb: mem_avail,
        unified_memory: hardware.unified_memory,
    };
    HardwareProbe {
        gpu_available_mb: (hardware.gpu_working_set_bytes > 0).then_some(gpu_avail),
        memory_available_mb: (hardware.memory_bytes > 0).then_some(mem_avail),
        summary,
    }
}

#[cfg(target_os = "linux")]
fn hardware_probe() -> HardwareProbe {
    fn memory_kb(key: &str) -> Option<u64> {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(key)?;
            rest.trim().trim_end_matches("kB").trim().parse::<u64>().ok()
        })
    }
    let memory_mb = memory_kb("MemTotal:").unwrap_or(0).div_ceil(1024);
    let memory_available_mb = memory_kb("MemAvailable:").map(|kb| kb.div_ceil(1024));
    fn read_u64(path: std::path::PathBuf) -> Option<u64> {
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    }
    // 驱动未提供 nvidia-smi（AMD/Intel/ nouveau 等）时，从 DRM 设备表和 amdgpu 的显存读数兜底。
    fn drm_gpus(memory_mb: u64, memory_available_mb: u64) -> Vec<(String, u64, u64, bool)> {
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return Vec::new();
        };
        let mut gpus = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let file_name = file_name.to_string_lossy();
            let Some(suffix) = file_name.strip_prefix("card") else {
                continue;
            };
            if suffix.is_empty() || !suffix.chars().all(|ch| ch.is_ascii_digit()) {
                continue;
            }
            let device = entry.path().join("device");
            let Ok(vendor_raw) = std::fs::read_to_string(device.join("vendor")) else {
                continue;
            };
            let vendor = vendor_raw.trim().to_ascii_lowercase();
            let driver = std::fs::read_to_string(device.join("uevent"))
                .ok()
                .and_then(|text| {
                    text.lines().find_map(|line| {
                        line.strip_prefix("DRIVER=").map(str::trim).map(str::to_string)
                    })
                })
                .unwrap_or_default();
            let label = match vendor.as_str() {
                "0x10de" => "NVIDIA GPU",
                "0x1002" => "AMD Radeon",
                "0x8086" => "Intel Graphics",
                _ if !driver.is_empty() => "GPU",
                _ => continue,
            };
            let vram_total = read_u64(device.join("mem_info_vram_total"))
                .unwrap_or(0)
                .div_ceil(1024 * 1024);
            let vram_used = read_u64(device.join("mem_info_vram_used"))
                .unwrap_or(0)
                .div_ceil(1024 * 1024);
            let unified = match vendor.as_str() {
                "0x8086" => true,
                "0x1002" => vram_total == 0 || vram_total < 2048,
                _ => false,
            };
            let (memory, available) = if unified {
                let cap = memory_mb.saturating_mul(2) / 3;
                (cap, cap.min(memory_available_mb))
            } else {
                (vram_total, vram_total.saturating_sub(vram_used))
            };
            let name = if driver.is_empty() {
                label.to_string()
            } else {
                format!("{label} ({driver})")
            };
            gpus.push((name, memory, available, unified));
        }
        gpus.sort_by(|left, right| {
            left.3
                .cmp(&right.3)
                .then_with(|| right.1.cmp(&left.1))
        });
        gpus
    }
    let gpu = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            let text = String::from_utf8_lossy(&output.stdout);
            text.lines().find_map(|line| {
                let mut parts = line.split(',').map(str::trim);
                let name = parts.next()?.to_string();
                let total = parts.next()?.parse::<u64>().ok()?;
                let free = parts.next()?.parse::<u64>().ok()?;
                Some((name, total, free, false))
            })
        })
        .or_else(|| {
            drm_gpus(memory_mb, memory_available_mb.unwrap_or(0))
                .into_iter()
                .next()
        });
    let (gpu_name, gpu_memory_mb, gpu_available_mb, unified_memory, gpu_probe_available) = match gpu {
        Some((name, total, free, unified)) => (Some(name), total, free, unified, Some(free)),
        None => (None, 0, 0, false, None),
    };
    HardwareProbe {
        summary: HardwareSummary {
            gpu_name,
            gpu_memory_mb,
            gpu_available_mb,
            memory_mb,
            memory_available_mb: memory_available_mb.unwrap_or(0),
            unified_memory,
        },
        gpu_available_mb: gpu_probe_available,
        memory_available_mb,
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn hardware_probe() -> HardwareProbe {
    HardwareProbe::default()
}

pub(crate) fn probe_hardware() -> HardwareProbe {
    hardware_probe()
}

pub(crate) fn current_hardware_snapshot() -> HardwareSummary {
    hardware_probe().summary
}

#[tauri::command(async)]
pub(crate) fn detect_hardware() -> HardwareSummary {
    hardware_probe().summary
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
