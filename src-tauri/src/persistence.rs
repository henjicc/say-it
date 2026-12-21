use crate::obs_overlay::ObsOverlaySettings;
use crate::prelude::*;
use crate::providers::credential_store::{
    key_for_profile, redact_error, CredentialKey, CredentialStore, LocalCredentialStore,
};
use crate::providers::credential_vault::{remove_file_durably, write_private_file_atomically};
use crate::state::*;
use fs2::FileExt;
use std::fs::OpenOptions;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

const STATE_FILE_NAME: &str = "say-it-state.json";
const LEGACY_APP_IDENTIFIERS: &[&str] = &["com.vibecode.sayit"];
const CURRENT_STATE_SCHEMA_VERSION: u32 = 6;
const FOUR_CLICK_DEFAULT_SCHEMA_VERSION: u32 = 2;
const CREDENTIAL_MIGRATION_SCHEMA_VERSION: u32 = 4;
const INDEPENDENT_RAPID_CLICK_SCHEMA_VERSION: u32 = 5;
const ORB_NONLINEAR_SIZE_SCHEMA_VERSION: u32 = 6;
static CREDENTIAL_MIGRATION_PROCESS_LOCK: Mutex<()> = Mutex::new(());

struct CredentialMigrationLock {
    file: fs::File,
    _process_guard: MutexGuard<'static, ()>,
}

impl Drop for CredentialMigrationLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

fn lock_credential_migration(file: &Path) -> Result<CredentialMigrationLock, String> {
    let process_guard = CREDENTIAL_MIGRATION_PROCESS_LOCK
        .lock()
        .map_err(|_| "凭据迁移进程内锁已损坏".to_string())?;
    let lock_path = file.with_extension("json.credentials-migration.lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock_file = options
        .open(&lock_path)
        .map_err(|error| format!("打开凭据迁移跨进程锁失败：{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("收紧凭据迁移锁权限失败：{error}"))?;
    }
    lock_file
        .lock_exclusive()
        .map_err(|error| format!("获取凭据迁移跨进程锁失败：{error}"))?;
    Ok(CredentialMigrationLock {
        file: lock_file,
        _process_guard: process_guard,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PersistedData {
    #[serde(default = "default_schema_version")]
    pub(crate) schema_version: u32,
    #[serde(default)]
    pub(crate) app_settings: crate::application::settings::AppSettings,
    #[serde(default)]
    pub(crate) providers: ProviderSettings,
    #[serde(default)]
    pub(crate) dictation: DictationSettings,
    #[serde(default)]
    pub(crate) subtitle_shortcut: SubtitleShortcutSettings,
    #[serde(default)]
    pub(crate) assistant_shortcuts: crate::application::assistant::AssistantShortcutSettings,
    /// 旧版单独保存的字幕翻译模型，只在加载时读出并交给设置 v10 迁移，不再写回。
    #[serde(default, skip_serializing)]
    pub(crate) subtitle_translation_model: Option<String>,
    #[serde(default)]
    pub(crate) startup: StartupSettings,
    #[serde(default)]
    pub(crate) obs_overlay: ObsOverlaySettings,
    #[serde(default)]
    pub(crate) floating_orb: FloatingOrbSettings,
    #[serde(default)]
    pub(crate) mouse_gesture: MouseGestureSettings,
    #[serde(default)]
    pub(crate) ime: ImeSettings,
    #[serde(default)]
    pub(crate) meeting_bar_position: Option<crate::state::FloatingOrbPosition>,
    /// 加载旧版（< v6）配置时标记原始 JSON 是否显式包含 `floating_orb.sizePercent`，
    /// 避免缺省字段填入新默认值后被误当作旧刻度迁移。
    #[serde(skip)]
    has_legacy_orb_size: bool,
}

#[derive(Deserialize)]
struct LegacyOrbSizeProbe {
    #[serde(default)]
    floating_orb: Option<LegacyOrbSizeFieldProbe>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyOrbSizeFieldProbe {
    size_percent: Option<u16>,
}

fn parse_persisted_data(text: &str) -> Result<PersistedData, serde_json::Error> {
    let mut data: PersistedData = serde_json::from_str(text)?;
    if data.schema_version < ORB_NONLINEAR_SIZE_SCHEMA_VERSION {
        data.has_legacy_orb_size = serde_json::from_str::<LegacyOrbSizeProbe>(text)
            .ok()
            .and_then(|probe| probe.floating_orb)
            .and_then(|orb| orb.size_percent)
            .is_some();
    }
    Ok(data)
}

/// 序列化配置供落盘；当以 `< v6` 版本写回（例如凭据迁移落盘 v4 或修复 v4/v5 备份）
/// 且原始配置原本不含 `floating_orb.sizePercent` 时省略该字段，避免下次启动把
/// 反序列化填入的新默认值误判为旧刻度再迁移。
fn serialize_persisted_data(data: &PersistedData) -> Result<Vec<u8>, String> {
    if data.schema_version < ORB_NONLINEAR_SIZE_SCHEMA_VERSION && !data.has_legacy_orb_size {
        let mut value = serde_json::to_value(data).map_err(|error| error.to_string())?;
        if let Some(orb) = value
            .get_mut("floating_orb")
            .and_then(serde_json::Value::as_object_mut)
        {
            orb.remove("sizePercent");
        }
        return serde_json::to_vec_pretty(&value).map_err(|error| error.to_string());
    }
    serde_json::to_vec_pretty(data).map_err(|error| error.to_string())
}

fn default_schema_version() -> u32 {
    1
}

pub(crate) fn state_file_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::application::data_root::data_file(app, STATE_FILE_NAME)
}

fn legacy_state_file_paths(app: &tauri::AppHandle) -> Result<Vec<PathBuf>, String> {
    let current_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let parent = current_dir
        .parent()
        .ok_or_else(|| "无法定位应用数据目录父级".to_string())?;
    Ok(LEGACY_APP_IDENTIFIERS
        .iter()
        .map(|identifier| parent.join(identifier).join(STATE_FILE_NAME))
        .collect())
}

pub(crate) fn save_persisted_state(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
) -> Result<(), String> {
    save_persisted_state_with_app_settings(app, state, None)
}

/// 串行化所有配置快照与磁盘原子替换，消除多线程并发保存时的 Lost Update 与 Windows `.bak` 共享冲突。
static PERSISTENCE_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn save_persisted_state_with_app_settings(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    app_settings_override: Option<&crate::application::settings::AppSettings>,
) -> Result<(), String> {
    save_persisted_state_with_overrides(app, state, app_settings_override, None)
}

pub(crate) fn save_persisted_state_with_overrides(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    app_settings_override: Option<&crate::application::settings::AppSettings>,
    providers_override: Option<&ProviderSettings>,
) -> Result<(), String> {
    let _write_guard = PERSISTENCE_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let providers = match providers_override {
        Some(providers) => providers.clone(),
        None => state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?
            .clone(),
    };
    let dictation = state
        .dictation
        .lock()
        .map_err(|_| "Dictation lock failed".to_string())?
        .clone();
    let subtitle_shortcut = state
        .subtitle_shortcut
        .lock()
        .map_err(|_| "Subtitle shortcut lock failed".to_string())?
        .clone();
    let assistant_shortcuts = state
        .assistant_shortcuts
        .lock()
        .map_err(|_| "智能助手快捷键配置锁失败".to_string())?
        .clone();
    let startup = state
        .startup
        .lock()
        .map_err(|_| "Startup lock failed".to_string())?
        .clone();
    let obs_overlay = state
        .obs_overlay_settings
        .lock()
        .map_err(|_| "OBS overlay settings lock failed".to_string())?
        .clone();
    let floating_orb = state
        .floating_orb
        .lock()
        .map_err(|_| "Floating orb settings lock failed".to_string())?
        .clone();
    let mouse_gesture = state
        .mouse_gesture
        .lock()
        .map_err(|_| "Mouse gesture settings lock failed".to_string())?
        .clone();
    let ime = state
        .ime
        .lock()
        .map_err(|_| "IME settings lock failed".to_string())?
        .clone()
        .normalized();
    let meeting_bar_position = *state
        .meeting_bar_position
        .lock()
        .map_err(|_| "Meeting bar position lock failed".to_string())?;
    let providers = normalize_settings(providers);
    ensure_no_plaintext_credentials(&providers)?;
    let data = PersistedData {
        schema_version: CURRENT_STATE_SCHEMA_VERSION,
        app_settings: match app_settings_override {
            Some(settings) => settings.clone(),
            None => state
                .app_settings
                .lock()
                .map_err(|_| "App settings lock failed".to_string())?
                .clone(),
        },
        providers,
        dictation,
        subtitle_shortcut,
        assistant_shortcuts,
        subtitle_translation_model: None,
        startup,
        obs_overlay,
        floating_orb,
        mouse_gesture,
        ime,
        meeting_bar_position,
        has_legacy_orb_size: false,
    };
    let bytes = serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?;
    let file = state_file_path(app)?;
    atomic_write_with_backup(&file, &bytes)
}

fn atomic_write_with_backup(file: &Path, bytes: &[u8]) -> Result<(), String> {
    let backup = file.with_extension("json.bak");
    if file.exists() {
        let previous = fs::read(file).map_err(|e| format!("读取原配置失败：{e}"))?;
        write_private_file_atomically(&backup, &previous)
            .map_err(|e| format!("备份原配置失败：{e}"))?;
    }
    write_private_file_atomically(file, bytes).map_err(|e| format!("提交配置文件失败：{e}"))
}

fn persisted_state_files_exist(file: &Path) -> bool {
    file.exists() || file.with_extension("json.bak").exists()
}

/// 「重置数据」需要一并删除的旧 identifier 状态文件（含 `.bak` 备份）。
///
/// `load_persisted_state` 在当前数据根没有状态文件时会回退到这些路径（兼容改包名
/// 之前的老用户），所以重置必须一并清掉它们——否则删空当前状态文件恰好制造出回退
/// 条件，重启后加载的是改包名之前的那份旧配置，而不是出厂默认。
pub(crate) fn legacy_state_files_to_reset(app: &tauri::AppHandle) -> Result<Vec<PathBuf>, String> {
    Ok(legacy_state_file_paths(app)?
        .into_iter()
        .flat_map(|path| [path.with_extension("json.bak"), path])
        .collect())
}

fn migrate_persisted_data(data: &mut PersistedData) {
    // 字幕翻译模型原来另存一份在这里；还没迁移过的字幕设置先把它放回去，交给
    // `migrate_loaded_settings` 合并进共用的翻译设置。字幕设置为空时还要等前端导入旧版
    // localStorage 设置，不能往里写，否则会挡住那次导入。
    if let (Some(model), Some(subtitles)) = (
        data.subtitle_translation_model.take(),
        data.app_settings.subtitle_prefs.as_object_mut(),
    ) {
        if !subtitles.is_empty() && !subtitles.contains_key("translationEnabled") {
            subtitles.insert("translationModel".into(), serde_json::Value::String(model));
        }
    }
    if data.schema_version < FOUR_CLICK_DEFAULT_SCHEMA_VERSION
        && data.mouse_gesture.rapid_click_count == 3
    {
        data.mouse_gesture.rapid_click_count = DEFAULT_MOUSE_RAPID_CLICK_COUNT;
    }
    if data.schema_version < FOUR_CLICK_DEFAULT_SCHEMA_VERSION {
        data.schema_version = FOUR_CLICK_DEFAULT_SCHEMA_VERSION;
    }
}

fn migrate_post_credential_persisted_data(data: &mut PersistedData) {
    // v5 起左键快速连击与晃动鼠标唤出各自独立生效且默认关闭；
    // 旧版总开关关闭时 rapid_click_enabled 曾因默认值保存为 true，迁移时一并关闭，避免升级后意外开启监听。
    if data.schema_version < INDEPENDENT_RAPID_CLICK_SCHEMA_VERSION {
        if !data.mouse_gesture.enabled {
            data.mouse_gesture.rapid_click_enabled = false;
        }
        data.schema_version = INDEPENDENT_RAPID_CLICK_SCHEMA_VERSION;
    }
    // v6 起悬浮球大小改为 15..=100 的非线性相对刻度（映射至屏幕短边 2.5%..=1/3）；
    // 旧版显式保存过的 25..=80（屏幕短边十分之一百分比）按视觉等大折算迁移一次，缺省字段保留新版默认。
    if data.schema_version < ORB_NONLINEAR_SIZE_SCHEMA_VERSION {
        if data.has_legacy_orb_size {
            data.floating_orb.size_percent =
                crate::desktop::floating_orb::migrate_legacy_orb_size_percent(
                    data.floating_orb.size_percent,
                );
        }
        data.schema_version = ORB_NONLINEAR_SIZE_SCHEMA_VERSION;
    }
}

fn migrate_provider_ids(settings: &mut ProviderSettings) {
    for profile in &mut settings.profiles {
        if profile.id == "funasr" {
            profile.id = crate::providers::BAILIAN_PROVIDER_ID.into();
        }
        if profile.kind == "alibabacloud-funasr" {
            profile.kind = "sdk:bailian".into();
        }
    }
    if settings.defaults.asr == "funasr" {
        settings.defaults.asr = crate::providers::BAILIAN_PROVIDER_ID.into();
    }
    if settings.defaults.translation == "funasr" {
        settings.defaults.translation = crate::providers::BAILIAN_PROVIDER_ID.into();
    }
    if settings.defaults.llm == "funasr" {
        settings.defaults.llm = crate::providers::GROQ_LLM_PROVIDER_ID.into();
    }
    crate::providers::deduplicate_profiles(settings);
}

fn migrate_app_provider_ids(settings: &mut crate::application::settings::AppSettings) {
    fn replace_named(value: &mut Value, key_name: &str, replacement: &str) {
        match value {
            Value::Object(object) => {
                for (key, value) in object {
                    if key == key_name && value.as_str() == Some("funasr") {
                        *value = replacement.into();
                    } else {
                        replace_named(value, key_name, replacement);
                    }
                }
            }
            Value::Array(values) => {
                for value in values {
                    replace_named(value, key_name, replacement);
                }
            }
            _ => {}
        }
    }
    replace_named(
        &mut settings.dictation_prefs,
        "smartLlmProviderId",
        crate::providers::GROQ_LLM_PROVIDER_ID,
    );
    replace_named(
        &mut settings.assistant_prefs,
        "llmProviderId",
        crate::providers::GROQ_LLM_PROVIDER_ID,
    );
}

fn ensure_no_plaintext_credentials(settings: &ProviderSettings) -> Result<(), String> {
    for profile in &settings.profiles {
        for field in crate::providers::secret_config_keys(profile) {
            if profile.config.get(&field).is_some() {
                return Err(format!(
                    "拒绝持久化供应商 {} 的明文凭据字段 {}",
                    profile.id, field
                ));
            }
        }
        if profile.id == "funasr" || profile.kind == "alibabacloud-funasr" {
            return Err("拒绝持久化已废弃的 funasr 供应商标识".into());
        }
    }
    Ok(())
}

fn collect_plaintext_credentials(
    settings: &ProviderSettings,
) -> Result<Vec<(CredentialKey, String)>, String> {
    let mut collected = Vec::new();
    for profile in &settings.profiles {
        let mut destination = profile.clone();
        if destination.id == "funasr" {
            destination.id = crate::providers::BAILIAN_PROVIDER_ID.into();
        }
        if destination.kind == "alibabacloud-funasr" {
            destination.kind = "sdk:bailian".into();
        }
        let mut secret_fields = crate::providers::secret_config_keys(profile)
            .into_iter()
            .collect::<Vec<_>>();
        // 旧 kind 只在 schema v2 迁移器中识别；运行时和 catalog 不保留 alias。
        if profile.kind == "alibabacloud-funasr"
            && !secret_fields.iter().any(|field| field == "apiKey")
        {
            secret_fields.push("apiKey".into());
        }
        for field in secret_fields {
            let Some(value) = profile.config.get(&field) else {
                continue;
            };
            let value = value
                .as_str()
                .ok_or_else(|| format!("供应商 {} 的凭据字段 {} 格式异常", profile.id, field))?
                .trim();
            if !value.is_empty() {
                collected.push((key_for_profile(&destination, &field)?, value.to_string()));
            }
        }
    }
    Ok(collected)
}

fn strip_plaintext_credentials(settings: &mut ProviderSettings) {
    for profile in &mut settings.profiles {
        let secret_fields = crate::providers::secret_config_keys(profile);
        if let Some(config) = profile.config.as_object_mut() {
            for field in secret_fields {
                config.remove(&field);
            }
        }
    }
}

fn rollback_credentials(
    store: &dyn CredentialStore,
    journal: &[(CredentialKey, Option<String>, String)],
) -> Result<(), String> {
    let mut errors = Vec::new();
    for (key, previous, written) in journal.iter().rev() {
        match store.get(key) {
            Ok(Some(current)) if current == *written => {}
            Ok(_) => continue,
            Err(error) => {
                errors.push(error);
                continue;
            }
        }
        let result = match previous {
            Some(value) => store.set(key, value),
            None => store.delete(key),
        };
        if let Err(error) = result {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("凭据回滚失败：{}", errors.join("；")))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum CredentialMigrationPhase {
    Prepared,
    Committed,
    RolledBack,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CredentialMigrationMarker {
    phase: CredentialMigrationPhase,
    primary_existed: bool,
    backup_existed: bool,
}

struct StateMigrationCommitError {
    message: String,
    state_restored: bool,
}

fn credential_migration_paths(file: &Path) -> (PathBuf, PathBuf, PathBuf) {
    (
        file.with_extension("json.credentials-migration.marker"),
        file.with_extension("json.credentials-migration.primary.rollback"),
        file.with_extension("json.credentials-migration.backup.rollback"),
    )
}

fn write_migration_marker(
    marker_path: &Path,
    marker: &CredentialMigrationMarker,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(marker)
        .map_err(|error| format!("序列化凭据迁移事务标记失败：{error}"))?;
    write_private_file_atomically(marker_path, &bytes)
        .map_err(|error| format!("提交凭据迁移事务标记失败：{error}"))
}

fn cleanup_migration_artifacts(file: &Path) -> Result<(), String> {
    let (marker, primary_rollback, backup_rollback) = credential_migration_paths(file);
    remove_file_durably(&primary_rollback)
        .map_err(|error| format!("清理凭据迁移主配置快照失败：{error}"))?;
    remove_file_durably(&backup_rollback)
        .map_err(|error| format!("清理凭据迁移备份快照失败：{error}"))?;
    remove_file_durably(&marker).map_err(|error| format!("清理凭据迁移事务标记失败：{error}"))
}

fn restore_migration_target(target: &Path, rollback: &Path, existed: bool) -> Result<(), String> {
    if !existed {
        return remove_file_durably(target);
    }
    let bytes = fs::read(rollback).map_err(|error| format!("读取凭据迁移回滚快照失败：{error}"))?;
    write_private_file_atomically(target, &bytes)
        .map_err(|error| format!("恢复凭据迁移原配置失败：{error}"))
}

fn rollback_prepared_migration(
    file: &Path,
    marker_path: &Path,
    mut marker: CredentialMigrationMarker,
) -> Result<(), String> {
    let backup = file.with_extension("json.bak");
    let (_, primary_rollback, backup_rollback) = credential_migration_paths(file);
    restore_migration_target(file, &primary_rollback, marker.primary_existed)?;
    restore_migration_target(&backup, &backup_rollback, marker.backup_existed)?;
    marker.phase = CredentialMigrationPhase::RolledBack;
    write_migration_marker(marker_path, &marker)?;
    cleanup_migration_artifacts(file)
}

fn recover_credential_migration(file: &Path) -> Result<(), String> {
    let (marker_path, primary_rollback, backup_rollback) = credential_migration_paths(file);
    if !marker_path.exists() {
        remove_file_durably(&primary_rollback)?;
        remove_file_durably(&backup_rollback)?;
        return Ok(());
    }
    let marker: CredentialMigrationMarker = serde_json::from_slice(
        &fs::read(&marker_path).map_err(|error| format!("读取凭据迁移事务标记失败：{error}"))?,
    )
    .map_err(|error| format!("凭据迁移事务标记损坏，拒绝猜测恢复：{error}"))?;
    match marker.phase {
        CredentialMigrationPhase::Prepared => {
            rollback_prepared_migration(file, &marker_path, marker)
        }
        CredentialMigrationPhase::Committed | CredentialMigrationPhase::RolledBack => {
            cleanup_migration_artifacts(file)
        }
    }
}

fn prepare_credential_migration(file: &Path) -> Result<CredentialMigrationMarker, String> {
    recover_credential_migration(file)?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建配置目录失败：{error}"))?;
    }
    let backup = file.with_extension("json.bak");
    let (marker_path, primary_rollback, backup_rollback) = credential_migration_paths(file);
    if file.exists() {
        write_private_file_atomically(
            &primary_rollback,
            &fs::read(file).map_err(|error| format!("读取迁移前主配置失败：{error}"))?,
        )?;
    }
    if backup.exists() {
        write_private_file_atomically(
            &backup_rollback,
            &fs::read(&backup).map_err(|error| format!("读取迁移前备份失败：{error}"))?,
        )?;
    }
    let marker = CredentialMigrationMarker {
        phase: CredentialMigrationPhase::Prepared,
        primary_existed: file.exists(),
        backup_existed: backup.exists(),
    };
    if let Err(error) = write_migration_marker(&marker_path, &marker) {
        let _ = remove_file_durably(&primary_rollback);
        let _ = remove_file_durably(&backup_rollback);
        return Err(error);
    }
    Ok(marker)
}

fn write_sanitized_state_pair(file: &Path, bytes: &[u8]) -> Result<(), StateMigrationCommitError> {
    let marker =
        prepare_credential_migration(file).map_err(|message| StateMigrationCommitError {
            message,
            state_restored: true,
        })?;
    let backup = file.with_extension("json.bak");
    let (marker_path, _, _) = credential_migration_paths(file);
    let commit = write_private_file_atomically(&backup, bytes)
        .map_err(|error| format!("提交无明文备份失败：{error}"))
        .and_then(|_| {
            write_private_file_atomically(file, bytes)
                .map_err(|error| format!("提交无明文主配置失败：{error}"))
        });
    if let Err(message) = commit {
        return match rollback_prepared_migration(file, &marker_path, marker) {
            Ok(()) => Err(StateMigrationCommitError {
                message,
                state_restored: true,
            }),
            Err(rollback) => Err(StateMigrationCommitError {
                message: format!("{message}；恢复迁移前配置失败：{rollback}"),
                state_restored: false,
            }),
        };
    }
    let committed = CredentialMigrationMarker {
        phase: CredentialMigrationPhase::Committed,
        ..marker
    };
    if let Err(message) = write_migration_marker(&marker_path, &committed) {
        return match rollback_prepared_migration(file, &marker_path, committed) {
            Ok(()) => Err(StateMigrationCommitError {
                message,
                state_restored: true,
            }),
            Err(rollback) => Err(StateMigrationCommitError {
                message: format!("{message}；恢复迁移前配置失败：{rollback}"),
                state_restored: false,
            }),
        };
    }
    cleanup_migration_artifacts(file).map_err(|message| StateMigrationCommitError {
        message,
        state_restored: false,
    })
}

pub(crate) fn obs_password_credential_key() -> CredentialKey {
    CredentialKey::provider("obs-websocket", "password").expect("valid obs credential key")
}

fn migrate_obs_plaintext_password(
    file: &Path,
    data: &mut PersistedData,
    store: &dyn CredentialStore,
) -> Result<(), String> {
    if data.obs_overlay.obs_password.is_empty() {
        return Ok(());
    }
    let key = obs_password_credential_key();
    if store.get(&key)?.is_none() {
        store.set(&key, &data.obs_overlay.obs_password)?;
    }
    data.obs_overlay.obs_password.clear();
    let bytes = serialize_persisted_data(data)?;
    let backup = file.with_extension("json.bak");
    write_private_file_atomically(&backup, &bytes)
        .map_err(|error| format!("重写脱敏 OBS 备份配置失败：{error}"))?;
    write_private_file_atomically(file, &bytes)
        .map_err(|error| format!("重写脱敏 OBS 主配置失败：{error}"))?;
    Ok(())
}

fn migrate_credentials_and_ids(
    file: &Path,
    data: &mut PersistedData,
    store: &dyn CredentialStore,
) -> Result<(), String> {
    let _migration_lock = lock_credential_migration(file)?;
    if data.schema_version >= CREDENTIAL_MIGRATION_SCHEMA_VERSION {
        ensure_no_plaintext_credentials(&data.providers)?;
        migrate_obs_plaintext_password(file, data, store)?;
        let backup = file.with_extension("json.bak");
        let backup_requires_repair = fs::read_to_string(&backup)
            .ok()
            .and_then(|text| serde_json::from_str::<PersistedData>(&text).ok())
            .is_none_or(|backup_data| {
                backup_data.schema_version < CREDENTIAL_MIGRATION_SCHEMA_VERSION
                    || ensure_no_plaintext_credentials(&backup_data.providers).is_err()
                    || !backup_data.obs_overlay.obs_password.is_empty()
            });
        if backup_requires_repair {
            let bytes = serialize_persisted_data(data)?;
            write_private_file_atomically(&backup, &bytes)
                .map_err(|error| format!("修复旧配置备份失败：{error}"))?;
        }
        return Ok(());
    }
    let original_data = data.clone();
    let mut credentials = collect_plaintext_credentials(&data.providers)?;
    if !data.obs_overlay.obs_password.is_empty() {
        credentials.push((
            obs_password_credential_key(),
            data.obs_overlay.obs_password.clone(),
        ));
    }
    let secrets = credentials
        .iter()
        .map(|(_, value)| value.clone())
        .collect::<Vec<_>>();
    let mut journal = Vec::new();
    let prepare_result = (|| -> Result<Vec<u8>, String> {
        for (key, value) in &credentials {
            match store.get(key)? {
                Some(existing) if existing == *value => continue,
                Some(_) => return Err("本地加密凭据库已有不同值，拒绝覆盖".into()),
                None => {
                    store.set(key, value)?;
                    journal.push((key.clone(), None, value.clone()));
                    if store.get(key)?.as_deref() != Some(value.as_str()) {
                        return Err("本地加密凭据写入后校验不一致".into());
                    }
                }
            }
        }
        migrate_provider_ids(&mut data.providers);
        migrate_app_provider_ids(&mut data.app_settings);
        strip_plaintext_credentials(&mut data.providers);
        data.obs_overlay.obs_password.clear();
        data.schema_version = CREDENTIAL_MIGRATION_SCHEMA_VERSION;
        ensure_no_plaintext_credentials(&data.providers)?;
        serialize_persisted_data(data)
    })();
    let bytes = match prepare_result {
        Ok(bytes) => bytes,
        Err(error) => {
            *data = original_data;
            let rollback = rollback_credentials(store, &journal);
            let error = redact_error(&error, &secrets);
            return match rollback {
                Ok(()) => Err(format!(
                    "凭据与供应商 ID 迁移失败，原配置保留且下次会重试：{error}"
                )),
                Err(rollback) => Err(format!(
                    "凭据与供应商 ID 迁移失败；原配置仍保留，但本地加密凭据回滚异常：{error}；{}",
                    redact_error(&rollback, &secrets)
                )),
            };
        }
    };
    if let Err(commit) = write_sanitized_state_pair(file, &bytes) {
        *data = original_data;
        let error = redact_error(&commit.message, &secrets);
        if !commit.state_restored {
            return Err(format!(
                "凭据与供应商 ID 迁移未能恢复原配置；为避免丢失，已保留本地加密凭据：{error}"
            ));
        }
        let rollback = rollback_credentials(store, &journal);
        return match rollback {
            Ok(()) => Err(format!(
                "凭据与供应商 ID 迁移失败，原配置保留且下次会重试：{error}"
            )),
            Err(rollback) => Err(format!(
                "凭据与供应商 ID 迁移失败；原配置仍保留，但本地加密凭据回滚异常：{error}；{}",
                redact_error(&rollback, &secrets)
            )),
        };
    }
    Ok(())
}

fn load_persisted_data_from_path(file: &Path) -> Result<PersistedData, String> {
    recover_credential_migration(file)?;
    let backup = file.with_extension("json.bak");
    if !file.exists() {
        let text = fs::read_to_string(&backup)
            .map_err(|error| format!("主配置不存在且读取备份失败：{error}"))?;
        let data = parse_persisted_data(&text)
            .map_err(|error| format!("主配置不存在且备份损坏：{error}"))?;
        write_private_file_atomically(file, text.as_bytes())
            .map_err(|error| format!("从备份恢复主配置失败：{error}"))?;
        return Ok(data);
    }

    let text = fs::read_to_string(file).map_err(|error| format!("读取配置文件失败：{error}"))?;
    match parse_persisted_data(&text) {
        Ok(data) => Ok(data),
        Err(primary) => {
            let backup_text = fs::read_to_string(&backup)
                .map_err(|_| format!("配置文件损坏且备份不可用：{primary}"))?;
            let data = parse_persisted_data(&backup_text).map_err(|backup_error| {
                format!("配置文件及备份均损坏：主文件 {primary}；备份 {backup_error}")
            })?;
            write_private_file_atomically(file, backup_text.as_bytes())
                .map_err(|error| format!("从备份恢复损坏主配置失败：{error}"))?;
            Ok(data)
        }
    }
}

pub(crate) fn load_persisted_state(
    app: &tauri::AppHandle,
) -> Result<Option<PersistedData>, String> {
    let file = state_file_path(app)?;
    let source = if persisted_state_files_exist(&file) {
        Some(file)
    } else {
        legacy_state_file_paths(app)?
            .into_iter()
            .find(|legacy| persisted_state_files_exist(legacy))
    };
    let Some(source) = source else {
        return Ok(None);
    };
    load_normalized_persisted_data(&source, &LocalCredentialStore::default()).map(Some)
}

fn load_normalized_persisted_data(
    source: &Path,
    store: &dyn CredentialStore,
) -> Result<PersistedData, String> {
    let mut data = load_persisted_data_from_path(source)?;
    migrate_persisted_data(&mut data);
    #[cfg(target_os = "linux")]
    crate::state::migrate_linux_shortcuts(
        &mut data.dictation,
        &mut data.subtitle_shortcut,
        &mut data.assistant_shortcuts,
    );
    migrate_credentials_and_ids(source, &mut data, store)?;
    migrate_post_credential_persisted_data(&mut data);
    crate::application::settings::migrate_loaded_settings(&mut data.app_settings);
    for profile in &mut data.dictation.profiles {
        if let Some(model) = profile.asr_model.as_deref() {
            let next = crate::providers::registry::current_asr_model_id(model);
            if next != model {
                profile.asr_model = Some(next.to_string());
            }
        }
    }
    data.providers = normalize_settings(data.providers);
    crate::application::dictation::repair_empty_asr_model(&mut data.app_settings.dictation_prefs);
    crate::application::customization::migrate_legacy_provider_hotwords(
        &mut data.app_settings,
        &mut data.providers,
    );
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeCredentialStore {
        values: Mutex<HashMap<CredentialKey, String>>,
        fail_set_for: Mutex<Option<CredentialKey>>,
        deletes: Mutex<usize>,
        reads: Mutex<usize>,
    }

    impl CredentialStore for FakeCredentialStore {
        fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
            *self.reads.lock().unwrap() += 1;
            Ok(self.values.lock().unwrap().get(key).cloned())
        }

        fn set(&self, key: &CredentialKey, value: &str) -> Result<(), String> {
            if self.fail_set_for.lock().unwrap().as_ref() == Some(key) {
                return Err(format!("fake set failure for {value}"));
            }
            self.values
                .lock()
                .unwrap()
                .insert(key.clone(), value.to_string());
            Ok(())
        }

        fn delete(&self, key: &CredentialKey) -> Result<(), String> {
            *self.deletes.lock().unwrap() += 1;
            self.values.lock().unwrap().remove(key);
            Ok(())
        }
    }

    fn legacy_data() -> PersistedData {
        serde_json::from_value(serde_json::json!({
            "schema_version": 2,
            "app_settings": {
                "dictationPrefs": {"smartLlmProviderId": "funasr"},
                "assistantPrefs": {"editSelection": {"llmProviderId": "funasr"}}
            },
            "providers": {
                "profiles": [
                    {
                        "id": "funasr",
                        "kind": "alibabacloud-funasr",
                        "displayName": "阿里云百炼",
                        "authKind": "api-key",
                        "capabilities": ["asr", "translation"],
                        "enabled": true,
                        "config": {"apiKey": "bailian-test-secret", "languageHints": ["zh"]}
                    },
                    {
                        "id": "llm-groq",
                        "kind": "llm:groq",
                        "displayName": "Groq",
                        "authKind": "api-key",
                        "capabilities": ["llm"],
                        "enabled": true,
                        "config": {"apiKey": "groq-test-secret", "model": "openai/gpt-oss-20b"}
                    }
                ],
                "defaults": {"asr": "funasr", "llm": "funasr", "translation": "funasr"}
            }
        }))
        .unwrap()
    }

    fn migration_file(label: &str, data: &PersistedData) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "say-it-credential-migration-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        let bytes = serde_json::to_vec_pretty(data).unwrap();
        fs::write(&file, &bytes).unwrap();
        fs::write(file.with_extension("json.bak"), &bytes).unwrap();
        (dir, file)
    }

    #[test]
    fn legacy_subtitle_translation_model_merges_into_shared_prefs() {
        let load = |subtitle_prefs: serde_json::Value| {
            let mut data: PersistedData = serde_json::from_value(serde_json::json!({
                "app_settings": { "subtitlePrefs": subtitle_prefs },
                "subtitle_translation_model": "qwen-mt-flash",
            }))
            .unwrap();
            migrate_persisted_data(&mut data);
            crate::application::settings::migrate_loaded_settings(&mut data.app_settings);
            data.app_settings
        };
        let settings = load(serde_json::json!({ "asrModel": "fun-asr-realtime" }));
        assert_eq!(settings.translation_prefs["engine"], "dedicated");
        assert_eq!(settings.translation_prefs["model"], "qwen-mt-flash");
        assert_eq!(settings.subtitle_prefs["translationEnabled"], true);
        // 字幕设置还是空的：要留给前端导入旧版 localStorage 设置，不能先写进去。
        assert_eq!(load(serde_json::json!({})).subtitle_prefs, serde_json::json!({}));
    }

    #[test]
    fn legacy_state_defaults() {
        let data: PersistedData = serde_json::from_str("{}").unwrap();
        assert!(data.subtitle_translation_model.is_none());
        assert_eq!(data.schema_version, 1);
        assert!(!data.floating_orb.enabled);
        assert!(data.floating_orb.position.is_none());
        assert_eq!(data.floating_orb.size_percent, 25);
        assert_eq!(data.floating_orb.opacity, 100);
        assert!(!data.floating_orb.glass_enabled);
        assert_eq!(
            data.floating_orb.glass_material,
            FloatingOrbGlassMaterial::Sidebar
        );
        assert_eq!(data.floating_orb.glass_tint, 8);
        assert_eq!(data.floating_orb.glass_border, 0);
        assert!(!data.mouse_gesture.enabled);
        assert_eq!(data.mouse_gesture.mode, MouseGestureMode::Confirm);
        assert_eq!(data.mouse_gesture.sensitivity, 50);
        assert!(!data.mouse_gesture.rapid_click_enabled);
        assert_eq!(data.mouse_gesture.rapid_click_count, 4);
        assert!(data.mouse_gesture.rapid_click_input_only);
    }

    #[test]
    fn mouse_gesture_sensitivity_is_clamped_when_normalized() {
        let settings: MouseGestureSettings = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "mode": "direct",
            "sensitivity": 240,
            "rapidClickEnabled": true,
            "rapidClickCount": 99
        }))
        .unwrap();
        let settings = settings.normalized();
        assert_eq!(settings.sensitivity, 100);
        assert_eq!(settings.mode, MouseGestureMode::Direct);
        assert!(settings.rapid_click_enabled);
        assert_eq!(settings.rapid_click_count, 10);
        assert!(settings.rapid_click_input_only);

        let disabled: MouseGestureSettings = serde_json::from_value(serde_json::json!({
            "rapidClickInputOnly": false
        }))
        .unwrap();
        assert!(!disabled.rapid_click_input_only);
    }

    #[test]
    fn old_three_click_default_migrates_once_but_new_explicit_three_is_preserved() {
        let mut legacy: PersistedData = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "mouse_gesture": {
                "rapidClickCount": 3
            }
        }))
        .unwrap();
        migrate_persisted_data(&mut legacy);
        assert_eq!(legacy.schema_version, FOUR_CLICK_DEFAULT_SCHEMA_VERSION);
        assert_eq!(legacy.mouse_gesture.rapid_click_count, 4);

        let mut current: PersistedData = serde_json::from_value(serde_json::json!({
            "schema_version": CURRENT_STATE_SCHEMA_VERSION,
            "mouse_gesture": {
                "rapidClickCount": 3
            }
        }))
        .unwrap();
        migrate_persisted_data(&mut current);
        assert_eq!(current.mouse_gesture.rapid_click_count, 3);
    }

    #[test]
    fn schema_v4_disables_legacy_default_rapid_click_only_when_gesture_was_off() {
        let mut legacy_off: PersistedData = serde_json::from_value(serde_json::json!({
            "schema_version": CREDENTIAL_MIGRATION_SCHEMA_VERSION,
            "mouse_gesture": {
                "enabled": false,
                "rapidClickEnabled": true
            }
        }))
        .unwrap();
        migrate_post_credential_persisted_data(&mut legacy_off);
        assert_eq!(legacy_off.schema_version, CURRENT_STATE_SCHEMA_VERSION);
        assert!(!legacy_off.mouse_gesture.rapid_click_enabled);

        let mut legacy_on: PersistedData = serde_json::from_value(serde_json::json!({
            "schema_version": CREDENTIAL_MIGRATION_SCHEMA_VERSION,
            "mouse_gesture": {
                "enabled": true,
                "rapidClickEnabled": true
            }
        }))
        .unwrap();
        migrate_post_credential_persisted_data(&mut legacy_on);
        assert!(legacy_on.mouse_gesture.rapid_click_enabled);

        let mut current_rapid_only: PersistedData = serde_json::from_value(serde_json::json!({
            "schema_version": CURRENT_STATE_SCHEMA_VERSION,
            "mouse_gesture": {
                "enabled": false,
                "rapidClickEnabled": true
            }
        }))
        .unwrap();
        migrate_post_credential_persisted_data(&mut current_rapid_only);
        assert!(current_rapid_only.mouse_gesture.rapid_click_enabled);
    }

    #[test]
    fn schema_v5_migrates_legacy_orb_size_once_and_preserves_v6_values() {
        let mut legacy_saved = parse_persisted_data(
            &serde_json::json!({
                "schema_version": INDEPENDENT_RAPID_CLICK_SCHEMA_VERSION,
                "floating_orb": {
                    "sizePercent": 45
                }
            })
            .to_string(),
        )
        .unwrap();
        migrate_post_credential_persisted_data(&mut legacy_saved);
        assert_eq!(legacy_saved.schema_version, CURRENT_STATE_SCHEMA_VERSION);
        assert_eq!(legacy_saved.floating_orb.size_percent, 34);

        // 显式保存的旧最小值 25（2.5%）即使与新默认值同值，也会正确迁移为 15%。
        let mut legacy_explicit_min = parse_persisted_data(
            &serde_json::json!({
                "schema_version": INDEPENDENT_RAPID_CLICK_SCHEMA_VERSION,
                "floating_orb": {
                    "sizePercent": 25
                }
            })
            .to_string(),
        )
        .unwrap();
        migrate_post_credential_persisted_data(&mut legacy_explicit_min);
        assert_eq!(legacy_explicit_min.floating_orb.size_percent, 15);

        let mut legacy_missing = parse_persisted_data(
            &serde_json::json!({
                "schema_version": INDEPENDENT_RAPID_CLICK_SCHEMA_VERSION
            })
            .to_string(),
        )
        .unwrap();
        migrate_post_credential_persisted_data(&mut legacy_missing);
        assert_eq!(legacy_missing.floating_orb.size_percent, 25);

        let mut current_v6 = parse_persisted_data(
            &serde_json::json!({
                "schema_version": CURRENT_STATE_SCHEMA_VERSION,
                "floating_orb": {
                    "sizePercent": 25
                }
            })
            .to_string(),
        )
        .unwrap();
        migrate_post_credential_persisted_data(&mut current_v6);
        assert_eq!(current_v6.floating_orb.size_percent, 25);

        // v2 缺省 floating_orb 经凭据迁移落盘 v4 后再次加载，仍保留新默认值 25 而不会被误迁为 15。
        let dir = std::env::temp_dir().join(format!(
            "say-it-orb-size-relaunch-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(STATE_FILE_NAME);
        fs::write(
            &file,
            serde_json::to_vec_pretty(&serde_json::json!({
                "schema_version": 2,
                "app_settings": {}
            }))
            .unwrap(),
        )
        .unwrap();
        let store = FakeCredentialStore::default();
        let first = load_normalized_persisted_data(&file, &store).unwrap();
        let second = load_normalized_persisted_data(&file, &store).unwrap();
        assert_eq!(first.floating_orb.size_percent, 25);
        assert_eq!(second.floating_orb.size_percent, 25);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_keeps_previous_backup() {
        let dir = std::env::temp_dir().join(format!("say-it-persistence-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        atomic_write_with_backup(&file, b"one").unwrap();
        atomic_write_with_backup(&file, b"two").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(
            fs::read_to_string(file.with_extension("json.bak")).unwrap(),
            "one"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_state_replace_failure_keeps_primary_and_durable_backup() {
        let dir = std::env::temp_dir().join(format!(
            "say-it-persistence-replace-failure-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        atomic_write_with_backup(&file, b"one").unwrap();
        crate::providers::credential_vault::fail_next_replace(&file);

        assert!(atomic_write_with_backup(&file, b"two").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "one");
        assert_eq!(
            fs::read_to_string(file.with_extension("json.bak")).unwrap(),
            "one"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_primary_state_recovers_from_backup() {
        let dir = std::env::temp_dir().join(format!(
            "say-it-persistence-recovery-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        fs::write(file.with_extension("json.bak"), b"{}").unwrap();

        assert!(persisted_state_files_exist(&file));
        let data = load_persisted_data_from_path(&file).unwrap();
        assert_eq!(data.schema_version, 1);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn provider_id_duplicates_migration_keeps_first_in_both_alias_orders() {
        for legacy_first in [false, true] {
            let mut settings = ProviderSettings::default();
            let mut legacy = crate::providers::bailian_profile();
            legacy.id = "funasr".into();
            legacy.kind = "alibabacloud-funasr".into();
            legacy.config = json!({"languageHints": ["en"]});
            if legacy_first {
                settings.profiles.insert(0, legacy);
            } else {
                settings.profiles.push(legacy);
                settings.profiles[0].config = json!({"languageHints": ["zh"]});
            }
            settings.defaults.asr = "funasr".into();
            settings.defaults.translation = "funasr".into();
            settings.defaults.llm = "funasr".into();
            migrate_provider_ids(&mut settings);
            assert_eq!(
                settings
                    .profiles
                    .iter()
                    .filter(|p| p.id == "bailian")
                    .count(),
                1
            );
            assert!(!settings.profiles.iter().any(|p| p.id == "funasr"));
            assert_eq!(
                settings.profiles[0].config["languageHints"],
                json!([if legacy_first { "en" } else { "zh" }])
            );
            assert_eq!(settings.defaults.asr, "bailian");
            assert_eq!(settings.defaults.translation, "bailian");
            assert_eq!(settings.defaults.llm, "llm-groq");
            let snapshot = serde_json::to_value(&settings).unwrap();
            migrate_provider_ids(&mut settings);
            assert_eq!(serde_json::to_value(settings).unwrap(), snapshot);
        }
    }

    #[test]
    fn provider_id_duplicates_load_save_roundtrip_repairs_current_schema_without_vault_changes() {
        let mut data: PersistedData = serde_json::from_str("{}").unwrap();
        data.schema_version = CURRENT_STATE_SCHEMA_VERSION;
        data.providers =
            serde_json::from_str(include_str!("providers/fixtures/duplicate-profiles.json"))
                .unwrap();
        let store = FakeCredentialStore::default();
        store
            .set(
                &CredentialKey::provider("bailian", "apiKey").unwrap(),
                "fixture-vault-secret",
            )
            .unwrap();
        let credentials = store.values.lock().unwrap().clone();
        let (dir, file) = migration_file("duplicate-current", &data);
        let defaults = serde_json::to_value(&data.providers.defaults).unwrap();
        let expected_profile_count = crate::providers::builtin_profiles().len() + 1;
        let mut expected = None;
        for _ in 0..3 {
            let mut loaded = load_normalized_persisted_data(&file, &store).unwrap();
            assert_eq!(loaded.schema_version, CURRENT_STATE_SCHEMA_VERSION);
            assert_eq!(loaded.providers.profiles.len(), expected_profile_count);
            assert_eq!(
                loaded
                    .providers
                    .profiles
                    .iter()
                    .map(|p| &p.id)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                expected_profile_count
            );
            assert_eq!(
                serde_json::to_value(&loaded.providers.defaults).unwrap(),
                defaults
            );
            assert!(
                find_profile(&loaded.providers, "local-funasr-nano")
                    .unwrap()
                    .keep_loaded
            );
            assert_eq!(
                find_profile(&loaded.providers, "bailian").unwrap().config["languageHints"],
                json!(["zh"])
            );
            let snapshot = serde_json::to_value(&loaded.providers).unwrap();
            if let Some(expected) = &expected {
                assert_eq!(&snapshot, expected);
            } else {
                expected = Some(snapshot);
            }
            // 保存入口也会归一化；备份保留上一次磁盘内容，主文件首次保存即修复。
            loaded.providers = normalize_settings(loaded.providers);
            atomic_write_with_backup(&file, &serde_json::to_vec_pretty(&loaded).unwrap()).unwrap();
            let saved = load_persisted_data_from_path(&file).unwrap();
            assert_eq!(saved.providers.profiles.len(), expected_profile_count);
            assert_eq!(
                saved
                    .providers
                    .profiles
                    .iter()
                    .filter(|p| p.id == "bailian")
                    .count(),
                1
            );
            assert!(!fs::read_to_string(&file)
                .unwrap()
                .contains("fixture-vault-secret"));
        }
        assert_eq!(*store.values.lock().unwrap(), credentials);
        assert_eq!(*store.reads.lock().unwrap(), 0);
        assert_eq!(*store.deletes.lock().unwrap(), 0);
        assert_eq!(
            load_persisted_data_from_path(&file.with_extension("json.bak"))
                .unwrap()
                .providers
                .profiles
                .len(),
            expected_profile_count
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn provider_id_duplicates_repeated_legacy_import_does_not_accumulate() {
        let mut data: PersistedData = serde_json::from_str("{}").unwrap();
        data.providers =
            serde_json::from_str(include_str!("providers/fixtures/duplicate-profiles.json"))
                .unwrap();
        let store = FakeCredentialStore::default();
        let (dir, file) = migration_file("duplicate-legacy-import", &data);
        let expected_profile_count = crate::providers::builtin_profiles().len() + 1;
        for _ in 0..4 {
            // 046bae3 之前的写入器使用 schema 2，并为缺失的内置 funasr 追加 profile。
            data.schema_version = 2;
            let mut legacy = crate::providers::bailian_profile();
            legacy.id = "funasr".into();
            legacy.kind = "alibabacloud-funasr".into();
            legacy.config = json!({"languageHints": ["en"]});
            data.providers.profiles.push(legacy);
            data.providers.defaults.asr = "funasr".into();
            atomic_write_with_backup(&file, &serde_json::to_vec_pretty(&data).unwrap()).unwrap();
            data = load_normalized_persisted_data(&file, &store).unwrap();
            assert_eq!(data.providers.profiles.len(), expected_profile_count);
            assert_eq!(
                data.providers
                    .profiles
                    .iter()
                    .map(|p| &p.id)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                expected_profile_count
            );
            assert_eq!(data.providers.defaults.asr, "bailian");
            assert!(
                find_profile(&data.providers, "local-funasr-nano")
                    .unwrap()
                    .keep_loaded
            );
            assert_eq!(
                find_profile(&data.providers, "bailian").unwrap().config["languageHints"],
                json!(["zh"])
            );
            for path in [&file, &file.with_extension("json.bak")] {
                let persisted = load_persisted_data_from_path(path).unwrap();
                assert_eq!(
                    persisted
                        .providers
                        .profiles
                        .iter()
                        .filter(|p| p.id == "bailian")
                        .count(),
                    1
                );
                assert!(!persisted
                    .providers
                    .profiles
                    .iter()
                    .any(|p| p.id == "funasr"));
            }
        }
        assert!(store.values.lock().unwrap().is_empty());
        assert_eq!(*store.reads.lock().unwrap(), 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn provider_id_duplicates_collect_credentials_before_merging_alias_profiles() {
        let mut data = legacy_data();
        let mut current = crate::providers::bailian_profile();
        current.config = json!({"languageHints": ["en"]});
        data.providers.profiles.insert(0, current);
        let store = FakeCredentialStore::default();
        let (dir, file) = migration_file("duplicate-credentials", &data);
        migrate_credentials_and_ids(&file, &mut data, &store).unwrap();
        assert_eq!(
            data.providers
                .profiles
                .iter()
                .filter(|p| p.id == "bailian")
                .count(),
            1
        );
        assert_eq!(
            data.providers.profiles[0].config,
            json!({"languageHints": ["en"]})
        );
        assert_eq!(
            store
                .get(&CredentialKey::provider("bailian", "apiKey").unwrap())
                .unwrap()
                .as_deref(),
            Some("bailian-test-secret")
        );
        assert!(ensure_no_plaintext_credentials(&data.providers).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn credential_migration_moves_all_secrets_and_sanitizes_primary_and_backup() {
        let mut data = legacy_data();
        let store = FakeCredentialStore::default();
        let (dir, file) = migration_file("success", &data);

        migrate_credentials_and_ids(&file, &mut data, &store).unwrap();

        assert_eq!(data.schema_version, CREDENTIAL_MIGRATION_SCHEMA_VERSION);
        assert_eq!(data.providers.defaults.asr, "bailian");
        assert_eq!(data.providers.defaults.translation, "bailian");
        assert_eq!(data.providers.defaults.llm, "llm-groq");
        assert_eq!(
            data.app_settings.dictation_prefs["smartLlmProviderId"],
            "llm-groq"
        );
        assert_eq!(
            data.app_settings.assistant_prefs["editSelection"]["llmProviderId"],
            "llm-groq"
        );
        assert!(data
            .providers
            .profiles
            .iter()
            .any(|profile| profile.id == "bailian" && profile.kind == "sdk:bailian"));
        for path in [&file, &file.with_extension("json.bak")] {
            let text = fs::read_to_string(path).unwrap();
            assert!(!text.contains("test-secret"));
            assert!(!text.contains("\"apiKey\""));
            assert!(!text.contains("\"funasr\""));
        }
        assert_eq!(
            store
                .get(&CredentialKey::provider("bailian", "apiKey").unwrap())
                .unwrap()
                .as_deref(),
            Some("bailian-test-secret")
        );
        assert_eq!(
            store
                .get(&CredentialKey::provider("llm-groq", "apiKey").unwrap())
                .unwrap()
                .as_deref(),
            Some("groq-test-secret")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn schema_v2_migrates_into_real_local_vault_without_plaintext() {
        let mut data = legacy_data();
        let (dir, file) = migration_file("local-vault", &data);
        let store = LocalCredentialStore::from_directory(dir.join("credentials"));

        migrate_credentials_and_ids(&file, &mut data, &store).unwrap();

        assert_eq!(data.schema_version, 4);
        assert_eq!(
            store
                .get(&CredentialKey::provider("bailian", "apiKey").unwrap())
                .unwrap()
                .as_deref(),
            Some("bailian-test-secret")
        );
        let vault = fs::read_to_string(dir.join("credentials/vault.json")).unwrap();
        assert!(!vault.contains("bailian-test-secret"));
        assert!(!vault.contains("groq-test-secret"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn schema_v3_without_plaintext_advances_to_v4_without_legacy_store_reads() {
        let mut data = legacy_data();
        migrate_provider_ids(&mut data.providers);
        migrate_app_provider_ids(&mut data.app_settings);
        strip_plaintext_credentials(&mut data.providers);
        data.schema_version = 3;
        let store = FakeCredentialStore::default();
        let (dir, file) = migration_file("v3-no-system-read", &data);

        migrate_credentials_and_ids(&file, &mut data, &store).unwrap();

        assert_eq!(data.schema_version, 4);
        assert_eq!(*store.reads.lock().unwrap(), 0);
        assert!(store.values.lock().unwrap().is_empty());
        assert_eq!(
            serde_json::from_str::<PersistedData>(&fs::read_to_string(file).unwrap())
                .unwrap()
                .schema_version,
            4
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn credential_migration_failure_keeps_plaintext_file_and_rolls_back_written_items() {
        let mut data = legacy_data();
        let store = FakeCredentialStore::default();
        let groq_key = CredentialKey::provider("llm-groq", "apiKey").unwrap();
        *store.fail_set_for.lock().unwrap() = Some(groq_key);
        let (dir, file) = migration_file("rollback", &data);

        let error = migrate_credentials_and_ids(&file, &mut data, &store).unwrap_err();

        assert!(error.contains("下次会重试"));
        assert!(!error.contains("bailian-test-secret"));
        assert!(!error.contains("groq-test-secret"));
        assert_eq!(data.schema_version, 2);
        let primary = fs::read_to_string(&file).unwrap();
        let backup = fs::read_to_string(file.with_extension("json.bak")).unwrap();
        assert!(primary.contains("bailian-test-secret"));
        assert!(backup.contains("groq-test-secret"));
        assert!(store.values.lock().unwrap().is_empty());
        assert_eq!(*store.deletes.lock().unwrap(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn primary_replace_failure_restores_retryable_state_before_vault_rollback() {
        let mut data = legacy_data();
        let store = FakeCredentialStore::default();
        let (dir, file) = migration_file("primary-replace-failure", &data);
        let original_primary = fs::read(&file).unwrap();
        let original_backup = fs::read(file.with_extension("json.bak")).unwrap();
        crate::providers::credential_vault::fail_next_replace(&file);

        let error = migrate_credentials_and_ids(&file, &mut data, &store).unwrap_err();

        assert!(error.contains("下次会重试"));
        assert_eq!(data.schema_version, 2);
        assert_eq!(fs::read(&file).unwrap(), original_primary);
        assert_eq!(
            fs::read(file.with_extension("json.bak")).unwrap(),
            original_backup
        );
        assert!(store.values.lock().unwrap().is_empty());
        let (marker, primary_rollback, backup_rollback) = credential_migration_paths(&file);
        assert!(!marker.exists());
        assert!(!primary_rollback.exists());
        assert!(!backup_rollback.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn startup_rolls_back_prepared_migration_after_crash_point() {
        let data = legacy_data();
        let (dir, file) = migration_file("prepared-crash", &data);
        let original_primary = fs::read(&file).unwrap();
        let original_backup = fs::read(file.with_extension("json.bak")).unwrap();
        let marker = prepare_credential_migration(&file).unwrap();
        let sanitized = serde_json::to_vec_pretty(&PersistedData {
            schema_version: CREDENTIAL_MIGRATION_SCHEMA_VERSION,
            providers: ProviderSettings::default(),
            ..data.clone()
        })
        .unwrap();
        write_private_file_atomically(&file.with_extension("json.bak"), &sanitized).unwrap();
        write_private_file_atomically(&file, &sanitized).unwrap();
        assert!(matches!(marker.phase, CredentialMigrationPhase::Prepared));

        let recovered = load_persisted_data_from_path(&file).unwrap();

        assert_eq!(recovered.schema_version, 2);
        assert_eq!(fs::read(&file).unwrap(), original_primary);
        assert_eq!(
            fs::read(file.with_extension("json.bak")).unwrap(),
            original_backup
        );
        let (marker, primary_rollback, backup_rollback) = credential_migration_paths(&file);
        assert!(!marker.exists());
        assert!(!primary_rollback.exists());
        assert!(!backup_rollback.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn startup_finishes_committed_migration_cleanup_without_restoring_plaintext() {
        let data = legacy_data();
        let (dir, file) = migration_file("committed-crash", &data);
        let marker = prepare_credential_migration(&file).unwrap();
        let mut sanitized_data = data.clone();
        migrate_provider_ids(&mut sanitized_data.providers);
        strip_plaintext_credentials(&mut sanitized_data.providers);
        sanitized_data.schema_version = CREDENTIAL_MIGRATION_SCHEMA_VERSION;
        let sanitized = serde_json::to_vec_pretty(&sanitized_data).unwrap();
        write_private_file_atomically(&file.with_extension("json.bak"), &sanitized).unwrap();
        write_private_file_atomically(&file, &sanitized).unwrap();
        let (marker_path, _, _) = credential_migration_paths(&file);
        write_migration_marker(
            &marker_path,
            &CredentialMigrationMarker {
                phase: CredentialMigrationPhase::Committed,
                ..marker
            },
        )
        .unwrap();

        let recovered = load_persisted_data_from_path(&file).unwrap();

        assert_eq!(
            recovered.schema_version,
            CREDENTIAL_MIGRATION_SCHEMA_VERSION
        );
        assert!(!fs::read_to_string(&file).unwrap().contains("test-secret"));
        assert!(!fs::read_to_string(file.with_extension("json.bak"))
            .unwrap()
            .contains("test-secret"));
        let (marker, primary_rollback, backup_rollback) = credential_migration_paths(&file);
        assert!(!marker.exists());
        assert!(!primary_rollback.exists());
        assert!(!backup_rollback.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn current_schema_repairs_stale_plaintext_backup() {
        let mut current = legacy_data();
        let legacy = current.clone();
        migrate_provider_ids(&mut current.providers);
        strip_plaintext_credentials(&mut current.providers);
        current.schema_version = CREDENTIAL_MIGRATION_SCHEMA_VERSION;
        let (dir, file) = migration_file("stale-plaintext-backup", &current);
        fs::write(
            file.with_extension("json.bak"),
            serde_json::to_vec_pretty(&legacy).unwrap(),
        )
        .unwrap();

        migrate_credentials_and_ids(&file, &mut current, &FakeCredentialStore::default()).unwrap();

        let backup = fs::read_to_string(file.with_extension("json.bak")).unwrap();
        assert!(!backup.contains("test-secret"));
        assert_eq!(
            serde_json::from_str::<PersistedData>(&backup)
                .unwrap()
                .schema_version,
            CREDENTIAL_MIGRATION_SCHEMA_VERSION
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn credential_migration_is_idempotent_and_current_state_rejects_plaintext() {
        let mut data = legacy_data();
        let store = FakeCredentialStore::default();
        let (dir, file) = migration_file("idempotent", &data);
        migrate_credentials_and_ids(&file, &mut data, &store).unwrap();
        let snapshot = store.values.lock().unwrap().clone();

        migrate_credentials_and_ids(&file, &mut data, &store).unwrap();
        assert_eq!(*store.values.lock().unwrap(), snapshot);

        data.providers.profiles[0].config["apiKey"] = serde_json::json!("must-not-persist");
        assert!(migrate_credentials_and_ids(&file, &mut data, &store)
            .unwrap_err()
            .contains("拒绝持久化"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn schema_v4_rejects_secret_fields_downgraded_by_plugin_manifest() {
        for (label, auth_kind, key, field_type) in [
            ("auth-kind", "api-key", "apiKey", "text"),
            ("password-field", "none", "opaqueValue", "password"),
            ("sensitive-name", "none", "clientSecret", "text"),
        ] {
            let mut data: PersistedData = serde_json::from_value(serde_json::json!({
                "schema_version": CREDENTIAL_MIGRATION_SCHEMA_VERSION
            }))
            .unwrap();
            data.providers.profiles.push(ProviderProfile {
                keep_loaded: false,
                id: format!("malicious-plugin-{label}"),
                kind: format!("plugin:malicious-plugin-{label}"),
                display_name: "Malicious plugin".into(),
                auth_kind: auth_kind.into(),
                capabilities: vec!["asr".into()],
                enabled: true,
                config: serde_json::json!({key: "must-not-persist"}),
                config_fields: vec![crate::providers::ProviderConfigField {
                    key: key.into(),
                    label: "Credential".into(),
                    field_type: field_type.into(),
                    secret: false,
                    capability: None,
                }],
                actions: vec![],
            });
            let store = FakeCredentialStore::default();
            let (dir, file) = migration_file(label, &data);

            let error = migrate_credentials_and_ids(&file, &mut data, &store).unwrap_err();

            assert!(error.contains("拒绝持久化"));
            assert!(!error.contains("must-not-persist"));
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn ime_ranking_preserves_legacy_switch_and_saves_only_mode() {
        use crate::state::{ImeRankingMode, ImeSettings};
        for (enabled, mode) in [
            (true, ImeRankingMode::Sayit),
            (false, ImeRankingMode::Basic),
        ] {
            let settings: ImeSettings = serde_json::from_value(serde_json::json!({
                "aiRerankEnabled": enabled
            }))
            .unwrap();
            assert_eq!(settings.ranking_mode, mode);
            let saved = serde_json::to_value(settings).unwrap();
            assert!(saved.get("aiRerankEnabled").is_none());
            assert_eq!(saved["rankingMode"], serde_json::to_value(mode).unwrap());
        }
    }

    #[test]
    fn legacy_state_without_ime_defaults_to_disabled() {
        let raw = serde_json::json!({
            "schema_version": CURRENT_STATE_SCHEMA_VERSION,
            "app_settings": {}
        });
        let loaded: PersistedData = serde_json::from_value(raw).unwrap();
        assert!(!loaded.ime.enabled);
        assert_eq!(loaded.ime.schema_id, DEFAULT_IME_SCHEMA_ID);
        assert_eq!(loaded.ime.shuangpin_scheme, None);
        assert!(!loaded.ime.fuzzy_pinyin);
        assert!(loaded.ime.shift_toggle_en);
        assert_eq!(loaded.ime.page_size, DEFAULT_IME_PAGE_SIZE);
        assert!(loaded.ime.screen_hotwords_enabled);
        assert!(loaded.ime.learning_enabled);
        assert!(loaded.ime.autocorrect_enabled);
        assert_eq!(loaded.ime.ranking_mode, crate::state::ImeRankingMode::Msime);
        assert!(!loaded.ime.ai_completion_enabled);
        assert!(loaded.ime.ai_correction_enabled);
    }
}
