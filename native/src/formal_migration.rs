use crate::application::{Preferences, Recognition};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub(crate) const MARKER: &str = "formal_preferences_import_v20";
const FORMAL_V20_BACKFILL: &str = "formal_preferences_import_v20_backfill";
const FORMAL_V19_BACKFILL: &str = "formal_preferences_import_v19_backfill";
const PRIVACY_POLISH_V18_IMPORTED: &str = "formal_preferences_import_privacy_polish_v18";
const PROFILES_RULES_V17_IMPORTED: &str = "formal_preferences_import_profiles_rules_v17";
const CONTEXT_BLOCKED_V16_IMPORTED: &str = "formal_preferences_import_context_blocked_v16";
const INJECT_METHOD_V15_IMPORTED: &str = "formal_preferences_import_inject_method_v15";
const TRIGGERS_V14_IMPORTED: &str = "formal_preferences_import_triggers_v14";
const HISTORY_PREFS_IMPORTED: &str = "formal_preferences_import_history_prefs_v13";
const DEFAULT_LLM_IMPORTED: &str = "formal_preferences_import_v11";
const INDICATOR_IMPORTED: &str = "formal_preferences_import_v10";
const ROUTES_IMPORTED: &str = "formal_preferences_import_v9";
const BASE_IMPORTED: &str = "formal_preferences_import_v8";
const PREVIOUS_MARKER: &str = "formal_preferences_import_v7";
const PENDING_PLUGIN_ROUTES_KEY: &str = "formal_pending_plugin_routes_v1";
const UPGRADE_NOTICE_KEY: &str = "native_upgrade_notice_pending_v1";
/// 正式版 `app_settings.schemaVersion` v11 将麦克风保活默认从 60 秒提升至 10 分钟（600_000 ms），
/// 并将此前旧配置中的 0（关闭）与 60_000 ms 一并归一化为 10 分钟。
const MIC_KEEP_ALIVE_SCHEMA_VERSION: u64 = 11;

static PENDING_MIGRATION_NOTICE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) struct ImportedMigration {
    pub(crate) prefs: Preferences,
    pub(crate) storage_items: Vec<(String, String)>,
}

pub(crate) fn take_migration_notice() -> Option<String> {
    PENDING_MIGRATION_NOTICE
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
}

fn set_migration_notice(notice: Option<String>) {
    if let Ok(mut slot) = PENDING_MIGRATION_NOTICE.lock() {
        *slot = notice;
    }
}

fn should_arm_upgrade_notice(
    is_beta: bool,
    had_native_prefs: bool,
    had_formal_state: bool,
    is_first_webview_to_native: bool,
    needs_setup: bool,
) -> bool {
    !is_beta && !had_native_prefs && had_formal_state && is_first_webview_to_native && !needs_setup
}

pub(crate) fn has_pending_upgrade_notice() -> bool {
    matches!(
        crate::settings::storage_get_item(UPGRADE_NOTICE_KEY),
        Ok(Some(v)) if v.trim() == "1"
    )
}

pub(crate) fn dismiss_upgrade_notice() {
    let _ = crate::settings::storage_remove_item(UPGRADE_NOTICE_KEY);
}

const ADDABLE_OFFICIAL_ASR_PROVIDERS: [(&str, &str); 5] = [
    ("llm-deepseek", "deepseek"),
    ("llm-mimo", "mimo"),
    ("llm-bigmodel", "bigmodel"),
    ("llm-minimax", "minimax"),
    ("llm-gemini", "gemini"),
];

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(default)]
struct PendingPluginRoutes {
    default_llm: Option<(String, String)>,
    task_llms: std::collections::BTreeMap<String, (String, String)>,
    caption_llm: Option<(String, String)>,
    caption_dedicated: Option<(Option<String>, String)>,
    asr: std::collections::BTreeMap<Recognition, (Option<String>, String)>,
    ocr: Option<(Option<String>, String)>,
    ocr_legacy_approved: Vec<String>,
    extra_local_asr: std::collections::BTreeMap<Recognition, String>,
    profile_asr: std::collections::BTreeMap<String, (Option<String>, String)>,
    profile_llm: std::collections::BTreeMap<String, (String, String)>,
    grant_online_context: bool,
}

impl PendingPluginRoutes {
    fn is_empty(&self) -> bool {
        self.default_llm.is_none()
            && self.task_llms.is_empty()
            && self.caption_llm.is_none()
            && self.caption_dedicated.is_none()
            && self.asr.is_empty()
            && self.ocr.is_none()
            && self.ocr_legacy_approved.is_empty()
            && self.extra_local_asr.is_empty()
            && self.profile_asr.is_empty()
            && self.profile_llm.is_empty()
            && !self.grant_online_context
    }
}

pub(crate) fn import_once(
    current: Option<&Preferences>,
    fresh: &Preferences,
) -> Result<Option<ImportedMigration>, String> {
    set_migration_notice(None);
    if crate::settings::storage_get_item(MARKER)?.is_some() {
        return Ok(None);
    }
    let import_inject_method_v15 =
        crate::settings::storage_get_item(INJECT_METHOD_V15_IMPORTED)?.is_none();
    let import_context_blocked_v16 =
        crate::settings::storage_get_item(CONTEXT_BLOCKED_V16_IMPORTED)?.is_none();
    let import_v17 =
        crate::settings::storage_get_item(PROFILES_RULES_V17_IMPORTED)?.is_none();
    let import_v18 =
        crate::settings::storage_get_item(PRIVACY_POLISH_V18_IMPORTED)?.is_none();
    let import_v19 =
        crate::settings::storage_get_item(FORMAL_V19_BACKFILL)?.is_none();
    let import_v20 =
        crate::settings::storage_get_item(FORMAL_V20_BACKFILL)?.is_none();
    let Some(mut state) = read_formal_state()? else {
        // 从未安装正式版的早期测试版 Windows 老用户：若本地配置曾落盘为 paste=false，一次性恢复默认粘贴模式。
        if import_inject_method_v15
            && cfg!(windows)
            && let Some(existing) = current
            && !existing.paste
        {
            let mut repaired = existing.clone();
            repaired.paste = true;
            return Ok(Some(ImportedMigration {
                prefs: repaired,
                storage_items: marker_entries("v20"),
            }));
        }
        mark_all_markers("no-formal-state")?;
        return Ok(None);
    };
    // 在剥离/归一化任何字段前，先把 schemaVersion < 4 的明文凭据与 OBS 密码安全写入加密凭据库（仅目标键为空时写入）。
    if !crate::identity::IS_BETA
        && let Some(cred_dir) = crate::services::directory()
    {
        let _ = migrate_legacy_plaintext_credentials(&cred_dir, &state);
    }
    normalize_legacy_formal_state(&mut state);

    let active_dir = crate::settings_ext::cached_effective_data_dir()
        .or_else(crate::settings_ext::effective_data_dir);
    let had_native_prefs = current.is_some();
    let current = current.cloned().unwrap_or_else(|| fresh.clone());
    let current_value =
        serde_json::to_value(&current).map_err(|e| format!("当前偏好编码失败：{e}"))?;
    let fresh_value = serde_json::to_value(fresh).map_err(|e| format!("默认偏好编码失败：{e}"))?;
    let mut target = current_value.clone();
    let import_triggers_v14 =
        crate::settings::storage_get_item(TRIGGERS_V14_IMPORTED)?.is_none();
    let import_history_prefs =
        crate::settings::storage_get_item(HISTORY_PREFS_IMPORTED)?.is_none();
    let import_llm = crate::settings::storage_get_item(DEFAULT_LLM_IMPORTED)?.is_none();
    let has_v7_marker = crate::settings::storage_get_item(PREVIOUS_MARKER)?.is_some();
    let base_unimported = crate::settings::storage_get_item(BASE_IMPORTED)?.is_none();
    let is_first_webview_to_native = !had_native_prefs
        && import_v19
        && import_v20
        && import_v18
        && import_v17
        && import_inject_method_v15
        && base_unimported
        && !has_v7_marker;
    if import_llm && crate::settings::storage_get_item(INDICATOR_IMPORTED)?.is_none() {
        if crate::settings::storage_get_item(ROUTES_IMPORTED)?.is_none() {
            if base_unimported {
                apply_mapping_for_active_dir(
                    &mut target,
                    &current_value,
                    &fresh_value,
                    &state,
                    active_dir.as_deref(),
                );
                repair_v7_cloud_asr(&mut target, &fresh_value, &state, has_v7_marker);
            }
            copy_transcription_model(&mut target, &current_value, &fresh_value, &state);
        }
        copy_indicator(&mut target, &current_value, &fresh_value, &state);
    }
    if import_history_prefs {
        copy_history_prefs(&mut target, &current_value, &fresh_value, &state);
    }
    if import_inject_method_v15 {
        copy_v15_overlay_fields(&mut target, &current_value, &fresh_value, &state);
    }
    if import_v17 {
        copy_v17_backfill(&mut target, &current_value, &fresh_value, &state);
    }
    if import_v18 {
        copy_v18_privacy_polish_and_assistant(&mut target, &current_value, &fresh_value, &state);
    }
    if import_v19 {
        copy_v19_backfill(&mut target, &current_value, &fresh_value, &state);
    }
    if import_v20 {
        copy_v20_backfill(&mut target, &current_value, &fresh_value, &state);
    }
    let mut imported: Preferences =
        serde_json::from_value(target).map_err(|e| format!("正式版偏好迁移失败：{e}"))?;
    if is_first_webview_to_native {
        copy_default_llm(&mut imported, &state);
    }
    if import_triggers_v14 {
        repair_v14_shortcuts_and_triggers(&mut imported, &current, fresh, &state);
    }
    if import_inject_method_v15 {
        repair_v15_inject_method(&mut imported, &state);
    }
    if import_context_blocked_v16
        && current.context_blocked_apps == fresh.context_blocked_apps
        && let Some(apps) = state
            .pointer("/app_settings/dictationPrefs/activeAppContextBlockedApps")
            .and_then(Value::as_array)
    {
        imported.extend_context_blocks(apps.iter().filter_map(Value::as_str));
    }
    if import_v17 {
        repair_v17_profiles_and_rules(&mut imported, &current, &state);
    }
    if import_v19 {
        // 就地升级时避免将当前目录的 `models` 写死到 `prefs.models`，确保后续迁移数据目录可动态发现。
        if is_in_place_formal_upgrade(&state, active_dir.as_deref())
            && !imported.models.is_empty()
            && state
                .get("_formal_models_dir")
                .and_then(Value::as_str)
                .is_some_and(|formal_models| {
                    same_canonical_dir(Path::new(&imported.models), Path::new(formal_models))
                        || path_matches_str(&imported.models, formal_models)
                })
        {
            imported.models.clear();
        }
        if !crate::identity::IS_BETA
            && let Some(cred_dir) = crate::services::directory()
        {
            let _ = migrate_obs_overlay_token(&cred_dir, &state);
        }
        if let Some(target_dir) = active_dir.as_deref() {
            if let Some(formal_root) = state.get("_formal_root_dir").and_then(Value::as_str) {
                let _ = migrate_mcp_config(Path::new(formal_root), target_dir);
            }
            let _ = migrate_disabled_formal_plugins(target_dir, &state);
        }
    }
    let mut pending_plugin_routes_encoded: Option<String> = None;
    if import_v20 {
        imported.sync_provider_services_preserving_unscanned();
        if let Some(dir) = crate::services::directory()
            && let Ok(discovered) = crate::services::scan_saved_keys_in_vault(&dir, &imported)
            && !discovered.is_empty()
        {
            crate::services::apply_discovered_saved_keys_initial(&mut imported, &discovered);
        }
        grant_migrated_online_context(&mut imported, &state, is_first_webview_to_native);
        grant_migrated_assistant_vision(&mut imported, &state, is_first_webview_to_native);
        if imported != current {
            imported.sync_vision_enabled_state();
        }
        let pending =
            collect_pending_plugin_routes(&state, &imported, is_first_webview_to_native);
        if !pending.is_empty()
            && let Ok(encoded) = serde_json::to_string(&pending)
        {
            pending_plugin_routes_encoded = Some(encoded);
        }
        if imported.expression.trim().is_empty()
            && let Some(formal_root) = state.get("_formal_root_dir").and_then(Value::as_str)
            && let Some(active_expr) =
                crate::history_db::read_formal_active_expression(Path::new(formal_root))
        {
            imported.expression = active_expr;
        }
        if let Some(target_dir) = active_dir.as_deref()
            && let Some(formal_root) = state.get("_formal_root_dir").and_then(Value::as_str)
        {
            let report = migrate_custom_cue_audio(
                Path::new(formal_root),
                target_dir,
                &mut imported.cues.tones,
            );
            if let Some(notice) = report.user_notice() {
                set_migration_notice(Some(notice));
            }
        }
    }
    if imported == current {
        let mut items = marker_entries("no-compatible-settings");
        if let Some(encoded) = pending_plugin_routes_encoded {
            items.push((PENDING_PLUGIN_ROUTES_KEY.into(), encoded));
        }
        crate::settings::storage_set_items_atomic(&items)
            .map_err(|e| format!("迁移标记写入失败：{e}"))?;
        return Ok(None);
    }
    let mut storage_items = marker_entries("v20");
    if let Some(encoded) = pending_plugin_routes_encoded {
        storage_items.push((PENDING_PLUGIN_ROUTES_KEY.into(), encoded));
    }
    if should_arm_upgrade_notice(
        crate::identity::IS_BETA,
        had_native_prefs,
        true,
        is_first_webview_to_native,
        imported.needs_setup,
    ) {
        storage_items.push((UPGRADE_NOTICE_KEY.into(), "1".into()));
    }
    Ok(Some(ImportedMigration {
        prefs: imported,
        storage_items,
    }))
}

fn marker_entries(marker_value: &str) -> Vec<(String, String)> {
    vec![
        (BASE_IMPORTED.into(), "v8".into()),
        (ROUTES_IMPORTED.into(), "v9".into()),
        (INDICATOR_IMPORTED.into(), "v10".into()),
        (DEFAULT_LLM_IMPORTED.into(), "v11".into()),
        (HISTORY_PREFS_IMPORTED.into(), "v13".into()),
        (TRIGGERS_V14_IMPORTED.into(), "v14".into()),
        (INJECT_METHOD_V15_IMPORTED.into(), "v15".into()),
        (CONTEXT_BLOCKED_V16_IMPORTED.into(), "v16".into()),
        (PROFILES_RULES_V17_IMPORTED.into(), "v17".into()),
        (PRIVACY_POLISH_V18_IMPORTED.into(), "v18".into()),
        (FORMAL_V19_BACKFILL.into(), "v19".into()),
        (FORMAL_V20_BACKFILL.into(), "v20".into()),
        (MARKER.into(), marker_value.into()),
    ]
}

fn mark_all_markers(marker_value: &str) -> Result<(), String> {
    crate::settings::storage_set_items_atomic(&marker_entries(marker_value))
        .map_err(|e| format!("迁移标记写入失败：{e}"))
}

/// 在首次 `Packages::Scan` 填充 `p.extensions` 后调用，把迁移阶段暂存的插件 LLM/ASR/OCR
/// 与额外本地模型包 ASR 路由结合真实扩展摘要写回 `p.selection` / `p.ocr_model`；全部完成后自动清理暂存键。
pub(crate) fn apply_pending_plugin_routes(p: &mut crate::application::Preferences) -> bool {
    let raw = match crate::settings::storage_get_item(PENDING_PLUGIN_ROUTES_KEY) {
        Ok(Some(raw)) if !raw.trim().is_empty() => raw,
        Ok(Some(_)) => {
            let _ = crate::settings::storage_remove_item(PENDING_PLUGIN_ROUTES_KEY);
            return false;
        }
        _ => return false,
    };
    let mut pending: PendingPluginRoutes = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => {
            let _ = crate::settings::storage_remove_item(PENDING_PLUGIN_ROUTES_KEY);
            return false;
        }
    };
    if pending.is_empty() {
        let _ = crate::settings::storage_remove_item(PENDING_PLUGIN_ROUTES_KEY);
        return false;
    }
    let before_pending = pending.clone();
    let extra_packs = crate::packs::installed_extra_packs();
    let changed = apply_pending_plugin_routes_inner(p, &mut pending, &extra_packs);
    if pending.is_empty() {
        let _ = crate::settings::storage_remove_item(PENDING_PLUGIN_ROUTES_KEY);
    } else if pending != before_pending
        && let Ok(encoded) = serde_json::to_string(&pending)
    {
        let _ = crate::settings::storage_set_item(PENDING_PLUGIN_ROUTES_KEY, &encoded);
    }
    changed
}

fn find_plugin_llm_route(p: &Preferences, plugin_id: &str, model: &str) -> Option<String> {
    p.extensions
        .iter()
        .find(|ext| ext.id == plugin_id)
        .filter(|ext| {
            p.resolved_plugin_llm_models(ext)
                .iter()
                .any(|m| m.id == model)
        })
        .map(|ext| format!("plugin:{}:{}:{}", ext.id, ext.digest, model))
}

fn apply_pending_plugin_routes_inner(
    p: &mut Preferences,
    pending: &mut PendingPluginRoutes,
    extra_packs: &[crate::packs::ExtraPack],
) -> bool {
    use crate::application::ExecutionMode;
    use crate::services::{DEFAULT_MODEL, DICTATION_POLISH};
    let mut changed = false;

    if let Some((pid, model)) = pending.default_llm.clone() {
        if p.execution == ExecutionMode::Local || p.selection.routes.contains_key(DEFAULT_MODEL) {
            pending.default_llm = None;
        } else if let Some(route) = find_plugin_llm_route(p, &pid, &model) {
            p.selection.routes.insert(DEFAULT_MODEL.into(), route);
            pending.default_llm = None;
            changed = true;
        }
    }

    let task_keys: Vec<String> = pending.task_llms.keys().cloned().collect();
    for route_key in task_keys {
        let Some((pid, model)) = pending.task_llms.get(&route_key).cloned() else {
            continue;
        };
        if p.execution == ExecutionMode::Local || p.selection.routes.contains_key(&route_key) {
            pending.task_llms.remove(&route_key);
        } else if let Some(route) = find_plugin_llm_route(p, &pid, &model) {
            p.selection.routes.insert(route_key.clone(), route);
            pending.task_llms.remove(&route_key);
            changed = true;
        }
    }

    if let Some((pid, model)) = pending.caption_llm.clone() {
        if p.execution == ExecutionMode::Local || p.selection.caption_route.is_some() {
            pending.caption_llm = None;
        } else if let Some(route) = find_plugin_llm_route(p, &pid, &model) {
            p.selection.caption_route = Some(route);
            p.selection.shared_translation = false;
            pending.caption_llm = None;
            changed = true;
        }
    }

    if let Some((opt_pid, model)) = pending.caption_dedicated.clone() {
        if p.execution == ExecutionMode::Local || p.selection.caption_route.is_some() {
            pending.caption_dedicated = None;
        } else if let Some(ext) = p.extensions.iter().find(|ext| {
            opt_pid.as_deref().is_none_or(|id| ext.id == id)
                && ext
                    .models
                    .iter()
                    .any(|m| m.category == "translation" && m.id == model)
        }) {
            p.selection.caption_route = Some(format!("plugin:{}:{}:{}", ext.id, ext.digest, model));
            p.selection.shared_translation = false;
            pending.caption_dedicated = None;
            changed = true;
        }
    }

    let asr_usages: Vec<Recognition> = pending.asr.keys().copied().collect();
    for usage in asr_usages {
        let Some((opt_pid, model)) = pending.asr.get(&usage).cloned() else {
            continue;
        };
        if p.execution == ExecutionMode::Local || p.selection.online_asr.contains_key(&usage) {
            pending.asr.remove(&usage);
        } else if let Some(ext) = p.extensions.iter().find(|ext| {
            opt_pid.as_deref().is_none_or(|id| ext.id == id)
                && ext.models.iter().any(|m| {
                    matches!(m.category.as_str(), "file" | "realtime")
                        && m.id == model
                        && (m.scenes.is_empty()
                            || crate::engine::cloud::scene_matches(&m.scenes, usage))
                })
        }) {
            p.selection.extra_local_asr.remove(&usage);
            p.selection
                .online_asr
                .insert(usage, format!("plugin:{}:{}:{}", ext.id, ext.digest, model));
            pending.asr.remove(&usage);
            changed = true;
        } else if p.execution != ExecutionMode::Cloud
            && !p.selection.extra_local_asr.contains_key(&usage)
            && let Some(pack) = extra_packs.iter().find(|pack| {
                pack.kind() == crate::packs::ExtraPackKind::Asr
                    && (pack.manifest.id == model
                        || pack.manifest.models.iter().any(|m| m.id == model))
                    && pack.supports_scene(usage)
            })
        {
            p.select_extra_local_asr(usage, pack.manifest.id.clone());
            pending.asr.remove(&usage);
            changed = true;
        }
    }

    if let Some((opt_pid, model)) = pending.ocr.clone() {
        if !p.ocr_model.trim().is_empty() {
            pending.ocr = None;
            pending.ocr_legacy_approved.clear();
        } else if let Some(ext) = p.extensions.iter().find(|ext| {
            opt_pid.as_deref().is_none_or(|id| ext.id == id)
                && ext.models.iter().any(|m| m.category == "ocr" && m.id == model)
        }) {
            p.ocr_model = format!("plugin:{}:{}:{}", ext.id, ext.digest, model);
            let bound_approval = format!("plugin:{}:{}:{}", ext.id, ext.digest, ext.provider);
            let matches_legacy = |k: &String| {
                k == &ext.provider || k == &ext.id || k == &format!("plugin:{}", ext.id)
            };
            // 仅当正式版明确指定插件 ID 与已扫扩展一致时才将旧裸项绑定为摘要审批，并清理旧裸项。
            let legacy_approved = opt_pid.as_deref() == Some(ext.id.as_str())
                && (pending.ocr_legacy_approved.iter().any(matches_legacy)
                    || p.ocr_approved_providers.iter().any(matches_legacy));
            if legacy_approved {
                p.ocr_approved_providers.retain(|k| !matches_legacy(k));
                if !p.ocr_approved_providers.contains(&bound_approval) {
                    p.ocr_approved_providers.push(bound_approval);
                }
            }
            pending.ocr = None;
            pending.ocr_legacy_approved.clear();
            changed = true;
        }
    } else if !pending.ocr_legacy_approved.is_empty() {
        pending.ocr_legacy_approved.clear();
    }

    let extra_usages: Vec<Recognition> = pending.extra_local_asr.keys().copied().collect();
    for usage in extra_usages {
        let Some(raw_id) = pending.extra_local_asr.get(&usage).cloned() else {
            continue;
        };
        if p.execution == ExecutionMode::Cloud
            || p.selection.extra_local_asr.contains_key(&usage)
            || p.selection.online_asr.contains_key(&usage)
        {
            pending.extra_local_asr.remove(&usage);
        } else if let Some(pack) = extra_packs.iter().find(|pack| {
            pack.kind() == crate::packs::ExtraPackKind::Asr
                && (pack.manifest.id == raw_id
                    || pack.manifest.models.iter().any(|m| m.id == raw_id))
                && pack.supports_scene(usage)
        }) {
            p.select_extra_local_asr(usage, pack.manifest.id.clone());
            pending.extra_local_asr.remove(&usage);
            changed = true;
        }
    }

    let profile_asr_ids: Vec<String> = pending.profile_asr.keys().cloned().collect();
    for prof_id in profile_asr_ids {
        let Some((opt_pid, model)) = pending.profile_asr.get(&prof_id).cloned() else {
            continue;
        };
        let Some(prof) = p.profiles.iter_mut().find(|item| item.id == prof_id) else {
            pending.profile_asr.remove(&prof_id);
            continue;
        };
        if p.execution == ExecutionMode::Local || prof.asr_model.is_some() {
            pending.profile_asr.remove(&prof_id);
        } else if let Some(ext) = p.extensions.iter().find(|ext| {
            opt_pid.as_deref().is_none_or(|id| ext.id == id)
                && ext.models.iter().any(|m| {
                    matches!(m.category.as_str(), "file" | "realtime")
                        && m.id == model
                        && (m.scenes.is_empty()
                            || crate::engine::cloud::scene_matches(&m.scenes, Recognition::Dictation))
                })
        }) {
            prof.asr_model = Some(format!("plugin:{}:{}:{}", ext.id, ext.digest, model));
            pending.profile_asr.remove(&prof_id);
            changed = true;
        } else if p.execution != ExecutionMode::Cloud
            && let Some(pack) = extra_packs.iter().find(|pack| {
                pack.kind() == crate::packs::ExtraPackKind::Asr
                    && (pack.manifest.id == model
                        || pack.manifest.models.iter().any(|m| m.id == model))
                    && pack.supports_scene(Recognition::Dictation)
            })
        {
            prof.asr_model = Some(pack.manifest.id.clone());
            pending.profile_asr.remove(&prof_id);
            changed = true;
        }
    }

    let profile_llm_ids: Vec<String> = pending.profile_llm.keys().cloned().collect();
    for prof_id in profile_llm_ids {
        let Some((pid, model)) = pending.profile_llm.get(&prof_id).cloned() else {
            continue;
        };
        let Some(prof_idx) = p.profiles.iter().position(|item| item.id == prof_id) else {
            pending.profile_llm.remove(&prof_id);
            continue;
        };
        if p.execution == ExecutionMode::Local || p.profiles[prof_idx].llm_route.is_some() {
            pending.profile_llm.remove(&prof_id);
        } else if let Some(route) = find_plugin_llm_route(p, &pid, &model) {
            p.profiles[prof_idx].llm_route = Some(route);
            pending.profile_llm.remove(&prof_id);
            changed = true;
        }
    }

    if changed {
        p.sync_provider_services_preserving_unscanned();
    }

    if pending.grant_online_context {
        if !p.polish
            || p.read_context == crate::context::Permission::Off
            || matches!(p.read_context, crate::context::Permission::Online(_))
        {
            pending.grant_online_context = false;
        } else if let Some(svc) = p.dictation_service().cloned() {
            p.read_context = crate::context::Permission::Online(svc);
            pending.grant_online_context = false;
            changed = true;
        } else if pending.default_llm.is_none()
            && !pending.task_llms.contains_key(DICTATION_POLISH)
        {
            pending.grant_online_context = false;
        }
    }

    changed
}

/// 独立于 v8..v11 的 v15 增量迁移：补迁悬浮球位置、会议录制条位置、字幕鼠标穿透与字幕偏移换算。
fn copy_v15_overlay_fields(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if let Some(pos) = state.pointer("/floating_orb/position")
        && let (Some(x), Some(y)) = (
            pos.get("x")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
            pos.get("y")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["orb", "position"],
            serde_json::json!([x, y]),
        );
    }
    if let Some(pos) = state.get("meeting_bar_position")
        && let (Some(x), Some(y)) = (
            pos.get("x")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
            pos.get("y")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["recorder_position"],
            serde_json::json!([x, y]),
        );
    }
    if let Some(subtitle) = state.pointer("/app_settings/subtitlePrefs") {
        if let Some(ct) = subtitle.get("clickThrough").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["style", "click_through"],
                Value::Bool(ct),
            );
        }
        if let Some(pct) = subtitle
            .get("offsetYPercent")
            .and_then(|v| json_to_clamped_f64(v, -17.0, 20.0))
        {
            let units = (pct * 2.0).round().clamp(-34.0, 40.0) as i64;
            set_if_default(target, current, fresh, &["style", "offset"], Value::from(units));
        }
    }
}

fn repair_v15_inject_method(imported: &mut Preferences, state: &Value) {
    if !cfg!(windows) {
        return;
    }
    // 早期测试版未同步正式版默认粘贴方式，导致大量用户存储落盘为 paste=false（逐字输入），
    // 遇到换行或控制字符即强制回退剪贴板。若正式版未显式配置为 type，则一次性恢复为粘贴模式。
    let formal_is_type = state
        .pointer("/dictation/inject_method")
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("type"));
    if !formal_is_type && !imported.paste {
        imported.paste = true;
    }
}

fn copy_history_prefs(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(history) = state.pointer("/app_settings/historyPrefs") else {
        return;
    };
    copy_bool(
        target,
        current,
        fresh,
        &["history_prefs", "save_audio"],
        history,
        &["saveAudioEnabled"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["history_prefs", "save_smart_input"],
        history,
        &["smartInputRecordingEnabled"],
    );
    copy_u32(
        target,
        current,
        fresh,
        &["history_prefs", "retention_days"],
        history,
        &["retentionDays"],
    );
    let legacy_learning = history
        .get("finalDraftLearningEnabled")
        .and_then(Value::as_bool);
    if history.get("finalDraftObservationEnabled").is_some() {
        copy_bool(
            target,
            current,
            fresh,
            &["history_prefs", "observe_edits"],
            history,
            &["finalDraftObservationEnabled"],
        );
    } else if let Some(enabled) = legacy_learning {
        set_if_default(
            target,
            current,
            fresh,
            &["history_prefs", "observe_edits"],
            Value::Bool(enabled),
        );
    }
    if history.get("correctionLearningEnabled").is_some() {
        copy_bool(
            target,
            current,
            fresh,
            &["history_prefs", "correction_learning"],
            history,
            &["correctionLearningEnabled"],
        );
    } else if let Some(enabled) = legacy_learning {
        set_if_default(
            target,
            current,
            fresh,
            &["history_prefs", "correction_learning"],
            Value::Bool(enabled),
        );
    }
    copy_bool(
        target,
        current,
        fresh,
        &["history_prefs", "cloud_learning"],
        history,
        &["cloudLearningContextEnabled"],
    );
    copy_u32(
        target,
        current,
        fresh,
        &["history_prefs", "learning_retention_days"],
        history,
        &["learningMemoryRetentionDays"],
    );
    if let Some(excluded) = history.get("excludedApps").and_then(Value::as_array) {
        let apps: Vec<Value> = excluded
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_owned()))
            .collect();
        set_if_default(
            target,
            current,
            fresh,
            &["history_prefs", "excluded_apps"],
            Value::Array(apps),
        );
    }
}

fn copy_indicator(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(dict) = state.pointer("/app_settings/dictationPrefs") else {
        return;
    };
    if let Some(position @ ("bottom" | "cursor")) = dict["indicatorPosition"].as_str() {
        set_if_default(
            target,
            current,
            fresh,
            &["indicator_cursor"],
            Value::Bool(position == "cursor"),
        );
    }
    if let Some(visible) = dict["indicatorShowWaveform"].as_bool() {
        set_if_default(
            target,
            current,
            fresh,
            &["indicator_hide_waveform"],
            Value::Bool(!visible),
        );
    }
}

fn repair_v7_cloud_asr(target: &mut Value, fresh: &Value, state: &Value, has_v7_marker: bool) {
    if !has_v7_marker {
        return;
    }
    let Some(raw_model) = value_at(state, &["app_settings", "subtitlePrefs", "asrModel"])
        .and_then(Value::as_str)
    else {
        return;
    };
    let model = crate::engine::cloud::registry::current_asr_model_id(raw_model.trim());
    if !is_supported_online_speech_model(model, Recognition::Captions) {
        return;
    }
    let resolved = resolve_cloud_asr_model_id(state, model);
    let already_online = value_at(target, &["online_asr", "Captions"])
        .and_then(Value::as_str)
        .is_some_and(|value| value == resolved);
    if already_online
        || value_at(target, &["recognition", "Captions"]).and_then(Value::as_str) != Some("FunAsr")
    {
        return;
    }
    if let Some(default) = value_at(fresh, &["recognition", "Captions"]).cloned() {
        set_value(target, &["recognition", "Captions"], default);
    }
    set_value(target, &["online_asr", "Captions"], Value::String(resolved));
}

/// 解析指定目录下的 `data-root.json` 指针，与旧版 v2.2.12 保持语义一致：
/// - 旧版仅检查 `root.is_absolute() && root.is_dir()`（会跟随指向有效目录的符号链接/目录联接点）；
/// - 指向有效目录的绝对路径（含符号链接/联接点）规范化为真实目录返回，保证旧版能用的新版同样能用；
/// - 指针文件异常、相对路径、悬空链接、非目录或目标目录/盘符暂不可访问时返回明确错误，
///   让启动进入只读保护并提示，绝不静默返回 `Ok(None)` 写入 `"no-formal-state"` 标记。
fn resolve_data_root_pointer(base: &Path) -> Result<Option<PathBuf>, String> {
    let pointer_path = base.join("data-root.json");
    match std::fs::symlink_metadata(&pointer_path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => Err(
            "正式版数据目录指针（data-root.json）不是有效普通文件，已暂停迁移".into(),
        ),
        Ok(_) => {
            let bytes = std::fs::read(&pointer_path)
                .map_err(|e| format!("读取正式版数据目录指针失败：{e}"))?;
            let pointer: Value = serde_json::from_slice(&bytes)
                .map_err(|e| format!("正式版数据目录指针无效：{e}"))?;
            let Some(root) = pointer
                .get("root")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Err(
                    "正式版数据目录指针（data-root.json）缺少有效的 root 路径，已暂停迁移".into(),
                );
            };
            let candidate = PathBuf::from(root);
            if !candidate.is_absolute() {
                return Err(format!(
                    "正式版数据目录指针不是有效的绝对路径（{}），请检查 data-root.json 后重试",
                    candidate.display()
                ));
            }
            let meta = std::fs::metadata(&candidate).map_err(|e| {
                format!(
                    "正式版自定义数据目录当前不可访问（{}）：{e}。请确认目录存在或外置磁盘已连接后重试",
                    candidate.display()
                )
            })?;
            if !meta.is_dir() {
                return Err(format!(
                    "正式版自定义数据目录不是有效文件夹（{}）",
                    candidate.display()
                ));
            }
            let canon = std::fs::canonicalize(&candidate)
                .map(crate::settings_ext::strip_verbatim)
                .map_err(|e| {
                    format!(
                        "无法解析正式版自定义数据目录真实路径（{}）：{e}",
                        candidate.display()
                    )
                })?;
            Ok(Some(canon))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取正式版数据目录指针属性失败：{error}")),
    }
}

fn read_single_formal_state_file(path: &Path) -> Result<Option<Value>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "读取正式版状态文件属性失败（{}）：{error}",
                path.display()
            ));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(path)
        .map_err(|error| format!("读取正式版状态文件失败（{}）：{error}", path.display()))?;
    let state: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("正式版状态文件无效（{}）：{error}", path.display()))?;
    if state
        .get("app_settings")
        .and_then(Value::as_object)
        .is_none()
    {
        return Err(format!(
            "正式版状态文件缺少有效的 app_settings 对象（{}）",
            path.display()
        ));
    }
    Ok(Some(state))
}

fn read_formal_state_from_dir(root: &Path) -> Result<Option<Value>, String> {
    if !root.is_absolute() {
        return Ok(None);
    }
    let Ok(dir_meta) = std::fs::metadata(root) else {
        return Ok(None);
    };
    if !dir_meta.is_dir() {
        return Ok(None);
    }
    let canon = std::fs::canonicalize(root)
        .map(crate::settings_ext::strip_verbatim)
        .map_err(|_| "正式版数据目录无法规范化".to_owned())?;
    let primary_path = canon.join("say-it-state.json");
    let bak_path = canon.join("say-it-state.json.bak");
    let state = match read_single_formal_state_file(&primary_path) {
        Ok(Some(state)) => Some(state),
        Ok(None) => read_single_formal_state_file(&bak_path)?,
        Err(primary_err) => match read_single_formal_state_file(&bak_path) {
            Ok(Some(bak_state)) => Some(bak_state),
            Ok(None) => return Err(primary_err),
            Err(bak_err) => {
                return Err(format!("{primary_err}；备份文件同样不可用：{bak_err}"));
            }
        },
    };
    let Some(mut state) = state else {
        return Ok(None);
    };
    if let Some(object) = state.as_object_mut() {
        let models = canon.join("models").to_string_lossy().into_owned();
        let root_str = canon.to_string_lossy().into_owned();
        object.insert("_formal_models_dir".into(), Value::String(models));
        object.insert("_formal_root_dir".into(), Value::String(root_str));
    }
    Ok(Some(state))
}

fn formal_candidates_for_default(default: &Path) -> Result<Vec<PathBuf>, String> {
    let mut candidates = Vec::new();
    if let Some(relocated) = resolve_data_root_pointer(default)? {
        let points_into_separate_beta = crate::ID != "com.henjicc.sayit"
            && relocated
                .components()
                .any(|c| c.as_os_str().to_string_lossy() == crate::ID);
        if !points_into_separate_beta {
            candidates.push(relocated);
        }
    }
    candidates.push(default.to_path_buf());
    Ok(candidates)
}

fn has_regular_state_file(dir: &Path) -> bool {
    ["say-it-state.json", "say-it-state.json.bak"]
        .into_iter()
        .any(|name| {
            std::fs::symlink_metadata(dir.join(name))
                .ok()
                .is_some_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
        })
}

fn formal_data_dir_with_legacy(
    override_dir: Option<PathBuf>,
    active_dir: Option<PathBuf>,
    default_dir: Option<PathBuf>,
    legacy_default_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    if let Some(isolated) = override_dir {
        return has_regular_state_file(&isolated).then_some(isolated);
    }
    if let Some(active) = active_dir {
        if let Ok(Some(relocated)) = resolve_data_root_pointer(&active)
            && has_regular_state_file(&relocated)
        {
            return Some(relocated);
        }
        if has_regular_state_file(&active) {
            return Some(active);
        }
    }
    for root in [default_dir, legacy_default_dir].into_iter().flatten() {
        if let Ok(candidates) = formal_candidates_for_default(&root) {
            for dir in candidates {
                if has_regular_state_file(&dir) {
                    return Some(dir);
                }
            }
        }
    }
    None
}

#[cfg(test)]
fn formal_data_dir_with(
    override_dir: Option<PathBuf>,
    active_dir: Option<PathBuf>,
    default_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    formal_data_dir_with_legacy(override_dir, active_dir, default_dir, None)
}

fn read_formal_state_with_legacy(
    override_dir: Option<PathBuf>,
    active_dir: Option<PathBuf>,
    default_dir: Option<PathBuf>,
    legacy_default_dir: Option<PathBuf>,
) -> Result<Option<Value>, String> {
    if let Some(isolated) = override_dir {
        return read_formal_state_from_dir(&isolated);
    }
    if let Some(active) = active_dir {
        if let Some(relocated) = resolve_data_root_pointer(&active)?
            && let Some(state) = read_formal_state_from_dir(&relocated)?
        {
            return Ok(Some(state));
        }
        if let Some(state) = read_formal_state_from_dir(&active)? {
            return Ok(Some(state));
        }
    }
    for root in [default_dir, legacy_default_dir].into_iter().flatten() {
        for candidate in formal_candidates_for_default(&root)? {
            if let Some(state) = read_formal_state_from_dir(&candidate)? {
                return Ok(Some(state));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
fn read_formal_state_with(
    override_dir: Option<PathBuf>,
    active_dir: Option<PathBuf>,
    default_dir: Option<PathBuf>,
) -> Result<Option<Value>, String> {
    read_formal_state_with_legacy(override_dir, active_dir, default_dir, None)
}

/// 定位包含正式版数据的根目录：若显式传入 `--data-dir` / `SAYIT_DATA_DIR` 则严格限定在该隔离目录内，
/// 否则优先检查当前活跃数据目录，最后依次回退到系统正式版默认目录（`com.henjicc.sayit`）及旧包名目录（`com.vibecode.sayit`）。
#[allow(dead_code)]
pub(crate) fn formal_data_dir() -> Option<PathBuf> {
    if let Some(isolated) = crate::identity::cli_or_env_data_dir() {
        return formal_data_dir_with_legacy(Some(isolated), None, None, None);
    }
    formal_data_dir_with_legacy(
        None,
        crate::settings_ext::cached_effective_data_dir()
            .or_else(crate::settings_ext::effective_data_dir),
        formal_default_dir(),
        legacy_formal_default_dir(),
    )
}

fn read_formal_state() -> Result<Option<Value>, String> {
    if let Some(isolated) = crate::identity::cli_or_env_data_dir() {
        return read_formal_state_with_legacy(Some(isolated), None, None, None);
    }
    read_formal_state_with_legacy(
        None,
        crate::settings_ext::cached_effective_data_dir()
            .or_else(crate::settings_ext::effective_data_dir),
        formal_default_dir(),
        legacy_formal_default_dir(),
    )
}

fn legacy_formal_default_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        return std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("com.vibecode.sayit"));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var_os("HOME").map(PathBuf::from).map(|dir| {
            dir.join("Library")
                .join("Application Support")
                .join("com.vibecode.sayit")
        });
    }
    #[allow(unreachable_code)]
    None
}

fn formal_default_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        return std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("com.henjicc.sayit"));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var_os("HOME").map(PathBuf::from).map(|dir| {
            dir.join("Library")
                .join("Application Support")
                .join("com.henjicc.sayit")
        });
    }
    #[allow(unreachable_code)]
    None
}

fn formal_app(state: &Value) -> Option<&Value> {
    state.get("app_settings")
}

fn formal_providers(state: &Value) -> Option<&Value> {
    state
        .get("providers")
        .or_else(|| state.get("provider_settings"))
}

fn json_to_clamped_f64(value: &Value, min: f64, max: f64) -> Option<f64> {
    let n = value.as_f64()?;
    n.is_finite().then(|| n.clamp(min, max))
}

fn json_to_clamped_i64(value: &Value, min: i64, max: i64) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n.clamp(min, max));
    }
    let n = value.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    Some(n.round().clamp(min as f64, max as f64) as i64)
}

fn json_to_clamped_u64(value: &Value, min: u64, max: u64) -> Option<u64> {
    if let Some(n) = value.as_u64() {
        return Some(n.clamp(min, max));
    }
    let n = value.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    Some(n.round().clamp(min as f64, max as f64) as u64)
}

fn normalize_opacity_percent(value: &Value) -> Option<i64> {
    let n = value.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    let scaled = if n > 0.0 && n < 1.0 { n * 100.0 } else { n };
    Some(scaled.round().clamp(0.0, 100.0) as i64)
}

fn value<'a>(object: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(object, |v, key| v.get(*key))
}

fn value_at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(root, |v, key| v.get(*key))
}

fn set_if_default(target: &mut Value, current: &Value, fresh: &Value, path: &[&str], value: Value) {
    if value_at(current, path) == value_at(fresh, path) {
        set_value(target, path, value);
    }
}

fn set_value(root: &mut Value, path: &[&str], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut cursor = root;
    for key in parents {
        let Some(object) = cursor.as_object_mut() else {
            return;
        };
        cursor = object
            .entry((*key).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if let Some(object) = cursor.as_object_mut() {
        object.insert((*last).to_owned(), value);
    }
}

fn path_matches_str(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.trim().eq_ignore_ascii_case(b.trim())
    }
    #[cfg(not(windows))]
    {
        a.trim() == b.trim()
    }
}

fn is_in_place_formal_upgrade(state: &Value, active_dir: Option<&Path>) -> bool {
    let Some(formal_root) = state
        .get("_formal_root_dir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Some(active) = active_dir else {
        return false;
    };
    same_canonical_dir(Path::new(formal_root), active)
}

#[cfg(test)]
fn apply_mapping(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let active_dir = crate::settings_ext::cached_effective_data_dir();
    apply_mapping_for_active_dir(target, current, fresh, state, active_dir.as_deref());
}

fn apply_mapping_for_active_dir(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
    active_dir: Option<&Path>,
) {
    let Some(app) = formal_app(state) else {
        return;
    };
    let dict = value(app, &["dictationPrefs"]).unwrap_or(&Value::Null);
    let subtitle = value(app, &["subtitlePrefs"]).unwrap_or(&Value::Null);
    let history = value(app, &["historyPrefs"]).unwrap_or(&Value::Null);
    let theme = value(app, &["theme"]).unwrap_or(&Value::Null);
    let ui = value(app, &["uiPrefs"]).unwrap_or(&Value::Null);
    let customization = value(app, &["customizationPrefs"]).unwrap_or(&Value::Null);

    if let Some(mode) = value(app, &["executionModePrefs", "mode"])
        .and_then(Value::as_str)
        .and_then(native_execution_mode)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["execution"],
            Value::String(mode.into()),
        );
    }
    copy_speech_model(
        target,
        current,
        fresh,
        state,
        "Dictation",
        Recognition::Dictation,
        dict.get("asrModel"),
    );
    copy_speech_model(
        target,
        current,
        fresh,
        state,
        "Captions",
        Recognition::Captions,
        subtitle.get("asrModel"),
    );
    copy_speech_model(
        target,
        current,
        fresh,
        state,
        "Recording",
        Recognition::Recording,
        value(app, &["transcriptionPrefs", "asrModel"]),
    );
    copy_string(target, current, fresh, &["mic"], dict, &["micDeviceId"]);
    if !is_in_place_formal_upgrade(state, active_dir) {
        copy_string(
            target,
            current,
            fresh,
            &["models"],
            state,
            &["_formal_models_dir"],
        );
    }
    copy_bool(
        target,
        current,
        fresh,
        &["mute_system_audio"],
        dict,
        &["muteSystemAudio"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["polish"],
        dict,
        &["smartProcessingEnabled"],
    );
    copy_local_polish(target, current, fresh, state, dict);
    copy_input_preferences(target, current, fresh, state, dict);
    copy_u32(
        target,
        current,
        fresh,
        &["polish_min_chars"],
        dict,
        &["smartProcessingMinChars"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["auto_intent"],
        dict,
        &["smartAutoIntent"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["rules"],
        dict,
        &["localRulesEnabled"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["snippets_enabled"],
        dict,
        &["snippetsEnabled"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["snippets_homophone_match"],
        dict,
        &["snippetsHomophoneMatch"],
    );
    copy_string(
        target,
        current,
        fresh,
        &["context"],
        customization,
        &["contextTemplate"],
    );
    copy_bool(target, current, fresh, &["history"], history, &["enabled"]);
    copy_bool(
        target,
        current,
        fresh,
        &["save_history"],
        history,
        &["enabled"],
    );
    copy_history_prefs(target, current, fresh, state);
    copy_string(target, current, fresh, &["ui_locale"], ui, &["locale"]);
    copy_bool(
        target,
        current,
        fresh,
        &["silent_start"],
        state,
        &["startup", "silent_start"],
    );
    let updater_src = value_at(state, &["app_settings", "updaterPrefs"])
        .or_else(|| value_at(state, &["updater"]))
        .unwrap_or(&Value::Null);
    copy_string(
        target,
        current,
        fresh,
        &["updater", "channel"],
        updater_src,
        &["channel"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["updater", "auto_check"],
        updater_src,
        &["autoCheck"],
    );
    if let Some(dev_mode) = value_at(state, &["app_settings", "diagnosticsPrefs", "developerMode"])
        .and_then(Value::as_bool)
    {
        set_if_default(target, current, fresh, &["developer_mode"], Value::Bool(dev_mode));
    }
    if let Some(dismissed) = value_at(dict, &["activeAppContextOnlineNoticeDismissed"])
        .and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["context_online_notice_dismissed"],
            Value::Bool(dismissed),
        );
    }
    if let Some(dismissed) = value_at(
        state,
        &[
            "app_settings",
            "assistantPrefs",
            "screenVisionOnlineNoticeDismissed",
        ],
    )
    .or_else(|| value_at(state, &["assistant", "screenVisionOnlineNoticeDismissed"]))
    .and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "screen_vision_notice_dismissed"],
            Value::Bool(dismissed),
        );
    }
    if let Some(redaction) =
        value_at(dict, &["activeAppContextRedactionEnabled"]).and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["allow_unredacted"],
            Value::Bool(!redaction),
        );
    }
    copy_intent_scene_and_ocr(target, current, fresh, dict);
    copy_ime(target, current, fresh, state);
    copy_theme(target, current, fresh, theme);
    copy_orb(target, current, fresh, state);
    copy_mouse_gesture(target, current, fresh, state);
    copy_silence(target, current, fresh, dict);
    copy_cues(target, current, fresh, dict);
    copy_caption_settings(target, current, fresh, subtitle);
    copy_hotwords(target, current, fresh, customization);
    copy_rules(target, current, fresh, dict);
    copy_snippets(target, current, fresh, dict);
    copy_profiles(target, current, fresh, state);
    copy_shortcuts(target, current, fresh, state);
    copy_local_model_modes(target, current, fresh, state);
    copy_assistant_preferences(target, current, fresh, app, state);
    copy_v18_privacy_polish_and_assistant(target, current, fresh, state);
    copy_v19_backfill(target, current, fresh, state);
    copy_v20_backfill(target, current, fresh, state);
}

fn polish_level_index(raw: &str) -> Option<usize> {
    match raw.trim() {
        "medium" => Some(0),
        "light" => Some(1),
        "high" => Some(2),
        _ => None,
    }
}

fn copy_v18_privacy_polish_and_assistant(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
) {
    if let Some(dict) = state.pointer("/app_settings/dictationPrefs") {
        // 正式版显式关闭读取软件上下文时，同步关闭测试版默认开启的 read_context，避免隐私设置被静默回开。
        if dict.get("activeAppContextEnabled").and_then(Value::as_bool) == Some(false) {
            set_if_default(
                target,
                current,
                fresh,
                &["read_context"],
                Value::String("Off".into()),
            );
        }
        if let Some(levels) = dict.get("smartPolishLevels").and_then(Value::as_object) {
            let pick_level = |keys: &[&str]| {
                keys.iter()
                    .find_map(|k| levels.get(*k).and_then(Value::as_str).and_then(polish_level_index))
            };
            if let Some(gen_idx) = pick_level(&["通用", "写作", "浏览器", "general"]) {
                set_if_default(target, current, fresh, &["level"], Value::from(gen_idx));
            }
            let dev_idx = pick_level(&["代码编辑器", "终端", "AI 对话", "dev"]);
            let chat_idx = pick_level(&["聊天", "chat"]);
            if dev_idx.is_some() || chat_idx.is_some() {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["app_levels"],
                    serde_json::json!([dev_idx.unwrap_or(0), chat_idx.unwrap_or(1)]),
                );
            }
        }
        if let Some(raw_templates) = dict.get("smartTemplates").and_then(Value::as_array) {
            let mut items: Vec<Value> = raw_templates
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?.trim();
                    let prompt = item.get("prompt").and_then(Value::as_str)?;
                    if id.is_empty() || prompt.trim().is_empty() {
                        return None;
                    }
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    Some(serde_json::json!({
                        "id": id,
                        "name": name,
                        "prompt": prompt,
                    }))
                })
                .collect();
            items.truncate(crate::polish::LIMIT);
            if !items.is_empty() {
                let active_id = dict
                    .get("smartTemplateId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let active = items
                    .iter()
                    .position(|it| it.get("id").and_then(Value::as_str) == Some(active_id))
                    .unwrap_or(0);
                let mut trash: Vec<Value> = dict
                    .get("smartTemplateTrash")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|entry| {
                                let tpl = entry.get("template")?;
                                let id = tpl.get("id").and_then(Value::as_str)?.trim();
                                let prompt = tpl.get("prompt").and_then(Value::as_str)?;
                                if id.is_empty() || prompt.trim().is_empty() {
                                    return None;
                                }
                                let name = tpl
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim();
                                let time = entry
                                    .get("deletedAt")
                                    .or_else(|| entry.get("time"))
                                    .and_then(|v| json_to_clamped_i64(v, 0, i64::MAX))
                                    .unwrap_or(0);
                                Some(serde_json::json!({
                                    "template": {
                                        "id": id,
                                        "name": name,
                                        "prompt": prompt,
                                    },
                                    "time": time,
                                }))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                trash.truncate(crate::polish::LIMIT);
                let catalog_version = dict
                    .get("smartTemplateCatalogVersion")
                    .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX))
                    .unwrap_or(0);
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["polish_templates"],
                    serde_json::json!({
                        "active": active,
                        "items": items,
                        "trash": trash,
                        "catalog_version": catalog_version,
                    }),
                );
            }
        } else if let Some(active_id) = dict
            .get("smartTemplateId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(items) = fresh
                .pointer("/polish_templates/items")
                .and_then(Value::as_array)
            && let Some(idx) = items
                .iter()
                .position(|it| it.get("id").and_then(Value::as_str) == Some(active_id))
        {
            set_if_default(
                target,
                current,
                fresh,
                &["polish_templates", "active"],
                Value::from(idx),
            );
        }
    }
    if let Some(source) = value_at(state, &["app_settings", "assistantPrefs"])
        .or_else(|| value_at(state, &["assistant"]))
    {
        if let Some(vision) = source.get("screenVisionEnabled").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant", "screen_vision_enabled"],
                Value::Bool(vision),
            );
        }
        if let Some(speak) = source.get("autoSpeakAnswer").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant", "auto_speak_enabled"],
                Value::Bool(speak),
            );
        }
        if let Some(mode) = source.get("acpPermissionMode").and_then(Value::as_str) {
            let normalized = match mode.trim() {
                "noTools" => Some("noTools"),
                "conservative" => Some("conservative"),
                "auto" => Some("auto"),
                "bypass" => Some("bypass"),
                _ => None,
            };
            if let Some(m) = normalized {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["assistant", "acp_permission_mode"],
                    Value::String(m.into()),
                );
            }
        }
        if let Some(dir) = source.get("acpWorkspaceDir").and_then(Value::as_str) {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["assistant", "acp_workspace_dir"],
                    Value::String(trimmed.to_owned()),
                );
            }
        }
    }
}

fn formal_onboarding_completed(state: &Value) -> bool {
    if let Some(raw_ver) = state.pointer("/app_settings/onboardingVersion")
        && !raw_ver.is_null()
    {
        return json_to_clamped_u64(raw_ver, 0, u64::MAX).is_some_and(|v| v > 0);
    }
    let has_nonempty_app_section = formal_app(state)
        .and_then(Value::as_object)
        .is_some_and(|app| {
            app.iter().any(|(k, v)| {
                k != "onboardingVersion"
                    && match v {
                        Value::Object(m) => !m.is_empty(),
                        Value::Array(a) => !a.is_empty(),
                        Value::String(s) => !s.trim().is_empty(),
                        Value::Bool(_) | Value::Number(_) => true,
                        Value::Null => false,
                    }
            })
        });
    let has_providers = formal_providers(state).is_some_and(|p| {
        p.get("profiles")
            .and_then(Value::as_array)
            .is_some_and(|arr| !arr.is_empty())
            || p.get("defaults")
                .and_then(Value::as_object)
                .is_some_and(|m| !m.is_empty())
    });
    has_nonempty_app_section || has_providers
}

fn copy_v19_backfill(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if formal_onboarding_completed(state) {
        set_if_default(target, current, fresh, &["needs_setup"], Value::Bool(false));
    }
    if let Some(subtitle) = state.pointer("/app_settings/subtitlePrefs") {
        copy_caption_settings(target, current, fresh, subtitle);
    }
    copy_v19_providers(target, current, fresh, state);
    copy_v19_obs_overlay(target, current, fresh, state);
    copy_v19_transcription(target, current, fresh, state);
    copy_v19_ocr_and_misc(target, current, fresh, state);
    copy_v19_subtitle_filter(target, current, fresh, state);
}

fn set_map_entry_if_absent(
    target: &mut Value,
    current: &Value,
    map_field: &str,
    key: &str,
    value: Value,
) {
    if value_at(current, &[map_field, key]).is_none() {
        set_value(target, &[map_field, key], value);
    }
}

fn is_sensitive_provider_config_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(
        normalized.as_str(),
        "authorization"
            | "cookie"
            | "credential"
            | "password"
            | "passwd"
            | "secret"
            | "session"
            | "accesskeysecret"
    ) || normalized.ends_with("apikey")
        || normalized.ends_with("password")
        || normalized.ends_with("privatekey")
        || normalized.ends_with("secret")
        || normalized.ends_with("token")
        || normalized.ends_with("session")
        || normalized.ends_with("cookie")
}

fn sanitize_non_secret_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if !is_sensitive_provider_config_key(k) {
                    out.insert(k.clone(), sanitize_non_secret_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sanitize_non_secret_value).collect()),
        other => other.clone(),
    }
}

fn normalize_cloud_thinking_effort(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "minimal" => Some("minimal"),
        "low" => Some("low"),
        "medium" | "med" => Some("medium"),
        "high" => Some("high"),
        "xhigh" | "extra" | "extra_high" => Some("xhigh"),
        "max" => Some("max"),
        _ => None,
    }
}

fn build_acp_snapshot(cfg: &Map<String, Value>) -> Option<Value> {
    let snap = cfg.get("acpSnapshot").and_then(Value::as_object)?;
    let labels = cfg.get("acpModelLabels").and_then(Value::as_object);
    let model_reasoning = snap.get("modelReasoning").and_then(Value::as_object);
    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(raw_models) = cfg.get("models").and_then(Value::as_array) {
        for item in raw_models {
            let Some(name) = item
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| item.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !seen.insert(name.to_owned()) {
                continue;
            }
            let label = labels
                .and_then(|m| m.get(name))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(name);
            let meta = model_reasoning
                .and_then(|m| m.get(name))
                .and_then(Value::as_object);
            let default_reasoning = meta
                .and_then(|m| m.get("defaultValue"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let reasoning_options: Vec<Value> = meta
                .and_then(|m| m.get("options"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|opt| {
                            let val = opt.get("value").and_then(Value::as_str)?.trim();
                            if val.is_empty() {
                                return None;
                            }
                            let lbl = opt
                                .get("label")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(val);
                            Some(serde_json::json!({ "value": val, "label": lbl }))
                        })
                        .collect()
                })
                .unwrap_or_default();
            models.push(serde_json::json!({
                "id": name,
                "label": label,
                "default_reasoning": default_reasoning,
                "reasoning_options": reasoning_options,
            }));
        }
    }
    let fetched_at = cfg
        .get("modelsFetchedAt")
        .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX));
    Some(serde_json::json!({
        "ready": snap.get("ready").and_then(Value::as_bool).unwrap_or(false),
        "auth_required": snap.get("authRequired").and_then(Value::as_bool).unwrap_or(false),
        "agent_name": snap.get("agentName").and_then(Value::as_str).unwrap_or(""),
        "agent_title": snap.get("agentTitle").and_then(Value::as_str).unwrap_or(""),
        "agent_version": snap.get("agentVersion").and_then(Value::as_str).unwrap_or(""),
        "detected_runtime": snap.get("detectedRuntime").and_then(Value::as_str).unwrap_or(""),
        "supports_image": snap.get("supportsImage").and_then(Value::as_bool).unwrap_or(false),
        "auth_hint": snap.get("authHint").and_then(Value::as_str).unwrap_or(""),
        "last_error": snap.get("lastError").and_then(Value::as_str).unwrap_or(""),
        "models": models,
        "fetched_at": fetched_at,
    }))
}

fn copy_v19_providers(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(profiles) = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
    else {
        return;
    };
    let is_builtin_id = |id: &str| {
        crate::engine::cloud::PROVIDERS
            .iter()
            .any(|(pid, _)| *pid == id)
    };

    let mut custom_providers = Vec::new();
    let mut seen_custom_ids = std::collections::HashSet::new();

    for profile in profiles {
        let Some(id) = profile
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(kind) = profile
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if kind.starts_with("model-pack:")
            || kind.starts_with("builtin-")
            || matches!(id, "apple-speech" | "system-ocr" | "local-ppocr")
        {
            continue;
        }
        let enabled = profile
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let is_plugin = kind.starts_with("plugin:");
        let is_acp = kind.starts_with("acp:");
        let is_builtin = is_builtin_id(id);
        let is_custom =
            !is_plugin && !is_builtin && (kind.starts_with("llm:") || is_acp || kind.starts_with("sdk:"));
        if !enabled && is_custom {
            continue;
        }

        let target_pid = if is_plugin { kind } else { id };
        let adapter = kind
            .strip_prefix("llm:")
            .or_else(|| kind.strip_prefix("acp:"))
            .or_else(|| kind.strip_prefix("sdk:"))
            .unwrap_or(kind);
        let config_obj = profile.get("config").and_then(Value::as_object);

        if is_custom && seen_custom_ids.insert(id.to_owned()) {
            let display_name = profile
                .get("displayName")
                .or_else(|| profile.get("display_name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            let keep_loaded = profile
                .get("keepLoaded")
                .or_else(|| profile.get("keep_loaded"))
                .and_then(Value::as_bool)
                .unwrap_or(is_acp);
            let raw_endpoint = config_obj
                .and_then(|c| c.get("endpoint"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let endpoint = if is_acp {
                String::new()
            } else if kind == "llm:custom" {
                if raw_endpoint.is_empty() {
                    String::new()
                } else {
                    crate::services::endpoint_url(raw_endpoint)
                        .unwrap_or_else(|_| raw_endpoint.to_owned())
                }
            } else if kind.starts_with("llm:") {
                if !raw_endpoint.is_empty() {
                    crate::services::endpoint_url(raw_endpoint)
                        .unwrap_or_else(|_| raw_endpoint.to_owned())
                } else {
                    crate::services::official_llm_endpoint(adapter)
                        .unwrap_or_default()
                        .to_owned()
                }
            } else {
                raw_endpoint.to_owned()
            };
            let command = if is_acp {
                config_obj
                    .and_then(|c| c.get("command"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_owned()
            } else {
                String::new()
            };
            let args: Vec<Value> = if is_acp {
                config_obj
                    .and_then(|c| c.get("args"))
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| Value::String(s.to_owned()))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let acp = if is_acp {
                config_obj.and_then(build_acp_snapshot)
            } else {
                None
            };
            custom_providers.push(serde_json::json!({
                "id": id,
                "kind": kind,
                "display_name": display_name,
                "endpoint": endpoint,
                "keep_loaded": keep_loaded,
                "command": command,
                "args": args,
                "acp": acp,
            }));
        }

        let Some(cfg) = config_obj else {
            continue;
        };

        if id == "bailian" {
            if let Some(hints) = cfg.get("languageHints").and_then(Value::as_array) {
                let mut clean = Vec::new();
                for code in hints.iter().filter_map(Value::as_str) {
                    let code = code.trim();
                    if matches!(code, "zh" | "en" | "ja")
                        && !clean.iter().any(|v: &Value| v.as_str() == Some(code))
                    {
                        clean.push(Value::String(code.to_owned()));
                    }
                }
                if !clean.is_empty() {
                    set_if_default(
                        target,
                        current,
                        fresh,
                        &["bailian", "languageHints"],
                        Value::Array(clean),
                    );
                }
            }
            for (src_key, dest_key) in [
                ("semanticPunctuationEnabled", "semanticPunctuationEnabled"),
                ("multiThresholdModeEnabled", "multiThresholdModeEnabled"),
                ("heartbeat", "heartbeat"),
            ] {
                if let Some(v) = cfg.get(src_key).and_then(Value::as_bool) {
                    set_if_default(
                        target,
                        current,
                        fresh,
                        &["bailian", dest_key],
                        Value::Bool(v),
                    );
                }
            }
            if let Some(v) = cfg
                .get("maxSentenceSilence")
                .and_then(|n| json_to_clamped_u64(n, 200, 6000))
            {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["bailian", "maxSentenceSilence"],
                    Value::from(v as u32),
                );
            }
            if let Some(v) = cfg
                .get("speechNoiseThreshold")
                .and_then(|n| json_to_clamped_f64(n, -1.0, 1.0))
            {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["bailian", "speechNoiseThreshold"],
                    Value::from(v),
                );
            }
            if let Some(raw_vocabs) = cfg.get("vocabularyIds").and_then(Value::as_object) {
                let mut parsed = std::collections::BTreeMap::new();
                for (model_id, vocab_id) in raw_vocabs {
                    let k = model_id.trim();
                    if let Some(v) = vocab_id.as_str().map(str::trim)
                        && !k.is_empty()
                        && !v.is_empty()
                    {
                        parsed.insert(k.to_owned(), v.to_owned());
                    }
                }
                let filtered = crate::identity::filter_bailian_vocab_ids(&parsed);
                if !filtered.is_empty()
                    && value_at(current, &["bailian_vocab_ids"])
                        .and_then(Value::as_object)
                        .is_none_or(Map::is_empty)
                {
                    if let Ok(encoded) = serde_json::to_value(&filtered) {
                        set_value(target, &["bailian_vocab_ids"], encoded);
                    }
                    if let Some(ws) = cfg
                        .get("workspaceId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
                    {
                        set_if_default(
                            target,
                            current,
                            fresh,
                            &["bailian_vocab_workspace"],
                            Value::String(ws.to_owned()),
                        );
                    }
                }
            }
        }

        // 收集声明的密钥字段并严格剔除一切敏感凭据键，仅保留非敏感配置。
        let declared_secrets: std::collections::HashSet<String> = profile
            .get("configFields")
            .and_then(Value::as_array)
            .map(|fields| {
                fields
                    .iter()
                    .filter(|f| {
                        f.get("secret").and_then(Value::as_bool).unwrap_or(false)
                            || f.get("fieldType")
                                .and_then(Value::as_str)
                                .is_some_and(|t| t.eq_ignore_ascii_case("password"))
                    })
                    .filter_map(|f| f.get("key").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let mut sanitized_cfg = Map::new();
        for (k, v) in cfg {
            if is_sensitive_provider_config_key(k)
                || declared_secrets.contains(k)
                || v.is_null()
                || matches!(
                    k.as_str(),
                    "models"
                        | "model"
                        | "modelVisibility"
                        | "modelsFetchedAt"
                        | "modelListAttemptedAt"
                        | "recommendedModelsVersion"
                        | "groqDefaultModelMigrated"
                        | "transcription"
                        | "vocabularyIds"
                        | "acpSnapshot"
                        | "acpModelLabels"
                        | "command"
                        | "args"
                )
            {
                continue;
            }
            if id == "bailian"
                && matches!(
                    k.as_str(),
                    "languageHints"
                        | "semanticPunctuationEnabled"
                        | "maxSentenceSilence"
                        | "multiThresholdModeEnabled"
                        | "heartbeat"
                        | "speechNoiseThreshold"
                )
            {
                continue;
            }
            if k == "endpoint" && v.as_str().is_some_and(|s| s.trim().is_empty()) {
                continue;
            }
            sanitized_cfg.insert(k.clone(), sanitize_non_secret_value(v));
        }
        if !sanitized_cfg.is_empty() {
            set_map_entry_if_absent(
                target,
                current,
                "provider_config",
                target_pid,
                Value::Object(sanitized_cfg),
            );
        }

        let recommended = crate::provider::recommended_llm_models(adapter);
        let mut manual_models: Vec<String> = Vec::new();
        let mut remote_models: Vec<String> = Vec::new();
        let mut missing_models: Vec<String> = Vec::new();
        let mut llm_model_names = std::collections::HashSet::new();

        if let Some(raw_models) = cfg.get("models").and_then(Value::as_array) {
            for item in raw_models {
                let (name, source, availability, effort) = if let Some(s) = item.as_str() {
                    (s.trim(), "manual", "unknown", "")
                } else {
                    let Some(name) = item.get("name").and_then(Value::as_str).map(str::trim) else {
                        continue;
                    };
                    let source = item
                        .get("source")
                        .and_then(Value::as_str)
                        .unwrap_or("manual");
                    let availability = item
                        .get("availability")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown");
                    let effort = item
                        .get("reasoningEffort")
                        .or_else(|| item.get("reasoning_effort"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    (name, source, availability, effort)
                };
                if name.is_empty() || crate::services::is_hidden_llm_model(adapter, name) {
                    continue;
                }
                llm_model_names.insert(name.to_owned());
                if source == "remote" {
                    if availability == "missing" {
                        if !missing_models.iter().any(|m| m == name) {
                            missing_models.push(name.to_owned());
                        }
                    } else if !remote_models.iter().any(|m| m == name) {
                        remote_models.push(name.to_owned());
                    }
                } else if !is_acp
                    && !recommended.iter().any(|r| r.id == name)
                    && !manual_models.iter().any(|m| m == name)
                {
                    manual_models.push(name.to_owned());
                }

                let vis_key = Preferences::llm_visibility_key(target_pid, name);
                if is_acp {
                    if !effort.is_empty() {
                        set_map_entry_if_absent(
                            target,
                            current,
                            "llm_thinking",
                            &vis_key,
                            Value::String(effort.to_owned()),
                        );
                    }
                } else if let Some(norm) = normalize_cloud_thinking_effort(effort) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "llm_thinking",
                        &vis_key,
                        Value::String(norm.to_owned()),
                    );
                }
            }
        }

        let vis_map = cfg.get("modelVisibility").and_then(Value::as_object);
        if let Some(active_model) = cfg
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !is_acp
            && !crate::services::is_hidden_llm_model(adapter, active_model)
        {
            llm_model_names.insert(active_model.to_owned());
            let in_remote = remote_models.iter().any(|m| m == active_model);
            if !in_remote
                && !missing_models.iter().any(|m| m == active_model)
                && !recommended.iter().any(|r| r.id == active_model)
                && !manual_models.iter().any(|m| m == active_model)
            {
                manual_models.push(active_model.to_owned());
            }
            if in_remote && vis_map.and_then(|m| m.get(active_model)).is_none() {
                let vis_key = Preferences::llm_visibility_key(target_pid, active_model);
                set_map_entry_if_absent(
                    target,
                    current,
                    "asr_visibility",
                    &vis_key,
                    Value::Bool(true),
                );
            }
        }

        if !manual_models.is_empty() {
            let list: Vec<Value> = manual_models.into_iter().map(Value::String).collect();
            set_map_entry_if_absent(
                target,
                current,
                "provider_models",
                target_pid,
                Value::Array(list),
            );
        }
        if !remote_models.is_empty() {
            let list: Vec<Value> = remote_models.into_iter().map(Value::String).collect();
            set_map_entry_if_absent(
                target,
                current,
                "remote_llm_models",
                target_pid,
                Value::Array(list),
            );
        }
        if !missing_models.is_empty() {
            let list: Vec<Value> = missing_models.into_iter().map(Value::String).collect();
            set_map_entry_if_absent(
                target,
                current,
                "remote_missing_models",
                target_pid,
                Value::Array(list),
            );
        }
        if let Some(ts) = cfg
            .get("modelsFetchedAt")
            .and_then(|v| json_to_clamped_i64(v, 0, i64::MAX))
        {
            set_map_entry_if_absent(
                target,
                current,
                "models_fetched_at",
                target_pid,
                Value::from(ts),
            );
        }
        if let Some(ts) = cfg
            .get("modelListAttemptedAt")
            .and_then(|v| json_to_clamped_i64(v, 0, i64::MAX))
        {
            set_map_entry_if_absent(
                target,
                current,
                "models_attempted_at",
                target_pid,
                Value::from(ts),
            );
        }

        if let Some(vis_map) = vis_map {
            for (raw_model_id, raw_vis) in vis_map {
                let Some(visible) = raw_vis.as_bool() else {
                    continue;
                };
                let model_id = raw_model_id.trim();
                if model_id.is_empty() {
                    continue;
                }
                let is_builtin_non_llm = crate::engine::cloud::registry::model_info(model_id)
                    .is_some()
                    || crate::engine::cloud::translations().any(|m| m.id == model_id);
                let vis_key = if is_plugin {
                    if llm_model_names.contains(model_id) {
                        Preferences::llm_visibility_key(target_pid, model_id)
                    } else {
                        model_id.to_owned()
                    }
                } else if is_builtin_non_llm {
                    if is_custom {
                        format!("{target_pid}:{model_id}")
                    } else {
                        model_id.to_owned()
                    }
                } else if llm_model_names.contains(model_id)
                    || recommended.iter().any(|r| r.id == model_id)
                    || is_acp
                    || kind.starts_with("llm:")
                {
                    Preferences::llm_visibility_key(target_pid, model_id)
                } else {
                    model_id.to_owned()
                };
                set_map_entry_if_absent(
                    target,
                    current,
                    "asr_visibility",
                    &vis_key,
                    Value::Bool(visible),
                );
            }
        }
    }

    if !custom_providers.is_empty() {
        set_if_default(
            target,
            current,
            fresh,
            &["custom_providers"],
            Value::Array(custom_providers),
        );
    }
}

fn copy_obs_overlay_port(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(obs) = state.get("obs_overlay").and_then(Value::as_object) else {
        return;
    };
    const LEGACY_DEFAULT_OBS_OVERLAY_PORT: u16 = 57321;
    let parsed_port = obs.get("port").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
    });
    if let Some(overlay_port) = parsed_port
        .filter(|&p| (1024..=65535).contains(&p))
        .map(|p| p as u16)
        .filter(|&p| p != LEGACY_DEFAULT_OBS_OVERLAY_PORT && p != crate::broadcast::PORT)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["broadcast", "overlay_port"],
            Value::from(overlay_port),
        );
    }
}

fn copy_v19_obs_overlay(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(obs) = state.get("obs_overlay").and_then(Value::as_object) else {
        return;
    };
    copy_obs_overlay_port(target, current, fresh, state);
    if let Some(host) = obs
        .get("obsHost")
        .or_else(|| obs.get("host"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|h| {
            !h.is_empty()
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })
    {
        set_if_default(
            target,
            current,
            fresh,
            &["broadcast", "host"],
            Value::String(host.to_owned()),
        );
    }
    if let Some(port) = obs
        .get("obsPort")
        .and_then(|v| json_to_clamped_u64(v, 1, 65535))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["broadcast", "port"],
            Value::from(port as u16),
        );
    }
    if let (Some(w), Some(h)) = (
        obs.get("obsCanvasWidth")
            .and_then(|v| json_to_clamped_u64(v, 320, 7680)),
        obs.get("obsCanvasHeight")
            .and_then(|v| json_to_clamped_u64(v, 240, 4320)),
    ) {
        set_if_default(
            target,
            current,
            fresh,
            &["broadcast", "canvas"],
            serde_json::json!([w as u32, h as u32]),
        );
    }
    let parse_obs_source = |input_key: &str, scene_key: &str, name_key: &str| -> Option<Value> {
        let input = obs
            .get(input_key)
            .and_then(Value::as_str)
            .and_then(|s| uuid::Uuid::parse_str(s.trim()).ok())?;
        let scene = obs
            .get(scene_key)
            .and_then(Value::as_str)
            .and_then(|s| uuid::Uuid::parse_str(s.trim()).ok())?;
        let name = obs
            .get(name_key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        Some(serde_json::json!({
            "input": input,
            "scene": scene,
            "name": name,
            "size": [0, 0],
        }))
    };
    if let Some(source) = parse_obs_source("inputUuid", "sceneUuid", "sourceName") {
        set_if_default(target, current, fresh, &["broadcast", "source"], source);
    }
    if let Some(audio) = parse_obs_source(
        "interpretAudioInputUuid",
        "interpretAudioSceneUuid",
        "interpretAudioSourceName",
    ) {
        set_if_default(
            target,
            current,
            fresh,
            &["broadcast", "audio_source"],
            audio,
        );
    }
}

fn copy_v19_transcription(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let provider_params = default_profile(state, "asr")
        .and_then(|profile| profile.pointer("/config/transcription"));
    let app_trans = state.pointer("/app_settings/transcriptionPrefs");
    let param_field = |key: &str| {
        provider_params
            .and_then(|src| src.get(key))
            .or_else(|| app_trans.and_then(|src| src.get(key)))
    };
    if let Some(hints) = param_field("languageHints").and_then(Value::as_array) {
        let mut clean = Vec::new();
        for code in hints.iter().filter_map(Value::as_str) {
            let code = code.trim();
            if matches!(code, "zh" | "en" | "ja")
                && !clean.iter().any(|v: &Value| v.as_str() == Some(code))
            {
                clean.push(Value::String(code.to_owned()));
            }
        }
        if !clean.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["transcription_language_hints"],
                Value::Array(clean),
            );
        }
    }
    if let Some(diarization) = param_field("diarizationEnabled").and_then(Value::as_bool) {
        set_if_default(
            target,
            current,
            fresh,
            &["diarization_enabled"],
            Value::Bool(diarization),
        );
    }
    if let Some(count) = param_field("speakerCount")
        .and_then(|v| json_to_clamped_u64(v, 0, 1000))
        .filter(|n| (2..=100).contains(n))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["speaker_count"],
            Value::from(count as u32),
        );
    }
    if let Some(trans) = app_trans {
        if let Some(smart_format) = trans.get("smartFormat").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["disable_caption_format"],
                Value::Bool(!smart_format),
            );
        }
        if let Some(width) = trans
            .get("maxWidth")
            .or_else(|| trans.get("maxCharsPerLine"))
            .and_then(|v| json_to_clamped_i64(v, 12, 32))
        {
            set_if_default(
                target,
                current,
                fresh,
                &["caption_width"],
                Value::from(width),
            );
        }
        if let Some(strip) = trans
            .get("stripTrailingPunctuation")
            .and_then(Value::as_bool)
        {
            set_if_default(
                target,
                current,
                fresh,
                &["keep_caption_punctuation"],
                Value::Bool(!strip),
            );
        }
        if let Some(rules) = trans.get("localRulesEnabled").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["media_rules"],
                Value::Bool(rules),
            );
        }
        if let Some(pid) = trans
            .get("aiOptimizeProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let model = trans
                .get("aiOptimizeModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let route_key = crate::engine::Task::Optimize.usage();
            if let Some(local) = resolve_builtin_local_polish(state, pid, model) {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["assistant_models", route_key],
                    serde_json::to_value(local).expect("本地整理模型可序列化"),
                );
            } else if pid == "default" {
                if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                    if !state_is_cloud_execution_mode(state) {
                        set_map_entry_if_absent(
                            target,
                            current,
                            "extra_local_polish",
                            route_key,
                            Value::String(pack_id),
                        );
                    }
                } else if has_effective_cloud_default_llm(state) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "routes",
                        route_key,
                        Value::String(crate::services::FOLLOW.into()),
                    );
                }
            } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                if !state_is_cloud_execution_mode(state) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "extra_local_polish",
                        route_key,
                        Value::String(pack_id),
                    );
                }
            } else if !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                set_map_entry_if_absent(
                    target,
                    current,
                    "routes",
                    route_key,
                    Value::String(format!("provider:{pid}:{model}")),
                );
            }
        }
    }
}

fn resolve_formal_mic_hold(dict: &Value) -> Option<&'static str> {
    if dict.get("micAlwaysOn").and_then(Value::as_bool) == Some(true) {
        return Some("Always");
    }
    let ms = dict
        .get("keepAliveMs")
        .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX))?;
    Some(match ms {
        0 => "Off",
        1..=60_000 => "Minute",
        60_001..=300_000 => "FiveMinutes",
        300_001..=600_000 => "TenMinutes",
        600_001..=1_800_000 => "HalfHour",
        _ => "Hour",
    })
}

fn copy_v19_ocr_and_misc(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let dict = state.pointer("/app_settings/dictationPrefs");
    let raw_ocr = dict
        .and_then(|d| d.get("activeAppContextOcrModel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            formal_providers(state)
                .and_then(|p| p.pointer("/defaults/ocr"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    if let Some(raw_ocr) = raw_ocr {
        copy_ocr_model(target, current, fresh, raw_ocr);
    }
    if let Some(diag) = state.pointer("/app_settings/diagnosticsPrefs") {
        if let Some(verbose) = diag.get("verboseLogging").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["diagnostics_verbose"],
                Value::Bool(verbose),
            );
        }
        if let Some(dev_mode) = diag.get("developerMode").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["developer_mode"],
                Value::Bool(dev_mode),
            );
        }
    }
    if let Some(dict) = dict {
        if let Some(hold) = resolve_formal_mic_hold(dict) {
            set_if_default(
                target,
                current,
                fresh,
                &["mic_hold"],
                Value::String(hold.into()),
            );
        }
        if let Some(pid) = dict
            .get("smartLlmProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let model = dict
                .get("smartLlmModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if let Some(local) = resolve_builtin_local_polish(state, pid, model) {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["local_polish"],
                    serde_json::to_value(local).expect("本地整理模型可序列化"),
                );
            } else if pid == "default" {
                if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                    if !state_is_cloud_execution_mode(state) {
                        set_map_entry_if_absent(
                            target,
                            current,
                            "extra_local_polish",
                            crate::services::DICTATION_POLISH,
                            Value::String(pack_id),
                        );
                    }
                } else if has_effective_cloud_default_llm(state) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "routes",
                        crate::services::DICTATION_POLISH,
                        Value::String(crate::services::FOLLOW.into()),
                    );
                }
            } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                if !state_is_cloud_execution_mode(state) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "extra_local_polish",
                        crate::services::DICTATION_POLISH,
                        Value::String(pack_id),
                    );
                }
            } else if !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                set_map_entry_if_absent(
                    target,
                    current,
                    "routes",
                    crate::services::DICTATION_POLISH,
                    Value::String(format!("provider:{pid}:{model}")),
                );
            }
        }
    }
    if let Some(trans) = state
        .pointer("/app_settings/translationPrefs")
        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
    {
        let engine = trans
            .get("engine")
            .and_then(Value::as_str)
            .unwrap_or("llm")
            .trim();
        if engine == "dedicated" {
            if let Some(model) = trans
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "none")
                && (is_builtin_dedicated_translation_model(model)
                    || is_digest_bound_plugin_ocr(model))
            {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["caption_route"],
                    Value::String(model.to_owned()),
                );
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["shared_translation"],
                    Value::Bool(false),
                );
            }
        } else if let Some(pid) = trans
            .get("llmProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let model = trans
                .get("llmModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if let Some(local) = resolve_builtin_local_polish(state, pid, model) {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["caption_model"],
                    serde_json::to_value(local).expect("本地整理模型可序列化"),
                );
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["shared_translation"],
                    Value::Bool(false),
                );
            } else if pid == "default" {
                if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                    if !state_is_cloud_execution_mode(state) {
                        set_map_entry_if_absent(
                            target,
                            current,
                            "extra_local_polish",
                            "字幕翻译",
                            Value::String(pack_id),
                        );
                        set_if_default(
                            target,
                            current,
                            fresh,
                            &["shared_translation"],
                            Value::Bool(false),
                        );
                    }
                } else if has_effective_cloud_default_llm(state) {
                    set_if_default(
                        target,
                        current,
                        fresh,
                        &["caption_route"],
                        Value::String(crate::services::FOLLOW.into()),
                    );
                    set_if_default(
                        target,
                        current,
                        fresh,
                        &["shared_translation"],
                        Value::Bool(false),
                    );
                }
            } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                if !state_is_cloud_execution_mode(state) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "extra_local_polish",
                        "字幕翻译",
                        Value::String(pack_id),
                    );
                    set_if_default(
                        target,
                        current,
                        fresh,
                        &["shared_translation"],
                        Value::Bool(false),
                    );
                }
            } else if !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["caption_route"],
                    Value::String(format!("provider:{pid}:{model}")),
                );
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["shared_translation"],
                    Value::Bool(false),
                );
            }
        }
    } else if let Some(legacy_model) = state
        .pointer("/app_settings/subtitlePrefs/translationModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "none")
        && (is_builtin_dedicated_translation_model(legacy_model)
            || is_digest_bound_plugin_ocr(legacy_model))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["caption_route"],
            Value::String(legacy_model.to_owned()),
        );
        set_if_default(
            target,
            current,
            fresh,
            &["shared_translation"],
            Value::Bool(false),
        );
    }
    if let Some(li) = state.pointer("/app_settings/liveInterpretPrefs") {
        if let Some(model) = li
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "model"],
                Value::String(model.to_owned()),
            );
        }
        if let Some(source) = li.get("source").and_then(Value::as_str).map(str::trim) {
            if source == "system" || source.starts_with("system:") {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["interpret", "system"],
                    Value::Bool(true),
                );
            } else if let Some(dev) = source.strip_prefix("mic:") {
                let dev = dev.trim();
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["interpret", "system"],
                    Value::Bool(false),
                );
                if !dev.is_empty() && dev != "default" {
                    set_if_default(
                        target,
                        current,
                        fresh,
                        &["interpret", "input"],
                        Value::String(dev.to_owned()),
                    );
                }
            }
        }
        if let Some(lang) = li
            .get("targetLanguage")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|code| {
                crate::engine::interpreting::TARGETS
                    .iter()
                    .any(|(c, _)| c == code)
            })
        {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "target"],
                Value::String(lang.to_owned()),
            );
        }
        if let Some(voice @ ("once" | "always" | "preset")) =
            li.get("voiceMode").and_then(Value::as_str).map(str::trim)
        {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "voice"],
                Value::String(voice.to_owned()),
            );
        }
        if let Some(preset) = li
            .get("presetVoice")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "preset"],
                Value::String(preset.to_owned()),
            );
        }
        if let Some(mode) = li
            .get("audioOutputMode")
            .and_then(Value::as_str)
            .map(str::trim)
        {
            let route = match mode {
                "obsAudio" => Some("Obs"),
                "device" => Some("Device"),
                "both" => Some("Both"),
                "none" => Some("Silent"),
                _ => None,
            };
            if let Some(route) = route {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["interpret", "route"],
                    Value::String(route.into()),
                );
            }
        }
        if let Some(dev) = li
            .get("outputDevice")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "default")
        {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "output"],
                Value::String(dev.to_owned()),
            );
        }
        if let Some(monitor) = li.get("monitorEnabled").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "monitor"],
                Value::Bool(monitor),
            );
        }
        if let Some(dev) = li
            .get("monitorDevice")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "default")
        {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "headphones"],
                Value::String(dev.to_owned()),
            );
        }
        if let Some(subs) = li.get("subtitleSyncEnabled").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["interpret", "subtitles"],
                Value::Bool(subs),
            );
        }
    }
}

fn copy_v19_subtitle_filter(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(root) = state
        .get("_formal_root_dir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    copy_subtitle_filter_from_dir(target, current, fresh, Path::new(root));
}

fn copy_subtitle_filter_from_dir(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    formal_root: &Path,
) {
    use crate::application::local_rules_schema::{
        MAX_FILTER_FILE_BYTES, SUBTITLE_FILTER_FILE, SubtitleFilterConfig,
        sanitize_subtitle_filter_config,
    };
    let path = formal_root.join(SUBTITLE_FILTER_FILE);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_FILTER_FILE_BYTES {
        return;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_slice::<SubtitleFilterConfig>(&bytes) else {
        return;
    };
    let sanitized = sanitize_subtitle_filter_config(parsed);
    if let Ok(encoded) = serde_json::to_value(&sanitized) {
        set_if_default(target, current, fresh, &["subtitle_filter"], encoded);
    }
}

fn same_canonical_dir(a: &Path, b: &Path) -> bool {
    let Ok(ca) = std::fs::canonicalize(a).map(crate::settings_ext::strip_verbatim) else {
        return false;
    };
    let Ok(cb) = std::fs::canonicalize(b).map(crate::settings_ext::strip_verbatim) else {
        return false;
    };
    #[cfg(windows)]
    {
        ca.to_string_lossy()
            .eq_ignore_ascii_case(&cb.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        ca == cb
    }
}

const OBS_CAPTION_TOKEN_KEY: &str = "obs:caption:token";

/// 一次性将正式版 `obs_overlay.token`（合法 UUID）迁移到加密凭据库 `obs:caption:token`（与 `broadcast.rs` 一致），
/// 仅在凭据库尚未存在该键时写入，绝不将明文 token 落盘到 `Preferences` / `storage.json`。
fn migrate_obs_overlay_token(cred_dir: &Path, state: &Value) -> Result<bool, String> {
    let Some(raw_token) = state
        .pointer("/obs_overlay/token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(false);
    };
    if uuid::Uuid::parse_str(raw_token).is_err() {
        return Ok(false);
    }
    if crate::services::credential(Some(cred_dir.to_path_buf()), OBS_CAPTION_TOKEN_KEY)?
        .is_some_and(|existing| !existing.trim().is_empty())
    {
        return Ok(false);
    }
    crate::services::save_credential_only(
        cred_dir.to_path_buf(),
        OBS_CAPTION_TOKEN_KEY,
        raw_token,
    )?;
    Ok(true)
}

fn is_safe_plugin_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && !id.contains("..")
        && !id.contains('/')
        && !id.contains('\\')
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 保留正式版中显式停用的 JS 插件状态：为 `enabled == false` 的 `plugin:*` 供应商写入 `<active_root>/disabled-<plugin_id>` 标记。
fn migrate_disabled_formal_plugins(active_root: &Path, state: &Value) -> Result<usize, String> {
    let Some(profiles) = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
    else {
        return Ok(0);
    };
    if !active_root.is_absolute() {
        return Ok(0);
    }
    crate::settings_ext::verify_no_link_in_ancestors_for_mode(active_root, false)?;
    let Ok(dir_meta) = std::fs::symlink_metadata(active_root) else {
        return Ok(0);
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Ok(0);
    }

    let mut enabled_plugins = std::collections::HashSet::new();
    let mut disabled_plugins = std::collections::BTreeSet::new();
    for profile in profiles {
        let Some(plugin_id) = profile
            .get("kind")
            .and_then(Value::as_str)
            .and_then(|k| k.trim().strip_prefix("plugin:"))
            .map(str::trim)
            .filter(|id| is_safe_plugin_id(id))
        else {
            continue;
        };
        let enabled = profile
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if enabled {
            enabled_plugins.insert(plugin_id.to_owned());
        } else {
            disabled_plugins.insert(plugin_id.to_owned());
        }
    }

    let mut written = 0usize;
    for plugin_id in disabled_plugins {
        if enabled_plugins.contains(&plugin_id) {
            continue;
        }
        let marker = active_root.join(format!("disabled-{plugin_id}"));
        match std::fs::symlink_metadata(&marker) {
            Ok(_) => continue,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("检查插件停用标记失败（{plugin_id}）：{err}")),
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .map_err(|e| format!("写入插件停用标记失败（{plugin_id}）：{e}"))?;
        written += 1;
    }
    Ok(written)
}

/// 迁移正式版独立伴随文件 `mcp-config.json`：仅在正式版已启用、目标目录与正式版目录不同、
/// 且目标目录尚无 `mcp-config.json` 时原子写入，避免就地升级重复写盘或覆盖用户既有设置。
fn migrate_mcp_config(formal_root: &Path, target_dir: &Path) -> Result<bool, String> {
    if same_canonical_dir(formal_root, target_dir) {
        return Ok(false);
    }
    let src = formal_root.join(crate::mcp::MCP_CONFIG_FILE);
    let Ok(src_meta) = std::fs::symlink_metadata(&src) else {
        return Ok(false);
    };
    if src_meta.file_type().is_symlink() || !src_meta.is_file() || src_meta.len() > 4096 {
        return Ok(false);
    }
    let Ok(bytes) = std::fs::read(&src) else {
        return Ok(false);
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    if parsed.get("enabled").and_then(Value::as_bool) != Some(true) {
        return Ok(false);
    }
    let Ok(dir_meta) = std::fs::symlink_metadata(target_dir) else {
        return Ok(false);
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Ok(false);
    }
    let dst = target_dir.join(crate::mcp::MCP_CONFIG_FILE);
    if std::fs::symlink_metadata(&dst).is_ok() {
        return Ok(false);
    }
    crate::services::write_private_file_atomically(&dst, b"{\n  \"enabled\": true\n}")
        .map_err(|e| format!("迁移 MCP 开关配置失败：{e}"))?;
    Ok(true)
}

fn copy_v17_backfill(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if let Some(dict) = state.pointer("/app_settings/dictationPrefs") {
        copy_intent_scene_and_ocr(target, current, fresh, dict);
    }
    if let Some(dismissed) = value_at(
        state,
        &[
            "app_settings",
            "assistantPrefs",
            "screenVisionOnlineNoticeDismissed",
        ],
    )
    .or_else(|| value_at(state, &["assistant", "screenVisionOnlineNoticeDismissed"]))
    .and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "screen_vision_notice_dismissed"],
            Value::Bool(dismissed),
        );
    }
    if let Some(raw_mat) = state
        .pointer("/floating_orb/glassMaterial")
        .and_then(Value::as_str)
        && let Some(mat) = normalize_glass_material(raw_mat)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["orb", "glass_material"],
            Value::String(mat.into()),
        );
    }
    copy_profiles(target, current, fresh, state);
}

fn normalize_glass_material(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "underWindow" | "underWindowBackground" => Some("underWindow"),
        "content" | "popover" => Some("content"),
        "sidebar" => Some("sidebar"),
        _ => None,
    }
}

fn copy_intent_scene_and_ocr(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    if let Some(disabled) = dict
        .get("smartAutoIntentDisabled")
        .and_then(Value::as_array)
    {
        let has = |key: &str| {
            disabled
                .iter()
                .filter_map(Value::as_str)
                .any(|v| v.eq_ignore_ascii_case(key))
        };
        for (key, field) in [
            ("edit", "edit"),
            ("translate", "translate"),
            ("define", "define"),
            ("ask", "ask"),
        ] {
            set_if_default(
                target,
                current,
                fresh,
                &["intent_scope", field],
                Value::Bool(!has(key)),
            );
        }
    }
    if let Some(apps) = dict
        .get("smartAutoIntentBlockedApps")
        .and_then(Value::as_array)
    {
        let mut ignored: Vec<Value> = Vec::new();
        for app in apps.iter().filter_map(Value::as_str) {
            let trimmed = app.trim().to_lowercase();
            if !trimmed.is_empty()
                && !ignored
                    .iter()
                    .any(|v| v.as_str().is_some_and(|s| s == trimmed))
            {
                ignored.push(Value::String(trimmed));
                if ignored.len() >= 100 {
                    break;
                }
            }
        }
        if !ignored.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["intent_scope", "ignored"],
                Value::Array(ignored),
            );
        }
    }
    if let Some(overrides) = dict
        .get("smartSceneAppOverrides")
        .or_else(|| dict.get("smartSceneApps"))
        .and_then(Value::as_object)
    {
        let mut out = Map::new();
        for (raw_k, raw_v) in overrides {
            let k = crate::scene_apps::normalize_app_scene_key(raw_k);
            let Some(group) = raw_v.as_str().map(str::trim) else {
                continue;
            };
            if !k.is_empty() && matches!(group, "dev" | "chat" | "general") {
                out.insert(k, Value::String(group.to_owned()));
            }
        }
        if !out.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["scene_overrides"],
                Value::Object(out),
            );
        }
    }
    // 仅迁移原生可识别的内置 OCR 或带摘要的插件 OCR 标识，防止裸拷贝正式版内置 ID（如 local-ppocr-v6-tiny）导致窗口 OCR 失效。
    if let Some(raw_ocr) = dict
        .get("activeAppContextOcrModel")
        .and_then(Value::as_str)
        .map(str::trim)
    {
        copy_ocr_model(target, current, fresh, raw_ocr);
    }
}

fn is_digest_bound_plugin_ocr(raw: &str) -> bool {
    let mut parts = raw.split(':');
    matches!(parts.next(), Some("plugin"))
        && parts.next().is_some_and(|s| !s.trim().is_empty())
        && parts.next().is_some_and(|s| !s.trim().is_empty())
        && parts.next().is_some_and(|s| !s.trim().is_empty())
        && parts.next().is_none()
}

fn copy_ocr_model(target: &mut Value, current: &Value, fresh: &Value, raw_ocr: &str) {
    let raw_ocr = raw_ocr.trim();
    if raw_ocr.is_empty() {
        return;
    }
    if (cfg!(target_os = "macos")
        && matches!(raw_ocr, "system-ocr" | "system" | "builtin-apple-vision"))
        || is_digest_bound_plugin_ocr(raw_ocr)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["ocr_model"],
            Value::String(raw_ocr.to_owned()),
        );
    }
}

fn copy_profiles(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(items) = state.pointer("/dictation/profiles").and_then(Value::as_array) else {
        return;
    };
    let profiles: Vec<Value> = items
        .iter()
        .take(crate::application::MAX_DICTATION_PROFILES)
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.trim().to_owned();
            if id.is_empty() {
                return None;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let matchers: Vec<Value> = item
                .get("matchers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(crate::application::MAX_PROFILE_MATCHERS)
                        .map(|s| Value::String(s.to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            let shortcut_key = shortcut(item).unwrap_or_default();
            let mut shortcut_hold = !shortcut_key.is_empty() && is_press_hold_trigger(item);
            if cfg!(target_os = "macos")
                && crate::shortcuts::is_capslock_shortcut(&shortcut_key)
            {
                shortcut_hold = false;
            }
            let asr_model = item
                .get("asrModel")
                .or_else(|| item.get("asr_model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|raw| {
                    let norm = crate::engine::cloud::registry::current_asr_model_id(raw);
                    if let Some(local) = native_speech_model_key(norm) {
                        Some(local.to_owned())
                    } else if let Some(pack_id) =
                        find_installed_extra_asr_pack_id(norm, Recognition::Dictation)
                            .or_else(|| find_state_extra_pack_asr_id(state, norm))
                    {
                        Some(pack_id)
                    } else if is_supported_online_speech_model(norm, Recognition::Dictation) {
                        Some(resolve_cloud_asr_model_id(state, norm))
                    } else if is_digest_bound_plugin_ocr(norm) || norm.starts_with("custom-asr:") {
                        Some(norm.to_owned())
                    } else {
                        // 未绑定 digest 的插件 ASR 不写入失效裸字符串，交由 PendingPluginRoutes 延迟补绑。
                        None
                    }
                });
            let pid = item
                .get("smartLlmProviderId")
                .or_else(|| item.get("smart_llm_provider_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let model = item
                .get("smartLlmModel")
                .or_else(|| item.get("smart_llm_model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let llm_route = if pid != "default"
                && let Some(local) = resolve_builtin_local_polish(state, pid, model)
            {
                Some(local.key().to_owned())
            } else if pid != "default"
                && let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model)
            {
                Some(pack_id)
            } else if is_digest_bound_plugin_ocr(pid) {
                Some(pid.to_owned())
            } else if is_digest_bound_plugin_ocr(model) {
                Some(model.to_owned())
            } else if !pid.is_empty()
                && pid != "default"
                && !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                Some(format!("provider:{pid}:{model}"))
            } else {
                None
            };
            let screen_context = item
                .get("activeAppContextEnabled")
                .or_else(|| item.get("active_app_context_enabled"))
                .and_then(Value::as_bool);
            let redaction = item
                .get("activeAppContextRedactionEnabled")
                .or_else(|| item.get("active_app_context_redaction_enabled"))
                .and_then(Value::as_bool);
            let context_note = item
                .get("contextNote")
                .or_else(|| item.get("context_note"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let processing_mode = match item
                .get("processingMode")
                .or_else(|| item.get("processing_mode"))
                .and_then(Value::as_str)
            {
                Some("raw") => "raw",
                Some("localOnly" | "local_only") => "localOnly",
                Some("smartOnly" | "smart_only") => "smartOnly",
                Some("smartAndLocal" | "smart_and_local") => "smartAndLocal",
                _ => "inherit",
            };
            let polish_level = match item
                .get("polishLevel")
                .or_else(|| item.get("polish_level"))
                .and_then(Value::as_str)
            {
                Some("medium") => Some(0usize),
                Some("light") => Some(1usize),
                Some("high") => Some(2usize),
                _ => None,
            };
            let smart_template_id = item
                .get("smartTemplateId")
                .or_else(|| item.get("smart_template_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let polish_min_chars = item
                .get("smartProcessingMinChars")
                .or_else(|| item.get("smart_processing_min_chars"))
                .and_then(|v| json_to_clamped_u64(v, 0, u32::MAX as u64))
                .map(|v| v as u32);
            let auto_intent = item
                .get("autoIntentEnabled")
                .or_else(|| item.get("auto_intent_enabled"))
                .and_then(Value::as_bool);
            let inject_paste = match item
                .get("injectMethod")
                .or_else(|| item.get("inject_method"))
                .and_then(Value::as_str)
            {
                Some("paste") => Some(true),
                Some("type") => Some(false),
                _ => None,
            };
            Some(serde_json::json!({
                "id": id,
                "name": name,
                "enabled": enabled,
                "matchers": matchers,
                "shortcut_key": shortcut_key,
                "shortcut_hold": shortcut_hold,
                "asr_model": asr_model,
                "llm_route": llm_route,
                "screen_context": screen_context,
                "redaction": redaction,
                "context_note": context_note,
                "processing_mode": processing_mode,
                "polish_level": polish_level,
                "smart_template_id": smart_template_id,
                "polish_min_chars": polish_min_chars,
                "auto_intent": auto_intent,
                "inject_paste": inject_paste,
            }))
        })
        .collect();
    if !profiles.is_empty() {
        set_if_default(target, current, fresh, &["profiles"], Value::Array(profiles));
    }
}

fn repair_v17_profiles_and_rules(imported: &mut Preferences, current: &Preferences, state: &Value) {
    let platform = crate::shortcuts::host_os();
    // 先清理历史上 v14 迁移或新装迁入可能残留的 macOS CapsLock 长按模式，再校验方案快捷键，防止连带清空合法方案热键。
    if cfg!(target_os = "macos") {
        for b in &mut imported.shortcuts.0 {
            if crate::shortcuts::is_capslock_shortcut(&b.key) {
                b.hold = false;
            }
        }
        for (idx, key) in imported.assistant_keys.iter().enumerate() {
            if crate::shortcuts::is_capslock_shortcut(key) {
                imported.assistant_holds[idx] = false;
            }
        }
        for prof in &mut imported.profiles {
            if crate::shortcuts::is_capslock_shortcut(&prof.shortcut_key) {
                prof.shortcut_hold = false;
            }
        }
    }
    // 校验已迁移的听写方案快捷键，冲突或超限时清空对应方案快捷键，绝不拖垮全局热键注册。
    if !imported.profiles.is_empty() && current.profiles.is_empty() {
        let mut accepted = imported.profiles.clone();
        for p in &mut accepted {
            p.shortcut_key.clear();
            p.shortcut_hold = false;
        }
        for (idx, orig) in imported.profiles.iter().enumerate() {
            if orig.shortcut_key.trim().is_empty() {
                continue;
            }
            let mut candidate = accepted.clone();
            candidate[idx].shortcut_key = orig.shortcut_key.clone();
            candidate[idx].shortcut_hold = orig.shortcut_hold;
            if crate::shortcuts::validate_hotkeys_with_holds(
                &imported.shortcuts,
                &imported.assistant_keys,
                &imported.assistant_holds,
                &imported.caption_key,
                &candidate,
                platform,
            )
            .is_ok()
            {
                accepted = candidate;
            }
        }
        imported.profiles = accepted;
    }
    // 修复早期 copy_rules 将正式版 find 规则误标为 regex 且丢失 aliases/blacklist/legacy term 的历史损坏条目。
    if let Some(items) = state
        .pointer("/app_settings/dictationPrefs/localRules")
        .and_then(Value::as_array)
    {
        for rule in &mut imported.rule_table {
            let Some(formal) = items
                .iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(rule.id.as_str()))
            else {
                continue;
            };
            let formal_find = formal
                .get("find")
                .or_else(|| formal.get("term"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let formal_mode = match formal.get("mode").and_then(Value::as_str) {
                Some("find") => "find",
                Some("regex") => "regex",
                _ => {
                    if !formal_find.trim().is_empty() {
                        "find"
                    } else {
                        "regex"
                    }
                }
            };
            if formal_mode == "find"
                && rule.mode == "regex"
                && rule.pattern.trim().is_empty()
                && (rule.find == formal_find
                    || (rule.find.trim().is_empty() && !formal_find.trim().is_empty()))
            {
                rule.mode = "find".into();
                if rule.find.trim().is_empty() {
                    rule.find = formal_find.to_owned();
                }
            }
            if rule.aliases.is_empty()
                && let Some(arr) = formal.get("aliases").and_then(Value::as_array)
            {
                rule.aliases = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            if rule.blacklist.is_empty()
                && let Some(arr) = formal.get("blacklist").and_then(Value::as_array)
            {
                rule.blacklist = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
        }
    }
}

fn copy_assistant_preferences(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    app: &Value,
    state: &Value,
) {
    let Some(source) = value(app, &["assistantPrefs"]) else {
        return;
    };
    for (source_key, dest) in [
        ("autoFoldBubble", "auto_fold"),
        ("webSearchEnabled", "web_search_enabled"),
    ] {
        if let Some(v) = source.get(source_key).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["assistant", dest], Value::Bool(v));
        }
    }
    for (source_key, dest) in [("sourceLanguage", "source"), ("targetLanguage", "target")] {
        if let Some(v) = source.get(source_key).and_then(Value::as_str) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant", dest],
                Value::String(v.to_owned()),
            );
        }
    }
    let collections = ["translateSpeech", "editSelection", "ask"]
        .into_iter()
        .map(|key| value(source, &[key]).and_then(assistant_collection))
        .collect::<Option<Vec<_>>>();
    if let Some(collections) = collections {
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "templates"],
            Value::Array(collections),
        );
    }
    copy_assistant_model_routes(target, current, fresh, source, state);
    if let Some(value) = source.get("reasoningEffort").and_then(Value::as_str) {
        let effort = match value {
            "off" | "none" | "zero" => "off",
            "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "xhigh" => "xhigh",
            "max" => "max",
            _ => "low",
        };
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "reasoning"],
            Value::String(effort.into()),
        );
    }
}

fn copy_assistant_model_routes(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    source: &Value,
    state: &Value,
) {
    for (source_key, route_key) in [
        ("translateSpeech", "翻译输入"),
        ("editSelection", "选区编辑"),
        ("ask", "智能助手"),
    ] {
        let Some(feature) = value(source, &[source_key]) else {
            continue;
        };
        let Some(provider) = feature
            .get("llmProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let model = feature
            .get("llmModel")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if let Some(local) = resolve_builtin_local_polish(state, provider, model) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant_models", route_key],
                serde_json::to_value(local).expect("本地整理模型可序列化"),
            );
        } else if provider == "default" {
            if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, provider, model) {
                if !state_is_cloud_execution_mode(state) {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "extra_local_polish",
                        route_key,
                        Value::String(pack_id),
                    );
                }
            } else if has_effective_cloud_default_llm(state) {
                set_map_entry_if_absent(
                    target,
                    current,
                    "routes",
                    route_key,
                    Value::String(crate::services::FOLLOW.into()),
                );
            }
        } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, provider, model) {
            if !state_is_cloud_execution_mode(state) {
                set_map_entry_if_absent(
                    target,
                    current,
                    "extra_local_polish",
                    route_key,
                    Value::String(pack_id),
                );
            }
        } else if !is_model_pack_or_builtin_provider(state, provider)
            && resolve_plugin_id_for_provider(state, provider).is_none()
            && !model.is_empty()
        {
            set_map_entry_if_absent(
                target,
                current,
                "routes",
                route_key,
                Value::String(format!("provider:{provider}:{model}")),
            );
        }
    }
}

fn assistant_collection(source: &Value) -> Option<Value> {
    let items = source
        .get("templates")?
        .as_array()?
        .iter()
        .filter_map(assistant_template)
        .take(crate::templates::LIMIT)
        .collect::<Vec<_>>();
    if items.is_empty() {
        return None;
    }
    let active_id = source.get("activeTemplateId").and_then(Value::as_str);
    let active = active_id
        .and_then(|id| {
            items
                .iter()
                .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
        })
        .unwrap_or(0);
    let trash = source
        .get("templateTrash")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.get("template").and_then(assistant_template))
                .take(crate::templates::LIMIT)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(serde_json::json!({"active": active, "items": items, "trash": trash}))
}

fn assistant_template(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?.trim();
    let name = object.get("name")?.as_str()?;
    let prompt = object.get("prompt")?.as_str()?;
    if id.is_empty() || prompt.is_empty() {
        return None;
    }
    Some(serde_json::json!({"id": id, "name": name, "prompt": prompt}))
}

fn copy_local_model_modes(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(profiles) = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
    else {
        return;
    };
    let mut modes = Map::new();
    for profile in profiles {
        let Some(kind) = profile.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = kind.strip_prefix("model-pack:") else {
            continue;
        };
        let enabled = profile
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pinned = profile
            .get("keepLoaded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mode = if !enabled {
            "off"
        } else if pinned {
            "pinned"
        } else {
            "on_demand"
        };
        modes.insert(id.to_owned(), Value::String(mode.into()));
    }
    if !modes.is_empty() {
        set_if_default(
            target,
            current,
            fresh,
            &["local_model_modes"],
            Value::Object(modes),
        );
    }
}

fn default_profile<'a>(state: &'a Value, usage: &str) -> Option<&'a Value> {
    let providers = formal_providers(state)?;
    let id = providers.get("defaults")?.get(usage)?.as_str()?;
    if id.is_empty() {
        return None;
    }
    providers
        .get("profiles")?
        .as_array()?
        .iter()
        .find(|profile| profile.get("id").and_then(Value::as_str) == Some(id))
}

/// 按正式版 `providers.defaults.llm` 的精确 `profile["id"]` 迁移默认大模型路由：
/// - 内置官方、自定义实例（如 `llm-deepseek-work` / `llm:custom`）及 ACP Agent 统一对齐 `services.rs` 的 `provider:{id}:{model}`；
/// - 插件大模型仅在原生已扫描到对应服务或扩展时写入 `plugin:{id}:{digest}:{model}`；
/// - 绝不把自定义实例折叠到内置供应商 ID，也不覆写已有默认路由或纯本地模式。
fn copy_default_llm(p: &mut Preferences, state: &Value) {
    use crate::services::{self, DEFAULT_MODEL};
    let Some(profile) = default_profile(state, "llm") else {
        return;
    };
    if profile.get("enabled").and_then(Value::as_bool) == Some(false) {
        return;
    }
    let Some(profile_id) = profile
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let kind = profile
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if kind.starts_with("model-pack:") {
        if p.execution != crate::application::ExecutionMode::Cloud
            && !p.selection.routes.contains_key(crate::services::DICTATION_POLISH)
            && !p.selection
                .extra_local_polish
                .contains_key(crate::services::DICTATION_POLISH)
        {
            if let Some(local) = builtin_polish_from_profile(profile) {
                let smart_pid = state
                    .pointer("/app_settings/dictationPrefs/smartLlmProviderId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if smart_pid.is_empty() || smart_pid == "default" {
                    p.selection.local_polish = local;
                }
            } else if let Some(pack_id) =
                resolve_extra_local_polish_pack_id(state, "default", "")
            {
                p.selection
                    .extra_local_polish
                    .insert(crate::services::DICTATION_POLISH.into(), pack_id);
            }
        }
        return;
    }
    if p.execution == crate::application::ExecutionMode::Local
        || p.selection.routes.contains_key(DEFAULT_MODEL)
    {
        return;
    }
    if kind.starts_with("builtin-") {
        return;
    }
    let config = &profile["config"];
    let model = config
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            kind.starts_with("acp:")
                .then(|| {
                    config
                        .get("models")
                        .and_then(Value::as_array)
                        .and_then(|arr| {
                            arr.iter().find_map(|item| {
                                item.get("name")
                                    .and_then(Value::as_str)
                                    .or_else(|| item.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                            })
                        })
                })
                .flatten()
        });
    let Some(model) = model else {
        return;
    };

    if let Some(plugin_id) = kind
        .strip_prefix("plugin:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let vis_key = Preferences::llm_visibility_key(kind, model);
        if p.asr_visibility.get(&vis_key) == Some(&false) {
            return;
        }
        if let Some(svc_id) = p
            .services
            .iter()
            .find(|s| s.provider_id.as_deref() == Some(kind) && s.model == model)
            .map(|s| s.id.clone())
        {
            p.selection.routes.insert(DEFAULT_MODEL.into(), svc_id);
            return;
        }
        let ext_route = p
            .extensions
            .iter()
            .find(|ext| ext.id == plugin_id)
            .filter(|ext| {
                p.resolved_plugin_llm_models(ext)
                    .iter()
                    .any(|m| m.id == model)
            })
            .map(|ext| format!("plugin:{}:{}:{}", ext.id, ext.digest, model));
        if let Some(route) = ext_route {
            p.selection.routes.insert(DEFAULT_MODEL.into(), route);
        }
        return;
    }

    if kind.starts_with("acp:") {
        let vis_key = Preferences::llm_visibility_key(profile_id, model);
        if p.asr_visibility.get(&vis_key) == Some(&false) {
            return;
        }
        p.selection
            .routes
            .insert(DEFAULT_MODEL.into(), format!("provider:{profile_id}:{model}"));
        return;
    }

    if !kind.starts_with("llm:") && !kind.starts_with("sdk:") {
        return;
    }
    let adapter = kind
        .strip_prefix("llm:")
        .or_else(|| kind.strip_prefix("sdk:"))
        .unwrap_or(kind);
    if services::is_hidden_llm_model(adapter, model) {
        return;
    }
    let is_builtin = crate::engine::cloud::PROVIDERS
        .iter()
        .any(|(pid, _)| *pid == profile_id);
    if is_builtin
        && let Some(raw_ep) = config
            .get("endpoint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && services::endpoint_url(raw_ep).ok().as_deref() != services::official_llm_endpoint(adapter)
    {
        return;
    }
    let vis_key = Preferences::llm_visibility_key(profile_id, model);
    if p.asr_visibility.get(&vis_key) == Some(&false) {
        return;
    }
    let hidden_by_default = crate::provider::recommended_llm_models(adapter)
        .iter()
        .find(|m| m.id == model)
        .is_some_and(|m| m.shown_by_default == Some(false))
        || p.remote_llm_models
            .get(profile_id)
            .is_some_and(|list| list.iter().any(|m| m == model))
        || p.remote_missing_models
            .get(profile_id)
            .is_some_and(|list| list.iter().any(|m| m == model));
    if hidden_by_default {
        p.asr_visibility.entry(vis_key).or_insert(true);
    }
    p.selection
        .routes
        .insert(DEFAULT_MODEL.into(), format!("provider:{profile_id}:{model}"));
}

// 正式版「录音转写」由默认识别供应商保存，和会议录音的自动转写分别处理。
fn copy_transcription_model(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if current.pointer("/recognition/File").is_some()
        || current.pointer("/online_asr/File").is_some()
        || current.pointer("/extra_local_asr/File").is_some()
    {
        return;
    }
    let model = default_profile(state, "asr")
        .and_then(|profile| profile.pointer("/config/transcription/model"));
    if let Some(id) = model.and_then(Value::as_str) {
        let norm = crate::engine::cloud::registry::current_asr_model_id(id.trim());
        let local = native_speech_model(norm).is_some()
            || find_installed_extra_asr_pack_id(norm, Recognition::File).is_some();
        match target.get("execution").and_then(Value::as_str) {
            Some("Local") if !local => return,
            Some("Cloud") if local => return,
            _ => {}
        }
    }
    copy_speech_model(target, current, fresh, state, "File", Recognition::File, model);
}

fn copy_speech_model(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
    usage: &str,
    recognition: Recognition,
    source: Option<&Value>,
) {
    let Some(raw_model) = source
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
    else {
        return;
    };
    let model = crate::engine::cloud::registry::current_asr_model_id(raw_model);
    if let Some(local) = native_speech_model(model) {
        set_if_default(
            target,
            current,
            fresh,
            &["recognition", usage],
            Value::String(local.into()),
        );
    } else if is_supported_online_speech_model(model, recognition) {
        let resolved = resolve_cloud_asr_model_id(state, model);
        set_if_default(
            target,
            current,
            fresh,
            &["online_asr", usage],
            Value::String(resolved),
        );
    } else if let Some(pack_id) = find_installed_extra_asr_pack_id(model, recognition) {
        set_if_default(
            target,
            current,
            fresh,
            &["extra_local_asr", usage],
            Value::String(pack_id),
        );
    }
}

fn is_supported_online_speech_model(model: &str, usage: Recognition) -> bool {
    let model = model.trim();
    crate::engine::cloud::registry::model_info(model).is_some_and(|info| {
        matches!(info.category.as_str(), "realtime" | "file")
            && crate::engine::cloud::scene_matches(&info.scenes, usage)
    })
}
fn copy_string(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    path: &[&str],
    src: &Value,
    src_path: &[&str],
) {
    if let Some(v) = value(src, src_path).and_then(Value::as_str) {
        if !v.trim().is_empty() {
            set_if_default(target, current, fresh, path, Value::String(v.to_owned()));
        }
    }
}

fn copy_bool(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    path: &[&str],
    src: &Value,
    src_path: &[&str],
) {
    if let Some(v) = value(src, src_path).and_then(Value::as_bool) {
        set_if_default(target, current, fresh, path, Value::Bool(v));
    }
}

fn copy_u32(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    path: &[&str],
    src: &Value,
    src_path: &[&str],
) {
    if let Some(v) = value(src, src_path)
        .and_then(|n| json_to_clamped_u64(n, 0, u32::MAX as u64))
    {
        set_if_default(target, current, fresh, path, Value::from(v as u32));
    }
}

fn copy_local_polish(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
    dict: &Value,
) {
    let pid = dict
        .get("smartLlmProviderId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let model = dict
        .get("smartLlmModel")
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(local) = resolve_builtin_local_polish(state, pid, model) else {
        return;
    };
    set_if_default(
        target,
        current,
        fresh,
        &["local_polish"],
        serde_json::to_value(local).expect("本地整理模型可序列化"),
    );
}

fn copy_input_preferences(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
    dict: &Value,
) {
    if let Some(enabled) = dict.get("localPunctuationEnabled").and_then(Value::as_bool) {
        set_if_default(
            target,
            current,
            fresh,
            &["disable_punctuation"],
            Value::Bool(!enabled),
        );
    }
    if let Some(enabled) = dict.get("localItnEnabled").and_then(Value::as_bool) {
        set_if_default(target, current, fresh, &["digits"], Value::Bool(enabled));
    }
    if let Some(method) = state
        .get("dictation")
        .and_then(|v| v.get("inject_method"))
        .and_then(Value::as_str)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["paste"],
            Value::Bool(method.eq_ignore_ascii_case("paste")),
        );
    }
}

fn copy_theme(target: &mut Value, current: &Value, fresh: &Value, theme: &Value) {
    if let Some(tone) = value(theme, &["tone"]).and_then(Value::as_str) {
        let index = match tone {
            "light" => 1,
            "dark" => 2,
            _ => 0,
        };
        set_if_default(target, current, fresh, &["theme"], Value::from(index));
    }
    let accent = hex_color(value(theme, &["accent"]).and_then(Value::as_str));
    let background = hex_color(value(theme, &["background"]).and_then(Value::as_str));
    let follow_accent = value(theme, &["backgroundMode"])
        .and_then(Value::as_str)
        .map(|s| s.trim() == "followAccent");
    if accent.is_some() || background.is_some() || follow_accent.is_some() {
        let base = value_at(target, &["colors"])
            .or_else(|| value_at(current, &["colors"]))
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let mut colors = base.as_object().cloned().unwrap_or_default();
        if let Some(v) = accent
            && value_at(current, &["colors", "accent"]) == value_at(fresh, &["colors", "accent"])
        {
            colors.insert("accent".into(), Value::from(v));
        }
        if let Some(v) = background
            && value_at(current, &["colors", "background"])
                == value_at(fresh, &["colors", "background"])
        {
            colors.insert("background".into(), Value::from(v));
        }
        if let Some(soft) = follow_accent
            && value_at(current, &["colors", "soft"]) == value_at(fresh, &["colors", "soft"])
        {
            colors.insert("soft".into(), Value::Bool(soft));
        }
        set_value(target, &["colors"], Value::Object(colors));
    }
}

fn hex_color(value: Option<&str>) -> Option<u32> {
    let text = value?.trim().strip_prefix('#')?;
    if text.len() == 6 {
        return u32::from_str_radix(text, 16).ok();
    }
    if text.len() == 3 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        let b = text.as_bytes();
        let expanded = format!(
            "{0}{0}{1}{1}{2}{2}",
            b[0] as char, b[1] as char, b[2] as char
        );
        return u32::from_str_radix(&expanded, 16).ok();
    }
    None
}

fn copy_orb(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(orb) = state.get("floating_orb") else {
        return;
    };
    let legacy_orb_size = state
        .get("schema_version")
        .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX))
        .unwrap_or(0)
        < 6;
    if let Some(raw_size) = orb.get("sizePercent") {
        let converted = if legacy_orb_size {
            json_to_clamped_i64(raw_size, i32::MIN as i64, i32::MAX as i64)
                .map(|v| crate::application::migrate_legacy_orb_size_percent(v as i32) as i64)
        } else {
            json_to_clamped_i64(raw_size, 15, 100)
        };
        if let Some(v) = converted {
            set_if_default(target, current, fresh, &["orb", "size"], Value::from(v));
        }
    }
    for (source, dest, min, max) in [
        ("opacity", "opacity", 40, 100),
        ("glassTint", "glass_tint", 0, 40),
        ("glassBorder", "glass_border", 0, 30),
    ] {
        if let Some(v) = orb
            .get(source)
            .and_then(|n| json_to_clamped_i64(n, min, max))
        {
            set_if_default(target, current, fresh, &["orb", dest], Value::from(v));
        }
    }
    for (source, dest) in [
        ("enabled", "enabled"),
        ("autoEnter", "auto_enter"),
        ("glassEnabled", "glass_enabled"),
    ] {
        if let Some(v) = orb.get(source).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["orb", dest], Value::Bool(v));
        }
    }
    if let Some(raw_mat) = orb.get("glassMaterial").and_then(Value::as_str)
        && let Some(mat) = normalize_glass_material(raw_mat)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["orb", "glass_material"],
            Value::String(mat.into()),
        );
    }
    if let Some(pos) = orb.get("position")
        && let (Some(x), Some(y)) = (
            pos.get("x")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
            pos.get("y")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["orb", "position"],
            serde_json::json!([x, y]),
        );
    }
    if let Some(pos) = state.get("meeting_bar_position")
        && let (Some(x), Some(y)) = (
            pos.get("x")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
            pos.get("y")
                .and_then(|v| json_to_clamped_i64(v, i32::MIN as i64, i32::MAX as i64)),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["recorder_position"],
            serde_json::json!([x, y]),
        );
    }
}

fn copy_mouse_gesture(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(mg) = state.get("mouse_gesture") else {
        return;
    };
    for (source, dest) in [
        ("enabled", "shake"),
        ("rapidClickEnabled", "rapid"),
        ("rapidClickInputOnly", "input_only"),
    ] {
        if let Some(v) = mg.get(source).and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["mouse_gesture", dest],
                Value::Bool(v),
            );
        }
    }
    if let Some(v) = mg
        .get("rapidClickCount")
        .and_then(|n| json_to_clamped_u64(n, 3, 10))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["mouse_gesture", "count"],
            Value::from(v),
        );
    }
    if let Some(v) = mg
        .get("sensitivity")
        .and_then(|n| json_to_clamped_u64(n, 0, 100))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["mouse_gesture", "sensitivity"],
            Value::from(v),
        );
    }
    if let Some(mode) = mg.get("mode").and_then(Value::as_str) {
        set_if_default(
            target,
            current,
            fresh,
            &["mouse_gesture", "direct"],
            Value::Bool(mode == "direct"),
        );
    }
}

fn copy_silence(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    for (source, dest) in [
        ("dictationSilenceDisconnectEnabled", "dictation_enabled"),
        ("subtitleSilenceDisconnectEnabled", "subtitle_enabled"),
    ] {
        if let Some(v) = dict.get(source).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["silence", dest], Value::Bool(v));
        }
    }
    for (source, dest) in [
        ("dictationSilenceDisconnectMs", "dictation_ms"),
        ("subtitleSilenceDisconnectMs", "subtitle_ms"),
    ] {
        if let Some(v) = dict
            .get(source)
            .and_then(|n| json_to_clamped_u64(n, 1000, 30_000))
        {
            set_if_default(target, current, fresh, &["silence", dest], Value::from(v));
        }
    }
    for (source, dest) in [
        ("dictationSilenceThreshold", "dictation_threshold"),
        ("subtitleSilenceThreshold", "subtitle_threshold"),
    ] {
        if let Some(v) = dict
            .get(source)
            .and_then(|n| json_to_clamped_f64(n, 0.0001, 0.1))
        {
            set_if_default(target, current, fresh, &["silence", dest], Value::from(v));
        }
    }
}

fn copy_cues(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    for (source, dest) in [("cueEnabled", "enabled"), ("cueHoldEnabled", "hold")] {
        if let Some(v) = dict.get(source).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["cues", dest], Value::Bool(v));
        }
    }
    if let Some(v) = dict
        .get("cueHoldMinutes")
        .and_then(|n| json_to_clamped_u64(n, 0, u8::MAX as u64))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["cues", "minutes"],
            Value::from(v as u8),
        );
    }
    if value_at(current, &["cues", "tones"]) == value_at(fresh, &["cues", "tones"]) {
        let mut tones = value_at(target, &["cues", "tones"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if tones.len() == 2 {
            let mut changed = false;
            for (source, index) in [("cueStart", 0usize), ("cueEnd", 1usize)] {
                if let Some(v) = dict.get(source).and_then(Value::as_str) {
                    tones[index] = Value::String(v.to_owned());
                    changed = true;
                }
            }
            if changed {
                set_value(target, &["cues", "tones"], Value::Array(tones));
            }
        }
    }
}

fn subtitle_curve_index(raw: &str) -> Option<usize> {
    match raw.trim() {
        "ease-out" => Some(0),
        "ease-in-out" => Some(1),
        "linear" => Some(2),
        "ease-in" => Some(3),
        _ => None,
    }
}

fn subtitle_anchor_index(raw: &str) -> Option<usize> {
    match raw.trim() {
        "bottom" => Some(0),
        "center" => Some(1),
        "top" => Some(2),
        _ => None,
    }
}

fn copy_caption_settings(target: &mut Value, current: &Value, fresh: &Value, subtitle: &Value) {
    if !subtitle.is_object() {
        return;
    }
    if let Some(mode) = subtitle
        .get("mode")
        .or_else(|| subtitle.get("displayMode"))
        .and_then(Value::as_str)
    {
        let scroll = match mode.trim() {
            "scroll" => Some(1usize),
            "replace" => Some(0usize),
            _ => None,
        };
        if let Some(v) = scroll {
            set_if_default(target, current, fresh, &["style", "scroll"], Value::from(v));
        }
    }
    if let Some(v) = subtitle
        .get("lineCount")
        .and_then(|n| json_to_clamped_i64(n, 1, 4))
    {
        set_if_default(target, current, fresh, &["style", "lines"], Value::from(v));
    }
    if let Some(pct) = subtitle
        .get("fontSizePercent")
        .and_then(|n| json_to_clamped_f64(n, 1.5, 6.0))
    {
        let tenths = (pct * 10.0).round().clamp(15.0, 60.0) as i64;
        set_if_default(
            target,
            current,
            fresh,
            &["style", "size"],
            Value::from(tenths),
        );
    } else if let Some(raw_size) = subtitle
        .get("fontSize")
        .and_then(|n| json_to_clamped_f64(n, 0.5, 200.0))
    {
        let tenths = if raw_size <= 6.0 {
            (raw_size * 10.0).round().clamp(15.0, 60.0) as i64
        } else {
            (raw_size * 1000.0 / 1080.0).round().clamp(15.0, 60.0) as i64
        };
        set_if_default(
            target,
            current,
            fresh,
            &["style", "size"],
            Value::from(tenths),
        );
    }
    if let Some(v) = subtitle
        .get("widthPercent")
        .and_then(|n| json_to_clamped_i64(n, 20, 70))
    {
        set_if_default(target, current, fresh, &["style", "width"], Value::from(v));
    }
    if let Some(v) = subtitle
        .get("backgroundOpacity")
        .and_then(normalize_opacity_percent)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "opacity"],
            Value::from(v),
        );
    }
    if let Some(v) = subtitle
        .get("rounded")
        .and_then(|n| json_to_clamped_i64(n, 0, 36))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "radius"],
            Value::from(v),
        );
    }
    if let Some(anchor) = subtitle
        .get("anchor")
        .or_else(|| subtitle.get("position"))
        .and_then(Value::as_str)
        .and_then(subtitle_anchor_index)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "position"],
            Value::from(anchor),
        );
    }
    if let Some(pct) = subtitle
        .get("offsetYPercent")
        .and_then(|n| json_to_clamped_f64(n, -17.0, 20.0))
    {
        let units = (pct * 2.0).round().clamp(-34.0, 40.0) as i64;
        set_if_default(
            target,
            current,
            fresh,
            &["style", "offset"],
            Value::from(units),
        );
    }
    if let Some(font) = subtitle
        .get("fontFamily")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "font"],
            Value::String(font.to_owned()),
        );
    }
    if let Some(ink) = hex_color(subtitle.get("textColor").and_then(Value::as_str)) {
        set_if_default(target, current, fresh, &["style", "ink"], Value::from(ink));
    }
    if let Some(back) = hex_color(subtitle.get("backgroundColor").and_then(Value::as_str)) {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "back"],
            Value::from(back),
        );
    }
    for (source, dest) in [
        ("motionEnabled", "motion"),
        ("fadeEnabled", "fade"),
        ("clickThrough", "click_through"),
        ("translationEnabled", "translate"),
    ] {
        if let Some(v) = subtitle.get(source).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["style", dest], Value::Bool(v));
        }
    }
    if let Some(v) = subtitle
        .get("motionDurationMs")
        .and_then(|n| json_to_clamped_i64(n, 60, 400))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "motion_ms"],
            Value::from(v),
        );
    }
    if let Some(v) = subtitle
        .get("fadeDurationMs")
        .and_then(|n| json_to_clamped_i64(n, 60, 500))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "fade_ms"],
            Value::from(v),
        );
    }
    if let Some(curve) = subtitle
        .get("motionEasing")
        .or_else(|| subtitle.get("motionCurve"))
        .and_then(Value::as_str)
        .and_then(subtitle_curve_index)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "motion_curve"],
            Value::from(curve),
        );
    }
    if let Some(curve) = subtitle
        .get("fadeEasing")
        .or_else(|| subtitle.get("fadeCurve"))
        .and_then(Value::as_str)
        .and_then(subtitle_curve_index)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "fade_curve"],
            Value::from(curve),
        );
    }
    if let Some(v) = subtitle.get("translationLayout").and_then(Value::as_str) {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "translation_only"],
            Value::Bool(v == "translationOnly"),
        );
        if v == "bilingual" {
            set_if_default(
                target,
                current,
                fresh,
                &["caption_bilingual"],
                Value::Bool(true),
            );
        }
    } else if let Some(show_orig) = subtitle.get("showOriginal").and_then(Value::as_bool) {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "translation_only"],
            Value::Bool(!show_orig),
        );
        if show_orig {
            set_if_default(
                target,
                current,
                fresh,
                &["caption_bilingual"],
                Value::Bool(true),
            );
        }
    }
    if let Some(v) = subtitle.get("translationOrder").and_then(Value::as_str) {
        set_if_default(
            target,
            current,
            fresh,
            &["style", "source_first"],
            Value::Bool(v == "sourceFirst"),
        );
    }
    if let Some(source) = subtitle
        .get("translationSourceLang")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        set_if_default(
            target,
            current,
            fresh,
            &["caption_languages", "source"],
            Value::String(source.to_owned()),
        );
    }
    if let Some(target_lang) = subtitle
        .get("translationTargetLang")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        set_if_default(
            target,
            current,
            fresh,
            &["caption_languages", "target"],
            Value::String(target_lang.to_owned()),
        );
    }
    if let Some(src) = subtitle.get("source").and_then(Value::as_str).map(str::trim) {
        if src == "system" || src == "system:default" {
            set_if_default(
                target,
                current,
                fresh,
                &["caption_output"],
                Value::String(String::new()),
            );
        } else if let Some(dev) = src.strip_prefix("system:") {
            let dev = dev.trim();
            if !dev.is_empty() {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["caption_output"],
                    Value::String(dev.to_owned()),
                );
            }
        }
    }
    let output_mode = if let Some(mode) = subtitle.get("outputMode").and_then(Value::as_str) {
        match mode.trim() {
            "spout2" => Some(if cfg!(windows) { 2usize } else { 0usize }),
            "obs" => Some(1usize),
            "desktop" => Some(0usize),
            _ => None,
        }
    } else if subtitle.get("spoutEnabled").and_then(Value::as_bool) == Some(true) {
        Some(if cfg!(windows) { 2usize } else { 0usize })
    } else if subtitle.get("obsOutputEnabled").and_then(Value::as_bool) == Some(true) {
        Some(1usize)
    } else {
        None
    };
    if let Some(mode) = output_mode {
        set_if_default(
            target,
            current,
            fresh,
            &["broadcast", "mode"],
            Value::from(mode),
        );
    }
}

fn copy_hotwords(target: &mut Value, current: &Value, fresh: &Value, customization: &Value) {
    let Some(items) = customization.get("hotwords").and_then(Value::as_array) else {
        return;
    };
    let words: Vec<Value> = items
        .iter()
        .filter_map(|item| {
            let text = item.get("text").and_then(Value::as_str)?;
            let weight = item
                .get("weight")
                .and_then(|w| {
                    json_to_clamped_i64(
                        w,
                        crate::application::MIN_HOTWORD_WEIGHT as i64,
                        crate::application::MAX_HOTWORD_WEIGHT as i64,
                    )
                })
                .unwrap_or(crate::application::DEFAULT_HOTWORD_WEIGHT as i64);
            Some(serde_json::json!({"text": text, "weight": weight}))
        })
        .collect();
    if !words.is_empty() {
        set_if_default(target, current, fresh, &["hotwords"], Value::Array(words));
    }
}

fn copy_rules(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let Some(items) = dict.get("localRules").and_then(Value::as_array) else {
        return;
    };
    let rules: Vec<Value> = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_owned();
            let find = item
                .get("find")
                .or_else(|| item.get("term"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let pattern = item.get("pattern").and_then(Value::as_str).unwrap_or("");
            let mode = match item.get("mode").and_then(Value::as_str) {
                Some("find") => "find",
                Some("regex") => "regex",
                _ => {
                    if !find.trim().is_empty() {
                        "find"
                    } else {
                        "regex"
                    }
                }
            };
            let str_list = |key: &str| -> Vec<Value> {
                item.get(key)
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| Value::String(s.to_owned()))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Some(serde_json::json!({
                "id": id,
                "enabled": item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                "mode": mode,
                "find": find,
                "aliases": str_list("aliases"),
                "blacklist": str_list("blacklist"),
                "pattern": pattern,
                "flags": item.get("flags").and_then(Value::as_str).unwrap_or("g"),
                "replacement": item.get("replacement").and_then(Value::as_str).unwrap_or(""),
                "builtin": item.get("builtin").and_then(Value::as_bool).unwrap_or(false),
                "note": item.get("note").and_then(Value::as_str).unwrap_or("")
            }))
        })
        .collect();
    if !rules.is_empty() {
        set_if_default(target, current, fresh, &["rule_table"], Value::Array(rules));
    }
}

fn copy_snippets(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let Some(items) = dict.get("snippets").and_then(Value::as_array) else {
        return;
    };
    let snippets: Vec<Value> = items
        .iter()
        .map(|item| {
            serde_json::json!({
                "id": item.get("id").and_then(Value::as_str).unwrap_or(""),
                "enabled": item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                "trigger": item.get("trigger").and_then(Value::as_str).unwrap_or(""),
                "aliases": item.get("aliases").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
                "shortcut_code": item.get("shortcutCode").and_then(Value::as_str).unwrap_or(""),
                "content": item.get("content").and_then(Value::as_str).unwrap_or("")
            })
        })
        .collect();
    if !snippets.is_empty() {
        set_if_default(
            target,
            current,
            fresh,
            &["snippets"],
            Value::Array(snippets),
        );
    }
}

fn copy_ime(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(source) = state.get("ime").filter(|v| v.is_object()) else {
        return;
    };
    for (source_key, dest) in [
        ("enabled", "enabled"),
        ("learningEnabled", "learning_enabled"),
        ("autocorrectEnabled", "autocorrect_enabled"),
        ("fuzzyPinyin", "fuzzy_pinyin"),
        ("shiftToggleEn", "shift_toggle_en"),
        ("screenHotwordsEnabled", "screen_hotwords_enabled"),
        ("aiCorrectionEnabled", "ai_correction_enabled"),
        ("aiCompletionEnabled", "ai_completion_enabled"),
        ("grammarModelEnabled", "grammar_model_enabled"),
    ] {
        if let Some(v) = source.get(source_key).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["ime", dest], Value::Bool(v));
        }
    }
    if let Some(v) = source
        .get("schemaId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        set_if_default(
            target,
            current,
            fresh,
            &["ime", "schema_id"],
            Value::String(v.to_owned()),
        );
    }
    if let Some(v) = source
        .get("rankingMode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        set_if_default(
            target,
            current,
            fresh,
            &["ime", "ranking_mode"],
            Value::String(v.to_owned()),
        );
    } else if let Some(rerank) = source.get("aiRerankEnabled").and_then(Value::as_bool) {
        set_if_default(
            target,
            current,
            fresh,
            &["ime", "ranking_mode"],
            Value::String(if rerank { "sayit" } else { "basic" }.into()),
        );
    }
    if let Some(v) = source.get("shuangpinScheme") {
        if v.is_null() {
            set_if_default(target, current, fresh, &["ime", "shuangpin_scheme"], Value::Null);
        } else if let Some(s) = v.as_str() {
            set_if_default(
                target,
                current,
                fresh,
                &["ime", "shuangpin_scheme"],
                Value::String(s.to_owned()),
            );
        }
    }
    if let Some(v) = source
        .get("pageSize")
        .and_then(|n| json_to_clamped_u64(n, 3, 9))
    {
        set_if_default(
            target,
            current,
            fresh,
            &["ime", "page_size"],
            Value::from(v as u8),
        );
    }
}

fn is_press_hold_trigger(item: &Value) -> bool {
    item.get("press_hold_mode")
        .or_else(|| item.get("pressHoldMode"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || matches!(
            item.get("triggerMode")
                .or_else(|| item.get("trigger_mode"))
                .and_then(Value::as_str),
            Some("pressHold" | "press_hold" | "hold")
        )
}

fn copy_shortcuts(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if let Some(dictation) = state.get("dictation") {
        let mut bindings = Vec::new();
        if let Some(key) = shortcut(dictation) {
            bindings.push(serde_json::json!({
                "key": key,
                "hold": is_press_hold_trigger(dictation)
            }));
        }
        if let Some(extra) = dictation.get("extra_shortcuts").and_then(Value::as_array) {
            for item in extra.iter().take(4) {
                if let Some(key) = shortcut(item) {
                    bindings.push(serde_json::json!({
                        "key": key,
                        "hold": is_press_hold_trigger(item)
                    }));
                }
            }
        }
        if !bindings.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["shortcuts"],
                Value::Array(bindings),
            );
        }
    }
    if let Some(shortcuts) = state.get("assistant_shortcuts") {
        for (index, name) in ["translateSpeech", "editSelection", "ask"]
            .into_iter()
            .enumerate()
        {
            let Some(item) = shortcuts.get(name) else {
                continue;
            };
            let caps_lock = item
                .get("capsLock")
                .or_else(|| item.get("caps_lock"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let code = item
                .get("keyCode")
                .or_else(|| item.get("key_code"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if caps_lock && !code.trim().is_empty() && !code.eq_ignore_ascii_case("capslock") {
                let invalid = normalize_key(code, false);
                let legacy_value = value_at(current, &["assistant_keys"])
                    .and_then(Value::as_array)
                    .and_then(|keys| keys.get(index))
                    .and_then(Value::as_str);
                if legacy_value == Some(invalid.as_str()) {
                    let replacement = shortcut(item).unwrap_or_default();
                    if let Some(keys) = target
                        .get_mut("assistant_keys")
                        .and_then(Value::as_array_mut)
                        && let Some(key) = keys.get_mut(index)
                    {
                        *key = Value::String(replacement);
                    }
                    if let Some(holds) = target
                        .get_mut("assistant_holds")
                        .and_then(Value::as_array_mut)
                        && let Some(hold) = holds.get_mut(index)
                    {
                        *hold = Value::Bool(is_press_hold_trigger(item));
                    }
                }
            }
        }
    }
    if let Some(key) = state.get("subtitle_shortcut").and_then(shortcut) {
        set_if_default(target, current, fresh, &["caption_key"], Value::String(key));
    }
    if let Some(shortcuts) = state.get("assistant_shortcuts") {
        let keys = ["translateSpeech", "editSelection", "ask"]
            .map(|name| shortcuts.get(name).and_then(shortcut).unwrap_or_default());
        let holds = ["translateSpeech", "editSelection", "ask"].map(|name| {
            shortcuts
                .get(name)
                .is_some_and(is_press_hold_trigger)
        });
        if keys.iter().any(|key| !key.is_empty()) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant_keys"],
                serde_json::to_value(keys).unwrap(),
            );
            set_if_default(
                target,
                current,
                fresh,
                &["assistant_holds"],
                serde_json::to_value(holds).unwrap(),
            );
        }
    }
}

fn repair_v14_shortcuts_and_triggers(
    imported: &mut Preferences,
    current: &Preferences,
    fresh: &Preferences,
    state: &Value,
) {
    let platform = crate::shortcuts::host_os();
    if let Some(orb) = state.get("floating_orb") {
        if current.orb.enabled == fresh.orb.enabled
            && let Some(enabled) = orb.get("enabled").and_then(Value::as_bool)
        {
            imported.orb.enabled = enabled;
        }
        if current.orb.auto_enter == fresh.orb.auto_enter
            && let Some(auto_enter) = orb.get("autoEnter").and_then(Value::as_bool)
        {
            imported.orb.auto_enter = auto_enter;
        }
    }
    if current.mouse_gesture == fresh.mouse_gesture
        && let Some(mg) = state.get("mouse_gesture")
    {
        if let Some(v) = mg.get("enabled").and_then(Value::as_bool) {
            imported.mouse_gesture.shake = v;
        }
        if let Some(v) = mg.get("rapidClickEnabled").and_then(Value::as_bool) {
            imported.mouse_gesture.rapid = v;
        }
        if let Some(v) = mg.get("rapidClickInputOnly").and_then(Value::as_bool) {
            imported.mouse_gesture.input_only = v;
        }
        if let Some(v) = mg
            .get("rapidClickCount")
            .and_then(|n| json_to_clamped_u64(n, 3, 10))
        {
            imported.mouse_gesture.count = v as u8;
        }
        if let Some(v) = mg
            .get("sensitivity")
            .and_then(|n| json_to_clamped_u64(n, 0, 100))
        {
            imported.mouse_gesture.sensitivity = v as u8;
        }
        if let Some(mode) = mg.get("mode").and_then(Value::as_str) {
            imported.mouse_gesture.direct = mode == "direct";
        }
    }
    for key in &mut imported.assistant_keys {
        if !key.trim().is_empty() && crate::shortcuts::parse_shortcut(key, platform).is_err() {
            key.clear();
        }
    }
    if let Some(dictation) = state.get("dictation") {
        if current.shortcuts == fresh.shortcuts
            && let Some(primary) = shortcut(dictation)
        {
            let mut next_shortcuts = imported.shortcuts.clone();
            next_shortcuts.0[0] = crate::application::Binding {
                key: primary,
                hold: is_press_hold_trigger(dictation),
            };
            if crate::shortcuts::validate_hotkeys_with_holds(
                &next_shortcuts,
                &imported.assistant_keys,
                &imported.assistant_holds,
                &imported.caption_key,
                &imported.profiles,
                platform,
            )
            .is_ok()
            {
                imported.shortcuts = next_shortcuts;
            }
        }
        if let Some(extra) = dictation.get("extra_shortcuts").and_then(Value::as_array) {
            for item in extra {
                let Some(candidate) = shortcut(item) else {
                    continue;
                };
                let hold = is_press_hold_trigger(item);
                if let Some(idx) = (1..imported.shortcuts.0.len()).find(|&i| {
                    imported.shortcuts.0[i].key == candidate && !imported.shortcuts.0[i].hold && hold
                }) {
                    let mut next_shortcuts = imported.shortcuts.clone();
                    next_shortcuts.0[idx].hold = true;
                    if crate::shortcuts::validate_hotkeys_with_holds(
                        &next_shortcuts,
                        &imported.assistant_keys,
                        &imported.assistant_holds,
                        &imported.caption_key,
                        &imported.profiles,
                        platform,
                    )
                    .is_ok()
                    {
                        imported.shortcuts = next_shortcuts;
                    }
                    continue;
                }
                if imported
                    .shortcuts
                    .0
                    .iter()
                    .any(|b| b.key == candidate && b.hold == hold)
                {
                    continue;
                }
                if imported.shortcuts.0.len() >= crate::application::Shortcuts::LIMIT {
                    continue;
                }
                let mut next_shortcuts = imported.shortcuts.clone();
                next_shortcuts.0.push(crate::application::Binding {
                    key: candidate,
                    hold,
                });
                if crate::shortcuts::validate_hotkeys_with_holds(
                    &next_shortcuts,
                    &imported.assistant_keys,
                    &imported.assistant_holds,
                    &imported.caption_key,
                    &imported.profiles,
                    platform,
                )
                .is_ok()
                {
                    imported.shortcuts = next_shortcuts;
                }
            }
        }
        if let Some(formal_profiles) = dictation.get("profiles").and_then(Value::as_array) {
            for fprof in formal_profiles {
                let Some(fid) = fprof.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(candidate) = shortcut(fprof) else {
                    continue;
                };
                let hold = is_press_hold_trigger(fprof);
                let Some(idx) = imported.profiles.iter().position(|p| p.id == fid) else {
                    continue;
                };
                let cur_key = imported.profiles[idx].shortcut_key.trim().to_owned();
                if cur_key.is_empty() || (cur_key == candidate && !imported.profiles[idx].shortcut_hold && hold) {
                    let mut next_profiles = imported.profiles.clone();
                    next_profiles[idx].shortcut_key = candidate;
                    next_profiles[idx].shortcut_hold = hold;
                    if crate::shortcuts::validate_hotkeys_with_holds(
                        &imported.shortcuts,
                        &imported.assistant_keys,
                        &imported.assistant_holds,
                        &imported.caption_key,
                        &next_profiles,
                        platform,
                    )
                    .is_ok()
                    {
                        imported.profiles = next_profiles;
                    }
                }
            }
        }
    }
    if imported.caption_key.trim().is_empty()
        && let Some(candidate) = state.get("subtitle_shortcut").and_then(shortcut)
        && crate::shortcuts::validate_hotkeys_with_holds(
            &imported.shortcuts,
            &imported.assistant_keys,
            &imported.assistant_holds,
            &candidate,
            &imported.profiles,
            platform,
        )
        .is_ok()
    {
        imported.caption_key = candidate;
    }
    if let Some(shortcuts) = state.get("assistant_shortcuts") {
        for (idx, name) in ["translateSpeech", "editSelection", "ask"]
            .into_iter()
            .enumerate()
        {
            let Some(item) = shortcuts.get(name) else {
                continue;
            };
            let Some(candidate) = shortcut(item) else {
                continue;
            };
            let hold = is_press_hold_trigger(item);
            let cur_key = imported.assistant_keys[idx].trim();
            if cur_key == candidate {
                if !imported.assistant_holds[idx] && hold {
                    let mut next_holds = imported.assistant_holds;
                    next_holds[idx] = true;
                    if crate::shortcuts::validate_hotkeys_with_holds(
                        &imported.shortcuts,
                        &imported.assistant_keys,
                        &next_holds,
                        &imported.caption_key,
                        &imported.profiles,
                        platform,
                    )
                    .is_ok()
                    {
                        imported.assistant_holds = next_holds;
                    }
                }
                continue;
            }
            if !cur_key.is_empty() {
                continue;
            }
            let mut next_assistant = imported.assistant_keys.clone();
            next_assistant[idx] = candidate;
            let mut next_holds = imported.assistant_holds;
            next_holds[idx] = hold;
            if crate::shortcuts::validate_hotkeys_with_holds(
                &imported.shortcuts,
                &next_assistant,
                &next_holds,
                &imported.caption_key,
                &imported.profiles,
                platform,
            )
            .is_ok()
            {
                imported.assistant_keys = next_assistant;
                imported.assistant_holds = next_holds;
            }
        }
    }
}

fn shortcut(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    let code = object
        .get("key_code")
        .or_else(|| object.get("keyCode"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let caps_lock = object
        .get("caps_lock")
        .or_else(|| object.get("capsLock"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_caps_chord =
        caps_lock && !code.trim().is_empty() && !code.eq_ignore_ascii_case("capslock");
    if is_caps_chord && !cfg!(windows) {
        return None;
    }
    let mut parts = Vec::new();
    if is_caps_chord {
        parts.push("capslock");
    }
    if object.get("ctrl").and_then(Value::as_bool).unwrap_or(false) {
        parts.push("ctrl");
    }
    if object.get("alt").and_then(Value::as_bool).unwrap_or(false) {
        parts.push("alt");
    }
    if object
        .get("shift")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        parts.push("shift");
    }
    if object.get("meta").and_then(Value::as_bool).unwrap_or(false) {
        parts.push(if cfg!(windows) { "win" } else { "mod" });
    }
    let key = normalize_key(code, caps_lock && !is_caps_chord);
    if key.is_empty() {
        return None;
    }
    parts.push(&key);
    let joined = parts.join("+");
    let platform = crate::shortcuts::host_os();
    crate::shortcuts::parse_shortcut(&joined, platform)
        .ok()
        .and_then(|parsed| parsed.canonical(platform))
}

fn normalize_key(code: &str, caps_lock: bool) -> String {
    let raw = code.trim();
    if raw.is_empty() && caps_lock {
        return "capslock".into();
    }
    if let Some(rest) = raw.strip_prefix("Key")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_alphabetic()
    {
        return rest.to_ascii_lowercase();
    }
    if let Some(rest) = raw.strip_prefix("Digit")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_digit()
    {
        return rest.to_owned();
    }
    match raw {
        "CapsLock" | "CAPSLOCK" | "capslock" => "capslock".into(),
        "Space" => "space".into(),
        "Enter" => "enter".into(),
        "Tab" => "tab".into(),
        "Escape" | "Esc" => "esc".into(),
        "Backspace" => "backspace".into(),
        other => other.to_ascii_lowercase(),
    }
}

fn native_execution_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "custom" => Some("Custom"),
        "local" => Some("Local"),
        "cloud" => Some("Cloud"),
        _ => None,
    }
}

fn native_polish_model(model: &str) -> Option<&'static str> {
    match model {
        "local-polish-1.7b" => Some("Light"),
        "local-polish-4b" => Some("Balanced"),
        "local-polish-9b" => Some("Large"),
        _ => None,
    }
}

fn native_speech_model(model: &str) -> Option<&'static str> {
    match model {
        "local-qwen3-asr-1.7b-sentence-q5" => Some("Qwen17"),
        "local-qwen3-asr-0.6b-sentence-q5" => Some("Qwen06"),
        "local-funasr-nano-sentence-int8" => Some("FunAsr"),
        "local-cohere-transcribe-2-sentence-q5" => Some("Cohere"),
        "local-cohere-transcribe-2-nano-sentence-q5" => Some("CohereNano"),
        "local-sensevoice-small-int8" => Some("SenseVoice"),
        "sensevoice-local" | "sensevoice-local-file" | "local-sensevoice" => Some("SenseVoice"),
        _ => None,
    }
}

fn native_speech_model_key(model: &str) -> Option<&'static str> {
    match native_speech_model(model)? {
        "Qwen17" => Some("local:qwen17"),
        "Qwen06" => Some("local:qwen06"),
        "FunAsr" => Some("local:funasr"),
        "Cohere" => Some("local:cohere"),
        "CohereNano" => Some("local:cohere-nano"),
        "SenseVoice" => Some("local:sensevoice"),
        _ => None,
    }
}

fn speech_model_enum(model: &str) -> Option<crate::application::SpeechModel> {
    use crate::application::SpeechModel;
    match native_speech_model(model)? {
        "Qwen17" => Some(SpeechModel::Qwen17),
        "Qwen06" => Some(SpeechModel::Qwen06),
        "FunAsr" => Some(SpeechModel::FunAsr),
        "Cohere" => Some(SpeechModel::Cohere),
        "CohereNano" => Some(SpeechModel::CohereNano),
        "SenseVoice" => Some(SpeechModel::SenseVoice),
        _ => None,
    }
}

fn is_builtin_dedicated_translation_model(model: &str) -> bool {
    let model = model.trim();
    crate::engine::cloud::wire::QWEN_MT
        .iter()
        .any(|p| p.value == model)
        || crate::engine::cloud::registry::model_info(model)
            .is_some_and(|info| info.category == "translation")
}

fn resolve_plugin_id_for_provider(state: &Value, pid: &str) -> Option<String> {
    let trimmed = pid.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("plugin:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(rest.to_owned());
    }
    formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|prof| prof.get("id").and_then(Value::as_str) == Some(trimmed))
                .and_then(|prof| prof.get("kind").and_then(Value::as_str))
                .and_then(|kind| kind.trim().strip_prefix("plugin:"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
}

fn has_effective_cloud_default_llm(state: &Value) -> bool {
    if state
        .pointer("/app_settings/executionModePrefs/mode")
        .and_then(Value::as_str)
        == Some("local")
    {
        return false;
    }
    let Some(profile) = default_profile(state, "llm") else {
        return false;
    };
    if profile.get("enabled").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    let id = profile
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let kind = profile
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if id.is_empty() || kind.starts_with("model-pack:") || kind.starts_with("builtin-") {
        return false;
    }
    if !(kind.starts_with("llm:")
        || kind.starts_with("sdk:")
        || kind.starts_with("acp:")
        || kind.starts_with("plugin:"))
    {
        return false;
    }
    let config = &profile["config"];
    let model = config
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            kind.starts_with("acp:")
                .then(|| {
                    config
                        .get("models")
                        .and_then(Value::as_array)
                        .and_then(|arr| {
                            arr.iter().find_map(|item| {
                                item.get("name")
                                    .and_then(Value::as_str)
                                    .or_else(|| item.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                            })
                        })
                })
                .flatten()
        });
    let Some(model) = model else {
        return false;
    };
    if kind.starts_with("llm:") || kind.starts_with("sdk:") {
        let adapter = kind
            .strip_prefix("llm:")
            .or_else(|| kind.strip_prefix("sdk:"))
            .unwrap_or(kind);
        if crate::services::is_hidden_llm_model(adapter, model) {
            return false;
        }
    }
    true
}

/// 若裸云端 ASR 模型归属于 5 家可添加型官方 ASR+LLM 供应商（DeepSeek / MiMo / 智谱 / MiniMax / Gemini），
/// 且正式版中启用的是带后缀的实例（如 `llm-bigmodel-xxxx`）而非固定内置 ID，则映射为 `custom-asr:{profile_id}:{model}`。
fn resolve_cloud_asr_model_id(state: &Value, raw_model: &str) -> String {
    let model = crate::engine::cloud::registry::current_asr_model_id(raw_model.trim());
    let Some(info) = crate::engine::cloud::registry::model_info(model) else {
        return model.to_owned();
    };
    let Some(&(_, adapter)) = ADDABLE_OFFICIAL_ASR_PROVIDERS
        .iter()
        .find(|&&(pid, _)| pid == info.provider_id)
    else {
        return model.to_owned();
    };
    let Some(profiles) = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
    else {
        return model.to_owned();
    };
    let expected_kind = format!("llm:{adapter}");
    let enabled_matching: Vec<&str> = profiles
        .iter()
        .filter(|p| {
            p.get("enabled").and_then(Value::as_bool) != Some(false)
                && p.get("kind").and_then(Value::as_str).map(str::trim) == Some(expected_kind.as_str())
        })
        .filter_map(|p| {
            p.get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .collect();
    if enabled_matching.is_empty() || enabled_matching.contains(&info.provider_id.as_str()) {
        return model.to_owned();
    }
    let default_asr = formal_providers(state)
        .and_then(|p| p.pointer("/defaults/asr"))
        .and_then(Value::as_str)
        .map(str::trim);
    let chosen_id = default_asr
        .filter(|id| enabled_matching.contains(id))
        .unwrap_or(enabled_matching[0]);
    format!("custom-asr:{chosen_id}:{model}")
}

fn find_installed_extra_asr_pack_id(model: &str, usage: Recognition) -> Option<String> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    crate::packs::installed_extra_packs()
        .into_iter()
        .find(|pack| {
            pack.kind() == crate::packs::ExtraPackKind::Asr
                && (pack.manifest.id == model
                    || pack.manifest.models.iter().any(|m| m.id == model))
                && pack.supports_scene(usage)
        })
        .map(|pack| pack.manifest.id)
}

fn state_is_cloud_execution_mode(state: &Value) -> bool {
    state
        .pointer("/app_settings/executionModePrefs/mode")
        .and_then(Value::as_str)
        .map(str::trim)
        == Some("cloud")
}

fn is_builtin_model_pack_id(pack_id: &str) -> bool {
    let pack_id = pack_id.trim();
    crate::application::Polish::from_key(pack_id).is_some()
        || crate::packs::Pack::ALL
            .into_iter()
            .any(|p| p.manifest().id == pack_id)
        || matches!(pack_id, "official.ppocr-mnn" | "official.ppocr-v6-tiny")
}

fn builtin_polish_from_profile(profile: &Value) -> Option<crate::application::Polish> {
    let id = profile.get("id").and_then(Value::as_str).unwrap_or("");
    let kind = profile.get("kind").and_then(Value::as_str).unwrap_or("");
    crate::application::Polish::from_key(id).or_else(|| {
        kind.trim()
            .strip_prefix("model-pack:")
            .and_then(crate::application::Polish::from_key)
    })
}

fn profile_has_polish_capability(profile: &Value) -> bool {
    profile
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|caps| {
            caps.iter().filter_map(Value::as_str).any(|c| {
                let c = c.trim();
                c.eq_ignore_ascii_case("polish") || c.eq_ignore_ascii_case("llm")
            })
        })
}

fn is_model_pack_or_builtin_provider(state: &Value, pid: &str) -> bool {
    let pid = pid.trim();
    if pid.is_empty() {
        return false;
    }
    if pid.starts_with("model-pack:")
        || pid.starts_with("builtin-")
        || crate::application::Polish::from_key(pid).is_some()
    {
        return true;
    }
    formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|entry| entry.get("id").and_then(Value::as_str).map(str::trim) == Some(pid))
        })
        .and_then(|entry| entry.get("kind").and_then(Value::as_str))
        .map(str::trim)
        .is_some_and(|kind| kind.starts_with("model-pack:") || kind.starts_with("builtin-"))
}

fn resolve_builtin_local_polish(
    state: &Value,
    pid: &str,
    model: &str,
) -> Option<crate::application::Polish> {
    use crate::application::Polish;
    let pid = pid.trim();
    let model = model.trim();
    if pid == "default" {
        let profile = default_profile(state, "llm")?;
        if profile.get("enabled").and_then(Value::as_bool) == Some(false) {
            return None;
        }
        return builtin_polish_from_profile(profile);
    }
    if !pid.is_empty() {
        if let Some(pack_id) = pid.strip_prefix("model-pack:") {
            return Polish::from_key(pack_id);
        }
        if let Some(local) = Polish::from_key(pid) {
            return Some(local);
        }
        if let Some(profile) = formal_providers(state)
            .and_then(|p| p.get("profiles"))
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter().find(|entry| {
                    entry.get("id").and_then(Value::as_str).map(str::trim) == Some(pid)
                })
            })
        {
            return builtin_polish_from_profile(profile);
        }
        return None;
    }
    if model.is_empty() {
        return None;
    }
    if let Some(pack_id) = model.strip_prefix("model-pack:") {
        return Polish::from_key(pack_id);
    }
    Polish::from_key(model)
}

fn validate_extra_local_polish_pack(
    state: &Value,
    pack_id: &str,
    profile: Option<&Value>,
) -> Option<String> {
    let pack_id = pack_id.trim();
    if pack_id.is_empty() || is_builtin_model_pack_id(pack_id) {
        return None;
    }
    let matched_profile = profile.or_else(|| {
        let target_kind = format!("model-pack:{pack_id}");
        formal_providers(state)
            .and_then(|p| p.get("profiles"))
            .and_then(Value::as_array)?
            .iter()
            .find(|entry| {
                entry.get("kind").and_then(Value::as_str).map(str::trim)
                    == Some(target_kind.as_str())
            })
    });
    if let Some(entry) = matched_profile {
        return profile_has_polish_capability(entry).then(|| pack_id.to_owned());
    }
    crate::packs::installed_extra_packs()
        .into_iter()
        .any(|pack| {
            pack.manifest.id == pack_id && pack.kind() == crate::packs::ExtraPackKind::Polish
        })
        .then(|| pack_id.to_owned())
}

/// 仅解析第三方且具备整理能力的本地模型包 ID；内置整理/识别/OCR 包与第三方非整理包一律拒绝。
/// 当 `pid` 为 `"default"` 或明确供应商时按该供应商得出结论后直接返回，仅 `pid` 为空时才看 `model`。
fn resolve_extra_local_polish_pack_id(state: &Value, pid: &str, model: &str) -> Option<String> {
    let pid = pid.trim();
    let model = model.trim();
    if pid == "default" {
        let profile = default_profile(state, "llm")?;
        if profile.get("enabled").and_then(Value::as_bool) == Some(false) {
            return None;
        }
        let pack_id = profile
            .get("kind")
            .and_then(Value::as_str)
            .and_then(|k| k.trim().strip_prefix("model-pack:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        return validate_extra_local_polish_pack(state, pack_id, Some(profile));
    }
    if !pid.is_empty() {
        if let Some(pack_id) = pid
            .strip_prefix("model-pack:")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return validate_extra_local_polish_pack(state, pack_id, None);
        }
        let entry = formal_providers(state)
            .and_then(|p| p.get("profiles"))
            .and_then(Value::as_array)?
            .iter()
            .find(|entry| entry.get("id").and_then(Value::as_str).map(str::trim) == Some(pid))?;
        let pack_id = entry
            .get("kind")
            .and_then(Value::as_str)
            .and_then(|k| k.trim().strip_prefix("model-pack:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        return validate_extra_local_polish_pack(state, pack_id, Some(entry));
    }
    if model.is_empty() {
        return None;
    }
    if let Some(pack_id) = model
        .strip_prefix("model-pack:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return validate_extra_local_polish_pack(state, pack_id, None);
    }
    let profiles = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)?;
    for entry in profiles {
        let Some(pack_id) = entry
            .get("kind")
            .and_then(Value::as_str)
            .and_then(|k| k.trim().strip_prefix("model-pack:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let entry_id = entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if pack_id == model || entry_id == model {
            return validate_extra_local_polish_pack(state, pack_id, Some(entry));
        }
    }
    None
}

fn find_state_extra_pack_asr_id(state: &Value, raw_model: &str) -> Option<String> {
    let trimmed = raw_model.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(pack_id) = trimmed
        .strip_prefix("model-pack:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(pack_id.to_owned());
    }
    let profiles = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)?;
    for profile in profiles {
        let Some(pack_id) = profile
            .get("kind")
            .and_then(Value::as_str)
            .and_then(|k| k.trim().strip_prefix("model-pack:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let pid = profile
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if pack_id == trimmed || pid == trimmed {
            return Some(pack_id.to_owned());
        }
    }
    None
}

const LEGACY_OBS_PASSWORD_VAULT_KEY: &str = "credential:v1:provider:obs-websocket:password";

/// 对 `schema_version < 4` 的旧状态，在剥离明文密钥前将 `providers.profiles[*].config` 中的明文
/// `apiKey`/`secret`/`token` 以及 `obs_overlay.obsPassword` 安全写入 `LocalCredentialVault`（仅目标键为空时写入，不覆盖已有凭据）。
fn migrate_legacy_plaintext_credentials(cred_dir: &Path, state: &Value) -> Result<usize, String> {
    let mut migrated = 0usize;
    let save_if_empty = |key: &str, secret: &str| -> Result<bool, String> {
        let secret = secret.trim();
        if secret.is_empty() {
            return Ok(false);
        }
        if crate::services::credential(Some(cred_dir.to_path_buf()), key)?
            .is_some_and(|existing| !existing.trim().is_empty())
        {
            return Ok(false);
        }
        crate::services::save_credential_only(cred_dir.to_path_buf(), key, secret)?;
        Ok(true)
    };

    if let Some(obs_pw) = state
        .pointer("/obs_overlay/obsPassword")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && save_if_empty(LEGACY_OBS_PASSWORD_VAULT_KEY, obs_pw)?
    {
        migrated += 1;
    }

    let schema_version = state
        .get("schema_version")
        .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX))
        .unwrap_or(1);
    if schema_version >= 4 {
        return Ok(migrated);
    }

    let Some(profiles) = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
    else {
        return Ok(migrated);
    };
    for profile in profiles {
        let raw_id = profile
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let raw_kind = profile
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if raw_id.is_empty() {
            continue;
        }
        let (profile_id, kind) = if raw_id == "funasr" || raw_kind == "alibabacloud-funasr" {
            ("bailian", "sdk:bailian")
        } else {
            (raw_id, raw_kind)
        };
        let mut declared_secrets = std::collections::HashSet::new();
        if let Some(fields) = profile.get("configFields").and_then(Value::as_array) {
            for field in fields {
                let is_secret = field.get("secret").and_then(Value::as_bool) == Some(true)
                    || field
                        .get("fieldType")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t.eq_ignore_ascii_case("password"));
                if is_secret
                    && let Some(key) = field
                        .get("key")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    declared_secrets.insert(key.to_owned());
                }
            }
        }
        let Some(cfg) = profile.get("config").and_then(Value::as_object) else {
            continue;
        };
        for (field, val) in cfg {
            if !is_sensitive_provider_config_key(field) && !declared_secrets.contains(field) {
                continue;
            }
            let Some(secret) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let account_key = if let Some(plugin_id) = kind
                .strip_prefix("plugin:")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                format!("credential:v1:plugin:{plugin_id}:{profile_id}:{field}")
            } else {
                format!("credential:v1:provider:{profile_id}:{field}")
            };
            if save_if_empty(&account_key, secret)? {
                migrated += 1;
            }
        }
    }
    Ok(migrated)
}

fn normalize_asr_model_value(val: &mut Value) {
    if let Some(raw) = val.as_str() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let norm = crate::engine::cloud::registry::current_asr_model_id(trimmed);
            if norm != raw {
                *val = Value::String(norm.to_owned());
            }
        }
    }
}

/// 在内存中将跨老版本正式态 JSON 归一化到当前语义（对齐 `src-tauri/src/persistence.rs` 与 `application/settings.rs`）：
/// - `funasr`/`alibabacloud-funasr` → `bailian`/`sdk:bailian`（LLM 默认回落 `llm-groq`），并合入遗留 `profile.config.hotwords`；
/// - 已下线 ASR 模型 ID 统一映射至现行模型 ID；
/// - v2（`rapidClickCount` 3→4）、v5（`mouse_gesture.enabled == false => rapidClickEnabled = false`）与顶层 `subtitle_translation_model`。
fn normalize_legacy_formal_state(state: &mut Value) {
    let schema_version = state
        .get("schema_version")
        .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX))
        .unwrap_or(1);

    // 1. funasr / alibabacloud-funasr -> bailian + 收集遗留 profile.config.hotwords + 归一化 profile 转写模型
    let mut legacy_hotwords: Vec<Value> = Vec::new();
    for prov_key in ["providers", "provider_settings"] {
        let Some(providers) = state.get_mut(prov_key).and_then(Value::as_object_mut) else {
            continue;
        };
        if let Some(profiles) = providers.get_mut("profiles").and_then(Value::as_array_mut) {
            let mut seen_ids = std::collections::HashSet::new();
            let mut deduped = Vec::with_capacity(profiles.len());
            for mut profile in std::mem::take(profiles) {
                if let Some(obj) = profile.as_object_mut() {
                    let is_legacy_funasr = obj.get("id").and_then(Value::as_str) == Some("funasr")
                        || obj.get("kind").and_then(Value::as_str) == Some("alibabacloud-funasr");
                    if is_legacy_funasr {
                        obj.insert("id".into(), Value::String("bailian".into()));
                        obj.insert("kind".into(), Value::String("sdk:bailian".into()));
                    }
                    if let Some(cfg) = obj.get_mut("config").and_then(Value::as_object_mut) {
                        if let Some(hw) = cfg.remove("hotwords").and_then(|v| v.as_array().cloned())
                        {
                            legacy_hotwords.extend(hw);
                        }
                        if let Some(trans_model) = cfg
                            .get_mut("transcription")
                            .and_then(Value::as_object_mut)
                            .and_then(|t| t.get_mut("model"))
                        {
                            normalize_asr_model_value(trans_model);
                        }
                    }
                    let id = obj
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    if id.is_empty() || seen_ids.insert(id) {
                        deduped.push(profile);
                    }
                } else {
                    deduped.push(profile);
                }
            }
            *profiles = deduped;
        }
        if let Some(defaults) = providers.get_mut("defaults").and_then(Value::as_object_mut) {
            for usage in ["asr", "translation", "ocr"] {
                if defaults.get(usage).and_then(Value::as_str) == Some("funasr") {
                    defaults.insert(usage.into(), Value::String("bailian".into()));
                }
            }
            if defaults.get("llm").and_then(Value::as_str) == Some("funasr") {
                defaults.insert("llm".into(), Value::String("llm-groq".into()));
            }
        }
    }

    // 把遗留 profile.config.hotwords 并入 customizationPrefs.hotwords（仅在目标热词与上下文模板均为空时）
    if !legacy_hotwords.is_empty() {
        let mut normalized_hw = Vec::new();
        let mut seen_hw = std::collections::HashSet::new();
        for item in legacy_hotwords {
            let text_opt = item
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| item.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(text) = text_opt else {
                continue;
            };
            if !seen_hw.insert(text.to_lowercase()) {
                continue;
            }
            let weight = item
                .get("weight")
                .and_then(|w| {
                    json_to_clamped_i64(
                        w,
                        crate::application::MIN_HOTWORD_WEIGHT as i64,
                        crate::application::MAX_HOTWORD_WEIGHT as i64,
                    )
                })
                .unwrap_or(crate::application::DEFAULT_HOTWORD_WEIGHT as i64);
            normalized_hw.push(serde_json::json!({ "text": text, "weight": weight }));
        }
        if !normalized_hw.is_empty() {
            let target_empty = state
                .pointer("/app_settings/customizationPrefs/hotwords")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty);
            let ctx_empty = state
                .pointer("/app_settings/customizationPrefs/contextTemplate")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_none_or(str::is_empty);
            if target_empty && ctx_empty {
                set_value(
                    state,
                    &["app_settings", "customizationPrefs", "hotwords"],
                    Value::Array(normalized_hw),
                );
            }
        }
    }

    // 2. 重写各处遗留 "funasr" LLM 引用与已下线 ASR 模型 ID，并按设置 v11 规则归一化旧麦克风保活时长
    if let Some(app) = state.get_mut("app_settings").and_then(Value::as_object_mut) {
        let settings_schema_version = app
            .get("schemaVersion")
            .or_else(|| app.get("schema_version"))
            .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX))
            .unwrap_or(0);
        if let Some(dict) = app.get_mut("dictationPrefs").and_then(Value::as_object_mut) {
            if dict.get("smartLlmProviderId").and_then(Value::as_str) == Some("funasr") {
                dict.insert("smartLlmProviderId".into(), Value::String("llm-groq".into()));
            }
            if let Some(m) = dict.get_mut("asrModel") {
                normalize_asr_model_value(m);
            }
            if settings_schema_version < MIC_KEEP_ALIVE_SCHEMA_VERSION
                && dict.get("micAlwaysOn").and_then(Value::as_bool) != Some(true)
            {
                let current_keep_alive = dict
                    .get("keepAliveMs")
                    .and_then(|v| json_to_clamped_u64(v, 0, u64::MAX));
                if matches!(current_keep_alive, Some(0) | Some(60_000)) {
                    dict.insert("keepAliveMs".into(), Value::from(600_000u64));
                }
            }
        }
        if let Some(sub) = app.get_mut("subtitlePrefs").and_then(Value::as_object_mut)
            && let Some(m) = sub.get_mut("asrModel")
        {
            normalize_asr_model_value(m);
        }
        if let Some(trans) = app
            .get_mut("transcriptionPrefs")
            .and_then(Value::as_object_mut)
        {
            if trans.get("aiOptimizeProviderId").and_then(Value::as_str) == Some("funasr") {
                trans.insert(
                    "aiOptimizeProviderId".into(),
                    Value::String("llm-groq".into()),
                );
            }
            if let Some(m) = trans.get_mut("asrModel") {
                normalize_asr_model_value(m);
            }
        }
        if let Some(tr) = app
            .get_mut("translationPrefs")
            .and_then(Value::as_object_mut)
            && tr.get("llmProviderId").and_then(Value::as_str) == Some("funasr")
        {
            tr.insert("llmProviderId".into(), Value::String("llm-groq".into()));
        }
        if let Some(asst) = app.get_mut("assistantPrefs").and_then(Value::as_object_mut) {
            for feat in ["translateSpeech", "editSelection", "ask"] {
                if let Some(obj) = asst.get_mut(feat).and_then(Value::as_object_mut)
                    && obj.get("llmProviderId").and_then(Value::as_str) == Some("funasr")
                {
                    obj.insert("llmProviderId".into(), Value::String("llm-groq".into()));
                }
            }
        }
        if let Some(cmp) = app.get_mut("comparePrefs").and_then(Value::as_object_mut)
            && let Some(cells) = cmp.get_mut("cellModels").and_then(Value::as_array_mut)
        {
            for cell in cells {
                normalize_asr_model_value(cell);
            }
        }
        if let Some(exec) = app
            .get_mut("executionModePrefs")
            .and_then(Value::as_object_mut)
        {
            for mode in ["custom", "local", "cloud"] {
                if let Some(snap) = exec.get_mut(mode).and_then(Value::as_object_mut) {
                    for key in ["dictationAsrModel", "subtitleAsrModel", "transcriptionModel"] {
                        if let Some(m) = snap.get_mut(key) {
                            normalize_asr_model_value(m);
                        }
                    }
                }
            }
        }
    }
    if let Some(profiles) = state
        .pointer_mut("/dictation/profiles")
        .and_then(Value::as_array_mut)
    {
        for prof in profiles {
            if let Some(obj) = prof.as_object_mut() {
                for key in ["asrModel", "asr_model"] {
                    if let Some(m) = obj.get_mut(key) {
                        normalize_asr_model_value(m);
                    }
                }
            }
        }
    }

    // 3. v2（rapidClickCount 3->4）与 v5（mouse_gesture.enabled == false => rapidClickEnabled = false）
    if let Some(mg) = state.get_mut("mouse_gesture").and_then(Value::as_object_mut) {
        if schema_version < 2
            && mg
                .get("rapidClickCount")
                .and_then(|v| json_to_clamped_u64(v, 0, 100))
                == Some(3)
        {
            mg.insert("rapidClickCount".into(), Value::from(4));
        }
        if schema_version < 5 && mg.get("enabled").and_then(Value::as_bool) == Some(false) {
            mg.insert("rapidClickEnabled".into(), Value::Bool(false));
        }
    }

    // 4. 顶层旧字段 subtitle_translation_model 与旧版 subtitlePrefs.translationModel 迁移至共享 translationPrefs
    let legacy_top_sub_trans = state
        .get("subtitle_translation_model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "none")
        .map(str::to_owned);
    if let Some(model) = legacy_top_sub_trans {
        let has_sub_enabled = state
            .pointer("/app_settings/subtitlePrefs/translationEnabled")
            .is_some();
        let has_sub_model = state
            .pointer("/app_settings/subtitlePrefs/translationModel")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty() && s.trim() != "none");
        if !has_sub_enabled && !has_sub_model {
            set_value(
                state,
                &["app_settings", "subtitlePrefs", "translationModel"],
                Value::String(model.clone()),
            );
            set_value(
                state,
                &["app_settings", "subtitlePrefs", "translationEnabled"],
                Value::Bool(true),
            );
        }
        let trans_prefs_empty = state
            .pointer("/app_settings/translationPrefs")
            .and_then(Value::as_object)
            .is_none_or(Map::is_empty);
        if trans_prefs_empty {
            set_value(
                state,
                &["app_settings", "translationPrefs"],
                serde_json::json!({
                    "engine": "dedicated",
                    "model": model,
                }),
            );
        }
    } else {
        let sub_model = state
            .pointer("/app_settings/subtitlePrefs/translationModel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "none")
            .map(str::to_owned);
        if let Some(model) = sub_model {
            if state
                .pointer("/app_settings/subtitlePrefs/translationEnabled")
                .is_none()
            {
                set_value(
                    state,
                    &["app_settings", "subtitlePrefs", "translationEnabled"],
                    Value::Bool(true),
                );
            }
            let trans_prefs_empty = state
                .pointer("/app_settings/translationPrefs")
                .and_then(Value::as_object)
                .is_none_or(Map::is_empty);
            if trans_prefs_empty {
                set_value(
                    state,
                    &["app_settings", "translationPrefs"],
                    serde_json::json!({
                        "engine": "dedicated",
                        "model": model,
                    }),
                );
            }
        }
    }
}

fn copy_dsp(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let src = dict.get("dsp").filter(|v| v.is_object()).unwrap_or(dict);
    let Some(obj) = src.as_object() else {
        return;
    };
    const DSP_KEYS: [&str; 7] = [
        "targetLufs",
        "peakLimitDbfs",
        "maxGainDb",
        "bassGainDb",
        "trebleGainDb",
        "denoiseStrength",
        "vadGate",
    ];
    if !DSP_KEYS.iter().any(|k| obj.contains_key(*k)) {
        return;
    }
    let mut dsp = crate::audio_dsp::DspParams::default();
    if let Some(v) = obj.get("targetLufs").and_then(|n| json_to_clamped_f64(n, -60.0, 0.0)) {
        dsp.target_lufs = v as f32;
    }
    if let Some(v) = obj
        .get("peakLimitDbfs")
        .and_then(|n| json_to_clamped_f64(n, -24.0, 0.0))
    {
        dsp.peak_limit_dbfs = v as f32;
    }
    if let Some(v) = obj.get("maxGainDb").and_then(|n| json_to_clamped_f64(n, 0.0, 80.0)) {
        dsp.max_gain_db = v as f32;
    }
    if let Some(v) = obj.get("bassGainDb").and_then(|n| json_to_clamped_f64(n, -24.0, 24.0)) {
        dsp.bass_gain_db = v as f32;
    }
    if let Some(v) = obj
        .get("trebleGainDb")
        .and_then(|n| json_to_clamped_f64(n, -24.0, 24.0))
    {
        dsp.treble_gain_db = v as f32;
    }
    if let Some(v) = obj
        .get("denoiseStrength")
        .and_then(|n| json_to_clamped_f64(n, 0.0, 1.0))
    {
        dsp.denoise_strength = v as f32;
    }
    if let Some(v) = obj.get("vadGate").and_then(|n| json_to_clamped_f64(n, 0.0, 1.0)) {
        dsp.vad_gate = v as f32;
    }
    crate::audio_dsp::normalize(&mut dsp);
    if let Ok(encoded) = serde_json::to_value(&dsp) {
        set_if_default(target, current, fresh, &["dsp"], encoded);
    }
}

fn copy_execution_mode_snapshots(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    use crate::application::{ModelChoices, Polish};
    use crate::services::{DEFAULT_MODEL, DICTATION_POLISH, FOLLOW};

    let Some(exec) = state
        .pointer("/app_settings/executionModePrefs")
        .and_then(Value::as_object)
    else {
        return;
    };
    let _ = fresh;
    for (src_key, dest_key, is_local_mode, is_cloud_mode) in [
        ("custom", "Custom", false, false),
        ("local", "Local", true, false),
        ("cloud", "Cloud", false, true),
    ] {
        if value_at(current, &["saved_choices", dest_key]).is_some() {
            continue;
        }
        let Some(snap) = exec.get(src_key).and_then(Value::as_object) else {
            continue;
        };
        let mut choices = ModelChoices::default();
        for (field, usage) in [
            ("dictationAsrModel", Recognition::Dictation),
            ("subtitleAsrModel", Recognition::Captions),
            ("transcriptionModel", Recognition::File),
        ] {
            let Some(raw) = snap
                .get(field)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let norm = crate::engine::cloud::registry::current_asr_model_id(raw);
            if let Some(local) = speech_model_enum(norm) {
                if !is_cloud_mode {
                    choices.recognition.insert(usage, local);
                }
            } else if is_supported_online_speech_model(norm, usage) {
                if !is_local_mode {
                    choices
                        .online_asr
                        .insert(usage, resolve_cloud_asr_model_id(state, norm));
                }
            } else if !is_cloud_mode
                && let Some(pack_id) = find_installed_extra_asr_pack_id(norm, usage)
                    .or_else(|| find_state_extra_pack_asr_id(state, norm))
            {
                choices.extra_local_asr.insert(usage, pack_id);
            }
        }
        if let Some(ocr) = snap
            .get("ocrModel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && ((cfg!(target_os = "macos")
                && matches!(ocr, "system-ocr" | "system" | "builtin-apple-vision"))
                || is_digest_bound_plugin_ocr(ocr))
        {
            choices.ocr_choice = Some(ocr.to_owned());
        }
        if !is_local_mode
            && let (Some(pid), Some(model)) = (
                snap.get("defaultLlmProviderId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
                snap.get("defaultLlmModel")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            )
            && resolve_builtin_local_polish(state, pid, model).is_none()
            && resolve_extra_local_polish_pack_id(state, pid, model).is_none()
            && !is_model_pack_or_builtin_provider(state, pid)
            && resolve_plugin_id_for_provider(state, pid).is_none()
        {
            choices
                .routes
                .insert(DEFAULT_MODEL.into(), format!("provider:{pid}:{model}"));
        }
        let snap_default_builtin = snap
            .get("defaultLlmProviderId")
            .and_then(Value::as_str)
            .and_then(|pid| {
                let model = snap
                    .get("defaultLlmModel")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                resolve_builtin_local_polish(state, pid, model)
            });
        let snap_default_pack = snap
            .get("defaultLlmProviderId")
            .and_then(Value::as_str)
            .and_then(|pid| {
                let model = snap
                    .get("defaultLlmModel")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                resolve_extra_local_polish_pack_id(state, pid, model)
            });
        let snap_has_default = !is_local_mode
            && (choices.routes.contains_key(DEFAULT_MODEL) || has_effective_cloud_default_llm(state));

        if let Some(pid) = snap
            .get("smartLlmProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let model = snap
                .get("smartLlmModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if pid == "default" {
                if let Some(local) = snap_default_builtin
                    .or_else(|| resolve_builtin_local_polish(state, pid, model))
                {
                    choices.local_polish = local;
                } else if let Some(pack_id) = snap_default_pack
                    .clone()
                    .or_else(|| resolve_extra_local_polish_pack_id(state, pid, model))
                {
                    if !is_cloud_mode {
                        choices
                            .extra_local_polish
                            .insert(DICTATION_POLISH.into(), pack_id);
                    }
                } else if snap_has_default {
                    choices.routes.insert(DICTATION_POLISH.into(), FOLLOW.into());
                }
            } else if let Some(local) = resolve_builtin_local_polish(state, pid, model) {
                choices.local_polish = local;
            } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                if !is_cloud_mode {
                    choices
                        .extra_local_polish
                        .insert(DICTATION_POLISH.into(), pack_id);
                }
            } else if !is_local_mode
                && !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                choices
                    .routes
                    .insert(DICTATION_POLISH.into(), format!("provider:{pid}:{model}"));
            }
        }
        for (pid_key, model_key, route_key) in [
            (
                "subtitleOptimizeProviderId",
                "subtitleOptimizeModel",
                crate::engine::Task::Optimize.usage(),
            ),
            ("assistantEditProviderId", "assistantEditModel", "选区编辑"),
            ("assistantAskProviderId", "assistantAskModel", "智能助手"),
        ] {
            let Some(pid) = snap
                .get(pid_key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let model = snap
                .get(model_key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if pid == "default" {
                if let Some(local) = snap_default_builtin
                    .or_else(|| resolve_builtin_local_polish(state, pid, model))
                {
                    choices.assistant_models.insert(route_key.into(), local);
                } else if let Some(pack_id) = snap_default_pack
                    .clone()
                    .or_else(|| resolve_extra_local_polish_pack_id(state, pid, model))
                {
                    if !is_cloud_mode {
                        choices
                            .extra_local_polish
                            .insert(route_key.into(), pack_id);
                    }
                } else if snap_has_default {
                    choices.routes.insert(route_key.into(), FOLLOW.into());
                }
            } else if let Some(local) = resolve_builtin_local_polish(state, pid, model) {
                choices.assistant_models.insert(route_key.into(), local);
            } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                if !is_cloud_mode {
                    choices
                        .extra_local_polish
                        .insert(route_key.into(), pack_id);
                }
            } else if !is_local_mode
                && !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                choices
                    .routes
                    .insert(route_key.into(), format!("provider:{pid}:{model}"));
            }
        }
        let trans_engine = snap
            .get("translationEngine")
            .and_then(Value::as_str)
            .map(str::trim);
        if trans_engine == Some("dedicated") {
            if !is_local_mode
                && let Some(model) = snap
                    .get("translationModel")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "none")
                && (is_builtin_dedicated_translation_model(model)
                    || is_digest_bound_plugin_ocr(model))
            {
                choices.caption_route = Some(model.to_owned());
                choices.shared_translation = false;
            }
        } else if trans_engine == Some("llm") || snap.contains_key("translationLlmProviderId") {
            let pid = snap
                .get("translationLlmProviderId")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let model = snap
                .get("translationLlmModel")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if pid == "default" {
                if let Some(local) = snap_default_builtin
                    .or_else(|| resolve_builtin_local_polish(state, pid, model))
                {
                    choices.caption_model = Some(local);
                    choices.shared_translation = false;
                } else if let Some(pack_id) = snap_default_pack
                    .clone()
                    .or_else(|| resolve_extra_local_polish_pack_id(state, pid, model))
                {
                    if !is_cloud_mode {
                        choices
                            .extra_local_polish
                            .insert("字幕翻译".into(), pack_id);
                        choices.shared_translation = false;
                    }
                } else if snap_has_default {
                    choices.caption_route = Some(FOLLOW.into());
                    choices.shared_translation = false;
                }
            } else if let Some(local) = resolve_builtin_local_polish(state, pid, model) {
                choices.caption_model = Some(local);
                choices.shared_translation = false;
            } else if let Some(pack_id) = resolve_extra_local_polish_pack_id(state, pid, model) {
                if !is_cloud_mode {
                    choices
                        .extra_local_polish
                        .insert("字幕翻译".into(), pack_id);
                    choices.shared_translation = false;
                }
            } else if !is_local_mode
                && !pid.is_empty()
                && !is_model_pack_or_builtin_provider(state, pid)
                && resolve_plugin_id_for_provider(state, pid).is_none()
                && !model.is_empty()
            {
                choices.caption_route = Some(format!("provider:{pid}:{model}"));
                choices.shared_translation = false;
            }
        }
        if choices != ModelChoices::default()
            && let Ok(encoded) = serde_json::to_value(&choices)
        {
            set_map_entry_if_absent(target, current, "saved_choices", dest_key, encoded);
        }
    }
}

fn copy_compare_prefs(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(cmp) = state
        .pointer("/app_settings/comparePrefs")
        .and_then(Value::as_object)
    else {
        return;
    };
    if let Some(mode) = cmp.get("sourceMode").and_then(Value::as_str).map(str::trim) {
        if matches!(mode, "upload" | "record") {
            set_if_default(
                target,
                current,
                fresh,
                &["comparison", "upload"],
                Value::Bool(mode == "upload"),
            );
        }
    }
    if let Some(cells) = cmp.get("cellModels").and_then(Value::as_array) {
        let mut slots: Vec<Value> = cells
            .iter()
            .take(crate::application::Comparison::LIMIT)
            .map(|item| {
                let Some(raw) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    return Value::Null;
                };
                let norm = crate::engine::cloud::registry::current_asr_model_id(raw);
                if let Some(local) = native_speech_model_key(norm) {
                    Value::String(local.to_owned())
                } else {
                    Value::String(resolve_cloud_asr_model_id(state, norm))
                }
            })
            .collect();
        if slots.iter().any(|v| !v.is_null()) {
            let count = slots
                .len()
                .clamp(2, crate::application::Comparison::LIMIT)
                .next_multiple_of(2);
            slots.resize(count, Value::Null);
            set_if_default(
                target,
                current,
                fresh,
                &["comparison", "slots"],
                Value::Array(slots),
            );
        }
    }
}

fn copy_updater_ignored(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let updater_src = value_at(state, &["app_settings", "updaterPrefs"])
        .or_else(|| value_at(state, &["updater"]))
        .unwrap_or(&Value::Null);
    if let Some(ver) = updater_src
        .get("ignoredVersion")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        set_if_default(
            target,
            current,
            fresh,
            &["updater", "ignored_app_version"],
            Value::String(ver.to_owned()),
        );
    }
    if let Some(models) = updater_src
        .get("ignoredModelVersions")
        .and_then(Value::as_object)
    {
        for (pack_id, ver_val) in models {
            let pack_id = pack_id.trim();
            let Some(ver) = ver_val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            if !pack_id.is_empty() {
                set_map_entry_if_absent(
                    target,
                    current,
                    "ignored_model_updates",
                    pack_id,
                    Value::String(ver.to_owned()),
                );
            }
        }
    }
}

fn copy_ocr_approved_providers(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let Some(items) = dict
        .get("activeAppContextOcrApprovedProviders")
        .and_then(Value::as_array)
    else {
        return;
    };
    let mut approved: Vec<Value> = Vec::new();
    for raw in items.iter().filter_map(Value::as_str) {
        let trimmed = raw.trim();
        // 仅直接迁移已绑定扩展摘要的审批项，旧版裸项改由 PendingPluginRoutes 按插件 ID 校验后绑定摘要。
        if is_digest_bound_plugin_ocr(trimmed)
            && !approved
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s == trimmed))
        {
            approved.push(Value::String(trimmed.to_owned()));
        }
    }
    if !approved.is_empty() {
        set_if_default(
            target,
            current,
            fresh,
            &["ocr_approved_providers"],
            Value::Array(approved),
        );
    }
}

/// v20 增量补迁：覆盖 DSP、执行模式快照、模型对比、更新忽略版本、OCR 审批列表、
/// 主题 `followAccent`、IME 兼容别名与默认值、自定义模式 `"default"`→`FOLLOW` 路由以及 5 家可添加官方 ASR 实例映射。
fn copy_v20_backfill(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let app = formal_app(state).unwrap_or(&Value::Null);
    let dict = value(app, &["dictationPrefs"]).unwrap_or(&Value::Null);
    let theme = value(app, &["theme"]).unwrap_or(&Value::Null);

    copy_dsp(target, current, fresh, dict);
    copy_execution_mode_snapshots(target, current, fresh, state);
    copy_compare_prefs(target, current, fresh, state);
    copy_updater_ignored(target, current, fresh, state);
    copy_ocr_approved_providers(target, current, fresh, dict);
    copy_theme(target, current, fresh, theme);
    copy_ime(target, current, fresh, state);

    // 针对已跑过 v19 的旧原生配置，补齐自定义模式下 `"default"`→`FOLLOW` 路由与 5 家可添加官方供应商带后缀 ASR 路由。
    if has_effective_cloud_default_llm(state) {
        if value(app, &["transcriptionPrefs", "aiOptimizeProviderId"])
            .and_then(Value::as_str)
            .map(str::trim)
            == Some("default")
        {
            set_map_entry_if_absent(
                target,
                current,
                "routes",
                crate::engine::Task::Optimize.usage(),
                Value::String(crate::services::FOLLOW.into()),
            );
        }
        if dict
            .get("smartLlmProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            == Some("default")
        {
            set_map_entry_if_absent(
                target,
                current,
                "routes",
                crate::services::DICTATION_POLISH,
                Value::String(crate::services::FOLLOW.into()),
            );
        }
        if let Some(trans) = value(app, &["translationPrefs"])
            .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            && trans
                .get("engine")
                .and_then(Value::as_str)
                .unwrap_or("llm")
                .trim()
                != "dedicated"
            && trans
                .get("llmProviderId")
                .and_then(Value::as_str)
                .map(str::trim)
                == Some("default")
        {
            set_if_default(
                target,
                current,
                fresh,
                &["caption_route"],
                Value::String(crate::services::FOLLOW.into()),
            );
            set_if_default(
                target,
                current,
                fresh,
                &["shared_translation"],
                Value::Bool(false),
            );
        }
        if let Some(asst) = value(app, &["assistantPrefs"]) {
            for (src_key, route_key) in [
                ("translateSpeech", "翻译输入"),
                ("editSelection", "选区编辑"),
                ("ask", "智能助手"),
            ] {
                if value(asst, &[src_key, "llmProviderId"])
                    .and_then(Value::as_str)
                    .map(str::trim)
                    == Some("default")
                {
                    set_map_entry_if_absent(
                        target,
                        current,
                        "routes",
                        route_key,
                        Value::String(crate::services::FOLLOW.into()),
                    );
                }
            }
        }
    }

    // 修正早期迁移直接落盘的 5 家可添加官方 ASR 裸模型 ID -> custom-asr:{profile_id}:{model}
    for (usage_str, usage, src_val) in [
        ("Dictation", Recognition::Dictation, dict.get("asrModel")),
        (
            "Captions",
            Recognition::Captions,
            value(app, &["subtitlePrefs", "asrModel"]),
        ),
        (
            "Recording",
            Recognition::Recording,
            value(app, &["transcriptionPrefs", "asrModel"]),
        ),
        (
            "File",
            Recognition::File,
            default_profile(state, "asr")
                .and_then(|p| p.pointer("/config/transcription/model")),
        ),
    ] {
        let Some(raw) = src_val
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let norm = crate::engine::cloud::registry::current_asr_model_id(raw);
        if is_supported_online_speech_model(norm, usage) {
            let resolved = resolve_cloud_asr_model_id(state, norm);
            if resolved != norm
                && value_at(target, &["online_asr", usage_str]).and_then(Value::as_str) == Some(norm)
            {
                set_value(target, &["online_asr", usage_str], Value::String(resolved));
            }
        } else if value_at(current, &["online_asr", usage_str]).is_none()
            && value_at(current, &["extra_local_asr", usage_str]).is_none()
            && let Some(pack_id) = find_installed_extra_asr_pack_id(norm, usage)
        {
            set_value(
                target,
                &["extra_local_asr", usage_str],
                Value::String(pack_id),
            );
        }
    }
}

fn formal_state_had_online_dictation_context(state: &Value) -> bool {
    let Some(dict) = state.pointer("/app_settings/dictationPrefs") else {
        return false;
    };
    if dict.get("activeAppContextEnabled").and_then(Value::as_bool) != Some(true)
        || dict.get("smartProcessingEnabled").and_then(Value::as_bool) != Some(true)
    {
        return false;
    }
    if state
        .pointer("/app_settings/executionModePrefs/mode")
        .and_then(Value::as_str)
        .map(str::trim)
        == Some("local")
    {
        return false;
    }
    let smart_pid = dict
        .get("smartLlmProviderId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let smart_model = dict
        .get("smartLlmModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if smart_pid.is_empty() || smart_pid == "default" {
        return has_effective_cloud_default_llm(state);
    }
    if native_polish_model(smart_pid).is_some()
        || crate::application::Polish::from_key(smart_pid).is_some()
        || native_polish_model(smart_model).is_some()
        || crate::application::Polish::from_key(smart_model).is_some()
        || smart_pid.starts_with("local-")
        || smart_pid.starts_with("local:")
        || smart_pid.starts_with("model-pack:")
    {
        return false;
    }
    if let Some(profile) = formal_providers(state)
        .and_then(|p| p.get("profiles"))
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|p| p.get("id").and_then(Value::as_str).map(str::trim) == Some(smart_pid))
        })
    {
        let kind = profile
            .get("kind")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if kind.starts_with("model-pack:") || kind.starts_with("builtin-") {
            return false;
        }
    }
    true
}

/// 仅在真正的首次 WebView→Native 迁移且原 WebView 已同时开启读屏与在线听写润色时，
/// 将 `read_context` 承接为绑定该服务的 `Permission::Online(svc)`；绝不对老原生用户静默提权。
fn grant_migrated_online_context(
    imported: &mut Preferences,
    state: &Value,
    is_first_formal_import: bool,
) -> bool {
    if !is_first_formal_import
        || !imported.polish
        || !formal_state_had_online_dictation_context(state)
    {
        return false;
    }
    if imported.read_context == crate::context::Permission::Off
        || matches!(imported.read_context, crate::context::Permission::Online(_))
    {
        return false;
    }
    let Some(svc) = imported.dictation_service().cloned() else {
        return false;
    };
    imported.read_context = crate::context::Permission::Online(svc);
    true
}

fn formal_state_had_assistant_screen_vision(state: &Value) -> bool {
    value_at(state, &["app_settings", "assistantPrefs"])
        .or_else(|| value_at(state, &["assistant"]))
        .and_then(|source| source.get("screenVisionEnabled"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// 解析旧版 2.2.12 智能助手问答实际选用的在线/ACP 供应商 ID 与模型名：
/// - 单独指定时按 `assistantPrefs.ask`（`llmModel` 留空时回退该 profile 的 `config.model`）；
/// - 跟随默认（缺省、空串或 `"default"`）时按旧版默认大模型 `providers.defaults.llm`；
/// - 指向插件、本地模型、已停用/已删除供应商或缺失模型名时返回 `None`，绝不把看屏授权错授给其他模型。
fn formal_ask_expected_service(state: &Value) -> Option<(String, String)> {
    let ask = value_at(state, &["app_settings", "assistantPrefs", "ask"])
        .or_else(|| value_at(state, &["assistant", "ask"]));
    let ask_pid = ask
        .and_then(|v| v.get("llmProviderId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let ask_model = ask
        .and_then(|v| v.get("llmModel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    let profile = if ask_pid.is_empty() || ask_pid == "default" {
        default_profile(state, "llm")?
    } else {
        formal_providers(state)?
            .get("profiles")?
            .as_array()?
            .iter()
            .find(|p| p.get("id").and_then(Value::as_str).map(str::trim) == Some(ask_pid))?
    };

    if profile.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let profile_id = profile
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let kind = profile
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if !(kind.starts_with("llm:") || kind.starts_with("sdk:") || kind.starts_with("acp:")) {
        return None;
    }

    let config = &profile["config"];
    let model = (!ask_model.is_empty())
        .then_some(ask_model)
        .or_else(|| {
            config
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            kind.starts_with("acp:")
                .then(|| {
                    config
                        .get("models")
                        .and_then(Value::as_array)
                        .and_then(|arr| {
                            arr.iter().find_map(|item| {
                                item.get("name")
                                    .and_then(Value::as_str)
                                    .or_else(|| item.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                            })
                        })
                })
                .flatten()
        })?;

    Some((profile_id.to_owned(), model.to_owned()))
}

/// 仅在首次 WebView→Native 迁移、旧版明确开启看屏，且当前实际解析出的问答服务与旧版问答选用的
/// 供应商与模型精确一致时，才授予看屏授权；对不上、缺模型、指向插件或已删除供应商时一律不授予。
fn grant_migrated_assistant_vision(
    imported: &mut Preferences,
    state: &Value,
    is_first_formal_import: bool,
) -> bool {
    if !is_first_formal_import
        || !imported.assistant.screen_vision_enabled
        || imported.execution == crate::application::ExecutionMode::Local
        || !formal_state_had_assistant_screen_vision(state)
    {
        return false;
    }
    let Some((expected_pid, expected_model)) = formal_ask_expected_service(state) else {
        return false;
    };
    let Some(ask_svc) = imported.service(crate::engine::Task::Ask).cloned() else {
        return false;
    };
    if ask_svc.endpoint.starts_with("plugin:")
        || ask_svc.provider_id.as_deref() != Some(expected_pid.as_str())
        || ask_svc.model.trim() != expected_model.as_str()
    {
        return false;
    }
    if !imported.ask_capabilities_for(&ask_svc).vision {
        return false;
    }
    imported.grant_vision_consent(&ask_svc, true);
    true
}

fn parse_unhashed_plugin_ref(raw: &str) -> Option<(String, String)> {
    let rest = raw.trim().strip_prefix("plugin:")?;
    let mut parts = rest.split(':');
    let id = parts.next()?.trim();
    let model = parts.next()?.trim();
    if id.is_empty() || model.is_empty() || parts.next().is_some() {
        return None;
    }
    Some((id.to_owned(), model.to_owned()))
}

fn collect_pending_plugin_routes(
    state: &Value,
    imported: &Preferences,
    is_first_webview_to_native: bool,
) -> PendingPluginRoutes {
    use crate::application::ExecutionMode;
    use crate::services::{DEFAULT_MODEL, DICTATION_POLISH};

    let mut pending = PendingPluginRoutes::default();
    let app = formal_app(state).unwrap_or(&Value::Null);

    // 1. 插件默认大模型
    if imported.execution != ExecutionMode::Local
        && !imported.selection.routes.contains_key(DEFAULT_MODEL)
        && let Some(profile) = default_profile(state, "llm")
        && profile.get("enabled").and_then(Value::as_bool) != Some(false)
        && let Some(plugin_id) = profile
            .get("kind")
            .and_then(Value::as_str)
            .and_then(|k| k.trim().strip_prefix("plugin:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && let Some(model) = profile
            .pointer("/config/model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        pending.default_llm = Some((plugin_id.to_owned(), model.to_owned()));
    }

    // 2. 插件任务大模型（润色 / 字幕优化 / 助手）
    if imported.execution != ExecutionMode::Local {
        for (pid_opt, model_opt, route_key) in [
            (
                value(app, &["dictationPrefs", "smartLlmProviderId"]).and_then(Value::as_str),
                value(app, &["dictationPrefs", "smartLlmModel"]).and_then(Value::as_str),
                DICTATION_POLISH,
            ),
            (
                value(app, &["transcriptionPrefs", "aiOptimizeProviderId"]).and_then(Value::as_str),
                value(app, &["transcriptionPrefs", "aiOptimizeModel"]).and_then(Value::as_str),
                crate::engine::Task::Optimize.usage(),
            ),
            (
                value(app, &["assistantPrefs", "translateSpeech", "llmProviderId"])
                    .and_then(Value::as_str),
                value(app, &["assistantPrefs", "translateSpeech", "llmModel"])
                    .and_then(Value::as_str),
                "翻译输入",
            ),
            (
                value(app, &["assistantPrefs", "editSelection", "llmProviderId"])
                    .and_then(Value::as_str),
                value(app, &["assistantPrefs", "editSelection", "llmModel"])
                    .and_then(Value::as_str),
                "选区编辑",
            ),
            (
                value(app, &["assistantPrefs", "ask", "llmProviderId"]).and_then(Value::as_str),
                value(app, &["assistantPrefs", "ask", "llmModel"]).and_then(Value::as_str),
                "智能助手",
            ),
        ] {
            if imported.selection.routes.contains_key(route_key) {
                continue;
            }
            let Some(pid) = pid_opt.map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(model) = model_opt.map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(plugin_id) = resolve_plugin_id_for_provider(state, pid) {
                pending
                    .task_llms
                    .insert(route_key.into(), (plugin_id, model.to_owned()));
            }
        }
    }

    // 3. 插件字幕翻译（LLM 或专用翻译模型）
    if imported.execution != ExecutionMode::Local && imported.selection.caption_route.is_none() {
        if let Some(trans) = value(app, &["translationPrefs"])
            .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
        {
            let engine = trans
                .get("engine")
                .and_then(Value::as_str)
                .unwrap_or("llm")
                .trim();
            if engine == "dedicated" {
                if let Some(model) = trans
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "none")
                    && !is_builtin_dedicated_translation_model(model)
                    && !is_digest_bound_plugin_ocr(model)
                {
                    let (opt_pid, clean_model) = parse_unhashed_plugin_ref(model)
                        .map(|(pid, m)| (Some(pid), m))
                        .unwrap_or_else(|| {
                            let def_pid = default_profile(state, "translation")
                                .and_then(|p| p.get("kind").and_then(Value::as_str))
                                .and_then(|k| k.trim().strip_prefix("plugin:"))
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned);
                            (def_pid, model.to_owned())
                        });
                    pending.caption_dedicated = Some((opt_pid, clean_model));
                }
            } else if let (Some(pid), Some(model)) = (
                trans
                    .get("llmProviderId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
                trans
                    .get("llmModel")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) && let Some(plugin_id) = resolve_plugin_id_for_provider(state, pid)
            {
                pending.caption_llm = Some((plugin_id, model.to_owned()));
            }
        }
    }

    // 4. 插件 ASR 与额外本地模型包 ASR
    let default_asr_plugin = default_profile(state, "asr")
        .and_then(|p| p.get("kind").and_then(Value::as_str))
        .and_then(|k| k.trim().strip_prefix("plugin:"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    for (usage, raw_opt) in [
        (
            Recognition::Dictation,
            value(app, &["dictationPrefs", "asrModel"]).and_then(Value::as_str),
        ),
        (
            Recognition::Captions,
            value(app, &["subtitlePrefs", "asrModel"]).and_then(Value::as_str),
        ),
        (
            Recognition::Recording,
            value(app, &["transcriptionPrefs", "asrModel"]).and_then(Value::as_str),
        ),
        (
            Recognition::File,
            default_profile(state, "asr")
                .and_then(|p| p.pointer("/config/transcription/model"))
                .and_then(Value::as_str),
        ),
    ] {
        if imported.selection.online_asr.contains_key(&usage)
            || imported.selection.extra_local_asr.contains_key(&usage)
        {
            continue;
        }
        let Some(raw) = raw_opt.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let norm = crate::engine::cloud::registry::current_asr_model_id(raw);
        if native_speech_model(norm).is_some()
            || is_supported_online_speech_model(norm, usage)
            || is_digest_bound_plugin_ocr(norm)
        {
            continue;
        }
        if let Some(pack_id) = find_state_extra_pack_asr_id(state, norm) {
            if imported.execution != ExecutionMode::Cloud {
                pending.extra_local_asr.insert(usage, pack_id);
            }
        } else if imported.execution != ExecutionMode::Local {
            let (opt_pid, clean_model) = parse_unhashed_plugin_ref(norm)
                .map(|(pid, m)| (Some(pid), m))
                .unwrap_or_else(|| (default_asr_plugin.clone(), norm.to_owned()));
            pending.asr.insert(usage, (opt_pid, clean_model));
        }
    }

    // 5. 插件 OCR
    if imported.ocr_model.trim().is_empty() {
        let raw_ocr = value(app, &["dictationPrefs", "activeAppContextOcrModel"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                formal_providers(state)
                    .and_then(|p| p.pointer("/defaults/ocr"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });
        if let Some(raw_ocr) = raw_ocr
            && !matches!(
                raw_ocr,
                "local-ppocr-v6-tiny"
                    | "local-ppocr"
                    | "ppocr"
                    | "system-ocr"
                    | "system"
                    | "builtin-apple-vision"
                    | "builtin-windows-ocr"
            )
            && !is_digest_bound_plugin_ocr(raw_ocr)
        {
            let (opt_pid, clean_model) = parse_unhashed_plugin_ref(raw_ocr)
                .map(|(pid, m)| (Some(pid), m))
                .unwrap_or_else(|| {
                    let def_pid = default_profile(state, "ocr")
                        .and_then(|p| p.get("kind").and_then(Value::as_str))
                        .and_then(|k| k.trim().strip_prefix("plugin:"))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    (def_pid, raw_ocr.to_owned())
                });
            if opt_pid.is_some()
                && let Some(items) = value(
                    app,
                    &["dictationPrefs", "activeAppContextOcrApprovedProviders"],
                )
                .and_then(Value::as_array)
            {
                for raw in items.iter().filter_map(Value::as_str) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty()
                        && !is_digest_bound_plugin_ocr(trimmed)
                        && !pending.ocr_legacy_approved.iter().any(|k| k == trimmed)
                    {
                        pending.ocr_legacy_approved.push(trimmed.to_owned());
                    }
                }
            }
            pending.ocr = Some((opt_pid, clean_model));
        }
    }

    // 5b. 听写方案（DictationProfile）里的插件 ASR 与插件 LLM（仅首次迁移生效，不覆写已有原生配置）
    if is_first_webview_to_native
        && imported.execution != ExecutionMode::Local
        && let Some(items) = state.pointer("/dictation/profiles").and_then(Value::as_array)
    {
        for item in items.iter().take(crate::application::MAX_DICTATION_PROFILES) {
            let Some(prof_id) = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(prof) = imported.profiles.iter().find(|p| p.id == prof_id) else {
                continue;
            };
            if prof.asr_model.is_none()
                && let Some(raw_asr) = item
                    .get("asrModel")
                    .or_else(|| item.get("asr_model"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let norm = crate::engine::cloud::registry::current_asr_model_id(raw_asr);
                if native_speech_model(norm).is_none()
                    && !is_supported_online_speech_model(norm, Recognition::Dictation)
                    && !is_digest_bound_plugin_ocr(norm)
                    && !norm.starts_with("custom-asr:")
                    && find_state_extra_pack_asr_id(state, norm).is_none()
                {
                    let (opt_pid, clean_model) = parse_unhashed_plugin_ref(norm)
                        .map(|(pid, m)| (Some(pid), m))
                        .unwrap_or_else(|| (default_asr_plugin.clone(), norm.to_owned()));
                    pending
                        .profile_asr
                        .insert(prof_id.to_owned(), (opt_pid, clean_model));
                }
            }
            if prof.llm_route.is_none()
                && let Some(pid) = item
                    .get("smartLlmProviderId")
                    .or_else(|| item.get("smart_llm_provider_id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "default")
                && let Some(model) = item
                    .get("smartLlmModel")
                    .or_else(|| item.get("smart_llm_model"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && let Some(plugin_id) = resolve_plugin_id_for_provider(state, pid)
            {
                pending
                    .profile_llm
                    .insert(prof_id.to_owned(), (plugin_id, model.to_owned()));
            }
        }
    }

    // 6. 仅首次 WebView→Native 迁移且原状态确已开启在线读屏+在线润色时，记录延迟授予标志
    if is_first_webview_to_native
        && imported.polish
        && formal_state_had_online_dictation_context(state)
        && imported.read_context != crate::context::Permission::Off
        && !matches!(imported.read_context, crate::context::Permission::Online(_))
        && (pending.default_llm.is_some() || pending.task_llms.contains_key(DICTATION_POLISH))
    {
        pending.grant_online_context = true;
    }

    pending
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CueMigrationReport {
    converted: usize,
    fallbacks: Vec<(&'static str, String)>,
}

impl CueMigrationReport {
    fn user_notice(&self) -> Option<String> {
        if self.fallbacks.is_empty() {
            return None;
        }
        let detail = self
            .fallbacks
            .iter()
            .map(|(label, err)| format!("{label}：{err}"))
            .collect::<Vec<_>>()
            .join("；");
        Some(format!(
            "旧版自定义提示音迁移失败（{detail}），已自动回退为默认提示音，原音频文件已保留"
        ))
    }
}

/// 若正式版 `cues/start.audio` 或 `cues/end.audio` 存在且目标目录尚无对应的 `.wav` 文件，
/// 调用 `engine::import_sound` 转码生成原生版所需的 `start.wav` / `end.wav`，同时保留原 `.audio` 以便回退 WebView。
/// 若某个槽位当前配置为 `"custom"` 且转码失败或源文件不可用，则回退为默认提示音并记录失败信息提示用户。
fn migrate_custom_cue_audio(
    formal_root: &Path,
    target_dir: &Path,
    tones: &mut [String; 2],
) -> CueMigrationReport {
    let mut report = CueMigrationReport::default();
    if !formal_root.is_absolute() || !target_dir.is_absolute() {
        return report;
    }
    let defaults = crate::application::CueSettings::default().tones;
    let src_cues = formal_root.join("cues");
    let dst_cues = target_dir.join("cues");
    for (slot, label, src_name, dst_name) in [
        (0usize, "开始提示音", "start.audio", "start.wav"),
        (1usize, "结束提示音", "end.audio", "end.wav"),
    ] {
        let dst = dst_cues.join(dst_name);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue;
        }
        let src = src_cues.join(src_name);
        let src_valid = std::fs::symlink_metadata(&src)
            .ok()
            .is_some_and(|m| !m.file_type().is_symlink() && m.is_file());
        if !src_valid {
            if tones[slot] == "custom" {
                tones[slot] = defaults[slot].clone();
                report.fallbacks.push((label, "找不到旧版提示音文件".into()));
            }
            continue;
        }
        let res = crate::engine::import_sound(&src).and_then(|wav_bytes| {
            std::fs::create_dir_all(&dst_cues)
                .map_err(|e| format!("创建提示音目录失败：{e}"))?;
            if let Ok(meta) = std::fs::symlink_metadata(&dst_cues)
                && meta.file_type().is_symlink()
            {
                return Err("拒绝写入符号链接提示音目录".into());
            }
            crate::services::write_private_file_atomically(&dst, &wav_bytes)
                .map_err(|e| format!("写入迁移提示音文件失败（{dst_name}）：{e}"))
        });
        match res {
            Ok(()) => {
                report.converted += 1;
            }
            Err(err) => {
                crate::dlog!("[migration] 转码正式版提示音 {src_name} 失败：{err}");
                if tones[slot] == "custom" {
                    tones[slot] = defaults[slot].clone();
                    report.fallbacks.push((label, err));
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_compatible_preferences_without_credentials() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.assistant.screen_vision_enabled = false;
        let current_value = serde_json::to_value(&current).unwrap();
        let fresh_value = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "dictationPrefs": {
                    "asrModel": "local-qwen3-asr-1.7b-sentence-q5",
                    "micDeviceId": "示例麦克风",
                    "localRulesEnabled": true,
                    "smartProcessingEnabled": true,
                    "smartLlmProviderId": "local-polish-4b",
                    "localPunctuationEnabled": false,
                    "localItnEnabled": false
                },
                "theme": {"tone": "dark", "accent": "#123456"},
                "subtitlePrefs": {
                    "translationLayout": "bilingual"
                },
                "assistantPrefs": {
                    "autoFoldBubble": false,
                    "webSearchEnabled": false,
                    "sourceLanguage": "auto",
                    "targetLanguage": "en",
                    "reasoningEffort": "medium",
                    "translateSpeech": {
                        "activeTemplateId": "custom-translate",
                        "templates": [{"id": "custom-translate", "name": "我的翻译", "prompt": "保留术语"}],
                        "templateTrash": []
                    },
                    "editSelection": {
                        "activeTemplateId": "edit-smart",
                        "templates": [{"id": "edit-smart", "name": "编辑", "prompt": "保留段落"}],
                        "templateTrash": []
                    },
                    "ask": {
                        "llmProviderId": "deepseek",
                        "llmModel": "deepseek-chat",
                        "activeTemplateId": "ask-direct",
                        "templates": [{"id": "ask-direct", "name": "问答", "prompt": "先给结论"}],
                        "templateTrash": []
                    }
                },
                "uiPrefs": {"locale": "zh-Hans"},
                "executionModePrefs": {"mode": "local"}
            },
            "startup": {"silent_start": true},
            "ime": {"enabled": true},
            "dictation": {"inject_method": "type"},
            "providers": {"profiles": [
                {"kind": "model-pack:official.transcribe-qwen3-asr-1.7b", "enabled": true, "keepLoaded": true},
                {"kind": "model-pack:official.llama-polish-1.7b", "enabled": false, "keepLoaded": false}
            ]}
        });
        let mut target = current_value.clone();
        apply_mapping(&mut target, &fresh_value, &fresh_value, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.execution, crate::application::ExecutionMode::Local);
        assert_eq!(
            imported.speech_model(crate::application::Recognition::Dictation),
            crate::application::SpeechModel::Qwen17
        );
        assert_eq!(imported.mic, "示例麦克风");
        assert!(imported.rules && imported.polish);
        assert_eq!(
            imported.selection.local_polish,
            crate::application::Polish::Balanced
        );
        assert!(imported.disable_punctuation);
        assert!(!imported.digits);
        assert!(!imported.paste);
        assert!(imported.caption_bilingual);
        assert_eq!(imported.theme, 2);
        assert_eq!(imported.colors.accent, 0x123456);
        assert_eq!(imported.ui_locale, "zh-Hans");
        assert!(imported.silent_start);
        assert!(imported.ime.enabled);
        assert!(!imported.assistant.auto_fold);
        assert!(!imported.assistant.web_search_enabled);
        assert!(!imported.assistant.screen_vision_enabled);
        assert_eq!(imported.assistant.languages.target, "en");
        assert_eq!(
            imported.assistant.reasoning,
            crate::services::Thinking::Medium
        );
        assert_eq!(imported.assistant.templates[0].active, 0);
        assert_eq!(
            imported.assistant.templates[0].items[0].id,
            "custom-translate"
        );
        assert_eq!(imported.assistant.templates[0].items[0].prompt, "保留术语");
        assert_eq!(
            imported.selection.routes.get("智能助手"),
            Some(&"provider:deepseek:deepseek-chat".to_owned())
        );
        assert_eq!(
            imported.local_model_modes["official.transcribe-qwen3-asr-1.7b"],
            crate::application::LocalModelMode::Pinned
        );
        assert_eq!(
            imported.local_model_modes["official.llama-polish-1.7b"],
            crate::application::LocalModelMode::Off
        );
    }

    #[test]
    fn indicator_preferences_import_cursor_and_hidden_waveform() {
        let prefs = serde_json::to_value(Preferences::default()).unwrap();
        let mut target = prefs.clone();
        copy_indicator(
            &mut target,
            &prefs,
            &prefs,
            &serde_json::json!({"app_settings":{
                "dictationPrefs":{"indicatorPosition":"cursor","indicatorShowWaveform":false}
            }}),
        );
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert!(imported.indicator_cursor && imported.indicator_hide_waveform);
    }

    #[test]
    fn migrates_formal_zero_reasoning_to_disabled() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let current = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "assistantPrefs": {"reasoningEffort": "zero"}
            }
        });
        let mut target = current.clone();
        apply_mapping(&mut target, &current, &current, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.assistant.reasoning, crate::services::Thinking::Off);
    }

    #[test]
    fn default_llm_uses_the_builtin_adapter_without_importing_access() {
        use crate::services::{DEFAULT_MODEL, DICTATION_POLISH, FOLLOW};
        let mut p = Preferences::default();
        let state = serde_json::json!({"providers":{
            "defaults":{"llm":"llm-deepseek"},
            "profiles":[{"id":"llm-deepseek","kind":"llm:deepseek","enabled":true,
                "config":{"model":"deepseek-flash"}}]
        }});
        copy_default_llm(&mut p, &state);
        assert_eq!(p.pending_default().unwrap().0, "llm-deepseek");
        assert!(p.default_service().is_none());
        assert!(p.asr_keys.is_empty());
        p.selection
            .routes
            .insert(DICTATION_POLISH.into(), FOLLOW.into());
        p.polish = true;
        p.style.translate = true;
        p.selection.shared_translation = true;
        p.selection
            .routes
            .insert(crate::engine::Task::Translate.usage().into(), FOLLOW.into());
        crate::provider::apply_secret_saved(&mut p, "llm-deepseek");
        assert_eq!(p.default_service().unwrap().model, "deepseek-flash");
        assert!(!p.context_enabled(), "补填密钥不应自动导入在线读屏授权");
        assert!(p.polish);
        assert!(p.style.translate);
        let mut existing = Preferences::default();
        existing
            .selection
            .routes
            .insert(DEFAULT_MODEL.into(), "existing".into());
        copy_default_llm(&mut existing, &state);
        assert_eq!(existing.selection.routes[DEFAULT_MODEL], "existing");
    }

    #[test]
    fn transfer_transcription_only_uses_default_provider_and_preserves_explicit_routes() {
        let fresh = serde_json::to_value(crate::settings::fresh_install_preferences(true)).unwrap();
        let state = serde_json::json!({"providers":{
            "defaults":{"asr":"example"},
            "profiles":[
                {"id":"other","config":{"transcription":{"model":"local-sensevoice-small-int8"}}},
                {"id":"example","config":{"transcription":{"model":"fun-asr-flash-2026-06-15"}}}
            ]
        }});
        let mut target = fresh.clone();
        copy_transcription_model(&mut target, &fresh, &fresh, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(
            imported.selection.online_asr[&Recognition::File],
            "fun-asr-flash-2026-06-15"
        );
        assert!(imported.online_asr(Recognition::File).is_err());
        assert!(
            !imported
                .selection
                .online_asr
                .contains_key(&Recognition::Recording)
        );
        for path in ["recognition", "online_asr"] {
            let mut current = fresh.clone();
            set_value(
                &mut current,
                &[path, "File"],
                Value::String("existing".into()),
            );
            let mut target = current.clone();
            copy_transcription_model(&mut target, &current, &fresh, &state);
            assert_eq!(target, current);
        }
    }

    #[test]
    fn keeps_formal_cloud_asr_selection_in_online_route() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let value = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "subtitlePrefs": {"asrModel": "fun-asr-realtime-2026-02-28"}
            }
        });
        let mut target = value.clone();
        apply_mapping(&mut target, &value, &value, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(
            imported
                .selection
                .online_asr
                .get(&crate::application::Recognition::Captions),
            Some(&"fun-asr-realtime-2026-02-28".to_owned())
        );
        assert_ne!(
            imported.speech_model(crate::application::Recognition::Captions),
            crate::application::SpeechModel::FunAsr
        );
        assert!(is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-streaming",
            Recognition::Dictation
        ));
        assert!(is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-streaming",
            Recognition::Captions
        ));
        assert!(is_supported_online_speech_model(
            "seed-asr-realtime-2.0",
            Recognition::Captions
        ));
        assert!(!is_supported_online_speech_model(
            "local-funasr-nano-sentence-int8",
            Recognition::Captions
        ));
        assert!(!is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-filetrans",
            Recognition::Captions
        ));
        assert!(is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-filetrans",
            Recognition::Recording
        ));
    }
    #[test]
    fn preserves_beta_overrides_when_they_are_not_fresh_defaults() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.shortcuts.0[0].key = "f8".into();
        current.assistant_keys = ["a".into(), String::new(), "q".into()];
        current.mic = "beta-mic".into();
        current.assistant.auto_fold = false;
        let current_value = serde_json::to_value(&current).unwrap();
        let fresh_value = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "dictationPrefs": {"micDeviceId": "formal-mic"},
                "assistantPrefs": {"autoFoldBubble": true},
            },
            "dictation": {
                "key_code": "KeyD",
                "ctrl": true,
                "shift": true
            },
            "assistant_shortcuts": {
                "translateSpeech": {
                    "keyCode": "KeyA",
                    "capsLock": true
                },
                "ask": {
                    "keyCode": "KeyQ",
                    "capsLock": true
                }
            }
        });
        let mut target = current_value.clone();
        apply_mapping(&mut target, &current_value, &fresh_value, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.mic, "beta-mic");
        assert_eq!(imported.shortcuts.0[0].key, "f8");
        if cfg!(windows) {
            assert_eq!(
                imported.assistant_keys,
                ["capslock+a".to_owned(), String::new(), "capslock+q".to_owned()]
            );
        } else {
            assert!(imported.assistant_keys.iter().all(String::is_empty));
        }
        assert!(!imported.assistant.auto_fold);
    }

    #[test]
    fn v14_repair_restores_capslock_chords_extra_shortcuts_and_mouse_gestures() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.shortcuts.0[0].key = "capslock".into();
        let state = serde_json::json!({
            "dictation": {
                "key_code": "CapsLock",
                "press_hold_mode": false,
                "extra_shortcuts": [
                    {
                        "id": "extra-1",
                        "keyCode": "KeyL",
                        "ctrl": true,
                        "shift": true,
                        "alt": true,
                        "meta": false,
                        "capsLock": false,
                        "triggerMode": "toggle"
                    }
                ]
            },
            "assistant_shortcuts": {
                "translateSpeech": {
                    "keyCode": "KeyA",
                    "capsLock": true,
                    "triggerMode": "toggle"
                },
                "ask": {
                    "keyCode": "KeyQ",
                    "capsLock": true,
                    "triggerMode": "pressHold"
                }
            },
            "mouse_gesture": {
                "enabled": true,
                "mode": "confirm",
                "sensitivity": 50,
                "rapidClickEnabled": true,
                "rapidClickCount": 4,
                "rapidClickInputOnly": true
            }
        });
        let mut imported = current.clone();
        repair_v14_shortcuts_and_triggers(&mut imported, &current, &fresh, &state);
        assert_eq!(imported.shortcuts.0.len(), 2);
        assert_eq!(imported.shortcuts.0[0].key, "capslock");
        assert_eq!(imported.shortcuts.0[1].key, "ctrl+alt+shift+l");
        assert!(!imported.shortcuts.0[1].hold);
        if cfg!(windows) {
            assert_eq!(imported.assistant_keys[0], "capslock+a");
            assert!(!imported.assistant_holds[0]);
            assert_eq!(imported.assistant_keys[2], "capslock+q");
            assert!(imported.assistant_holds[2]);
        }
        assert!(imported.mouse_gesture.shake);
        assert!(imported.mouse_gesture.rapid);
        assert_eq!(imported.mouse_gesture.count, 4);
        assert!(imported.mouse_gesture.input_only);
        assert!(!imported.mouse_gesture.direct);
    }

    #[test]
    fn history_prefs_step_migrates_independently_and_falls_back_to_legacy_learning_flag() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "historyPrefs": {
                    "saveAudioEnabled": true,
                    "smartInputRecordingEnabled": true,
                    "retentionDays": 60,
                    "finalDraftLearningEnabled": true,
                    "learningMemoryRetentionDays": 90,
                    "excludedApps": [" 1Password.exe "]
                }
            }
        });
        let mut target = fresh_val.clone();
        copy_history_prefs(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert!(imported.history_prefs.save_audio);
        assert!(imported.history_prefs.save_smart_input);
        assert_eq!(imported.history_prefs.retention_days, 60);
        assert!(imported.history_prefs.observe_edits);
        assert!(imported.history_prefs.correction_learning);
        assert_eq!(imported.history_prefs.learning_retention_days, 90);
        assert_eq!(imported.history_prefs.excluded_apps, vec!["1Password.exe"]);
    }

    #[test]
    fn v15_repair_restores_paste_unless_formal_explicitly_uses_type() {
        let mut legacy = crate::settings::fresh_install_preferences(true);
        legacy.paste = false;
        let state_paste = serde_json::json!({
            "dictation": { "inject_method": "paste" }
        });
        repair_v15_inject_method(&mut legacy, &state_paste);
        assert_eq!(legacy.paste, cfg!(windows));

        let mut legacy_default = crate::settings::fresh_install_preferences(true);
        legacy_default.paste = false;
        repair_v15_inject_method(&mut legacy_default, &serde_json::json!({}));
        assert_eq!(legacy_default.paste, cfg!(windows));

        let mut explicit_type = crate::settings::fresh_install_preferences(true);
        explicit_type.paste = false;
        let state_type = serde_json::json!({
            "dictation": { "inject_method": "type" }
        });
        repair_v15_inject_method(&mut explicit_type, &state_type);
        assert!(!explicit_type.paste);

        // v15 悬浮窗字段独立于 v8..v11 迁移，且 offsetYPercent 正确折算为 0.5% 步进单位。
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        let overlay_state = serde_json::json!({
            "floating_orb": { "position": { "x": 1200, "y": 800 } },
            "meeting_bar_position": { "x": 640, "y": 32 },
            "app_settings": {
                "subtitlePrefs": { "clickThrough": true, "offsetYPercent": 10.5 }
            }
        });
        copy_v15_overlay_fields(&mut target, &fresh_val, &fresh_val, &overlay_state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.orb.position, Some((1200, 800)));
        assert_eq!(imported.recorder_position, Some((640, 32)));
        assert!(imported.style.click_through);
        assert_eq!(imported.style.offset, 21);
    }

    #[test]
    fn v17_migrates_find_rules_profiles_orb_glass_vision_notice_intent_scene_and_ocr() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        let state = serde_json::json!({
            "floating_orb": {
                "glassEnabled": true,
                "glassMaterial": "underWindowBackground"
            },
            "dictation": {
                "profiles": [{
                    "id": "prof-wx",
                    "name": "微信口语",
                    "enabled": true,
                    "matchers": ["Weixin.exe"],
                    "keyCode": "KeyW",
                    "ctrl": true,
                    "alt": true,
                    "triggerMode": "pressHold",
                    "asrModel": "local-qwen3-asr-1.7b-sentence-q5",
                    "smartLlmProviderId": "local-polish-4b",
                    "activeAppContextEnabled": false,
                    "activeAppContextRedactionEnabled": true,
                    "contextNote": "口语化",
                    "processingMode": "smartAndLocal",
                    "polishLevel": "light",
                    "smartTemplateId": "tpl-1",
                    "smartProcessingMinChars": 5,
                    "autoIntentEnabled": false,
                    "injectMethod": "type"
                }]
            },
            "app_settings": {
                "assistantPrefs": {
                    "screenVisionOnlineNoticeDismissed": true
                },
                "dictationPrefs": {
                    "smartAutoIntentDisabled": ["define", "translate"],
                    "smartAutoIntentBlockedApps": ["Weixin.exe"],
                    "smartSceneAppOverrides": { "Blender.exe": "dev", "bad": "unknown" },
                    "activeAppContextOcrModel": "system-ocr",
                    "activeAppContextOcrApprovedProviders": ["plugin-ocr-1"],
                    "localRules": [{
                        "id": "r-find",
                        "enabled": true,
                        "name": "口误替换",
                        "mode": "find",
                        "find": "那个",
                        "aliases": ["嗯那个"],
                        "blacklist": ["那个人"],
                        "pattern": "",
                        "flags": "g",
                        "replacement": "",
                        "builtin": false
                    }]
                }
            }
        });
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        repair_v17_profiles_and_rules(&mut imported, &fresh, &state);

        assert_eq!(imported.orb.glass_material, "underWindow");
        assert!(imported.assistant.screen_vision_notice_dismissed);
        assert!(imported.intent_scope.edit);
        assert!(!imported.intent_scope.translate);
        assert!(!imported.intent_scope.define);
        assert!(imported.intent_scope.ask);
        assert_eq!(imported.intent_scope.ignored, vec!["weixin.exe"]);
        assert_eq!(
            imported.scene_overrides.get("blender").and_then(Value::as_str),
            Some("dev")
        );
        if cfg!(target_os = "macos") {
            assert_eq!(imported.ocr_model, "system-ocr");
        } else {
            assert_eq!(imported.ocr_model, "");
        }
        assert!(imported.ocr_approved_providers.is_empty());

        assert_eq!(imported.rule_table.len(), 1);
        assert_eq!(imported.rule_table[0].mode, "find");
        assert_eq!(imported.rule_table[0].find, "那个");
        assert_eq!(imported.rule_table[0].aliases, vec!["嗯那个"]);
        assert_eq!(imported.rule_table[0].blacklist, vec!["那个人"]);

        assert_eq!(imported.profiles.len(), 1);
        let prof = &imported.profiles[0];
        assert_eq!(prof.id, "prof-wx");
        assert_eq!(prof.shortcut_key, "ctrl+alt+w");
        assert!(prof.shortcut_hold);
        assert_eq!(prof.asr_model.as_deref(), Some("local:qwen17"));
        assert_eq!(prof.llm_route.as_deref(), Some("local:balanced"));
        assert_eq!(prof.screen_context, Some(false));
        assert_eq!(prof.redaction, Some(true));
        assert_eq!(prof.context_note.as_deref(), Some("口语化"));
        assert_eq!(prof.processing_mode, crate::application::ProfileProcessingMode::SmartAndLocal);
        assert_eq!(prof.polish_level, Some(1));
        assert_eq!(prof.smart_template_id.as_deref(), Some("tpl-1"));
        assert_eq!(prof.polish_min_chars, Some(5));
        assert_eq!(prof.auto_intent, Some(false));
        assert_eq!(prof.inject_paste, Some(false));
    }

    #[test]
    fn v18_migrates_privacy_toggles_polish_templates_levels_and_assistant_prefs() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        let state = serde_json::json!({
            "app_settings": {
                "dictationPrefs": {
                    "activeAppContextEnabled": false,
                    "smartPolishLevels": {
                        "通用": "high",
                        "代码编辑器": "light",
                        "聊天": "high"
                    },
                    "smartTemplateId": "custom-1",
                    "smartTemplateCatalogVersion": 6,
                    "smartTemplates": [
                        { "id": "context-aware-polish", "name": "场景感知润色", "prompt": "builtin {{text}}" },
                        { "id": "custom-1", "name": "我的模板", "prompt": "按我的风格改写 {{text}}" }
                    ],
                    "smartTemplateTrash": [
                        {
                            "template": { "id": "del-1", "name": "旧模板", "prompt": "old {{text}}" },
                            "deletedAt": 1700000000000i64
                        }
                    ]
                },
                "assistantPrefs": {
                    "screenVisionEnabled": false,
                    "autoSpeakAnswer": true,
                    "acpPermissionMode": "conservative",
                    "acpWorkspaceDir": "D:/work/demo"
                }
            }
        });
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();

        assert_eq!(imported.read_context, crate::context::Permission::Off);
        assert!(!imported.assistant.screen_vision_enabled);
        assert!(imported.assistant.auto_speak_enabled);
        assert_eq!(
            imported.assistant.acp_permission_mode,
            crate::templates::AcpPermissionMode::Conservative
        );
        assert_eq!(imported.assistant.acp_workspace_dir, "D:/work/demo");
        assert_eq!(imported.level, 2);
        assert_eq!(imported.app_levels, Some([1, 2]));
        assert_eq!(imported.polish_templates.active, 1);
        assert_eq!(imported.polish_templates.items.len(), 2);
        assert_eq!(imported.polish_templates.items[1].id, "custom-1");
        assert_eq!(imported.polish_templates.trash.len(), 1);
        assert_eq!(imported.polish_templates.trash[0].template.id, "del-1");
        assert_eq!(imported.polish_templates.trash[0].time, 1700000000000i64);
    }

    #[test]
    fn copy_caption_settings_coerces_floats_and_migrates_all_style_fields() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();

        // 场景 A：backgroundOpacity 为 0..1 小数（0.85），其余数值全部为 JS 浮点数。
        let state_frac = serde_json::json!({
            "schema_version": 6,
            "app_settings": {
                "subtitlePrefs": {
                    "mode": "scroll",
                    "lineCount": 2.0,
                    "fontSizePercent": 3.4,
                    "widthPercent": 68.0,
                    "backgroundOpacity": 0.85,
                    "rounded": 16.0,
                    "anchor": "top",
                    "offsetYPercent": 10.5,
                    "fontFamily": "KaiTi",
                    "textColor": "#fef08a",
                    "backgroundColor": "#112233",
                    "motionEnabled": true,
                    "motionDurationMs": 220.0,
                    "motionEasing": "ease-in-out",
                    "fadeEnabled": true,
                    "fadeDurationMs": 180.0,
                    "fadeEasing": "linear",
                    "clickThrough": true,
                    "translationEnabled": true,
                    "translationLayout": "bilingual",
                    "translationOrder": "sourceFirst",
                    "translationSourceLang": "en",
                    "translationTargetLang": "ja",
                    "source": "system:Virtual Cable",
                    "outputMode": "spout2"
                },
                "dictationPrefs": {
                    "dictationSilenceDisconnectMs": 8000.0,
                    "subtitleSilenceDisconnectMs": 6500.0,
                    "cueHoldMinutes": 30.0,
                    "smartProcessingMinChars": 80.0
                },
                "historyPrefs": {
                    "retentionDays": 45.0,
                    "learningMemoryRetentionDays": 120.0
                },
                "customizationPrefs": {
                    "hotwords": [{ "text": "SayIt", "weight": 5.0 }]
                }
            },
            "floating_orb": {
                "sizePercent": 42.0,
                "opacity": 88.0,
                "glassTint": 12.0,
                "glassBorder": 6.0,
                "position": { "x": 320.0, "y": 480.0 }
            },
            "mouse_gesture": {
                "rapidClickCount": 5.0,
                "sensitivity": 65.0
            },
            "ime": {
                "pageSize": 9.0
            }
        });
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state_frac);
        let imported: Preferences = serde_json::from_value(target).unwrap();

        assert_eq!(imported.style.scroll, 1);
        assert_eq!(imported.style.lines, 2);
        assert_eq!(imported.style.size, 34);
        assert_eq!(imported.style.width, 68);
        assert_eq!(imported.style.opacity, 85);
        assert_eq!(imported.style.radius, 16);
        assert_eq!(imported.style.position, 2);
        assert_eq!(imported.style.offset, 21);
        assert_eq!(imported.style.font, "KaiTi");
        assert_eq!(imported.style.ink, 0xfef08a);
        assert_eq!(imported.style.back, 0x112233);
        assert!(imported.style.motion);
        assert_eq!(imported.style.motion_ms, 220);
        assert_eq!(imported.style.motion_curve, 1);
        assert!(imported.style.fade);
        assert_eq!(imported.style.fade_ms, 180);
        assert_eq!(imported.style.fade_curve, 2);
        assert!(imported.style.click_through);
        assert!(imported.style.translate);
        assert!(!imported.style.translation_only);
        assert!(imported.style.source_first);
        assert!(imported.caption_bilingual);
        assert_eq!(imported.caption_languages.source, "en");
        assert_eq!(imported.caption_languages.target, "ja");
        assert_eq!(imported.caption_output.as_deref(), Some("Virtual Cable"));
        assert_eq!(imported.broadcast.mode, if cfg!(windows) { 2 } else { 0 });
        assert_eq!(imported.silence.dictation_ms, 8000);
        assert_eq!(imported.silence.subtitle_ms, 6500);
        assert_eq!(imported.cues.minutes, 30);
        assert_eq!(imported.polish_min_chars, 80);
        assert_eq!(imported.history_prefs.retention_days, 45);
        assert_eq!(imported.history_prefs.learning_retention_days, 120);
        assert_eq!(imported.hotwords.len(), 1);
        assert_eq!(imported.hotwords[0].weight, 5);
        assert_eq!(imported.orb.size, 42);
        assert_eq!(imported.orb.opacity, 88);
        assert_eq!(imported.orb.glass_tint, 12);
        assert_eq!(imported.orb.glass_border, 6);
        assert_eq!(imported.orb.position, Some((320, 480)));
        assert_eq!(imported.mouse_gesture.count, 5);
        assert_eq!(imported.mouse_gesture.sensitivity, 65);
        assert_eq!(imported.ime.page_size, 9);

        // 场景 B：backgroundOpacity 为 0..100 浮点（85.0），且仅提供 translationTargetLang。
        let state_pct = serde_json::json!({
            "app_settings": {
                "subtitlePrefs": {
                    "backgroundOpacity": 85.0,
                    "translationTargetLang": "ko"
                }
            }
        });
        let mut target_pct = fresh_val.clone();
        copy_caption_settings(
            &mut target_pct,
            &fresh_val,
            &fresh_val,
            state_pct.pointer("/app_settings/subtitlePrefs").unwrap(),
        );
        let imported_pct: Preferences = serde_json::from_value(target_pct).unwrap();
        assert_eq!(imported_pct.style.opacity, 85);
        assert_eq!(imported_pct.caption_languages.target, "ko");
    }

    #[test]
    fn v19_full_formal_upgrade_migrates_all_settings_and_companion_files() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-v19-full-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let default_dir = base_tmp.join("default");
        let relocated_dir = base_tmp.join("relocated");
        let target_dir = base_tmp.join("target");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(&relocated_dir).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();

        std::fs::write(
            default_dir.join("data-root.json"),
            serde_json::to_vec(&serde_json::json!({
                "root": relocated_dir.to_string_lossy()
            }))
            .unwrap(),
        )
        .unwrap();

        let input_uuid = "11111111-2222-3333-4444-555555555555";
        let scene_uuid = "66666666-7777-8888-9999-aaaaaaaaaaaa";
        let audio_input_uuid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let audio_scene_uuid = "ffffffff-1111-2222-3333-444444444444";

        let app_settings_json = serde_json::json!({
            "dictationPrefs": {
                "micAlwaysOn": false,
                "keepAliveMs": 1800000.0,
                "smartLlmProviderId": "bailian",
                "smartLlmModel": "qwen4-max",
                "activeAppContextOcrModel": "plugin:demo.ocr:sha256-abc:ocr-v1"
            },
            "subtitlePrefs": {
                "mode": "scroll",
                "lineCount": 3.0,
                "fontSizePercent": 3.0,
                "widthPercent": 60.0,
                "backgroundOpacity": 78.0,
                "rounded": 12.0,
                "anchor": "center",
                "offsetYPercent": -5.5,
                "textColor": "#fff",
                "backgroundColor": "#101820",
                "motionEasing": "ease-in",
                "fadeEasing": "ease-in-out",
                "outputMode": "obs"
            },
            "translationPrefs": {
                "engine": "dedicated",
                "model": "qwen-mt-flash",
                "llmProviderId": "default",
                "llmModel": ""
            },
            "transcriptionPrefs": {
                "smartFormat": false,
                "maxWidth": 16.0,
                "stripTrailingPunctuation": false,
                "localRulesEnabled": true,
                "aiOptimizeProviderId": "bailian",
                "aiOptimizeModel": "qwen4-max"
            },
            "liveInterpretPrefs": {
                "model": "qwen3.8-livetranslate-flash-realtime",
                "source": "mic:Studio Mic",
                "targetLanguage": "ja",
                "voiceMode": "preset",
                "presetVoice": "Cherry",
                "audioOutputMode": "both",
                "outputDevice": "CABLE Input",
                "monitorEnabled": true,
                "monitorDevice": "Headphones",
                "subtitleSyncEnabled": false
            },
            "diagnosticsPrefs": {
                "verboseLogging": true,
                "developerMode": true
            }
        });
        let obs_overlay_json = serde_json::json!({
            "port": 57321,
            "token": "should-never-migrate",
            "obsHost": "192.168.1.50",
            "obsPort": 4466.0,
            "obsPassword": "plaintext-obs-secret",
            "obsCanvasWidth": 2560.0,
            "obsCanvasHeight": 1440.0,
            "inputUuid": input_uuid,
            "sceneUuid": scene_uuid,
            "sourceName": "SayIt Live",
            "interpretAudioInputUuid": audio_input_uuid,
            "interpretAudioSceneUuid": audio_scene_uuid,
            "interpretAudioSourceName": "SayIt Audio"
        });
        let bailian_profile = serde_json::json!({
            "id": "bailian",
            "kind": "sdk:bailian",
            "displayName": "阿里云百炼",
            "enabled": true,
            "configFields": [
                { "key": "customSecretField", "label": "Secret", "fieldType": "password", "secret": true }
            ],
            "config": {
                "apiKey": "sk-example-fake-bailian",
                "secretToken": "tok-fake",
                "customSecretField": "hidden-value",
                "workspaceId": "ws-prod-123",
                "customizationEndpoint": "https://example.invalid/custom",
                "nested": { "safe": "ok", "password": "must-strip" },
                "languageHints": ["zh", "ja", "zh"],
                "semanticPunctuationEnabled": true,
                "maxSentenceSilence": 1800.0,
                "multiThresholdModeEnabled": true,
                "heartbeat": true,
                "speechNoiseThreshold": -0.3,
                "model": "my-remote-qwen",
                "modelsFetchedAt": 1730000000000.0,
                "modelListAttemptedAt": 1730000001000.0,
                "models": [
                    { "name": "qwen4-max", "source": "manual", "availability": "unknown", "reasoningEffort": "high" },
                    { "name": "my-finetuned-qwen", "source": "manual", "availability": "unknown", "reasoningEffort": "zero" },
                    { "name": "my-remote-qwen", "source": "remote", "availability": "available", "reasoningEffort": "low" },
                    { "name": "old-removed-qwen", "source": "remote", "availability": "missing", "reasoningEffort": "zero" }
                ],
                "modelVisibility": {
                    "fun-asr-realtime-2026-02-28": true,
                    "qwen-mt-flash": false,
                    "qwen4-max": true
                }
            }
        });
        let acp_profile = serde_json::json!({
            "id": "acp-codex-1",
            "kind": "acp:codex",
            "displayName": "Codex",
            "enabled": true,
            "keepLoaded": true,
            "config": {
                "command": "codex-acp",
                "args": ["--stdio"],
                "modelsFetchedAt": 1730000005000.0,
                "acpModelLabels": { "gpt-5.4": "GPT-5.4" },
                "models": [
                    { "name": "gpt-5.4", "source": "remote", "availability": "available", "reasoningEffort": "medium" }
                ],
                "acpSnapshot": {
                    "ready": true,
                    "authRequired": false,
                    "agentName": "codex",
                    "agentTitle": "OpenAI Codex",
                    "agentVersion": "1.0.0",
                    "detectedRuntime": "node",
                    "supportsImage": true,
                    "authHint": "",
                    "lastError": "",
                    "modelReasoning": {
                        "gpt-5.4": {
                            "defaultValue": "medium",
                            "options": [
                                { "value": "low", "label": "低" },
                                { "value": "medium", "label": "中" }
                            ]
                        }
                    }
                }
            }
        });
        let providers_json = serde_json::json!({
            "defaults": {
                "asr": "volcengine",
                "llm": "bailian",
                "translation": "bailian",
                "ocr": "local-ppocr"
            },
            "profiles": [
                bailian_profile,
                {
                    "id": "volcengine",
                    "kind": "sdk:volcengine",
                    "displayName": "火山引擎",
                    "enabled": true,
                    "config": {
                        "apiKey": "sk-example-volc",
                        "arkApiKey": "ark-example-secret",
                        "endpointId": "ep-20260101-demo",
                        "transcription": {
                            "model": "seed-asr-file-2.0",
                            "languageHints": ["zh", "en", "fr", "zh"],
                            "diarizationEnabled": true,
                            "speakerCount": 4.0
                        }
                    }
                },
                {
                    "id": "llm-custom-gw1",
                    "kind": "llm:custom",
                    "displayName": "自建网关",
                    "enabled": true,
                    "config": {
                        "apiKey": "sk-example-gw",
                        "endpoint": "https://example.invalid/v1",
                        "organization": "org-demo",
                        "model": "custom-model-a",
                        "models": [
                            { "name": "custom-model-a", "source": "manual", "availability": "unknown", "reasoningEffort": "low" }
                        ]
                    }
                },
                {
                    "id": "bailian-work",
                    "kind": "sdk:bailian",
                    "displayName": "百炼工作号",
                    "enabled": true,
                    "config": {
                        "apiKey": "sk-example-work",
                        "workspaceId": "ws-work-99",
                        "modelVisibility": {
                            "fun-asr-realtime-2026-02-28": true
                        }
                    }
                },
                {
                    "id": "llm-anthropic-1",
                    "kind": "llm:anthropic",
                    "displayName": "Claude",
                    "enabled": true,
                    "config": {
                        "apiKey": "sk-example-claude",
                        "endpoint": "",
                        "model": "claude-sonnet-4-6",
                        "models": [
                            { "name": "claude-sonnet-4-6", "source": "manual", "availability": "unknown", "reasoningEffort": "zero" }
                        ]
                    }
                },
                acp_profile,
                {
                    "id": "llm-disabled-skip",
                    "kind": "llm:custom",
                    "displayName": "停用网关",
                    "enabled": false,
                    "config": { "endpoint": "https://disabled.invalid/v1" }
                },
                {
                    "id": "demo-plugin",
                    "kind": "plugin:official.demo",
                    "displayName": "Demo Plugin",
                    "enabled": true,
                    "config": {
                        "accessToken": "tok-strip",
                        "session": "sess-strip",
                        "region": "cn-shanghai",
                        "modelVisibility": { "demo-asr-v1": false }
                    }
                }
            ]
        });
        let state_json = serde_json::json!({
            "app_settings": app_settings_json,
            "obs_overlay": obs_overlay_json,
            "providers": providers_json
        });
        std::fs::write(
            relocated_dir.join("say-it-state.json"),
            serde_json::to_vec_pretty(&state_json).unwrap(),
        )
        .unwrap();
        std::fs::write(
            relocated_dir.join(crate::application::local_rules_schema::SUBTITLE_FILTER_FILE),
            serde_json::to_vec_pretty(&serde_json::json!({
                "enabled": true,
                "filterOriginal": true,
                "filterTranslation": false,
                "maskMode": "custom",
                "customMask": "[屏蔽]",
                "holdbackEnabled": true,
                "rules": [
                    { "id": "f1", "enabled": true, "mode": "find", "find": "测试违禁词", "replacement": "" }
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            relocated_dir.join(crate::mcp::MCP_CONFIG_FILE),
            br#"{"enabled": true}"#,
        )
        .unwrap();

        let resolved = resolve_data_root_pointer(&default_dir).unwrap().unwrap();
        assert!(same_canonical_dir(&resolved, &relocated_dir));
        let loaded_state = read_formal_state_from_dir(&resolved).unwrap().unwrap();

        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &loaded_state);
        let imported: Preferences = serde_json::from_value(target).unwrap();

        // 1. Caption & OBS overlay
        assert_eq!(imported.style.scroll, 1);
        assert_eq!(imported.style.lines, 3);
        assert_eq!(imported.style.size, 30);
        assert_eq!(imported.style.width, 60);
        assert_eq!(imported.style.opacity, 78);
        assert_eq!(imported.style.radius, 12);
        assert_eq!(imported.style.position, 1);
        assert_eq!(imported.style.offset, -11);
        assert_eq!(imported.style.ink, 0xffffff);
        assert_eq!(imported.style.back, 0x101820);
        assert_eq!(imported.style.motion_curve, 3);
        assert_eq!(imported.style.fade_curve, 1);
        assert_eq!(imported.broadcast.mode, 1);
        let broadcast_json = serde_json::to_value(&imported.broadcast).unwrap();
        assert_eq!(broadcast_json["host"], "192.168.1.50");
        assert_eq!(broadcast_json["port"], 4466);
        assert_eq!(broadcast_json["canvas"], serde_json::json!([2560, 1440]));
        assert_eq!(broadcast_json["source"]["input"], input_uuid);
        assert_eq!(broadcast_json["source"]["scene"], scene_uuid);
        assert_eq!(broadcast_json["source"]["name"], "SayIt Live");
        assert_eq!(broadcast_json["audio_source"]["input"], audio_input_uuid);
        assert_eq!(broadcast_json["audio_source"]["scene"], audio_scene_uuid);
        assert_eq!(broadcast_json["audio_source"]["name"], "SayIt Audio");
        assert!(!broadcast_json.to_string().contains("plaintext-obs-secret"));

        // 2. Custom providers
        let cp_ids: Vec<&str> = imported
            .custom_providers
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert!(cp_ids.contains(&"llm-custom-gw1"));
        assert!(cp_ids.contains(&"bailian-work"));
        assert!(cp_ids.contains(&"llm-anthropic-1"));
        assert!(cp_ids.contains(&"acp-codex-1"));
        assert!(!cp_ids.contains(&"llm-disabled-skip"));
        assert!(!cp_ids.contains(&"bailian"));
        let gw = imported
            .custom_providers
            .iter()
            .find(|c| c.id == "llm-custom-gw1")
            .unwrap();
        assert_eq!(gw.display_name, "自建网关");
        assert_eq!(gw.endpoint, "https://example.invalid/v1/chat/completions");
        let claude = imported
            .custom_providers
            .iter()
            .find(|c| c.id == "llm-anthropic-1")
            .unwrap();
        assert_eq!(claude.endpoint, "https://api.anthropic.com/v1/messages");
        let acp = imported
            .custom_providers
            .iter()
            .find(|c| c.id == "acp-codex-1")
            .unwrap();
        assert!(acp.keep_loaded);
        assert_eq!(acp.command, "codex-acp");
        assert_eq!(acp.args, vec!["--stdio"]);
        let snap = acp.acp.as_ref().unwrap();
        assert!(snap.ready);
        assert_eq!(snap.agent_title, "OpenAI Codex");
        assert_eq!(snap.models.len(), 1);
        assert_eq!(snap.models[0].id, "gpt-5.4");
        assert_eq!(snap.models[0].label, "GPT-5.4");
        assert_eq!(snap.models[0].default_reasoning, "medium");
        assert_eq!(snap.models[0].reasoning_options.len(), 2);

        // 3. provider_config + strict secret stripping + bailian advanced
        let bailian_cfg = imported.provider_config.get("bailian").unwrap();
        assert_eq!(
            bailian_cfg.get("workspaceId").and_then(Value::as_str),
            Some("ws-prod-123")
        );
        assert_eq!(
            bailian_cfg
                .get("customizationEndpoint")
                .and_then(Value::as_str),
            Some("https://example.invalid/custom")
        );
        assert!(bailian_cfg.get("apiKey").is_none());
        assert!(bailian_cfg.get("secretToken").is_none());
        assert!(bailian_cfg.get("customSecretField").is_none());
        assert_eq!(
            bailian_cfg
                .get("nested")
                .and_then(|v| v.get("safe"))
                .and_then(Value::as_str),
            Some("ok")
        );
        assert!(bailian_cfg
            .get("nested")
            .and_then(|v| v.get("password"))
            .is_none());
        let volc_cfg = imported.provider_config.get("volcengine").unwrap();
        assert_eq!(
            volc_cfg.get("endpointId").and_then(Value::as_str),
            Some("ep-20260101-demo")
        );
        assert!(volc_cfg.get("apiKey").is_none());
        assert!(volc_cfg.get("arkApiKey").is_none());
        let plugin_cfg = imported.provider_config.get("plugin:official.demo").unwrap();
        assert_eq!(
            plugin_cfg.get("region").and_then(Value::as_str),
            Some("cn-shanghai")
        );
        assert!(plugin_cfg.get("accessToken").is_none());
        assert!(plugin_cfg.get("session").is_none());

        assert_eq!(imported.bailian.language_hints, vec!["zh", "ja"]);
        assert!(imported.bailian.semantic_punctuation_enabled);
        assert_eq!(imported.bailian.max_sentence_silence, Some(1800));
        assert!(imported.bailian.multi_threshold_mode_enabled);
        assert!(imported.bailian.heartbeat);
        assert_eq!(imported.bailian.speech_noise_threshold, Some(-0.3));

        // 4. asr_visibility, provider_models, remote models, llm_thinking
        assert_eq!(
            imported.asr_visibility.get("fun-asr-realtime-2026-02-28"),
            Some(&true)
        );
        assert_eq!(
            imported
                .asr_visibility
                .get("bailian-work:fun-asr-realtime-2026-02-28"),
            Some(&true)
        );
        assert_eq!(imported.asr_visibility.get("qwen-mt-flash"), Some(&false));
        assert_eq!(
            imported.asr_visibility.get("llm:bailian:qwen4-max"),
            Some(&true)
        );
        assert_eq!(
            imported.asr_visibility.get("llm:bailian:my-remote-qwen"),
            Some(&true)
        );
        assert_eq!(imported.asr_visibility.get("demo-asr-v1"), Some(&false));

        assert_eq!(
            imported.provider_models.get("bailian").unwrap(),
            &vec!["my-finetuned-qwen".to_owned()]
        );
        assert_eq!(
            imported.remote_llm_models.get("bailian").unwrap(),
            &vec!["my-remote-qwen".to_owned()]
        );
        assert_eq!(
            imported.remote_missing_models.get("bailian").unwrap(),
            &vec!["old-removed-qwen".to_owned()]
        );
        assert_eq!(
            imported.models_fetched_at.get("bailian"),
            Some(&1730000000000i64)
        );
        assert_eq!(
            imported.models_attempted_at.get("bailian"),
            Some(&1730000001000i64)
        );
        assert_eq!(
            imported.provider_models.get("llm-custom-gw1").unwrap(),
            &vec!["custom-model-a".to_owned()]
        );
        assert_eq!(
            imported.provider_models.get("llm-anthropic-1").unwrap(),
            &vec!["claude-sonnet-4-6".to_owned()]
        );
        assert_eq!(
            imported
                .llm_thinking
                .get("llm:bailian:qwen4-max")
                .map(String::as_str),
            Some("high")
        );
        assert_eq!(
            imported
                .llm_thinking
                .get("llm:bailian:my-remote-qwen")
                .map(String::as_str),
            Some("low")
        );
        assert!(
            !imported
                .llm_thinking
                .contains_key("llm:bailian:my-finetuned-qwen")
        );
        assert_eq!(
            imported
                .llm_thinking
                .get("llm:llm-custom-gw1:custom-model-a")
                .map(String::as_str),
            Some("low")
        );
        assert_eq!(
            imported
                .llm_thinking
                .get("llm:acp-codex-1:gpt-5.4")
                .map(String::as_str),
            Some("medium")
        );

        // 5. Transcription, OCR, misc, live interpret, translation
        assert_eq!(imported.transcription_language_hints, vec!["zh", "en"]);
        assert!(imported.diarization_enabled);
        assert_eq!(imported.speaker_count, Some(4));
        assert!(imported.disable_caption_format);
        assert_eq!(imported.caption_width, Some(16));
        assert!(imported.keep_caption_punctuation);
        assert!(imported.media_rules);
        assert_eq!(
            imported
                .selection
                .routes
                .get(crate::engine::Task::Optimize.usage())
                .map(String::as_str),
            Some("provider:bailian:qwen4-max")
        );
        assert_eq!(
            imported
                .selection
                .routes
                .get(crate::services::DICTATION_POLISH)
                .map(String::as_str),
            Some("provider:bailian:qwen4-max")
        );
        assert_eq!(
            imported.selection.caption_route.as_deref(),
            Some("qwen-mt-flash")
        );
        assert_eq!(imported.ocr_model, "plugin:demo.ocr:sha256-abc:ocr-v1");
        assert!(imported.ocr_approved_providers.is_empty());
        assert!(imported.diagnostics_verbose);
        assert!(imported.developer_mode);
        assert_eq!(imported.mic_hold, crate::application::MicHold::HalfHour);
        assert_eq!(imported.interpret.model, "qwen3.8-livetranslate-flash-realtime");
        assert!(!imported.interpret.system);
        assert_eq!(imported.interpret.input, "Studio Mic");
        assert_eq!(imported.interpret.target, "ja");
        assert_eq!(imported.interpret.voice, "preset");
        assert_eq!(imported.interpret.preset, "Cherry");
        assert_eq!(
            imported.interpret.route,
            crate::engine::interpreting::Route::Both
        );
        assert_eq!(imported.interpret.output, "CABLE Input");
        assert!(imported.interpret.monitor);
        assert_eq!(imported.interpret.headphones, "Headphones");
        assert!(!imported.interpret.subtitles);

        // 6. Companion files: subtitle-filter.json & mcp-config.json
        assert!(imported.subtitle_filter.enabled);
        assert!(imported.subtitle_filter.filter_original);
        assert!(!imported.subtitle_filter.filter_translation);
        assert_eq!(imported.subtitle_filter.mask_mode, "custom");
        assert_eq!(imported.subtitle_filter.custom_mask, "[屏蔽]");
        assert_eq!(imported.subtitle_filter.rules.len(), 1);
        assert_eq!(imported.subtitle_filter.rules[0].find, "测试违禁词");

        assert!(migrate_mcp_config(&relocated_dir, &target_dir).unwrap());
        let migrated_mcp: Value = serde_json::from_slice(
            &std::fs::read(target_dir.join(crate::mcp::MCP_CONFIG_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(migrated_mcp["enabled"], Value::Bool(true));
        // 二次迁移与同目录就地升级均不重复写盘。
        assert!(!migrate_mcp_config(&relocated_dir, &target_dir).unwrap());
        assert!(!migrate_mcp_config(&relocated_dir, &relocated_dir).unwrap());

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn v19_backfill_is_idempotent_and_never_clobbers_user_customizations() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-v19-keep-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let formal_dir = base_tmp.join("formal");
        let target_dir = base_tmp.join("target");
        std::fs::create_dir_all(&formal_dir).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();

        std::fs::write(
            formal_dir.join(crate::application::local_rules_schema::SUBTITLE_FILTER_FILE),
            serde_json::to_vec(&serde_json::json!({
                "enabled": true,
                "maskMode": "custom",
                "customMask": "[正式版]",
                "rules": [{ "id": "formal-r", "enabled": true, "mode": "find", "find": "旧词" }]
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            formal_dir.join(crate::mcp::MCP_CONFIG_FILE),
            br#"{"enabled": true}"#,
        )
        .unwrap();
        // 目标目录已存在用户显式关闭的 mcp-config.json，绝不能被覆盖。
        std::fs::write(
            target_dir.join(crate::mcp::MCP_CONFIG_FILE),
            br#"{"enabled": false}"#,
        )
        .unwrap();

        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.style.lines = 4;
        current.style.opacity = 55;
        current.style.ink = 0x00ff00;
        current.custom_providers.push(crate::application::CustomProvider {
            id: "native-existing".into(),
            kind: "llm:custom".into(),
            display_name: "原生已有".into(),
            endpoint: "https://native.invalid/v1/chat/completions".into(),
            ..Default::default()
        });
        let mut bailian_map = Map::new();
        bailian_map.insert("workspaceId".into(), Value::String("ws-native".into()));
        current.provider_config.insert("bailian".into(), bailian_map);
        current
            .asr_visibility
            .insert("fun-asr-realtime-2026-02-28".into(), false);
        current
            .provider_models
            .insert("bailian".into(), vec!["native-model".into()]);
        current
            .llm_thinking
            .insert("llm:bailian:qwen4-max".into(), "low".into());
        current.broadcast.mode = 1;
        current.diarization_enabled = true;
        current.speaker_count = Some(6);
        current.subtitle_filter.enabled = true;
        current.subtitle_filter.custom_mask = "[原生保留]".into();

        let state = serde_json::json!({
            "_formal_root_dir": formal_dir.to_string_lossy(),
            "app_settings": {
                "subtitlePrefs": {
                    "lineCount": 2.0,
                    "backgroundOpacity": 90.0,
                    "textColor": "#ff0000",
                    "widthPercent": 64.0,
                    "rounded": 10.0,
                    "outputMode": "desktop"
                }
            },
            "providers": {
                "defaults": { "asr": "volcengine" },
                "profiles": [
                    {
                        "id": "bailian",
                        "kind": "sdk:bailian",
                        "enabled": true,
                        "config": {
                            "workspaceId": "ws-formal-should-not-win",
                            "models": [
                                { "name": "qwen4-max", "source": "manual", "reasoningEffort": "high" },
                                { "name": "formal-custom", "source": "manual", "reasoningEffort": "zero" }
                            ],
                            "modelVisibility": {
                                "fun-asr-realtime-2026-02-28": true,
                                "qwen-mt-flash": false
                            }
                        }
                    },
                    {
                        "id": "volcengine",
                        "kind": "sdk:volcengine",
                        "enabled": true,
                        "config": {
                            "endpointId": "ep-volc-backfill",
                            "models": [
                                { "name": "doubao-seed-2-1-pro-260915", "source": "manual", "reasoningEffort": "high" }
                            ],
                            "transcription": {
                                "languageHints": ["zh", "ja"],
                                "diarizationEnabled": false,
                                "speakerCount": 2.0
                            }
                        }
                    },
                    {
                        "id": "llm-formal-new",
                        "kind": "llm:custom",
                        "displayName": "正式版网关",
                        "enabled": true,
                        "config": { "endpoint": "https://formal.invalid/v1" }
                    }
                ]
            }
        });

        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let current_val = serde_json::to_value(&current).unwrap();
        let mut target = current_val.clone();
        copy_v19_backfill(&mut target, &current_val, &fresh_val, &state);
        let first: Preferences = serde_json::from_value(target).unwrap();

        // 已自定义的字段绝不被覆盖。
        assert_eq!(first.style.lines, 4);
        assert_eq!(first.style.opacity, 55);
        assert_eq!(first.style.ink, 0x00ff00);
        assert_eq!(first.custom_providers.len(), 1);
        assert_eq!(first.custom_providers[0].id, "native-existing");
        assert_eq!(
            first
                .provider_config
                .get("bailian")
                .and_then(|m| m.get("workspaceId"))
                .and_then(Value::as_str),
            Some("ws-native")
        );
        assert_eq!(
            first.asr_visibility.get("fun-asr-realtime-2026-02-28"),
            Some(&false)
        );
        assert_eq!(
            first.provider_models.get("bailian").unwrap(),
            &vec!["native-model".to_owned()]
        );
        assert_eq!(
            first
                .llm_thinking
                .get("llm:bailian:qwen4-max")
                .map(String::as_str),
            Some("low")
        );
        assert_eq!(first.broadcast.mode, 1);
        assert!(first.diarization_enabled);
        assert_eq!(first.speaker_count, Some(6));
        assert_eq!(first.subtitle_filter.custom_mask, "[原生保留]");

        // 仍处于默认状态的字段被精准补迁。
        assert_eq!(first.style.width, 64);
        assert_eq!(first.style.radius, 10);
        assert_eq!(
            first
                .provider_config
                .get("volcengine")
                .and_then(|m| m.get("endpointId"))
                .and_then(Value::as_str),
            Some("ep-volc-backfill")
        );
        assert_eq!(first.asr_visibility.get("qwen-mt-flash"), Some(&false));
        assert_eq!(
            first
                .llm_thinking
                .get("llm:volcengine:doubao-seed-2-1-pro-260915")
                .map(String::as_str),
            Some("high")
        );
        assert_eq!(first.transcription_language_hints, vec!["zh", "ja"]);

        // 已存在的 target mcp-config.json（enabled=false）不被覆盖。
        assert!(!migrate_mcp_config(&formal_dir, &target_dir).unwrap());
        let kept_mcp: Value = serde_json::from_slice(
            &std::fs::read(target_dir.join(crate::mcp::MCP_CONFIG_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(kept_mcp["enabled"], Value::Bool(false));

        // 幂等性校验：在首次迁移结果上再次执行 v19 补迁结果完全一致。
        let first_val = serde_json::to_value(&first).unwrap();
        let mut second_target = first_val.clone();
        copy_v19_backfill(&mut second_target, &first_val, &fresh_val, &state);
        let second: Preferences = serde_json::from_value(second_target).unwrap();
        assert_eq!(second, first);

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn override_data_dir_isolation_never_falls_back_to_formal_default_dir() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-isolation-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let isolated = base_tmp.join("isolated");
        let real_default = base_tmp.join("real-default");
        std::fs::create_dir_all(&isolated).unwrap();
        std::fs::create_dir_all(&real_default).unwrap();
        std::fs::write(
            real_default.join("say-it-state.json"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "onboardingVersion": 1 }
            }))
            .unwrap(),
        )
        .unwrap();

        // 指定隔离目录且隔离目录为空时，绝不回退读取宿主的正式版默认目录。
        assert!(
            formal_data_dir_with(
                Some(isolated.clone()),
                Some(real_default.clone()),
                Some(real_default.clone())
            )
            .is_none()
        );
        assert!(
            read_formal_state_with(
                Some(isolated.clone()),
                Some(real_default.clone()),
                Some(real_default.clone())
            )
            .unwrap()
            .is_none()
        );

        // 未指定隔离目录时正常回退到正式版默认目录。
        assert_eq!(
            formal_data_dir_with(None, None, Some(real_default.clone())).as_deref(),
            Some(real_default.as_path())
        );
        assert!(
            read_formal_state_with(None, None, Some(real_default.clone()))
                .unwrap()
                .is_some()
        );

        // 隔离目录自身存在合法状态文件时，仅读取该隔离目录。
        std::fs::write(
            isolated.join("say-it-state.json"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "uiPrefs": { "locale": "en" } }
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            formal_data_dir_with(
                Some(isolated.clone()),
                None,
                Some(real_default.clone())
            )
            .as_deref(),
            Some(isolated.as_path())
        );
        let state = read_formal_state_with(Some(isolated), None, Some(real_default))
            .unwrap()
            .unwrap();
        assert_eq!(
            state
                .pointer("/app_settings/uiPrefs/locale")
                .and_then(Value::as_str),
            Some("en")
        );

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn resolve_data_root_pointer_matches_legacy_for_links_and_errors_on_relative_or_broken() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-ptr-link-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let real_dir = base_tmp.join("real");
        let child_dir = real_dir.join("nested");
        let ptr_host = base_tmp.join("ptr-host");
        std::fs::create_dir_all(&child_dir).unwrap();
        std::fs::create_dir_all(&ptr_host).unwrap();
        std::fs::write(
            child_dir.join("say-it-state.json"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "uiPrefs": { "locale": "en" } }
            }))
            .unwrap(),
        )
        .unwrap();
        let expected_child = crate::settings_ext::strip_verbatim(
            std::fs::canonicalize(&child_dir).unwrap(),
        );

        // 1. 相对路径与空路径在旧版均不可用，必须返回 Err（进入只读保护，绝不写 no-formal-state）
        std::fs::write(
            ptr_host.join("data-root.json"),
            br#"{"root":"relative/SayItData"}"#,
        )
        .unwrap();
        assert!(resolve_data_root_pointer(&ptr_host).is_err());
        assert!(
            read_formal_state_with(None, Some(ptr_host.clone()), Some(ptr_host.clone())).is_err()
        );

        std::fs::write(ptr_host.join("data-root.json"), br#"{"root":"   "}"#).unwrap();
        assert!(resolve_data_root_pointer(&ptr_host).is_err());

        // 2. 有效符号链接/目录联接点（旧版 is_dir() 可正常使用）：新版必须同样解析到真实目录并可读出旧状态；
        // 目标被移除形成悬空链接时必须返回 Err，恢复后可重新读取。
        #[cfg(windows)]
        {
            let junc_link = base_tmp.join("junc-parent");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    junc_link.to_string_lossy().as_ref(),
                    real_dir.to_string_lossy().as_ref(),
                ])
                .status();
            if status.is_ok_and(|s| s.success()) {
                let candidate_through_junc = junc_link.join("nested");
                std::fs::write(
                    ptr_host.join("data-root.json"),
                    serde_json::to_vec(&serde_json::json!({
                        "root": candidate_through_junc.to_string_lossy()
                    }))
                    .unwrap(),
                )
                .unwrap();
                assert_eq!(
                    resolve_data_root_pointer(&ptr_host).unwrap().as_deref(),
                    Some(expected_child.as_path())
                );
                let state = read_formal_state_with(None, None, Some(ptr_host.clone()))
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    state
                        .pointer("/app_settings/uiPrefs/locale")
                        .and_then(Value::as_str),
                    Some("en")
                );

                // 目标本身是联接点也同样可用；目标离线（悬空）时报错，恢复后可再次解析
                let direct_junc = base_tmp.join("junc-direct");
                let status2 = std::process::Command::new("cmd")
                    .args([
                        "/C",
                        "mklink",
                        "/J",
                        direct_junc.to_string_lossy().as_ref(),
                        child_dir.to_string_lossy().as_ref(),
                    ])
                    .status();
                if status2.is_ok_and(|s| s.success()) {
                    std::fs::write(
                        ptr_host.join("data-root.json"),
                        serde_json::to_vec(&serde_json::json!({
                            "root": direct_junc.to_string_lossy()
                        }))
                        .unwrap(),
                    )
                    .unwrap();
                    assert_eq!(
                        resolve_data_root_pointer(&ptr_host).unwrap().as_deref(),
                        Some(expected_child.as_path())
                    );
                    let moved_away = base_tmp.join("real-offline");
                    std::fs::rename(&real_dir, &moved_away).unwrap();
                    assert!(resolve_data_root_pointer(&ptr_host).is_err());
                    std::fs::rename(&moved_away, &real_dir).unwrap();
                    assert_eq!(
                        resolve_data_root_pointer(&ptr_host).unwrap().as_deref(),
                        Some(expected_child.as_path())
                    );
                    let _ = std::fs::remove_dir(&direct_junc);
                }
                let _ = std::fs::remove_dir(&junc_link);
            }
        }
        #[cfg(unix)]
        {
            let sym_link = base_tmp.join("sym-parent");
            if std::os::unix::fs::symlink(&real_dir, &sym_link).is_ok() {
                let candidate_through_sym = sym_link.join("nested");
                std::fs::write(
                    ptr_host.join("data-root.json"),
                    serde_json::to_vec(&serde_json::json!({
                        "root": candidate_through_sym.to_string_lossy()
                    }))
                    .unwrap(),
                )
                .unwrap();
                assert_eq!(
                    resolve_data_root_pointer(&ptr_host).unwrap().as_deref(),
                    Some(expected_child.as_path())
                );
                let moved_away = base_tmp.join("real-offline");
                std::fs::rename(&real_dir, &moved_away).unwrap();
                assert!(resolve_data_root_pointer(&ptr_host).is_err());
                std::fs::rename(&moved_away, &real_dir).unwrap();
                assert_eq!(
                    resolve_data_root_pointer(&ptr_host).unwrap().as_deref(),
                    Some(expected_child.as_path())
                );
                let _ = std::fs::remove_file(&sym_link);
            }
        }

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn upgrading_formal_state_clears_needs_setup_unless_onboarding_version_is_zero() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        assert!(fresh.needs_setup);

        // onboardingVersion > 0 跳过首次引导。
        let onboarded = serde_json::json!({
            "app_settings": { "onboardingVersion": 1 }
        });
        let mut t1 = fresh_val.clone();
        copy_v19_backfill(&mut t1, &fresh_val, &fresh_val, &onboarded);
        let p1: Preferences = serde_json::from_value(t1).unwrap();
        assert!(!p1.needs_setup);

        // 缺少 onboardingVersion 但包含既有正式版配置的老状态同样跳过首次引导。
        let legacy_nonempty = serde_json::json!({
            "app_settings": { "dictationPrefs": { "localRulesEnabled": true } }
        });
        let mut t2 = fresh_val.clone();
        copy_v19_backfill(&mut t2, &fresh_val, &fresh_val, &legacy_nonempty);
        let p2: Preferences = serde_json::from_value(t2).unwrap();
        assert!(!p2.needs_setup);

        // 正式版显式记录 onboardingVersion == 0 时仍保留首次引导。
        let unfinished = serde_json::json!({
            "app_settings": {
                "onboardingVersion": 0,
                "dictationPrefs": { "localRulesEnabled": true }
            }
        });
        let mut t3 = fresh_val.clone();
        copy_v19_backfill(&mut t3, &fresh_val, &fresh_val, &unfinished);
        let p3: Preferences = serde_json::from_value(t3).unwrap();
        assert!(p3.needs_setup);
    }

    #[test]
    fn obs_overlay_token_migrates_once_into_vault_without_leaking_into_preferences() {
        let cred_dir = std::env::temp_dir().join(format!(
            "sayit-formal-obs-token-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&cred_dir).unwrap();

        // 非 UUID token 被拒绝，不写入凭据库。
        let bad_state = serde_json::json!({
            "obs_overlay": { "token": "not-a-uuid" }
        });
        assert!(!migrate_obs_overlay_token(&cred_dir, &bad_state).unwrap());

        let token_one = "11111111222233334444555555555555";
        let state_one = serde_json::json!({
            "app_settings": {},
            "obs_overlay": { "token": token_one, "obsHost": "127.0.0.1" }
        });
        assert!(migrate_obs_overlay_token(&cred_dir, &state_one).unwrap());
        assert_eq!(
            crate::services::credential(Some(cred_dir.clone()), OBS_CAPTION_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some(token_one)
        );

        // 已存在凭据时不覆盖，防止丢失已有 OBS 浏览器源鉴权。
        let token_two = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let state_two = serde_json::json!({
            "obs_overlay": { "token": token_two }
        });
        assert!(!migrate_obs_overlay_token(&cred_dir, &state_two).unwrap());
        assert_eq!(
            crate::services::credential(Some(cred_dir.clone()), OBS_CAPTION_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some(token_one)
        );

        // 明文 token 绝不写入 Preferences。
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        copy_v19_obs_overlay(&mut target, &fresh_val, &fresh_val, &state_one);
        assert!(!target.to_string().contains(token_one));

        let _ = std::fs::remove_dir_all(&cred_dir);
    }

    #[test]
    fn copy_default_llm_preserves_custom_instance_custom_gateway_remote_acp_and_plugin() {
        use crate::services::DEFAULT_MODEL;
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();

        // 1. 自定义实例 llm-deepseek-work 保留原 ID，绝不折叠到内置 llm-deepseek。
        let state_work = serde_json::json!({
            "app_settings": {},
            "providers": {
                "defaults": { "llm": "llm-deepseek-work" },
                "profiles": [{
                    "id": "llm-deepseek-work",
                    "kind": "llm:deepseek",
                    "displayName": "DeepSeek 工作号",
                    "enabled": true,
                    "config": { "model": "deepseek-chat" }
                }]
            }
        });
        let mut target = fresh_val.clone();
        copy_v19_backfill(&mut target, &fresh_val, &fresh_val, &state_work);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state_work);
        assert_eq!(
            imported.selection.routes.get(DEFAULT_MODEL).map(String::as_str),
            Some("provider:llm-deepseek-work:deepseek-chat")
        );

        // 2. 自定义网关 llm:custom。
        let state_custom = serde_json::json!({
            "app_settings": {},
            "providers": {
                "defaults": { "llm": "llm-custom-gw1" },
                "profiles": [{
                    "id": "llm-custom-gw1",
                    "kind": "llm:custom",
                    "displayName": "自建网关",
                    "enabled": true,
                    "config": {
                        "endpoint": "https://example.invalid/v1",
                        "model": "custom-model-a"
                    }
                }]
            }
        });
        let mut target = fresh_val.clone();
        copy_v19_backfill(&mut target, &fresh_val, &fresh_val, &state_custom);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state_custom);
        assert_eq!(
            imported.selection.routes.get(DEFAULT_MODEL).map(String::as_str),
            Some("provider:llm-custom-gw1:custom-model-a")
        );

        // 3. 内置供应商的远端发现模型。
        let state_remote = serde_json::json!({
            "app_settings": {},
            "providers": {
                "defaults": { "llm": "bailian" },
                "profiles": [{
                    "id": "bailian",
                    "kind": "sdk:bailian",
                    "enabled": true,
                    "config": {
                        "model": "my-remote-qwen",
                        "models": [
                            { "name": "my-remote-qwen", "source": "remote", "availability": "available" }
                        ]
                    }
                }]
            }
        });
        let mut target = fresh_val.clone();
        copy_v19_backfill(&mut target, &fresh_val, &fresh_val, &state_remote);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state_remote);
        assert_eq!(
            imported.selection.routes.get(DEFAULT_MODEL).map(String::as_str),
            Some("provider:bailian:my-remote-qwen")
        );
        assert_eq!(
            imported.asr_visibility.get("llm:bailian:my-remote-qwen"),
            Some(&true)
        );

        // 4. ACP 默认 Agent：对齐 services.rs 的 Service::id（provider:{profile_id}:{model}），并能直接命中 default_service()。
        let state_acp = serde_json::json!({
            "app_settings": {},
            "providers": {
                "defaults": { "llm": "acp-codex-1" },
                "profiles": [{
                    "id": "acp-codex-1",
                    "kind": "acp:codex",
                    "displayName": "Codex",
                    "enabled": true,
                    "config": {
                        "model": "gpt-5.4",
                        "models": [
                            { "name": "gpt-5.4", "source": "remote", "availability": "available" }
                        ],
                        "acpSnapshot": {
                            "ready": true,
                            "authRequired": false,
                            "agentName": "codex",
                            "agentTitle": "OpenAI Codex"
                        }
                    }
                }]
            }
        });
        let mut target = fresh_val.clone();
        copy_v19_backfill(&mut target, &fresh_val, &fresh_val, &state_acp);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state_acp);
        assert_eq!(
            imported.selection.routes.get(DEFAULT_MODEL).map(String::as_str),
            Some("provider:acp-codex-1:gpt-5.4")
        );
        imported.sync_provider_services();
        let acp_svc = imported
            .default_service()
            .expect("ACP default service should resolve immediately");
        assert_eq!(acp_svc.id, "provider:acp-codex-1:gpt-5.4");
        assert_eq!(acp_svc.endpoint, "acp:Codex");

        // 5. 插件默认大模型：在已扫描扩展匹配时写入 plugin:{id}:{digest}:{model}。
        let mut plugin_prefs = Preferences::default();
        plugin_prefs.extensions.push(crate::engine::cloud::wire::Extension {
            id: "official.demo".into(),
            digest: "sha256-demo".into(),
            provider: "demo-plugin".into(),
            display_name: "Demo".into(),
            llm_models: vec![crate::engine::cloud::wire::ExtensionLlmModel {
                id: "demo-llm-1".into(),
                label: "Demo LLM".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let state_plugin = serde_json::json!({
            "providers": {
                "defaults": { "llm": "demo-plugin" },
                "profiles": [{
                    "id": "demo-plugin",
                    "kind": "plugin:official.demo",
                    "enabled": true,
                    "config": { "model": "demo-llm-1" }
                }]
            }
        });
        copy_default_llm(&mut plugin_prefs, &state_plugin);
        assert_eq!(
            plugin_prefs
                .selection
                .routes
                .get(DEFAULT_MODEL)
                .map(String::as_str),
            Some("plugin:official.demo:sha256-demo:demo-llm-1")
        );
    }

    #[test]
    fn bailian_vocabulary_ids_migrate_filtered_by_product_namespace_and_workspace() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {},
            "providers": {
                "profiles": [{
                    "id": "bailian",
                    "kind": "sdk:bailian",
                    "enabled": true,
                    "config": {
                        "workspaceId": "ws-prod-42",
                        "vocabularyIds": {
                            "fun-asr-realtime-2026-02-28": "vocab-deskhwrl-prod1",
                            "fun-asr": "vocab-nshbhwfa-beta1",
                            "paraformer-realtime-v2": "vocab-unknown-ignore"
                        }
                    }
                }]
            }
        });
        let mut target = fresh_val.clone();
        copy_v19_backfill(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        if crate::identity::IS_BETA {
            assert_eq!(
                imported.bailian_vocab_ids.get("fun-asr").map(String::as_str),
                Some("vocab-nshbhwfa-beta1")
            );
            assert!(!imported.bailian_vocab_ids.contains_key("fun-asr-realtime-2026-02-28"));
            assert!(!imported.bailian_vocab_ids.contains_key("paraformer-realtime-v2"));
        } else {
            assert_eq!(
                imported
                    .bailian_vocab_ids
                    .get("fun-asr-realtime-2026-02-28")
                    .map(String::as_str),
                Some("vocab-deskhwrl-prod1")
            );
            assert!(!imported.bailian_vocab_ids.contains_key("fun-asr"));
            assert!(!imported.bailian_vocab_ids.contains_key("paraformer-realtime-v2"));
            assert_eq!(imported.bailian_vocab_workspace, "ws-prod-42");
            assert_eq!(
                imported
                    .effective_bailian_vocab_ids()
                    .get("fun-asr-realtime-2026-02-28")
                    .map(String::as_str),
                Some("vocab-deskhwrl-prod1")
            );
        }

        // 已有 bailian_vocab_ids 时不覆盖。
        let mut current = fresh.clone();
        current
            .bailian_vocab_ids
            .insert("fun-asr-realtime-2026-02-28".into(), "vocab-deskhwrl-keep".into());
        let cur_val = serde_json::to_value(&current).unwrap();
        let mut target_keep = cur_val.clone();
        copy_v19_backfill(&mut target_keep, &cur_val, &fresh_val, &state);
        let kept: Preferences = serde_json::from_value(target_keep).unwrap();
        assert_eq!(
            kept.bailian_vocab_ids
                .get("fun-asr-realtime-2026-02-28")
                .map(String::as_str),
            Some("vocab-deskhwrl-keep")
        );
    }

    #[test]
    fn legacy_schema_below_v6_converts_orb_size_percent() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();

        let legacy_v5 = serde_json::json!({
            "schema_version": 5,
            "floating_orb": { "sizePercent": 45 }
        });
        let mut t_v5 = fresh_val.clone();
        copy_orb(&mut t_v5, &fresh_val, &fresh_val, &legacy_v5);
        let p_v5: Preferences = serde_json::from_value(t_v5).unwrap();
        assert_eq!(p_v5.orb.size, 34);

        let legacy_missing_schema = serde_json::json!({
            "floating_orb": { "sizePercent": 25 }
        });
        let mut t_missing = fresh_val.clone();
        copy_orb(&mut t_missing, &fresh_val, &fresh_val, &legacy_missing_schema);
        let p_missing: Preferences = serde_json::from_value(t_missing).unwrap();
        assert_eq!(p_missing.orb.size, 15);

        let current_v6 = serde_json::json!({
            "schema_version": 6,
            "floating_orb": { "sizePercent": 45 }
        });
        let mut t_v6 = fresh_val.clone();
        copy_orb(&mut t_v6, &fresh_val, &fresh_val, &current_v6);
        let p_v6: Preferences = serde_json::from_value(t_v6).unwrap();
        assert_eq!(p_v6.orb.size, 45);
    }

    #[test]
    fn in_place_upgrade_leaves_models_dir_empty_while_cross_dir_sets_formal_models() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-models-inplace-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let formal_dir = base_tmp.join("formal");
        let other_dir = base_tmp.join("beta");
        std::fs::create_dir_all(&formal_dir).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        std::fs::write(
            formal_dir.join("say-it-state.json"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "uiPrefs": { "locale": "zh-Hans" } }
            }))
            .unwrap(),
        )
        .unwrap();
        let state = read_formal_state_from_dir(&formal_dir).unwrap().unwrap();
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();

        // 就地升级（active_dir == formal_dir）：留空 prefs.models。
        let mut inplace_target = fresh_val.clone();
        apply_mapping_for_active_dir(
            &mut inplace_target,
            &fresh_val,
            &fresh_val,
            &state,
            Some(&formal_dir),
        );
        let inplace: Preferences = serde_json::from_value(inplace_target).unwrap();
        assert!(inplace.models.is_empty());

        // 跨目录升级（active_dir != formal_dir）：保留正式版 models 路径。
        let mut cross_target = fresh_val.clone();
        apply_mapping_for_active_dir(
            &mut cross_target,
            &fresh_val,
            &fresh_val,
            &state,
            Some(&other_dir),
        );
        let cross: Preferences = serde_json::from_value(cross_target).unwrap();
        assert_eq!(
            cross.models,
            state["_formal_models_dir"].as_str().unwrap()
        );

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn disabled_formal_plugins_write_safe_disabled_markers_and_reject_unsafe_ids() {
        let active_root = std::env::temp_dir().join(format!(
            "sayit-formal-disabled-plugins-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&active_root).unwrap();

        let state = serde_json::json!({
            "providers": {
                "profiles": [
                    {
                        "id": "demo-off",
                        "kind": "plugin:official.demo-off",
                        "enabled": false
                    },
                    {
                        "id": "demo-on",
                        "kind": "plugin:official.demo-on",
                        "enabled": true
                    },
                    {
                        "id": "evil-traversal",
                        "kind": "plugin:../escape",
                        "enabled": false
                    },
                    {
                        "id": "evil-slash",
                        "kind": "plugin:a/b",
                        "enabled": false
                    },
                    {
                        "id": "evil-dots",
                        "kind": "plugin:a..b",
                        "enabled": false
                    }
                ]
            }
        });

        assert_eq!(migrate_disabled_formal_plugins(&active_root, &state).unwrap(), 1);
        assert!(active_root.join("disabled-official.demo-off").is_file());
        assert!(!active_root.join("disabled-official.demo-on").exists());
        // 二次迁移幂等。
        assert_eq!(migrate_disabled_formal_plugins(&active_root, &state).unwrap(), 0);

        let _ = std::fs::remove_dir_all(&active_root);
    }

    #[test]
    fn read_formal_state_falls_back_to_bak_and_surfaces_errors_without_swallowing() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-bak-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&base_tmp).unwrap();

        // 1. 主文件缺失但 .bak 有效：自动回退读取 .bak
        let bak_only = base_tmp.join("bak-only");
        std::fs::create_dir_all(&bak_only).unwrap();
        std::fs::write(
            bak_only.join("say-it-state.json.bak"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "uiPrefs": { "locale": "zh-Hant" } }
            }))
            .unwrap(),
        )
        .unwrap();
        let loaded_bak = read_formal_state_from_dir(&bak_only).unwrap().unwrap();
        assert_eq!(
            loaded_bak
                .pointer("/app_settings/uiPrefs/locale")
                .and_then(Value::as_str),
            Some("zh-Hant")
        );

        // 2. 主文件损坏且 .bak 有效：回退读取 .bak
        let primary_bad = base_tmp.join("primary-bad");
        std::fs::create_dir_all(&primary_bad).unwrap();
        std::fs::write(primary_bad.join("say-it-state.json"), b"{corrupt").unwrap();
        std::fs::write(
            primary_bad.join("say-it-state.json.bak"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "uiPrefs": { "locale": "en" } }
            }))
            .unwrap(),
        )
        .unwrap();
        let recovered = read_formal_state_from_dir(&primary_bad).unwrap().unwrap();
        assert_eq!(
            recovered
                .pointer("/app_settings/uiPrefs/locale")
                .and_then(Value::as_str),
            Some("en")
        );

        // 3. 主文件与 .bak 均损坏：必须返回 Err，绝不吞错返回 Ok(None)
        let both_bad = base_tmp.join("both-bad");
        std::fs::create_dir_all(&both_bad).unwrap();
        std::fs::write(both_bad.join("say-it-state.json"), b"{corrupt-1").unwrap();
        std::fs::write(both_bad.join("say-it-state.json.bak"), b"{corrupt-2").unwrap();
        assert!(read_formal_state_from_dir(&both_bad).is_err());

        // 4. 仅主文件损坏且无 .bak：同样返回 Err
        let primary_only_bad = base_tmp.join("primary-only-bad");
        std::fs::create_dir_all(&primary_only_bad).unwrap();
        std::fs::write(primary_only_bad.join("say-it-state.json"), b"{corrupt").unwrap();
        assert!(read_formal_state_from_dir(&primary_only_bad).is_err());

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn resolve_data_root_pointer_errors_on_offline_target_and_legacy_pkg_dir_fallback() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-formal-offline-legacy-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let default_dir = base_tmp.join("com.henjicc.sayit");
        let legacy_dir = base_tmp.join("com.vibecode.sayit");
        let offline_dir = base_tmp.join("disconnected-drive").join("SayItData");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(&legacy_dir).unwrap();

        // 1. data-root.json 指向当前不可访问/离线目录：必须返回 Err（避免永久跳过迁移）
        std::fs::write(
            default_dir.join("data-root.json"),
            serde_json::to_vec(&serde_json::json!({
                "root": offline_dir.to_string_lossy()
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(resolve_data_root_pointer(&default_dir).is_err());
        assert!(
            read_formal_state_with_legacy(
                None,
                None,
                Some(default_dir.clone()),
                Some(legacy_dir.clone()),
            )
            .is_err()
        );

        // 2. 移除离线指针后，新默认目录无状态文件时自动回退读取旧包名目录 com.vibecode.sayit
        std::fs::remove_file(default_dir.join("data-root.json")).unwrap();
        std::fs::write(
            legacy_dir.join("say-it-state.json"),
            serde_json::to_vec(&serde_json::json!({
                "app_settings": { "uiPrefs": { "locale": "zh-Hans" } }
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            formal_data_dir_with_legacy(
                None,
                None,
                Some(default_dir.clone()),
                Some(legacy_dir.clone()),
            )
            .as_deref(),
            Some(legacy_dir.as_path())
        );
        let state = read_formal_state_with_legacy(
            None,
            None,
            Some(default_dir),
            Some(legacy_dir),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            state
                .pointer("/app_settings/uiPrefs/locale")
                .and_then(Value::as_str),
            Some("zh-Hans")
        );

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn legacy_v1_state_migrates_credentials_funasr_hotwords_superseded_asr_and_mouse_gestures() {
        let cred_dir = std::env::temp_dir().join(format!(
            "sayit-legacy-v1-cred-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&cred_dir).unwrap();

        // 预先在凭据库写入 bailian:existingSecret，验证明文迁移不覆盖已有凭据
        crate::services::save_credential_only(
            cred_dir.clone(),
            "credential:v1:provider:bailian:secretToken",
            "existing-vault-secret",
        )
        .unwrap();

        let mut state = serde_json::json!({
            "schema_version": 1,
            "subtitle_translation_model": "qwen-mt-flash",
            "mouse_gesture": {
                "enabled": false,
                "rapidClickEnabled": true,
                "rapidClickCount": 3
            },
            "obs_overlay": {
                "obsPassword": "legacy-obs-pass"
            },
            "providers": {
                "defaults": { "asr": "funasr", "llm": "funasr" },
                "profiles": [
                    {
                        "id": "funasr",
                        "kind": "alibabacloud-funasr",
                        "enabled": true,
                        "configFields": [
                            { "key": "customPass", "fieldType": "password", "secret": false }
                        ],
                        "config": {
                            "apiKey": "sk-legacy-funasr",
                            "secretToken": "should-not-overwrite",
                            "customPass": "pw-from-fieldType",
                            "hotwords": [
                                { "text": "水杉输入法", "weight": 5 },
                                { "text": "Antigravity" }
                            ],
                            "transcription": { "model": "qwen3-asr-flash" }
                        }
                    }
                ]
            },
            "app_settings": {
                "dictationPrefs": {
                    "asrModel": "qwen3-asr-flash-realtime",
                    "smartLlmProviderId": "funasr"
                },
                "subtitlePrefs": {
                    "asrModel": "fun-asr-realtime"
                }
            }
        });

        let migrated_creds = migrate_legacy_plaintext_credentials(&cred_dir, &state).unwrap();
        assert!(migrated_creds >= 2);
        assert_eq!(
            crate::services::credential(
                Some(cred_dir.clone()),
                "credential:v1:provider:bailian:apiKey"
            )
            .unwrap()
            .as_deref(),
            Some("sk-legacy-funasr")
        );
        assert_eq!(
            crate::services::credential(
                Some(cred_dir.clone()),
                "credential:v1:provider:bailian:secretToken"
            )
            .unwrap()
            .as_deref(),
            Some("existing-vault-secret"),
            "不得覆盖凭据库中已有密钥"
        );
        assert_eq!(
            crate::services::credential(Some(cred_dir.clone()), LEGACY_OBS_PASSWORD_VAULT_KEY)
                .unwrap()
                .as_deref(),
            Some("legacy-obs-pass")
        );
        assert_eq!(
            crate::services::credential(
                Some(cred_dir.clone()),
                "credential:v1:provider:bailian:customPass"
            )
            .unwrap()
            .as_deref(),
            Some("pw-from-fieldType")
        );

        normalize_legacy_formal_state(&mut state);
        assert_eq!(
            state.pointer("/providers/profiles/0/id").and_then(Value::as_str),
            Some("bailian")
        );
        assert_eq!(
            state
                .pointer("/providers/profiles/0/kind")
                .and_then(Value::as_str),
            Some("sdk:bailian")
        );
        assert_eq!(
            state.pointer("/providers/defaults/asr").and_then(Value::as_str),
            Some("bailian")
        );
        assert_eq!(
            state.pointer("/providers/defaults/llm").and_then(Value::as_str),
            Some("llm-groq")
        );
        assert_eq!(
            state
                .pointer("/app_settings/dictationPrefs/smartLlmProviderId")
                .and_then(Value::as_str),
            Some("llm-groq")
        );
        assert_eq!(
            state
                .pointer("/app_settings/dictationPrefs/asrModel")
                .and_then(Value::as_str),
            Some(crate::engine::cloud::registry::current_asr_model_id(
                "qwen3-asr-flash-realtime"
            ))
        );
        assert_eq!(
            state
                .pointer("/app_settings/subtitlePrefs/asrModel")
                .and_then(Value::as_str),
            Some(crate::engine::cloud::registry::current_asr_model_id(
                "fun-asr-realtime"
            ))
        );
        assert_eq!(
            state
                .pointer("/mouse_gesture/rapidClickCount")
                .and_then(Value::as_i64),
            Some(4)
        );
        assert_eq!(
            state
                .pointer("/mouse_gesture/rapidClickEnabled")
                .and_then(Value::as_bool),
            Some(false)
        );

        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.hotwords.len(), 2);
        assert_eq!(imported.hotwords[0].text, "水杉输入法");
        assert_eq!(imported.hotwords[0].weight, 5);
        assert_eq!(imported.mouse_gesture.count, 4);
        assert!(!imported.mouse_gesture.rapid);
        assert!(imported.style.translate);
        assert_eq!(
            imported.selection.caption_route.as_deref(),
            Some("qwen-mt-flash")
        );

        let _ = std::fs::remove_dir_all(&cred_dir);
    }

    #[test]
    fn suffixed_addable_official_asr_maps_to_custom_asr_and_default_llm_writes_follow() {
        use crate::services::{DEFAULT_MODEL, DICTATION_POLISH, FOLLOW};

        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "providers": {
                "defaults": {
                    "asr": "llm-mimo-work1",
                    "llm": "llm-bigmodel-work1"
                },
                "profiles": [
                    {
                        "id": "llm-bigmodel-work1",
                        "kind": "llm:bigmodel",
                        "displayName": "智谱工作号",
                        "enabled": true,
                        "config": {
                            "model": "glm-5.3-flash"
                        }
                    },
                    {
                        "id": "llm-mimo-work1",
                        "kind": "llm:mimo",
                        "displayName": "小米工作号",
                        "enabled": true,
                        "config": {
                            "model": "mimo-v2.6-flash",
                            "transcription": { "model": "mimo-v2.5-asr" }
                        }
                    }
                ]
            },
            "dictation": {
                "profiles": [
                    {
                        "id": "prof-glm",
                        "name": "智谱听写",
                        "enabled": true,
                        "asrModel": "glm-asr-2512"
                    }
                ]
            },
            "app_settings": {
                "executionModePrefs": { "mode": "custom" },
                "dictationPrefs": {
                    "asrModel": "glm-asr-2512",
                    "smartLlmProviderId": "default"
                },
                "transcriptionPrefs": {
                    "asrModel": "mimo-v2.5-asr",
                    "aiOptimizeProviderId": "default"
                },
                "translationPrefs": {
                    "engine": "llm",
                    "llmProviderId": "default"
                },
                "assistantPrefs": {
                    "translateSpeech": { "llmProviderId": "default" },
                    "editSelection": { "llmProviderId": "default" },
                    "ask": { "llmProviderId": "default" }
                }
            }
        });
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        copy_transcription_model(&mut target, &fresh_val, &fresh_val, &state);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state);

        // 1. 5 家可添加型官方供应商带后缀实例映射为 custom-asr:{profile_id}:{model}
        assert_eq!(
            imported
                .selection
                .online_asr
                .get(&Recognition::Dictation)
                .map(String::as_str),
            Some("custom-asr:llm-bigmodel-work1:glm-asr-2512")
        );
        assert_eq!(
            imported
                .selection
                .online_asr
                .get(&Recognition::Recording)
                .map(String::as_str),
            Some("custom-asr:llm-mimo-work1:mimo-v2.5-asr")
        );
        assert_eq!(
            imported
                .selection
                .online_asr
                .get(&Recognition::File)
                .map(String::as_str),
            Some("custom-asr:llm-mimo-work1:mimo-v2.5-asr")
        );
        assert_eq!(
            imported.profiles[0].asr_model.as_deref(),
            Some("custom-asr:llm-bigmodel-work1:glm-asr-2512")
        );

        // 2. 自定义模式下各槽位 llmProviderId == "default" 显式写入 FOLLOW，绝不漏写误切本地模型
        assert_eq!(
            imported.selection.routes.get(DEFAULT_MODEL).map(String::as_str),
            Some("provider:llm-bigmodel-work1:glm-5.3-flash")
        );
        assert_eq!(
            imported
                .selection
                .routes
                .get(DICTATION_POLISH)
                .map(String::as_str),
            Some(FOLLOW)
        );
        assert_eq!(
            imported
                .selection
                .routes
                .get(crate::engine::Task::Optimize.usage())
                .map(String::as_str),
            Some(FOLLOW)
        );
        assert_eq!(
            imported.selection.routes.get("翻译输入").map(String::as_str),
            Some(FOLLOW)
        );
        assert_eq!(
            imported.selection.routes.get("选区编辑").map(String::as_str),
            Some(FOLLOW)
        );
        assert_eq!(
            imported.selection.routes.get("智能助手").map(String::as_str),
            Some(FOLLOW)
        );
        assert_eq!(imported.selection.caption_route.as_deref(), Some(FOLLOW));
        assert!(!imported.selection.shared_translation);
    }

    #[test]
    fn pending_plugin_routes_and_extra_pack_asr_resolve_on_scan_and_grant_online_context() {
        use crate::engine::cloud::wire::{Extension, ExtensionLlmModel, ExtensionModel};
        use crate::services::{DEFAULT_MODEL, DICTATION_POLISH, FOLLOW};

        let state = serde_json::json!({
            "providers": {
                "defaults": {
                    "llm": "demo-plugin",
                    "asr": "demo-plugin",
                    "ocr": "demo-plugin"
                },
                "profiles": [
                    {
                        "id": "demo-plugin",
                        "kind": "plugin:official.demo",
                        "enabled": true,
                        "config": { "model": "demo-llm-v1" }
                    },
                    {
                        "id": "extra-whisper",
                        "kind": "model-pack:official.extra-asr",
                        "enabled": true
                    }
                ]
            },
            "app_settings": {
                "executionModePrefs": { "mode": "custom" },
                "dictationPrefs": {
                    "asrModel": "demo-asr-rt",
                    "smartProcessingEnabled": true,
                    "smartLlmProviderId": "default",
                    "activeAppContextEnabled": true,
                    "activeAppContextOcrModel": "demo-ocr-v1",
                    "activeAppContextOcrApprovedProviders": ["demo-provider"]
                },
                "subtitlePrefs": {
                    "asrModel": "official.extra-asr"
                },
                "assistantPrefs": {
                    "ask": {
                        "llmProviderId": "demo-plugin",
                        "llmModel": "demo-llm-v1"
                    }
                },
                "translationPrefs": {
                    "engine": "dedicated",
                    "model": "demo-mt-v1"
                }
            }
        });

        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state);

        // 迁移阶段尚未扫描插件，不应写入非法 provider:demo-plugin:...，而是记入 PendingPluginRoutes
        assert!(!imported.selection.routes.contains_key(DEFAULT_MODEL));
        assert!(!imported.selection.routes.contains_key("智能助手"));
        assert_eq!(
            imported
                .selection
                .routes
                .get(DICTATION_POLISH)
                .map(String::as_str),
            Some(FOLLOW)
        );
        assert!(imported.selection.caption_route.is_none());
        assert!(imported.ocr_model.is_empty());
        assert!(imported.ocr_approved_providers.is_empty());

        // 非首次 WebView→Native 迁移（如 v19 升 v20）不得设置延迟 grant_online_context。
        let non_first_pending = collect_pending_plugin_routes(&state, &imported, false);
        assert!(!non_first_pending.grant_online_context);

        let mut pending = collect_pending_plugin_routes(&state, &imported, true);
        assert_eq!(
            pending.default_llm,
            Some(("official.demo".into(), "demo-llm-v1".into()))
        );
        assert_eq!(
            pending.task_llms.get("智能助手"),
            Some(&("official.demo".into(), "demo-llm-v1".into()))
        );
        assert_eq!(
            pending.asr.get(&Recognition::Dictation),
            Some(&(Some("official.demo".into()), "demo-asr-rt".into()))
        );
        assert_eq!(
            pending.extra_local_asr.get(&Recognition::Captions),
            Some(&"official.extra-asr".to_owned())
        );
        assert_eq!(
            pending.ocr,
            Some((Some("official.demo".into()), "demo-ocr-v1".into()))
        );
        assert_eq!(pending.ocr_legacy_approved, vec!["demo-provider"]);
        assert!(pending.grant_online_context);

        // 模拟已有历史裸项混入 ocr_approved_providers，绑定摘要后必须同步清理旧裸项。
        imported.ocr_approved_providers.push("demo-provider".into());

        // 模拟 Packages::Scan 填充 extensions 与 ExtraPack 后延迟绑定
        let ext = Extension {
            id: "official.demo".into(),
            digest: "sha256-xyz".into(),
            provider: "demo-provider".into(),
            display_name: "Demo".into(),
            models: vec![
                ExtensionModel {
                    id: "demo-asr-rt".into(),
                    label: "Demo ASR".into(),
                    category: "realtime".into(),
                    supports_alignment_timestamps: false,
                    scenes: vec!["dictationRealtime".into()],
                },
                ExtensionModel {
                    id: "demo-ocr-v1".into(),
                    label: "Demo OCR".into(),
                    category: "ocr".into(),
                    supports_alignment_timestamps: false,
                    scenes: Vec::new(),
                },
                ExtensionModel {
                    id: "demo-mt-v1".into(),
                    label: "Demo MT".into(),
                    category: "translation".into(),
                    supports_alignment_timestamps: false,
                    scenes: Vec::new(),
                },
            ],
            llm_models: vec![ExtensionLlmModel {
                id: "demo-llm-v1".into(),
                label: "Demo LLM".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        imported.extensions.push(ext);
        let extra_pack = crate::packs::ExtraPack {
            manifest: crate::packs::Manifest {
                id: "official.extra-asr".into(),
                name: "Extra ASR".into(),
                description: String::new(),
                version: "1.0.0".into(),
                provider: Some(crate::packs::ProviderMeta {
                    id: "extra-asr".into(),
                    display_name: "Extra ASR".into(),
                    capabilities: vec!["asr".into()],
                }),
                models: vec![crate::packs::Capability {
                    id: "extra-asr-model".into(),
                    label: "Extra ASR".into(),
                    category: "realtime".into(),
                    scenes: vec!["subtitles".into()],
                    ..Default::default()
                }],
                data: crate::packs::Data {
                    engine: "transcribe-cpp".into(),
                    params: Value::Object(Map::new()),
                    files: Vec::new(),
                },
            },
            dir: PathBuf::from(r"C:\Users\example\models\extra"),
        };

        assert!(apply_pending_plugin_routes_inner(
            &mut imported,
            &mut pending,
            &[extra_pack]
        ));
        assert!(pending.is_empty(), "全部待绑定项应已解析清空：{pending:?}");
        assert_eq!(
            imported.selection.routes.get(DEFAULT_MODEL).map(String::as_str),
            Some("plugin:official.demo:sha256-xyz:demo-llm-v1")
        );
        assert_eq!(
            imported.selection.routes.get("智能助手").map(String::as_str),
            Some("plugin:official.demo:sha256-xyz:demo-llm-v1")
        );
        assert_eq!(
            imported.selection.caption_route.as_deref(),
            Some("plugin:official.demo:sha256-xyz:demo-mt-v1")
        );
        assert_eq!(
            imported
                .selection
                .online_asr
                .get(&Recognition::Dictation)
                .map(String::as_str),
            Some("plugin:official.demo:sha256-xyz:demo-asr-rt")
        );
        assert_eq!(
            imported
                .selection
                .extra_local_asr
                .get(&Recognition::Captions)
                .map(String::as_str),
            Some("official.extra-asr")
        );
        assert_eq!(
            imported.ocr_model,
            "plugin:official.demo:sha256-xyz:demo-ocr-v1"
        );
        assert_eq!(
            imported.ocr_approved_providers,
            vec!["plugin:official.demo:sha256-xyz:demo-provider".to_owned()],
            "绑定摘要后必须清理旧裸项 demo-provider"
        );
        assert!(matches!(
            imported.read_context,
            crate::context::Permission::Online(ref svc)
                if svc.id == "plugin:official.demo:sha256-xyz:demo-llm-v1"
        ));

        // opt_pid 为 None 时不得宽泛自动批准任意匹配模型名的第三方 OCR 插件。
        let mut ambiguous_prefs = Preferences::default();
        ambiguous_prefs.extensions = imported.extensions.clone();
        ambiguous_prefs
            .ocr_approved_providers
            .push("demo-provider".into());
        let mut ambiguous_pending = PendingPluginRoutes {
            ocr: Some((None, "demo-ocr-v1".into())),
            ocr_legacy_approved: vec!["demo-provider".into()],
            ..Default::default()
        };
        assert!(apply_pending_plugin_routes_inner(
            &mut ambiguous_prefs,
            &mut ambiguous_pending,
            &[]
        ));
        assert_eq!(
            ambiguous_prefs.ocr_model,
            "plugin:official.demo:sha256-xyz:demo-ocr-v1"
        );
        assert!(
            !ambiguous_prefs
                .ocr_approved_providers
                .contains(&"plugin:official.demo:sha256-xyz:demo-provider".to_owned()),
            "缺少 opt_pid 时绝不得自动批准 OCR 插件"
        );
        assert!(ambiguous_pending.is_empty());

        // 当 changed == false 但 pending 有条目被裁剪（如切到纯本地）时，pending != before_pending 必须成立以触发回写。
        let mut local_only = Preferences::default();
        local_only.execution = crate::application::ExecutionMode::Local;
        let mut stale_pending = PendingPluginRoutes {
            default_llm: Some(("official.demo".into(), "demo-llm-v1".into())),
            ocr: Some((Some("missing.ocr".into()), "ocr-v1".into())),
            ..Default::default()
        };
        let before = stale_pending.clone();
        assert!(!apply_pending_plugin_routes_inner(
            &mut local_only,
            &mut stale_pending,
            &[]
        ));
        assert_ne!(stale_pending, before);
        assert!(stale_pending.default_llm.is_none());
        assert!(stale_pending.ocr.is_some());
    }

    #[test]
    fn v20_backfills_dsp_saved_choices_compare_updater_theme_ime_and_online_context() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "ime": {
                "enabled": true,
                "aiRerankEnabled": false
            },
            "providers": {
                "defaults": { "llm": "bailian" },
                "profiles": [
                    {
                        "id": "bailian",
                        "kind": "sdk:bailian",
                        "enabled": true,
                        "config": { "model": "qwen4-max" }
                    }
                ]
            },
            "app_settings": {
                "theme": {
                    "tone": "dark",
                    "backgroundMode": "followAccent"
                },
                "dictationPrefs": {
                    "smartProcessingEnabled": true,
                    "activeAppContextEnabled": true,
                    "smartLlmProviderId": "default",
                    "activeAppContextOcrApprovedProviders": [
                        "plugin:demo.ocr:sha256-abc:demo-provider",
                        "bare-untrusted-plugin"
                    ],
                    "dsp": {
                        "targetLufs": -18.0,
                        "peakLimitDbfs": -1.5,
                        "maxGainDb": 40.0,
                        "bassGainDb": 2.5,
                        "trebleGainDb": -1.5
                    }
                },
                "executionModePrefs": {
                    "mode": "custom",
                    "local": {
                        "dictationAsrModel": "local-qwen3-asr-1.7b-sentence-q5",
                        "smartLlmProviderId": "local-polish-4b"
                    },
                    "cloud": {
                        "dictationAsrModel": "fun-asr-realtime-2026-02-28",
                        "defaultLlmProviderId": "bailian",
                        "defaultLlmModel": "qwen4-max",
                        "smartLlmProviderId": "default"
                    }
                },
                "comparePrefs": {
                    "sourceMode": "upload",
                    "cellModels": [
                        "local-qwen3-asr-1.7b-sentence-q5",
                        "fun-asr-realtime-2026-02-28",
                        ""
                    ]
                },
                "updaterPrefs": {
                    "ignoredVersion": "2.3.0-beta.1",
                    "ignoredModelVersions": {
                        "official.transcribe-qwen3-asr-1.7b": "1.2.0"
                    }
                }
            }
        });

        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state);
        // 模拟凭据已就绪后，校验云端看屏权限仅在首次 WebView→Native 且开启在线润色时承接
        imported.asr_keys.insert("bailian".into());
        imported.sync_provider_services_preserving_unscanned();
        // v19 老原生用户升 v20（is_first_formal_import = false）绝不得把 WindowLocal 静默提权为 Online。
        assert!(!grant_migrated_online_context(&mut imported, &state, false));
        assert_eq!(
            imported.read_context,
            crate::context::Permission::WindowLocal
        );

        // smartProcessingEnabled = false 或本地听写润色时绝不得授予 Online。
        let mut disabled_polish_state = state.clone();
        disabled_polish_state["app_settings"]["dictationPrefs"]["smartProcessingEnabled"] =
            serde_json::json!(false);
        assert!(!grant_migrated_online_context(
            &mut imported,
            &disabled_polish_state,
            true
        ));
        let mut local_polish_state = state.clone();
        local_polish_state["app_settings"]["dictationPrefs"]["smartLlmProviderId"] =
            serde_json::json!("local-polish-4b");
        assert!(!grant_migrated_online_context(
            &mut imported,
            &local_polish_state,
            true
        ));

        // 真正首次 WebView→Native 且满足全部条件时才承接为 Permission::Online。
        assert!(grant_migrated_online_context(&mut imported, &state, true));

        assert!(imported.colors.soft);
        assert_eq!(imported.ime.ranking_mode, "basic");
        assert!(!imported.ime.grammar_model_enabled);
        assert_eq!(imported.dsp.target_lufs, -18.0);
        assert_eq!(imported.dsp.peak_limit_dbfs, -1.5);
        assert_eq!(imported.dsp.max_gain_db, 40.0);
        assert_eq!(imported.dsp.bass_gain_db, 2.5);
        assert_eq!(imported.dsp.treble_gain_db, -1.5);
        assert!(imported.comparison.upload);
        assert_eq!(
            imported.comparison.slots,
            vec![
                Some("local:qwen17".into()),
                Some("fun-asr-realtime-2026-02-28".into()),
                None,
                None,
            ]
        );
        assert_eq!(imported.updater.ignored_app_version, "2.3.0-beta.1");
        assert_eq!(
            imported
                .ignored_model_updates
                .get("official.transcribe-qwen3-asr-1.7b")
                .map(String::as_str),
            Some("1.2.0")
        );
        assert_eq!(
            imported.ocr_approved_providers,
            vec!["plugin:demo.ocr:sha256-abc:demo-provider"]
        );

        let local_snap = imported
            .saved_choices
            .get(&crate::application::ExecutionMode::Local)
            .expect("local snapshot migrated");
        assert_eq!(
            local_snap.recognition.get(&Recognition::Dictation),
            Some(&crate::application::SpeechModel::Qwen17)
        );
        assert_eq!(local_snap.local_polish, crate::application::Polish::Balanced);

        let cloud_snap = imported
            .saved_choices
            .get(&crate::application::ExecutionMode::Cloud)
            .expect("cloud snapshot migrated");
        assert_eq!(
            cloud_snap
                .online_asr
                .get(&Recognition::Dictation)
                .map(String::as_str),
            Some("fun-asr-realtime-2026-02-28")
        );
        assert_eq!(
            cloud_snap
                .routes
                .get(crate::services::DICTATION_POLISH)
                .map(String::as_str),
            Some(crate::services::FOLLOW)
        );
        assert!(matches!(
            imported.read_context,
            crate::context::Permission::Online(ref svc) if svc.provider_id.as_deref() == Some("bailian")
        ));
    }

    #[test]
    fn migrate_custom_cue_audio_transcodes_audio_to_wav_and_keeps_original_audio() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-cue-audio-mig-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let formal_root = base_tmp.join("formal");
        let target_dir = base_tmp.join("native");
        std::fs::create_dir_all(formal_root.join("cues")).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();

        let src_audio = formal_root.join("cues").join("start.audio");
        {
            let mut writer = hound::WavWriter::create(
                &src_audio,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 16_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for i in 0..800 {
                let sample = ((i as f32 * 0.1).sin() * 8000.0) as i16;
                writer.write_sample(sample).unwrap();
            }
            writer.finalize().unwrap();
        }

        let mut tones = ["custom".into(), "beep-down".into()];
        let report = migrate_custom_cue_audio(&formal_root, &target_dir, &mut tones);
        assert_eq!(report.converted, 1);
        assert!(report.fallbacks.is_empty());
        assert_eq!(tones[0], "custom");
        let dst_wav = target_dir.join("cues").join("start.wav");
        assert!(dst_wav.is_file(), "应已转码生成 start.wav");
        assert!(src_audio.is_file(), "原 start.audio 必须保留以支持回退 WebView");
        let reader = hound::WavReader::open(&dst_wav).unwrap();
        assert!(reader.len() > 0);

        // 二次迁移幂等（已有 .wav 时不覆盖）
        assert_eq!(
            migrate_custom_cue_audio(&formal_root, &target_dir, &mut tones).converted,
            0
        );

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn migrate_custom_cue_audio_allows_over_2mb_and_falls_back_on_transcode_failure() {
        let base_tmp = std::env::temp_dir().join(format!(
            "sayit-cue-audio-large-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let formal_root = base_tmp.join("formal");
        let target_dir = base_tmp.join("native");
        std::fs::create_dir_all(formal_root.join("cues")).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();

        // 1. 超过 2 MiB 但小于 20 MiB、时长 < 60s 的高采样立体声 WAV（48kHz * 2ch * 16bit * 12s ≈ 2.3 MB）应成功迁移
        let src_start = formal_root.join("cues").join("start.audio");
        {
            let mut writer = hound::WavWriter::create(
                &src_start,
                hound::WavSpec {
                    channels: 2,
                    sample_rate: 48_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .unwrap();
            for i in 0..(48_000 * 12) {
                let sample = ((i as f32 * 0.05).sin() * 6000.0) as i16;
                writer.write_sample(sample).unwrap();
                writer.write_sample(sample).unwrap();
            }
            writer.finalize().unwrap();
        }
        assert!(std::fs::metadata(&src_start).unwrap().len() > 2 * 1024 * 1024);

        // 2. 无法解码的损坏文件：回退到默认提示音，生成用户提示，且原文件必须保留
        let src_end = formal_root.join("cues").join("end.audio");
        std::fs::write(&src_end, b"not-a-valid-audio-stream").unwrap();

        let mut tones = ["custom".into(), "custom".into()];
        let report = migrate_custom_cue_audio(&formal_root, &target_dir, &mut tones);
        assert_eq!(report.converted, 1);
        assert_eq!(tones[0], "custom");
        assert_eq!(tones[1], crate::application::CueSettings::default().tones[1]);
        assert!(target_dir.join("cues").join("start.wav").is_file());
        assert!(!target_dir.join("cues").join("end.wav").exists());
        assert!(src_start.is_file());
        assert!(src_end.is_file(), "转码失败的原提示音文件必须保留");
        let notice = report.user_notice().expect("转码失败应生成用户提示");
        assert!(notice.contains("结束提示音"));
        assert!(notice.contains("默认提示音"));

        let _ = std::fs::remove_dir_all(&base_tmp);
    }

    #[test]
    fn migrates_extra_local_polish_model_packs_profile_plugin_routes_and_custom_obs_port() {
        use crate::application::ExecutionMode;
        use crate::engine::cloud::wire::{Extension, ExtensionLlmModel, ExtensionModel};
        use crate::services::DICTATION_POLISH;

        let state = serde_json::json!({
            "providers": {
                "defaults": {
                    "llm": "pack-polish-profile",
                    "asr": "demo-plugin"
                },
                "profiles": [
                    {
                        "id": "pack-polish-profile",
                        "kind": "model-pack:third.qwen-polish",
                        "capabilities": ["polish"],
                        "enabled": true
                    },
                    {
                        "id": "demo-plugin",
                        "kind": "plugin:official.demo",
                        "enabled": true,
                        "config": { "model": "demo-llm-v1" }
                    }
                ]
            },
            "obs_overlay": {
                "port": 58888,
                "obsPort": 4466
            },
            "dictation": {
                "profiles": [
                    {
                        "id": "prof-plugin",
                        "name": "插件方案",
                        "asrModel": "plugin:official.demo:demo-asr-rt",
                        "smartLlmProviderId": "demo-plugin",
                        "smartLlmModel": "demo-llm-v1"
                    },
                    {
                        "id": "prof-pack",
                        "name": "本地模型包方案",
                        "smartLlmProviderId": "pack-polish-profile",
                        "smartLlmModel": "third.qwen-polish"
                    }
                ]
            },
            "app_settings": {
                "executionModePrefs": {
                    "mode": "custom",
                    "local": {
                        "smartLlmProviderId": "model-pack:third.qwen-polish",
                        "subtitleOptimizeProviderId": "pack-polish-profile",
                        "assistantAskProviderId": "pack-polish-profile",
                        "translationEngine": "llm",
                        "translationLlmProviderId": "pack-polish-profile"
                    },
                    "cloud": {
                        "smartLlmProviderId": "pack-polish-profile",
                        "smartLlmModel": "third.qwen-polish"
                    }
                },
                "dictationPrefs": {
                    "smartLlmProviderId": "pack-polish-profile",
                    "smartLlmModel": "third.qwen-polish"
                },
                "transcriptionPrefs": {
                    "aiOptimizeProviderId": "model-pack:third.qwen-polish",
                    "aiOptimizeModel": "third.qwen-polish"
                },
                "translationPrefs": {
                    "engine": "llm",
                    "llmProviderId": "pack-polish-profile",
                    "llmModel": "third.qwen-polish"
                },
                "assistantPrefs": {
                    "translateSpeech": { "llmProviderId": "default", "llmModel": "" },
                    "editSelection": { "llmProviderId": "pack-polish-profile", "llmModel": "third.qwen-polish" },
                    "ask": { "llmProviderId": "model-pack:third.qwen-polish", "llmModel": "" }
                }
            }
        });

        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        copy_default_llm(&mut imported, &state);

        // 1. 自定义 OBS 端口迁移
        assert_eq!(imported.broadcast.overlay_port, Some(58888));

        // 2. 第三方本地整理模型包迁移到 extra_local_polish 且绝不错写成 provider:...
        assert_eq!(
            imported.selection.extra_local_polish_for(DICTATION_POLISH),
            Some("third.qwen-polish")
        );
        assert_eq!(
            imported
                .selection
                .extra_local_polish_for(crate::engine::Task::Optimize.usage()),
            Some("third.qwen-polish")
        );
        assert_eq!(
            imported.selection.extra_local_polish_for("字幕翻译"),
            Some("third.qwen-polish")
        );
        assert!(!imported.selection.shared_translation);
        assert_eq!(
            imported.selection.extra_local_polish_for("翻译输入"),
            Some("third.qwen-polish")
        );
        assert_eq!(
            imported.selection.extra_local_polish_for("选区编辑"),
            Some("third.qwen-polish")
        );
        assert_eq!(
            imported.selection.extra_local_polish_for("智能助手"),
            Some("third.qwen-polish")
        );
        assert!(!imported.selection.routes.values().any(|v| v.contains("pack-polish-profile")));
        assert!(!imported.selection.routes.values().any(|v| v.contains("model-pack:")));

        // 执行模式快照：local 保留 extra_local_polish，cloud 不误写成 provider:...
        let local_snap = imported.saved_choices.get(&ExecutionMode::Local).unwrap();
        assert_eq!(
            local_snap.extra_local_polish_for(DICTATION_POLISH),
            Some("third.qwen-polish")
        );
        assert_eq!(
            local_snap.extra_local_polish_for(crate::engine::Task::Optimize.usage()),
            Some("third.qwen-polish")
        );
        assert_eq!(
            local_snap.extra_local_polish_for("字幕翻译"),
            Some("third.qwen-polish")
        );
        if let Some(cloud_snap) = imported.saved_choices.get(&ExecutionMode::Cloud) {
            assert!(!cloud_snap.routes.contains_key(DICTATION_POLISH));
            assert!(cloud_snap.extra_local_polish.is_empty());
        }

        // 3. 听写方案：第三方本地模型包直接迁移，插件 ASR/LLM 在插件未扫描前暂留空并进入 PendingPluginRoutes
        let prof_pack = imported.profiles.iter().find(|p| p.id == "prof-pack").unwrap();
        assert_eq!(prof_pack.llm_route.as_deref(), Some("third.qwen-polish"));
        let prof_plugin = imported.profiles.iter().find(|p| p.id == "prof-plugin").unwrap();
        assert!(prof_plugin.asr_model.is_none());
        assert!(prof_plugin.llm_route.is_none());

        // 非首次迁移（已有原生配置）时不收集听写方案延迟补绑，避免覆盖用户改回跟随全局的选择
        let non_first_pending = collect_pending_plugin_routes(&state, &imported, false);
        assert!(non_first_pending.profile_asr.is_empty());
        assert!(non_first_pending.profile_llm.is_empty());

        let mut pending = collect_pending_plugin_routes(&state, &imported, true);
        assert_eq!(
            pending.profile_asr.get("prof-plugin"),
            Some(&(Some("official.demo".into()), "demo-asr-rt".into()))
        );
        assert_eq!(
            pending.profile_llm.get("prof-plugin"),
            Some(&("official.demo".into(), "demo-llm-v1".into()))
        );

        // 插件扫描就绪后，延迟补绑带 digest 的完整路由
        imported.extensions.push(Extension {
            id: "official.demo".into(),
            digest: "deadbeef1234".into(),
            display_name: "Demo".into(),
            provider: "demo-provider".into(),
            models: vec![ExtensionModel {
                id: "demo-asr-rt".into(),
                label: "Demo ASR".into(),
                category: "realtime".into(),
                supports_alignment_timestamps: false,
                scenes: vec!["dictationRealtime".into()],
            }],
            llm_models: vec![ExtensionLlmModel {
                id: "demo-llm-v1".into(),
                label: "Demo LLM".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(apply_pending_plugin_routes_inner(&mut imported, &mut pending, &[]));
        assert!(pending.profile_asr.is_empty());
        assert!(pending.profile_llm.is_empty());
        let prof_plugin = imported.profiles.iter().find(|p| p.id == "prof-plugin").unwrap();
        assert_eq!(
            prof_plugin.asr_model.as_deref(),
            Some("plugin:official.demo:deadbeef1234:demo-asr-rt")
        );
        assert_eq!(
            prof_plugin.llm_route.as_deref(),
            Some("plugin:official.demo:deadbeef1234:demo-llm-v1")
        );
    }

    #[test]
    fn upgrade_notice_only_arms_for_first_completed_webview_to_native_migration() {
        assert_eq!(UPGRADE_NOTICE_KEY, "native_upgrade_notice_pending_v1");
        assert!(should_arm_upgrade_notice(false, false, true, true, false));
        // beta-isolated 隔离测试版不弹正式版升级提示
        assert!(!should_arm_upgrade_notice(true, false, true, true, false));
        // 全新安装（无旧正式版状态）不弹
        assert!(!should_arm_upgrade_notice(false, false, false, true, false));
        // 已有原生偏好不弹
        assert!(!should_arm_upgrade_notice(false, true, true, false, false));
        assert!(!should_arm_upgrade_notice(false, true, true, true, false));
        // 已有早期原生迁移标记不弹
        assert!(!should_arm_upgrade_notice(false, false, true, false, false));
        // 旧版未完成首次设置引导（仍需引导）不弹
        assert!(!should_arm_upgrade_notice(false, false, true, true, true));
    }

    #[test]
    fn legacy_schema_version_normalizes_keep_alive_zero_and_60s_to_ten_minutes_without_affecting_v11() {
        use crate::application::MicHold;

        let migrate = |mut state: Value| -> MicHold {
            normalize_legacy_formal_state(&mut state);
            let fresh = crate::settings::fresh_install_preferences(true);
            let fresh_val = serde_json::to_value(&fresh).unwrap();
            let mut target = fresh_val.clone();
            apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
            serde_json::from_value::<Preferences>(target)
                .unwrap()
                .mic_hold
        };

        // 1. schemaVersion < 11（含缺失 schemaVersion）时，旧值 0 与 60000 归一化为 TenMinutes
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "schemaVersion": 10,
                    "dictationPrefs": { "keepAliveMs": 0 }
                }
            })),
            MicHold::TenMinutes
        );
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "schemaVersion": 10,
                    "dictationPrefs": { "keepAliveMs": 60_000 }
                }
            })),
            MicHold::TenMinutes
        );
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "dictationPrefs": { "keepAliveMs": 0 }
                }
            })),
            MicHold::TenMinutes
        );

        // 2. schemaVersion < 11 的自定义时长与常开模式保持不变
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "schemaVersion": 10,
                    "dictationPrefs": { "keepAliveMs": 300_000 }
                }
            })),
            MicHold::FiveMinutes
        );
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "schemaVersion": 10,
                    "dictationPrefs": { "micAlwaysOn": true, "keepAliveMs": 0 }
                }
            })),
            MicHold::Always
        );

        // 3. 已升至 schemaVersion >= 11 后用户主动选择的「关闭」(0) 与「1 分钟」(60000) 不受影响
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "schemaVersion": 11,
                    "dictationPrefs": { "keepAliveMs": 0 }
                }
            })),
            MicHold::Off
        );
        assert_eq!(
            migrate(serde_json::json!({
                "app_settings": {
                    "schemaVersion": 11,
                    "dictationPrefs": { "keepAliveMs": 60_000 }
                }
            })),
            MicHold::Minute
        );
    }

    #[test]
    fn builtin_local_polish_never_migrates_to_extra_local_polish_while_third_party_polish_pack_does() {
        use crate::application::{ExecutionMode, Polish};
        use crate::services::DICTATION_POLISH;

        let build_state = |mode: &str, asr_model: &str, default_llm_id: &str, smart_pid: &str| {
            serde_json::json!({
                "providers": {
                    "defaults": {
                        "llm": default_llm_id
                    },
                    "profiles": [
                        {
                            "id": "local-polish-4b",
                            "kind": "model-pack:official.llama-polish-4b",
                            "capabilities": ["polish"],
                            "enabled": true
                        },
                        {
                            "id": "local-qwen3-asr-1.7b",
                            "kind": "model-pack:official.transcribe-qwen3-asr-1.7b",
                            "capabilities": ["asr"],
                            "enabled": true
                        },
                        {
                            "id": "local-ppocr",
                            "kind": "model-pack:official.ppocr-v6-tiny",
                            "capabilities": ["ocr"],
                            "enabled": true
                        },
                        {
                            "id": "third-asr-profile",
                            "kind": "model-pack:third.whisper-asr",
                            "capabilities": ["asr"],
                            "enabled": true
                        },
                        {
                            "id": "third-polish-profile",
                            "kind": "model-pack:third.qwen-polish",
                            "capabilities": ["polish"],
                            "enabled": true
                        }
                    ]
                },
                "app_settings": {
                    "executionModePrefs": {
                        "mode": mode,
                        "local": {
                            "defaultLlmProviderId": default_llm_id,
                            "smartLlmProviderId": smart_pid,
                            "subtitleOptimizeProviderId": "default",
                            "assistantEditProviderId": "default",
                            "assistantAskProviderId": "default",
                            "translationEngine": "llm",
                            "translationLlmProviderId": "default"
                        }
                    },
                    "dictationPrefs": {
                        "asrModel": asr_model,
                        "smartProcessingEnabled": true,
                        "smartLlmProviderId": smart_pid,
                        "smartLlmModel": ""
                    },
                    "transcriptionPrefs": {
                        "aiOptimizeProviderId": "default",
                        "aiOptimizeModel": ""
                    },
                    "translationPrefs": {
                        "engine": "llm",
                        "llmProviderId": "default",
                        "llmModel": ""
                    },
                    "assistantPrefs": {
                        "translateSpeech": { "llmProviderId": "default", "llmModel": "" },
                        "editSelection": { "llmProviderId": "default", "llmModel": "" },
                        "ask": { "llmProviderId": "default", "llmModel": "" }
                    }
                }
            })
        };

        let migrate = |state: &Value| -> Preferences {
            let fresh = crate::settings::fresh_install_preferences(true);
            let fresh_val = serde_json::to_value(&fresh).unwrap();
            let mut target = fresh_val.clone();
            apply_mapping(&mut target, &fresh_val, &fresh_val, state);
            let mut imported: Preferences = serde_json::from_value(target).unwrap();
            copy_default_llm(&mut imported, state);
            imported
        };

        // 1. 本地模式默认引导配置（smartLlmProviderId = local-polish-4b、defaults.llm = local-polish-4b、各功能为 default）
        let local_state = build_state(
            "local",
            "local-qwen3-asr-1.7b-sentence-q5",
            "local-polish-4b",
            "local-polish-4b",
        );
        let local_prefs = migrate(&local_state);
        assert_eq!(local_prefs.execution, ExecutionMode::Local);
        assert!(local_prefs.selection.extra_local_polish.is_empty());
        assert_eq!(local_prefs.selection.local_polish, Polish::Balanced);
        assert_eq!(
            local_prefs
                .selection
                .assistant_models
                .get(crate::engine::Task::Optimize.usage()),
            Some(&Polish::Balanced)
        );
        assert_eq!(
            local_prefs.selection.assistant_models.get("翻译输入"),
            Some(&Polish::Balanced)
        );
        assert_eq!(
            local_prefs.selection.assistant_models.get("选区编辑"),
            Some(&Polish::Balanced)
        );
        assert_eq!(
            local_prefs.selection.assistant_models.get("智能助手"),
            Some(&Polish::Balanced)
        );
        assert_eq!(local_prefs.selection.caption_model, Some(Polish::Balanced));
        let local_snap = local_prefs.saved_choices.get(&ExecutionMode::Local).unwrap();
        assert!(local_snap.extra_local_polish.is_empty());
        assert_eq!(local_snap.local_polish, Polish::Balanced);
        assert_eq!(
            local_snap
                .assistant_models
                .get(crate::engine::Task::Optimize.usage()),
            Some(&Polish::Balanced)
        );
        assert_eq!(local_snap.caption_model, Some(Polish::Balanced));

        // 2. 混合模式默认引导配置（在线 ASR + 本地自带 4B 润色）
        let hybrid_state = build_state(
            "custom",
            "fun-asr-realtime",
            "local-polish-4b",
            "local-polish-4b",
        );
        let hybrid_prefs = migrate(&hybrid_state);
        assert_eq!(hybrid_prefs.execution, ExecutionMode::Custom);
        assert!(hybrid_prefs.selection.extra_local_polish.is_empty());
        assert_eq!(hybrid_prefs.selection.local_polish, Polish::Balanced);
        assert_eq!(
            hybrid_prefs
                .selection
                .assistant_models
                .get(crate::engine::Task::Optimize.usage()),
            Some(&Polish::Balanced)
        );
        assert_eq!(
            hybrid_prefs.selection.assistant_models.get("翻译输入"),
            Some(&Polish::Balanced)
        );
        assert_eq!(
            hybrid_prefs.selection.assistant_models.get("选区编辑"),
            Some(&Polish::Balanced)
        );
        assert_eq!(
            hybrid_prefs.selection.assistant_models.get("智能助手"),
            Some(&Polish::Balanced)
        );
        assert_eq!(hybrid_prefs.selection.caption_model, Some(Polish::Balanced));

        // 自带 ASR/OCR 包与第三方 ASR 包绝不进入 extra_local_polish
        assert_eq!(
            resolve_extra_local_polish_pack_id(&hybrid_state, "local-polish-4b", ""),
            None
        );
        assert_eq!(
            resolve_extra_local_polish_pack_id(
                &hybrid_state,
                "model-pack:official.llama-polish-4b",
                ""
            ),
            None
        );
        assert_eq!(
            resolve_extra_local_polish_pack_id(&hybrid_state, "local-qwen3-asr-1.7b", ""),
            None
        );
        assert_eq!(
            resolve_extra_local_polish_pack_id(&hybrid_state, "local-ppocr", ""),
            None
        );
        assert_eq!(
            resolve_extra_local_polish_pack_id(&hybrid_state, "third-asr-profile", ""),
            None
        );

        // 3. 第三方具备整理能力的模型包对照：正常写入 extra_local_polish
        let third_party_state = build_state(
            "custom",
            "fun-asr-realtime",
            "third-polish-profile",
            "third-polish-profile",
        );
        let third_party_prefs = migrate(&third_party_state);
        assert_eq!(
            third_party_prefs.selection.extra_local_polish_for(DICTATION_POLISH),
            Some("third.qwen-polish")
        );
        assert_eq!(
            third_party_prefs
                .selection
                .extra_local_polish_for(crate::engine::Task::Optimize.usage()),
            Some("third.qwen-polish")
        );
        assert_eq!(
            third_party_prefs.selection.extra_local_polish_for("字幕翻译"),
            Some("third.qwen-polish")
        );
        assert_eq!(
            third_party_prefs.selection.extra_local_polish_for("翻译输入"),
            Some("third.qwen-polish")
        );
        assert_eq!(
            third_party_prefs.selection.extra_local_polish_for("选区编辑"),
            Some("third.qwen-polish")
        );
        assert_eq!(
            third_party_prefs.selection.extra_local_polish_for("智能助手"),
            Some("third.qwen-polish")
        );
    }

    #[test]
    fn resolve_local_polish_ignores_stale_model_when_pid_is_default_or_explicit_and_v20_backfill_skips_removed_items() {
        use crate::application::Polish;
        use crate::services::{DICTATION_POLISH, FOLLOW};

        let state = serde_json::json!({
            "providers": {
                "defaults": {
                    "llm": "llm-deepseek"
                },
                "profiles": [
                    {
                        "id": "llm-deepseek",
                        "kind": "llm:deepseek",
                        "enabled": true,
                        "config": { "model": "deepseek-chat" }
                    },
                    {
                        "id": "third-polish-profile",
                        "kind": "model-pack:third.qwen-polish",
                        "capabilities": ["polish"],
                        "enabled": true
                    },
                    {
                        "id": "local-polish-4b",
                        "kind": "model-pack:official.llama-polish-4b",
                        "capabilities": ["polish"],
                        "enabled": true
                    }
                ]
            },
            "obs_overlay": {
                "port": 58999
            },
            "app_settings": {
                "executionModePrefs": { "mode": "custom" },
                "dictationPrefs": {
                    "smartLlmProviderId": "default",
                    "smartLlmModel": "third.qwen-polish"
                },
                "transcriptionPrefs": {
                    "aiOptimizeProviderId": "llm-deepseek",
                    "aiOptimizeModel": "third.qwen-polish"
                },
                "assistantPrefs": {
                    "ask": {
                        "llmProviderId": "default",
                        "llmModel": "local-polish-4b"
                    }
                }
            }
        });

        // 重要 3：pid 为 default 或明确供应商时直接按供应商得出结论，不再用残留 model 去猜
        assert_eq!(
            resolve_extra_local_polish_pack_id(&state, "default", "third.qwen-polish"),
            None
        );
        assert_eq!(
            resolve_extra_local_polish_pack_id(&state, "llm-deepseek", "third.qwen-polish"),
            None
        );
        assert_eq!(
            resolve_builtin_local_polish(&state, "default", "local-polish-4b"),
            None
        );
        assert_eq!(
            resolve_builtin_local_polish(&state, "llm-deepseek", "local-polish-4b"),
            None
        );
        // 仅 pid 为空时才看 model
        assert_eq!(
            resolve_extra_local_polish_pack_id(&state, "", "third.qwen-polish"),
            Some("third.qwen-polish".into())
        );
        assert_eq!(
            resolve_builtin_local_polish(&state, "", "local-polish-9b"),
            Some(Polish::Large)
        );
        assert_eq!(
            resolve_extra_local_polish_pack_id(&state, "", "local-polish-9b"),
            None
        );

        // 端到端校验：default 跟随云端默认 LLM 时进入 FOLLOW，不被残留 model 误写进 extra_local_polish
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert!(imported.selection.extra_local_polish.is_empty());
        assert_eq!(
            imported.selection.routes.get(DICTATION_POLISH).map(String::as_str),
            Some(FOLLOW)
        );
        assert_eq!(
            imported.selection.routes.get("智能助手").map(String::as_str),
            Some(FOLLOW)
        );

        // 重要 2：copy_v20_backfill 不再补迁 OBS 端口或第三方本地整理包
        let backfill_state = serde_json::json!({
            "providers": {
                "profiles": [
                    {
                        "id": "third-polish-profile",
                        "kind": "model-pack:third.qwen-polish",
                        "capabilities": ["polish"],
                        "enabled": true
                    }
                ]
            },
            "obs_overlay": { "port": 58999 },
            "app_settings": {
                "executionModePrefs": { "mode": "custom" },
                "dictationPrefs": {
                    "smartLlmProviderId": "third-polish-profile",
                    "smartLlmModel": ""
                }
            }
        });
        let mut backfill_target = fresh_val.clone();
        copy_v20_backfill(&mut backfill_target, &fresh_val, &fresh_val, &backfill_state);
        let backfilled: Preferences = serde_json::from_value(backfill_target).unwrap();
        assert!(backfilled.selection.extra_local_polish.is_empty());
        assert_eq!(backfilled.broadcast.overlay_port, None);
    }

    #[test]
    fn migrated_assistant_vision_grants_only_active_model_when_old_enabled() {
        use crate::application::{ExecutionMode, Service};
        use crate::engine::Task;

        let svc_v1 = Service {
            id: "provider:llm-openai:gpt-4o".into(),
            provider_id: Some("llm-openai".into()),
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: "gpt-4o".into(),
            ..Default::default()
        };
        let svc_v2 = Service {
            id: "provider:llm-anthropic:claude-sonnet-4".into(),
            provider_id: Some("llm-anthropic".into()),
            endpoint: "https://api.anthropic.com/v1/messages".into(),
            model: "claude-sonnet-4".into(),
            ..Default::default()
        };
        let svc_custom = Service {
            id: "provider:llm-custom-vis:gpt-4o-mini".into(),
            provider_id: Some("llm-custom-vis".into()),
            endpoint: "https://custom.example.invalid/v1/chat/completions".into(),
            model: "gpt-4o-mini".into(),
            ..Default::default()
        };

        let make_imported = || {
            let mut p = Preferences {
                execution: ExecutionMode::Custom,
                services: vec![svc_v1.clone(), svc_v2.clone()],
                ..Default::default()
            };
            p.selection
                .routes
                .insert(Task::Ask.usage().into(), svc_v1.id.clone());
            p
        };

        // 1. 单独指定（内置视觉模型）与跟随默认两种正常情况：仅授权实际选用的视觉模型，看屏保持开启
        let explicit_state = serde_json::json!({
            "providers": {
                "defaults": { "llm": "llm-anthropic" },
                "profiles": [
                    {
                        "id": "llm-openai",
                        "kind": "llm:openai",
                        "enabled": true,
                        "config": { "model": "gpt-4o" }
                    },
                    {
                        "id": "llm-anthropic",
                        "kind": "llm:anthropic",
                        "enabled": true,
                        "config": { "model": "claude-sonnet-4" }
                    }
                ]
            },
            "app_settings": {
                "assistantPrefs": {
                    "screenVisionEnabled": true,
                    "ask": { "llmProviderId": "llm-openai", "llmModel": "gpt-4o" }
                }
            }
        });
        let mut p1 = make_imported();
        assert!(grant_migrated_assistant_vision(&mut p1, &explicit_state, true));
        p1.sync_vision_enabled_state();
        assert!(p1.assistant.screen_vision_enabled);
        assert!(p1.active_ask_vision_authorized());
        assert!(p1.has_vision_consent_for(&svc_v1));
        assert!(!p1.has_vision_consent_for(&svc_v2));

        let follow_default_state = serde_json::json!({
            "providers": {
                "defaults": { "llm": "llm-openai" },
                "profiles": [
                    {
                        "id": "llm-openai",
                        "kind": "llm:openai",
                        "enabled": true,
                        "config": { "model": "gpt-4o" }
                    }
                ]
            },
            "app_settings": {
                "assistantPrefs": {
                    "screenVisionEnabled": true,
                    "ask": { "llmProviderId": "default", "llmModel": "" }
                }
            }
        });
        let mut p_follow = Preferences {
            execution: ExecutionMode::Custom,
            services: vec![svc_v1.clone(), svc_v2.clone()],
            ..Default::default()
        };
        p_follow
            .selection
            .routes
            .insert(crate::services::DEFAULT_MODEL.into(), svc_v1.id.clone());
        p_follow
            .selection
            .routes
            .insert(Task::Ask.usage().into(), crate::services::FOLLOW.into());
        assert!(grant_migrated_assistant_vision(&mut p_follow, &follow_default_state, true));
        p_follow.sync_vision_enabled_state();
        assert!(p_follow.assistant.screen_vision_enabled);
        assert!(p_follow.has_vision_consent_for(&svc_v1));
        assert!(!p_follow.has_vision_consent_for(&svc_v2));

        // 1b. 单独指定自定义供应商（llmModel 留空回退 profile.config.model）也正常授予
        let custom_state = serde_json::json!({
            "providers": {
                "defaults": { "llm": "llm-anthropic" },
                "profiles": [
                    {
                        "id": "llm-custom-vis",
                        "kind": "llm:custom",
                        "enabled": true,
                        "config": {
                            "endpoint": "https://custom.example.invalid/v1",
                            "model": "gpt-4o-mini"
                        }
                    }
                ]
            },
            "app_settings": {
                "assistantPrefs": {
                    "screenVisionEnabled": true,
                    "ask": { "llmProviderId": "llm-custom-vis", "llmModel": "" }
                }
            }
        });
        let mut p_custom = Preferences {
            execution: ExecutionMode::Custom,
            services: vec![svc_custom.clone(), svc_v2.clone()],
            ..Default::default()
        };
        p_custom
            .selection
            .routes
            .insert(Task::Ask.usage().into(), svc_custom.id.clone());
        assert!(grant_migrated_assistant_vision(&mut p_custom, &custom_state, true));
        p_custom.sync_vision_enabled_state();
        assert!(p_custom.assistant.screen_vision_enabled);
        assert!(p_custom.has_vision_consent_for(&svc_custom));
        assert!(!p_custom.has_vision_consent_for(&svc_v2));

        // 2. 非首次 WebView->Native 迁移不补授权限
        let mut p_repeat = make_imported();
        assert!(!grant_migrated_assistant_vision(&mut p_repeat, &explicit_state, false));
        p_repeat.sync_vision_enabled_state();
        assert!(!p_repeat.assistant.screen_vision_enabled);

        // 3. 旧版关闭看屏、未配置、指向已删除供应商或缺失模型名：一律不授权，收敛后保持关闭
        for state in [
            serde_json::json!({
                "providers": explicit_state["providers"],
                "app_settings": { "assistantPrefs": { "screenVisionEnabled": false, "ask": { "llmProviderId": "llm-openai", "llmModel": "gpt-4o" } } }
            }),
            serde_json::json!({
                "providers": explicit_state["providers"],
                "app_settings": { "assistantPrefs": {} }
            }),
            serde_json::json!({
                "providers": explicit_state["providers"],
                "app_settings": { "assistantPrefs": { "screenVisionEnabled": true, "ask": { "llmProviderId": "deleted-provider", "llmModel": "gpt-4o" } } }
            }),
            serde_json::json!({
                "providers": {
                    "defaults": { "llm": "llm-openai" },
                    "profiles": [{ "id": "llm-openai", "kind": "llm:openai", "enabled": true, "config": {} }]
                },
                "app_settings": { "assistantPrefs": { "screenVisionEnabled": true, "ask": { "llmProviderId": "llm-openai", "llmModel": "" } } }
            }),
        ] {
            let mut p = make_imported();
            assert!(!grant_migrated_assistant_vision(&mut p, &state, true));
            p.sync_vision_enabled_state();
            assert!(!p.assistant.screen_vision_enabled);
            assert!(!p.active_ask_vision_authorized());
        }
    }

    #[test]
    fn migrated_plugin_ask_does_not_grant_vision_to_default_builtin_model() {
        use crate::application::{ExecutionMode, Service};
        use crate::services::DEFAULT_MODEL;

        let default_gpt4o = Service {
            id: "provider:llm-openai:gpt-4o".into(),
            provider_id: Some("llm-openai".into()),
            endpoint: "https://api.openai.com/v1/chat/completions".into(),
            model: "gpt-4o".into(),
            ..Default::default()
        };
        let state = serde_json::json!({
            "providers": {
                "defaults": { "llm": "llm-openai" },
                "profiles": [
                    {
                        "id": "llm-openai",
                        "kind": "llm:openai",
                        "enabled": true,
                        "config": { "model": "gpt-4o" }
                    },
                    {
                        "id": "vision-plugin-profile",
                        "kind": "plugin:demo.vision",
                        "enabled": true,
                        "config": { "model": "demo-vl-1" }
                    }
                ]
            },
            "app_settings": {
                "assistantPrefs": {
                    "screenVisionEnabled": true,
                    "ask": {
                        "llmProviderId": "vision-plugin-profile",
                        "llmModel": "demo-vl-1"
                    }
                }
            }
        });

        // 即使在 Cloud 模式下 service(Task::Ask) 回退到内置视觉默认模型 gpt-4o，也绝不授予授权，看屏关闭。
        let mut imported = Preferences {
            execution: ExecutionMode::Cloud,
            services: vec![default_gpt4o.clone()],
            ..Default::default()
        };
        imported
            .selection
            .routes
            .insert(DEFAULT_MODEL.into(), default_gpt4o.id.clone());
        imported.assistant.screen_vision_enabled = true;

        assert!(!grant_migrated_assistant_vision(&mut imported, &state, true));
        imported.sync_vision_enabled_state();
        assert!(!imported.assistant.screen_vision_enabled);
        assert!(imported.assistant.vision_consented_scopes.is_empty());
        assert!(!imported.has_vision_consent_for(&default_gpt4o));

        // 问答插件路由仍正常暂存到 PendingPluginRoutes。
        let pending = collect_pending_plugin_routes(&state, &imported, true);
        assert_eq!(
            pending.task_llms.get("智能助手"),
            Some(&("demo.vision".to_owned(), "demo-vl-1".to_owned()))
        );
    }
}
