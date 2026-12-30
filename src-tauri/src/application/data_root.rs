//! 数据根目录：所有应用数据（设置、插件、模型等）的统一落位入口。
//!
//! 默认根目录为 `app_local_data_dir()`；用户可迁移到自定义位置（自动在其下创建
//! `SayItData` 专属子文件夹），并在默认目录保留 `data-root.json` 指针文件。
//! 已有业务数据/插件时迁移需重启生效；首次引导尚未安装模型或插件前允许原地切换，
//! 让后续下载的模型直接落到目标目录。

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

const POINTER_FILE: &str = "data-root.json";
/// 重置数据的标记文件，固定放在默认目录（和指针文件同级），下次启动最早期读取。
const RESET_MARKER_FILE: &str = "reset-pending.marker";
/// 选择自定义位置（含磁盘根目录）时自动创建的专属子文件夹名。
pub(crate) const CUSTOM_ROOT_SUBDIR: &str = "SayItData";

/// 参与迁移的数据条目白名单。指针文件本身与 WebView2 运行时缓存（`EBWebView`）
/// 固定留在默认目录：前者是定位新目录的锚点，后者由 WebView2 独占且无法重定位。
const MIGRATABLE_FILES: &[&str] = &[
    "say-it-state.json",
    "say-it-state.json.bak",
    "trusted-plugin-keys.json",
    "history.sqlite3",
    "history.sqlite3-shm",
    "history.sqlite3-wal",
    "history-recovery.json",
    "mcp-config.json",
    "persona-proposal.json",
    "subtitle-filter.json",
];
const MIGRATABLE_DIRS: &[&str] = &[
    "plugins",
    "plugin-data",
    "plugin-webviews",
    "cues",
    "models",
    // 开发者模式的听写追踪与录音：含原文和提示词，重置数据时要一起清掉。
    "dev-traces",
    // 会议录音。
    "meetings",
    // 历史记录按需保存的听写录音。
    "history-audio",
    // 录音识别结果缓存，含识别出的文字。
    "transcription-cache",
    // 应用内更新下载的安装包缓存。
    "updates",
    // 内置输入法外壳与词库等按需下载组件缓存。
    "ime",
    // ACP Agent 空沙箱目录：迁移与重置数据时一并清理。
    "acp-sandbox",
];

pub(crate) const MIGRATION_EVENT: &str = "data-root-migration";

static DATA_ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);
static MIGRATING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Deserialize, Serialize)]
struct PointerFile {
    root: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DataRootStatus {
    /// 本次进程实际使用中的根目录。
    pub(crate) active_root: String,
    /// 指针文件当前指向的根目录（迁移后与 active 不同，需重启）。
    pub(crate) configured_root: String,
    pub(crate) default_root: String,
    pub(crate) is_custom: bool,
    pub(crate) restart_required: bool,
}

fn default_root(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map_err(|error| format!("定位应用数据目录失败：{error}"))
}

/// 从指针文件解析生效的根目录；指针缺失、损坏或指向无效路径时回退默认目录。
fn resolve_root_from(default_root: &Path) -> PathBuf {
    let pointer = default_root.join(POINTER_FILE);
    let Ok(text) = std::fs::read_to_string(&pointer) else {
        return default_root.to_path_buf();
    };
    match serde_json::from_str::<PointerFile>(&text) {
        Ok(file) => {
            let root = PathBuf::from(file.root.trim());
            if root.is_absolute() && root.is_dir() {
                root
            } else {
                eprintln!(
                    "[data-root] 指针指向的目录无效，回退默认目录：{}",
                    root.display()
                );
                default_root.to_path_buf()
            }
        }
        Err(error) => {
            eprintln!("[data-root] 指针文件损坏，回退默认目录：{error}");
            default_root.to_path_buf()
        }
    }
}

/// 启动时调用一次；初始化生效数据根并把凭据主密钥固定在默认目录。
/// 首次引导阶段允许通过 `migrate_data_root` 原地更新生效数据根。
pub(crate) fn initialize(app: &AppHandle) -> Result<(), String> {
    let root = data_root(app)?;
    // 凭据主密钥始终留在当前用户的默认应用私有目录；即使用户把普通数据根迁到
    // 外置或共享位置，也不能让主密钥与可迁移数据一起移动。
    let credential_directory = default_root(app)?.join("credentials");
    crate::providers::credential_store::configure_local_vault(&credential_directory)?;
    if crate::debug_log_enabled() {
        eprintln!("[data-root] 数据根目录：{}", root.display());
    }
    Ok(())
}

/// 所有数据路径的唯一入口：返回本次进程生效的数据根目录（保证已创建）。
pub(crate) fn data_root(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(root) = DATA_ROOT
        .read()
        .map_err(|_| "数据目录状态锁已损坏".to_string())?
        .clone()
    {
        return Ok(root);
    }
    let mut slot = DATA_ROOT
        .write()
        .map_err(|_| "数据目录状态锁已损坏".to_string())?;
    if let Some(root) = slot.clone() {
        return Ok(root);
    }
    let default = default_root(app)?;
    std::fs::create_dir_all(&default).map_err(|error| format!("创建应用数据目录失败：{error}"))?;
    let resolved = resolve_root_from(&default);
    std::fs::create_dir_all(&resolved).map_err(|error| format!("创建数据根目录失败：{error}"))?;
    *slot = Some(resolved.clone());
    Ok(resolved)
}

/// 返回当前已初始化的数据根目录；未初始化（如单测环境）时返回 `None`。
pub(crate) fn current_data_root() -> Option<PathBuf> {
    DATA_ROOT.read().ok().and_then(|slot| slot.clone())
}

fn set_active_data_root(next: PathBuf) -> Result<(), String> {
    let mut slot = DATA_ROOT
        .write()
        .map_err(|_| "数据目录状态锁已损坏".to_string())?;
    *slot = Some(next);
    Ok(())
}

/// 解析用户选中的目标目录：
/// - 选中默认目录本身时直接返回（恢复默认不套子文件夹）；
/// - 末尾路径段已经是 `SayItData`（忽略大小写）时不重复嵌套，并统一去掉尾部路径分隔符；
/// - 其余任何绝对路径（含磁盘根目录如 `D:\`、`E:\`、`/` 或普通目录）自动在其下新建 `SayItData`。
pub(crate) fn resolve_custom_target_dir(selected: &Path, default: &Path) -> PathBuf {
    if same_path(selected, default) {
        return default.to_path_buf();
    }
    let already_named = selected
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(CUSTOM_ROOT_SUBDIR));
    if already_named {
        selected.components().collect()
    } else {
        selected.join(CUSTOM_ROOT_SUBDIR)
    }
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                } else if !matches!(
                    normalized.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    normalized.push(component);
                }
            }
            other => normalized.push(other),
        }
    }
    normalized
}

/// 在目录可能尚未创建时，把 `candidate` 规整到规范化祖先路径，便于和 `base_canonical` 比较。
pub(crate) fn resolve_canonical_prefix(candidate: &Path) -> Option<PathBuf> {
    let lexical = normalize_lexical(candidate);
    let mut suffix = Vec::new();
    let mut cursor = lexical.as_path();
    loop {
        if cursor.exists() {
            let mut resolved = std::fs::canonicalize(cursor).ok()?;
            for part in suffix.into_iter().rev() {
                resolved.push(part);
            }
            return Some(resolved);
        }
        let name = cursor.file_name()?.to_os_string();
        suffix.push(name);
        cursor = cursor.parent()?;
    }
}

pub(crate) fn is_migrating() -> bool {
    MIGRATING.load(Ordering::SeqCst)
}

/// 首次引导尚未完成、且未安装任何插件/模型包、无下载任务时，允许原地切换生效目录，
/// 让引导后续步骤下载的模型直接落到新目录，无需中途重启。
fn can_switch_immediately(app: &AppHandle) -> bool {
    if crate::providers::model_download::has_active_downloads() {
        return false;
    }
    let state = app.state::<crate::state::RuntimeState>();
    if state.updater_runtime.has_active_download() {
        return false;
    }
    let onboarding_incomplete = state
        .app_settings
        .lock()
        .map(|settings| settings.onboarding_version == 0)
        .unwrap_or(false);
    if !onboarding_incomplete {
        return false;
    }
    state
        .plugin_registry
        .lock()
        .map(|registry| registry.is_empty())
        .unwrap_or(false)
}

/// 数据根目录下的子目录（自动创建）。
pub(crate) fn data_subdir(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    let dir = data_root(app)?.join(name);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("创建数据子目录 {name} 失败：{error}"))?;
    Ok(dir)
}

/// 数据根目录下的文件路径（不创建文件，仅保证根目录存在）。
pub(crate) fn data_file(app: &AppHandle, name: &str) -> Result<PathBuf, String> {
    Ok(data_root(app)?.join(name))
}

fn status(app: &AppHandle) -> Result<DataRootStatus, String> {
    let default = default_root(app)?;
    let active = data_root(app)?;
    let configured = resolve_root_from(&default);
    Ok(DataRootStatus {
        active_root: active.display().to_string(),
        configured_root: configured.display().to_string(),
        default_root: default.display().to_string(),
        is_custom: !same_path(&configured, &default),
        restart_required: !same_path(&configured, &active),
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[tauri::command]
pub(crate) fn get_data_root_status(app: AppHandle) -> Result<DataRootStatus, String> {
    status(&app)
}

/// 主线程直接调用 `app.restart()` 会立即 `exit(0)` 而跳过 `RunEvent::Exit`，
/// 因此重启与重置数据前必须显式释放常驻子进程与资源，避免孤儿进程或目录句柄占用。
fn shutdown_runtimes_before_restart(app: &AppHandle, shutdown_ime: bool) {
    crate::desktop::spout_subtitle::shutdown();
    if shutdown_ime {
        crate::ime::shutdown(app);
    }
    crate::providers::local_llm::release(None);
    crate::application::history::close_wal_anchor();
    app.state::<crate::state::RuntimeState>()
        .acp_runtime
        .shutdown_all();
}

#[tauri::command]
pub(crate) fn restart_app(app: AppHandle) {
    shutdown_runtimes_before_restart(&app, true);
    app.restart();
}

/// 排队一次"重置数据"：只写标记文件后立即重启，真正的删除放到下次启动最早期
/// （见 `consume_pending_reset`）执行——此时历史数据库、状态文件都还没被任何模块
/// 打开过，删除不会遇到 Windows 下"文件被占用"的问题。
///
/// 只清空 `MIGRATABLE_FILES`/`MIGRATABLE_DIRS`（设置、历史、插件、模型等）；
/// 凭据库（`credentials/`）和数据根位置指针（`data-root.json`）不受影响。
#[tauri::command]
pub(crate) fn request_data_reset(app: AppHandle) -> Result<(), String> {
    let _ = crate::ime::suspend_for_migration(&app);
    let marker = default_root(&app)?.join(RESET_MARKER_FILE);
    std::fs::write(&marker, b"").map_err(|error| format!("创建重置标记失败：{error}"))?;
    shutdown_runtimes_before_restart(&app, false);
    app.restart();
}

/// 本次启动是否消费过重置标记。供 `import_legacy_settings` 判断要不要跳过
/// 从前端 localStorage 镜像导入——重置刚把后端数据清空，镜像里却仍是重置前的
/// 旧配置，照常导入会把「恢复到刚安装时的状态」整套撤销。
static RESET_CONSUMED: AtomicBool = AtomicBool::new(false);

pub(crate) fn reset_just_consumed() -> bool {
    RESET_CONSUMED.load(Ordering::Acquire)
}

/// 在 `.setup()` 最开始调用：如果存在待处理的重置标记，清空当前数据根目录下的
/// 可迁移数据并删除标记，再继续正常启动流程（后续模块会在空数据根上重新初始化）。
pub(crate) fn consume_pending_reset(app: &AppHandle) -> Result<(), String> {
    let marker = default_root(app)?.join(RESET_MARKER_FILE);
    if !marker.is_file() {
        return Ok(());
    }
    let root = data_root(app)?;
    let legacy_state_files = crate::persistence::legacy_state_files_to_reset(app)?;
    RESET_CONSUMED.store(true, Ordering::Release);
    apply_pending_reset(&marker, &root, &legacy_state_files)
}

/// `consume_pending_reset` 的可测核心：清空白名单条目与旧 identifier 状态文件，
/// 然后**无条件**消费标记。
///
/// 标记的消费不能取决于删除是否全部成功：`remove_migratable_entries` 是
/// 「尽力删除 + 汇总失败」语义，只要有一项失败就保留标记的话，下一次启动会把
/// 用户这期间重新配置的数据再清空一遍，如此反复，且用户完全无从察觉。
fn apply_pending_reset(
    marker: &Path,
    root: &Path,
    legacy_state_files: &[PathBuf],
) -> Result<(), String> {
    let mut failures = Vec::new();
    if let Err(error) = remove_migratable_entries(root) {
        failures.push(error);
    }
    for path in legacy_state_files {
        if path.is_file() {
            if let Err(error) = std::fs::remove_file(path) {
                failures.push(format!("{}: {error}", path.display()));
            }
        }
    }
    finish_pending_reset(marker, failures)
}

/// 无条件消费标记，再把删除阶段攒下的失败项汇报出去。
///
/// 顺序是关键：标记的删除**不能**放在 `failures` 的判空之后，否则「有条目删不掉」
/// 就会让标记留到下次启动，把用户这期间重新配置的数据再清空一遍。
fn finish_pending_reset(marker: &Path, failures: Vec<String>) -> Result<(), String> {
    if let Err(error) = std::fs::remove_file(marker) {
        return Err(format!(
            "删除重置标记失败：{error}；下次启动会重复清空数据，请手动删除 {}",
            marker.display()
        ));
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("以下条目未能删除，可手动清理：{}", failures.join("；")))
    }
}

#[tauri::command]
pub(crate) async fn migrate_data_root(
    app: AppHandle,
    target: String,
) -> Result<DataRootStatus, String> {
    if MIGRATING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有一次数据目录迁移正在进行".into());
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            MIGRATING.store(false, Ordering::SeqCst);
        }
    }
    let _guard = Guard;
    // 在持有 `MIGRATING` 后再复核活跃下载；`model_download::begin_download` 在
    // `ACTIVE_DOWNLOADS` 锁内反向检查 `is_migrating()`，形成线性化互斥。
    if crate::providers::model_download::has_active_downloads() {
        return Err("正在下载本地模型，请等待下载完成后再更改数据目录".into());
    }
    // 会议分轨正在写进 `meetings/`，迁移会把它们复制成半截文件并删掉原文件。
    let state = app.state::<crate::state::RuntimeState>();
    if state.updater_runtime.has_active_download() {
        return Err("正在下载应用更新，请等待下载完成后再更改数据目录".into());
    }
    let _meeting = state.meeting_runtime.hold_idle_for_migration().await?;
    // 迁移期间互斥 IME 启停与设置热重载，防止并发写入 `<data_root>/ime/` 或重开 `rime.dll`。
    let _ime = state.ime_runtime.hold_for_data_root_migration().await;

    let worker_app = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || migrate_blocking(&worker_app, &target))
        .await
        .map_err(|error| format!("迁移任务执行失败：{error}"))?;
    match &result {
        Ok(_) => emit_progress(&app, "done", 0, 0, 0, 0, None),
        Err(message) => emit_progress(&app, "failed", 0, 0, 0, 0, Some(message)),
    }
    result?;
    status(&app)
}

fn emit_progress(
    app: &AppHandle,
    phase: &str,
    copied_bytes: u64,
    total_bytes: u64,
    copied_files: u64,
    total_files: u64,
    message: Option<&str>,
) {
    let _ = app.emit(
        MIGRATION_EVENT,
        json!({
            "phase": phase,
            "copiedBytes": copied_bytes,
            "totalBytes": total_bytes,
            "copiedFiles": copied_files,
            "totalFiles": total_files,
            "message": message,
        }),
    );
}

fn migrate_blocking(app: &AppHandle, target: &str) -> Result<(), String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("目标目录不能为空".into());
    }
    let selected = PathBuf::from(target);
    if !selected.is_absolute() {
        return Err("目标目录必须是绝对路径".into());
    }
    let default = default_root(app)?;
    let current = data_root(app)?;
    let target = resolve_custom_target_dir(&selected, &default);

    // 上一次迁移尚未重启生效时，绝不能再迁一次。
    //
    // `current` 是本次进程生效根目录，而指针文件已经指向上一次的新目录，且旧根目录里的
    // 可迁移数据在上次迁移末尾就已被清空。此时再发起迁移，会收集到空计划、复制 0 个文件
    // 并把指针改写到新的空目录——重启后应用变成全新安装状态，真实数据留在上一次的目录里。
    ensure_previous_migration_applied(&default, &current)?;

    let canonical_current = std::fs::canonicalize(&current)
        .map_err(|error| format!("解析当前数据目录失败：{error}"))?;
    let canonical_default = std::fs::canonicalize(&default).unwrap_or_else(|_| default.clone());

    if let Some(resolved_target) = resolve_canonical_prefix(&target) {
        if resolved_target == canonical_current {
            return Err("目标目录与当前数据目录相同，无需迁移".into());
        }
        if resolved_target.starts_with(&canonical_current) {
            return Err("目标目录不能位于当前数据目录内部".into());
        }
    }

    let mut created_dirs = Vec::new();
    let mut cursor = target.as_path();
    while !cursor.exists() {
        created_dirs.push(cursor.to_path_buf());
        let Some(parent) = cursor.parent() else {
            break;
        };
        cursor = parent;
    }
    let cleanup_new_dirs = |dirs: &[PathBuf]| {
        for dir in dirs {
            let _ = std::fs::remove_dir(dir);
        }
    };
    std::fs::create_dir_all(&target).map_err(|error| {
        cleanup_new_dirs(&created_dirs);
        format!("创建目标目录失败：{error}")
    })?;
    let canonical_target = match std::fs::canonicalize(&target) {
        Ok(path) => path,
        Err(error) => {
            cleanup_new_dirs(&created_dirs);
            return Err(format!("解析目标目录失败：{error}"));
        }
    };

    if canonical_target == canonical_current {
        cleanup_new_dirs(&created_dirs);
        return Err("目标目录与当前数据目录相同，无需迁移".into());
    }
    if canonical_target.starts_with(&canonical_current) {
        cleanup_new_dirs(&created_dirs);
        return Err("目标目录不能位于当前数据目录内部".into());
    }
    let target_is_default = canonical_target == canonical_default;
    if let Err(error) = validate_target_contents(&target, target_is_default) {
        cleanup_new_dirs(&created_dirs);
        return Err(error);
    }
    if let Err(error) = probe_writable(&target) {
        cleanup_new_dirs(&created_dirs);
        return Err(error);
    }

    // 顺序不能反：`pause_for_data_root_migration` 会先停掉历史写入再做一次
    // `wal_checkpoint(TRUNCATE)`。若在它之前收集复制清单，checkpoint 之后新生成的
    // `history.sqlite3-wal` 就不在清单里，而迁移末尾的 `remove_migratable_entries`
    // 会把旧目录连同这个 wal 一起删掉——落在其中的提交静默丢失。
    if let Err(error) = crate::application::history::pause_for_data_root_migration(app) {
        cleanup_new_dirs(&created_dirs);
        return Err(error);
    }
    // 收集复制清单与清理旧目录前先停服并释放 librime 引擎句柄，防止 Windows 下 LevelDB 文件锁阻塞迁移。
    let ime_was_active = crate::ime::suspend_for_migration(app);
    // 暂停之后的每一条失败路径都必须先恢复历史写入与 IME 引擎，避免停留在暂停/回环态。
    let plan = match collect_migration_plan(&current) {
        Ok(plan) => plan,
        Err(error) => {
            cleanup_new_dirs(&created_dirs);
            crate::application::history::resume_after_data_root_migration();
            crate::ime::restore_after_failed_migration(app, ime_was_active);
            return Err(error);
        }
    };
    if let Err(error) = ensure_free_space(&target, plan.total_bytes) {
        cleanup_new_dirs(&created_dirs);
        crate::application::history::resume_after_data_root_migration();
        crate::ime::restore_after_failed_migration(app, ime_was_active);
        return Err(error);
    }

    let app_for_progress = app.clone();
    let mut last_emit = Instant::now();
    let total_bytes = plan.total_bytes;
    let total_files = plan.files.len() as u64;
    let mut progress = move |copied_bytes: u64, copied_files: u64, force: bool| {
        if force || last_emit.elapsed().as_millis() >= 100 {
            last_emit = Instant::now();
            emit_progress(
                &app_for_progress,
                "copying",
                copied_bytes,
                total_bytes,
                copied_files,
                total_files,
                None,
            );
        }
    };

    if let Err(error) = copy_and_verify(&current, &target, &plan, &mut progress) {
        cleanup_partial_target(&target);
        cleanup_new_dirs(&created_dirs);
        crate::application::history::resume_after_data_root_migration();
        crate::ime::restore_after_failed_migration(app, ime_was_active);
        return Err(error);
    }

    // 复制与校验都成功后才切换指针；指针始终写在默认目录。
    if target_is_default {
        if let Err(error) = remove_pointer(&default) {
            cleanup_partial_target(&target);
            cleanup_new_dirs(&created_dirs);
            crate::application::history::resume_after_data_root_migration();
            crate::ime::restore_after_failed_migration(app, ime_was_active);
            return Err(error);
        }
    } else if let Err(error) = write_pointer(&default, &target) {
        cleanup_partial_target(&target);
        cleanup_new_dirs(&created_dirs);
        crate::application::history::resume_after_data_root_migration();
        crate::ime::restore_after_failed_migration(app, ime_was_active);
        return Err(error);
    }

    // 迁移/切换前先关闭所有常驻 ACP 子进程，避免 Windows 下 `acp-sandbox` 被进程 cwd 锁住无法清理。
    app.state::<crate::state::RuntimeState>()
        .acp_runtime
        .shutdown_all();

    let live_switch = can_switch_immediately(app);
    if live_switch {
        // 首次引导尚未加载任何插件/模型，指针生效后立刻切换进程数据根，
        // 历史写入与锚点连接等旧目录清理完毕后再恢复，避免并发读把旧库句柄插回锚点。
        set_active_data_root(target.clone())?;
        crate::providers::model_download::remember_hashes_in(target.join("model-file-hashes.json"));
        if let Err(error) = crate::application::dev_trace::rebind_data_root(&target) {
            eprintln!("[data-root] 更新开发追踪目录失败：{error}");
        }
    } else {
        crate::application::model_residency::disable_until_restart();
        crate::providers::local_asr::cache::disable_until_restart()?;
        crate::providers::local_llm::release(None);
    }

    // 旧数据删除失败不回滚迁移（指针已切换），仅提示手动清理。
    let cleanup_res = remove_migratable_entries(&current);
    if live_switch {
        crate::application::history::resume_after_data_root_migration();
        crate::ime::restore_after_failed_migration(app, ime_was_active);
    }
    if let Err(warning) = cleanup_res {
        eprintln!("[data-root] 旧数据清理未完全成功：{warning}");
        return Err(format!(
            "迁移已完成并已切换到新目录，但旧数据清理未完全成功，可手动删除旧目录残留：{warning}"
        ));
    }
    Ok(())
}

struct MigrationPlan {
    /// 相对数据根目录的文件相对路径列表。
    files: Vec<PathBuf>,
    total_bytes: u64,
}

/// 迁移前置校验：指针文件指向的根目录必须就是本次进程生效的根目录。
///
/// 两者不一致意味着上一次迁移已经改了指针但还没重启，此时 `current` 是那个已经被
/// 搬空的旧目录——再迁一次会收集到空计划、复制 0 个文件并「校验通过」，然后把指针
/// 改写到新的空目录，重启后应用变成全新安装状态。
/// 迁移进行中、或已迁移但还没重启时，新写进数据目录的文件会留在旧目录里。
pub(crate) fn ensure_writable(app: &AppHandle) -> Result<(), String> {
    if is_migrating() {
        return Err("正在迁移数据目录，完成后再试".into());
    }
    ensure_previous_migration_applied(&default_root(app)?, &data_root(app)?)
        .map_err(|_| "数据目录已迁移，重启应用后再试".to_string())
}

fn ensure_previous_migration_applied(default: &Path, current: &Path) -> Result<(), String> {
    if same_path(&resolve_root_from(default), current) {
        Ok(())
    } else {
        Err("上一次迁移尚未生效，请先重启应用再更改数据目录".into())
    }
}

fn collect_migration_plan(source_root: &Path) -> Result<MigrationPlan, String> {
    let mut files = Vec::new();
    let mut total_bytes: u64 = 0;
    for name in MIGRATABLE_FILES {
        let path = source_root.join(name);
        if path.is_file() {
            total_bytes += file_size(&path)?;
            files.push(PathBuf::from(name));
        }
    }
    for name in MIGRATABLE_DIRS {
        let dir = source_root.join(name);
        if dir.is_dir() {
            collect_files_recursive(source_root, &dir, &mut files, &mut total_bytes)?;
        }
    }
    Ok(MigrationPlan { files, total_bytes })
}

fn collect_files_recursive(
    root: &Path,
    dir: &Path,
    files: &mut Vec<PathBuf>,
    total_bytes: &mut u64,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("读取目录 {} 失败：{error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("遍历目录 {} 失败：{error}", dir.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取目录项类型失败：{error}"))?;
        if file_type.is_symlink() {
            return Err(format!(
                "数据目录包含不允许迁移的符号链接：{}",
                entry.path().display()
            ));
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_files_recursive(root, &path, files, total_bytes)?;
        } else if file_type.is_file() {
            *total_bytes += file_size(&path)?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| format!("文件 {} 不在数据目录内", path.display()))?;
            files.push(relative.to_path_buf());
        }
    }
    Ok(())
}

fn file_size(path: &Path) -> Result<u64, String> {
    std::fs::metadata(path)
        .map(|meta| meta.len())
        .map_err(|error| format!("读取文件信息 {} 失败：{error}", path.display()))
}

fn validate_target_contents(target: &Path, target_is_default: bool) -> Result<(), String> {
    if target_is_default {
        // 迁回默认目录：默认目录里允许存在指针文件与 WebView2 缓存，
        // 但不允许已有数据条目，避免覆盖来历不明的文件。
        for name in MIGRATABLE_FILES.iter().chain(MIGRATABLE_DIRS.iter()) {
            if target.join(name).exists() {
                return Err(format!(
                    "默认目录中已存在 {name}，请先手动清理后再迁回默认位置"
                ));
            }
        }
        return Ok(());
    }
    let mut entries =
        std::fs::read_dir(target).map_err(|error| format!("读取目标目录失败：{error}"))?;
    if entries.next().is_some() {
        return Err("目标目录必须为空目录".into());
    }
    Ok(())
}

fn probe_writable(target: &Path) -> Result<(), String> {
    let probe = target.join(format!(".sayit-write-probe-{}", std::process::id()));
    std::fs::write(&probe, b"probe").map_err(|error| format!("目标目录不可写：{error}"))?;
    std::fs::remove_file(&probe).map_err(|error| format!("清理写入探针失败：{error}"))?;
    Ok(())
}

#[cfg(windows)]
fn free_space_bytes(path: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide = HSTRING::from(path.as_os_str());
    let mut free: u64 = 0;
    unsafe {
        GetDiskFreeSpaceExW(
            windows::core::PCWSTR(wide.as_ptr()),
            Some(&mut free),
            None,
            None,
        )
        .ok()
        .map(|_| free)
    }
}

#[cfg(target_os = "macos")]
fn free_space_bytes(path: &Path) -> Option<u64> {
    match crate::macos_native::volume_available_capacity(path) {
        Ok(capacity) => Some(capacity),
        Err(error) => {
            eprintln!("[data-root] {error}");
            None
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn free_space_bytes(_path: &Path) -> Option<u64> {
    None
}

fn ensure_free_space(target: &Path, required_bytes: u64) -> Result<(), String> {
    const MARGIN_BYTES: u64 = 64 * 1024 * 1024;
    if let Some(free) = free_space_bytes(target) {
        if free < required_bytes.saturating_add(MARGIN_BYTES) {
            return Err(format!(
                "目标磁盘剩余空间不足：需要约 {} MiB，可用 {} MiB",
                (required_bytes + MARGIN_BYTES) / 1024 / 1024,
                free / 1024 / 1024
            ));
        }
    }
    Ok(())
}

fn copy_and_verify(
    source_root: &Path,
    target_root: &Path,
    plan: &MigrationPlan,
    progress: &mut impl FnMut(u64, u64, bool),
) -> Result<(), String> {
    let mut copied_bytes: u64 = 0;
    let mut copied_files: u64 = 0;
    for relative in &plan.files {
        let from = source_root.join(relative);
        let to = target_root.join(relative);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建目录 {} 失败：{error}", parent.display()))?;
        }
        let bytes = std::fs::copy(&from, &to)
            .map_err(|error| format!("复制 {} 失败：{error}", relative.display()))?;
        copied_bytes += bytes;
        copied_files += 1;
        progress(copied_bytes, copied_files, false);
    }
    progress(copied_bytes, copied_files, true);

    // 校验：逐文件核对目标端存在性与字节数（以复制时源端大小为准）。
    let mut verified_bytes: u64 = 0;
    for relative in &plan.files {
        let to = target_root.join(relative);
        if !to.is_file() {
            return Err(format!("校验失败：目标缺少文件 {}", relative.display()));
        }
        verified_bytes += file_size(&to)?;
    }
    if verified_bytes != copied_bytes {
        return Err(format!(
            "校验失败：目标字节数 {verified_bytes} 与已复制字节数 {copied_bytes} 不一致"
        ));
    }
    Ok(())
}

fn cleanup_partial_target(target: &Path) {
    for name in MIGRATABLE_FILES {
        let path = target.join(name);
        if path.is_file() {
            let _ = std::fs::remove_file(path);
        }
    }
    for name in MIGRATABLE_DIRS {
        let path = target.join(name);
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

fn write_pointer(default_root: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(default_root)
        .map_err(|error| format!("创建默认数据目录失败：{error}"))?;
    let pointer = default_root.join(POINTER_FILE);
    let bytes = serde_json::to_vec_pretty(&PointerFile {
        root: target.display().to_string(),
    })
    .map_err(|error| error.to_string())?;
    crate::providers::credential_vault::write_private_file_atomically(&pointer, &bytes)
        .map_err(|error| format!("提交指针文件失败：{error}"))
}

fn remove_pointer(default_root: &Path) -> Result<(), String> {
    let pointer = default_root.join(POINTER_FILE);
    if pointer.exists() {
        std::fs::remove_file(&pointer).map_err(|error| format!("移除指针文件失败：{error}"))?;
    }
    Ok(())
}

fn remove_migratable_entries(root: &Path) -> Result<(), String> {
    let mut failures = Vec::new();
    for name in MIGRATABLE_FILES {
        let path = root.join(name);
        if path.is_file() {
            if let Err(error) = std::fs::remove_file(&path) {
                failures.push(format!("{name}: {error}"));
            }
        }
    }
    for name in MIGRATABLE_DIRS {
        let path = root.join(name);
        if path.is_dir() {
            if let Err(error) = std::fs::remove_dir_all(&path) {
                failures.push(format!("{name}: {error}"));
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("；"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "say-it-data-root-{tag}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    use uuid::Uuid;

    #[test]
    fn missing_pointer_falls_back_to_default() {
        let default = temp_dir("missing");
        assert_eq!(resolve_root_from(&default), default);
        std::fs::remove_dir_all(default).unwrap();
    }

    #[test]
    fn corrupt_pointer_falls_back_to_default() {
        let default = temp_dir("corrupt");
        std::fs::write(default.join(POINTER_FILE), b"not-json").unwrap();
        assert_eq!(resolve_root_from(&default), default);
        std::fs::remove_dir_all(default).unwrap();
    }

    #[test]
    fn pointer_to_nonexistent_dir_falls_back_to_default() {
        let default = temp_dir("dangling");
        let gone = default.join("gone-away");
        std::fs::write(
            default.join(POINTER_FILE),
            serde_json::to_vec(&PointerFile {
                root: gone.display().to_string(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(resolve_root_from(&default), default);
        std::fs::remove_dir_all(default).unwrap();
    }

    #[test]
    fn valid_pointer_resolves_to_custom_root() {
        let default = temp_dir("valid");
        let custom = temp_dir("valid-custom");
        std::fs::write(
            default.join(POINTER_FILE),
            serde_json::to_vec(&PointerFile {
                root: custom.display().to_string(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(resolve_root_from(&default), custom);
        std::fs::remove_dir_all(default).unwrap();
        std::fs::remove_dir_all(custom).unwrap();
    }

    fn seed_source(root: &Path) {
        std::fs::write(root.join("say-it-state.json"), b"{\"a\":1}").unwrap();
        std::fs::create_dir_all(root.join("plugins/demo")).unwrap();
        std::fs::write(root.join("plugins/demo/manifest.json"), b"{}").unwrap();
        std::fs::create_dir_all(root.join("cues")).unwrap();
        std::fs::write(root.join("cues/start.audio"), vec![7u8; 128]).unwrap();
        // 白名单之外的内容不应被迁移或删除。
        std::fs::write(root.join(POINTER_FILE), b"{\"root\":\"x\"}").unwrap();
        std::fs::create_dir_all(root.join("EBWebView")).unwrap();
        std::fs::write(root.join("EBWebView/cache.bin"), b"cache").unwrap();
    }

    #[test]
    fn copy_verify_and_cleanup_moves_whitelist_only() {
        let source = temp_dir("copy-src");
        let target = temp_dir("copy-dst");
        seed_source(&source);

        let plan = collect_migration_plan(&source).unwrap();
        assert_eq!(plan.files.len(), 3);
        copy_and_verify(&source, &target, &plan, &mut |_, _, _| {}).unwrap();
        assert!(target.join("say-it-state.json").is_file());
        assert!(target.join("plugins/demo/manifest.json").is_file());
        assert!(target.join("cues/start.audio").is_file());
        assert!(!target.join(POINTER_FILE).exists());
        assert!(!target.join("EBWebView").exists());

        remove_migratable_entries(&source).unwrap();
        assert!(!source.join("say-it-state.json").exists());
        assert!(!source.join("plugins").exists());
        assert!(source.join(POINTER_FILE).exists());
        assert!(source.join("EBWebView/cache.bin").is_file());

        std::fs::remove_dir_all(source).unwrap();
        std::fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn failed_copy_cleans_partial_target_and_keeps_source() {
        let source = temp_dir("fail-src");
        let target = temp_dir("fail-dst");
        seed_source(&source);
        // 让 cues/start.audio 的目标位置被同名目录占用，制造复制失败。
        std::fs::create_dir_all(target.join("cues/start.audio")).unwrap();

        let plan = collect_migration_plan(&source).unwrap();
        let result = copy_and_verify(&source, &target, &plan, &mut |_, _, _| {});
        assert!(result.is_err());
        cleanup_partial_target(&target);
        assert!(!target.join("say-it-state.json").exists());
        assert!(!target.join("plugins").exists());
        assert!(!target.join("cues").exists());
        assert!(source.join("say-it-state.json").is_file());
        assert!(source.join("plugins/demo/manifest.json").is_file());

        std::fs::remove_dir_all(source).unwrap();
        std::fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn pointer_write_and_remove_round_trip() {
        let default = temp_dir("pointer");
        let custom = temp_dir("pointer-custom");
        write_pointer(&default, &custom).unwrap();
        assert_eq!(resolve_root_from(&default), custom);
        remove_pointer(&default).unwrap();
        assert_eq!(resolve_root_from(&default), default);
        std::fs::remove_dir_all(default).unwrap();
        std::fs::remove_dir_all(custom).unwrap();
    }

    #[test]
    fn non_default_target_must_be_empty() {
        let target = temp_dir("nonempty");
        std::fs::write(target.join("existing.txt"), b"x").unwrap();
        assert!(validate_target_contents(&target, false).is_err());
        std::fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn default_target_rejects_existing_data_entries() {
        let target = temp_dir("default-conflict");
        std::fs::write(target.join(POINTER_FILE), b"{}").unwrap();
        assert!(validate_target_contents(&target, true).is_ok());
        std::fs::create_dir_all(target.join("plugins")).unwrap();
        assert!(validate_target_contents(&target, true).is_err());
        std::fs::remove_dir_all(target).unwrap();
    }

    /// 回归：上一次迁移改了指针但还没重启时，必须拒绝再次迁移。
    ///
    /// 此时进程仍在旧根目录，而旧目录的可迁移数据在上次迁移末尾已被清空。再迁一次
    /// 会在这个空目录上收集到空计划、复制 0 个文件并「校验通过」，然后把指针改写到
    /// 新的空目录——重启后应用变成全新安装状态，真实数据留在上一次的目录里且 UI
    /// 不会给出任何指向它的线索。
    #[test]
    fn migration_is_refused_until_the_previous_one_takes_effect() {
        let default = temp_dir("migrate-guard-default");
        let migrated = temp_dir("migrate-guard-new");

        // 指针缺失：生效目录就是默认目录，允许迁移。
        assert!(ensure_previous_migration_applied(&default, &default).is_ok());

        // 指针已指向新目录，但本次进程仍在默认目录 —— 必须拒绝。
        std::fs::write(
            default.join(POINTER_FILE),
            serde_json::to_vec(&PointerFile {
                root: migrated.display().to_string(),
            })
            .unwrap(),
        )
        .unwrap();
        let refused = ensure_previous_migration_applied(&default, &default);
        assert!(refused.is_err(), "指针已切换却未重启时不得再次迁移");
        assert!(refused.unwrap_err().contains("重启"), "错误信息应当告诉用户去重启");

        // 重启之后：生效目录与指针一致，恢复允许。
        assert!(ensure_previous_migration_applied(&default, &migrated).is_ok());

        let _ = std::fs::remove_dir_all(&default);
        let _ = std::fs::remove_dir_all(&migrated);
    }

    #[test]
    fn pending_reset_clears_whitelist_legacy_state_and_marker() {
        let root = temp_dir("reset-ok");
        seed_source(&root);
        let marker = root.join(RESET_MARKER_FILE);
        std::fs::write(&marker, b"").unwrap();
        let legacy_dir = temp_dir("reset-ok-legacy");
        let legacy = legacy_dir.join("say-it-state.json");
        std::fs::write(&legacy, b"{\"old\":true}").unwrap();
        std::fs::write(legacy.with_extension("json.bak"), b"{\"old\":true}").unwrap();

        apply_pending_reset(
            &marker,
            &root,
            &[legacy.with_extension("json.bak"), legacy.clone()],
        )
        .expect("全部删除成功时应当返回 Ok");

        assert!(!root.join("say-it-state.json").exists(), "状态文件应被删除");
        assert!(!root.join("plugins").exists(), "插件目录应被删除");
        assert!(!root.join("cues").exists(), "提示音目录应被删除");
        // 旧 identifier 状态文件必须一并清掉，否则重启后 load_persisted_state
        // 会回退过去，把改包名之前的配置复活。
        assert!(!legacy.exists(), "旧 identifier 状态文件应被删除");
        assert!(
            !legacy.with_extension("json.bak").exists(),
            "旧 identifier 备份应被删除"
        );
        // 白名单之外的内容不受影响。
        assert!(root.join(POINTER_FILE).exists(), "指针文件应保留");
        assert!(root.join("EBWebView/cache.bin").exists(), "WebView 缓存应保留");
        assert!(!marker.exists(), "标记应被消费");
    }

    /// 回归：删除条目部分失败时，标记仍必须被消费。
    /// 否则下一次启动会把用户这期间重新配置的数据再清空一遍，如此反复，
    /// 而 release 没有控制台，用户完全无从察觉。
    #[test]
    fn pending_reset_consumes_marker_even_when_some_entries_fail() {
        let root = temp_dir("reset-partial");
        let marker = root.join(RESET_MARKER_FILE);
        std::fs::write(&marker, b"").unwrap();

        let outcome = finish_pending_reset(&marker, vec!["models: 文件被占用".into()]);

        assert!(outcome.is_err(), "存在删不掉的条目时应当汇报失败");
        assert!(
            outcome.unwrap_err().contains("models"),
            "失败信息应当指出是哪个条目，便于用户手动清理"
        );
        assert!(!marker.exists(), "标记必须被消费，不能留到下次启动重复清空");
    }

    #[test]
    fn custom_target_appends_dedicated_subdir_without_nesting() {
        let default = temp_dir("resolve-default");
        // 恢复默认位置不套子文件夹。
        assert_eq!(resolve_custom_target_dir(&default, &default), default);

        // 普通目录自动新建 SayItData 子文件夹。
        let custom = temp_dir("resolve-custom");
        assert_eq!(
            resolve_custom_target_dir(&custom, &default),
            custom.join(CUSTOM_ROOT_SUBDIR)
        );

        // 末尾已是 SayItData（含不同大小写或尾斜杠）时不重复嵌套。
        let already = custom.join("SayItData");
        assert_eq!(resolve_custom_target_dir(&already, &default), already);
        let lower = custom.join("sayitdata");
        assert_eq!(resolve_custom_target_dir(&lower, &default), lower);

        // 磁盘根目录自动追加 SayItData，且末尾已是 SayItData 时统一去掉尾斜杠。
        #[cfg(windows)]
        {
            assert_eq!(
                resolve_custom_target_dir(Path::new(r"D:\"), &default),
                PathBuf::from(r"D:\SayItData")
            );
            assert_eq!(
                resolve_custom_target_dir(Path::new(r"E:\SayItData\"), &default),
                PathBuf::from(r"E:\SayItData")
            );
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                resolve_custom_target_dir(Path::new("/"), &default),
                PathBuf::from("/SayItData")
            );
            assert_eq!(
                resolve_custom_target_dir(Path::new("/Volumes/ExternalSSD"), &default),
                PathBuf::from("/Volumes/ExternalSSD/SayItData")
            );
            assert_eq!(
                resolve_custom_target_dir(Path::new("/Volumes/ExternalSSD/SayItData/"), &default),
                PathBuf::from("/Volumes/ExternalSSD/SayItData")
            );
        }

        let _ = std::fs::remove_dir_all(&default);
        let _ = std::fs::remove_dir_all(&custom);
    }

    #[test]
    fn canonical_prefix_detects_nonexistent_child_inside_current_root() {
        let current = temp_dir("prefix-current");
        let canonical = std::fs::canonicalize(&current).unwrap();
        let nested = current.join("sub").join(CUSTOM_ROOT_SUBDIR);
        let resolved = resolve_canonical_prefix(&nested).unwrap();
        assert!(resolved.starts_with(&canonical));

        let with_parent_dir = current.join("nonexistent").join("..").join("sub");
        let resolved_parent = resolve_canonical_prefix(&with_parent_dir).unwrap();
        assert!(resolved_parent.starts_with(&canonical));

        let sibling = current.parent().unwrap().join("sayit-sibling-nonexistent");
        let resolved_sibling = resolve_canonical_prefix(&sibling).unwrap();
        assert!(!resolved_sibling.starts_with(&canonical));

        let _ = std::fs::remove_dir_all(&current);
    }
}
