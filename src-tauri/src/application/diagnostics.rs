use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::Sha256;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;
use zip::write::SimpleFileOptions;

const NORMAL_RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const CONTENT_RETENTION: Duration = Duration::from_secs(24 * 60 * 60);
const NORMAL_MAX_BYTES: u64 = 50 * 1024 * 1024;
const CONTENT_MAX_BYTES: u64 = 10 * 1024 * 1024;
const NORMAL_SEGMENT_BYTES: u64 = 5 * 1024 * 1024;
const CONTENT_SEGMENT_BYTES: u64 = 2 * 1024 * 1024;
const CONTENT_ENABLE_SECONDS: u64 = 30 * 60;

pub(crate) const DICTATION_REQUEST_FAILED: &str = "dictation.requestFailed";

static LOGGER: OnceLock<DiagnosticLogger> = OnceLock::new();
static VERBOSE: AtomicBool = AtomicBool::new(false);
static DEVELOPER_MODE: AtomicBool = AtomicBool::new(false);

struct RollingFile {
    day: String,
    segment: u32,
    size: u64,
    file: Option<File>,
    prefix: &'static str,
}

impl RollingFile {
    fn new(prefix: &'static str) -> Self {
        Self {
            day: String::new(),
            segment: 0,
            size: 0,
            file: None,
            prefix,
        }
    }

    fn write(&mut self, directory: &Path, line: &[u8]) -> Result<(), String> {
        let day = date_key(now_seconds());
        if self.day != day || self.file.is_none() {
            self.file.take();
            self.day = day;
            self.segment = latest_segment(directory, self.prefix, &self.day);
            self.open(directory)?;
        }
        let incoming = line.len().saturating_add(1) as u64;
        let segment_limit = if self.prefix == "say-it-content" {
            CONTENT_SEGMENT_BYTES
        } else {
            NORMAL_SEGMENT_BYTES
        };
        if self.size > 0 && self.size.saturating_add(incoming) > segment_limit {
            self.file.take();
            self.segment = self.segment.saturating_add(1);
            self.open(directory)?;
        }
        let file = self.file.as_mut().ok_or("诊断日志尚未打开")?;
        file.write_all(line)
            .and_then(|_| file.write_all(b"\n"))
            .map_err(|error| format!("写入诊断日志失败：{error}"))?;
        self.size = self.size.saturating_add(incoming);
        Ok(())
    }

    fn open(&mut self, directory: &Path) -> Result<(), String> {
        if self.prefix == "say-it-content" {
            cleanup_files(
                directory,
                "say-it-content-",
                None,
                CONTENT_RETENTION,
                CONTENT_MAX_BYTES.saturating_sub(CONTENT_SEGMENT_BYTES),
            )?;
        } else {
            cleanup_files(
                directory,
                "say-it-",
                Some("say-it-content-"),
                NORMAL_RETENTION,
                NORMAL_MAX_BYTES.saturating_sub(NORMAL_SEGMENT_BYTES),
            )?;
        }
        let path = directory.join(format!(
            "{}-{}-{:03}.jsonl",
            self.prefix, self.day, self.segment
        ));
        let file = open_private_append(&path)?;
        self.size = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        self.file = Some(file);
        Ok(())
    }

    fn close(&mut self) {
        self.file.take();
        self.day.clear();
        self.segment = 0;
        self.size = 0;
    }
}

enum LogCommand {
    Normal(Vec<u8>),
    Content(Vec<u8>),
    CloseContent,
    Flush(mpsc::Sender<()>),
    Clear(mpsc::Sender<Result<(), String>>),
}

struct DiagnosticLogger {
    directory: PathBuf,
    version: String,
    fingerprint_key: [u8; 32],
    sender: mpsc::Sender<LogCommand>,
    content_deadline: AtomicU64,
    content_generation: AtomicU64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiagnosticStatus {
    pub(crate) directory: String,
    pub(crate) verbose_logging: bool,
    pub(crate) content_logging_enabled: bool,
    pub(crate) content_logging_remaining_seconds: u64,
}

pub(crate) fn initialize(app: &AppHandle) -> Result<(), String> {
    let directory = app
        .path()
        .app_log_dir()
        .map_err(|error| format!("定位应用日志目录失败：{error}"))?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("创建应用日志目录失败：{error}"))?;
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    cleanup_files(
        &directory,
        "say-it-",
        Some("say-it-content-"),
        NORMAL_RETENTION,
        NORMAL_MAX_BYTES,
    )?;
    cleanup_files(
        &directory,
        "say-it-content-",
        None,
        CONTENT_RETENTION,
        CONTENT_MAX_BYTES,
    )?;
    let (sender, receiver) = mpsc::channel();
    let worker_directory = directory.clone();
    std::thread::Builder::new()
        .name("sayit-diagnostics".into())
        .spawn(move || run_writer(worker_directory, receiver))
        .map_err(|error| format!("启动诊断日志写入器失败：{error}"))?;
    let logger = DiagnosticLogger {
        directory,
        version: app.package_info().version.to_string(),
        fingerprint_key: key,
        sender,
        content_deadline: AtomicU64::new(0),
        content_generation: AtomicU64::new(0),
    };
    let _ = LOGGER.set(logger);
    event(
        "info",
        "diagnostics.initialized",
        json!({"platform": std::env::consts::OS}),
    );
    Ok(())
}

pub(crate) fn set_verbose(enabled: bool) {
    VERBOSE.store(enabled, Ordering::Relaxed);
    event(
        "info",
        "diagnostics.verboseChanged",
        json!({"enabled":enabled}),
    );
}

pub(crate) fn verbose_enabled() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// 开发者模式：开发追踪、听写录音和本机开发者接口只在开启时工作。开发构建始终开启，
/// 发布构建由用户在「关于」里连点图标打开（`diagnosticsPrefs.developerMode`）。
pub(crate) fn developer_mode_requested(prefs: &Value) -> bool {
    cfg!(debug_assertions) || prefs.get("developerMode").and_then(Value::as_bool) == Some(true)
}

/// 按设置打开或关闭开发者模式。打开前先准备好追踪目录和接口：开关一开就会有调用方写记录。
pub(crate) fn apply_developer_mode(app: &AppHandle, prefs: &Value) -> Result<(), String> {
    let enabled = developer_mode_requested(prefs);
    if enabled {
        super::dev_trace::initialize(app)?;
    }
    set_developer_mode(enabled);
    Ok(())
}

/// 打开前须已 `dev_trace::initialize`。关闭时先关开关再丢弃未收尾的记录，
/// 这之间开始的听写不会再建出没人收尾的新记录。
pub(crate) fn set_developer_mode(enabled: bool) {
    DEVELOPER_MODE.store(enabled, Ordering::Relaxed);
    if !enabled {
        super::dev_trace::discard_active();
    }
}

pub(crate) fn developer_mode() -> bool {
    DEVELOPER_MODE.load(Ordering::Relaxed)
}

/// 开发者命令与接口的入口校验。
pub(crate) fn require_developer_mode() -> Result<(), String> {
    if developer_mode() {
        Ok(())
    } else {
        Err("开发者模式未开启".into())
    }
}

pub(crate) fn fingerprint(text: &str) -> String {
    let Some(logger) = LOGGER.get() else {
        return String::new();
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&logger.fingerprint_key) else {
        return String::new();
    };
    mac.update(text.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 界面帧或波形数据的间隔超过它算一次卡顿（`overlay.frameStall` / `dictation.audioStall`）。
pub(crate) const STALL_SECONDS: f32 = 0.2;

pub(crate) fn event(level: &str, name: &str, metadata: Value) {
    if developer_mode() {
        super::dev_trace::on_event(name, &metadata);
    }
    if level == "debug" && !verbose_enabled() {
        return;
    }
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let record = json!({
        "timestampMs": now_millis(),
        "level": level,
        "event": name,
        "version": logger.version,
        "platform": std::env::consts::OS,
        "metadata": sanitize(metadata),
    });
    let Ok(line) = serde_json::to_vec(&record) else {
        return;
    };
    let _ = logger.sender.send(LogCommand::Normal(line));
}

pub(crate) fn content_event(name: &str, content: Value) {
    if developer_mode() {
        super::dev_trace::on_content(name, &content);
    }
    let Some(logger) = LOGGER.get() else {
        return;
    };
    if !content_enabled(logger) {
        return;
    }
    let record = json!({
        "timestampMs": now_millis(),
        "level": "content",
        "event": name,
        "platform": std::env::consts::OS,
        "warning": "containsUserText",
        "content": content,
    });
    let Ok(line) = serde_json::to_vec(&record) else {
        return;
    };
    let _ = logger.sender.send(LogCommand::Content(line));
}

pub(crate) fn legacy_debug_log(component: &str, message: &str) {
    event(
        "debug",
        "legacy.debug",
        json!({
            "component":component,
            "detailChars":message.chars().count(),
            "detailFingerprint":fingerprint(message),
        }),
    );
    content_event(
        "legacy.debug",
        json!({"component":component,"message":message}),
    );
}

#[tauri::command(async)]
pub(crate) fn get_diagnostic_status() -> Result<DiagnosticStatus, String> {
    status()
}

#[tauri::command]
pub(crate) fn set_content_diagnostics(enabled: bool) -> Result<DiagnosticStatus, String> {
    let logger = LOGGER.get().ok_or("诊断日志尚未初始化")?;
    let generation = logger.content_generation.fetch_add(1, Ordering::AcqRel) + 1;
    if enabled {
        logger.content_deadline.store(
            now_seconds().saturating_add(CONTENT_ENABLE_SECONDS),
            Ordering::Release,
        );
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(CONTENT_ENABLE_SECONDS)).await;
            if let Some(logger) = LOGGER.get() {
                if logger.content_generation.load(Ordering::Acquire) == generation {
                    logger.content_deadline.store(0, Ordering::Release);
                    let _ = logger.sender.send(LogCommand::CloseContent);
                    event("info", "diagnostics.contentExpired", json!({}));
                }
            }
        });
    } else {
        logger.content_deadline.store(0, Ordering::Release);
        let _ = logger.sender.send(LogCommand::CloseContent);
    }
    event(
        "info",
        "diagnostics.contentChanged",
        json!({"enabled":enabled}),
    );
    status()
}

#[tauri::command]
pub(crate) fn clear_diagnostic_logs() -> Result<(), String> {
    let logger = LOGGER.get().ok_or("诊断日志尚未初始化")?;
    let (sender, receiver) = mpsc::channel();
    logger
        .sender
        .send(LogCommand::Clear(sender))
        .map_err(|_| "诊断日志写入器已停止")?;
    receiver.recv().map_err(|_| "诊断日志写入器未响应")??;
    event("info", "diagnostics.cleared", json!({}));
    Ok(())
}

#[tauri::command]
pub(crate) fn open_diagnostic_directory(app: AppHandle) -> Result<(), String> {
    let logger = LOGGER.get().ok_or("诊断日志尚未初始化")?;
    flush(logger)?;
    app.opener()
        .open_path(
            logger.directory.to_string_lossy().into_owned(),
            None::<&str>,
        )
        .map_err(|error| format!("打开日志目录失败：{error}"))
}

/// 脱敏日志或错误文本中的本机用户目录、自定义数据目录及常见 `Users/<name>` 路径段。
pub(crate) fn redact_paths(text: &str) -> String {
    let mut out = text.to_string();
    // 先脱敏当前进程环境中的敏感目录前缀（含自定义数据目录与用户主目录，支持大小写不敏感）。
    let mut prefixes: Vec<(String, &'static str)> = Vec::new();
    if let Some(root) = crate::application::data_root::current_data_root() {
        let s = root.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
        if s.len() >= 4 {
            prefixes.push((s, "<data_root>"));
        }
    }
    for env_key in ["USERPROFILE", "HOME"] {
        if let Ok(val) = std::env::var(env_key) {
            let s = val.trim_end_matches(['\\', '/']).to_string();
            if s.len() >= 4 {
                prefixes.push((s, "<home>"));
            }
        }
    }
    // 较长前缀优先匹配，防止 <home> 先截断位于用户目录下的 <data_root>。
    prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    for (prefix, replacement) in prefixes {
        out = replace_path_prefix(&out, &prefix, replacement);
        if prefix.contains('\\') {
            let escaped = prefix.replace('\\', "\\\\");
            out = replace_path_prefix(&out, &escaped, replacement);
        }
        let alt = if prefix.contains('\\') {
            prefix.replace('\\', "/")
        } else {
            prefix.replace('/', "\\")
        };
        if alt != prefix {
            out = replace_path_prefix(&out, &alt, replacement);
        }
    }
    // 再兜底脱敏通用用户目录段（大小写不敏感，覆盖 JSON/Debug 双反斜杠转义路径且不在含空格用户名处提前截断）。
    for marker in ["\\\\users\\\\", "\\users\\", "/users/", "/home/"] {
        let mut cursor = 0;
        while cursor < out.len() {
            let lower = out[cursor..].to_ascii_lowercase();
            let Some(pos) = lower.find(marker) else {
                break;
            };
            let name_start = cursor + pos + marker.len();
            let rest = &out[name_start..];
            let name_len = rest
                .find(|c: char| matches!(c, '\\' | '/' | '"' | '\'' | '\r' | '\n' | ';' | ',' | ')' | ']'))
                .unwrap_or(rest.len());
            if name_len > 0 && &rest[..name_len] != "<user>" {
                out.replace_range(name_start..name_start + name_len, "<user>");
                cursor = name_start + "<user>".len();
            } else {
                cursor = name_start + name_len;
            }
        }
    }
    out
}

fn replace_path_prefix(text: &str, prefix: &str, replacement: &str) -> String {
    if prefix.is_empty() {
        return text.to_string();
    }
    let needle = prefix.to_ascii_lowercase();
    let mut out = text.to_string();
    let mut cursor = 0;
    while cursor < out.len() {
        let lower = out[cursor..].to_ascii_lowercase();
        let Some(pos) = lower.find(&needle) else {
            break;
        };
        let start = cursor + pos;
        let end = start + prefix.len();
        out.replace_range(start..end, replacement);
        cursor = start + replacement.len();
    }
    out
}

fn diagnostic_configuration(app: &AppHandle) -> Value {
    let state = app.state::<crate::state::RuntimeState>();
    let settings = state
        .app_settings
        .lock()
        .map(|s| s.clone())
        .ok();
    let providers = state.providers.lock().map(|p| p.clone()).ok();
    let local_models = match (state.plugin_registry.lock().ok(), providers.as_ref()) {
        (Some(registry), Some(providers)) => registry
            .snapshot_with_provider_settings(Some(providers))
            .plugins
            .into_iter()
            .filter_map(|plugin| {
                let pack = plugin.model_pack?;
                let mode = if !plugin.enabled {
                    "off"
                } else if pack.keep_loaded {
                    "pinned"
                } else {
                    "on_demand"
                };
                Some(json!({
                    "pluginId": plugin.id,
                    "engine": pack.engine,
                    "mode": mode,
                    "packState": pack.state,
                    "residencyState": pack.residency.as_ref().map(|r| r.state.as_str()).unwrap_or("none"),
                    "autoActive": super::model_residency::is_auto_active(&plugin.id),
                }))
            })
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let Some(settings) = settings else {
        return json!({"unavailable": true});
    };
    let dictation = &settings.dictation_prefs;
    let smart_enabled = dictation
        .get("smartProcessingEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let requested_smart = dictation
        .get("smartLlmProviderId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let resolved_smart = providers
        .as_ref()
        .map(|p| super::smart_text::resolve_llm_provider_id(p, requested_smart))
        .unwrap_or_else(|| requested_smart.to_string());
    json!({
        "historyEnabled": settings.history_prefs.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        "finalDraftObservationEnabled": settings.history_prefs.get("finalDraftObservationEnabled").and_then(Value::as_bool).unwrap_or(false),
        "correctionLearningEnabled": settings.history_prefs.get("correctionLearningEnabled").and_then(Value::as_bool).unwrap_or(false),
        "cloudLearningContextEnabled": settings.history_prefs.get("cloudLearningContextEnabled").and_then(Value::as_bool).unwrap_or(false),
        "learningMemoryRetentionDays": settings.history_prefs.get("learningMemoryRetentionDays").and_then(Value::as_u64).unwrap_or(180),
        "historyRetentionDays": settings.history_prefs.get("retentionDays").and_then(Value::as_u64).unwrap_or(30),
        "smartInputRecordingEnabled": settings.history_prefs.get("smartInputRecordingEnabled").and_then(Value::as_bool).unwrap_or(false),
        "verboseLogging": settings.diagnostics_prefs.get("verboseLogging").and_then(Value::as_bool).unwrap_or(false),
        "dictationAsrModel": dictation.get("asrModel").and_then(Value::as_str).unwrap_or(""),
        "smartProcessingEnabled": smart_enabled,
        "smartLlmProviderId": resolved_smart,
        "localModels": local_models,
        "autoResidency": super::model_residency::diagnostic_summary(),
    })
}

/// 生成不含隐私的可复制 Markdown 诊断摘要，方便用户直接粘贴至 GitHub Issues 或邮件反馈。
#[tauri::command(async)]
pub(crate) fn get_diagnostic_summary(app: AppHandle) -> Result<String, String> {
    let version = app.package_info().version.to_string();
    let hw = super::setup::current_hardware_snapshot();
    let config = diagnostic_configuration(&app);
    let llm_metrics = crate::providers::local_llm::diagnostic_metrics();

    let mut lines = Vec::new();
    lines.push("### SayIt 诊断摘要".to_string());
    lines.push(format!(
        "- **版本 / 系统**：v{version} (`{}` / `{}`)",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let gpu_desc = match (&hw.gpu_name, hw.gpu_memory_mb) {
        (Some(name), total) if total > 0 => {
            if hw.unified_memory {
                format!("{name}（统一内存显卡上限 {total} MB，当前可用 {} MB）", hw.gpu_available_mb)
            } else {
                format!("{name}（显存 {total} MB，当前可用 {} MB）", hw.gpu_available_mb)
            }
        }
        (Some(name), _) => name.clone(),
        _ => "未检测到独立显卡".to_string(),
    };
    lines.push(format!(
        "- **硬件**：{gpu_desc}｜内存 {} MB（当前可用 {} MB）",
        hw.memory_mb, hw.memory_available_mb
    ));
    let asr = config["dictationAsrModel"].as_str().unwrap_or("");
    let smart_on = config["smartProcessingEnabled"].as_bool().unwrap_or(false);
    let smart_provider = config["smartLlmProviderId"].as_str().unwrap_or("");
    lines.push(format!(
        "- **听写配置**：识别模型 `{}`｜智能润色 `{}`{}",
        if asr.is_empty() { "未配置" } else { asr },
        if smart_on { "已开启" } else { "已关闭" },
        if smart_on && !smart_provider.is_empty() {
            format!("（`{smart_provider}`）")
        } else {
            String::new()
        }
    ));

    if let Some(models) = config["localModels"].as_array() {
        let active_models: Vec<&Value> = models
            .iter()
            .filter(|m| m["mode"].as_str() != Some("off"))
            .collect();
        if !active_models.is_empty() {
            lines.push("- **本地模型状态**：".to_string());
            for m in active_models {
                let id = m["pluginId"].as_str().unwrap_or("-");
                let mode = match m["mode"].as_str() {
                    Some("pinned") => "常驻",
                    Some("on_demand") => "按需",
                    _ => "停用",
                };
                let state = m["residencyState"].as_str().unwrap_or("unloaded");
                let pack_state = m["packState"].as_str().unwrap_or("-");
                let state_note = match (mode, state) {
                    ("按需", "loaded") if m["autoActive"].as_bool() == Some(true) => "自动待命/loaded",
                    (_, "yielded") => "已暂让显存/yielded",
                    _ => state,
                };
                lines.push(format!("  - `{id}`：{mode}（{state_note}，文件：{pack_state}）"));
            }
        }
    }

    if let Some(load) = llm_metrics.get("lastLoad").filter(|v| !v.is_null()) {
        let id = load["pluginId"].as_str().unwrap_or("-");
        let on_gpu = load["gpu"].as_bool().unwrap_or(false);
        let device = load["gpuDevice"].as_str().unwrap_or(if on_gpu { "GPU" } else { "CPU" });
        let load_ms = load["loadMs"].as_u64().unwrap_or(0);
        let total = load["gpuTotalMb"].as_u64().unwrap_or(0);
        let free = load["gpuFreeMb"].as_u64().unwrap_or(0);
        let mem_note = if total > 0 {
            format!("，加载后显存余量 {free}/{total} MB")
        } else {
            String::new()
        };
        lines.push(format!(
            "- **本地润色最近加载**：`{id}`｜设备 `{device}`（GPU={on_gpu}{mem_note}）｜加载耗时 {load_ms} ms"
        ));
    }

    if let Some(runs) = llm_metrics.get("recentRuns").and_then(Value::as_array) {
        if !runs.is_empty() {
            let count = runs.len();
            let avg_gen: f64 = runs.iter().filter_map(|r| r["generateMs"].as_f64()).sum::<f64>() / count as f64;
            let avg_tps_vals: Vec<f64> = runs.iter().filter_map(|r| r["tokensPerSec"].as_f64()).collect();
            let tps_note = if avg_tps_vals.is_empty() {
                String::new()
            } else {
                let avg_tps = avg_tps_vals.iter().sum::<f64>() / avg_tps_vals.len() as f64;
                format!("（约 {avg_tps:.1} tok/s）")
            };
            let latest = runs.last().unwrap();
            lines.push(format!(
                "- **本地润色近期推理**（最近 {count} 次）：平均生成 {:.0} ms{tps_note}；最近一次 prompt {} ms（评估 {}/{} tokens）+ generate {} ms（{} tokens / {} 次前向）",
                avg_gen,
                latest["promptMs"].as_f64().unwrap_or(0.0).round(),
                latest["promptEvaluated"].as_u64().unwrap_or(0),
                latest["promptTokens"].as_u64().unwrap_or(0),
                latest["generateMs"].as_f64().unwrap_or(0.0).round(),
                latest["outputTokens"].as_u64().unwrap_or(0),
                latest["forwardPasses"].as_u64().unwrap_or(0),
            ));
        }
    }

    lines.push("> 以上摘要仅包含软硬件配置与纯数字性能数据，不含任何用户输入内容、热词、屏幕文字、密钥或本机用户名路径。".to_string());
    Ok(lines.join("\n"))
}

#[tauri::command(async)]
pub(crate) fn export_diagnostic_bundle(
    app: AppHandle,
    destination: String,
    include_content: bool,
) -> Result<(), String> {
    let logger = LOGGER.get().ok_or("诊断日志尚未初始化")?;
    let destination = PathBuf::from(destination.trim());
    if !destination.is_absolute() {
        return Err("诊断包保存路径必须是绝对路径".into());
    }
    if !destination
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return Err("诊断包仅支持保存为 .zip 文件".into());
    }
    let dest_canonical = crate::application::data_root::resolve_canonical_prefix(&destination)
        .unwrap_or_else(|| destination.clone());
    for restricted in [
        crate::application::data_root::data_root(&app).ok(),
        app.path().app_local_data_dir().ok(),
        app.path().app_log_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        let canonical_restricted =
            crate::application::data_root::resolve_canonical_prefix(&restricted)
                .unwrap_or(restricted);
        if dest_canonical.starts_with(&canonical_restricted) {
            return Err("诊断包不能导出到应用内部数据或日志目录".into());
        }
    }
    let file = File::create(&destination).map_err(|error| format!("创建诊断包失败：{error}"))?;
    let _ = flush(logger);
    let mut archive = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    archive
        .start_file("summary.json", options)
        .map_err(|error| format!("创建诊断摘要失败：{error}"))?;
    let summary = json!({
        "version": app.package_info().version.to_string(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "contentIncluded": include_content,
        "exportedAtMs": now_millis(),
        "hardware": super::setup::current_hardware_snapshot(),
        "localLlmMetrics": crate::providers::local_llm::diagnostic_metrics(),
    });
    archive
        .write_all(
            serde_json::to_string_pretty(&summary)
                .unwrap_or_default()
                .as_bytes(),
        )
        .map_err(|error| format!("写入诊断摘要失败：{error}"))?;
    archive
        .start_file("configuration.json", options)
        .map_err(|error| format!("创建配置投影失败：{error}"))?;
    let configuration = diagnostic_configuration(&app);
    archive
        .write_all(
            serde_json::to_string_pretty(&configuration)
                .unwrap_or_default()
                .as_bytes(),
        )
        .map_err(|error| format!("写入配置投影失败：{error}"))?;
    for entry in std::fs::read_dir(&logger.directory)
        .map_err(|error| format!("读取日志目录失败：{error}"))?
    {
        let entry = entry.map_err(|error| format!("读取日志文件失败：{error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_normal = name.starts_with("say-it-")
            && !name.starts_with("say-it-content-")
            && name.ends_with(".jsonl");
        let is_content =
            include_content && name.starts_with("say-it-content-") && name.ends_with(".jsonl");
        let is_stack_overflow = name == "say-it-stack-overflow.log";
        if !is_normal && !is_content && !is_stack_overflow {
            continue;
        }
        let mut source =
            File::open(entry.path()).map_err(|error| format!("打开待导出日志失败：{error}"))?;
        archive
            .start_file(format!("logs/{name}"), options)
            .map_err(|error| format!("创建诊断包日志条目失败：{error}"))?;
        std::io::copy(&mut source, &mut archive)
            .map_err(|error| format!("导出日志失败：{error}"))?;
    }
    archive
        .finish()
        .map_err(|error| format!("完成诊断包失败：{error}"))?;
    Ok(())
}

fn status() -> Result<DiagnosticStatus, String> {
    let logger = LOGGER.get().ok_or("诊断日志尚未初始化")?;
    let now = now_seconds();
    let deadline = logger.content_deadline.load(Ordering::Acquire);
    Ok(DiagnosticStatus {
        directory: logger.directory.display().to_string(),
        verbose_logging: verbose_enabled(),
        content_logging_enabled: deadline > now,
        content_logging_remaining_seconds: deadline.saturating_sub(now),
    })
}

fn content_enabled(logger: &DiagnosticLogger) -> bool {
    logger.content_deadline.load(Ordering::Acquire) > now_seconds()
}

fn flush(logger: &DiagnosticLogger) -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    logger
        .sender
        .send(LogCommand::Flush(sender))
        .map_err(|_| "诊断日志写入器已停止")?;
    receiver
        .recv()
        .map_err(|_| "诊断日志写入器未响应".to_string())
}

fn run_writer(directory: PathBuf, receiver: mpsc::Receiver<LogCommand>) {
    let mut normal = RollingFile::new("say-it");
    let mut content = RollingFile::new("say-it-content");
    while let Ok(command) = receiver.recv() {
        match command {
            LogCommand::Normal(line) => {
                let _ = normal.write(&directory, &line);
            }
            LogCommand::Content(line) => {
                let _ = content.write(&directory, &line);
            }
            LogCommand::CloseContent => content.close(),
            LogCommand::Flush(response) => {
                if let Some(file) = normal.file.as_mut() {
                    let _ = file.flush();
                }
                if let Some(file) = content.file.as_mut() {
                    let _ = file.flush();
                }
                let _ = response.send(());
            }
            LogCommand::Clear(response) => {
                normal.close();
                content.close();
                let result = clear_files(&directory);
                let _ = response.send(result);
            }
        }
    }
}

fn clear_files(directory: &Path) -> Result<(), String> {
    for entry in
        std::fs::read_dir(directory).map_err(|error| format!("读取日志目录失败：{error}"))?
    {
        let entry = entry.map_err(|error| format!("读取日志文件失败：{error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("say-it-") && name.ends_with(".jsonl") {
            std::fs::remove_file(entry.path()).map_err(|error| format!("删除日志失败：{error}"))?;
        }
    }
    Ok(())
}

fn latest_segment(directory: &Path, prefix: &str, day: &str) -> u32 {
    let stem = format!("{prefix}-{day}-");
    std::fs::read_dir(directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&stem)
                .and_then(|suffix| suffix.strip_suffix(".jsonl"))
                .and_then(|segment| segment.parse::<u32>().ok())
        })
        .max()
        .unwrap_or(0)
}

fn open_private_append(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|error| format!("打开诊断日志失败：{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("设置诊断日志权限失败：{error}"))?;
    }
    Ok(file)
}

fn sanitize(value: Value) -> Value {
    match value {
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| {
                    let normalized = key.to_ascii_lowercase();
                    let allowed_summary = normalized.ends_with("chars")
                        || normalized.ends_with("bytes")
                        || normalized.contains("fingerprint")
                        || (!value.is_string()
                            && (normalized.ends_with("tokens")
                                || normalized.ends_with("ms")
                                || normalized.ends_with("evaluated")));
                    let sensitive = !allowed_summary
                        && (matches!(normalized.as_str(), "message" | "detail" | "error")
                            || [
                                "text",
                                "prompt",
                                "secret",
                                "token",
                                "apikey",
                                "api_key",
                                "clipboard",
                                "windowtitle",
                                "window_title",
                            ]
                            .iter()
                            .any(|needle| normalized.contains(needle)));
                    (
                        key,
                        if sensitive {
                            Value::String("[redacted]".into())
                        } else {
                            sanitize(value)
                        },
                    )
                })
                .collect::<Map<_, _>>(),
        ),
        Value::Array(values) => Value::Array(values.into_iter().map(sanitize).collect()),
        other => other,
    }
}

pub(super) fn cleanup_files(
    directory: &Path,
    prefix: &str,
    excluded_prefix: Option<&str>,
    retention: Duration,
    max_bytes: u64,
) -> Result<(), String> {
    let now = SystemTime::now();
    let mut files = Vec::new();
    for entry in
        std::fs::read_dir(directory).map_err(|error| format!("读取日志目录失败：{error}"))?
    {
        let entry = entry.map_err(|error| format!("读取日志文件失败：{error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(prefix)
            || excluded_prefix.is_some_and(|excluded| name.starts_with(excluded))
            || !name.ends_with(".jsonl")
        {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|error| format!("读取日志元数据失败：{error}"))?;
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        if now.duration_since(modified).unwrap_or_default() > retention {
            let _ = std::fs::remove_file(entry.path());
        } else {
            files.push((entry.path(), modified, metadata.len()));
        }
    }
    files.sort_by_key(|(_, modified, _)| *modified);
    let mut total = files.iter().map(|(_, _, size)| *size).sum::<u64>();
    for (path, _, size) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
    Ok(())
}

pub(super) fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub(super) fn date_key(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_removes_text_and_secret_fields_but_keeps_summaries() {
        let value = sanitize(json!({
            "rawText":"secret sentence",
            "message":"another secret sentence",
            "apiKey":"token",
            "userPrompt":"do not log prompt text",
            "textChars":15,
            "textFingerprint":"abc",
            "promptTokens":128,
            "promptEvaluated":42,
            "promptMs":35.5,
            "outputTokens":24,
            "status":"ok"
        }));
        assert_eq!(value["rawText"], "[redacted]");
        assert_eq!(value["apiKey"], "[redacted]");
        assert_eq!(value["message"], "[redacted]");
        assert_eq!(value["userPrompt"], "[redacted]");
        assert_eq!(value["textChars"], 15);
        assert_eq!(value["promptTokens"], 128);
        assert_eq!(value["promptEvaluated"], 42);
        assert_eq!(value["promptMs"], 35.5);
        assert_eq!(value["outputTokens"], 24);
        assert_eq!(value["status"], "ok");
        assert!(!value.to_string().contains("secret sentence"));
        assert!(!value.to_string().contains("do not log prompt text"));
    }

    #[test]
    fn redact_paths_masks_windows_and_unix_usernames() {
        let win = format!(r"failed to open C:\{}\{}\AppData\Local\model.gguf", "Users", "example");
        assert_eq!(
            redact_paths(&win),
            r"failed to open C:\Users\<user>\AppData\Local\model.gguf"
        );
        let win_space = format!(r"failed to open c:\{}\{}\AppData\Local\model.gguf", "users", "example user");
        assert_eq!(
            redact_paths(&win_space),
            r"failed to open c:\users\<user>\AppData\Local\model.gguf"
        );
        let win_escaped = format!(r"failed to open C:\\{}\\{}\\AppData\\Local\\model.gguf", "Users", "example");
        assert_eq!(
            redact_paths(&win_escaped),
            r"failed to open C:\\Users\\<user>\\AppData\\Local\\model.gguf"
        );
        let mac = format!("error at /{}/{}/Library/Application Support/m.gguf", "Users", "example");
        assert_eq!(
            redact_paths(&mac),
            "error at /Users/<user>/Library/Application Support/m.gguf"
        );
        let linux = format!("error at /{}/{}/.local/share/m.gguf", "home", "example");
        assert_eq!(
            redact_paths(&linux),
            "error at /home/<user>/.local/share/m.gguf"
        );
    }

    #[test]
    fn date_key_matches_unix_epoch() {
        assert_eq!(date_key(0), "1970-01-01");
    }

    #[test]
    fn normal_log_cleanup_never_counts_or_deletes_content_logs() {
        let directory =
            std::env::temp_dir().join(format!("sayit-diagnostics-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let normal = directory.join("say-it-2026-01-01.jsonl");
        let content = directory.join("say-it-content-2026-01-01.jsonl");
        std::fs::write(&normal, b"normal").unwrap();
        std::fs::write(&content, b"content").unwrap();
        cleanup_files(
            &directory,
            "say-it-",
            Some("say-it-content-"),
            Duration::from_secs(u64::MAX),
            0,
        )
        .unwrap();
        assert!(!normal.exists());
        assert!(content.exists());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn rolling_writer_can_be_closed_cleared_and_recreated() {
        let directory =
            std::env::temp_dir().join(format!("sayit-diagnostics-writer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut writer = RollingFile::new("say-it");
        writer.write(&directory, b"first").unwrap();
        let path = directory.join(format!("say-it-{}-000.jsonl", date_key(now_seconds())));
        writer.close();
        std::fs::remove_file(&path).unwrap();
        writer.write(&directory, b"second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second\n");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn rolling_writer_uses_private_permissions_on_unix() {
        let directory =
            std::env::temp_dir().join(format!("sayit-diagnostics-cap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut writer = RollingFile::new("say-it");
        writer.write(&directory, b"private").unwrap();
        let current = directory.join(format!("say-it-{}-000.jsonl", date_key(now_seconds())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                current.metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = std::fs::remove_dir_all(directory);
    }
}
