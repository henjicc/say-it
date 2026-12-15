mod startup;

use std::path::Path;
use std::sync::atomic::Ordering;
use crate::cancellation::CancellationFlag;

use crate::application::subtitle_document::{to_srt, SubtitleCue};
use crate::application::transcription::DEFAULT_TRANSCRIPTION_JOB_KIND;
use crate::commands::common::*;
use crate::prelude::*;
use crate::providers::capabilities::{
    file_recognition_for_with_extensions, FileRecognitionProvider, TranscriptionParams,
};
use crate::state::*;
use crate::text_align::{align_script, AlignOutput, AlignWord};

const TRANSCRIPTION_EVENT: &str = "transcription-event";
type CancelFlag = Arc<CancellationFlag>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TranscriptionStartResponse {
    pub(crate) job_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalFileInfo {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) size: u64,
}

const ALLOWED_TEXT_FILE_EXTENSIONS: &[&str] = &[
    "txt", "md", "srt", "vtt", "lrc", "ass", "ssa", "json", "csv", "tsv",
];

const ALLOWED_MEDIA_ASSET_EXTENSIONS: &[&str] = &[
    "mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", "wma", "amr", "mp4", "mkv", "mov", "avi",
    "webm", "mpeg", "ts", "m4v", "wmv", "flv", "3gp",
];

fn has_allowed_extension(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| allowed.iter().any(|candidate| ext.eq_ignore_ascii_case(candidate)))
}

fn canonicalize_path_for_prefix_check(path: &Path) -> PathBuf {
    crate::application::data_root::resolve_canonical_prefix(path).unwrap_or_else(|| {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    })
}

pub(crate) fn is_restricted_app_data_path(app: &tauri::AppHandle, path: &Path) -> bool {
    let candidate = canonicalize_path_for_prefix_check(path);

    // 默认应用私有目录（包含不随自定义目录迁移的 credentials/vault.json、master.key、data-root.json）与日志目录一律禁止读写。
    for private_dir in [app.path().app_local_data_dir().ok(), app.path().app_log_dir().ok()]
        .into_iter()
        .flatten()
    {
        let canonical_private = canonicalize_path_for_prefix_check(&private_dir);
        if candidate.starts_with(&canonical_private) {
            // 若当前生效数据根仍在默认目录内，则仅放行 meetings/ 与 audio-lab/。
            let is_active_root = crate::application::data_root::data_root(app)
                .ok()
                .map(|r| canonicalize_path_for_prefix_check(&r))
                .is_some_and(|active| active == canonical_private);
            if !is_active_root {
                return true;
            }
        }
    }

    let Ok(root) = crate::application::data_root::data_root(app) else {
        return false;
    };
    let canonical_root = canonicalize_path_for_prefix_check(&root);
    if !candidate.starts_with(&canonical_root) {
        return false;
    }
    // 放行用户会议录音与字幕工作目录（meetings/）以及音频实验目录（audio-lab/），其余内部配置与凭据一律阻断。
    let allowed_subdirs = [
        canonical_root.join("meetings"),
        canonical_root.join("audio-lab"),
    ];
    !allowed_subdirs.iter().any(|dir| candidate.starts_with(dir))
}

#[tauri::command]
pub(crate) async fn get_local_file_info(
    app: tauri::AppHandle,
    file_path: String,
) -> Result<LocalFileInfo, String> {
    if file_path.trim().is_empty() {
        return Err("文件路径不能为空".to_string());
    }
    let path = Path::new(&file_path);
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|err| format!("读取文件信息失败：{err}"))?;
    if !metadata.is_file() {
        return Err("请选择一个本地文件".to_string());
    }
    // 仅对用户主动选定的本地音视频文件动态放行 asset:// 读取权限，替代全局通配符。
    if has_allowed_extension(path, ALLOWED_MEDIA_ASSET_EXTENSIONS)
        && !is_restricted_app_data_path(&app, path)
    {
        if let Ok(canonical) = path.canonicalize() {
            let _ = app.asset_protocol_scope().allow_file(&canonical);
        }
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("未命名文件")
        .to_string();
    Ok(LocalFileInfo {
        path: file_path,
        name,
        size: metadata.len(),
    })
}

#[tauri::command]
pub(crate) async fn read_text_file(
    app: tauri::AppHandle,
    path: String,
) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err("文件路径不能为空".to_string());
    }
    let path = Path::new(&path);
    if !has_allowed_extension(path, ALLOWED_TEXT_FILE_EXTENSIONS) {
        return Err("仅支持读取常见文本或字幕格式文件（txt/md/srt/vtt/lrc/ass/json/csv）".to_string());
    }
    if is_restricted_app_data_path(&app, path) {
        return Err("不允许读取应用内部数据目录中的敏感文件".to_string());
    }
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|err| format!("读取文稿文件失败：{err}"))?;
    if !metadata.is_file() {
        return Err("请选择文稿文件而不是文件夹".to_string());
    }
    if metadata.len() > 5 * 1024 * 1024 {
        return Err("文稿文件超过 5 MB 上限".to_string());
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|err| format!("读取文稿内容失败：{err}"))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| "文稿文件需为 UTF-8 编码文本".to_string())?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

#[tauri::command]
pub(crate) async fn save_text_file(
    app: tauri::AppHandle,
    path: String,
    content: String,
) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("保存路径不能为空".to_string());
    }
    let path = Path::new(&path);
    if path.is_dir() {
        return Err("保存路径不能是文件夹".to_string());
    }
    if !has_allowed_extension(path, ALLOWED_TEXT_FILE_EXTENSIONS) {
        return Err("仅支持保存为常见文本或字幕格式（txt/md/srt/vtt/lrc/ass/json/csv）".to_string());
    }
    if is_restricted_app_data_path(&app, path) {
        return Err("不允许覆写应用内部数据目录中的文件".to_string());
    }
    tokio::fs::write(path, content)
        .await
        .map_err(|err| format!("写入文件失败：{err}"))
}

#[tauri::command]
pub(crate) async fn save_subtitle_srt(
    app: tauri::AppHandle,
    path: String,
    cues: Vec<SubtitleCue>,
) -> Result<(), String> {
    save_text_file(app, path, to_srt(cues)).await
}

const MAX_WAVEFORM_CACHE_ENTRIES: usize = 16;

fn waveform_cache() -> &'static std::sync::Mutex<Vec<(String, crate::audio_prep::WaveformPeaks)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<Vec<(String, crate::audio_prep::WaveformPeaks)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

#[tauri::command]
pub(crate) async fn extract_audio_waveform(
    file_path: String,
    max_buckets: Option<usize>,
) -> Result<crate::audio_prep::WaveformPeaks, String> {
    if file_path.trim().is_empty() {
        return Err("音频文件路径不能为空".to_string());
    }
    let buckets = max_buckets.unwrap_or(6000).clamp(64, 16_000);
    let metadata = tokio::fs::metadata(&file_path)
        .await
        .map_err(|err| format!("读取音频文件信息失败：{err}"))?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let cache_key = format!("{file_path}:{}:{modified}:{buckets}", metadata.len());
    if let Ok(guard) = waveform_cache().lock() {
        if let Some((_, cached)) = guard.iter().find(|(k, _)| k == &cache_key) {
            return Ok(cached.clone());
        }
    }

    let path_for_blocking = file_path.clone();
    let peaks = tokio::task::spawn_blocking(move || {
        crate::audio_prep::extract_waveform_peaks(&path_for_blocking, buckets)
    })
    .await
    .map_err(|err| format!("波形解码任务失败：{err}"))??;

    if let Ok(mut guard) = waveform_cache().lock() {
        if let Some(pos) = guard.iter().position(|(k, _)| k == &cache_key) {
            guard.remove(pos);
        }
        guard.push((cache_key, peaks.clone()));
        if guard.len() > MAX_WAVEFORM_CACHE_ENTRIES {
            let excess = guard.len() - MAX_WAVEFORM_CACHE_ENTRIES;
            guard.drain(0..excess);
        }
    }
    Ok(peaks)
}

#[tauri::command]
pub(crate) async fn align_transcript(
    words: Vec<AlignWord>,
    script_lines: Vec<String>,
) -> Result<AlignOutput, String> {
    if script_lines.iter().all(|line| line.trim().is_empty()) {
        return Err("请先输入文稿内容".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || align_script(&words, &script_lines))
        .await
        .map_err(|error| format!("文稿对齐任务失败：{error}"))?
}

#[tauri::command]
pub(crate) async fn optimize_subtitles(
    state: tauri::State<'_, RuntimeState>,
    words: Vec<AlignWord>,
    annotated_text: String,
    max_width: Option<usize>,
    strip_trailing_punctuation: Option<bool>,
    provider_id: Option<String>,
    model: Option<String>,
) -> Result<Vec<crate::text_align::AlignedLine>, String> {
    let provider_ref = provider_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "default");
    let model_ref = model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    crate::application::subtitle_optimize::optimize_subtitles(
        &state,
        &words,
        &annotated_text,
        max_width.unwrap_or(22),
        strip_trailing_punctuation.unwrap_or(true),
        provider_ref,
        model_ref,
    )
    .await
}

#[tauri::command]
pub(crate) fn cancel_subtitle_optimize() {
    crate::application::subtitle_optimize::cancel_active_optimization();
}

#[tauri::command]
pub(crate) async fn transcription_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, RuntimeState>,
    file_path: String,
    params: Option<TranscriptionParams>,
    kind: Option<String>,
) -> Result<TranscriptionStartResponse, String> {
    let kind = kind.unwrap_or_else(|| DEFAULT_TRANSCRIPTION_JOB_KIND.to_string());
    // 用户在转写、生成字幕、文稿对齐里选的文件可能反复识别，复用上次的结果；
    // 听写、模型对比、会议录音每次都是新录音，对比本身也要求真的再识别一次。
    let reuse_cached = matches!(kind.as_str(), "transcribe" | "align");
    transcription_start_inner(app, &state, file_path, params, &kind, reuse_cached).await
}

pub(crate) async fn transcription_start_inner(
    app: tauri::AppHandle,
    state: &RuntimeState,
    file_path: String,
    params: Option<TranscriptionParams>,
    kind: &str,
    reuse_cached: bool,
) -> Result<TranscriptionStartResponse, String> {
    transcription_start_with_recording(app, state, file_path, params, kind, reuse_cached, None, |_| Ok(()))
        .await
}

pub(crate) async fn transcription_start_with_recording(
    app: tauri::AppHandle,
    state: &RuntimeState,
    file_path: String,
    params: Option<TranscriptionParams>,
    kind: &str,
    reuse_cached: bool,
    recording: Option<Arc<crate::audio_wav::RecordedWav>>,
    register_owner: impl FnOnce(&str) -> Result<(), String> + Send,
) -> Result<TranscriptionStartResponse, String> {
    if file_path.trim().is_empty() {
        return Err("请选择要识别的音视频文件".to_string());
    }

    let params = params.unwrap_or_default();
    let provider_result = resolve_file_recognition_provider(&state, &params.model, kind);
    let job_id = Uuid::new_v4().to_string();
    let cancel = Arc::new(CancellationFlag::new(false));
    startup::register_job(state, &job_id, kind, cancel.clone(), register_owner)?;

    let jobs = state.transcriptions.clone();
    let task_job_id = job_id.clone();
    tauri::async_runtime::spawn(async move {
        let result = match provider_result {
            Ok(provider) => {
                run_transcription_job(
                    app.clone(),
                    task_job_id.clone(),
                    provider,
                    file_path,
                    params,
                    reuse_cached,
                    cancel,
                )
                .await
            }
            Err(err) => Err(err),
        };
        if let Err(message) = result {
            emit_transcription_event(&app, &task_job_id, "error", json!({ "message": message }));
        }
        // 取消标记/完成事件不代表供应商已释放文件；实际工作退出后才归还录音所有权。
        drop(recording);
        if let Ok(mut guard) = jobs.lock() {
            guard.remove(&task_job_id);
        }
        if let Err(error) = app.state::<RuntimeState>().transcription_runtime.finish(&task_job_id) {
            crate::application::diagnostics::event("error", "transcription.projectionCleanupFailed", json!({ "jobId": task_job_id, "error": error }));
        }
        crate::application::idle_reclaim::request(&app);
    });

    Ok(TranscriptionStartResponse { job_id })
}

#[tauri::command]
pub(crate) fn transcription_cancel(
    app: tauri::AppHandle,
    state: tauri::State<'_, RuntimeState>,
    job_id: String,
) -> Result<(), String> {
    transcription_cancel_inner(&app, &state, &job_id)
}

pub(crate) fn transcription_cancel_inner(
    app: &tauri::AppHandle,
    state: &RuntimeState,
    job_id: &str,
) -> Result<(), String> {
    let flag = {
        let guard = state
            .transcriptions
            .lock()
            .map_err(|_| "录音识别任务表锁定失败".to_string())?;
        guard.get(job_id).cloned()
    }
    .ok_or_else(|| "未找到录音识别任务".to_string())?;
    flag.store(true, Ordering::Relaxed);
    emit_transcription_event(
        app,
        job_id,
        "error",
        json!({
            "message": "录音识别已取消。已提交的云端请求可能仍在处理。",
            "cancelled": true,
        }),
    );
    Ok(())
}

async fn run_transcription_job(
    app: tauri::AppHandle,
    job_id: String,
    provider: FileRecognitionProvider,
    file_path: String,
    params: TranscriptionParams,
    reuse_cached: bool,
    cancel: CancelFlag,
) -> Result<(), String> {
    let model = params.model_id();
    let cache = if reuse_cached {
        let dir = crate::application::data_root::data_subdir(
            &app,
            crate::application::transcription_cache::DIR,
        )?;
        let cache_file_path = file_path.clone();
        let cache_params = params.clone();
        let cache_custom = provider.customization().clone();
        let cache_rev = provider.implementation_revision();
        let cache_dir = dir.clone();
        let (key, cached_result) = tauri::async_runtime::spawn_blocking(move || {
            let key = crate::application::transcription_cache::key(
                &cache_file_path,
                &cache_params,
                &cache_custom,
                &cache_rev,
            )?;
            let loaded = crate::application::transcription_cache::load(&cache_dir, &key);
            Ok::<_, String>((key, loaded))
        })
        .await
        .map_err(|error| format!("读取转写缓存任务失败：{error}"))??;
        if let Some(result) = cached_result {
            emit_transcription_event(
                &app,
                &job_id,
                "completed",
                json!({ "taskId": "", "filePath": &file_path, "result": result, "cached": true }),
            );
            return Ok(());
        }
        Some((dir, key))
    } else {
        None
    };
    emit_transcription_event(
        &app,
        &job_id,
        "uploading",
        json!({
            "filePath": &file_path,
            "model": &model,
        }),
    );

    // 内置 SDK、v5 插件与本地模型各自处理音频。宿主持有一次可取消的能力执行。
    emit_transcription_event(
        &app,
        &job_id,
        "submitted",
        json!({ "taskId": "", "filePath": &file_path, "moduleModel": model }),
    );
    let result = provider
        .recognize_short(&file_path, &params, Some(cancel.clone()))
        .await?;
    if is_cancelled(&cancel) {
        return Ok(());
    }
    if let Some((dir, key)) = &cache {
        if let Err(error) = crate::application::transcription_cache::store(dir, key, &result) {
            crate::application::diagnostics::event(
                "warn",
                "transcription.cacheStoreFailed",
                json!({ "error": error }),
            );
        }
    }
    emit_transcription_event(
        &app,
        &job_id,
        "completed",
        json!({ "taskId": "", "filePath": &file_path, "result": result }),
    );
    Ok(())
}

fn is_cancelled(cancel: &CancelFlag) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// 已保存的「文件」识别参数：存在默认识别供应商配置的 `transcription` 字段里。
/// 没有主窗口时（会议录制条停止录制）由这里取参数开始识别。
pub(crate) fn stored_transcription_params(state: &RuntimeState) -> Result<TranscriptionParams, String> {
    let settings = read_provider_settings(state)?;
    let provider = crate::providers::default_provider_id(&settings, "asr");
    let stored = settings
        .profiles
        .iter()
        .find(|profile| profile.id == provider)
        .and_then(|profile| profile.config.get("transcription"));
    let registry = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?;
    Ok(normalize_stored_params(stored, |model| {
        crate::providers::registry::model_info(model)
            .is_some_and(|info| info.scenes.iter().any(|scene| scene == "transcription"))
            || registry.provider_id_for_model(model).is_some()
            || registry.local_model_for_model(model).is_some()
    }))
}

/// 把存着的识别参数收敛成合法的一份：模型已不能用于文件识别就用默认模型，说话人数取整且只在
/// 开启说话人分离时生效。这份配置由界面按 JavaScript 的宽松规则写入和读回，这里对
/// 开关和人数的取值保持同样宽松。
fn normalize_stored_params(
    stored: Option<&Value>,
    model_exists: impl Fn(&str) -> bool,
) -> TranscriptionParams {
    let mut params = TranscriptionParams::default();
    let Some(stored) = stored else {
        return params;
    };
    if let Some(model) = stored["model"].as_str().map(str::trim) {
        if !model.is_empty() && model_exists(model) {
            params.model = model.to_string();
        }
    }
    params.language_hints = stored["languageHints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|hint| !hint.is_empty())
        .map(str::to_string)
        .collect();
    let diarization = match &stored["diarizationEnabled"] {
        Value::Null => false,
        Value::Bool(enabled) => *enabled,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        _ => true,
    };
    params.diarization_enabled = Some(diarization);
    // 旧版本存过小数，按截断取整。
    let speaker_count = &stored["speakerCount"];
    params.speaker_count = speaker_count
        .as_f64()
        .or_else(|| speaker_count.as_str()?.trim().parse().ok())
        .map(f64::trunc)
        .filter(|count| diarization && *count >= 1.0 && *count <= f64::from(u32::MAX))
        .map(|count| count as u32);
    params
}

fn apply_transcription_kind_customization(
    mut customization: crate::providers::RequestCustomization,
    kind: &str,
) -> crate::providers::RequestCustomization {
    // 录音转写/字幕转写/文稿对齐/模型对比面对的是任意外部音视频（歌曲、播客、会议等），
    // 不向 ASR 注入用户个人背景，避免低信噪比或间奏段被自回归模型复读；仅保留热词纠偏。
    if kind != "dictation" {
        customization.context.clear();
    }
    customization
}

fn resolve_file_recognition_provider(
    state: &RuntimeState,
    model: &str,
    kind: &str,
) -> Result<FileRecognitionProvider, String> {
    let (plugin_model_provider, local_model) = {
        let registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败".to_string())?;
        (
            registry.provider_id_for_model(model),
            registry.local_model_for_model(model),
        )
    };
    if local_model.is_none() {
        crate::application::execution_mode::ensure_online_data_allowed(state, "录音转写")?;
    }
    let model_provider = crate::providers::registry::model_info(model)
        .map(|model| {
            read_provider_settings(state)
                .map(|settings| {
                    crate::providers::resolve_catalog_provider_id(&settings, &model.provider_id)
                })
                .unwrap_or_else(|_| model.provider_id.clone())
        })
        .or(plugin_model_provider);
    let provider_id = resolve_provider_id(state, "asr", model_provider)?;
    let profile = provider_profile_for_execution(state, &provider_id)?;
    let plugin = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .runtime_for_provider(&provider_id)?
        .map(|spec| spec.bind_credentials(state.credentials.clone()));
    let customization = apply_transcription_kind_customization(
        crate::application::customization::resolve_for_model(state, model),
        kind,
    );
    file_recognition_for_with_extensions(
        &profile,
        plugin,
        local_model,
        state.credentials.clone(),
        customization,
    )
    .map_err(|error| error.to_string())
}

fn emit_transcription_event(app: &tauri::AppHandle, job_id: &str, stage: &str, payload: Value) {
    let state = app.state::<RuntimeState>();
    let value = match state
        .transcription_runtime
        .apply_event(job_id, stage, payload)
    {
        Ok(Some(value)) => value,
        Ok(None) => return,
        Err(error) => {
            crate::application::diagnostics::event(
                "error",
                "transcription.projectionFailed",
                json!({ "jobId": job_id, "error": error }),
            );
            return;
        }
    };
    if debug_log_enabled() {
        let short = job_id.get(..8).unwrap_or(job_id);
        let mut summary = value.to_string();
        if summary.chars().count() > 300 {
            summary = summary.chars().take(300).collect::<String>() + "…";
        }
        dlog!("[transcription {short}] {summary}");
    }
    if let Some(state) = app.try_state::<RuntimeState>() {
        let revision = crate::application::contract::next_revision(&state.snapshot_revision);
        let _ = app.emit(
            "domain-event",
            crate::application::contract::DomainEventEnvelope {
                revision,
                domain: "transcription".into(),
                event_type: "jobUpdated".into(),
                session_id: Some(job_id.to_string()),
                payload: value.clone(),
            },
        );
    }
    let _ = app.emit(TRANSCRIPTION_EVENT, &value);
    crate::application::events::publish_backend_event(
        &state,
        crate::application::events::BackendEvent::Transcription {
            job_id: job_id.to_string(),
            stage: stage.to_string(),
            payload: value,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_params_fall_back_to_defaults_and_only_keep_valid_values() {
        let exists = |model: &str| model == "known-model";
        let defaults = normalize_stored_params(None, exists);
        assert_eq!(defaults.model, TranscriptionParams::default().model);
        assert_eq!(defaults.speaker_count, None);

        let params = normalize_stored_params(
            Some(&json!({
                "model": "known-model",
                "languageHints": ["zh", 5, ""],
                "diarizationEnabled": true,
                "speakerCount": 3.7,
            })),
            exists,
        );
        assert_eq!(params.model, "known-model");
        assert_eq!(params.language_hints, ["zh"]);
        assert_eq!(params.diarization_enabled, Some(true));
        assert_eq!(params.speaker_count, Some(3));

        let params = normalize_stored_params(
            Some(&json!({ "model": "removed-model", "speakerCount": 4 })),
            exists,
        );
        assert_eq!(params.model, TranscriptionParams::default().model);
        assert_eq!(params.speaker_count, None, "没开说话人分离时不带人数");
        for (count, expected) in [(json!(0.4), None), (json!(-1), None), (json!("3"), Some(3))] {
            let stored = json!({ "diarizationEnabled": true, "speakerCount": count });
            assert_eq!(normalize_stored_params(Some(&stored), exists).speaker_count, expected);
        }
    }

    #[test]
    fn non_dictation_transcription_drops_personal_context_but_keeps_hotwords() {
        let base = crate::providers::RequestCustomization {
            context: "我从事软件开发，平时常聊代码、架构、Git 与主流开发框架。".into(),
            hotwords: vec![crate::providers::capabilities::HotwordEntry {
                text: "SayIt".into(),
                weight: 4,
            }],
        };
        for kind in ["transcribe", "align", "compare"] {
            let filtered = apply_transcription_kind_customization(base.clone(), kind);
            assert!(filtered.context.is_empty(), "{kind} 不应下发个人背景");
            assert_eq!(filtered.hotwords.len(), 1, "{kind} 应保留热词");
        }
        let dictation = apply_transcription_kind_customization(base.clone(), "dictation");
        assert_eq!(dictation.context, base.context);
        assert_eq!(dictation.hotwords.len(), 1);
    }
}
