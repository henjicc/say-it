use crate::persistence::save_persisted_state;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::commands::common::read_provider_settings;
use crate::providers::browser_session_capture::{requires_capture, validate_capture_for_sync};
use crate::providers::find_profile;
use crate::providers::local_asr::cache as local_asr_cache;
use crate::providers::plugin::{
    load_registry, load_single_installed_plugin, PluginBrowserSessionManifest,
    PluginRegistrySnapshot, PluginRuntimeSpec,
};
use crate::providers::{model_download, plugin_package, plugin_runtime, plugin_secrets};
use crate::state::RuntimeState;
use serde_json::{json, Value};
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const BROWSER_SYNC_TIMEOUT_MS: u64 = 3_000;
const CAPTURE_SYNC_TIMEOUT_MS: u64 = 10_000;
pub(crate) const PLUGIN_IMPORT_REQUESTED_EVENT: &str = "provider-plugin-import-requested";

fn sayit_paths_from_args(args: &[String], cwd: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    for argument in args {
        let candidate = PathBuf::from(argument);
        if !candidate.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case(plugin_package::SAYIT_PACKAGE_EXTENSION)
        }) {
            continue;
        }
        let candidate = if candidate.is_absolute() {
            candidate
        } else {
            cwd.join(candidate)
        };
        let Ok(candidate) = candidate.canonicalize() else {
            continue;
        };
        if !candidate.is_file() {
            continue;
        }
        let value = candidate.to_string_lossy().into_owned();
        if !paths.contains(&value) {
            paths.push(value);
        }
    }
    paths
}

pub(crate) fn queue_provider_plugin_imports(
    app: &tauri::AppHandle,
    args: &[String],
    cwd: &Path,
) -> Result<usize, String> {
    let paths = sayit_paths_from_args(args, cwd);
    if paths.is_empty() {
        return Ok(0);
    }
    let state = app.state::<RuntimeState>();
    let mut pending = state
        .pending_plugin_imports
        .lock()
        .map_err(|_| "待导入说吧包队列锁失败".to_string())?;
    let mut added = 0;
    for path in paths {
        if !pending.contains(&path) {
            pending.push_back(path);
            added += 1;
        }
    }
    Ok(added)
}

#[cfg(target_os = "macos")]
pub(crate) fn queue_provider_plugin_opened_urls(
    app: &tauri::AppHandle,
    urls: &[url::Url],
) -> Result<usize, String> {
    let paths = urls
        .iter()
        .filter_map(|url| url.to_file_path().ok())
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    queue_provider_plugin_imports(app, &paths, Path::new("/"))
}

#[tauri::command]
pub(crate) fn take_pending_provider_plugin_imports(
    state: tauri::State<'_, RuntimeState>,
) -> Result<Vec<String>, String> {
    let mut pending = state
        .pending_plugin_imports
        .lock()
        .map_err(|_| "待导入说吧包队列锁失败".to_string())?;
    Ok(pending.drain(..).collect())
}

pub fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    // 扫描端已经会跳过点号暂存目录，把上次遗留的暂存目录清理放到后台线程执行，避免阻塞启动首帧。
    let cleanup_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = crate::providers::plugin::cleanup_plugin_staging(&cleanup_app) {
            crate::application::diagnostics::event(
                "warn",
                "plugin.stagingCleanupIncomplete",
                serde_json::json!({ "message": error }),
            );
        }
    });
    let registry = load_registry(app)?;
    let state = app.state::<RuntimeState>();
    {
        let mut providers = state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?;
        registry.merge_provider_profiles(&mut providers);
    }
    *state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())? = registry;
    sync_resident_models(app, &state)?;
    Ok(())
}

/// 汇总当前各功能正在使用的识别模型 ID 与智能处理大模型供应商 ID，供常驻模型筛选。
fn collect_models_in_use(
    app_settings: &crate::application::settings::AppSettings,
    profiles: &[crate::state::DictationProfile],
    providers: &crate::providers::ProviderSettings,
) -> std::collections::HashSet<String> {
    let mut models_in_use = [&app_settings.dictation_prefs, &app_settings.subtitle_prefs]
        .into_iter()
        .filter_map(|prefs| prefs.get("asrModel")?.as_str().map(str::to_string))
        .collect::<std::collections::HashSet<_>>();
    let dictation = &app_settings.dictation_prefs;
    let global_smart_enabled =
        dictation.get("smartProcessingEnabled").and_then(serde_json::Value::as_bool) == Some(true);
    let global_smart_provider = dictation
        .get("smartLlmProviderId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let resolve_smart = |requested: &str| {
        let resolved = crate::application::smart_text::resolve_llm_provider_id(providers, requested);
        (!resolved.is_empty()).then_some(resolved)
    };
    // 智能处理开着时，它用的大模型供应商也算在用（本地整理模型按供应商选用）；没单独选或选「default」时解析为默认大模型。
    if global_smart_enabled {
        if let Some(provider) = resolve_smart(global_smart_provider) {
            models_in_use.insert(provider);
        }
    }
    // 启用的听写方案指定的本地识别模型与本地整理模型也算在用（只有开了常驻开关的模型包才会被预载）。
    for profile in profiles.iter().filter(|profile| profile.enabled) {
        if let Some(asr) = profile
            .asr_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            models_in_use.insert(asr.to_string());
        }
        let profile_uses_smart = match profile.processing_mode {
            crate::state::ProfileProcessingMode::SmartOnly
            | crate::state::ProfileProcessingMode::SmartAndLocal => true,
            crate::state::ProfileProcessingMode::Inherit => global_smart_enabled,
            crate::state::ProfileProcessingMode::Raw
            | crate::state::ProfileProcessingMode::LocalOnly => false,
        };
        if profile_uses_smart {
            let requested = profile
                .smart_llm_provider_id
                .as_deref()
                .unwrap_or(global_smart_provider);
            if let Some(provider) = resolve_smart(requested) {
                models_in_use.insert(provider);
            }
        }
    }
    // 转写用的模型存在识别供应商的配置里。
    models_in_use.extend(providers.profiles.iter().filter_map(|profile| {
        profile
            .config
            .get("transcription")?
            .get("model")?
            .as_str()
            .map(str::to_string)
    }));
    models_in_use
}

/// 按当前的常驻开关和各功能选用的模型，加载该常驻的、卸掉不该常驻的。
/// 常驻开关、插件增删、听写与字幕的识别模型、转写模型变化后都要调用。
pub(crate) fn sync_resident_models(
    app: &tauri::AppHandle,
    state: &RuntimeState,
) -> Result<(), String> {
    let app_settings = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败")?
        .clone();
    let profiles = state
        .dictation
        .lock()
        .map(|dictation| dictation.profiles.clone())
        .unwrap_or_default();
    let registry = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败")?;
    let providers = state.providers.lock().map_err(|_| "供应商配置锁失败")?;
    let models_in_use = collect_models_in_use(&app_settings, &profiles, &providers);
    let pinned = registry.resident_model_specs(&providers, &models_in_use);
    let auto = registry.auto_residency_model_specs(&providers, &models_in_use);
    drop(providers);
    drop(registry);
    crate::application::model_residency::sync_models(app, pinned, auto)
}

#[tauri::command]
pub(crate) fn list_provider_plugins(
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    let providers = state
        .providers
        .lock()
        .map_err(|_| "供应商配置锁失败".to_string())?
        .clone();
    state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())
        .map(|registry| registry.snapshot_with_provider_settings(Some(&providers)))
}

#[tauri::command]
pub(crate) fn reload_provider_plugins(
    app: tauri::AppHandle,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    let residency_suspension = crate::application::model_residency::suspend_all();
    let suspension = local_asr_cache::suspend_all()?;
    let registry = match load_registry(&app) {
        Ok(registry) => registry,
        Err(error) => {
            drop(suspension);
            drop(residency_suspension);
            sync_resident_models(&app, &state)?;
            return Err(error);
        }
    };
    {
        let mut providers = state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?;
        registry.merge_provider_profiles(&mut providers);
    }
    *state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())? = registry;
    let providers = state
        .providers
        .lock()
        .map_err(|_| "供应商配置锁失败".to_string())?
        .clone();
    drop(suspension);
    drop(residency_suspension);
    sync_resident_models(&app, &state)?;
    let snapshot = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .snapshot_with_provider_settings(Some(&providers));
    save_persisted_state(&app, &state)?;
    crate::desktop::tray_menu::refresh_now(&app);
    Ok(snapshot)
}

#[tauri::command]
pub(crate) async fn install_provider_plugin(
    app: tauri::AppHandle,
    source_path: String,
    expected_archive_stamp: Option<String>,
    allow_unsigned: bool,
    trust_signing_key: bool,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    crate::application::data_root::ensure_writable(&app)?;
    let peek_path = PathBuf::from(&source_path);
    let peek = tauri::async_runtime::spawn_blocking(move || {
        plugin_package::peek_install_target(&peek_path)
    })
    .await
    .map_err(|error| format!("读取插件包元数据失败：{error}"))?;

    let mut touched_local_models = false;
    let suspension = match &peek {
        Some(target) => {
            // 同时检查已有同名插件的实际运行时类型，妥善处理同 ID 跨类型（JS <-> model-pack）覆盖。
            let existing = state
                .plugin_registry
                .lock()
                .map_err(|_| "插件注册表锁失败".to_string())?
                .runtime_for_provider_id_by_plugin(&target.plugin_id)?;
            let existing_is_model_pack = matches!(existing, Some((_, None)));
            if let Some((_, Some(spec))) = existing {
                let namespace = spec.source_namespace;
                tauri::async_runtime::spawn_blocking(move || {
                    plugin_runtime::drain_plugin_namespace(
                        &namespace,
                        std::time::Duration::from_secs(5),
                    )
                })
                .await
                .map_err(|error| format!("等待插件运行时释放失败：{error}"))??;
            }
            if target.is_model_pack || existing_is_model_pack {
                touched_local_models = true;
                let residency_guard = crate::application::model_residency::suspend(&target.plugin_id);
                crate::providers::local_llm::release(Some(&target.plugin_id));
                Some((residency_guard, local_asr_cache::suspend(&target.plugin_id)?))
            } else {
                None
            }
        }
        None => {
            touched_local_models = true;
            let residency_guard = crate::application::model_residency::suspend_all();
            crate::providers::local_llm::release(None);
            Some((residency_guard, local_asr_cache::suspend_all()?))
        }
    };
    let install_app = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        plugin_package::install_from_path(
            &install_app,
            Path::new(&source_path),
            expected_archive_stamp.as_deref(),
            allow_unsigned,
            trust_signing_key,
        )
    })
    .await
    .map_err(|error| format!("插件安装任务失败：{error}"));
    drop(suspension);
    let installed = match result.and_then(|result| result) {
        Ok(installed) => installed,
        Err(error) => {
            if touched_local_models {
                sync_resident_models(&app, &state)?;
            }
            return Err(error);
        }
    };
    let is_model_pack = installed.runtime_kind == "model-pack";
    let load_app = app.clone();
    let plugin_id = installed.plugin_id.clone();
    let loaded = match tauri::async_runtime::spawn_blocking(move || {
        load_single_installed_plugin(&load_app, &plugin_id)
    })
    .await
    .map_err(|error| format!("加载新安装插件失败：{error}"))
    .and_then(|result| result)
    {
        Ok(loaded) => loaded,
        Err(error) => {
            if is_model_pack || touched_local_models {
                let _ = sync_resident_models(&app, &state);
            }
            return Err(error);
        }
    };
    // 在实时注册表锁内原子合入单包结果，杜绝跨 await 整表覆盖导致并发写丢失。
    let (had_errors, providers) = {
        let mut registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败".to_string())?;
        let had_errors = registry.has_errors();
        registry.apply_loaded_plugin(loaded);
        let mut providers = state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?;
        registry.merge_provider_profiles(&mut providers);
        // 首次安装或卸载后重装时自动启用，避免保留的旧配置让新装插件保持停用态。
        if installed.replaced_version.is_none() {
            registry.enable_plugin_profile(&mut providers, &installed.plugin_id);
        }
        (had_errors, providers.clone())
    };
    if had_errors && installed.replaced_version.is_some() {
        return reload_provider_plugins(app, state);
    }
    if is_model_pack || touched_local_models {
        sync_resident_models(&app, &state)?;
    }
    let snapshot = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .snapshot_with_provider_settings(Some(&providers));
    save_persisted_state(&app, &state)?;
    crate::desktop::tray_menu::refresh_now(&app);
    Ok(snapshot)
}

#[tauri::command]
pub(crate) async fn preview_provider_plugin(
    app: tauri::AppHandle,
    source_path: String,
) -> Result<plugin_package::PackagePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        plugin_package::preview_from_path(&app, Path::new(&source_path))
    })
    .await
    .map_err(|error| format!("插件包预览任务失败：{error}"))?
}

#[tauri::command]
pub(crate) async fn download_provider_model_pack(
    app: tauri::AppHandle,
    plugin_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    crate::application::data_root::ensure_writable(&app)?;
    let lease = model_download::begin_download(&plugin_id)?;
    download_model_pack_files(app, plugin_id, lease, false, state).await
}

#[tauri::command]
pub(crate) async fn cancel_provider_model_download(
    plugin_id: String,
    delete_partial: Option<bool>,
) -> Result<bool, String> {
    Ok(model_download::cancel_and_wait(
        &plugin_id,
        delete_partial.unwrap_or(false),
    )
    .await)
}

/// 租约在生成返回快照前释放，快照里这个包才不会仍显示「正在下载」。
/// `uninstall_on_cancel` 仅在首次全新安装官方模型包时为 true：中途取消直接整包卸载，不留空壳或已下完的分片。
pub(crate) async fn download_model_pack_files(
    app: tauri::AppHandle,
    plugin_id: String,
    lease: model_download::DownloadLease,
    uninstall_on_cancel: bool,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    let spec = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .model_pack_for_plugin(&plugin_id)
        .ok_or_else(|| format!("模型包 {plugin_id} 不存在"))?;
    let pack = crate::providers::plugin::ModelPackManifest {
        engine: spec.engine,
        files: spec.files,
        params: spec.params,
    };
    let residency_suspension = crate::application::model_residency::suspend(&plugin_id);
    crate::providers::local_llm::release(Some(&plugin_id));
    let suspension = local_asr_cache::suspend(&plugin_id)?;
    let result = model_download::download_pack(&app, &plugin_id, &spec.model_dir, &pack, &lease).await;
    drop(suspension);
    drop(residency_suspension);
    match result {
        Ok(model_download::DownloadOutcome::Cancelled) if uninstall_on_cancel => {
            let outcome = uninstall_provider_plugin_inner(app, plugin_id, state);
            drop(lease);
            outcome
        }
        Ok(_) => {
            drop(lease);
            sync_resident_models(&app, &state)?;
            list_provider_plugins(state)
        }
        Err(error) => {
            drop(lease);
            sync_resident_models(&app, &state)?;
            Err(error)
        }
    }
}

#[tauri::command]
pub(crate) fn set_provider_plugin_enabled(
    app: tauri::AppHandle,
    plugin_id: String,
    enabled: bool,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    let (provider_id, runtime) = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .runtime_for_provider_id_by_plugin(&plugin_id)?
        .ok_or_else(|| format!("插件 {plugin_id} 不存在"))?;
    if !enabled {
        crate::providers::local_llm::release(Some(&plugin_id));
        let _ = local_asr_cache::evict_lingering_for(std::slice::from_ref(&plugin_id));
        if let Some(runtime) = runtime {
            plugin_runtime::drain_plugin_namespace(
                &runtime.source_namespace,
                std::time::Duration::from_secs(5),
            )?;
        }
    }

    let providers = {
        let mut providers = state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?;
        let profile = providers
            .profiles
            .iter_mut()
            .find(|profile| {
                profile.id == provider_id
                    && (profile.kind.starts_with("plugin:")
                        || profile.kind.starts_with("model-pack:"))
            })
            .ok_or_else(|| format!("插件 {plugin_id} 的供应商配置不存在"))?;
        profile.enabled = enabled;
        *providers = crate::providers::normalize_settings(providers.clone());
        providers.clone()
    };
    sync_resident_models(&app, &state)?;
    let snapshot = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .snapshot_with_provider_settings(Some(&providers));
    save_persisted_state(&app, &state)?;
    crate::desktop::tray_menu::refresh_now(&app);
    Ok(snapshot)
}

#[tauri::command]
pub(crate) fn set_provider_model_keep_loaded(
    app: tauri::AppHandle,
    plugin_id: String,
    keep_loaded: bool,
    release_now: Option<bool>,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    let previous = {
        let registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败")?;
        let mut providers = state.providers.lock().map_err(|_| "供应商配置锁失败")?;
        let previous = providers.clone();
        registry.set_keep_loaded(&mut providers, &plugin_id, keep_loaded)?;
        previous
    };
    if let Err(error) = save_persisted_state(&app, &state) {
        let mut providers = state.providers.lock().map_err(|_| "供应商配置锁失败")?;
        let kind = format!("model-pack:{plugin_id}");
        if let (Some(saved), Some(current)) = (
            previous
                .profiles
                .iter()
                .find(|profile| profile.kind == kind),
            providers
                .profiles
                .iter_mut()
                .find(|profile| profile.kind == kind),
        ) {
            current.keep_loaded = saved.keep_loaded;
        }
        return Err(error);
    }
    if !keep_loaded && release_now == Some(true) {
        // 先将弹性托管切入冷却让出态再同步，避免同步立即重新预热或将状态卡在 loading。
        crate::application::model_residency::mark_yielded(&plugin_id);
    }
    sync_resident_models(&app, &state)?;
    if !keep_loaded && release_now == Some(true) {
        crate::providers::local_llm::release(Some(&plugin_id));
        // 清掉常驻与短期缓存；进行中的识别仍持有自己的引用，结束后自然释放。
        drop(local_asr_cache::suspend(&plugin_id)?);
    }
    list_provider_plugins(state)
}

#[tauri::command]
pub(crate) fn uninstall_provider_plugin(
    app: tauri::AppHandle,
    plugin_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    crate::application::data_root::ensure_writable(&app)?;
    if model_download::is_downloading(&plugin_id) {
        return Err("这个模型包正在下载，请等它完成后再卸载".into());
    }
    uninstall_provider_plugin_inner(app, plugin_id, state)
}

fn uninstall_provider_plugin_inner(
    app: tauri::AppHandle,
    plugin_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    let (provider_id, spec) = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .runtime_for_provider_id_by_plugin(&plugin_id)?
        .ok_or_else(|| format!("插件 {plugin_id} 不存在"))?;
    let is_model_pack = spec.is_none();
    if let Some(spec) = spec {
        plugin_runtime::drain_plugin_namespace(
            &spec.source_namespace,
            std::time::Duration::from_secs(5),
        )?;
        plugin_secrets::clear_session(&spec)?;
        if let Some(window) = app.get_webview_window(&login_window_label(&provider_id)) {
            window
                .clear_all_browsing_data()
                .map_err(|error| format!("清除插件浏览数据失败：{error}"))?;
            window.close().map_err(|error| error.to_string())?;
        }
    }
    let suspension = if is_model_pack {
        let residency_guard = crate::application::model_residency::suspend(&plugin_id);
        crate::providers::local_llm::release(Some(&plugin_id));
        Some((residency_guard, local_asr_cache::suspend(&plugin_id)?))
    } else {
        None
    };
    if let Err(error) = plugin_package::uninstall(&app, &plugin_id) {
        drop(suspension);
        if is_model_pack {
            sync_resident_models(&app, &state)?;
        }
        return Err(error);
    }
    let has_registry_errors = {
        let mut registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败".to_string())?;
        registry.remove_plugin(&plugin_id);
        registry.has_errors()
    };
    let providers = {
        let mut providers = state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?;
        providers
            .profiles
            .retain(|profile| profile.kind != format!("model-pack:{plugin_id}"));
        if let Some(profile) = providers.profiles.iter_mut().find(|profile| {
            profile.id == provider_id
                && (profile.kind.starts_with("plugin:") || profile.kind.starts_with("model-pack:"))
        }) {
            // 卸载删除执行包与运行数据，但保留一次配置，重装时直接恢复。
            // secret 本就只在 CredentialStore，不在 profile.config 中。
            profile.enabled = false;
        }
        *providers = crate::providers::normalize_settings(providers.clone());
        providers.clone()
    };
    drop(suspension);
    if has_registry_errors {
        // 先前若存在因 ID 冲突未加载的损坏/重复目录，全量重扫一次以保持状态准确。
        return reload_provider_plugins(app, state);
    }
    if is_model_pack {
        sync_resident_models(&app, &state)?;
    }
    let snapshot = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .snapshot_with_provider_settings(Some(&providers));
    save_persisted_state(&app, &state)?;
    crate::desktop::tray_menu::refresh_now(&app);
    Ok(snapshot)
}

#[tauri::command]
pub(crate) async fn run_provider_plugin_action(
    app: tauri::AppHandle,
    provider_id: String,
    action: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<Value, String> {
    let (spec, browser, profile) = {
        let registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败".to_string())?;
        let spec = registry
            .runtime_for_provider(&provider_id)?
            .map(|spec| spec.bind_credentials(state.credentials.clone()))
            .ok_or_else(|| format!("供应商 {provider_id} 不是 JavaScript 插件"))?;
        let browser = registry.browser_for_provider(&provider_id);
        let settings = read_provider_settings(&state)?;
        let profile = find_profile(&settings, &provider_id)
            .cloned()
            .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?;
        (spec, browser, profile)
    };
    if !profile.actions.iter().any(|declared| declared == &action) {
        return Err(format!("插件未声明操作：{action}"));
    }
    if spec.trust == "signed-untrusted" {
        return Err("插件签名密钥尚未受信任，请先在「模型 › 插件」中确认发布者".into());
    }
    if action != "clearSession" {
        crate::application::execution_mode::ensure_online_data_allowed(&state, "插件在线操作")?;
    }
    match action.as_str() {
        "openLogin" => {
            let browser = browser.ok_or("该插件没有声明 browserSession")?;
            open_login_window(&app, &provider_id, &spec.plugin_id, &browser)?;
            Ok(json!({ "status": "opened" }))
        }
        "syncSession" => {
            let browser = browser.ok_or("该插件没有声明 browserSession")?;
            let window = app
                .get_webview_window(&login_window_label(&provider_id))
                .ok_or("找不到插件登录窗口，请先打开登录窗口")?;
            refresh_and_save_browser_session(&window, &browser, &spec, "sync").await
        }
        "clearSession" => {
            plugin_secrets::clear_session(&spec)?;
            reset_login_webview_profile(&app, &provider_id, &spec.plugin_id)?;
            Ok(json!({ "status": "cleared" }))
        }
        other => {
            plugin_runtime::invoke(
                &spec,
                &profile,
                "action",
                json!({ "action": other }),
                plugin_runtime::DEFAULT_INVOKE_TIMEOUT,
                |_| {},
            )
            .await
        }
    }
}

pub(crate) async fn refresh_browser_session_before_runtime(
    app: &tauri::AppHandle,
    state: &RuntimeState,
    provider_id: &str,
    spec: &PluginRuntimeSpec,
) -> Result<(), String> {
    let browser = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .browser_for_provider(provider_id);
    // 普通 API/无认证插件没有浏览器会话，实时识别与录音的共用前置检查应直接放行。
    let Some(browser) = browser else {
        return Ok(());
    };
    if !requires_capture(&browser) {
        return Ok(());
    }
    let window = ensure_login_window(app, provider_id, &spec.plugin_id, &browser, false)?;
    refresh_and_save_browser_session(&window, &browser, spec, "auto-sync")
        .await
        .map(|_| ())
        .map_err(|error| {
            format!("浏览器临时会话自动续期失败：{error}。请打开登录窗口确认登录状态后重试")
        })
}

pub(crate) async fn refresh_browser_session_before_recording(
    app: &tauri::AppHandle,
    state: &RuntimeState,
    model_id: &str,
) -> Result<(), String> {
    let target = {
        let registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败".to_string())?;
        let Some(provider_id) = registry.provider_id_for_model(model_id) else {
            return Ok(());
        };
        let spec = registry.runtime_for_provider(&provider_id)?;
        spec.map(|spec| (provider_id, spec))
    };
    let Some((provider_id, spec)) = target else {
        return Ok(());
    };
    refresh_browser_session_before_runtime(app, state, &provider_id, &spec).await
}

async fn refresh_and_save_browser_session(
    window: &WebviewWindow,
    browser: &PluginBrowserSessionManifest,
    spec: &PluginRuntimeSpec,
    trace_scope: &str,
) -> Result<Value, String> {
    let sync_started_ms = now_epoch_ms();
    let trace = |_message: &str| {};
    let capture_status = |cookies: &[Value]| -> Result<(), String> {
        validate_capture_for_sync(browser, cookies, sync_started_ms, now_epoch_ms())
    };
    if trace_scope == "auto-sync" {
        let cookies = read_browser_cookies(window, browser)?;
        if missing_required_cookies(&cookies, browser).is_empty()
            && capture_status(&cookies).is_ok()
        {
            trace("reuse recently refreshed capture");
            return save_protected_browser_session(spec, cookies);
        }
    }
    trace(&format!(
        "start required=[{}] allowedUrls={}",
        browser.required_cookie_names.join(","),
        browser.allowed_urls.len()
    ));
    let cookies = capture_browser_session_cookie_list(window, browser, trace).await?;
    let cookie_count = cookies.len();
    let result = save_protected_browser_session(spec, cookies)?;
    trace(&format!("saved cookieCount={cookie_count}"));
    Ok(result)
}

/// 供原生端独立登录子进程在后台静默续期 `captured_url_cookie` / `auto-sync` 插件会话。
pub(crate) async fn refresh_browser_session_silent_in(
    window: &WebviewWindow,
    browser: &PluginBrowserSessionManifest,
) -> Result<(usize, Value), String> {
    let sync_started_ms = now_epoch_ms();
    let capture_status = |cookies: &[Value]| -> Result<(), String> {
        validate_capture_for_sync(browser, cookies, sync_started_ms, now_epoch_ms())
    };
    let existing = read_browser_cookies(window, browser)?;
    let cookies = if !existing.is_empty()
        && missing_required_cookies(&existing, browser).is_empty()
        && capture_status(&existing).is_ok()
    {
        existing
    } else {
        capture_browser_session_cookie_list(window, browser, |_| {}).await?
    };
    let cookie_count = cookies.len();
    Ok((
        cookie_count,
        json!({ "cookies": cookies, "capturedAtMs": now_epoch_ms() }),
    ))
}

fn read_browser_cookies(
    window: &WebviewWindow,
    browser: &PluginBrowserSessionManifest,
) -> Result<Vec<Value>, String> {
    let mut cookies = HashMap::new();
    for value in &browser.allowed_urls {
        let url = url::Url::parse(value).map_err(|error| error.to_string())?;
        for cookie in window
            .cookies_for_url(url)
            .map_err(|error| error.to_string())?
        {
            let domain = cookie.domain().unwrap_or_default().to_string();
            let path = cookie.path().unwrap_or("/").to_string();
            cookies.insert(
                format!("{}|{}|{}", cookie.name(), domain, path),
                json!({
                    "name": cookie.name(),
                    "value": cookie.value(),
                    "domain": domain,
                    "path": path,
                    "httpOnly": cookie.http_only(),
                    "secure": cookie.secure(),
                }),
            );
        }
    }
    Ok(cookies.into_values().collect())
}

fn browser_cookie_names(cookies: &[Value]) -> Vec<String> {
    let mut names = cookies
        .iter()
        .filter_map(|cookie| cookie.get("name").and_then(Value::as_str))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    names
}

fn missing_required_cookies(
    cookies: &[Value],
    browser: &PluginBrowserSessionManifest,
) -> Vec<String> {
    let cookie_names = cookies
        .iter()
        .filter_map(|cookie| cookie.get("name").and_then(Value::as_str))
        .collect::<HashSet<_>>();
    browser
        .required_cookie_names
        .iter()
        .filter(|name| !cookie_names.contains(name.as_str()))
        .cloned()
        .collect()
}

fn save_protected_browser_session(
    spec: &PluginRuntimeSpec,
    cookies: Vec<Value>,
) -> Result<Value, String> {
    let cookie_count = cookies.len();
    plugin_secrets::save_session(
        spec,
        &json!({ "cookies": cookies, "capturedAtMs": now_epoch_ms() }),
    )?;
    Ok(json!({
        "status": "saved",
        "message": format!("已保护 {cookie_count} 个 Cookie，登录会话已验证。"),
        "cookieCount": cookie_count,
        "protected": true
    }))
}

fn open_login_window(
    app: &tauri::AppHandle,
    provider_id: &str,
    plugin_id: &str,
    browser: &PluginBrowserSessionManifest,
) -> Result<(), String> {
    ensure_login_window(app, provider_id, plugin_id, browser, true).map(|_| ())
}

async fn capture_browser_session_cookie_list<F>(
    window: &WebviewWindow,
    browser: &PluginBrowserSessionManifest,
    mut trace: F,
) -> Result<Vec<Value>, String>
where
    F: FnMut(&str),
{
    let sync_started_ms = now_epoch_ms();
    let capture_status = |cookies: &[Value]| -> Result<(), String> {
        validate_capture_for_sync(browser, cookies, sync_started_ms, now_epoch_ms())
    };
    if let Some(script) = browser.initialization_script.as_deref() {
        trace("eval initialization script");
        window.eval(script).map_err(|error| error.to_string())?;
        let timeout_ms = if requires_capture(browser) {
            CAPTURE_SYNC_TIMEOUT_MS
        } else {
            BROWSER_SYNC_TIMEOUT_MS
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            let cookies = read_browser_cookies(window, browser)?;
            let missing = missing_required_cookies(&cookies, browser);
            let capture_result = capture_status(&cookies).err().unwrap_or_default();
            trace(&format!(
                "poll cookies={} names=[{}] missing=[{}]{}",
                cookies.len(),
                browser_cookie_names(&cookies).join(","),
                missing.join(","),
                if capture_result.is_empty() {
                    String::new()
                } else {
                    format!(" capture={capture_result}")
                }
            ));
            if !cookies.is_empty() && missing.is_empty() && capture_status(&cookies).is_ok() {
                break;
            }
            if std::time::Instant::now() >= deadline {
                trace("poll timeout");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
    let cookies = read_browser_cookies(window, browser)?;
    trace(&format!(
        "final cookies={} names=[{}]",
        cookies.len(),
        browser_cookie_names(&cookies).join(",")
    ));
    if cookies.is_empty() {
        trace("failed: no cookies");
        return Err("未读取到允许域名的 Cookie，请确认已完成登录".into());
    }
    let missing = missing_required_cookies(&cookies, browser);
    if !missing.is_empty() {
        trace(&format!(
            "failed: missing required cookies [{}]",
            missing.join(",")
        ));
        return Err(format!(
            "登录会话未完整，缺少必要 Cookie：{}。请在登录窗口中确认账号已登录、等待页面加载完成后再次获取登录会话",
            missing.join("、")
        ));
    }
    if let Err(reason) = capture_status(&cookies) {
        trace(&format!("failed: invalid captured URL cookie [{reason}]"));
        return Err(format!(
            "浏览器临时会话凭据尚未刷新完成：{reason}。请等待页面完全加载后重试"
        ));
    }
    Ok(cookies)
}

pub(crate) async fn capture_browser_session_cookies(
    window: &WebviewWindow,
    browser: &PluginBrowserSessionManifest,
) -> Result<(usize, Value), String> {
    let cookies = capture_browser_session_cookie_list(window, browser, |_| {}).await?;
    let count = cookies.len();
    Ok((count, json!({ "cookies": cookies, "capturedAtMs": now_epoch_ms() })))
}

fn ensure_login_window(
    app: &tauri::AppHandle,
    provider_id: &str,
    plugin_id: &str,
    browser: &PluginBrowserSessionManifest,
    visible: bool,
) -> Result<WebviewWindow, String> {
    let label = login_window_label(provider_id);
    if let Some(window) = app.get_webview_window(&label) {
        if visible {
            window.show().map_err(|error| error.to_string())?;
            window.set_focus().map_err(|error| error.to_string())?;
        }
        return Ok(window);
    }
    crate::providers::plugin::validate_id("插件", plugin_id)?;
    let data_dir = crate::application::data_root::data_root(app)?
        .join("plugin-webviews")
        .join(plugin_id);
    build_login_window_in(app, &label, data_dir, browser, visible)
}

pub(crate) fn build_login_window_in(
    app: &tauri::AppHandle,
    label: &str,
    data_dir: std::path::PathBuf,
    browser: &PluginBrowserSessionManifest,
    visible: bool,
) -> Result<WebviewWindow, String> {
    fn registrable_domain(host: &str) -> Option<String> {
        const MULTI_PART_PUBLIC_SUFFIXES: &[&str] = &[
            "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "ac.cn", "co.uk", "org.uk",
            "ac.uk", "co.jp", "ne.jp", "or.jp", "com.au", "com.hk", "com.tw", "com.sg",
            "co.kr", "com.br",
        ];
        let parts: Vec<&str> = host.split('.').filter(|p| !p.is_empty()).collect();
        if parts.len() < 2 {
            return None;
        }
        let last_two = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
        if MULTI_PART_PUBLIC_SUFFIXES.contains(&last_two.as_str()) {
            if parts.len() >= 3 {
                Some(format!("{}.{}", parts[parts.len() - 3], last_two))
            } else {
                None
            }
        } else {
            Some(last_two)
        }
    }

    let url = url::Url::parse(&browser.login_url).map_err(|error| error.to_string())?;
    let mut allowed_hosts: Vec<String> = Vec::new();
    if let Some(host) = url.host_str() {
        allowed_hosts.push(host.to_ascii_lowercase());
    }
    for allowed_url in &browser.allowed_urls {
        if let Ok(parsed) = url::Url::parse(allowed_url) {
            if let Some(host) = parsed.host_str() {
                allowed_hosts.push(host.to_ascii_lowercase());
            }
        }
    }
    if let Some(capture) = browser.captured_url_cookie.as_ref() {
        let host = capture.url.host.trim().to_ascii_lowercase();
        if !host.is_empty() {
            allowed_hosts.push(host);
        }
    }
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url))
        .title(browser.window_title.as_deref().unwrap_or(crate::i18n::tr3("供应商登录", "服務商登入", "Provider Sign In")))
        .inner_size(1200.0, 860.0)
        .resizable(true)
        .focused(visible)
        .visible(visible)
        .decorations(true)
        .data_directory(data_dir)
        .on_navigation(move |target| {
            let scheme = target.scheme();
            if scheme == "about" {
                return target.as_str() == "about:blank";
            }
            if scheme != "https" {
                return false;
            }
            let Some(host) = target.host_str() else {
                return false;
            };
            let host = host.to_ascii_lowercase();
            allowed_hosts.iter().any(|allowed| {
                if host == *allowed {
                    return true;
                }
                // 允许同主域下的根域与 OAuth/SSO 子域（如 login.example.com <-> example.com / auth.example.com）。
                let Some(root) = registrable_domain(allowed) else {
                    return false;
                };
                host == root || host.ends_with(&format!(".{root}"))
            })
        });
    #[cfg(windows)]
    {
        builder = builder.scroll_bar_style(tauri::webview::ScrollBarStyle::FluentOverlay);
    }
    if let Some(user_agent) = browser.user_agent.as_deref() {
        builder = builder.user_agent(user_agent);
    }
    if let Some(script) = browser.initialization_script.as_deref() {
        builder = builder.initialization_script(script);
    }
    builder.build().map_err(|error| error.to_string())
}

fn reset_login_webview_profile(
    app: &tauri::AppHandle,
    provider_id: &str,
    plugin_id: &str,
) -> Result<(), String> {
    crate::providers::plugin::validate_id("插件", plugin_id)?;
    if let Some(window) = app.get_webview_window(&login_window_label(provider_id)) {
        window.close().map_err(|error| error.to_string())?;
    }

    let data_dir = crate::application::data_root::data_root(app)?
        .join("plugin-webviews")
        .join(plugin_id);
    if data_dir.exists() {
        std::fs::remove_dir_all(&data_dir)
            .map_err(|error| format!("清除插件登录浏览数据失败：{error}"))?;
    }
    Ok(())
}

fn login_window_label(provider_id: &str) -> String {
    format!(
        "plugin-login-{}",
        provider_id
            .chars()
            .map(|character| if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            })
            .collect::<String>()
    )
}

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sayit_args_resolve_relative_paths_and_ignore_other_inputs() {
        let root = std::env::temp_dir().join(format!("sayit-import-args-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let package = root.join("demo.SAYIT");
        std::fs::write(&package, b"package").unwrap();

        let paths = sayit_paths_from_args(
            &[
                "say-it.exe".into(),
                "demo.SAYIT".into(),
                "missing.sayit".into(),
                "notes.txt".into(),
            ],
            &root,
        );

        assert_eq!(
            paths,
            vec![package
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned()]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sayit_args_deduplicate_the_same_file() {
        let root = std::env::temp_dir().join(format!("sayit-import-args-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let package = root.join("demo.sayit");
        std::fs::write(&package, b"package").unwrap();

        let value = package.to_string_lossy().into_owned();
        let paths = sayit_paths_from_args(&[value.clone(), value], &root);

        assert_eq!(paths.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn collect_models_in_use_resolves_default_and_profile_smart_providers() {
        let mut settings = crate::application::settings::AppSettings::default();
        settings.dictation_prefs = serde_json::json!({
            "asrModel": "qwen-audio-3.1-asr-flash-streaming",
            "smartProcessingEnabled": true,
            "smartLlmProviderId": "default",
        });
        let mut providers = crate::providers::ProviderSettings::default();
        providers.defaults.llm = "local-polish-default".into();
        let mut active_profile = crate::state::DictationProfile::default();
        active_profile.enabled = true;
        active_profile.processing_mode = crate::state::ProfileProcessingMode::SmartOnly;
        active_profile.smart_llm_provider_id = Some("local-polish-4b".into());
        let mut raw_profile = crate::state::DictationProfile::default();
        raw_profile.enabled = true;
        raw_profile.processing_mode = crate::state::ProfileProcessingMode::Raw;
        raw_profile.smart_llm_provider_id = Some("unused-raw-polish".into());

        let in_use = collect_models_in_use(&settings, &[active_profile, raw_profile], &providers);
        assert!(in_use.contains("local-polish-default"));
        assert!(in_use.contains("local-polish-4b"));
        assert!(!in_use.contains("default"));
        assert!(!in_use.contains("unused-raw-polish"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn opened_file_urls_keep_only_existing_sayit_packages() {
        let root = std::env::temp_dir().join(format!("sayit-opened-urls-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let package = root.join("模型 包.sayit");
        std::fs::write(&package, b"test").unwrap();
        let other = root.join("说明.txt");
        std::fs::write(&other, b"test").unwrap();

        let urls = [
            url::Url::from_file_path(&package).unwrap(),
            url::Url::from_file_path(&other).unwrap(),
        ];
        let paths = urls
            .iter()
            .filter_map(|url| url.to_file_path().ok())
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let resolved = sayit_paths_from_args(&paths, Path::new("/"));

        assert_eq!(
            resolved,
            vec![package
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned()]
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
