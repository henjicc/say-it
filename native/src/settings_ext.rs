//! 设置页扩展能力：数据目录迁移、全局系统毛玻璃、本地 MCP 接入、软件更新、静音断流、完整诊断包与本地重置。
//!
//! 正式版支持默认数据目录与自定义 `SayItData` 迁移，并沿用 `data-root.json` 指针文件；
//! 启用 `beta-isolated` 特性时严格隔离于测试版目录（`com.henjicc.sayit.nshbeta` / `SayItBetaData`）。
//! 无论何种模式均绝不移动或删除默认目录中的 `credentials/` 本地凭据库。

use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    OnceLock, RwLock,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

pub const UPDATE_DIALOG: (Page, usize) = (Page::Settings, 10);
pub const CONTENT_DIAG_DIALOG: (Page, usize) = (Page::Settings, 11);
pub const CLEAR_LOGS_DIALOG: (Page, usize) = (Page::Settings, 12);
pub const RESET_DATA_DIALOG: (Page, usize) = (Page::Settings, 13);
pub const ROLLBACK_LEGACY_DIALOG: (Page, usize) = (Page::Settings, 14);

const RELEASES_PAGE: &str = "https://github.com/henjicc/say-it/releases";
const CUSTOM_ROOT_SUBDIR: &str = crate::identity::CUSTOM_ROOT_SUBDIR;
const FORBIDDEN_PROD_NAMES: &[&str] = &["SayItData", "com.henjicc.sayit"];
const PRODUCTION_ARTIFACT_FILES: &[&str] = &["say-it-state.json"];
const POINTER_FILE: &str = "data-root.json";
const MIGRATED_BACKUPS_DIR: &str = "migrated-backups";
const DISK_SPACE_SAFETY_MARGIN: u64 = 64 * 1024 * 1024;
const COPY_CHUNK_BYTES: usize = 256 * 1024;
const LOGS_DIR: &str = "logs";
const RUNTIME_LOG_PREFIX: &str = "say-it";
const CONTENT_LOG_PREFIX: &str = "say-it-content";
const CONTENT_DIAG_DURATION: Duration = Duration::from_secs(30 * 60);
const MAX_DIAG_LOG_LINES: usize = 200;
const MAX_BUNDLE_FILES: usize = 64;
const MAX_BUNDLE_FILE_BYTES: usize = 4 * 1024 * 1024;
const MAX_BUNDLE_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// 正式版与测试版共用的可随 `effective_data_dir()` 迁移与重置的普通文件白名单（绝不包含 `credentials/` 与 `data-root.json`）。
const MIGRATABLE_COMMON_FILES: &[&str] = &[
    crate::mcp::MCP_CONFIG_FILE,
    crate::mcp::PROPOSAL_FILE,
    "subtitle-filter.json",
    "trusted-plugin-keys.json",
    crate::history_db::HISTORY_DB_FILE,
    crate::history_db::HISTORY_DB_WAL_FILE,
    crate::history_db::HISTORY_DB_SHM_FILE,
    crate::history_db::RECOVERY_NOTICE_FILE,
    "model-file-hashes.json",
    "model-hashes.json",
];
const MIGRATABLE_DIRS: &[&str] = &[
    "model-packs",
    "models",
    "plugins",
    "plugin-data",
    "plugin-webviews",
    "cues",
    "logs",
    "meetings",
    "history-audio",
    "transcription-cache",
    "updates",
    "dev-traces",
    "ime",
    "acp-sandbox",
    "connectors",
];
const RUNTIME_LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;
const CONTENT_LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;
const RUNTIME_LOG_TOTAL_MAX_BYTES: u64 = 50 * 1024 * 1024;
const CONTENT_LOG_TOTAL_MAX_BYTES: u64 = 10 * 1024 * 1024;
const RUNTIME_LOG_RETENTION: Duration = Duration::from_secs(7 * 24 * 3600);
const CONTENT_LOG_RETENTION: Duration = Duration::from_secs(24 * 3600);
/// 仅在执行完整重置时额外清理的默认私有目录子项。
const RESETTABLE_DEFAULT_DIRS: &[&str] = &[MIGRATED_BACKUPS_DIR];
/// 正式版专属的旧版持久化与升级备份文件（仅在 `!beta_isolated` 正式版迁移与重置时处理；仅删除非符号链接普通文件，绝不触碰 `credentials/` 与 `data-root.json`）。
const RESETTABLE_FORMAL_ARTIFACT_FILES: &[&str] = &[
    "say-it-state.json",
    "say-it-state.json.bak",
    "history.sqlite3.pre-native-upgrade.bak",
    "history.sqlite3.pre-native-upgrade.bak-wal",
    "history.sqlite3.pre-native-upgrade.bak-shm",
];

fn whitelisted_files_for_mode(beta_isolated: bool) -> impl Iterator<Item = &'static str> {
    MIGRATABLE_COMMON_FILES.iter().copied().chain(
        (!beta_isolated)
            .then_some(RESETTABLE_FORMAL_ARTIFACT_FILES)
            .into_iter()
            .flatten()
            .copied(),
    )
}
const DISABLED_PLUGIN_MARKER_PREFIX: &str = "disabled-";

static DATA_ROOT_SLOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();
/// 单原子门控状态机：最高位表示迁移/重置独占锁，其余低位表示活跃业务写者计数（单变量 CAS 避免 ARM64 跨原子重排）。
const GATE_LOCK_BIT: usize = 1usize << (usize::BITS - 1);
static DATA_ROOT_GATE: AtomicUsize = AtomicUsize::new(0);

fn root_slot() -> &'static RwLock<Option<PathBuf>> {
    DATA_ROOT_SLOT.get_or_init(|| RwLock::new(None))
}

pub(crate) fn is_data_root_op_active() -> bool {
    (DATA_ROOT_GATE.load(Ordering::Acquire) & GATE_LOCK_BIT) != 0
}

pub const UI_LOCALES: [(&str, &str); 4] = [
    ("system", "跟随系统"),
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("en", "English"),
];

pub fn locale_label(code: &str) -> &'static str {
    UI_LOCALES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("跟随系统", |(_, l)| *l)
}

/// 「跟随系统」固定按操作系统语言显示（对齐 ui/src/components/ui/LanguageSelect.tsx），防止误切陌生语言后找不到切回入口。
pub fn system_locale_label() -> String {
    crate::i18n::t_for(crate::i18n::detect_system_locale(), "跟随系统").into_owned()
}

pub fn locale_display_label(code: &str) -> String {
    match code {
        "zh-Hans" => "简体中文".into(),
        "zh-Hant" => "繁體中文".into(),
        "en" => "English".into(),
        _ => system_locale_label(),
    }
}

pub(crate) use crate::engine::cloud::wire::{
    NSH_PRODUCT_ID as NSH_UPDATER_PRODUCT_ID, NSH_UPDATER_ASSET_PREFIXES, NSH_UPDATER_CHANNEL,
    NSH_UPDATER_DISABLED_REASON, NSH_UPDATER_INSTALL_SUPPORTED,
};

const UPDATER_INSTALL_SUPPORTED: bool = crate::identity::UPDATER_INSTALL_SUPPORTED;
const PROD_UPDATER_CHANNELS: &[&str] = &["stable", "beta"];
const PROD_UPDATER_ASSET_PREFIXES: &[&str] = &["SayIt_", "SayIt-", "say-it_", "say-it-"];

/// 当前构建版本号：正式版直接对齐 `CARGO_PKG_VERSION`，测试版隔离模式附加 `-nsh-beta` 后缀。
pub(crate) fn app_version() -> &'static str {
    crate::identity::DISPLAY_VERSION
}

/// 仅用于展示当前构建对齐的正式版功能基线版本。
pub(crate) fn parity_base_version() -> &'static str {
    static BASE: OnceLock<String> = OnceLock::new();
    BASE.get_or_init(|| {
        serde_json::from_str::<serde_json::Value>(include_str!("../../src-tauri/tauri.conf.json"))
            .ok()
            .and_then(|v| v["version"].as_str().map(str::to_owned))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "unknown".to_owned())
    })
}

fn expected_installer_ext() -> &'static str {
    if cfg!(target_os = "macos") {
        ".dmg"
    } else {
        ".exe"
    }
}

fn validate_safe_installer_filename(filename: &str) -> Result<String, String> {
    if filename.is_empty()
        || filename == "."
        || filename == ".."
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || !filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(format!("安装包文件名非法：{filename}"));
    }
    let lower = filename.to_ascii_lowercase();
    if !lower.ends_with(expected_installer_ext()) {
        return Err(format!("安装包扩展名与当前平台不匹配：{filename}"));
    }
    Ok(lower)
}

/// 校验测试版隔离资产归属：必须匹配原生测试版产品身份、通道、安全文件名与测试版前缀。
pub(crate) fn validate_nsh_asset_ownership(
    product_id: &str,
    channel: &str,
    filename: &str,
) -> Result<(), String> {
    if product_id.trim() != NSH_UPDATER_PRODUCT_ID {
        return Err(format!(
            "更新资产归属产品（{product_id}）与原生测试版（{NSH_UPDATER_PRODUCT_ID}）不一致，已拒绝"
        ));
    }
    if channel.trim() != NSH_UPDATER_CHANNEL {
        return Err(format!(
            "更新通道「{channel}」不属于原生测试版独立通道（{NSH_UPDATER_CHANNEL}），已拒绝"
        ));
    }
    let lower = validate_safe_installer_filename(filename)?;
    let has_beta_prefix = NSH_UPDATER_ASSET_PREFIXES
        .iter()
        .any(|p| lower.starts_with(&p.to_ascii_lowercase()));
    if !has_beta_prefix {
        return Err(format!(
            "安装包「{filename}」不是原生测试版专属资产（可能属于正式版），已拒绝操作"
        ));
    }
    Ok(())
}

pub(crate) fn validate_nsh_update_download(
    available: &crate::engine::cloud::wire::WireAvailableUpdate,
) -> Result<(), String> {
    if !NSH_UPDATER_INSTALL_SUPPORTED {
        return Err(NSH_UPDATER_DISABLED_REASON.into());
    }
    validate_nsh_asset_ownership(&available.product_id, &available.channel, &available.filename)
}

pub(crate) fn validate_nsh_update_install(
    product_id: &str,
    updates_dir: &Path,
    filename: &str,
    size_bytes: u64,
    sha256: &str,
) -> Result<(), String> {
    if !NSH_UPDATER_INSTALL_SUPPORTED {
        return Err(NSH_UPDATER_DISABLED_REASON.into());
    }
    validate_nsh_asset_ownership(product_id, NSH_UPDATER_CHANNEL, filename)?;
    if !updates_dir.is_absolute() || path_is_production_dir(updates_dir) {
        return Err("更新缓存目录非法或指向正式版目录，已拒绝安装".into());
    }
    if size_bytes == 0 || sha256.trim().len() != 64 {
        return Err("安装包元数据无效，已拒绝安装".into());
    }
    let candidate = updates_dir.join(filename);
    if !candidate.is_file() {
        return Err("未找到已校验的原生测试版安装包".into());
    }
    Ok(())
}

/// 按当前构建产品身份校验更新资产归属（正式版走官方通道，测试版隔离模式走 NSH 测试版守卫）。
pub(crate) fn validate_asset_ownership(
    product_id: &str,
    channel: &str,
    filename: &str,
) -> Result<(), String> {
    if crate::identity::IS_BETA {
        return validate_nsh_asset_ownership(product_id, channel, filename);
    }
    if product_id.trim() != crate::identity::PRODUCT_ID {
        return Err(format!(
            "更新资产归属产品（{product_id}）与当前应用（{}）不一致，已拒绝",
            crate::identity::PRODUCT_ID
        ));
    }
    if !PROD_UPDATER_CHANNELS.contains(&channel.trim()) {
        return Err(format!("更新通道「{channel}」无效，已拒绝"));
    }
    let lower = validate_safe_installer_filename(filename)?;
    let has_forbidden_beta_prefix = NSH_UPDATER_ASSET_PREFIXES
        .iter()
        .any(|p| lower.starts_with(&p.to_ascii_lowercase()));
    let has_prod_prefix = PROD_UPDATER_ASSET_PREFIXES
        .iter()
        .any(|p| lower.starts_with(&p.to_ascii_lowercase()));
    if has_forbidden_beta_prefix || !has_prod_prefix {
        return Err(format!("安装包「{filename}」与正式版资产命名规则不匹配，已拒绝操作"));
    }
    Ok(())
}

pub(crate) fn validate_update_download(
    available: &crate::engine::cloud::wire::WireAvailableUpdate,
) -> Result<(), String> {
    if crate::identity::IS_BETA {
        return validate_nsh_update_download(available);
    }
    validate_asset_ownership(&available.product_id, &available.channel, &available.filename)
}

pub(crate) fn validate_update_install(
    product_id: &str,
    updates_dir: &Path,
    filename: &str,
    size_bytes: u64,
    sha256: &str,
) -> Result<(), String> {
    validate_update_install_for_channel(
        product_id,
        crate::identity::UPDATER_DEFAULT_CHANNEL,
        updates_dir,
        filename,
        size_bytes,
        sha256,
    )
}

pub(crate) fn validate_update_install_for_channel(
    product_id: &str,
    channel: &str,
    updates_dir: &Path,
    filename: &str,
    size_bytes: u64,
    sha256: &str,
) -> Result<(), String> {
    if crate::identity::IS_BETA {
        validate_nsh_asset_ownership(product_id, channel, filename)?;
        return validate_nsh_update_install(product_id, updates_dir, filename, size_bytes, sha256);
    }
    validate_asset_ownership(product_id, channel, filename)?;
    if !updates_dir.is_absolute() {
        return Err("更新缓存目录非法，已拒绝安装".into());
    }
    if size_bytes == 0 || sha256.trim().len() != 64 {
        return Err("安装包元数据无效，已拒绝安装".into());
    }
    let candidate = updates_dir.join(filename);
    if !candidate.is_file() {
        return Err("未找到已校验的安装包".into());
    }
    Ok(())
}

fn verify_downloaded_installer_file(
    product_id: &str,
    channel: &str,
    updates_dir: &Path,
    filename: &str,
    size_bytes: u64,
    sha256: &str,
) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    validate_update_install_for_channel(
        product_id,
        channel,
        updates_dir,
        filename,
        size_bytes,
        sha256,
    )?;
    let path = updates_dir.join(filename);
    verify_no_link_in_ancestors(&path)?;
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|_| "安装包文件已丢失，请重新下载".to_owned())?;
    if meta.file_type().is_symlink() || crate::mcp::is_link_or_junction(&meta) || !meta.is_file() {
        return Err("安装包路径异常，已拒绝启动".into());
    }
    let expected_sha = sha256.trim().to_ascii_lowercase();
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("安装包校验哈希格式无效，已拒绝启动".into());
    }
    let mut file =
        std::fs::File::open(&path).map_err(|e| format!("读取安装包文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut actual_size = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("校验安装包失败：{e}"))?;
        if n == 0 {
            break;
        }
        actual_size = actual_size.saturating_add(n as u64);
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut actual_sha = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut actual_sha, "{b:02x}");
    }
    if actual_size != size_bytes || actual_sha != expected_sha {
        return Err("安装包完整性校验未通过，请重新下载".into());
    }
    Ok(path)
}

#[cfg(any(windows, test))]
fn installer_launch_args(pass_update_flag: bool) -> &'static [&'static str] {
    if pass_update_flag { &["/UPDATE"] } else { &[] }
}

fn spawn_installer_process(path: &Path, pass_update_flag: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new(path)
            .args(installer_launch_args(pass_update_flag))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("启动安装程序失败：{e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = pass_update_flag;
        let output = std::process::Command::new("/usr/bin/open")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("打开安装包失败：{e}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if detail.is_empty() {
                match output.status.code() {
                    Some(code) => format!("打开安装包失败（退出码 {code}）"),
                    None => format!("打开安装包失败：{}", output.status),
                }
            } else {
                format!("打开安装包失败：{detail}")
            });
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (path, pass_update_flag);
        Err("当前平台暂不支持自动唤起安装".into())
    }
}

fn launch_verified_installer(
    product_id: &str,
    channel: &str,
    updates_dir: &Path,
    filename: &str,
    size_bytes: u64,
    sha256: &str,
    pass_update_flag: bool,
) -> Result<(), String> {
    let path = verify_downloaded_installer_file(
        product_id,
        channel,
        updates_dir,
        filename,
        size_bytes,
        sha256,
    )?;
    spawn_installer_process(&path, pass_update_flag)
}

fn finalize_db_and_local_llm_for_rollback(data_dir: Option<&Path>) -> Result<(), String> {
    if let Some(dir) = data_dir {
        crate::history_db::normalize_formal_smart_input_json(dir)?;
        crate::history_db::wal_checkpoint_truncate(dir);
        crate::history_db::release_cached_connection();
    }
    crate::engine::residency::release();
    Ok(())
}

/// 回退启动收尾严格按顺序执行：先校验安装包 → 收尾数据库与本地模型 → 启动安装器 → 成功后清理明文快照。
fn run_legacy_rollback_launch_steps<V, F, L, C>(
    verify: V,
    finalize_db_and_llm: F,
    launch_installer: L,
    cleanup_snapshots: C,
) -> Result<(), String>
where
    V: FnOnce() -> Result<PathBuf, String>,
    F: FnOnce() -> Result<(), String>,
    L: FnOnce(&Path) -> Result<(), String>,
    C: FnOnce() -> Result<(), String>,
{
    let installer_path = verify()?;
    finalize_db_and_llm()?;
    launch_installer(&installer_path)?;
    if let Err(err) = cleanup_snapshots() {
        crate::dlog!("[rollback] 清理 MCP 明文快照失败：{err}");
    }
    Ok(())
}

fn begin_rollback_download_state(u: &mut UpdateSnapshot, total_bytes: u64) {
    // 回退下载会清理 updates/ 中其他安装包，同步清空旧的更新就绪状态。
    u.ready_path = None;
    u.installer_opened = false;
    u.rollback = RollbackSnapshot {
        downloading: true,
        downloaded_bytes: 0,
        total_bytes,
        launching: false,
        error: String::new(),
    };
}

fn has_legacy_state_file(data_dir: Option<&Path>) -> bool {
    data_dir.is_some_and(|dir| {
        let path = dir.join("say-it-state.json");
        std::fs::symlink_metadata(&path)
            .ok()
            .is_some_and(|meta| !crate::mcp::is_link_or_junction(&meta) && meta.is_file())
    })
}

fn rollback_dialog_notices(has_legacy_state: bool, is_macos: bool) -> Vec<&'static str> {
    let mut items = vec![
        if has_legacy_state {
            "设置会回到升级那一刻，在新版中修改的设置不会带回旧版。"
        } else {
            "旧版会按全新安装启动。"
        },
        "历史记录会保留，在新版中新增的记录回到旧版后也可继续查看。",
        "新版里新下载的本地模型需要重新下载。",
        "新版里新增或修改的自定义接口密钥、插件密钥、插件登录和 OBS 密码需要重新填写。",
        "曾在外部 AI 工具里用过说吧的，请先退出对应工具。",
        "装回旧版后软件仍会提示更新，如暂不升级可在更新提示中选择忽略。",
    ];
    if is_macos {
        items.insert(5, "替换后可能需要在系统设置中重新授权辅助功能等系统权限。");
    }
    items
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub prerelease: bool,
    pub published_at: String,
    pub body: String,
    pub html_url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RollbackSnapshot {
    pub downloading: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub launching: bool,
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateSnapshot {
    pub checking: bool,
    pub checked: bool,
    pub source: Option<String>,
    pub available: Option<ReleaseInfo>,
    pub(crate) wire_available: Option<crate::engine::cloud::wire::WireAvailableUpdate>,
    pub downloading: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub ready_path: Option<PathBuf>,
    pub installing: bool,
    pub installer_opened: bool,
    pub error: String,
    pub rollback: RollbackSnapshot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataRootStatus {
    pub active_root: PathBuf,
    pub configured_root: PathBuf,
    pub default_root: PathBuf,
    pub is_custom: bool,
    pub restart_required: bool,
    pub fallback_notice: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationOutcome {
    pub status: DataRootStatus,
    pub backup_dir: Option<PathBuf>,
    pub cleanup_warnings: Vec<String>,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct PointerFile {
    root: String,
}

/// 业务写路径在操作测试版数据目录（录音、下载、提示音、日志、MCP、开发者采样）期间持有的轻量守卫；
/// 与 `MigrateLock` 配合确保迁移/重置期间绝无并发文件写入，且零阻塞主线程。
pub(crate) struct DataWriteGuard {
    _private: (),
}

impl Drop for DataWriteGuard {
    fn drop(&mut self) {
        DATA_ROOT_GATE.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn try_enter_data_write() -> Result<DataWriteGuard, String> {
    let mut cur = DATA_ROOT_GATE.load(Ordering::Acquire);
    loop {
        if (cur & GATE_LOCK_BIT) != 0 {
            return Err("数据目录正在迁移或重置中，请稍后重试".into());
        }
        let next = cur
            .checked_add(1)
            .filter(|v| (*v & GATE_LOCK_BIT) == 0)
            .ok_or_else(|| "数据目录并发写入过多，请稍后重试".to_string())?;
        match DATA_ROOT_GATE.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return Ok(DataWriteGuard { _private: () }),
            Err(observed) => cur = observed,
        }
    }
}

struct MigrateLock;
impl MigrateLock {
    fn acquire() -> Result<Self, String> {
        Self::acquire_with_timeout(Duration::from_millis(1500))
    }

    fn acquire_with_timeout(wait: Duration) -> Result<Self, String> {
        let mut cur = DATA_ROOT_GATE.load(Ordering::Acquire);
        loop {
            if (cur & GATE_LOCK_BIT) != 0 {
                return Err("已有数据目录迁移或重置正在进行，请等待完成".to_owned());
            }
            match DATA_ROOT_GATE.compare_exchange_weak(
                cur,
                cur | GATE_LOCK_BIT,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(observed) => cur = observed,
            }
        }
        let guard = Self;
        // 等待短时后台写盘（如诊断日志、MCP 快照）自然结束；若长时间仍被占用则拒绝迁移并由 Drop 释放锁位。
        let deadline = Instant::now() + wait;
        while (DATA_ROOT_GATE.load(Ordering::Acquire) & !GATE_LOCK_BIT) > 0 {
            if Instant::now() >= deadline {
                return Err("当前仍有后台文件写入正在访问数据目录，请稍后重试".into());
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Ok(guard)
    }
}
impl Drop for MigrateLock {
    fn drop(&mut self) {
        DATA_ROOT_GATE.fetch_and(!GATE_LOCK_BIT, Ordering::Release);
    }
}

pub(crate) fn dir_has_production_artifacts(dir: &Path) -> bool {
    PRODUCTION_ARTIFACT_FILES
        .iter()
        .any(|name| std::fs::symlink_metadata(dir.join(name)).is_ok())
}

pub(crate) fn has_production_artifacts(dir: &Path) -> bool {
    crate::identity::IS_BETA && dir_has_production_artifacts(dir)
}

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
        let trimmed = s.trim_start_matches('/');
        trimmed == expected_suffix
    })
}

#[cfg(not(target_os = "macos"))]
fn is_macos_system_root_symlink(_ancestor: &Path) -> bool {
    false
}

pub(crate) fn verify_no_link_in_ancestors_for_mode(
    path: &Path,
    beta_isolated: bool,
) -> Result<(), String> {
    for ancestor in path.ancestors() {
        let Ok(meta) = std::fs::symlink_metadata(ancestor) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            if is_macos_system_root_symlink(ancestor) {
                continue;
            }
            return Err("路径或其上级目录包含符号链接或目录联接点，已拒绝操作".into());
        }
        if beta_isolated
            && let Ok(canon) = std::fs::canonicalize(ancestor).map(strip_verbatim)
            && path_is_production_dir(&canon)
        {
            return Err("路径解析后指向正式版数据目录，已拒绝操作".into());
        }
    }
    Ok(())
}

pub(crate) fn verify_no_link_in_ancestors(path: &Path) -> Result<(), String> {
    verify_no_link_in_ancestors_for_mode(path, crate::identity::IS_BETA)
}

/// 校验目录在磁盘层真实可写，避免迁移或重置半途因权限不足导致分裂。
fn probe_dir_writable_inner(dir: &Path, check_storage_file: bool) -> Result<(), String> {
    if check_storage_file {
        let storage_file = dir.join("storage.json");
        if let Ok(meta) = std::fs::symlink_metadata(&storage_file) {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err("本地存储文件（storage.json）异常，已拒绝重置".into());
            }
            if meta.permissions().readonly() {
                return Err("本地偏好与历史存储文件为只读状态，无法完成重置".into());
            }
        }
    }
    let probe = dir.join(format!(
        ".write-probe-{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let res = (|| -> Result<(), String> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|e| format!("目标目录不可写：{e}"))?;
        f.write_all(b"ok")
            .and_then(|_| f.sync_all())
            .map_err(|e| format!("目标目录写入校验失败：{e}"))?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&probe);
    res
}

fn probe_dir_writable(dir: &Path) -> Result<(), String> {
    probe_dir_writable_inner(dir, true)
}

/// 按隔离模式校验数据根有效性：
/// - 所有模式均拒绝相对路径与非目录路径；
/// - `beta_isolated == true` 时额外拒绝任何祖先或自身的符号链接/目录联接点、禁止正式版目录名/特征文件，
///   并要求 `.sayit-nsh-beta-root.json` 归属标记；
/// - 正式版（`beta_isolated == false`）对已配置的 `data-root.json` 兼容旧版 v2.2.12，允许指向有效目录的
///   符号链接/目录联接点并规范化为真实路径返回。
fn verify_owned_root_for_mode(
    root: &Path,
    default_root: &Path,
    allow_init_default: bool,
    beta_isolated: bool,
) -> Result<PathBuf, String> {
    if !root.is_absolute() || (beta_isolated && path_is_production_dir(root)) {
        return Err("数据目录非法或指向正式版目录，已拒绝".into());
    }
    if beta_isolated {
        verify_no_link_in_ancestors_for_mode(root, true)?;
        let meta =
            std::fs::symlink_metadata(root).map_err(|_| "数据目录不存在或无法访问".to_string())?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("数据目录是符号链接、联接点或非目录，已拒绝".into());
        }
    } else {
        let meta =
            std::fs::metadata(root).map_err(|_| "数据目录不存在或无法访问".to_string())?;
        if !meta.is_dir() {
            return Err("数据目录不是有效文件夹，已拒绝".into());
        }
    }
    let canon = std::fs::canonicalize(root)
        .map(strip_verbatim)
        .map_err(|_| "无法解析数据目录真实路径".to_string())?;
    if beta_isolated {
        if path_is_production_dir(&canon) {
            return Err("数据目录真实路径指向正式版目录，已拒绝".into());
        }
        if dir_has_production_artifacts(&canon) {
            return Err("检测到正式版数据文件（say-it-state.json），已拒绝操作".into());
        }
        let canon_default = canonical_or_lexical(default_root);
        if path_eq(&canon, &canon_default) {
            if allow_init_default {
                crate::mcp::ensure_beta_root_marker_strict(&canon)?;
            } else {
                crate::mcp::verify_beta_root_marker(&canon)?;
            }
        } else {
            crate::mcp::verify_beta_root_marker(&canon)?;
        }
    }
    Ok(canon)
}

fn verify_active_root(
    root: &Path,
    default_root: &Path,
    allow_init_default: bool,
) -> Result<PathBuf, String> {
    verify_owned_root_for_mode(root, default_root, allow_init_default, crate::identity::IS_BETA)
}

/// 严格按测试版隔离策略校验数据根归属（用于隔离回归测试）。
#[cfg(test)]
pub(crate) fn verify_beta_owned_root(
    root: &Path,
    default_root: &Path,
    allow_init_default: bool,
) -> Result<PathBuf, String> {
    verify_owned_root_for_mode(root, default_root, allow_init_default, true)
}

pub(crate) fn commit_active_root(next_active: PathBuf) {
    let mut guard = root_slot().write().unwrap_or_else(|e| e.into_inner());
    *guard = Some(next_active);
}

#[cfg(test)]
pub(crate) fn swap_active_root_for_test(next: Option<PathBuf>) -> Option<PathBuf> {
    let mut guard = root_slot().write().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *guard, next)
}

pub(crate) fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    strip_verbatim(out)
}

fn canonical_or_lexical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .map(strip_verbatim)
        .unwrap_or_else(|_| normalize_lexical(path))
}

fn resolve_canonical_prefix(candidate: &Path) -> PathBuf {
    let lexical = normalize_lexical(candidate);
    let mut suffix = Vec::new();
    let mut cursor = lexical.as_path();
    loop {
        if cursor.exists() {
            if let Ok(resolved) = std::fs::canonicalize(cursor) {
                let mut resolved = strip_verbatim(resolved);
                for part in suffix.into_iter().rev() {
                    resolved.push(part);
                }
                return resolved;
            }
            return lexical;
        }
        let Some(name) = cursor.file_name() else {
            return lexical;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return lexical;
        };
        cursor = parent;
    }
}

fn path_eq(a: &Path, b: &Path) -> bool {
    let a = normalize_lexical(a);
    let b = normalize_lexical(b);
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn path_is_inside(child: &Path, parent: &Path) -> bool {
    let child = normalize_lexical(child);
    let parent = normalize_lexical(parent);
    #[cfg(windows)]
    {
        let c = child.to_string_lossy().to_ascii_lowercase();
        let p = parent.to_string_lossy().to_ascii_lowercase();
        let p_sep = if p.ends_with(['\\', '/']) {
            p.clone()
        } else {
            format!("{p}\\")
        };
        c.starts_with(&p_sep) && c != p
    }
    #[cfg(not(windows))]
    {
        child.starts_with(&parent) && child != parent
    }
}

pub(crate) fn path_is_production_dir(path: &Path) -> bool {
    path.components().any(|comp| {
        if let Component::Normal(seg) = comp {
            let text = seg.to_string_lossy();
            FORBIDDEN_PROD_NAMES
                .iter()
                .any(|bad| text.eq_ignore_ascii_case(bad))
        } else {
            false
        }
    })
}

pub(crate) fn touches_production_dir(path: &Path) -> bool {
    crate::identity::IS_BETA && path_is_production_dir(path)
}

fn read_configured_root(default_root: &Path) -> PathBuf {
    std::fs::read_to_string(default_root.join(POINTER_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<PointerFile>(&s).ok())
        .map(|p| PathBuf::from(p.root.trim()))
        .filter(|p| p.is_absolute() && !touches_production_dir(p))
        .unwrap_or_else(|| default_root.to_path_buf())
}

pub(crate) fn default_data_dir() -> Option<PathBuf> {
    crate::identity::cli_or_env_data_dir().or_else(nsh_core::element::data_dir)
}

/// 返回已初始化的进程有效数据目录（纯内存读取，不触碰 UI 线程上下文，可安全在后台线程与测试中调用）。
pub(crate) fn cached_effective_data_dir() -> Option<PathBuf> {
    root_slot()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn resolve_initial_active_root(default_root: &Path) -> PathBuf {
    let _ = verify_active_root(default_root, default_root, true);
    let candidate = read_configured_root(default_root);
    if !path_eq(&candidate, default_root)
        && let Ok(canon) = verify_active_root(&candidate, default_root, false)
    {
        return canon;
    }
    canonical_or_lexical(default_root)
}

/// 返回当前实时生效的数据目录（优先尊重 `--data-dir`/`SAYIT_DATA_DIR`，其次解析 `data-root.json` 指针，失败时回退默认目录）。
pub(crate) fn effective_data_dir() -> Option<PathBuf> {
    if let Some(root) = cached_effective_data_dir() {
        return Some(root);
    }
    if let Some(override_dir) = crate::identity::cli_or_env_data_dir() {
        let _ = std::fs::create_dir_all(&override_dir);
        let mut guard = root_slot().write().unwrap_or_else(|e| e.into_inner());
        if let Some(root) = guard.as_ref() {
            return Some(root.clone());
        }
        let active_root = canonical_or_lexical(&override_dir);
        *guard = Some(active_root.clone());
        return Some(active_root);
    }
    let default_root = nsh_core::element::data_dir()?;
    let mut guard = root_slot().write().unwrap_or_else(|e| e.into_inner());
    if let Some(root) = guard.as_ref() {
        return Some(root.clone());
    }
    let active_root = resolve_initial_active_root(&default_root);
    *guard = Some(active_root.clone());
    Some(active_root)
}

pub(crate) fn load_data_root_status(default_root: &Path, active_root: &Path) -> DataRootStatus {
    let configured = read_configured_root(default_root);
    let canon_default = canonical_or_lexical(default_root);
    let canon_active = canonical_or_lexical(active_root);
    let canon_configured = canonical_or_lexical(&configured);
    let is_custom = !path_eq(&canon_configured, &canon_default);
    let mismatch = !path_eq(&canon_active, &canon_configured);
    // 若配置指向的外置目录已拔出或未通过归属/安全校验，启动已自动回退到默认目录；
    // 此时绝不能永久锁定 UI，允许用户重新选择目录或一键「恢复默认位置」清理失效指针。
    let (restart_required, fallback_notice) = if mismatch
        && is_custom
        && verify_active_root(&configured, default_root, false).is_err()
    {
        (
            false,
            Some("原自定义数据目录当前不可用或未通过归属校验，已临时回退默认目录；可重新更改位置或点击「恢复默认位置」。".into()),
        )
    } else {
        (mismatch, None)
    };
    DataRootStatus {
        active_root: active_root.to_path_buf(),
        configured_root: configured,
        default_root: default_root.to_path_buf(),
        is_custom,
        restart_required,
        fallback_notice,
    }
}

fn resolve_target_root_for_mode(
    picked: &Path,
    default_root: &Path,
    active_root: &Path,
    beta_isolated: bool,
) -> Result<PathBuf, String> {
    let subdir = if beta_isolated {
        "SayItBetaData"
    } else {
        "SayItData"
    };
    if !picked.is_absolute() {
        return Err("请选择有效的绝对目录路径".into());
    }
    verify_no_link_in_ancestors_for_mode(picked, beta_isolated)?;
    let meta = std::fs::symlink_metadata(picked).map_err(|_| "所选目录不存在或无法访问")?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("不支持将符号链接、目录联接点或非目录路径作为数据目录".into());
    }
    let canon_picked = std::fs::canonicalize(picked)
        .map(strip_verbatim)
        .map_err(|_| "无法解析目标目录真实路径")?;
    let canon_default = canonical_or_lexical(default_root);
    let canon_active = canonical_or_lexical(active_root);

    if beta_isolated && (path_is_production_dir(picked) || path_is_production_dir(&canon_picked)) {
        return Err("禁止选择正式版数据目录，请选择独立文件夹".into());
    }
    if beta_isolated && dir_has_production_artifacts(&canon_picked) {
        return Err("所选目录包含正式版数据文件，禁止作为测试版数据目录".into());
    }

    let restoring_default = path_eq(&canon_picked, &canon_default);
    let target = if restoring_default
        || canon_picked
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(subdir))
    {
        canon_picked.clone()
    } else {
        canon_picked.join(subdir)
    };

    if beta_isolated && path_is_production_dir(&target) {
        return Err("禁止迁移到正式版数据目录".into());
    }
    verify_no_link_in_ancestors_for_mode(&target, beta_isolated)?;

    let canon_target = if let Ok(tmeta) = std::fs::symlink_metadata(&target) {
        if tmeta.file_type().is_symlink() || !tmeta.is_dir() {
            return Err("目标路径是符号链接、联接点或非目录文件，已拒绝迁移".into());
        }
        let resolved = std::fs::canonicalize(&target)
            .map(strip_verbatim)
            .map_err(|_| "无法解析目标目录真实路径")?;
        if beta_isolated
            && (path_is_production_dir(&resolved) || dir_has_production_artifacts(&resolved))
        {
            return Err("目标路径指向正式版数据目录或包含正式版文件，已拒绝迁移".into());
        }
        resolved
    } else {
        normalize_lexical(&target)
    };

    if path_eq(&canon_target, &canon_active) {
        return Err("目标目录与当前存储位置相同".into());
    }
    if path_is_inside(&canon_target, &canon_active) || path_is_inside(&canon_active, &canon_target)
    {
        return Err("新目录不能位于当前数据目录内部或包含当前目录".into());
    }
    if !restoring_default
        && (path_is_inside(&canon_target, &canon_default)
            || path_is_inside(&canon_default, &canon_target))
    {
        return Err("自定义数据目录不能位于默认数据目录内部或包含默认数据目录".into());
    }

    if restoring_default {
        verify_owned_root_for_mode(&canon_target, &canon_default, true, beta_isolated)?;
    } else if canon_target.exists()
        && std::fs::read_dir(&canon_target)
            .map_err(|e| format!("无法检查目标目录内容：{e}"))?
            .next()
            .is_some()
    {
        return Err(format!(
            "目标目录 {subdir} 非空，请选择空目录或其他位置"
        ));
    }

    Ok(canon_target)
}

pub(crate) fn resolve_target_root(
    picked: &Path,
    default_root: &Path,
    active_root: &Path,
) -> Result<PathBuf, String> {
    resolve_target_root_for_mode(picked, default_root, active_root, crate::identity::IS_BETA)
}

fn count_dir_stats(dir: &Path) -> Result<(usize, u64), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("读取目录 {} 失败：{e}", dir.display()))?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    for entry in entries {
        let entry = entry.map_err(|e| format!("遍历目录 {} 失败：{e}", dir.display()))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("读取文件属性 {} 失败：{e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "数据目录包含不允许迁移的符号链接：{}",
                path.display()
            ));
        }
        if meta.is_file() {
            files += 1;
            bytes = bytes.saturating_add(meta.len());
        } else if meta.is_dir() {
            let (f, b) = count_dir_stats(&path)?;
            files += f;
            bytes = bytes.saturating_add(b);
        }
    }
    Ok((files, bytes))
}

fn available_disk_bytes(target: &Path) -> Result<u64, String> {
    let probe = target
        .ancestors()
        .find(|p| p.exists())
        .ok_or_else(|| "无法定位目标磁盘分区".to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        use windows::core::PCWSTR;
        let wide: Vec<u16> = probe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_caller = 0u64;
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_caller),
                None,
                None,
            )
        }
        .map_err(|e| format!("无法查询目标磁盘剩余空间：{e}"))?;
        Ok(free_caller)
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(bytes) = crate::macos_native::volume_available_capacity(probe) {
            return Ok(bytes);
        }
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        // Apple Darwin `<sys/statvfs.h>` 中 fsblkcnt_t / fsfilcnt_t 为 u32。
        #[repr(C)]
        struct StatVfs {
            f_bsize: std::ffi::c_ulong,
            f_frsize: std::ffi::c_ulong,
            f_blocks: u32,
            f_bfree: u32,
            f_bavail: u32,
            f_files: u32,
            f_ffree: u32,
            f_favail: u32,
            f_fsid: std::ffi::c_ulong,
            f_flag: std::ffi::c_ulong,
            f_namemax: std::ffi::c_ulong,
        }
        unsafe extern "C" {
            fn statvfs(path: *const std::ffi::c_char, buf: *mut StatVfs) -> std::ffi::c_int;
        }
        let cpath = CString::new(probe.as_os_str().as_bytes())
            .map_err(|_| "目标路径包含非法字符".to_string())?;
        let mut out = std::mem::MaybeUninit::<StatVfs>::zeroed();
        let rc = unsafe { statvfs(cpath.as_ptr(), out.as_mut_ptr()) };
        if rc != 0 {
            return Err("无法查询目标磁盘剩余空间".into());
        }
        let st = unsafe { out.assume_init() };
        let unit = if st.f_frsize > 0 {
            st.f_frsize as u64
        } else {
            st.f_bsize as u64
        };
        Ok((st.f_bavail as u64).saturating_mul(unit))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        #[repr(C)]
        struct StatVfs {
            f_bsize: std::ffi::c_ulong,
            f_frsize: std::ffi::c_ulong,
            f_blocks: u64,
            f_bfree: u64,
            f_bavail: u64,
            f_files: u64,
            f_ffree: u64,
            f_favail: u64,
            f_fsid: std::ffi::c_ulong,
            f_flag: std::ffi::c_ulong,
            f_namemax: std::ffi::c_ulong,
            __f_spare: [std::ffi::c_int; 6],
        }
        unsafe extern "C" {
            fn statvfs(path: *const std::ffi::c_char, buf: *mut StatVfs) -> std::ffi::c_int;
        }
        let cpath = CString::new(probe.as_os_str().as_bytes())
            .map_err(|_| "目标路径包含非法字符".to_string())?;
        let mut out = std::mem::MaybeUninit::<StatVfs>::zeroed();
        let rc = unsafe { statvfs(cpath.as_ptr(), out.as_mut_ptr()) };
        if rc != 0 {
            return Err("无法查询目标磁盘剩余空间".into());
        }
        let st = unsafe { out.assume_init() };
        let unit = if st.f_frsize > 0 {
            st.f_frsize as u64
        } else {
            st.f_bsize as u64
        };
        Ok(st.f_bavail.saturating_mul(unit))
    }
}

#[derive(Default)]
struct MigrationTxn {
    created_files: Vec<PathBuf>,
    created_dirs: Vec<PathBuf>,
    moved_originals: Vec<(PathBuf, PathBuf)>,
    backup_root: Option<PathBuf>,
    target_dir: PathBuf,
    target_existed: bool,
}

impl MigrationTxn {
    fn ensure_backup_root(&mut self) -> Result<PathBuf, String> {
        if let Some(ref root) = self.backup_root {
            return Ok(root.clone());
        }
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let short = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let backups_base = self.target_dir.join(MIGRATED_BACKUPS_DIR);
        let base_existed = match std::fs::symlink_metadata(&backups_base) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err("备份基础目录是符号链接或非目录，已拒绝恢复备份".into());
                }
                true
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            Err(err) => return Err(format!("检查备份目录属性失败：{err}")),
        };
        let root = backups_base.join(format!("restore-{stamp}-{short}"));
        std::fs::create_dir_all(&root).map_err(|e| format!("创建恢复备份目录失败：{e}"))?;
        if !base_existed {
            self.created_dirs.push(backups_base);
        }
        self.backup_root = Some(root.clone());
        Ok(root)
    }

    fn backup_existing_if_needed(&mut self, dst: &Path, rel: &Path) -> Result<(), String> {
        let meta = match std::fs::symlink_metadata(dst) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("检查目标文件失败：{e}")),
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!(
                "目标中存在无法安全备份的符号链接或目录碰撞：{}",
                rel.display()
            ));
        }
        let backup_root = self.ensure_backup_root()?;
        let backup_path = backup_root.join(rel);
        if let Some(parent) = backup_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建备份子目录失败：{e}"))?;
        }
        std::fs::rename(dst, &backup_path)
            .map_err(|e| format!("备份目标目录已有文件失败（{}）：{e}", rel.display()))?;
        self.moved_originals.push((dst.to_path_buf(), backup_path));
        Ok(())
    }

    fn ensure_dir(&mut self, dir: &Path) -> Result<(), String> {
        if let Ok(meta) = std::fs::symlink_metadata(dir) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("目标子路径是符号链接或非目录，已拒绝迁移".into());
            }
            return Ok(());
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败：{e}"))?;
        self.created_dirs.push(dir.to_path_buf());
        Ok(())
    }

    fn rollback(self) {
        for file in self.created_files.into_iter().rev() {
            let _ = std::fs::remove_file(file);
        }
        let mut all_restored = true;
        for (orig, bak) in self.moved_originals.into_iter().rev() {
            if let Some(parent) = orig.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(err) = std::fs::rename(&bak, &orig) {
                all_restored = false;
                crate::dlog!(
                    "[data-root] 回滚恢复备份文件失败（保留原备份）：{} -> {} ({err})",
                    bak.display(),
                    orig.display()
                );
            }
        }
        // 仅当全部被移动的原始文件都已成功归位后，才清理备份目录；若有任意文件还原失败，绝不删除备份目录。
        if all_restored && let Some(backup_root) = self.backup_root {
            let _ = std::fs::remove_dir_all(&backup_root);
        }
        for dir in self.created_dirs.into_iter().rev() {
            let _ = std::fs::remove_dir(dir);
        }
        if !self.target_existed && all_restored {
            // 目录可能已被外部程序写入，只允许删除空目录。
            let _ = std::fs::remove_dir(&self.target_dir);
        }
    }
}

fn copy_file_cancellable(
    src: &Path,
    dst: &Path,
    cancel: &crate::cancellation::CancellationFlag,
) -> Result<u64, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("已取消数据目录迁移".into());
    }
    let mut reader = std::fs::File::open(src).map_err(|e| format!("打开源文件失败：{e}"))?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| format!("创建目标文件失败：{e}"))?;
    let mut buf = vec![0u8; COPY_CHUNK_BYTES];
    let mut written_bytes = 0u64;
    loop {
        if cancel.load(Ordering::Acquire) {
            drop(writer);
            let _ = std::fs::remove_file(dst);
            return Err("已取消数据目录迁移".into());
        }
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                drop(writer);
                let _ = std::fs::remove_file(dst);
                return Err(format!("读取源文件失败：{e}"));
            }
        };
        if n == 0 {
            break;
        }
        if let Err(e) = writer.write_all(&buf[..n]) {
            drop(writer);
            let _ = std::fs::remove_file(dst);
            return Err(format!("写入目标文件失败：{e}"));
        }
        written_bytes = written_bytes.saturating_add(n as u64);
    }
    if let Err(e) = writer.sync_all() {
        drop(writer);
        let _ = std::fs::remove_file(dst);
        return Err(format!("落盘目标文件失败：{e}"));
    }
    Ok(written_bytes)
}

fn verify_copied_files(
    records: &[(PathBuf, u64)],
    expected_files: usize,
    expected_bytes: u64,
) -> Result<(), String> {
    if records.len() != expected_files {
        return Err(format!(
            "校验失败：已复制文件数 {} 与源端 {expected_files} 不一致",
            records.len()
        ));
    }
    let mut verified_total = 0u64;
    for (dst, expected_file_bytes) in records {
        let meta = std::fs::symlink_metadata(dst)
            .map_err(|e| format!("校验失败：无法读取目标文件 {}（{e}）", dst.display()))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!("校验失败：目标缺少文件 {}", dst.display()));
        }
        let actual = meta.len();
        if actual != *expected_file_bytes {
            return Err(format!(
                "校验失败：文件 {} 字节数 {actual} 与源端 {expected_file_bytes} 不一致",
                dst.display()
            ));
        }
        verified_total = verified_total.saturating_add(actual);
    }
    if verified_total != expected_bytes {
        return Err(format!(
            "校验失败：目标字节数 {verified_total} 与源端 {expected_bytes} 不一致"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[derive(Clone, Copy, Default)]
struct MigrationFaults {
    free_bytes: Option<u64>,
    fail_after_files: Option<usize>,
}

fn copy_dir_recursive_txn(
    src: &Path,
    dst: &Path,
    rel_prefix: &Path,
    txn: &mut MigrationTxn,
    cancel: &crate::cancellation::CancellationFlag,
    copied: &mut usize,
    total: usize,
    copied_records: &mut Vec<(PathBuf, u64)>,
    #[cfg(test)] faults: MigrationFaults,
    on_progress: &mut impl FnMut(usize, usize),
) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("已取消数据目录迁移".into());
    }
    txn.ensure_dir(dst)?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("读取目录失败：{e}"))?;
    for entry in entries {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消数据目录迁移".into());
        }
        let entry = entry.map_err(|e| format!("枚举文件失败：{e}"))?;
        let from = entry.path();
        let meta =
            std::fs::symlink_metadata(&from).map_err(|e| format!("读取文件属性失败：{e}"))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "数据目录包含不允许迁移的符号链接：{}",
                from.display()
            ));
        }
        let name = entry.file_name();
        let to = dst.join(&name);
        let rel = rel_prefix.join(&name);
        if meta.is_dir() {
            copy_dir_recursive_txn(
                &from,
                &to,
                &rel,
                txn,
                cancel,
                copied,
                total,
                copied_records,
                #[cfg(test)]
                faults,
                on_progress,
            )?;
        } else if meta.is_file() {
            #[cfg(test)]
            if faults.fail_after_files.is_some_and(|limit| *copied >= limit) {
                return Err("注入目标磁盘写入失败".into());
            }
            txn.backup_existing_if_needed(&to, &rel)?;
            let bytes = copy_file_cancellable(&from, &to, cancel)?;
            copied_records.push((to.clone(), bytes));
            txn.created_files.push(to);
            *copied += 1;
            on_progress(*copied, total);
        }
    }
    Ok(())
}

fn collect_disabled_plugin_marker_names(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        Err(err) => return Err(format!("读取目录 {} 失败：{err}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("枚举目录 {} 失败：{e}", dir.display()))?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(DISABLED_PLUGIN_MARKER_PREFIX)
            || name.len() <= DISABLED_PLUGIN_MARKER_PREFIX.len()
        {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("读取文件属性 {} 失败：{e}", path.display()))?;
        if meta.file_type().is_symlink() || crate::mcp::is_link_or_junction(&meta) {
            return Err(format!(
                "数据目录包含不允许迁移的符号链接：{}",
                path.display()
            ));
        }
        if meta.is_file() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn migrate_test_data_root_impl(
    default_root: &Path,
    active_root: &Path,
    picked: &Path,
    cancel: &crate::cancellation::CancellationFlag,
    #[cfg(test)] faults: MigrationFaults,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<MigrationOutcome, String> {
    let _guard = MigrateLock::acquire()?;
    crate::engine::residency::release();
    if cancel.load(Ordering::Acquire) {
        return Err("已取消数据目录迁移".into());
    }
    let canon_default = verify_active_root(default_root, default_root, true)?;
    let canon_active = verify_active_root(active_root, &canon_default, true)?;

    // 若启动时因外置目录失效已临时回退到默认目录，用户选择「恢复默认位置」时仅清理失效指针即可。
    let configured = read_configured_root(&canon_default);
    if path_eq(&canon_active, &canon_default)
        && !path_eq(&configured, &canon_default)
        && path_eq(&canonical_or_lexical(picked), &canon_default)
    {
        let pointer = canon_default.join(POINTER_FILE);
        if let Ok(pmeta) = std::fs::symlink_metadata(&pointer)
            && !pmeta.file_type().is_symlink()
            && pmeta.is_file()
        {
            std::fs::remove_file(&pointer).map_err(|e| format!("清理目录指针失败：{e}"))?;
        }
        if crate::identity::IS_BETA {
            crate::mcp::ensure_beta_root_marker(&canon_default)?;
        }
        commit_active_root(canon_default.clone());
        return Ok(MigrationOutcome {
            status: load_data_root_status(&canon_default, &canon_default),
            backup_dir: None,
            cleanup_warnings: Vec::new(),
        });
    }

    let target = resolve_target_root(picked, &canon_default, &canon_active)?;
    crate::history_db::wal_checkpoint_truncate(&canon_active);

    let disabled_markers = collect_disabled_plugin_marker_names(&canon_active)?;
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;
    for name in whitelisted_files_for_mode(crate::identity::IS_BETA) {
        let p = canon_active.join(name);
        match std::fs::symlink_metadata(&p) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "数据目录包含不允许迁移的符号链接：{}",
                    p.display()
                ));
            }
            Ok(meta) if meta.is_file() => {
                total_files += 1;
                total_bytes = total_bytes.saturating_add(meta.len());
            }
            Ok(_) | Err(_) => {}
        }
    }
    for name in &disabled_markers {
        let p = canon_active.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && !crate::mcp::is_link_or_junction(&meta)
            && meta.is_file()
        {
            total_files += 1;
            total_bytes = total_bytes.saturating_add(meta.len());
        }
    }
    for name in MIGRATABLE_DIRS {
        let p = canon_active.join(name);
        match std::fs::symlink_metadata(&p) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!(
                    "数据目录包含不允许迁移的符号链接：{}",
                    p.display()
                ));
            }
            Ok(meta) if meta.is_dir() => {
                let (f, b) = count_dir_stats(&p)?;
                total_files += f;
                total_bytes = total_bytes.saturating_add(b);
            }
            Ok(_) | Err(_) => {}
        }
    }

    #[cfg(test)]
    let free_bytes = match faults.free_bytes {
        Some(v) => v,
        None => available_disk_bytes(&target)?,
    };
    #[cfg(not(test))]
    let free_bytes = available_disk_bytes(&target)?;

    let required_bytes = total_bytes.saturating_add(DISK_SPACE_SAFETY_MARGIN);
    if free_bytes < required_bytes {
        return Err(format!(
            "目标磁盘剩余空间不足（可用 {}，至少需要 {}）",
            crate::model_list::bytes(free_bytes),
            crate::model_list::bytes(required_bytes)
        ));
    }

    let target_existed = target.exists();
    if !target_existed {
        std::fs::create_dir_all(&target).map_err(|e| format!("无法创建目标目录：{e}"))?;
    }
    let canon_target = std::fs::canonicalize(&target)
        .map(strip_verbatim)
        .map_err(|e| format!("解析目标目录真实路径失败：{e}"))?;
    if let Err(err) = probe_dir_writable_inner(&canon_target, false) {
        if !target_existed {
            let _ = std::fs::remove_dir(&canon_target);
        }
        return Err(err);
    }

    let mut txn = MigrationTxn {
        target_dir: canon_target.clone(),
        target_existed,
        ..Default::default()
    };
    let mut copied = 0usize;
    on_progress(0, total_files);

    let mut suspended = None;
    let mut copied_records: Vec<(PathBuf, u64)> = Vec::new();
    let copy_and_commit: Result<(), String> = (|| {
        // 恢复默认位置时，旧授权、提案、过滤规则与插件停用标记不得覆盖当前目录中的状态。
        for name in whitelisted_files_for_mode(crate::identity::IS_BETA).chain([
            crate::mcp::NSH_MCP_HISTORY_FILE,
            crate::mcp::NSH_MCP_PERSONA_FILE,
        ]) {
            txn.backup_existing_if_needed(&canon_target.join(name), Path::new(name))?;
        }
        for name in collect_disabled_plugin_marker_names(&canon_target)? {
            txn.backup_existing_if_needed(&canon_target.join(&name), Path::new(&name))?;
        }
        for name in MIGRATABLE_DIRS {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消数据目录迁移".into());
            }
            let from = canon_active.join(name);
            match std::fs::symlink_metadata(&from) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(format!(
                        "数据目录包含不允许迁移的符号链接：{}",
                        from.display()
                    ));
                }
                Ok(meta) if meta.is_dir() => {
                    let dst = canon_target.join(name);
                    copy_dir_recursive_txn(
                        &from,
                        &dst,
                        Path::new(name),
                        &mut txn,
                        cancel,
                        &mut copied,
                        total_files,
                        &mut copied_records,
                        #[cfg(test)]
                        faults,
                        &mut on_progress,
                    )?;
                }
                Ok(_) | Err(_) => {}
            }
        }
        if cancel.load(Ordering::Acquire) {
            return Err("已取消数据目录迁移".into());
        }

        if crate::identity::IS_BETA {
            let marker_path = canon_target.join(crate::mcp::BETA_ROOT_MARKER_FILE);
            let marker_existed = std::fs::symlink_metadata(&marker_path).is_ok();
            crate::mcp::ensure_beta_root_marker(&canon_target)?;
            if !marker_existed {
                txn.created_files.push(marker_path);
            }
        }
        // 在发布目标授权前原子移走源授权；若切换指针失败，先撤掉目标授权再还原源文件。
        let enabled = crate::mcp::read_enabled(&canon_active);
        let cfg = canon_active.join(crate::mcp::MCP_CONFIG_FILE);
        match std::fs::symlink_metadata(&cfg) {
            Ok(meta) if meta.is_file() && !crate::mcp::is_link_or_junction(&meta) => {
                let tmp = canon_active.join(format!(".mcp-{}.tmp", uuid::Uuid::new_v4()));
                std::fs::rename(&cfg, &tmp).map_err(|e| format!("撤销原目录 MCP 授权失败：{e}"))?;
                suspended = Some((cfg, tmp));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err("无法安全迁移 MCP 授权文件".into()),
        }
        for name in whitelisted_files_for_mode(crate::identity::IS_BETA) {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消数据目录迁移".into());
            }
            if name == crate::mcp::MCP_CONFIG_FILE {
                continue;
            }
            let from = canon_active.join(name);
            match std::fs::symlink_metadata(&from) {
                Ok(meta) if meta.is_file() && !crate::mcp::is_link_or_junction(&meta) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => return Err(format!("无法安全迁移 {name}")),
            }
            #[cfg(test)]
            if faults.fail_after_files.is_some_and(|limit| copied >= limit) {
                return Err("注入目标磁盘写入失败".into());
            }
            let dst = canon_target.join(name);
            let bytes = copy_file_cancellable(&from, &dst, cancel)?;
            copied_records.push((dst.clone(), bytes));
            txn.created_files.push(dst);
            copied += 1;
            on_progress(copied, total_files);
        }
        for name in &disabled_markers {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消数据目录迁移".into());
            }
            let from = canon_active.join(name);
            match std::fs::symlink_metadata(&from) {
                Ok(meta) if meta.is_file() && !crate::mcp::is_link_or_junction(&meta) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => return Err(format!("无法安全迁移 {name}")),
            }
            #[cfg(test)]
            if faults.fail_after_files.is_some_and(|limit| copied >= limit) {
                return Err("注入目标磁盘写入失败".into());
            }
            let dst = canon_target.join(name);
            let bytes = copy_file_cancellable(&from, &dst, cancel)?;
            copied_records.push((dst.clone(), bytes));
            txn.created_files.push(dst);
            copied += 1;
            on_progress(copied, total_files);
        }
        let mut expected_files = total_files;
        let mut expected_bytes = total_bytes;
        if enabled {
            for name in [
                crate::mcp::NSH_MCP_HISTORY_FILE,
                crate::mcp::NSH_MCP_PERSONA_FILE,
            ] {
                let from = canon_active.join(name);
                let src_meta = match std::fs::symlink_metadata(&from) {
                    Ok(meta) => meta,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::NotFound
                            && !crate::identity::IS_BETA =>
                    {
                        continue;
                    }
                    Err(_) => {
                        return Err(format!(
                            "MCP 快照 {name} 不可用，请重新开启 MCP 或先关闭再迁移"
                        ));
                    }
                };
                if !src_meta.is_file() || crate::mcp::is_link_or_junction(&src_meta) {
                    return Err(format!(
                        "MCP 快照 {name} 不可用，请重新开启 MCP 或先关闭再迁移"
                    ));
                }
                let dst = canon_target.join(name);
                let bytes = copy_file_cancellable(&from, &dst, cancel)?;
                copied_records.push((dst.clone(), bytes));
                expected_files += 1;
                expected_bytes = expected_bytes.saturating_add(src_meta.len());
                txn.created_files.push(dst);
            }
        }
        if let Some((_, tmp)) = &suspended {
            let dst = canon_target.join(crate::mcp::MCP_CONFIG_FILE);
            let bytes = copy_file_cancellable(tmp, &dst, cancel)?;
            copied_records.push((dst.clone(), bytes));
            txn.created_files.push(dst);
            copied += 1;
            on_progress(copied, total_files);
        }
        if cancel.load(Ordering::Acquire) {
            return Err("已取消数据目录迁移".into());
        }
        // 切换指针与清理旧目录前，逐文件核对目标存在性与源端文件数、总字节数。
        verify_copied_files(&copied_records, expected_files, expected_bytes)?;
        let pointer = canon_default.join(POINTER_FILE);
        let is_custom = !path_eq(&canon_target, &canon_default);
        if is_custom {
            let payload = serde_json::to_vec_pretty(&PointerFile {
                root: canon_target.to_string_lossy().into_owned(),
            })
            .map_err(|e| e.to_string())?;
            services::write_private_file_atomically(&pointer, &payload)?;
        } else if let Ok(pmeta) = std::fs::symlink_metadata(&pointer)
            && !pmeta.file_type().is_symlink()
            && pmeta.is_file()
        {
            std::fs::remove_file(&pointer).map_err(|e| format!("清理目录指针失败：{e}"))?;
        }
        Ok(())
    })();

    if let Err(err) = copy_and_commit {
        txn.rollback();
        if let Some((cfg, tmp)) = suspended {
            std::fs::rename(tmp, cfg)
                .map_err(|e| format!("{err}；恢复原目录 MCP 授权失败：{e}"))?;
        }
        return Err(err);
    }

    if let Some((_, tmp)) = suspended {
        if let Err(err) = std::fs::remove_file(tmp) {
            crate::dlog!("[data-root] 清理已失效的 MCP 临时配置失败：{err}");
        }
    }
    if let Err(err) = crate::mcp::revoke_dir(&canon_active) {
        crate::dlog!("[data-root] 原目录已撤权，清理 MCP 快照失败：{err}");
    }
    // 校验复制与指针提交均成功后，清理源目录中已迁出的白名单数据，避免数 GB 模型/录音双份滞留旧盘。
    let mut cleanup_warnings = Vec::new();
    for dir in MIGRATABLE_DIRS {
        let src = canon_active.join(dir);
        if let Ok(meta) = std::fs::symlink_metadata(&src)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
            && let Err(err) = std::fs::remove_dir_all(&src)
        {
            crate::dlog!("[data-root] 清理已迁移源目录 {dir} 失败：{err}");
            cleanup_warnings.push(format!("{dir}（{err}）"));
        }
    }
    for file in whitelisted_files_for_mode(crate::identity::IS_BETA) {
        let src = canon_active.join(file);
        if let Ok(meta) = std::fs::symlink_metadata(&src)
            && !meta.file_type().is_symlink()
            && meta.is_file()
            && let Err(err) = std::fs::remove_file(&src)
        {
            crate::dlog!("[data-root] 清理已迁移源文件 {file} 失败：{err}");
            cleanup_warnings.push(format!("{file}（{err}）"));
        }
    }
    for file in &disabled_markers {
        let src = canon_active.join(file);
        if let Ok(meta) = std::fs::symlink_metadata(&src)
            && !meta.file_type().is_symlink()
            && !crate::mcp::is_link_or_junction(&meta)
            && meta.is_file()
            && let Err(err) = std::fs::remove_file(&src)
        {
            crate::dlog!("[data-root] 清理已迁移源文件 {file} 失败：{err}");
            cleanup_warnings.push(format!("{file}（{err}）"));
        }
    }
    let is_custom = !path_eq(&canon_target, &canon_default);
    commit_active_root(canon_target.clone());

    Ok(MigrationOutcome {
        status: DataRootStatus {
            active_root: canon_target.clone(),
            configured_root: canon_target,
            default_root: canon_default,
            is_custom,
            restart_required: false,
            fallback_notice: None,
        },
        backup_dir: txn.backup_root,
        cleanup_warnings,
    })
}

pub(crate) fn migrate_test_data_root(
    default_root: &Path,
    active_root: &Path,
    picked: &Path,
    cancel: &crate::cancellation::CancellationFlag,
    on_progress: impl FnMut(usize, usize),
) -> Result<MigrationOutcome, String> {
    migrate_test_data_root_impl(
        default_root,
        active_root,
        picked,
        cancel,
        #[cfg(test)]
        MigrationFaults::default(),
        on_progress,
    )
}

fn clean_whitelisted_entries(
    root: &Path,
    include_default_extras: bool,
    beta_isolated: bool,
) -> Result<(), String> {
    if !root.exists()
        || (beta_isolated
            && (path_is_production_dir(root) || dir_has_production_artifacts(root)))
    {
        return Ok(());
    }
    for name in whitelisted_files_for_mode(beta_isolated) {
        let p = root.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && !crate::mcp::is_link_or_junction(&meta)
            && meta.is_file()
        {
            std::fs::remove_file(&p).map_err(|e| format!("删除 {name} 失败：{e}"))?;
        }
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !name.starts_with(DISABLED_PLUGIN_MARKER_PREFIX)
                || name.len() <= DISABLED_PLUGIN_MARKER_PREFIX.len()
            {
                continue;
            }
            let p = entry.path();
            if let Ok(meta) = std::fs::symlink_metadata(&p)
                && !meta.file_type().is_symlink()
                && !crate::mcp::is_link_or_junction(&meta)
                && meta.is_file()
            {
                std::fs::remove_file(&p).map_err(|e| format!("删除 {name} 失败：{e}"))?;
            }
        }
    }
    for name in MIGRATABLE_DIRS {
        let p = root.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
        {
            std::fs::remove_dir_all(&p).map_err(|e| format!("删除目录 {name} 失败：{e}"))?;
        }
    }
    if include_default_extras {
        for name in RESETTABLE_DEFAULT_DIRS {
            let p = root.join(name);
            if let Ok(meta) = std::fs::symlink_metadata(&p)
                && !meta.file_type().is_symlink()
                && meta.is_dir()
            {
                std::fs::remove_dir_all(&p).map_err(|e| format!("删除目录 {name} 失败：{e}"))?;
            }
        }
    }
    Ok(())
}

fn reset_isolated_test_data_for_mode(
    default_root: &Path,
    active_root: &Path,
    beta_isolated: bool,
) -> Result<(), String> {
    let _guard = MigrateLock::acquire()?;
    crate::engine::residency::release();
    let canon_default = verify_owned_root_for_mode(default_root, default_root, true, beta_isolated)?;
    let canon_active = if path_eq(active_root, &canon_default) {
        canon_default.clone()
    } else {
        verify_owned_root_for_mode(active_root, &canon_default, false, beta_isolated)?
    };
    // 在清理任何磁盘数据前先探测默认目录与激活目录的真实可写性，避免“磁盘已删但写回失败”的撕裂状态。
    probe_dir_writable(&canon_default)?;
    if !path_eq(&canon_active, &canon_default) {
        probe_dir_writable(&canon_active)?;
    }
    crate::mcp::revoke_dir(&canon_default)?;
    crate::history_db::wal_checkpoint_truncate(&canon_default);
    if !path_eq(&canon_active, &canon_default) {
        crate::mcp::revoke_dir(&canon_active)?;
        crate::history_db::wal_checkpoint_truncate(&canon_active);
        clean_whitelisted_entries(&canon_active, false, beta_isolated)?;
    }
    clean_whitelisted_entries(&canon_default, true, beta_isolated)?;
    // 保留 data-root.json 指针与用户自定义数据目录选择，对齐主分支 data_root.rs。
    let next_root = if !path_eq(&canon_active, &canon_default) {
        let _ = std::fs::create_dir_all(&canon_active);
        if beta_isolated {
            crate::mcp::ensure_beta_root_marker_strict(&canon_active)?;
        }
        canon_active
    } else {
        if beta_isolated {
            crate::mcp::ensure_beta_root_marker_strict(&canon_default)?;
        }
        canon_default
    };
    commit_active_root(next_root);
    Ok(())
}

/// 校验目录归属与可写性后仅清理默认目录与当前激活目录中白名单内的数据条目，
/// 绝不触碰 `credentials/` 与 `data-root.json`。
pub(crate) fn reset_isolated_test_data(
    default_root: &Path,
    active_root: &Path,
) -> Result<(), String> {
    reset_isolated_test_data_for_mode(default_root, active_root, crate::identity::IS_BETA)
}

fn migration_blocker(s: Studio) -> Option<&'static str> {
    let ime_busy = {
        #[cfg(windows)]
        {
            s.ime.busy.get_untracked()
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    if s.busy.get_untracked().is_some()
        || s.file_busy.get_untracked().is_some()
        || s.downloads.any_active_untracked()
        || s.plugins.busy.get_untracked()
        || s.broadcast.busy.get_untracked()
        || s.update_check.with_untracked(|u| {
            u.downloading || u.installing || u.rollback.downloading || u.rollback.launching
        })
        || s.resetting.get_untracked()
        || s.migrating_data_root.get_untracked()
        || is_data_root_op_active()
        || s.lexicon.busy.get_untracked()
        || s.meeting_state.get_untracked().is_some()
        || s.lab.recording.get_untracked()
        || s.history.retranscribing.get_untracked().is_some()
        || ime_busy
    {
        Some("请先结束当前录音、转写、模型下载、字幕输出、热词同步、输入法、插件、更新或数据目录任务后再试")
    } else {
        None
    }
}

pub(crate) fn clear_diagnostic_logs(root: &Path) -> Result<usize, String> {
    let _write_guard = try_enter_data_write()?;
    let dir = root.join(LOGS_DIR);
    if !dir.is_dir() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in std::fs::read_dir(&dir).map_err(|e| format!("读取日志目录失败：{e}"))? {
        let entry = entry.map_err(|e| format!("枚举日志文件失败：{e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_managed_diag_log_name(&name) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        std::fs::remove_file(entry.path()).map_err(|e| format!("删除日志文件失败：{e}"))?;
        removed += 1;
    }
    Ok(removed)
}

fn redact_ascii_secret_marker(
    out: &mut String,
    marker: &str,
    case_insensitive: bool,
    min_len: usize,
    is_val_char: impl Fn(char) -> bool,
) {
    let mlen = marker.len();
    let mbytes = marker.as_bytes();
    let mut pos = 0usize;
    while pos + mlen <= out.len() {
        let matched = if case_insensitive {
            out.as_bytes()[pos..pos + mlen].eq_ignore_ascii_case(mbytes)
        } else {
            &out.as_bytes()[pos..pos + mlen] == mbytes
        };
        if matched {
            let abs = pos + mlen;
            let end = out[abs..]
                .find(|c: char| !is_val_char(c))
                .map_or(out.len(), |i| abs + i);
            if end.saturating_sub(abs) >= min_len {
                out.replace_range(abs..end, "***");
                pos = abs + 3;
            } else {
                pos = end.max(abs);
            }
        } else if let Some(ch) = out[pos..].chars().next() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

fn redact_jwt_tokens(out: &mut String) {
    let is_b64url = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    let mut pos = 0usize;
    while pos + 3 <= out.len() {
        let bytes = out.as_bytes();
        let prev_ok = pos == 0 || !is_b64url(bytes[pos - 1]);
        if prev_ok && &bytes[pos..pos + 3] == b"eyJ" {
            let mut i = pos;
            let s1_start = i;
            while i < bytes.len() && is_b64url(bytes[i]) {
                i += 1;
            }
            let s1_len = i - s1_start;
            if s1_len >= 8 && i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                let s2_start = i;
                while i < bytes.len() && is_b64url(bytes[i]) {
                    i += 1;
                }
                let s2_len = i - s2_start;
                if s2_len >= 8 && i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                    let s3_start = i;
                    while i < bytes.len() && is_b64url(bytes[i]) {
                        i += 1;
                    }
                    let s3_len = i - s3_start;
                    if s3_len >= 8 {
                        out.replace_range(pos..i, "***");
                        pos += 3;
                        continue;
                    }
                }
            }
        }
        if let Some(ch) = out[pos..].chars().next() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

fn redact_diag_line(line: &str) -> String {
    let mut out = crate::engine::redact_paths(line);
    let is_token_char =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=');
    let is_query_val = |c: char| {
        !(c.is_whitespace()
            || matches!(
                c,
                '&' | '"' | '\'' | ')' | ']' | '}' | ',' | ';' | '>' | '<' | '#'
            ))
    };
    for marker in ["Bearer ", "Basic "] {
        redact_ascii_secret_marker(&mut out, marker, true, 8, is_token_char);
    }
    for marker in ["?key=", "&key=", "api_key=", "apikey=", "access_token="] {
        redact_ascii_secret_marker(&mut out, marker, true, 4, is_query_val);
    }
    for marker in ["sk-", "gsk_", "xai-", "AIza"] {
        redact_ascii_secret_marker(&mut out, marker, false, 8, |c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
        });
    }
    redact_jwt_tokens(&mut out);
    // 脱敏 11 位中国大陆手机号（含可选 +86 前缀），避免意外写入元数据日志。
    let bytes = out.as_bytes();
    let mut masked = String::with_capacity(out.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let prev_is_plus86 = i >= 3 && &bytes[i - 3..i] == b"+86";
        let prev_digit = i > 0 && bytes[i - 1].is_ascii_digit() && !prev_is_plus86;
        if !prev_digit
            && i + 11 <= bytes.len()
            && bytes[i] == b'1'
            && matches!(bytes[i + 1], b'3'..=b'9')
            && bytes[i + 2..i + 11].iter().all(u8::is_ascii_digit)
            && (i + 11 == bytes.len() || !bytes[i + 11].is_ascii_digit())
        {
            masked.push_str("1**********");
            i += 11;
            continue;
        }
        if let Some(ch) = out[i..].chars().next() {
            masked.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    masked
}

pub(crate) fn sanitize_diag_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(values) => serde_json::Value::Object(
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
                            serde_json::Value::String("[redacted]".into())
                        } else {
                            sanitize_diag_value(value)
                        },
                    )
                })
                .collect(),
        ),
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(sanitize_diag_value).collect())
        }
        serde_json::Value::String(s) => serde_json::Value::String(redact_diag_line(&s)),
        other => other,
    }
}

fn latest_log_segment(dir: &Path, prefix: &str, day: &str) -> u32 {
    let stem = format!("{prefix}-{day}-");
    std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&stem)
                .and_then(|s| s.strip_suffix(".jsonl"))
                .and_then(|seg| seg.parse::<u32>().ok())
        })
        .max()
        .unwrap_or(0)
}

fn prune_log_category(
    dir: &Path,
    is_content: bool,
    retention: Duration,
    max_total_bytes: u64,
    active_name: &str,
) {
    let now = std::time::SystemTime::now();
    let mut kept: Vec<(PathBuf, std::time::SystemTime, u64)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_managed_diag_log_name(&name) {
            continue;
        }
        let matches_cat = if is_content {
            is_content_diag_log_name(&name)
        } else {
            is_runtime_diag_log_name(&name)
        };
        if !matches_cat {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        if name != active_name && now.duration_since(modified).is_ok_and(|age| age > retention) {
            let _ = std::fs::remove_file(entry.path());
        } else {
            kept.push((entry.path(), modified, meta.len()));
        }
    }
    kept.sort_by_key(|(_, modified, _)| *modified);
    let mut total: u64 = kept.iter().map(|(_, _, len)| *len).sum();
    for (path, _, len) in kept {
        if total <= max_total_bytes {
            break;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(active_name) {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

fn append_jsonl_line(root: &Path, is_content: bool, record: &serde_json::Value) {
    let dir = root.join(LOGS_DIR);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(line) = serde_json::to_string(record) else {
        return;
    };
    let (prefix, segment_max, total_max, retention) = if is_content {
        (
            CONTENT_LOG_PREFIX,
            CONTENT_LOG_MAX_BYTES,
            CONTENT_LOG_TOTAL_MAX_BYTES,
            CONTENT_LOG_RETENTION,
        )
    } else {
        (
            RUNTIME_LOG_PREFIX,
            RUNTIME_LOG_MAX_BYTES,
            RUNTIME_LOG_TOTAL_MAX_BYTES,
            RUNTIME_LOG_RETENTION,
        )
    };
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut segment = latest_log_segment(&dir, prefix, &day);
    let mut file_name = format!("{prefix}-{day}-{segment:03}.jsonl");
    let mut path = dir.join(&file_name);
    let incoming = line.len().saturating_add(1) as u64;
    if let Ok(meta) = std::fs::metadata(&path)
        && meta.len() > 0
        && meta.len().saturating_add(incoming) > segment_max
    {
        segment = segment.saturating_add(1);
        file_name = format!("{prefix}-{day}-{segment:03}.jsonl");
        path = dir.join(&file_name);
    }
    prune_log_category(
        &dir,
        is_content,
        retention,
        total_max.saturating_sub(segment_max),
        &file_name,
    );
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        opts.mode(0o600);
    }
    if let Ok(mut f) = opts.open(&path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let _ = writeln!(f, "{line}");
    }
}

fn now_millis_u64() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

static DIAG_VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_diagnostics_verbose(enabled: bool) {
    DIAG_VERBOSE.store(enabled, std::sync::atomic::Ordering::Release);
}

pub(crate) fn diagnostics_verbose_enabled() -> bool {
    DIAG_VERBOSE.load(std::sync::atomic::Ordering::Acquire)
}

fn diag_event_level(_tag: &str, meta: &str) -> &'static str {
    let lower = meta.to_ascii_lowercase();
    if meta.contains("status=失败")
        || meta.contains("status=已取消")
        || meta.contains("err=")
        || lower.contains("error")
        || lower.contains("failed")
        || lower.contains("fallback")
        || lower.contains("idle_auto_stop")
        || meta == "complete"
        || meta.starts_with("complete ")
    {
        "info"
    } else {
        "debug"
    }
}

fn should_write_disk_diag(level: &str, verbose: bool) -> bool {
    level != "debug" || verbose
}

/// 后台非 UI 线程记录单条脱敏结构化运行诊断日志。
pub(crate) fn record_bg_diag(tag: &str, meta: &str) {
    let level = diag_event_level(tag, meta);
    if !should_write_disk_diag(level, diagnostics_verbose_enabled()) {
        return;
    }
    let Some(root) = cached_effective_data_dir() else {
        return;
    };
    let Ok(_write_guard) = try_enter_data_write() else {
        return;
    };
    let record = serde_json::json!({
        "timestampMs": now_millis_u64(),
        "level": level,
        "event": tag,
        "version": app_version(),
        "platform": std::env::consts::OS,
        "metadata": sanitize_diag_value(serde_json::json!({ "summary": meta })),
    });
    append_jsonl_line(&root, false, &record);
}

/// 记录运行元数据日志；正文仅在用户显式开启且未过期的 30 分钟临时正文日志窗口内写入独立文件。
pub(crate) fn record_diag(s: Studio, tag: &str, meta: &str, content: Option<&str>) {
    if s.preview {
        return;
    }
    let stamp = chrono::Local::now().format("%H:%M:%S");
    let entry = redact_diag_line(&format!("[{stamp}] [{tag}] {meta}"));
    let verbose = s.prefs.with_untracked(|p| p.diagnostics_verbose);
    set_diagnostics_verbose(verbose);
    if s.developer.get_untracked() || verbose {
        s.diag_log.update(|lines| {
            lines.push(entry.clone());
            if lines.len() > MAX_DIAG_LOG_LINES {
                let drop_n = lines.len() - MAX_DIAG_LOG_LINES;
                lines.drain(..drop_n);
            }
        });
    }
    let level = diag_event_level(tag, meta);
    let write_meta = should_write_disk_diag(level, verbose);
    let content_allowed = s
        .content_diag_until
        .get_untracked()
        .is_some_and(|deadline| Instant::now() < deadline);
    let content_body = if content_allowed {
        content
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToOwned::to_owned)
    } else {
        None
    };
    if !write_meta && content_body.is_none() {
        return;
    }
    let tag_owned = tag.to_owned();
    let meta_owned = meta.to_owned();
    if effective_data_dir().is_some() {
        s.spawn_app(async move {
            let _ = nsh_core::element::blocking(move || {
                let Ok(_write_guard) = try_enter_data_write() else {
                    return;
                };
                let Some(root) = cached_effective_data_dir() else {
                    return;
                };
                let ts = now_millis_u64();
                if write_meta {
                    let record = serde_json::json!({
                        "timestampMs": ts,
                        "level": level,
                        "event": tag_owned,
                        "version": app_version(),
                        "platform": std::env::consts::OS,
                        "metadata": sanitize_diag_value(serde_json::json!({ "summary": meta_owned })),
                    });
                    append_jsonl_line(&root, false, &record);
                }
                if let Some(body) = content_body {
                    let sanitized_body =
                        redact_diag_line(&crate::context::redact_sensitive_text(&body));
                    let content_record = serde_json::json!({
                        "timestampMs": ts,
                        "level": "content",
                        "event": tag_owned,
                        "platform": std::env::consts::OS,
                        "warning": "containsUserText",
                        "content": { "text": sanitized_body },
                    });
                    append_jsonl_line(&root, true, &content_record);
                }
            })
            .await;
        });
    }
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// 标准 PKZIP（Deflated 模式）写入器，用于打包诊断包。
pub(crate) fn write_zip_deflated(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    use flate2::{Compression, write::DeflateEncoder};
    let entry_count = u16::try_from(entries.len()).map_err(|_| "诊断包文件数超过 ZIP 限制")?;
    let mut out = Vec::new();
    let mut central = Vec::new();
    // 有效 DOS 日期：1980-01-01（0x0021），时间 00:00:00（0x0000）。
    let dos_time: u16 = 0x0000;
    let dos_date: u16 = 0x0021;
    let method: u16 = 8; // Deflated

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| "日志文件名过长")?;
        let crc = crc32_ieee(data);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(data)
            .map_err(|e| format!("压缩诊断条目失败：{e}"))?;
        let compressed = encoder
            .finish()
            .map_err(|e| format!("完成诊断条目压缩失败：{e}"))?;
        let comp_size =
            u32::try_from(compressed.len()).map_err(|_| "单个诊断条目压缩后超出 ZIP 上限")?;
        let uncomp_size = u32::try_from(data.len()).map_err(|_| "单个日志文件超出 ZIP 上限")?;
        let offset = u32::try_from(out.len()).map_err(|_| "诊断包体积超出 ZIP 上限")?;

        // Local file header (30 bytes + name + compressed data)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_size.to_le_bytes());
        out.extend_from_slice(&uncomp_size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&compressed);

        // Central directory header (46 bytes + name)
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&dos_time.to_le_bytes());
        central.extend_from_slice(&dos_date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&comp_size.to_le_bytes());
        central.extend_from_slice(&uncomp_size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).map_err(|_| "诊断包体积超出 ZIP 上限")?;
    let cd_size = u32::try_from(central.len()).map_err(|_| "诊断包目录区超出 ZIP 上限")?;
    out.extend_from_slice(&central);

    // End of central directory record (22 bytes)
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

fn read_tail_capped(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let max = max_bytes as u64;
    if len > max {
        file.seek(SeekFrom::End(-(max as i64)))?;
    }
    let mut buf = Vec::with_capacity(len.min(max) as usize);
    file.take(max).read_to_end(&mut buf)?;
    Ok(buf)
}

fn is_content_diag_log_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("say-it-content-") && lower.ends_with(".jsonl")
}

fn is_runtime_diag_log_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !is_content_diag_log_name(&lower)
        && lower.starts_with("say-it-")
        && lower.ends_with(".jsonl")
}

fn is_managed_diag_log_name(name: &str) -> bool {
    is_runtime_diag_log_name(name) || is_content_diag_log_name(name)
}

pub(crate) fn build_diagnostic_bundle(
    root: Option<&Path>,
    meta_json: &[u8],
    include_content: bool,
) -> Result<Vec<u8>, String> {
    build_diagnostic_bundle_full(root, meta_json, None, None, include_content)
}

pub(crate) fn build_diagnostic_bundle_full(
    root: Option<&Path>,
    meta_json: &[u8],
    summary_json: Option<&[u8]>,
    config_json: Option<&[u8]>,
    include_content: bool,
) -> Result<Vec<u8>, String> {
    let mut owned: Vec<(String, Vec<u8>)> = vec![("meta.json".into(), meta_json.to_vec())];
    let mut total_bytes = meta_json.len();
    if let Some(summary) = summary_json {
        total_bytes += summary.len();
        owned.push(("summary.json".into(), summary.to_vec()));
    }
    if let Some(cfg) = config_json {
        total_bytes += cfg.len();
        owned.push(("configuration.json".into(), cfg.to_vec()));
    }
    if let Some(root) = root {
        // 如存在栈溢出崩溃日志则优先收入诊断包，便于排查底层原生崩溃。
        let crash_log = root.join("say-it-stack-overflow.log");
        if owned.len() < MAX_BUNDLE_FILES
            && total_bytes < MAX_BUNDLE_TOTAL_BYTES
            && let Ok(meta) = std::fs::symlink_metadata(&crash_log)
            && !meta.file_type().is_symlink()
            && meta.is_file()
        {
            let budget = (MAX_BUNDLE_TOTAL_BYTES - total_bytes).min(MAX_BUNDLE_FILE_BYTES);
            if let Ok(bytes) = read_tail_capped(&crash_log, budget) {
                let sanitized = redact_diag_line(&String::from_utf8_lossy(&bytes)).into_bytes();
                let capped = if sanitized.len() > budget {
                    sanitized[..budget].to_vec()
                } else {
                    sanitized
                };
                total_bytes += capped.len();
                owned.push(("say-it-stack-overflow.log".into(), capped));
            }
        }
        let logs_dir = root.join(LOGS_DIR);
        if let Ok(entries) = std::fs::read_dir(&logs_dir) {
            let mut files: Vec<_> = entries.flatten().collect();
            files.sort_by_key(|e| e.file_name());
            for entry in files {
                if owned.len() >= MAX_BUNDLE_FILES || total_bytes >= MAX_BUNDLE_TOTAL_BYTES {
                    break;
                }
                let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let allowed = is_runtime_diag_log_name(&name)
                    || (include_content && is_content_diag_log_name(&name));
                if !allowed {
                    continue;
                }
                let remaining = MAX_BUNDLE_TOTAL_BYTES.saturating_sub(total_bytes);
                let budget = MAX_BUNDLE_FILE_BYTES.min(remaining);
                if budget == 0 {
                    break;
                }
                if let Ok(bytes) = read_tail_capped(&entry.path(), budget) {
                    total_bytes += bytes.len();
                    owned.push((format!("logs/{name}"), bytes));
                }
            }
        }
    }
    let refs: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    write_zip_deflated(&refs)
}

pub(crate) fn format_diagnostic_summary(
    prefs: &application::Preferences,
    asr_stat: Option<&crate::engine::LocalAsrLoadStat>,
) -> String {
    let asr_route = match prefs.online_asr(application::Recognition::Dictation) {
        Ok(Some(m)) if crate::engine::cloud::is_apple_speech_id(&m.id) => {
            format!("{} (local)", m.id)
        }
        Ok(Some(m)) => format!("{} (cloud)", m.id),
        Ok(None) => {
            if let Some(extra_id) = prefs
                .selection
                .extra_local_asr
                .get(&application::Recognition::Dictation)
                .filter(|id| !id.trim().is_empty())
            {
                format!("{extra_id} (local)")
            } else {
                format!(
                    "{} (local)",
                    prefs
                        .speech_model(application::Recognition::Dictation)
                        .title(application::Recognition::Dictation)
                )
            }
        }
        Err(err) => format!("unready ({})", crate::engine::redact_paths(err)),
    };
    let polish_route = if !prefs.polish {
        "disabled".to_owned()
    } else if let Some(svc) = prefs.dictation_service() {
        format!(
            "{} / {} (cloud)",
            crate::services::service_adapter(svc),
            svc.model
        )
    } else if let Some(extra_id) = prefs
        .selection
        .extra_local_polish_for(crate::services::DICTATION_POLISH)
    {
        format!("{extra_id} (local)")
    } else {
        format!("{} (local)", prefs.selection.local_polish.label())
    };
    let (mem_mb, mem_avail_mb, gpu_name, gpu_mb, gpu_avail_mb, unified_memory) =
        crate::engine::residency::resource_snapshot_for_diag();
    let gpu_desc = match (&gpu_name, gpu_mb) {
        (Some(name), total) if total > 0 => {
            let avail_note = gpu_avail_mb
                .map(|a| format!("，当前可用 {a} MB"))
                .unwrap_or_default();
            if unified_memory {
                format!("{name}（统一内存显卡上限 {total} MB{avail_note}）")
            } else {
                format!("{name}（显存 {total} MB{avail_note}）")
            }
        }
        (Some(name), _) => name.clone(),
        _ => "未检测到独立显卡".to_owned(),
    };
    let mem_avail_note = mem_avail_mb
        .map(|a| format!("（当前可用 {a} MB）"))
        .unwrap_or_default();
    let mut lines = vec![
        if crate::identity::IS_BETA {
            "### SayIt 诊断摘要 (NSH Beta · Redacted)"
        } else {
            "### SayIt 诊断摘要 (Redacted)"
        }
        .to_owned(),
        format!(
            "- **版本 / 系统**：v{} (`{}` / `{}`)",
            app_version(),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        format!("- **硬件**：{gpu_desc}｜内存 {mem_mb} MB{mem_avail_note}"),
        format!(
            "- **界面 / 运行模式**：{} · {:?}",
            if prefs.pro { "pro" } else { "simple" },
            prefs.execution
        ),
        format!(
            "- **听写配置**：识别模型 `{asr_route}`｜智能润色 `{polish_route}` (minChars={})",
            prefs.polish_min_chars
        ),
        format!(
            "- **扩展与日志**：Verbose Logging={} · Custom Providers={} · Extensions={}",
            prefs.diagnostics_verbose,
            prefs.custom_providers.len(),
            prefs.extensions.len()
        ),
    ];
    let statuses = crate::engine::residency::status_snapshot();
    let installed = crate::engine::Models::detect(prefs);
    let mut active_models = Vec::new();
    for pack in crate::packs::Pack::ALL {
        let mode = pack.mode(prefs);
        if mode == crate::application::LocalModelMode::Off {
            continue;
        }
        let m = pack.manifest();
        let mode_label = match mode {
            crate::application::LocalModelMode::Pinned => "常驻",
            crate::application::LocalModelMode::OnDemand => "按需",
            crate::application::LocalModelMode::Off => "停用",
        };
        let state_label = statuses
            .iter()
            .find(|(p, _)| *p == pack)
            .map(|(_, st)| match st {
                crate::engine::residency::Status::Ready => {
                    if mode == crate::application::LocalModelMode::OnDemand {
                        "自动待命/loaded"
                    } else {
                        "loaded"
                    }
                }
                crate::engine::residency::Status::Loading => "loading",
                crate::engine::residency::Status::Failed => "failed",
                crate::engine::residency::Status::Yielded => "已暂让显存/yielded",
                crate::engine::residency::Status::Waiting => "waiting",
            })
            .unwrap_or("unloaded");
        let pack_state = if match pack {
            crate::packs::Pack::Speech(m) => installed.has(m),
            crate::packs::Pack::Punctuation => installed.punctuation,
            crate::packs::Pack::Text(m) => {
                installed.polish[m as usize] != crate::engine::Model::Missing
            }
        } {
            "installed"
        } else {
            "missing"
        };
        active_models.push(format!(
            "  - `{}`：{mode_label}（{state_label}，文件：{pack_state}）",
            m.id
        ));
    }
    let extra_statuses = crate::engine::residency::extra_status_snapshot();
    for extra in crate::packs::installed_extra_packs() {
        let mode = extra.mode(prefs);
        if mode == crate::application::LocalModelMode::Off {
            continue;
        }
        let mode_label = match mode {
            crate::application::LocalModelMode::Pinned => "常驻",
            crate::application::LocalModelMode::OnDemand => "按需",
            crate::application::LocalModelMode::Off => "停用",
        };
        let state_label = extra_statuses
            .get(&extra.manifest.id)
            .map(|st| match st {
                crate::engine::residency::Status::Ready => {
                    if mode == crate::application::LocalModelMode::OnDemand {
                        "自动待命/loaded"
                    } else {
                        "loaded"
                    }
                }
                crate::engine::residency::Status::Loading => "loading",
                crate::engine::residency::Status::Failed => "failed",
                crate::engine::residency::Status::Yielded => "已暂让显存/yielded",
                crate::engine::residency::Status::Waiting => "waiting",
            })
            .unwrap_or("unloaded");
        active_models.push(format!(
            "  - `{}`：{mode_label}（{state_label}，文件：installed）",
            extra.manifest.id
        ));
    }
    if !active_models.is_empty() {
        lines.push("- **本地模型状态**：".to_owned());
        lines.extend(active_models);
    }
    if let Some(stat) = asr_stat {
        lines.push(format!(
            "- **本地识别最近加载**：`{}`｜设备 `{}`（GPU={}）｜加载耗时 {} ms，预热 {} ms",
            stat.model_name,
            crate::engine::redact_paths(&stat.device_name),
            stat.on_gpu,
            stat.load_model_ms,
            stat.warmup_ms
        ));
    }
    if let Some(load) = crate::engine::last_local_llm_load_stat() {
        let mem_note = if load.gpu_total_mb > 0 {
            format!("，加载后显存余量 {}/{} MB", load.gpu_free_mb, load.gpu_total_mb)
        } else {
            String::new()
        };
        lines.push(format!(
            "- **本地润色最近加载**：`{}`｜设备 `{}`（GPU={}{mem_note}）｜加载耗时 {} ms",
            load.model_name,
            crate::engine::redact_paths(&load.device_name),
            load.on_gpu,
            load.load_ms
        ));
    }
    let llm_runs = crate::engine::recent_local_llm_runs();
    if !llm_runs.is_empty() {
        let count = llm_runs.len();
        let avg_gen = llm_runs.iter().map(|r| r.generate_ms).sum::<f64>() / count as f64;
        let tps_vals: Vec<f64> = llm_runs.iter().filter_map(|r| r.tokens_per_sec).collect();
        let tps_note = if tps_vals.is_empty() {
            String::new()
        } else {
            let avg_tps = tps_vals.iter().sum::<f64>() / tps_vals.len() as f64;
            format!("（约 {avg_tps:.1} tok/s）")
        };
        if let Some(latest) = llm_runs.last() {
            lines.push(format!(
                "- **本地润色近期推理**（最近 {count} 次）：平均生成 {:.0} ms{tps_note}；最近一次 prompt {:.0} ms（评估 {}/{} tokens）+ generate {:.0} ms（{} tokens / {} 次前向）",
                avg_gen,
                latest.prompt_ms.round(),
                latest.prompt_evaluated,
                latest.prompt_tokens,
                latest.generate_ms.round(),
                latest.output_tokens,
                latest.forward_passes,
            ));
        }
    }
    lines.push("> 以上摘要仅包含软硬件配置与纯数字性能数据，不含任何用户输入内容、热词、屏幕文字、密钥或本机用户名路径。".to_owned());
    lines.join("\n")
}

pub fn copy_diagnostic_summary(s: Studio, feedback: Option<Signal<String>>) {
    let summary = s.prefs.with_untracked(|p| {
        format_diagnostic_summary(p, crate::engine::last_local_asr_stat().as_ref())
    });
    if s.preview {
        if let Some(sig) = feedback {
            sig.try_set("脱敏诊断摘要已复制，可直接粘贴到 GitHub Issue 或邮件".into());
        } else {
            s.message.set("脱敏诊断摘要已复制".into());
        }
        return;
    }
    s.spawn_app(async move {
        let ok = !matches!(
            nsh_core::element::set_clipboard_text(summary).await,
            nsh_core::element::ClipboardWrite::Failed
        );
        if ok {
            if let Some(sig) = feedback {
                sig.try_set("脱敏诊断摘要已复制，可直接粘贴到 GitHub Issue 或邮件".into());
            } else {
                s.message.try_set("脱敏诊断摘要已复制".into());
            }
        } else if let Some(sig) = feedback {
            sig.try_set("复制诊断摘要失败，请重试".into());
        } else {
            s.message.try_set("复制诊断摘要失败，请重试".into());
        }
    });
}

fn validate_diag_export_path(
    dest: &Path,
    root: Option<&Path>,
    default_dir: Option<&Path>,
) -> Result<(), String> {
    if !dest.is_absolute() {
        return Err("诊断包保存路径必须是绝对路径".into());
    }
    if !dest
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return Err("诊断包仅支持保存为 .zip 文件".into());
    }
    let dest_canon = resolve_canonical_prefix(dest);
    let restricted_dirs: Vec<PathBuf> = [
        root.map(Path::to_path_buf),
        default_dir.map(Path::to_path_buf),
        root.map(|d| d.join(LOGS_DIR)),
        default_dir.map(|d| d.join(LOGS_DIR)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if restricted_dirs.iter().any(|dir| {
        let canon = resolve_canonical_prefix(dir);
        path_eq(&dest_canon, &canon) || path_is_inside(&dest_canon, &canon)
    }) {
        return Err("诊断包不能导出到应用内部数据或日志目录。".into());
    }
    Ok(())
}

pub fn export_diagnostic_bundle_dialog(
    s: Studio,
    include_content: bool,
    feedback: Option<Signal<String>>,
) {
    if s.preview {
        return;
    }
    let (summary, config_bytes, summary_bytes) = s.prefs.with_untracked(|p| {
        let summary =
            format_diagnostic_summary(p, crate::engine::last_local_asr_stat().as_ref());
        let (memory_gb, unified_memory) = crate::engine::residency::hardware_memory_gb();
        let (mem_mb, mem_avail_mb, gpu_name, gpu_mb, gpu_avail_mb, _) =
            crate::engine::residency::resource_snapshot_for_diag();
        let llm_load = crate::engine::last_local_llm_load_stat().map(|l| {
            serde_json::json!({
                "modelName": l.model_name,
                "gpu": l.on_gpu,
                "gpuDevice": crate::engine::redact_paths(&l.device_name),
                "loadMs": l.load_ms,
                "gpuTotalMb": l.gpu_total_mb,
                "gpuFreeMb": l.gpu_free_mb,
            })
        });
        let llm_runs: Vec<serde_json::Value> = crate::engine::recent_local_llm_runs()
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "promptMs": r.prompt_ms,
                    "promptEvaluated": r.prompt_evaluated,
                    "promptTokens": r.prompt_tokens,
                    "generateMs": r.generate_ms,
                    "outputTokens": r.output_tokens,
                    "forwardPasses": r.forward_passes,
                    "tokensPerSec": r.tokens_per_sec,
                })
            })
            .collect();
        let statuses = crate::engine::residency::status_snapshot();
        let extra_statuses = crate::engine::residency::extra_status_snapshot();
        let installed = crate::engine::Models::detect(p);
        let mut local_models: Vec<serde_json::Value> = crate::packs::Pack::ALL
            .into_iter()
            .map(|pack| {
                let m = pack.manifest();
                let mode = match pack.mode(p) {
                    crate::application::LocalModelMode::Pinned => "pinned",
                    crate::application::LocalModelMode::OnDemand => "on_demand",
                    crate::application::LocalModelMode::Off => "off",
                };
                let status = statuses.iter().find(|(pk, _)| *pk == pack).map(|(_, st)| *st);
                let state = status
                    .map(|st| match st {
                        crate::engine::residency::Status::Ready => "loaded",
                        crate::engine::residency::Status::Loading => "loading",
                        crate::engine::residency::Status::Failed => "failed",
                        crate::engine::residency::Status::Yielded => "yielded",
                        crate::engine::residency::Status::Waiting => "waiting",
                    })
                    .unwrap_or("unloaded");
                serde_json::json!({
                    "pluginId": m.id,
                    "mode": mode,
                    "residencyState": state,
                    "autoActive": pack.mode(p) == crate::application::LocalModelMode::OnDemand
                        && status == Some(crate::engine::residency::Status::Ready),
                    "packState": if match pack {
                        crate::packs::Pack::Speech(m) => installed.has(m),
                        crate::packs::Pack::Punctuation => installed.punctuation,
                        crate::packs::Pack::Text(m) => {
                            installed.polish[m as usize] != crate::engine::Model::Missing
                        }
                    } { "installed" } else { "missing" },
                })
            })
            .collect();
        for extra in crate::packs::installed_extra_packs() {
            let mode_enum = extra.mode(p);
            let mode = match mode_enum {
                crate::application::LocalModelMode::Pinned => "pinned",
                crate::application::LocalModelMode::OnDemand => "on_demand",
                crate::application::LocalModelMode::Off => "off",
            };
            let status = extra_statuses.get(&extra.manifest.id).copied();
            let state = status
                .map(|st| match st {
                    crate::engine::residency::Status::Ready => "loaded",
                    crate::engine::residency::Status::Loading => "loading",
                    crate::engine::residency::Status::Failed => "failed",
                    crate::engine::residency::Status::Yielded => "yielded",
                    crate::engine::residency::Status::Waiting => "waiting",
                })
                .unwrap_or("unloaded");
            local_models.push(serde_json::json!({
                "pluginId": extra.manifest.id,
                "mode": mode,
                "residencyState": state,
                "autoActive": mode_enum == crate::application::LocalModelMode::OnDemand
                    && status == Some(crate::engine::residency::Status::Ready),
                "packState": "installed",
            }));
        }
        let auto_residency = crate::engine::residency::auto_residency_summary(p);
        let dictation_asr_model = match p.online_asr(application::Recognition::Dictation) {
            Ok(Some(m)) => m.id.to_owned(),
            Ok(None) => p
                .selection
                .extra_local_asr
                .get(&application::Recognition::Dictation)
                .filter(|id| !id.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    p.speech_model(application::Recognition::Dictation)
                        .title(application::Recognition::Dictation)
                        .to_owned()
                }),
            Err(_) => String::new(),
        };
        let smart_llm_provider_id = p
            .dictation_service()
            .map(|svc| crate::services::service_adapter(svc).to_owned())
            .unwrap_or_else(|| {
                p.selection
                    .extra_local_polish_for(crate::services::DICTATION_POLISH)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| p.selection.local_polish.key().to_owned())
            });
        let summary_json = serde_json::json!({
            "app": "sayit-nsh",
            "version": app_version(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "memoryGb": memory_gb,
            "memoryMb": mem_mb,
            "memoryAvailableMb": mem_avail_mb,
            "gpuName": gpu_name,
            "gpuMemoryMb": gpu_mb,
            "gpuAvailableMb": gpu_avail_mb,
            "unifiedMemory": unified_memory,
            "residentModels": crate::engine::residency::ready_models(),
            "localModels": local_models,
            "autoResidency": auto_residency,
            "localLlm": {
                "lastLoad": llm_load,
                "recentRuns": llm_runs,
            },
            "text": summary,
        });
        let config_json = serde_json::json!({
            "pro": p.pro,
            "execution": format!("{:?}", p.execution),
            "uiLocale": p.ui_locale,
            "historyEnabled": p.save_history,
            "finalDraftObservationEnabled": p.history_prefs.observe_edits,
            "correctionLearningEnabled": p.history_prefs.correction_learning,
            "cloudLearningContextEnabled": p.history_prefs.cloud_learning,
            "learningMemoryRetentionDays": p.history_prefs.learning_retention_days,
            "historyRetentionDays": p.history_prefs.retention_days,
            "smartInputRecordingEnabled": p.history_prefs.save_smart_input,
            "verboseLogging": p.diagnostics_verbose,
            "dictationAsrModel": dictation_asr_model,
            "smartProcessingEnabled": p.polish,
            "smartLlmProviderId": smart_llm_provider_id,
            "polish": p.polish,
            "polishMinChars": p.polish_min_chars,
            "rules": p.rules,
            "paste": p.paste,
            "diagnosticsVerbose": p.diagnostics_verbose,
            "localModels": local_models,
            "autoResidency": auto_residency,
            "customProvidersCount": p.custom_providers.len(),
            "extensionsCount": p.extensions.len(),
            "hotwordsCount": p.hotwords.len(),
            "profilesCount": p.profiles.len(),
        });
        (
            summary,
            serde_json::to_vec_pretty(&config_json).unwrap_or_default(),
            serde_json::to_vec_pretty(&summary_json).unwrap_or_default(),
        )
    });
    let diag_channel = if crate::identity::IS_BETA {
        crate::identity::UPDATER_DEFAULT_CHANNEL.to_owned()
    } else {
        s.prefs.with_untracked(|p| {
            if is_effective_beta_channel(&p.updater.channel, app_version()) {
                "beta".to_owned()
            } else {
                "stable".to_owned()
            }
        })
    };
    let meta = serde_json::json!({
        "app": "sayit-nsh",
        "channel": diag_channel,
        "version": app_version(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "verboseLogging": s.prefs.with_untracked(|p| p.diagnostics_verbose),
        "includeContentLogs": include_content,
        "proLayout": s.prefs.with_untracked(|p| p.pro),
        "executionMode": format!("{:?}", s.prefs.with_untracked(|p| p.execution)),
        "summary": summary,
    });
    let meta_bytes = serde_json::to_vec_pretty(&meta).unwrap_or_default();
    s.spawn_app(async move {
        let dialog = SaveDialog::new()
            .file_name("say-it-diagnostics.zip")
            .filter(FileFilter::new("ZIP 压缩包", ["zip"]));
        let Ok(Some(dest)) = pick_save_path(dialog).await else {
            return;
        };
        let root = effective_data_dir();
        let default_dir = nsh_core::element::data_dir();
        if let Err(err) = validate_diag_export_path(&dest, root.as_deref(), default_dir.as_deref()) {
            if let Some(sig) = feedback {
                sig.try_set(err);
            } else {
                s.message.try_set(err);
            }
            return;
        }
        let res = nsh_core::element::blocking(move || {
            let bytes = build_diagnostic_bundle_full(
                root.as_deref(),
                &meta_bytes,
                Some(&summary_bytes),
                Some(&config_bytes),
                include_content,
            )?;
            let mut f =
                std::fs::File::create(&dest).map_err(|e| format!("写入诊断包失败：{e}"))?;
            f.write_all(&bytes)
                .map_err(|e| format!("写入诊断包失败：{e}"))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        match res {
            Ok(()) => {
                let msg = if include_content {
                    "诊断包已导出，其中包含输入文本"
                } else if feedback.is_some() {
                    "脱敏诊断包已导出（不含输入内容）"
                } else {
                    "诊断包已导出"
                };
                if let Some(sig) = feedback {
                    sig.try_set(msg.into());
                } else {
                    s.message.try_set(msg.into());
                }
            }
            Err(e) => {
                if let Some(sig) = feedback {
                    sig.try_set(e);
                } else {
                    s.message.try_set(e);
                }
            }
        }
    });
}

fn updates_dir() -> Result<PathBuf, String> {
    effective_data_dir()
        .map(|root| root.join("updates"))
        .ok_or_else(|| "无法定位更新缓存目录".to_owned())
}

fn wire_to_release_info(w: &crate::engine::cloud::wire::WireAvailableUpdate) -> ReleaseInfo {
    let published_at = w
        .pub_date
        .split('T')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned();
    let html_url = if w.release_url.starts_with("https://") {
        w.release_url.clone()
    } else {
        RELEASES_PAGE.to_owned()
    };
    ReleaseInfo {
        version: w.version.clone(),
        prerelease: w.prerelease,
        published_at,
        body: w.notes.trim().to_owned(),
        html_url,
    }
}

pub fn cancel_update_download(s: Studio) {
    cancel_download_in(&s.update_cancel.get());
}

pub(crate) fn cancel_download_in(
    slot: &std::sync::Mutex<Option<std::sync::Arc<crate::cancellation::CancellationFlag>>>,
) {
    if let Ok(mut guard) = slot.lock()
        && let Some(flag) = guard.take()
    {
        flag.store(true, Ordering::Release);
    }
}

fn combine_manual_update_errors(
    app_err: &str,
    model_err: &str,
    plugin_err: &str,
    timed_out: bool,
) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for raw in [app_err, model_err, plugin_err] {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !parts.contains(&trimmed) {
            parts.push(trimmed);
        }
    }
    if timed_out {
        parts.push("检查更新超时，请稍后重试");
    }
    parts.join("；")
}

fn unignore_version_on_manual_check(
    updater: &mut crate::application::UpdaterPrefs,
    found_version: &str,
) -> bool {
    let found = found_version.trim();
    if !found.is_empty() && updater.ignored_app_version == found {
        updater.ignored_app_version.clear();
        updater.dismissed_update_signature.clear();
        true
    } else {
        false
    }
}

pub fn check_updates_now(s: Studio, manual: bool) {
    if s.preview {
        return;
    }
    let busy = s.update_check.with_untracked(|u| {
        u.checking
            || u.downloading
            || u.installing
            || u.rollback.downloading
            || u.rollback.launching
    });
    if busy {
        return;
    }
    // 统一刷新本地模型与官方插件在线目录，保持三合一更新检查体验一致。
    s.downloads.refresh_online_catalog();
    s.plugins.refresh_catalog(s);
    if !UPDATER_INSTALL_SUPPORTED {
        let my_gen = s.update_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        s.update_check.update(|u| {
            u.checking = true;
            u.available = None;
            u.wire_available = None;
            u.ready_path = None;
            u.installer_opened = false;
            u.downloaded_bytes = 0;
            u.total_bytes = 0;
            if manual {
                u.error.clear();
            }
        });
        s.spawn_app(async move {
            let mut waited = 0u32;
            let mut timed_out = false;
            while !s.exiting.get() && s.update_gen.get() == my_gen {
                let loading_models = s.downloads.online_loading.try_get().unwrap_or(false);
                let loading_plugins = s.plugins.refreshing();
                if !loading_models && !loading_plugins {
                    break;
                }
                if waited >= 375 {
                    timed_out = true;
                    break;
                }
                timer(Duration::from_millis(80)).await;
                waited += 1;
            }
            if s.exiting.get() || s.update_gen.get() != my_gen {
                return;
            }
            let model_err = s
                .downloads
                .online_error
                .try_get()
                .flatten()
                .unwrap_or_default();
            let plugin_err = s.plugins.catalog_error.try_get().unwrap_or_default();
            let combined_err =
                combine_manual_update_errors("", &model_err, &plugin_err, timed_out);
            s.update_check.update(|u| {
                u.checking = false;
                if combined_err.is_empty() {
                    u.checked = true;
                    if manual {
                        u.error.clear();
                    }
                } else if manual {
                    u.checked = false;
                    u.error = combined_err.clone();
                }
            });
            let installed = s.installed.get_untracked();
            let count = s.prefs.with_untracked(|p| {
                s.downloads.visible_update_count_untracked(p, installed)
                    + s.plugins.update_count_untracked(p)
            });
            if manual
                && count > 0
                && matches!(s.modal.get_untracked(), None | Some((Page::Settings, 0)))
            {
                s.modal.set(Some(UPDATE_DIALOG));
            }
        });
        return;
    }
    let Ok(dir) = updates_dir() else {
        if manual {
            s.update_check
                .update(|u| u.error = "无法定位更新缓存目录".into());
        }
        return;
    };
    let channel = if crate::identity::IS_BETA {
        Some(crate::identity::UPDATER_DEFAULT_CHANNEL.to_owned())
    } else {
        s.prefs.with_untracked(|p| {
            let ch = p.updater.channel.trim();
            matches!(ch, "stable" | "beta").then(|| ch.to_owned())
        })
    };
    let version = app_version().to_owned();
    let my_gen = s.update_gen.with(|g| {
        *g = g.wrapping_add(1);
        *g
    });
    s.update_check.update(|u| {
        u.checking = true;
        if manual {
            u.error.clear();
        }
    });
    s.spawn_app(async move {
        let res = nsh_core::element::blocking(move || {
            engine::cloud::updater_check(version, channel, dir)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);

        if s.update_gen.get() != my_gen {
            return;
        }
        let mut found_version_for_unignore: Option<String> = None;
        let mut app_err = String::new();
        s.update_check.update(|u| {
            if u.downloading || u.installing {
                u.checking = false;
                return;
            }
            if !manual {
                u.checking = false;
            }
            match res {
                Ok(engine::cloud::wire::UpdaterReply::Disabled { .. }) => {
                    u.checked = true;
                    u.available = None;
                    u.wire_available = None;
                    u.ready_path = None;
                    u.installer_opened = false;
                    u.downloaded_bytes = 0;
                    u.total_bytes = 0;
                    u.error.clear();
                }
                Ok(engine::cloud::wire::UpdaterReply::UpToDate { source }) => {
                    u.checked = true;
                    u.source = source;
                    u.available = None;
                    u.wire_available = None;
                    u.ready_path = None;
                    u.installer_opened = false;
                    u.downloaded_bytes = 0;
                    u.total_bytes = 0;
                    u.error.clear();
                }
                Ok(engine::cloud::wire::UpdaterReply::Available {
                    source,
                    available,
                    ready_path,
                }) => {
                    if let Err(err) = validate_asset_ownership(
                        &available.product_id,
                        &available.channel,
                        &available.filename,
                    ) {
                        u.checked = true;
                        u.available = None;
                        u.wire_available = None;
                        u.ready_path = None;
                        u.installer_opened = false;
                        app_err = err.clone();
                        u.error = err;
                        return;
                    }
                    found_version_for_unignore = Some(available.version.clone());
                    let same_ready = u.ready_path.is_some() && u.ready_path == ready_path;
                    u.checked = true;
                    u.source = Some(source);
                    u.available = Some(wire_to_release_info(&available));
                    u.total_bytes = available.size_bytes;
                    u.downloaded_bytes = if ready_path.is_some() {
                        available.size_bytes
                    } else {
                        0
                    };
                    u.ready_path = ready_path;
                    if !same_ready {
                        u.installer_opened = false;
                    }
                    u.wire_available = Some(available);
                    u.error.clear();
                }
                Ok(_) => {
                    if manual {
                        app_err = "无效的更新检查响应".into();
                        u.error = app_err.clone();
                    }
                }
                Err(err) => {
                    if manual {
                        app_err = err.clone();
                        u.error = err;
                    }
                }
            }
        });
        if manual
            && let Some(ver) = found_version_for_unignore.as_deref()
            && s.prefs
                .with_untracked(|p| p.updater.ignored_app_version == ver)
        {
            s.prefs.update(|p| {
                unignore_version_on_manual_check(&mut p.updater, ver);
            });
        }
        if manual && !s.exiting.get() && s.update_gen.get() == my_gen {
            let mut waited = 0u32;
            let mut timed_out = false;
            while !s.exiting.get() && s.update_gen.get() == my_gen {
                let loading_models = s.downloads.online_loading.try_get().unwrap_or(false);
                let loading_plugins = s.plugins.refreshing();
                if !loading_models && !loading_plugins {
                    break;
                }
                if waited >= 150 {
                    timed_out = true;
                    break;
                }
                timer(Duration::from_millis(80)).await;
                waited += 1;
            }
            if !s.exiting.get() && s.update_gen.get() == my_gen {
                let model_err = s
                    .downloads
                    .online_error
                    .try_get()
                    .flatten()
                    .unwrap_or_default();
                let plugin_err = s.plugins.catalog_error.try_get().unwrap_or_default();
                let combined_err =
                    combine_manual_update_errors(&app_err, &model_err, &plugin_err, timed_out);
                let installed = s.installed.get_untracked();
                let extra_count = s.prefs.with_untracked(|p| {
                    s.downloads.visible_update_count_untracked(p, installed)
                        + s.plugins.update_count_untracked(p)
                });
                let app_has_update = s.update_check.with_untracked(|u| {
                    u.available.as_ref().is_some_and(|rel| {
                        s.prefs
                            .with_untracked(|p| p.updater.ignored_app_version != rel.version)
                            || u.ready_path.is_some()
                    })
                });
                s.update_check.update(|u| {
                    u.checking = false;
                    if !u.downloading && !u.installing {
                        u.error = combined_err.clone();
                        if !combined_err.is_empty() && !app_has_update && extra_count == 0 {
                            u.checked = false;
                        }
                    }
                });
                if (app_has_update || extra_count > 0)
                    && !s.prefs.with_untracked(|p| p.needs_setup)
                    && matches!(s.modal.get_untracked(), None | Some((Page::Settings, 0)))
                {
                    s.modal.set(Some(UPDATE_DIALOG));
                }
            }
        }
    });
}

fn legacy_rollback_wire_update() -> Result<crate::engine::cloud::wire::WireAvailableUpdate, String>
{
    if !UPDATER_INSTALL_SUPPORTED {
        return Err(NSH_UPDATER_DISABLED_REASON.into());
    }
    let asset = crate::identity::legacy_rollback_asset()
        .ok_or_else(|| "当前平台暂不支持自动回退旧版".to_owned())?;
    Ok(crate::engine::cloud::wire::WireAvailableUpdate {
        product_id: crate::identity::PRODUCT_ID.to_owned(),
        channel: "stable".to_owned(),
        version: asset.version.to_owned(),
        tag: asset.tag.to_owned(),
        pub_date: "2026-12-21T15:51:26Z".to_owned(),
        prerelease: false,
        notes: String::new(),
        release_url: asset.release_url.to_owned(),
        filename: asset.filename.to_owned(),
        size_bytes: asset.size_bytes,
        sha256: asset.sha256.to_owned(),
        urls: asset.urls.iter().map(|&u| u.to_owned()).collect(),
    })
}

fn rollback_busy_without_self_untracked(s: Studio) -> bool {
    let ime_busy = {
        #[cfg(windows)]
        {
            s.ime.busy.get_untracked()
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    s.audio_busy_untracked()
        || s.file_busy.get_untracked().is_some()
        || s.downloads.any_active_untracked()
        || s.plugins.busy.get_untracked()
        || s.plugins.refreshing()
        || s.broadcast.busy.get_untracked()
        || s.lexicon.busy.get_untracked()
        || s.summary_busy.get_untracked()
        || s.history.retranscribing.get_untracked().is_some()
        || ime_busy
        || s.update_check
            .with_untracked(|u| u.downloading || u.installing)
        || s.resetting.get_untracked()
        || s.migrating_data_root.get_untracked()
        || is_data_root_op_active()
}

pub fn rollback_blocked(s: Studio) -> bool {
    if !UPDATER_INSTALL_SUPPORTED || crate::identity::legacy_rollback_asset().is_none() {
        return true;
    }
    let ime_busy = {
        #[cfg(windows)]
        {
            s.ime.busy.get()
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    s.audio_busy()
        || s.file_busy.get().is_some()
        || s.downloads.any_active()
        || s.plugins.busy.get()
        || s.plugins.refreshing()
        || s.broadcast.busy.get()
        || s.lexicon.busy.get()
        || s.summary_busy.get()
        || s.history.retranscribing.get().is_some()
        || ime_busy
        || s.update_check.with(|u| {
            u.downloading || u.installing || u.rollback.downloading || u.rollback.launching
        })
        || s.resetting.get()
        || s.migrating_data_root.get()
        || is_data_root_op_active()
}

pub fn rollback_blocked_untracked(s: Studio) -> bool {
    !UPDATER_INSTALL_SUPPORTED
        || crate::identity::legacy_rollback_asset().is_none()
        || rollback_busy_without_self_untracked(s)
        || s.update_check
            .with_untracked(|u| u.rollback.downloading || u.rollback.launching)
}

pub fn rollback_blocker(s: Studio) -> Option<&'static str> {
    if !UPDATER_INSTALL_SUPPORTED {
        Some(NSH_UPDATER_DISABLED_REASON)
    } else if crate::identity::legacy_rollback_asset().is_none() {
        Some("当前平台暂不支持自动回退旧版")
    } else if rollback_blocked_untracked(s) {
        Some("请先结束当前任务、更新下载、数据迁移或重置后再回退旧版")
    } else {
        None
    }
}

pub fn open_rollback_legacy_dialog(s: Studio) {
    if let Some(reason) = rollback_blocker(s) {
        s.message.set(reason.into());
        return;
    }
    s.update_check.update(|u| {
        if !u.rollback.downloading && !u.rollback.launching {
            u.rollback = RollbackSnapshot::default();
        }
    });
    s.modal.set(Some(ROLLBACK_LEGACY_DIALOG));
}

fn spawn_verified_package_download(
    s: Studio,
    wire: crate::engine::cloud::wire::WireAvailableUpdate,
    on_progress: impl Fn(u64, u64) + 'static,
    on_done: impl FnOnce(Result<PathBuf, String>, bool) + 'static,
) {
    let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
    if let Ok(mut guard) = s.update_cancel.get().lock() {
        if let Some(prev) = guard.replace(cancel.clone()) {
            prev.store(true, Ordering::Release);
        }
    }
    s.spawn_app(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let cancel_run = cancel.clone();
        let work = nsh_core::element::blocking(move || {
            let _write_guard = try_enter_data_write()?;
            let dir = updates_dir()?;
            engine::cloud::updater_download(wire, dir, &cancel_run, |downloaded, total| {
                let _ = tx.send((downloaded, total));
            })
        });
        tokio::pin!(work);
        let res = loop {
            tokio::select! {
                Some((downloaded, total)) = rx.recv() => {
                    on_progress(downloaded, total);
                }
                done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
            }
        };
        if let Ok(mut guard) = s.update_cancel.get().lock()
            && guard
                .as_ref()
                .is_some_and(|cur| std::sync::Arc::ptr_eq(cur, &cancel))
        {
            guard.take();
        }
        let cancelled = cancel.load(Ordering::Acquire);
        on_done(res, cancelled);
        s.finish_exit();
    });
}

fn start_update_download(s: Studio) {
    if s.preview {
        return;
    }
    if !UPDATER_INSTALL_SUPPORTED {
        s.update_check.update(|u| {
            u.error = NSH_UPDATER_DISABLED_REASON.into();
        });
        return;
    }
    if s.migrating_data_root.get_untracked()
        || s.resetting.get_untracked()
        || is_data_root_op_active()
    {
        s.update_check.update(|u| {
            u.error = "数据目录正在迁移或重置中，请稍后重试".into();
        });
        return;
    }
    let Some(wire) = s.update_check.with_untracked(|u| {
        (!u.downloading && !u.installing && !u.rollback.downloading && !u.rollback.launching)
            .then(|| u.wire_available.clone())
            .flatten()
    }) else {
        return;
    };
    if let Err(err) = validate_update_download(&wire) {
        s.update_check.update(|u| u.error = err);
        return;
    }
    if let Err(e) = updates_dir() {
        s.update_check.update(|u| u.error = e);
        return;
    }
    s.update_check.update(|u| {
        u.downloading = true;
        u.downloaded_bytes = 0;
        u.total_bytes = wire.size_bytes;
        u.ready_path = None;
        u.installer_opened = false;
        u.error.clear();
    });
    spawn_verified_package_download(
        s,
        wire,
        move |downloaded, total| {
            s.update_check.update(|u| {
                u.downloaded_bytes = downloaded;
                if total > 0 {
                    u.total_bytes = total;
                }
            });
        },
        move |res, cancelled| {
            s.update_check.update(|u| {
                u.downloading = false;
                match res {
                    Ok(path) => {
                        u.ready_path = Some(path);
                        u.downloaded_bytes = u.total_bytes;
                        u.error.clear();
                    }
                    Err(_) if cancelled => {
                        u.downloaded_bytes = 0;
                        u.error.clear();
                    }
                    Err(err) => {
                        u.error = err;
                    }
                }
            });
        },
    );
}

fn start_legacy_rollback(s: Studio) {
    if s.preview {
        return;
    }
    if let Some(reason) = rollback_blocker(s) {
        s.update_check.update(|u| {
            u.rollback.error = reason.into();
        });
        return;
    }
    let wire = match legacy_rollback_wire_update() {
        Ok(w) => w,
        Err(err) => {
            s.update_check.update(|u| u.rollback.error = err);
            return;
        }
    };
    if let Err(err) = validate_update_download(&wire) {
        s.update_check.update(|u| u.rollback.error = err);
        return;
    }
    if let Err(e) = updates_dir() {
        s.update_check.update(|u| u.rollback.error = e);
        return;
    }
    let total_bytes = wire.size_bytes;
    let launch_wire = wire.clone();
    s.update_check
        .update(|u| begin_rollback_download_state(u, total_bytes));
    spawn_verified_package_download(
        s,
        wire,
        move |downloaded, total| {
            s.update_check.update(|u| {
                u.rollback.downloaded_bytes = downloaded;
                if total > 0 {
                    u.rollback.total_bytes = total;
                }
            });
        },
        move |res, cancelled| {
            if cancelled || s.exiting.get() {
                s.update_check.update(|u| {
                    u.rollback.downloading = false;
                    u.rollback.downloaded_bytes = 0;
                    u.rollback.error.clear();
                });
                return;
            }
            if let Err(err) = res {
                s.update_check.update(|u| {
                    u.rollback.downloading = false;
                    u.rollback.error = err;
                });
                return;
            }
            if rollback_busy_without_self_untracked(s) {
                s.update_check.update(|u| {
                    u.rollback.downloading = false;
                    u.rollback.error =
                        "请先结束当前任务、更新下载、数据迁移或重置后再回退旧版".into();
                });
                return;
            }
            let dir = match updates_dir() {
                Ok(d) => d,
                Err(e) => {
                    s.update_check.update(|u| {
                        u.rollback.downloading = false;
                        u.rollback.error = e;
                    });
                    return;
                }
            };
            s.update_check.update(|u| {
                u.rollback.downloading = false;
                u.rollback.downloaded_bytes = u.rollback.total_bytes;
                u.rollback.launching = true;
                u.rollback.error.clear();
            });
            s.spawn_app(async move {
                s.pause_and_drain_mcp().await;
                let data_dir = cached_effective_data_dir().or_else(effective_data_dir);
                let product_id = launch_wire.product_id.clone();
                let channel = launch_wire.channel.clone();
                let filename = launch_wire.filename.clone();
                let size_bytes = launch_wire.size_bytes;
                let sha256 = launch_wire.sha256.clone();
                let launch_res = nsh_core::element::blocking(move || {
                    let data_ref = data_dir.as_deref();
                    run_legacy_rollback_launch_steps(
                        || {
                            verify_downloaded_installer_file(
                                &product_id,
                                &channel,
                                &dir,
                                &filename,
                                size_bytes,
                                &sha256,
                            )
                        },
                        || finalize_db_and_local_llm_for_rollback(data_ref),
                        // 回退旧安装器不传 /UPDATE，避免旧版跳过 WebView2 运行时检测。
                        |path| spawn_installer_process(path, false),
                        || match data_ref {
                            Some(d) => crate::mcp::clear_snapshots_for_rollback(d),
                            None => Ok(()),
                        },
                    )
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
                match launch_res {
                    Ok(()) => {
                        s.update_check.update(|u| {
                            u.rollback.launching = false;
                            u.rollback.error.clear();
                        });
                        #[cfg(target_os = "macos")]
                        s.message.set(
                            "已打开旧版安装包，即将退出，请将「说吧!」拖入「应用程序」替换"
                                .into(),
                        );
                        #[cfg(not(target_os = "macos"))]
                        s.message.set("旧版安装程序已启动，即将退出以完成回退…".into());
                        s.quit();
                    }
                    Err(err) => {
                        s.resume_mcp(false);
                        s.update_check.update(|u| {
                            u.rollback.launching = false;
                            u.rollback.error = err;
                        });
                        s.finish_exit();
                    }
                }
            });
        },
    );
}

fn install_downloaded_update(s: Studio) {
    if s.preview {
        return;
    }
    if !UPDATER_INSTALL_SUPPORTED {
        s.update_check.update(|u| {
            u.installing = false;
            u.error = NSH_UPDATER_DISABLED_REASON.into();
        });
        return;
    }
    let ime_busy = {
        #[cfg(windows)]
        {
            s.ime.busy.get_untracked()
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    if s.audio_busy_untracked()
        || s.file_busy.get_untracked().is_some()
        || s.downloads.any_active_untracked()
        || s.plugins.busy.get_untracked()
        || s.plugins.refreshing()
        || s.broadcast.busy.get_untracked()
        || s.resetting.get_untracked()
        || s.migrating_data_root.get_untracked()
        || is_data_root_op_active()
        || s.history.retranscribing.get_untracked().is_some()
        || ime_busy
    {
        s.update_check.update(|u| {
            u.error = "请先结束当前录音、转写、字幕输出、输入法、插件、数据目录或下载任务后再安装更新".into();
        });
        return;
    }
    let Some(wire) = s.update_check.with_untracked(|u| {
        (!u.downloading
            && !u.installing
            && !u.rollback.downloading
            && !u.rollback.launching
            && u.ready_path.is_some())
            .then(|| u.wire_available.clone())
            .flatten()
    }) else {
        return;
    };
    let dir = match updates_dir() {
        Ok(d) => d,
        Err(e) => {
            s.update_check.update(|u| u.error = e);
            return;
        }
    };
    if let Err(err) = validate_update_install_for_channel(
        &wire.product_id,
        &wire.channel,
        &dir,
        &wire.filename,
        wire.size_bytes,
        &wire.sha256,
    ) {
        s.update_check.update(|u| u.error = err);
        return;
    }
    s.update_check.update(|u| {
        u.installing = true;
        u.error.clear();
    });
    s.spawn_app(async move {
        let product_id = wire.product_id.clone();
        let channel = wire.channel.clone();
        let filename = wire.filename.clone();
        let size_bytes = wire.size_bytes;
        let sha256 = wire.sha256.clone();
        let res = nsh_core::element::blocking(move || {
            launch_verified_installer(
                &product_id,
                &channel,
                &dir,
                &filename,
                size_bytes,
                &sha256,
                true,
            )
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        match res {
            Ok(()) => {
                #[cfg(windows)]
                {
                    s.message.set("安装程序已启动，即将退出以完成更新…".into());
                    s.quit();
                }
                #[cfg(target_os = "macos")]
                {
                    s.update_check.update(|u| {
                        u.installing = false;
                        u.installer_opened = true;
                        u.error.clear();
                    });
                    s.message.set(
                        "已打开安装包，请将「说吧!」拖入「应用程序」替换后重启".into(),
                    );
                }
                #[cfg(not(any(windows, target_os = "macos")))]
                {
                    s.update_check.update(|u| u.installing = false);
                }
            }
            Err(err) => {
                s.update_check.update(|u| {
                    u.installing = false;
                    u.error = err;
                });
            }
        }
    });
}

/// 启动后自动检查模型包、插件与（当产品开通独立发布通道时）应用本体更新；绝不拉取正式版安装包。
pub fn watch_updates(s: Studio) {
    if s.preview {
        return;
    }
    spawn(async move {
        timer(Duration::from_secs(4)).await;
        loop {
            if s.exiting.get() {
                break;
            }
            if s.can_save.get_untracked()
                && !crate::settings::is_storage_corrupt_readonly()
                && s.prefs.with_untracked(|p| p.updater.auto_check)
                && !s.update_check.with_untracked(|u| {
                    u.checking || u.rollback.downloading || u.rollback.launching
                })
            {
                check_updates_now(s, false);
            }
            timer(Duration::from_secs(24 * 60 * 60)).await;
        }
    });
}

/// 规范化用户输入的数据目录路径（例如 Windows 2 字符盘符 `D:` 补全为 `D:\`），确保预览与迁移校验完全一致。
pub(crate) fn normalize_user_input_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    #[cfg(windows)]
    {
        let bytes = trimmed.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return PathBuf::from(format!("{trimmed}\\"));
        }
    }
    PathBuf::from(trimmed)
}

/// 与 `resolve_target_root` 一致的纯路径预览（用于首次引导的数据目录选择弹窗）。
pub(crate) fn preview_target_root(selected: &str, default_root: &Path) -> String {
    let trimmed = selected.trim();
    if trimmed.is_empty() {
        return default_root.to_string_lossy().into_owned();
    }
    let normalized = normalize_user_input_path(trimmed);
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && trimmed[2..].chars().all(|c| c == '\\' || c == '/')
    {
        return format!("{}\\{}", &trimmed[..2], CUSTOM_ROOT_SUBDIR);
    }
    if trimmed.chars().all(|c| c == '/') {
        return format!("/{CUSTOM_ROOT_SUBDIR}");
    }
    if path_eq(&normalized, default_root) {
        return default_root.to_string_lossy().into_owned();
    }
    let clean = trimmed.trim_end_matches(['\\', '/']);
    if clean
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|seg| seg.eq_ignore_ascii_case(CUSTOM_ROOT_SUBDIR))
    {
        return clean.to_owned();
    }
    let sep = if cfg!(target_os = "macos") || (clean.contains('/') && !clean.contains('\\')) {
        '/'
    } else {
        '\\'
    };
    format!("{clean}{sep}{CUSTOM_ROOT_SUBDIR}")
}

pub fn data_dir_dialog(
    s: Studio,
    status: Signal<DataRootStatus>,
    busy: Signal<bool>,
    close: impl Fn() + Copy + 'static,
) -> View {
    let t = theme();
    let initial = status.with_untracked(|st| st.configured_root.to_string_lossy().into_owned());
    let draft = signal(initial);
    let error = signal(String::new());
    let cancel_slot: std::sync::Arc<
        std::sync::Mutex<Option<std::sync::Arc<crate::cancellation::CancellationFlag>>>,
    > = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cancel_for_btn = cancel_slot.clone();
    let cancel_for_run = cancel_slot.clone();
    let sample_root = if cfg!(target_os = "macos") {
        "/Volumes/SSD"
    } else {
        r"D:\"
    };

    view()
        .child(
            view()
                .px(px(20.))
                .py(px(16.))
                .gap(px(14.))
                .child(
                    text(crate::i18n::t(&if crate::identity::IS_BETA {
                        format!(
                            "支持直接选择或输入路径（如 {sample_root}），将自动在该目录下创建独立的 {CUSTOM_ROOT_SUBDIR} 文件夹，与正式版数据完全隔离。"
                        )
                    } else {
                        format!(
                            "支持直接选择或输入路径（如 {sample_root}），将自动在该目录下创建独立的 {CUSTOM_ROOT_SUBDIR} 文件夹。"
                        )
                    }).into_owned())
                    .font_family(FONT)
                    .text_size(px(12.5))
                    .line_height(nsh_core::LineHeight::Multiple(1.55))
                    .text_color(rgb(t.muted)),
                )
                .child(
                    view()
                        .gap(px(8.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(line("目录路径", 12.5, t.muted).font_weight(FontWeight::MEDIUM))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(when(
                                            move || status.with(|st| st.is_custom),
                                            move || {
                                                action("恢复默认", move || {
                                                    if busy.get_untracked() {
                                                        return;
                                                    }
                                                    let def = status.with_untracked(|st| {
                                                        st.default_root.to_string_lossy().into_owned()
                                                    });
                                            draft.set(def);
                                            error.set(String::new());
                                        })
                                        .px(px(6.))
                                        .child(line("恢复默认", 12., t.subtle))
                                    },
                                ))
                                .child(
                                    secondary("浏览文件夹", move || {
                                        if s.preview || busy.get_untracked() {
                                            return;
                                        }
                                        error.set(String::new());
                                        s.spawn_app(async move {
                                            if let Ok(Some(paths)) =
                                                pick_paths(OpenDialog::folders()).await
                                                && let Some(picked) = paths.into_iter().next()
                                            {
                                                draft.try_set(
                                                    picked.to_string_lossy().into_owned(),
                                                );
                                            }
                                        });
                                    })
                                    .disabled(move || busy.get()),
                                ),
                        ),
                )
                .child(
                    editor(
                        "目标目录路径",
                        sample_root,
                        32.,
                        move || draft.get(),
                        move |v| {
                            draft.set(v.into());
                            error.set(String::new());
                        },
                    )
                    .font_family(MONO_FONT)
                    .text_size(px(12.)),
                ),
        )
        .child(
            view()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(blend(t.bg, t.accent, 24)))
                .bg(rgb(t.soft))
                .px(px(12.))
                .py(px(9.))
                .gap(px(4.))
                .child(line("实际将存放在：", 12., t.accent).font_weight(FontWeight::MEDIUM))
                .child(dynamic(move || {
                    let preview = status.with(|st| preview_target_root(&draft.get(), &st.default_root));
                    text(if preview.is_empty() { "—".into() } else { preview })
                        .font_family(MONO_FONT)
                        .text_size(px(12.))
                        .text_color(rgb(t.fg))
                })),
        )
                .child(when(
                    move || !error.with(String::is_empty),
                    move || {
                        text(move || crate::i18n::t(&error.get()).into_owned())
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.err))
                    },
                )),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(dynamic(move || {
                    if busy.get() {
                        let cancel_btn = cancel_for_btn.clone();
                        secondary("取消迁移", move || {
                            if let Ok(guard) = cancel_btn.lock()
                                && let Some(flag) = guard.as_ref()
                            {
                                flag.store(true, Ordering::Release);
                            }
                        })
                        .h(px(26.))
                    } else {
                        secondary("取消", move || {
                            if !busy.get_untracked() {
                                close();
                            }
                        })
                        .h(px(26.))
                    }
                }))
                .child(dynamic(move || {
                    let cancel_for_run = cancel_for_run.clone();
                    button(
                        if busy.get() {
                            "正在切换目录…"
                        } else {
                            "确定使用此目录"
                        },
                        true,
                        move || {
                        if busy.get_untracked() {
                            return;
                        }
                        if let Some(reason) = migration_blocker(s) {
                            error.set(reason.into());
                            return;
                        }
                        let raw = draft.get_untracked().trim().to_owned();
                        if raw.is_empty() {
                            error.set("请先选择或输入一个目录路径".into());
                            return;
                        }
                        if s.preview {
                            close();
                            return;
                        }
                        let st = status.get_untracked();
                        let preview = preview_target_root(&raw, &st.default_root);
                        if st.fallback_notice.is_none()
                            && path_eq(Path::new(&preview), &st.configured_root)
                        {
                            close();
                            return;
                        }
                        let cancel =
                            std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
                        if let Ok(mut guard) = cancel_for_run.lock() {
                            *guard = Some(cancel.clone());
                        }
                        let cancel_clear = cancel_for_run.clone();
                        s.migrating_data_root.try_set(true);
                        busy.set(true);
                        error.set(String::new());
                        let target = normalize_user_input_path(&raw);
                        let default_root = st.default_root;
                        let active_root = st.active_root;
                        s.spawn_app(async move {
                            s.pause_and_drain_mcp().await;
                            #[cfg(windows)]
                            let had_ime = s.ime.is_running();
                            #[cfg(windows)]
                            s.ime.stop_and_wait().await;
                            let cancel_run = cancel.clone();
                            let res = nsh_core::element::blocking(move || {
                                crate::engine::cloud::acp_shutdown_daemon_blocking();
                                migrate_test_data_root(
                                    &default_root,
                                    &active_root,
                                    &target,
                                    &cancel_run,
                                    |_, _| {},
                                )
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            if let Ok(mut guard) = cancel_clear.lock() {
                                *guard = None;
                            }
                            let switched = res.is_ok();
                            s.resume_mcp(switched);
                            s.migrating_data_root.try_set(false);
                            busy.try_set(false);
                            #[cfg(windows)]
                            if had_ime && !s.exiting.get() {
                                s.ime.start_daemon(s, None);
                            }
                            match res {
                                Ok(outcome) => {
                                    status.try_set(outcome.status);
                                    if let Some(v) = s.data_root_rev.try_get() {
                                        let _ = s.data_root_rev.try_set(v.wrapping_add(1));
                                    }
                                    let prefs_now = s.prefs.get_untracked();
                                    let _ = s.installed.try_set(engine::Models::detect(&prefs_now));
                                    s.plugins.rescan();
                                    s.downloads.refresh_extra();
                                    if !outcome.cleanup_warnings.is_empty() {
                                        s.message.try_set(format!(
                                            "数据目录已切换，但旧目录部分文件未能清理（{}），可稍后手动删除。",
                                            outcome.cleanup_warnings.join("、")
                                        ));
                                    }
                                    close();
                                }
                                Err(err) => {
                                    error.try_set(err);
                                }
                            }
                            s.finish_exit();
                        });
                    })
                    .disabled(move || {
                        busy.get()
                            || s.migrating_data_root.get()
                            || s.resetting.get()
                            || draft.with(|v| v.trim().is_empty())
                    })
                    .h(px(26.))
                })),
        )
}

pub fn data_root_section(s: Studio, show_heading: bool) -> View {
    let t = theme();
    let preview_root = PathBuf::from(format!(
        r"C:\Users\example\AppData\Local\{}",
        crate::identity::PRODUCT_ID
    ));
    let initial = if s.preview {
        DataRootStatus {
            active_root: preview_root.clone(),
            configured_root: preview_root.clone(),
            default_root: preview_root,
            is_custom: false,
            restart_required: false,
            fallback_notice: None,
        }
    } else if let (Some(default_root), Some(active_root)) =
        (default_data_dir(), effective_data_dir())
    {
        load_data_root_status(&default_root, &active_root)
    } else {
        DataRootStatus::default()
    };
    let status = signal(initial);
    let migrating = signal(false);
    let progress = signal((0usize, 0usize));
    let message = signal(String::new());
    let is_error = signal(false);
    let cancel_slot: std::sync::Arc<
        std::sync::Mutex<Option<std::sync::Arc<crate::cancellation::CancellationFlag>>>,
    > = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cancel_for_btn = cancel_slot.clone();

    if !s.preview {
        effect(move || {
            let _ = s.data_root_rev.get();
            if let (Some(default_root), Some(active_root)) =
                (default_data_dir(), effective_data_dir())
            {
                status.set(load_data_root_status(&default_root, &active_root));
            }
        });
    }

    let run_migrate_slot = cancel_slot.clone();
    let run_migrate = move |target: PathBuf| {
        if s.preview {
            return;
        }
        let Some(false) = migrating.try_get() else {
            return;
        };
        if let Some(reason) = migration_blocker(s) {
            is_error.try_set(true);
            message.try_set(reason.into());
            return;
        }
        let Some(st) = status.try_get() else {
            return;
        };
        if st.restart_required {
            return;
        }
        let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        if let Ok(mut guard) = run_migrate_slot.lock() {
            *guard = Some(cancel.clone());
        }
        let cancel_clear = run_migrate_slot.clone();
        s.migrating_data_root.try_set(true);
        migrating.try_set(true);
        progress.try_set((0, 0));
        message.try_set(String::new());
        is_error.try_set(false);
        let default_root = st.default_root.clone();
        let active_root = st.active_root.clone();
        s.spawn_app(async move {
            s.pause_and_drain_mcp().await;
            #[cfg(windows)]
            let had_ime = s.ime.is_running();
            #[cfg(windows)]
            s.ime.stop_and_wait().await;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let cancel_run = cancel.clone();
            let work = nsh_core::element::blocking(move || {
                crate::engine::cloud::acp_shutdown_daemon_blocking();
                migrate_test_data_root(
                    &default_root,
                    &active_root,
                    &target,
                    &cancel_run,
                    |c, tot| {
                        let _ = tx.send((c, tot));
                    },
                )
            });
            tokio::pin!(work);
            let res = loop {
                tokio::select! {
                    Some(p) = rx.recv() => { progress.try_set(p); }
                    done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
                }
            };
            while let Ok(p) = rx.try_recv() {
                progress.try_set(p);
            }
            if let Ok(mut guard) = cancel_clear.lock() {
                *guard = None;
            }
            let switched = res.is_ok();
            s.resume_mcp(switched);
            s.migrating_data_root.try_set(false);
            migrating.try_set(false);
            #[cfg(windows)]
            if had_ime && !s.exiting.get() {
                s.ime.start_daemon(s, None);
            }
            match res {
                Ok(outcome) => {
                    status.try_set(outcome.status);
                    if let Some(v) = s.data_root_rev.try_get() {
                        let _ = s.data_root_rev.try_set(v.wrapping_add(1));
                    }
                    let prefs_now = s.prefs.get_untracked();
                    let _ = s.installed.try_set(engine::Models::detect(&prefs_now));
                    s.plugins.rescan();
                    s.downloads.refresh_extra();
                    let mut note = if let Some(backup) = outcome.backup_dir {
                        let backup_name = backup.file_name().unwrap_or_default().to_string_lossy();
                        if crate::identity::IS_BETA {
                            format!(
                                "测试版数据目录已切换并立即生效；默认目录中原有的同名旧文件已安全备份至 {backup_name}"
                            )
                        } else {
                            format!(
                                "数据目录已切换并立即生效；默认目录中原有的同名旧文件已安全备份至 {backup_name}"
                            )
                        }
                    } else if crate::identity::IS_BETA {
                        "测试版数据目录已切换并立即生效。".into()
                    } else {
                        "数据目录已切换并立即生效。".into()
                    };
                    if !outcome.cleanup_warnings.is_empty() {
                        is_error.try_set(true);
                        note.push_str(&format!(
                            "（但旧目录部分文件未能清理：{}，可稍后手动删除）",
                            outcome.cleanup_warnings.join("、")
                        ));
                    } else {
                        is_error.try_set(false);
                    }
                    message.try_set(note);
                }
                Err(err) => {
                    is_error.try_set(true);
                    message.try_set(format!("迁移失败：{err}"));
                }
            }
            s.finish_exit();
        });
    };
    let run_migrate_pick = run_migrate.clone();
    let run_migrate_restore = run_migrate;

    view()
        .when(show_heading, |v| {
            v.child(group("数据目录").pt(px(22.)).pb(px(6.)))
        })
        .child(
            view()
                .child(
                    row(
                        "存储位置",
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                secondary("更改位置", move || {
                                    if s.preview || migrating.get_untracked() {
                                        return;
                                    }
                                    let run_pick = run_migrate_pick.clone();
                                    s.spawn_app(async move {
                                        if let Ok(Some(paths)) =
                                            pick_paths(OpenDialog::folders()).await
                                            && let Some(picked) = paths.into_iter().next()
                                        {
                                            run_pick(picked);
                                        }
                                    });
                                })
                                .disabled(move || {
                                    migrating.get()
                                        || s.migrating_data_root.get()
                                        || s.resetting.get()
                                        || status.with(|st| st.restart_required)
                                }),
                            )
                            .child(when(
                                move || status.with(|st| st.is_custom && !st.restart_required),
                                move || {
                                    let run_restore = run_migrate_restore.clone();
                                    secondary("恢复默认位置", move || {
                                        let def = status.with_untracked(|st| st.default_root.clone());
                                        run_restore(def);
                                    })
                                    .disabled(move || {
                                        migrating.get()
                                            || s.migrating_data_root.get()
                                            || s.resetting.get()
                                    })
                                },
                            )),
                    )
                    .tooltip(tip(if crate::identity::IS_BETA {
                        "测试版模型包、历史记录、插件包、提示音、录音、日志与 MCP 配置保存在独立文件夹中，与正式版完全隔离；本地偏好设置与加密凭据留在测试版默认私有目录。"
                    } else {
                        "模型包、历史记录、插件包、提示音、录音、日志与 MCP 配置保存在该文件夹中；本地偏好设置与加密凭据留在默认私有目录。"
                    })),
                )
                .child(dynamic(move || {
                    let st = status.get();
                    let path_text = st.configured_root.to_string_lossy().into_owned();
                    let msg = message.get();
                    let err = is_error.get();
                    let busy = migrating.get();
                    let (copied, total) = progress.get();
                    let cancel_btn = cancel_for_btn.clone();
                    view()
                        .gap(px(4.))
                        .when(!s.preview && !path_text.is_empty(), |v| {
                            v.child(
                                text(path_text)
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.5))
                                    .text_color(rgb(t.subtle)),
                            )
                        })
                        .when_some(st.fallback_notice.clone(), |v, notice| {
                            v.child(
                                line(notice, 12., t.warn)
                                    .line_height(nsh_core::LineHeight::Multiple(1.5)),
                            )
                        })
                        .when(st.restart_required, |v| {
                            v.child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .pt(px(2.))
                                    .child(
                                        line(
                                            "上一次更改尚未生效，重启后才会切换到该目录；在此之前无法再次更改位置。",
                                            12.,
                                            t.warn,
                                        )
                                        .flex_1(),
                                    )
                                    .child(button("立即重启", true, move || s.relaunch()).h(px(26.))),
                            )
                        })
                        .when(busy, |v| {
                            let ratio = if total > 0 {
                                (copied as f32 / total as f32).clamp(0.05, 1.0)
                            } else {
                                0.15
                            };
                            v.child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.))
                                    .py(px(4.))
                                    .child(
                                        view()
                                            .flex_1()
                                            .h(px(6.))
                                            .rounded_full()
                                            .bg(t.strong_bg())
                                            .child(
                                                view()
                                                    .h_full()
                                                    .w(relative(ratio))
                                                    .rounded_full()
                                                    .bg(rgb(t.accent)),
                                            ),
                                    )
                                    .child(line(
                                        if total > 0 {
                                            format!("{copied}/{total} 个文件")
                                        } else {
                                            "准备中…".into()
                                        },
                                        12.,
                                        t.subtle,
                                    ))
                                    .child(secondary("取消迁移", move || {
                                        if let Ok(guard) = cancel_btn.lock()
                                            && let Some(flag) = guard.as_ref()
                                        {
                                            flag.store(true, Ordering::Release);
                                        }
                                    })),
                            )
                        })
                        .when(!msg.is_empty(), |v| {
                            v.child(line(msg, 12., if err { t.err } else { t.subtle }))
                        })
                })),
        )
}

pub fn glass_section(s: Studio) -> View {
    let t = theme();
    view()
        .child(group("系统毛玻璃").pt(px(22.)).pb(px(6.)))
        .child(
            toggle(
                "全局系统毛玻璃",
                move || s.prefs.with(|p| p.orb.glass_enabled),
                move || s.prefs.update(|p| p.orb.glass_enabled = !p.orb.glass_enabled),
            )
            .tooltip(tip("开启后，主窗口与原生悬浮窗将应用系统级毛玻璃材质与边框强度参数。")),
        )
        .child(when(
            move || s.prefs.with(|p| p.orb.glass_enabled),
            move || {
                slide(
                    view()
                        .child(row("材质", line("简单材质系统", 13., t.muted)))
                        .child(panels::slider(
                            "底色强度",
                            (0, 40, 1),
                            8,
                            move || s.prefs.with(|p| p.orb.glass_tint),
                            move |v| s.prefs.update(|p| p.orb.glass_tint = v),
                            1,
                            |v| format!("{v}%"),
                        ))
                        .child(panels::slider(
                            "边框强度",
                            (0, 30, 1),
                            0,
                            move || s.prefs.with(|p| p.orb.glass_border),
                            move |v| s.prefs.update(|p| p.orb.glass_border = v),
                            1,
                            |v| format!("{v}%"),
                        )),
                    -4.,
                    true,
                    160.,
                )
            },
        ))
}

pub fn mcp_section(s: Studio) -> View {
    let t = theme();
    let initial = if s.preview {
        crate::mcp::McpStatus {
            enabled: false,
            binary_path: "sayit-mcp.exe".into(),
            binary_ready: true,
            data_dir: format!(r"C:\Users\example\AppData\Local\{}", crate::identity::PRODUCT_ID),
            config_json: String::new(),
            pending_proposal: None,
        }
    } else if let Some(dir) = crate::mcp::data_dir() {
        crate::mcp::build_status(&dir)
    } else {
        crate::mcp::McpStatus {
            enabled: false,
            binary_path: String::new(),
            binary_ready: false,
            data_dir: String::new(),
            config_json: String::new(),
            pending_proposal: None,
        }
    };
    let status = signal(initial);
    let toggling = signal(false);
    let root_restart_locked = signal(false);
    if !s.preview {
        effect(move || {
            let _ = s.mcp_ui_rev.get();
            let _ = s.data_root_rev.get();
            if let Some(dir) = crate::mcp::data_dir() {
                status.set(crate::mcp::build_status(&dir));
                let locked = default_data_dir()
                    .is_some_and(|def| load_data_root_status(&def, &dir).restart_required);
                root_restart_locked.set(locked);
            }
        });
    }

    view()
        .child(group("外部 AI 连接（MCP）").pt(px(22.)).pb(px(6.)))
        .child(
            row(
                "启用本地 MCP 服务",
                switch(
                    "启用本地 MCP 服务",
                    move || status.with(|st| st.enabled),
                    move || {
                        if toggling.get_untracked()
                            || root_restart_locked.get_untracked()
                            || s.migrating_data_root.get_untracked()
                            || s.resetting.get_untracked()
                            || is_data_root_op_active()
                        {
                            return;
                        }
                        let next = !status.with_untracked(|st| st.enabled);
                        if s.preview {
                            status.update(|st| st.enabled = next);
                            return;
                        }
                        let missing_dir_err = if crate::identity::IS_BETA {
                            "无法定位测试版数据目录"
                        } else {
                            "无法定位数据目录"
                        };
                        if effective_data_dir().is_none() {
                            s.message.set(missing_dir_err.into());
                            return;
                        }
                        toggling.set(true);
                        let snapshot_args = next.then(|| {
                            let records = s.history.snapshot_for_mcp();
                            let (history_enabled, save_history, persona) =
                                s.prefs.with_untracked(|p| {
                                    (
                                        p.history,
                                        p.save_history,
                                        crate::mcp::extract_persona_snapshot(p),
                                    )
                                });
                            (records, history_enabled, save_history, persona)
                        });
                        s.spawn_app(async move {
                            let res = nsh_core::element::blocking(move || {
                                let _write_guard = try_enter_data_write()?;
                                let dir = cached_effective_data_dir()
                                    .ok_or_else(|| missing_dir_err.to_owned())?;
                                if let Some((records, history_enabled, save_history, persona)) = snapshot_args {
                                    crate::mcp::enable_with_snapshots(&dir, &records, history_enabled, save_history, &persona)
                                } else {
                                    crate::mcp::disable(&dir)
                                }
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            toggling.try_set(false);
                            match res {
                                Ok(updated) => {
                                    status.try_set(updated);
                                    s.message.try_set(
                                        if next {
                                            "已开启外部 AI 连接（MCP）"
                                        } else {
                                            "已关闭外部 AI 连接（MCP）"
                                        }
                                        .into(),
                                    );
                                }
                                Err(err) => {
                                    if let Some(dir) = cached_effective_data_dir() {
                                        status.try_set(crate::mcp::build_status(&dir));
                                    }
                                    s.message.try_set(err);
                                }
                            }
                        });
                    },
                )
                .disabled(move || {
                    toggling.get()
                        || root_restart_locked.get()
                        || s.migrating_data_root.get()
                        || s.resetting.get()
                }),
            )
            .tooltip(tip(if crate::identity::IS_BETA {
                "在测试版隔离数据目录中写入 MCP 开关配置与客户端连接片段，供外部 AI 通过本地 stdio 提交「个性设定」提案，不访问正式版数据。"
            } else {
                "开启后在数据目录中写入 MCP 开关配置与客户端连接片段，供外部 AI 通过本地 stdio 读取听写记录并提交「个性设定」建议。"
            })),
        )
        .child(dynamic(move || {
            let st = status.get();
            if st.enabled && !st.binary_ready {
                line("尚未检测到 sayit-mcp 可执行文件，开发环境下运行 cargo build --bin sayit-mcp 后即可使用。", 12., t.warn)
                    .line_height(nsh_core::LineHeight::Multiple(1.5))
                    .into_element()
            } else if st.pending_proposal.is_some() {
                line(
                    "收到一条外部 AI 的个性设定建议，请打开「个性设定」或「词库」查看并应用。",
                    12.,
                    t.accent,
                )
                .into_element()
            } else {
                view().into_element()
            }
        }))
        .child(when(
            move || status.with(|st| st.enabled),
            move || {
                slide(
                    view()
                        .child(
                            row(
                                "客户端配置",
                                action("复制配置 JSON", move || {
                                    let json = status.with_untracked(|st| st.config_json.clone());
                                    if json.is_empty() {
                                        return;
                                    }
                                    s.spawn_app(async move {
                                        match set_clipboard_text(json).await {
                                            ClipboardWrite::Failed => {
                                                s.message.set("无法复制到系统剪贴板".into())
                                            }
                                            ClipboardWrite::Written | ClipboardWrite::Requested => {
                                                s.message.set("已复制 MCP 配置 JSON".into())
                                            }
                                        }
                                    });
                                })
                                .gap(px(5.))
                                .px(px(6.))
                                .child(glyph(
                                    "M8 8h10v12H8zM6 16H4V4h10v2",
                                    t.muted,
                                    13.,
                                ))
                                .child(line("复制配置 JSON", 12.5, t.fg)),
                            )
                            .tooltip(tip("复制到 Claude Desktop、Cursor、Antigravity 或 Claude Code 的 mcpServers 配置中即可连接。")),
                        )
                        .child(
                            row(
                                "一键分析提示词",
                                action("复制提示词", move || {
                                    let localized = crate::i18n::t(crate::mcp::ANALYSIS_PROMPT).into_owned();
                                    s.spawn_app(async move {
                                        match set_clipboard_text(localized).await {
                                            ClipboardWrite::Failed => {
                                                s.message.set("无法复制到系统剪贴板".into())
                                            }
                                            ClipboardWrite::Written | ClipboardWrite::Requested => {
                                                s.message.set(
                                                    "已复制分析提示词，粘贴给外部 AI 即可生成个性设定建议"
                                                        .into(),
                                                )
                                            }
                                        }
                                    });
                                })
                                .gap(px(5.))
                                .px(px(6.))
                                .child(glyph(icon_path(Page::Assistant), t.muted, 13.))
                                .child(line("复制提示词", 12.5, t.fg)),
                            )
                            .tooltip(tip("连上后把这段提示词发给外部 AI，它会自动分析你的历史听写并生成个性设定建议。")),
                        ),
                    -4.,
                    true,
                    160.,
                )
            },
        ))
}

fn is_effective_beta_channel(channel: &str, version: &str) -> bool {
    let ch = channel.trim();
    let is_prerelease = crate::identity::is_prerelease_version(version);
    ch == "beta" || ((ch == "auto" || ch.is_empty()) && is_prerelease)
}

fn apply_channel_change(
    updater: &mut crate::application::UpdaterPrefs,
    current_version: &str,
    target_beta: bool,
) -> bool {
    let next = if target_beta { "beta" } else { "stable" };
    let was_beta = is_effective_beta_channel(&updater.channel, current_version);
    if was_beta == target_beta {
        if updater.channel != next {
            updater.channel = next.into();
        }
        return false;
    }
    updater.channel = next.into();
    updater.ignored_app_version.clear();
    updater.dismissed_update_signature.clear();
    true
}

pub fn update_section(s: Studio, show_heading: bool) -> View {
    let t = theme();
    let version = app_version();
    let base_ver = parity_base_version();
    let check_now = move || check_updates_now(s, true);

    view()
        .when(show_heading, |v| {
            v.child(group("软件更新").pt(px(22.)).pb(px(6.)))
        })
        .child(dynamic(move || {
            let snap = s.update_check.get();
            let installed = s.installed.get();
            let (model_updates, plugin_updates, app_available) = s.prefs.with(|p| {
                let m = s.downloads.visible_update_count(p, installed);
                let pl = s.plugins.update_count(p);
                let app = snap
                    .available
                    .clone()
                    .filter(|rel| {
                        p.updater.ignored_app_version != rel.version
                            || snap.downloading
                            || snap.ready_path.is_some()
                    });
                (m, pl, app)
            });
            let extra_count = model_updates + plugin_updates;
            let extra_text = {
                let mut parts = Vec::new();
                if model_updates > 0 {
                    parts.push(format!("{model_updates} 个本地模型"));
                }
                if plugin_updates > 0 {
                    parts.push(format!("{plugin_updates} 个官方插件"));
                }
                parts.join("、")
            };
            view()
                .child(row(
                    "当前版本",
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(line(format!("v{version}"), 13., t.muted))
                        .when(crate::identity::is_prerelease_version(version), |v| {
                            v.child(
                                view()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(t.surface_bg())
                                    .px(px(6.))
                                    .py(px(1.))
                                    .child(line("测试版", 11., t.muted)),
                            )
                        })
                        .child(if let Some(rel) = app_available.clone() {
                            let label = if snap.ready_path.is_some() {
                                format!("安装 v{}", rel.version)
                            } else if snap.downloading {
                                "查看下载进度".into()
                            } else {
                                format!("更新 v{}", rel.version)
                            };
                            button(&label, true, move || {
                                s.modal.set(Some(UPDATE_DIALOG));
                            })
                        } else if extra_count > 0 {
                            button(&format!("查看 {extra_count} 项更新"), true, move || {
                                s.modal.set(Some(UPDATE_DIALOG));
                            })
                        } else {
                            secondary(
                                if snap.checking {
                                    "检查中…"
                                } else {
                                    "检查更新"
                                },
                                check_now,
                            )
                            .disabled(snap.checking)
                        })
                        .when(snap.downloading, |v| {
                            v.child(secondary("取消下载", move || cancel_update_download(s)))
                        })
                        .when(!UPDATER_INSTALL_SUPPORTED, |v| {
                            v.child(secondary("发布页", move || {
                                s.spawn_app(async move {
                                    if !nsh_core::element::open_url(RELEASES_PAGE).await {
                                        s.message.set("无法打开发布页面".into());
                                    }
                                });
                            }))
                        }),
                ))
                .when(snap.downloading, |v| {
                    let ratio = if snap.total_bytes > 0 {
                        (snap.downloaded_bytes as f32 / snap.total_bytes as f32).clamp(0.03, 1.0)
                    } else {
                        0.12
                    };
                    v.child(
                        view()
                            .h(px(4.))
                            .my(px(4.))
                            .rounded_full()
                            .bg(t.strong_bg())
                            .child(
                                view()
                                    .h_full()
                                    .w(relative(ratio))
                                    .rounded_full()
                                    .bg(rgb(t.accent)),
                            ),
                    )
                })
                .when(!snap.error.is_empty(), |v| {
                    v.child(line(snap.error.clone(), 12., t.err))
                })
                .when(
                    snap.error.is_empty() && extra_count > 0 && app_available.is_none(),
                    |v| {
                        v.child(line(
                            format!("发现 {extra_text} 可更新，点击「查看更新」前往升级"),
                            12.,
                            t.accent,
                        ))
                    },
                )
                .when(
                    snap.error.is_empty()
                        && snap.checked
                        && app_available.is_none()
                        && extra_count == 0,
                    |v| v.child(line("全部已是最新版本", 12., t.subtle)),
                )
                .when(!UPDATER_INSTALL_SUPPORTED, |v| {
                    v.child(
                        raw_line(
                            format!(
                                "{} v{base_ver} · {}",
                                crate::i18n::t("对齐正式版"),
                                crate::i18n::t(NSH_UPDATER_DISABLED_REASON),
                            ),
                            11.5,
                            t.warn,
                        )
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                    )
                })
                .when_some(
                    (UPDATER_INSTALL_SUPPORTED && snap.error.is_empty())
                        .then_some(app_available)
                        .flatten(),
                    |v, rel| {
                        let hint = if snap.ready_path.is_some() {
                            if cfg!(target_os = "macos") && snap.installer_opened {
                                "已打开安装包，请将「说吧!」拖入「应用程序」替换后重启".into()
                            } else if cfg!(target_os = "macos") {
                                format!("新版本 v{} 安装包已校验就绪，点击打开安装包", rel.version)
                            } else {
                                format!("新版本 v{} 安装包已校验就绪，点击立即安装", rel.version)
                            }
                        } else if snap.downloading && snap.total_bytes > 0 {
                            let pct = (snap.downloaded_bytes * 100 / snap.total_bytes).min(100);
                            format!("正在下载 v{}（{pct}%）", rel.version)
                        } else {
                            format!("发现新版本 v{}，点击查看更新说明并下载", rel.version)
                        };
                        v.child(line(hint, 12., t.accent))
                    },
                )
        }))
        .child(
            row(
                "更新通道",
                segments(
                    &["正式版", "测试版"],
                    move || {
                        if !UPDATER_INSTALL_SUPPORTED {
                            1
                        } else {
                            s.prefs.with(|p| {
                                usize::from(is_effective_beta_channel(&p.updater.channel, version))
                            })
                        }
                    },
                    move |i| {
                        if !UPDATER_INSTALL_SUPPORTED
                            || s.update_check.with_untracked(|u| {
                                u.checking
                                    || u.downloading
                                    || u.installing
                                    || u.rollback.downloading
                                    || u.rollback.launching
                            })
                        {
                            return;
                        }
                        let target_beta = i == 1;
                        let mut switched = false;
                        s.prefs.update(|p| {
                            switched = apply_channel_change(&mut p.updater, version, target_beta);
                        });
                        if !switched {
                            return;
                        }
                        s.update_gen.with(|g| *g = g.wrapping_add(1));
                        s.update_check.set(UpdateSnapshot::default());
                        check_updates_now(s, false);
                    },
                )
                .w(px(140.))
                .disabled(move || {
                    !UPDATER_INSTALL_SUPPORTED
                        || s.update_check.with(|u| {
                            u.checking
                                || u.downloading
                                || u.installing
                                || u.rollback.downloading
                                || u.rollback.launching
                        })
                }),
            )
            .tooltip(tip(if UPDATER_INSTALL_SUPPORTED {
                    "选择正式版或测试版更新通道，安装包在下载与安装前均会完成签名与 SHA-256 校验。"
                } else {
                    "原生测试版当前锁定测试通道（软件本体独立通道筹备中，绝不会误拉或覆盖正式版）。"
                })),
        )
        .child(
            row(
                "自动检查更新",
                switch(
                    "自动检查更新",
                    move || s.prefs.with(|p| p.updater.auto_check),
                    move || {
                        s.prefs
                            .update(|p| p.updater.auto_check = !p.updater.auto_check);
                    },
                ),
            )
            .tooltip(tip("启动后自动检查本地模型、官方插件及可用更新。")),
        )
        .child(crate::about::rollback_legacy_row(s))
}

pub fn current_update_signature(s: Studio) -> String {
    let snap = s.update_check.get_untracked();
    let installed = s.installed.get_untracked();
    s.prefs.with_untracked(|p| {
        let app_rel = snap.available.as_ref().filter(|r| {
            p.updater.ignored_app_version != r.version
                || snap.downloading
                || snap.ready_path.is_some()
        });
        let models = s.downloads.visible_updates(p, installed);
        let extras = s.downloads.visible_extra_updates(p);
        let plugins = s.plugins.available_updates(p);
        let mut parts = Vec::new();
        if let Some(rel) = app_rel {
            parts.push(format!("app:{}", rel.version));
        }
        for (pack, upd) in &models {
            parts.push(format!("m:{}:{}", pack.manifest().id, upd.version));
        }
        for (_, upd) in &extras {
            parts.push(format!("m:{}:{}", upd.id, upd.version));
        }
        for (_, next) in &plugins {
            parts.push(format!("p:{}:{}", next.id, next.version));
        }
        parts.join("|")
    })
}

pub fn dismiss_current_update_signature(s: Studio) {
    let sig = current_update_signature(s);
    if !sig.is_empty()
        && s.prefs
            .with_untracked(|p| p.updater.dismissed_update_signature != sig)
    {
        s.prefs
            .update(|p| p.updater.dismissed_update_signature = sig);
    }
}

pub fn update_dialog_title(s: Studio) -> String {
    let snap = s.update_check.get();
    let installed = s.installed.get();
    let (app_ver, has_models, has_plugins) = s.prefs.with(|p| {
        let rel = snap
            .available
            .as_ref()
            .filter(|r| {
                p.updater.ignored_app_version != r.version
                    || snap.downloading
                    || snap.ready_path.is_some()
            })
            .map(|r| r.version.clone());
        let models = s.downloads.visible_update_count(p, installed) > 0;
        let plugins = s.plugins.update_count(p) > 0;
        (rel, models, plugins)
    });
    if let Some(ver) = app_ver {
        let v = if ver.starts_with('v') || ver.starts_with('V') {
            ver
        } else {
            format!("v{ver}")
        };
        format!("发现新版本 {v}")
    } else if has_models && !has_plugins {
        "本地模型更新".into()
    } else if has_plugins && !has_models {
        "官方插件更新".into()
    } else if has_models || has_plugins {
        "发现可用更新".into()
    } else {
        "检查更新".into()
    }
}

fn close_update_dialog_if_empty(s: Studio) {
    let snap = s.update_check.get_untracked();
    let installed = s.installed.get_untracked();
    let has_any = s.prefs.with_untracked(|p| {
        let has_app = snap.available.as_ref().is_some_and(|r| {
            p.updater.ignored_app_version != r.version
                || snap.downloading
                || snap.ready_path.is_some()
        });
        let has_models = !s.downloads.visible_updates(p, installed).is_empty()
            || !s.downloads.visible_extra_updates(p).is_empty();
        let has_plugins = !s.plugins.available_updates(p).is_empty();
        has_app || has_models || has_plugins
    });
    if !has_any && s.modal.get_untracked() == Some(UPDATE_DIALOG) {
        s.modal.set(None);
    } else {
        // 忽略部分条目后弹窗仍保留时，同步将剩余更新组合签名标为已阅，防止关窗后浮卡立刻再弹。
        dismiss_current_update_signature(s);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ReleaseNoteBlock {
    Heading { level: u8, text: String },
    Bullet { indent: usize, text: String },
    Paragraph(String),
    Blank,
}

fn strip_inline_markdown(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(rel_end) = raw[i + 1..].find('`')
        {
            out.push_str(&raw[i + 1..i + 1 + rel_end]);
            i += rel_end + 2;
            continue;
        }
        if raw[i..].starts_with("**")
            && let Some(rel_end) = raw[i + 2..].find("**")
            && rel_end > 0
        {
            let inner = &raw[i + 2..i + 2 + rel_end];
            out.push_str(&strip_inline_markdown(inner));
            i += rel_end + 4;
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_release_notes(body: &str) -> Vec<ReleaseNoteBlock> {
    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut blocks = Vec::new();
    for line in normalized.lines() {
        let trimmed_end = line.trim_end();
        let trimmed = trimmed_end.trim();
        if trimmed.is_empty() {
            if !blocks.is_empty() && !matches!(blocks.last(), Some(ReleaseNoteBlock::Blank)) {
                blocks.push(ReleaseNoteBlock::Blank);
            }
            continue;
        }
        let heading = [
            ("#### ", 4u8),
            ("### ", 3u8),
            ("## ", 2u8),
            ("# ", 1u8),
        ]
        .into_iter()
        .find_map(|(prefix, level)| {
            trimmed.strip_prefix(prefix).map(|rest| (level, rest.trim()))
        });
        if let Some((level, rest)) = heading {
            let text = strip_inline_markdown(rest);
            if !text.is_empty() {
                blocks.push(ReleaseNoteBlock::Heading { level, text });
            }
            continue;
        }
        let leading_spaces: usize = trimmed_end
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .map(|c| if c == '\t' { 2 } else { 1 })
            .sum();
        let after_indent = trimmed_end.trim_start();
        if let Some(rest) = after_indent
            .strip_prefix("- ")
            .or_else(|| after_indent.strip_prefix("* "))
        {
            let text = strip_inline_markdown(rest.trim());
            if !text.is_empty() {
                blocks.push(ReleaseNoteBlock::Bullet {
                    indent: (leading_spaces / 2).min(2),
                    text,
                });
            }
            continue;
        }
        let text = strip_inline_markdown(trimmed);
        if !text.is_empty() {
            blocks.push(ReleaseNoteBlock::Paragraph(text));
        }
    }
    while matches!(blocks.last(), Some(ReleaseNoteBlock::Blank)) {
        blocks.pop();
    }
    blocks
}

fn render_release_notes(body: &str, t: Theme) -> View {
    let blocks = parse_release_notes(body);
    if blocks.is_empty() {
        return view().child(
            text(crate::i18n::t("暂无文字更新说明，可前往发布页查看完整变更。").into_owned())
                .font_family(FONT)
                .text_size(px(13.))
                .line_height(nsh_core::LineHeight::Multiple(1.6))
                .text_color(rgb(t.muted)),
        );
    }
    let mut container = view().gap(px(5.));
    let mut prev_blank = false;
    for (idx, block) in blocks.into_iter().enumerate() {
        match block {
            ReleaseNoteBlock::Heading { level, text: title } => {
                let size = if level <= 2 { 13.5 } else { 13. };
                let top_pad = if idx > 0 && !prev_blank { 6. } else { 0. };
                container = container.child(
                    view().when(top_pad > 0., |v| v.pt(px(top_pad))).child(
                        text(title)
                            .font_family(FONT)
                            .text_size(px(size))
                            .line_height(nsh_core::LineHeight::Multiple(1.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.fg)),
                    ),
                );
                prev_blank = false;
            }
            ReleaseNoteBlock::Bullet { indent, text: item } => {
                let dot_col_w = 10. + (indent as f32) * 14.;
                container = container.child(
                    view()
                        .flex_row()
                        .items_start()
                        .gap(px(6.))
                        .child(
                            view()
                                .w(px(dot_col_w))
                                .flex_none()
                                .items_end()
                                .pt(px(8.5))
                                .child(
                                    view()
                                        .w(px(4.))
                                        .h(px(4.))
                                        .rounded_full()
                                        .bg(rgb(t.subtle)),
                                ),
                        )
                        .child(
                            text(item)
                                .font_family(FONT)
                                .text_size(px(13.))
                                .line_height(nsh_core::LineHeight::Multiple(1.6))
                                .text_color(rgb(t.muted))
                                .flex_1()
                                .min_w(px(0.)),
                        ),
                );
                prev_blank = false;
            }
            ReleaseNoteBlock::Paragraph(para) => {
                container = container.child(
                    text(para)
                        .font_family(FONT)
                        .text_size(px(13.))
                        .line_height(nsh_core::LineHeight::Multiple(1.6))
                        .text_color(rgb(t.muted)),
                );
                prev_blank = false;
            }
            ReleaseNoteBlock::Blank => {
                container = container.child(view().h(px(4.)));
                prev_blank = true;
            }
        }
    }
    container
}

pub fn update_dialog(s: Studio) -> View {
    let t = theme();
    let version = app_version();
    let close = move || s.modal.set(None);
    effect(move || {
        let _ = s.update_check.get();
        let _ = s.installed.get();
        let _ = s.downloads.extra_installed.get();
        dismiss_current_update_signature(s);
    });
    let scrollable_body = scroll_fade(
        s.preview,
        view().px(px(20.)).py(px(20.)).child(dynamic(move || {
            let snap = s.update_check.get();
            let installed = s.installed.get();
            let _ = s.downloads.partial_rev.get();
            let (app_rel, model_updates, extra_model_updates, plugin_updates) = s.prefs.with(|p| {
                let rel = snap.available.clone().filter(|r| {
                    p.updater.ignored_app_version != r.version
                        || snap.downloading
                        || snap.ready_path.is_some()
                });
                let models = s.downloads.visible_updates(p, installed);
                let extra_models = s.downloads.visible_extra_updates(p);
                let plugins = s.plugins.available_updates(p);
                (rel, models, extra_models, plugins)
            });
            let show_app = app_rel.is_some();
            let show_models = !model_updates.is_empty() || !extra_model_updates.is_empty();
            let show_plugins = !plugin_updates.is_empty();
            let has_secondary = show_models || show_plugins;

        let mut body = view().gap(px(16.));
        if !show_app && !show_models && !show_plugins {
            let mut empty = view()
                .py(px(18.))
                .items_center()
                .gap(px(4.));
            if !snap.error.is_empty() {
                empty = empty
                    .child(line(snap.error.clone(), 13., t.err))
                    .child(line(format!("当前版本 v{version}"), 12., t.subtle));
            } else {
                empty = empty
                    .child(line("全部已是最新版本", 14., t.fg).font_weight(FontWeight::MEDIUM))
                    .child(line(format!("当前版本 v{version}"), 12., t.subtle));
            }
            body = body.child(empty);
        }

        if let Some(rel) = app_rel.clone() {
            let url = rel.html_url.clone();
            let ver_ignore = rel.version.clone();
            let has_package = snap.wire_available.is_some();
            let size_text = snap
                .wire_available
                .as_ref()
                .filter(|w| w.size_bytes > 0)
                .map(|w| crate::model_list::bytes(w.size_bytes));
            let source_label = snap.source.as_deref().map(|src| match src {
                "cnb" => "CNB 镜像",
                "github" => "GitHub",
                other => other,
            });
            let mut app_sec = view().gap(px(10.));
            if has_secondary {
                app_sec = app_sec.child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    line("软件本体", 12.5, t.fg)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .when(rel.prerelease, |v| {
                                    v.child(
                                        view()
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(rgb(t.line))
                                            .bg(t.surface_bg())
                                            .px(px(6.))
                                            .py(px(1.))
                                            .child(line("测试版", 11., t.muted)),
                                    )
                                }),
                        )
                        .child(line(
                            format!("v{version} → v{}", rel.version),
                            12.,
                            t.subtle,
                        )),
                );
            }
            app_sec = app_sec
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .when(!has_secondary, |v| {
                            v.child(
                                line(format!("当前 v{version} → v{}", rel.version), 13.5, t.fg)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .when(rel.prerelease, |v| {
                                v.child(
                                    view()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(rgb(t.line))
                                        .bg(t.surface_bg())
                                        .px(px(6.))
                                        .py(px(1.))
                                        .child(line("测试版", 11., t.muted)),
                                )
                            })
                        })
                        .when(!rel.published_at.is_empty(), |v| {
                            v.child(line(format!("发布于 {}", rel.published_at), 12., t.subtle))
                        })
                        .when_some(size_text, |v, sz| v.child(line(sz, 12., t.subtle)))
                        .when_some(source_label, |v, src| {
                            v.child(line(format!("源：{src}"), 12., t.faint))
                        }),
                )
                .child(render_release_notes(&rel.body, t));

            if snap.downloading {
                let ratio = if snap.total_bytes > 0 {
                    (snap.downloaded_bytes as f32 / snap.total_bytes as f32).clamp(0.03, 1.0)
                } else {
                    0.12
                };
                let status_text = if snap.total_bytes > 0 {
                    let pct = (snap.downloaded_bytes * 100 / snap.total_bytes).min(100);
                    format!(
                        "正在下载并校验安装包… {} / {}（{pct}%）",
                        crate::model_list::bytes(snap.downloaded_bytes),
                        crate::model_list::bytes(snap.total_bytes)
                    )
                } else {
                    "正在连接下载镜像…".into()
                };
                app_sec = app_sec.child(
                    view()
                        .gap(px(6.))
                        .child(line(status_text, 12., t.muted))
                        .child(
                            view()
                                .h(px(6.))
                                .rounded_full()
                                .bg(t.strong_bg())
                                .child(
                                    view()
                                        .h_full()
                                        .w(relative(ratio))
                                        .rounded_full()
                                        .bg(rgb(t.accent)),
                                ),
                        ),
                );
            } else if snap.ready_path.is_some() {
                app_sec = app_sec.child(
                    line(
                        if !UPDATER_INSTALL_SUPPORTED {
                            NSH_UPDATER_DISABLED_REASON
                        } else if cfg!(target_os = "macos") && snap.installer_opened {
                            "已打开安装包，请将「说吧!」拖入「应用程序」替换后重启"
                        } else if cfg!(target_os = "macos") {
                            "安装包已完成 SHA-256 完整性校验，点击「打开安装包」挂载磁盘映像。"
                        } else {
                            "安装包已完成 SHA-256 完整性校验，点击「立即安装」启动安装程序。"
                        },
                        12.,
                        if !UPDATER_INSTALL_SUPPORTED {
                            if dark() { 0xf59e0b } else { 0xb45309 }
                        } else if dark() {
                            t.success
                        } else {
                            0x047857
                        },
                    )
                    .line_height(nsh_core::LineHeight::Multiple(1.5)),
                );
            }
            if !snap.downloading && !snap.error.is_empty() {
                app_sec = app_sec.child(
                    line(snap.error.clone(), 12., t.err)
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                );
            }

            let left_links = view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .when(!snap.downloading && snap.ready_path.is_none(), |v| {
                    v.child(secondary("忽略此版本", move || {
                        let ver = ver_ignore.clone();
                        s.prefs.update(|p| p.updater.ignored_app_version = ver);
                        close_update_dialog_if_empty(s);
                    }))
                })
                .when_some(
                    snap.ready_path
                        .as_ref()
                        .and_then(|p| p.parent().map(Path::to_path_buf)),
                    |v, folder| {
                        v.child(secondary("打开目录", move || {
                            let target = folder.clone();
                            s.spawn_app(async move {
                                let _ = nsh_core::element::open_path(target).await;
                            });
                        }))
                    },
                )
                .child(secondary("网页下载", move || {
                    let link = url.clone();
                    s.spawn_app(async move {
                        if !nsh_core::element::open_url(&link).await {
                            s.message.set("无法打开发布页面".into());
                        }
                    });
                }));
            let right_btns = view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .when(snap.downloading, |v| {
                    v.child(secondary("取消下载", move || cancel_update_download(s)))
                })
                .when(
                    !snap.downloading && snap.ready_path.is_some() && UPDATER_INSTALL_SUPPORTED,
                    |v| {
                        let primary_label = if cfg!(target_os = "macos") {
                            if snap.installing {
                                "正在打开…"
                            } else {
                                "打开安装包"
                            }
                        } else if snap.installing {
                            "正在启动…"
                        } else {
                            "立即安装"
                        };
                        v.when(cfg!(target_os = "macos") && snap.installer_opened, |v| {
                            v.child(secondary("退出以方便替换", move || s.quit()))
                        })
                        .child(
                            button(primary_label, true, move || install_downloaded_update(s))
                                .disabled(snap.installing),
                        )
                    },
                )
                .when(
                    !snap.downloading
                        && snap.ready_path.is_none()
                        && UPDATER_INSTALL_SUPPORTED
                        && has_package,
                    |v| {
                        v.child(button("下载更新", true, move || {
                            start_update_download(s)
                        }))
                    },
                );
            body = body.child(
                app_sec.child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .pt(px(2.))
                        .child(left_links)
                        .child(right_btns),
                ),
            );
        }

        if show_models {
            let all_models = model_updates.clone();
            let all_extra = extra_model_updates.clone();
            let total_model_updates = all_models.len() + all_extra.len();
            let mut sec = view()
                .gap(px(10.))
                .when(show_app, |v| {
                    v.pt(px(14.)).border_t_1().border_color(rgb(t.line))
                })
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    line("本地模型", 12.5, t.fg)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(line("独立下载与校验，无需重启", 12., t.subtle)),
                        )
                        .when(total_model_updates > 1, |v| {
                            v.child(
                                action("全部更新", move || {
                                    for (pack, upd) in &all_models {
                                        s.downloads.update_pack(*pack, upd.clone());
                                    }
                                    for (_, upd) in &all_extra {
                                        s.downloads.download_extra_catalog(
                                            upd.id.clone(),
                                            upd.version.clone(),
                                        );
                                    }
                                })
                                .child(line("全部更新", 12., t.accent)),
                            )
                        }),
                );
            for (pack, upd) in model_updates {
                let cur_ver = s.prefs.with(|p| pack.manifest_for(p).version);
                let name = pack.manifest().name.clone();
                let next_ver = upd.version.clone();
                let upd_id = upd.id.clone();
                let size_bytes = upd.size_bytes;
                let notes = upd.notes.clone();
                let prog = s.downloads.progress_for(pack);
                let is_queued = s.downloads.queued.with(|q| q.contains(&pack));
                let row_err = s.downloads.error_for(pack);
                let upd_for_btn = upd.clone();
                let mut item_view = view()
                    .gap(px(6.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(3.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                line(name, 13., t.fg)
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(line(
                                                format!("v{cur_ver} → v{next_ver}"),
                                                12.,
                                                t.accent,
                                            ))
                                            .when(size_bytes > 0, |v| {
                                                v.child(line(
                                                    crate::model_list::bytes(size_bytes),
                                                    12.,
                                                    t.subtle,
                                                ))
                                            }),
                                    )
                                    .when(!notes.is_empty(), |v| {
                                        v.child(line(notes, 12., t.muted))
                                    }),
                            )
                            .child(if let Some(p) = prog {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        secondary("暂停", move || s.downloads.pause_pack(pack))
                                            .disabled(p.command != crate::packs::Command::Run),
                                    )
                                    .child(
                                        secondary("取消", move || s.downloads.cancel_pack(pack))
                                            .disabled(p.command != crate::packs::Command::Run),
                                    )
                            } else if is_queued {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(line("排队中", 12., t.muted))
                                    .child(secondary("取消", move || {
                                        s.downloads.cancel_queued(pack)
                                    }))
                            } else if pack.partial_bytes_for_version(&next_ver) > 0 {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(secondary("取消", move || s.downloads.cancel_pack(pack)))
                                    .child(button("继续下载", true, move || {
                                        s.downloads.update_pack(pack, upd_for_btn.clone())
                                    }))
                            } else {
                                let id_ign = upd_id.clone();
                                let ver_ign = next_ver.clone();
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(secondary("忽略", move || {
                                        let id = id_ign.clone();
                                        let v = ver_ign.clone();
                                        s.prefs.update(|p| {
                                            p.ignored_model_updates.insert(id, v);
                                        });
                                        close_update_dialog_if_empty(s);
                                    }))
                                    .child(button("更新", true, move || {
                                        s.downloads.update_pack(pack, upd_for_btn.clone())
                                    }))
                            }),
                    );
                if let Some(p) = prog {
                    let denom = size_bytes.max(pack.size()).max(1);
                    let ratio = (p.bytes as f32 / denom as f32).clamp(0.02, 1.0);
                    item_view = item_view
                        .child(
                            view()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(t.well))
                                .child(
                                    view()
                                        .h_full()
                                        .w(relative(ratio))
                                        .rounded_full()
                                        .bg(rgb(t.accent)),
                                ),
                        )
                        .child(
                            text(format!(
                                "{} / {} ({:.0}%)",
                                crate::model_list::bytes(p.bytes),
                                crate::model_list::bytes(denom),
                                (100. * p.bytes as f64 / denom as f64).clamp(0., 100.)
                            ))
                            .font_family(MONO_FONT)
                            .text_size(px(11.5))
                            .text_color(rgb(t.muted)),
                        );
                } else {
                    let partial = pack.partial_bytes_for_version(&next_ver);
                    if partial > 0 {
                        let denom = size_bytes.max(pack.size());
                        let paused_txt = if denom > 0 {
                            format!(
                                "{} {} / {}",
                                crate::i18n::t("已暂停"),
                                crate::model_list::bytes(partial),
                                crate::model_list::bytes(denom)
                            )
                        } else {
                            format!(
                                "{} {}",
                                crate::i18n::t("已暂停"),
                                crate::model_list::bytes(partial)
                            )
                        };
                        item_view = item_view.child(raw_line(paused_txt, 11.5, t.muted));
                    }
                }
                if let Some(err) = row_err {
                    item_view = item_view.child(line(err, 12., t.err));
                }
                sec = sec.child(item_view);
            }
            for (cur_ver, upd) in extra_model_updates {
                let eid = upd.id.clone();
                let next_ver = upd.version.clone();
                let size_bytes = upd.size_bytes;
                let notes = upd.notes.clone();
                let prog = s.downloads.extra_progress.with(|m| m.get(&eid).copied());
                let row_err = s.downloads.extra_errors.with(|m| m.get(&eid).cloned());
                let eid_p = eid.clone();
                let eid_c = eid.clone();
                let eid_ign = eid.clone();
                let ver_ign = next_ver.clone();
                let eid_dl = eid.clone();
                let ver_dl = next_ver.clone();
                let mut item_view = view()
                    .gap(px(6.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(3.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                line(upd.name.clone(), 13., t.fg)
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(line(
                                                format!("v{cur_ver} → v{next_ver}"),
                                                12.,
                                                t.accent,
                                            ))
                                            .when(size_bytes > 0, |v| {
                                                v.child(line(
                                                    crate::model_list::bytes(size_bytes),
                                                    12.,
                                                    t.subtle,
                                                ))
                                            }),
                                    )
                                    .when(!notes.is_empty(), |v| {
                                        v.child(line(notes, 12., t.muted))
                                    }),
                            )
                            .child(if prog.is_some() {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(secondary("暂停", move || {
                                        s.downloads.pause_extra(&eid_p)
                                    }))
                                    .child(secondary("取消", move || {
                                        s.downloads.cancel_extra(&eid_c)
                                    }))
                            } else if s.downloads.extra_partial_bytes(&eid) > 0 {
                                let eid_cancel = eid.clone();
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(secondary("取消", move || {
                                        s.downloads.cancel_extra(&eid_cancel)
                                    }))
                                    .child(button("继续下载", true, move || {
                                        s.downloads
                                            .download_extra_catalog(eid_dl.clone(), ver_dl.clone())
                                    }))
                            } else {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(secondary("忽略", move || {
                                        let id = eid_ign.clone();
                                        let v = ver_ign.clone();
                                        s.prefs.update(|p| {
                                            p.ignored_model_updates.insert(id, v);
                                        });
                                        close_update_dialog_if_empty(s);
                                    }))
                                    .child(button("更新", true, move || {
                                        s.downloads
                                            .download_extra_catalog(eid_dl.clone(), ver_dl.clone())
                                    }))
                            }),
                    );
                if let Some((done, total)) = prog {
                    let denom = total.max(size_bytes).max(1);
                    let ratio = (done as f32 / denom as f32).clamp(0.02, 1.0);
                    item_view = item_view
                        .child(
                            view()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(t.well))
                                .child(
                                    view()
                                        .h_full()
                                        .w(relative(ratio))
                                        .rounded_full()
                                        .bg(rgb(t.accent)),
                                ),
                        )
                        .child(
                            text(format!(
                                "{} / {} ({:.0}%)",
                                crate::model_list::bytes(done),
                                crate::model_list::bytes(denom),
                                (100. * done as f64 / denom as f64).clamp(0., 100.)
                            ))
                            .font_family(MONO_FONT)
                            .text_size(px(11.5))
                            .text_color(rgb(t.muted)),
                        );
                } else {
                    let partial = s.downloads.extra_partial_bytes(&eid);
                    if partial > 0 {
                        let paused_txt = if size_bytes > 0 {
                            format!(
                                "{} {} / {}",
                                crate::i18n::t("已暂停"),
                                crate::model_list::bytes(partial),
                                crate::model_list::bytes(size_bytes)
                            )
                        } else {
                            format!(
                                "{} {}",
                                crate::i18n::t("已暂停"),
                                crate::model_list::bytes(partial)
                            )
                        };
                        item_view = item_view.child(raw_line(paused_txt, 11.5, t.muted));
                    }
                }
                if let Some(err) = row_err {
                    item_view = item_view.child(line(err, 12., t.err));
                }
                sec = sec.child(item_view);
            }
            body = body.child(sec);
        }

        if show_plugins {
            let all_plugins = plugin_updates.clone();
            let mut sec = view()
                .gap(px(10.))
                .when(show_app || show_models, |v| {
                    v.pt(px(14.)).border_t_1().border_color(rgb(t.line))
                })
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    line("官方插件", 12.5, t.fg)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(line("支持一键在线升级", 12., t.subtle)),
                        )
                        .when(all_plugins.len() > 1, |v| {
                            v.child(
                                action("全部更新", move || {
                                    let items = all_plugins
                                        .iter()
                                        .map(|(_, next)| (next.id.clone(), next.version.clone()))
                                        .collect();
                                    s.plugins.install_all_official(items);
                                })
                                .child(line("全部更新", 12., t.accent)),
                            )
                        }),
                );
            for (inst, next) in plugin_updates {
                let pid = next.id.clone();
                let next_ver = next.version.clone();
                let cur_ver = inst.version.clone();
                let is_busy = s.plugins.active.with(|a| *a == pid);
                let pid_ign = pid.clone();
                let ver_ign = next_ver.clone();
                let pid_upd = pid.clone();
                let ver_upd = next_ver.clone();
                let row_plugin_err = s.plugins.errors.with(|errs| {
                    errs.iter()
                        .find(|e| e.contains(&pid) || e.contains(&inst.name))
                        .cloned()
                });
                sec = sec.child(
                    view()
                        .gap(px(6.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(10.))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap(px(3.))
                                        .child(
                                            view()
                                                .flex_row()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    line(inst.name.clone(), 13., t.fg)
                                                        .font_weight(FontWeight::MEDIUM),
                                                )
                                                .child(line(
                                                    format!("v{cur_ver} → v{next_ver}"),
                                                    12.,
                                                    t.accent,
                                                ))
                                                .when(next.bytes > 0, |v| {
                                                    v.child(line(
                                                        crate::model_list::bytes(next.bytes),
                                                        12.,
                                                        t.subtle,
                                                    ))
                                                }),
                                        )
                                        .when(!next.notes.is_empty(), |v| {
                                            v.child(line(next.notes.clone(), 12., t.muted))
                                        }),
                                )
                                .child(if is_busy {
                                    view().child(line("更新中…", 12., t.accent))
                                } else {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(secondary("忽略", move || {
                                            let id = pid_ign.clone();
                                            let v = ver_ign.clone();
                                            s.prefs.update(|p| {
                                                p.ignored_plugin_updates.insert(id, v);
                                            });
                                            close_update_dialog_if_empty(s);
                                        }))
                                        .child(
                                            button("更新", true, move || {
                                                s.plugins.dispatch(
                                                    crate::engine::cloud::wire::Packages::Official {
                                                        id: pid_upd.clone(),
                                                        version: ver_upd.clone(),
                                                    },
                                                );
                                            })
                                            .disabled(move || s.plugins.busy.get()),
                                        )
                                }),
                        )
                        .when_some(row_plugin_err, |v, err| v.child(line(err, 12., t.err))),
                );
            }
            body = body.child(sec);
        }

        body
        })),
    );
    view()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .child(scrollable_body)
        .child(
            view()
                .flex_none()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(dynamic(move || {
                    let bg_busy = s.update_check.with(|u| u.downloading)
                        || s.downloads.any_active()
                        || s.plugins.busy.get();
                    if bg_busy {
                        line("关闭弹窗后下载将在后台继续", 12., t.subtle)
                    } else {
                        line("", 12., t.subtle)
                    }
                }))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            secondary("重新检查", move || check_updates_now(s, true))
                                .h(px(26.))
                                .disabled(move || s.update_check.with(|u| u.checking)),
                        )
                        .child(button("关闭", true, close).h(px(26.))),
                ),
        )
}

fn level_bar_row(level: Signal<f32>) -> View {
    let t = theme();
    row(
        "实时电平",
        view()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .child(
                view()
                    .w(px(192.))
                    .h(px(8.))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(t.strong_bg())
                    .child(
                        view()
                            .h_full()
                            .w(move || {
                                // 与 React `micLevelFraction(value)` 一致：RMS 放大 1.4 倍换算为 0~1 条长。
                                let frac = (level.get() * 1.4).clamp(0.0, 1.0);
                                Length::from(relative(frac))
                            })
                            .rounded_full()
                            .bg(rgb(t.accent))
                            .transition()
                            .duration(duration(75.)),
                    ),
            )
            .child(
                view()
                    .w(px(68.))
                    .items_end()
                    .child(dynamic(move || {
                        line(format!("{:.4}", level.get()), 12., t.subtle)
                    })),
            ),
    )
}

pub fn silence_section(s: Studio, level: Signal<f32>, subtitle_level: Signal<f32>) -> View {
    view()
        .child(
            group("静音断流")
                .pt(px(26.))
                .pb(px(4.))
                .tooltip(tip("开启后，有声音时才向云端流式识别上传音频；持续安静达到设定时间后会暂停上传，再次有声音时自动恢复。本地识别模型不断开。")),
        )
        .child(toggle(
            "语音输入",
            move || s.prefs.with(|p| p.silence.dictation_enabled),
            move || {
                s.prefs
                    .update(|p| p.silence.dictation_enabled = !p.silence.dictation_enabled)
            },
        ))
        .child(panels::slider(
            "静音时间",
            (1000, 30_000, 500),
            5000,
            move || s.prefs.with(|p| p.silence.dictation_ms as i32),
            move |v| s.prefs.update(|p| p.silence.dictation_ms = v as u32),
            1000,
            |v| format!("{:.1} 秒", v as f32 / 1000.),
        ))
        .child(panels::slider(
            "静音阈值",
            (1, 1000, 1),
            1,
            move || {
                s.prefs
                    .with(|p| (p.silence.dictation_threshold * 10_000.).round() as i32)
            },
            move |v| {
                s.prefs
                    .update(|p| p.silence.dictation_threshold = v as f32 / 10_000.)
            },
            10_000,
            |v| format!("{:.4}", v as f32 / 10_000.),
        ))
        .child(level_bar_row(level))
        .child(
            view().pt(px(12.)).child(toggle(
                "实时字幕",
                move || s.prefs.with(|p| p.silence.subtitle_enabled),
                move || {
                    s.prefs
                        .update(|p| p.silence.subtitle_enabled = !p.silence.subtitle_enabled)
                },
            )),
        )
        .child(panels::slider(
            "静音时间",
            (1000, 30_000, 500),
            5000,
            move || s.prefs.with(|p| p.silence.subtitle_ms as i32),
            move |v| s.prefs.update(|p| p.silence.subtitle_ms = v as u32),
            1000,
            |v| format!("{:.1} 秒", v as f32 / 1000.),
        ))
        .child(panels::slider(
            "静音阈值",
            (1, 1000, 1),
            1,
            move || {
                s.prefs
                    .with(|p| (p.silence.subtitle_threshold * 10_000.).round() as i32)
            },
            move |v| {
                s.prefs
                    .update(|p| p.silence.subtitle_threshold = v as f32 / 10_000.)
            },
            10_000,
            |v| format!("{:.4}", v as f32 / 10_000.),
        ))
        .child(level_bar_row(subtitle_level))
}

fn danger_button(label: &'static str, click: impl Fn() + 'static) -> View {
    let t = theme();
    let tint = blend(t.bg, REC, 14);
    let hover_bg = blend(t.bg, REC, 20);
    let active_bg = blend(t.bg, REC, 26);
    let border = blend(t.bg, REC, 22);
    action(label, click)
        .h(px(28.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(tint))
        .hover(move |v| v.bg(rgb(hover_bg)).border_color(rgb(border)))
        .active(move |v| v.bg(rgb(active_bg)).border_color(rgb(border)))
        .child(line(label, 12.5, t.err))
}

pub fn diagnostics_panel(s: Studio) -> View {
    let t = theme();
    let doc = s.document(Page::Dictation);
    let include_content = s.diag_include_content;
    let tick = signal(0u64);
    let timer_gen = stored(0u64);

    if !s.preview {
        effect(move || {
            let Some(deadline) = s.content_diag_until.get() else {
                timer_gen.replace(timer_gen.get().wrapping_add(1));
                return;
            };
            let _ = tick.get();
            if Instant::now() >= deadline {
                s.content_diag_until.set(None);
                return;
            }
            let gen_now = timer_gen.get().wrapping_add(1);
            timer_gen.replace(gen_now);
            spawn(async move {
                timer(Duration::from_secs(1)).await;
                if timer_gen.get() == gen_now
                    && s.content_diag_until.try_get().flatten().is_some()
                    && let Some(n) = tick.try_get()
                {
                    tick.try_set(n.wrapping_add(1));
                }
            });
        });
    }

    let remaining_secs = move || -> Option<u64> {
        let _ = tick.get();
        let deadline = s.content_diag_until.get()?;
        let left = deadline.checked_duration_since(Instant::now())?;
        Some(left.as_secs())
    };

    view()
        .gap(px(22.))
        .child(
            view()
                .child(group("诊断日志").pt(px(4.)).pb(px(6.)))
                .child(toggle(
                    "详细元数据日志",
                    move || s.prefs.with(|p| p.diagnostics_verbose),
                    move || {
                        let mut next = false;
                        s.prefs.update(|p| {
                            p.diagnostics_verbose = !p.diagnostics_verbose;
                            next = p.diagnostics_verbose;
                        });
                        set_diagnostics_verbose(next);
                    },
                ))
                .child(
                    view()
                        .child(
                            row(
                                "临时正文日志",
                                switch(
                                    "临时正文日志",
                                    move || remaining_secs().is_some(),
                                    move || {
                                        if s.content_diag_until.get_untracked().is_some() {
                                            s.content_diag_until.set(None);
                                        } else {
                                            s.modal.set(Some(CONTENT_DIAG_DIALOG));
                                        }
                                    },
                                ),
                            )
                            .tooltip(tip("默认关闭；开启后记录输入文本，30 分钟后自动关闭，重启不会恢复。")),
                        )
                        .child(dynamic(move || {
                            if let Some(secs) = remaining_secs() {
                                let mins = secs.div_ceil(60).max(1);
                                line(
                                    format!("包含输入文本，将在 {mins} 分钟内自动关闭。"),
                                    12.,
                                    t.warn,
                                )
                                .into_element()
                            } else {
                                view().into_element()
                            }
                        })),
                )
                .child(row(
                    "日志目录",
                    secondary("打开日志目录", move || {
                        if s.preview {
                            return;
                        }
                        let dir = {
                            let Ok(_write_guard) = try_enter_data_write() else {
                                s.message.set("正在迁移或重置数据目录，请等待完成后再试".into());
                                return;
                            };
                            let Some(root) = effective_data_dir() else {
                                s.message.set(
                                    if crate::identity::IS_BETA {
                                        "无法定位测试版日志目录"
                                    } else {
                                        "无法定位日志目录"
                                    }
                                    .into(),
                                );
                                return;
                            };
                            let dir = root.join(LOGS_DIR);
                            if let Err(e) = std::fs::create_dir_all(&dir) {
                                s.message.set(format!("无法创建日志目录：{e}"));
                                return;
                            }
                            dir
                        };
                        s.spawn_app(async move {
                            if let Err(e) = nsh_core::element::open_path(dir).await {
                                s.message.set(format!("无法打开日志目录：{e}"));
                            }
                        });
                    }),
                ))
                .child(row(
                    "清空日志",
                    danger_button("清空诊断日志", move || {
                        s.modal.set(Some(CLEAR_LOGS_DIALOG));
                    }),
                ))
                .child(
                    row(
                        "诊断摘要",
                        secondary("复制诊断摘要", move || {
                            copy_diagnostic_summary(s, None);
                        }),
                    )
                    .tooltip(tip("复制不含隐私的软硬件配置与本地模型耗时摘要，适合直接粘贴到 GitHub Issue 或邮件。")),
                )
                .child(
                    view()
                        .child(
                            row(
                                "导出诊断包",
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(checkbox(
                                                "包含正文日志",
                                                move || include_content.get(),
                                                move || include_content.update(|v| *v = !*v),
                                            ))
                                            .child(line("包含正文日志", 12.5, t.fg)),
                                    )
                                    .child(secondary("导出诊断包", move || {
                                        export_diagnostic_bundle_dialog(
                                            s,
                                            include_content.get_untracked(),
                                            None,
                                        );
                                    })),
                            )
                            .tooltip(tip("默认仅包含版本、平台、不含隐私的设置和运行日志，不包含历史记录、密钥、音频或截图。")),
                        )
                        .child(when(
                            move || include_content.get(),
                            move || line("风险：导出包包含输入文本", 12., t.err),
                        )),
                ),
        )
        .child(when(
            move || s.developer.get(),
            move || {
                view()
                    .child(group("语音输入调试").pt(px(0.)).pb(px(6.)))
                    .child(
                        row(
                            "当前软件上下文",
                            secondary("打开调试窗口", move || {
                                #[cfg(target_os = "macos")]
                                {
                                    if let Err(err) =
                                        crate::macos_native::prepare_context_ocr_permissions(true)
                                    {
                                        s.message.set(err);
                                        return;
                                    }
                                }
                                s.ctx_debug_open.set(true);
                            }),
                        )
                        .tooltip(tip(if cfg!(target_os = "macos") {
                            "打开独立置顶的当前软件上下文调试窗，实时抓拍前台软件的 AX / OCR 识别结果。"
                        } else {
                            "打开独立置顶的当前软件上下文调试窗，实时抓拍前台软件的 UIA / OCR 识别结果。"
                        })),
                    )
                    .child(dynamic(move || {
                        let busy = s.busy.get();
                        let recording = busy == Some((Page::Dictation, Activity::Mic));
                        let st = s.status.get();
                        let status_line = if st.trim().is_empty() {
                            "语音输入未激活".to_owned()
                        } else {
                            st
                        };
                        view()
                            .child(row(
                                "手动语音输入",
                                if recording {
                                    stop_button("停止并输入", 28., move || s.stop())
                                } else {
                                    button("手动开始", true, move || {
                                        s.start(Page::Dictation, engine::Source::Live)
                                    })
                                    .disabled(busy.is_some())
                                },
                            ))
                            .child(line(status_line, 12., t.subtle))
                    }))
                    .child(
                        view()
                            .mt(px(10.))
                            .gap(px(8.))
                            .child(
                                editor(
                                    "最近识别",
                                    "最近一次识别的完整文本会显示在这里",
                                    80.,
                                    move || doc.text.get(),
                                    |_| {},
                                )
                                .readonly(true),
                            )
                            .child(
                                view().flex_row().child(secondary("清空日志", move || {
                                    s.diag_log.set(Vec::new());
                                })),
                            )
                            .child(
                                view()
                                    .min_h(px(30.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(t.surface_bg())
                                    .px(px(10.))
                                    .py(px(6.))
                                    .child(dynamic(move || {
                                        let lines = s.diag_log.get();
                                        if lines.is_empty() {
                                            view().into_element()
                                        } else {
                                            text(lines.join("\n"))
                                                .font_family(MONO_FONT)
                                                .text_size(px(11.5))
                                                .text_color(rgb(t.muted))
                                                .into_element()
                                        }
                                    })),
                            ),
                    )
            },
        ))
        .child(
            view()
                .child(group("重置数据").pt(px(0.)).pb(px(6.)))
                .child(row(
                    "重置全部数据",
                    danger_button(
                        if crate::identity::IS_BETA {
                            "重置测试版数据"
                        } else {
                            "重置数据"
                        },
                        move || {
                            s.modal.set(Some(RESET_DATA_DIALOG));
                        },
                    ),
                ))
                .child(
                    line(
                        if crate::identity::IS_BETA {
                            "清空测试版设置、历史记录、已安装插件和本地模型等全部本地数据，恢复到刚安装时的状态；已保存的 API 密钥/凭据与正式版数据不受影响。不可撤销，请谨慎操作。"
                        } else {
                            "清空设置、历史记录、已安装插件和本地模型等全部本地数据，恢复到刚安装时的状态；已保存的 API 密钥/凭据不受影响。不可撤销，请谨慎操作。"
                        },
                        12.,
                        t.subtle,
                    )
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                ),
        )
}

/// 独立置顶的当前软件上下文实时调试窗口，挂在全局根组件下，不随主窗口切页或隐藏而被销毁。
pub(crate) fn context_debug_window(s: Studio) -> AnyElement {
    dynamic(move || {
        if !s.ctx_debug_open.get() || s.preview {
            return view().into_element();
        }
        let cap_result = signal(None::<crate::context::ContextDebugCapture>);
        let cap_error = signal(String::new());
        let cap_status = signal(String::new());
        let cap_busy = signal(false);
        let cap_delay = signal(true);
        // 打开即默认启用 Ctrl+Shift+F8 快捷键抓拍（对齐主分支 context_debug.rs:55-91）。
        let cap_hotkey = signal(true);
        let cap_ocr_override = signal(String::new());
        let cap_max_side = signal(1600u32);
        let run_capture = move |delay_ms: u64| {
            if cap_busy.get_untracked() {
                return;
            }
            cap_busy.set(true);
            cap_error.set(String::new());
            if delay_ms > 0 {
                cap_status.set("2 秒后抓拍前台窗口，请切换到目标软件…".into());
            } else {
                cap_status.set("正在抓拍前台软件上下文…".into());
            }
            let prefs = s.prefs.get_untracked();
            let ocr_ovr = cap_ocr_override.get_untracked();
            let side = cap_max_side.get_untracked();
            s.spawn_app(async move {
                if delay_ms > 0 {
                    timer(Duration::from_millis(delay_ms)).await;
                }
                let res = nsh_core::element::blocking(move || {
                    let Some((hwnd, _)) = crate::context::debug_target_window() else {
                        return Err("未检测到外部前台窗口".to_owned());
                    };
                    let ovr = match ocr_ovr.as_str() {
                        "" => None,
                        "__builtin__" => Some(""),
                        other => Some(other),
                    };
                    crate::context::debug_capture_window(hwnd, &prefs, ovr, side)
                })
                .await;
                cap_busy.try_set(false);
                cap_status.try_set(String::new());
                match res {
                    Ok(Ok(data)) => {
                        cap_result.try_set(Some(data));
                    }
                    Ok(Err(e)) => {
                        cap_error.try_set(format!("抓拍失败：{e}"));
                    }
                    Err(e) => {
                        cap_error.try_set(format!("抓拍任务异常：{e}"));
                    }
                }
            });
        };
        let trigger_capture = move || {
            let wait_ms = if cap_delay.get_untracked() { 2000 } else { 0 };
            run_capture(wait_ms);
        };
        effect(move || {
            if cap_hotkey.get() {
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                crate::context::set_context_debug_hotkey_tx(Some(tx));
                #[cfg(target_os = "macos")]
                {
                    let reg = desk::register_global_shortcut("ctrl+shift+f8", move || {
                        if !s.exiting.get() && s.recording_key.get_untracked().is_none() {
                            let _ = crate::context::try_trigger_context_debug_hotkey();
                        }
                    });
                    spawn(async move {
                        if !reg.await && cap_hotkey.try_get() == Some(true) {
                            let _ = cap_error.try_set(
                                "快捷键抓拍注册失败（可能被系统或其他应用占用）".into(),
                            );
                        }
                    });
                }
                spawn(async move {
                    while rx.recv().await.is_some() {
                        run_capture(0);
                    }
                });
            } else {
                crate::context::set_context_debug_hotkey_tx(None);
                #[cfg(target_os = "macos")]
                desk::unregister_global_shortcut("ctrl+shift+f8");
            }
        });
        cleanup(|| {
            crate::context::set_context_debug_hotkey_tx(None);
            #[cfg(target_os = "macos")]
            desk::unregister_global_shortcut("ctrl+shift+f8");
        });
        let mut attrs = WindowAttributes::default();
        attrs.level = Some(nsh_core::desktop::WindowLevel::Floating);
        attrs.resizable = Some(true);
        desk::window()
            .id("active-app-context-debug")
            .title(move || {
                let loc = crate::i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
                crate::i18n::t_for(loc, "当前软件上下文调试").into_owned()
            })
            .attributes(attrs)
            .default_size(size(px(620.), px(620.)))
            .open(true)
            .on_open_change(move |e| {
                if !e.open {
                    crate::context::set_context_debug_hotkey_tx(None);
                    #[cfg(target_os = "macos")]
                    desk::unregister_global_shortcut("ctrl+shift+f8");
                    s.ctx_debug_open.set(false);
                }
            })
            .content(move || {
                dynamic(move || {
                    let loc = crate::i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone()));
                    crate::i18n::set_active(loc);
                    let colors = s.prefs.with(|p| p.colors);
                    nsh_core::element::provide_context(Theme::resolve(colors, dark()));
                    let wt = theme();
                    let ocr_opts = s.prefs.with(|p| {
                        let mut opts = vec![
                            (String::new(), "跟随全局设置".to_owned()),
                            ("__builtin__".to_owned(), crate::ocr::LABEL.to_owned()),
                        ];
                        for c in p.ocr_plugins() {
                            opts.push((c.id, c.label));
                        }
                        opts
                    });
                    let ocr_opts_stored = stored(ocr_opts);
                    let side_vals: [u32; 5] = [1600, 2200, 2800, 3400, 4000];
                    view()
                    .flex_1()
                    .flex_col()
                    .p(px(16.))
                    .gap(px(10.))
                    .bg(rgb(wt.bg))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                line("当前软件上下文实时调试", 14., wt.fg)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(checkbox(
                                        "快捷键抓拍",
                                        move || cap_hotkey.get(),
                                        move || cap_hotkey.update(|v| *v = !*v),
                                    ))
                                    .child(line("快捷键抓拍", 12., wt.muted))
                                    .child(checkbox(
                                        "延时 2 秒切窗",
                                        move || cap_delay.get(),
                                        move || cap_delay.update(|v| *v = !*v),
                                    ))
                                    .child(line("延时 2 秒切窗", 12., wt.muted))
                                    .child(
                                        button("立即抓拍", true, trigger_capture)
                                            .h(px(28.))
                                            .disabled(move || cap_busy.get()),
                                    )
                                    .child(
                                        secondary("清空结果", move || {
                                            cap_result.set(None);
                                            cap_error.set(String::new());
                                            cap_status.set(String::new());
                                        })
                                        .h(px(28.))
                                        .disabled(move || {
                                            cap_busy.get()
                                                || (cap_result.with(Option::is_none)
                                                    && cap_error.with(String::is_empty))
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(line("OCR 模型", 12., wt.muted))
                                    .child(crate::profile_panel::popup_select(
                                        "OCR 临时覆盖",
                                        180.,
                                        move || {
                                            let cur = cap_ocr_override.get();
                                            ocr_opts_stored
                                                .with(|opts| {
                                                    opts.iter()
                                                        .find(|(k, _)| *k == cur)
                                                        .map(|(_, l)| l.clone())
                                                })
                                                .unwrap_or_else(|| "跟随全局设置".into())
                                        },
                                        move || ocr_opts_stored.get(),
                                        move || cap_ocr_override.get(),
                                        move |v| {
                                            cap_ocr_override.set(v);
                                        },
                                    )),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(line("截图长边上限", 12., wt.muted))
                                    .child(
                                        segments(
                                            &["1600", "2200", "2800", "3400", "4000"],
                                            move || {
                                                let cur = cap_max_side.get();
                                                side_vals
                                                    .iter()
                                                    .position(|&v| v == cur)
                                                    .unwrap_or(0)
                                            },
                                            move |i| {
                                                cap_max_side.set(side_vals[i]);
                                            },
                                        )
                                        .w(px(240.)),
                                    ),
                            ),
                    )
                    .child(dynamic(move || {
                        let st = cap_status.get();
                        let err = cap_error.get();
                        if !err.is_empty() {
                            line(err, 12., wt.err).into_element()
                        } else if !st.is_empty() {
                            line(st, 12., wt.accent).into_element()
                        } else {
                            view().into_element()
                        }
                    }))
                    .child(
                        scroll()
                            .flex_1()
                            .min_h(px(0.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(wt.line))
                            .bg(rgb(wt.surface))
                            .child(view().p(px(12.)).gap(px(12.)).child(dynamic(move || {
                                let Some(data) = cap_result.get() else {
                                    return view().child(line(
                                        if cfg!(target_os = "macos") {
                                            "点击上方「立即抓拍」或按 ⌃⇧F8（笔记本需同时按 Fn）捕获前台窗口的 AX 与 OCR 结构化上下文。"
                                        } else {
                                            "点击上方「立即抓拍」或按 Ctrl+Shift+F8 捕获前台窗口的 UIA 与 OCR 结构化上下文。"
                                        },
                                        12.5,
                                        wt.muted,
                                    ));
                                };
                                let section = |title: &str, content: &str| {
                                    let label = crate::i18n::t(title);
                                    view()
                                        .gap(px(4.))
                                        .pt(px(8.))
                                        .border_t_1()
                                        .border_color(rgb(wt.line))
                                        .child(
                                            raw_line(
                                                format!(
                                                    "{label} ({})",
                                                    content.chars().count()
                                                ),
                                                11.5,
                                                wt.subtle,
                                            )
                                            .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            text(content.to_owned())
                                                .font_family(MONO_FONT)
                                                .text_size(px(11.5))
                                                .text_color(rgb(wt.fg)),
                                        )
                                };
                                let status_label = match data.status.as_str() {
                                    "" | "captured" => "已抓拍",
                                    "blocked" => "隐私已拦截",
                                    "sensitive" => "敏感保护已拦截",
                                    "disabled" => "未启用",
                                    other => other,
                                };
                                let dims = if data.screenshot_width > 0
                                    && data.screenshot_height > 0
                                {
                                    if data.max_capture_side > 0 {
                                        format!(
                                            "{}×{}（长边上限 {}）",
                                            data.screenshot_width,
                                            data.screenshot_height,
                                            data.max_capture_side
                                        )
                                    } else {
                                        format!(
                                            "{}×{}",
                                            data.screenshot_width, data.screenshot_height
                                        )
                                    }
                                } else {
                                    "—".to_owned()
                                };
                                let mode_label = if data.capture_method == "nativeText" {
                                    crate::i18n::t("系统文本")
                                } else {
                                    crate::i18n::t("截图 OCR")
                                };
                                let trunc_label = if data.truncated {
                                    crate::i18n::t("已截断")
                                } else {
                                    crate::i18n::t("完整")
                                };
                                let mut panel = view().gap(px(8.)).child(
                                    text(format!(
                                        "{}: {} (PID {}) · {}: {} · {}: {} · {}: {}\n{}: {} · {}: {} · {}: {} · {}: {} · {} ms (UIA/AX {} ms / {} {} ms / init {} ms / OCR {} ms)",
                                        crate::i18n::t("进程"),
                                        data.app_name,
                                        data.pid,
                                        crate::i18n::t("标题"),
                                        if data.window_title.is_empty() {
                                            "—"
                                        } else {
                                            &data.window_title
                                        },
                                        crate::i18n::t("状态"),
                                        crate::i18n::t(status_label),
                                        crate::i18n::t("结果"),
                                        trunc_label,
                                        crate::i18n::t("模式"),
                                        mode_label,
                                        crate::i18n::t("来源"),
                                        data.source,
                                        crate::i18n::t("OCR 模型"),
                                        if data.ocr_model.is_empty() {
                                            "—"
                                        } else {
                                            &data.ocr_model
                                        },
                                        crate::i18n::t("截图尺寸"),
                                        crate::i18n::t(&dims),
                                        data.total_ms,
                                        data.uia_ms,
                                        crate::i18n::t("截图"),
                                        data.capture_ms,
                                        data.model_init_ms,
                                        data.ocr_ms,
                                    ))
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.5))
                                    .text_color(rgb(wt.muted)),
                                );
                                if data.sensitive_blocked {
                                    return panel.child(line(
                                        "命中敏感窗口或隐私黑名单保护，已跳过上下文与截图读取。",
                                        12.5,
                                        wt.warn,
                                    ));
                                }
                                if let Some(url) = data.preview_data_url {
                                    let box_items = data.ocr_box_items.clone();
                                    panel = panel.child(
                                        view()
                                            .relative()
                                            .w_full()
                                            .max_h(px(240.))
                                            .aspect_ratio(data.preview_aspect)
                                            .rounded(px(6.))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(rgb(wt.line))
                                            .child(image(url).w_full().h_full())
                                            .children(box_items.into_iter().map(
                                                move |(left, top, right, bottom, conf, txt)| {
                                                    let w = (right - left).max(0.005);
                                                    let h = (bottom - top).max(0.005);
                                                    let tip_str = format!(
                                                        "{txt}\n({:.1}%) [{left:.3}, {top:.3}, {right:.3}, {bottom:.3}]",
                                                        conf * 100.0
                                                    );
                                                    view()
                                                        .absolute()
                                                        .left(relative(left))
                                                        .top(relative(top))
                                                        .w(relative(w))
                                                        .h(relative(h))
                                                        .hover(move |v| {
                                                            v.bg(rgba(0x2563eb33))
                                                                .border_1()
                                                                .border_color(rgb(wt.accent))
                                                        })
                                                        .tooltip(tooltip_box(
                                                            text(tip_str)
                                                                .font_family(MONO_FONT)
                                                                .text_size(px(11.5))
                                                                .line_height(nsh_core::LineHeight::Multiple(1.45))
                                                                .text_color(rgb(wt.fg)),
                                                        ))
                                                },
                                            )),
                                    );
                                }
                                if !data.formatted_context.trim().is_empty() {
                                    panel = panel.child(section(
                                        "formattedContext（最终上下文）",
                                        &data.formatted_context,
                                    ));
                                }
                                for (title, body_txt) in [
                                    ("selectedText（当前选中）", &data.selected_text),
                                    ("focusedText（焦点输入）", &data.focused_text),
                                    ("caretContext（光标邻近）", &data.caret_context),
                                    ("visibleText（窗口 OCR 正文）", &data.visible_text),
                                    ("documentText（文档正文）", &data.document_text),
                                ] {
                                    if !body_txt.trim().is_empty() {
                                        panel = panel.child(section(title, body_txt));
                                    }
                                }
                                if !data.diagnostics.is_empty() {
                                    let joined = data.diagnostics.join("\n");
                                    panel = panel.child(section(
                                        "diagnostics（诊断明细）",
                                        &joined,
                                    ));
                                }
                                if !data.ocr_blocks.is_empty() {
                                    let joined = data.ocr_blocks.join("\n");
                                    panel = panel.child(section(
                                        &format!("ocrBlocks ({})", data.ocr_blocks.len()),
                                        &joined,
                                    ));
                                }
                                panel
                            }))),
                    )
                    .into_element()
                })
            })
            .into_element()
    })
    .into_element()
}

pub fn content_diag_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || s.modal.set(None);
    view()
        .child(
            view().px(px(20.)).py(px(16.)).child(
                line("临时正文日志会记录输入文本，可能包含隐私内容。确定开启 30 分钟吗？", 13.5, t.subtle)
                    .line_height(nsh_core::LineHeight::Multiple(1.6)),
            ),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    danger_hover_button("开启 30 分钟", move || {
                        s.content_diag_until
                            .set(Some(Instant::now() + CONTENT_DIAG_DURATION));
                        close();
                    })
                    .h(px(26.)),
                )
                .child(cancel_primary_button("取消", !s.preview, close).h(px(26.))),
        )
}

pub fn clear_logs_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || s.modal.set(None);
    view()
        .child(
            view().px(px(20.)).py(px(16.)).child(
                line(
                    if crate::identity::IS_BETA {
                        "将清空测试版全部诊断日志，包括正文日志。此操作不可撤销。"
                    } else {
                        "将清空全部诊断日志，包括正文日志。此操作不可撤销。"
                    },
                    13.5,
                    t.subtle,
                )
                    .line_height(nsh_core::LineHeight::Multiple(1.6)),
            ),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    danger_hover_button("清空日志", move || {
                        close();
                        if s.preview {
                            return;
                        }
                        if let Some(root) = effective_data_dir() {
                            match clear_diagnostic_logs(&root) {
                                Ok(_) => {
                                    s.diag_include_content.set(false);
                                    s.diag_log.set(Vec::new());
                                    s.message.set("诊断日志已清空".into());
                                }
                                Err(err) => s.message.set(err),
                            }
                        }
                    })
                    .h(px(26.)),
                )
                .child(cancel_primary_button("取消", !s.preview, close).h(px(26.))),
        )
}

pub fn rollback_legacy_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || {
        if !s
            .update_check
            .with_untracked(|u| u.rollback.downloading || u.rollback.launching)
        {
            s.modal.set(None);
        }
    };
    let bullet = move |content: &'static str| {
        view()
            .flex_row()
            .items_start()
            .gap(px(8.))
            .child(
                view()
                    .flex_none()
                    .w(px(5.))
                    .h(px(5.))
                    .mt(px(8.))
                    .rounded_full()
                    .bg(rgb(t.subtle)),
            )
            .child(
                line(content, 13., t.muted)
                    .flex_1()
                    .min_w(px(0.))
                    .line_height(nsh_core::LineHeight::Multiple(1.55)),
            )
    };
    let has_legacy_state = if s.preview {
        true
    } else {
        has_legacy_state_file(effective_data_dir().as_deref())
    };
    let notices = rollback_dialog_notices(has_legacy_state, cfg!(target_os = "macos"));
    view()
        .child(
            view()
                .px(px(20.))
                .py(px(16.))
                .gap(px(12.))
                .child(
                    line(
                        "将下载并安装旧版「说吧！」v2.2.12（最后一个旧版），校验通过后将打开安装程序并退出当前应用。",
                        13.5,
                        t.fg,
                    )
                    .line_height(nsh_core::LineHeight::Multiple(1.55)),
                )
                .child(
                    view()
                        .gap(px(6.))
                        .children(notices.into_iter().map(bullet)),
                )
                .when(cfg!(target_os = "macos"), |v| {
                    v.child(
                        line(
                            "打开安装包后，请将「说吧!」拖入「应用程序」替换原应用。",
                            12.,
                            t.subtle,
                        )
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                    )
                })
                .child(dynamic(move || {
                    let rb = s.update_check.with(|u| u.rollback.clone());
                    if rb.downloading {
                        let ratio = if rb.total_bytes > 0 {
                            (rb.downloaded_bytes as f32 / rb.total_bytes as f32).clamp(0.03, 1.0)
                        } else {
                            0.12
                        };
                        let status_text = if rb.total_bytes > 0 {
                            let pct = (rb.downloaded_bytes * 100 / rb.total_bytes).min(100);
                            format!(
                                "正在下载并校验安装包… {} / {}（{pct}%）",
                                crate::model_list::bytes(rb.downloaded_bytes),
                                crate::model_list::bytes(rb.total_bytes)
                            )
                        } else {
                            "正在连接下载镜像…".into()
                        };
                        view()
                            .gap(px(6.))
                            .child(line(status_text, 12., t.muted))
                            .child(
                                view()
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(t.strong_bg())
                                    .child(
                                        view()
                                            .h_full()
                                            .w(relative(ratio))
                                            .rounded_full()
                                            .bg(rgb(t.accent)),
                                    ),
                            )
                            .into_element()
                    } else if rb.launching {
                        line("校验通过，正在打开安装程序…", 12.5, t.muted).into_element()
                    } else if !rb.error.is_empty() {
                        line(rb.error, 12.5, t.err)
                            .line_height(nsh_core::LineHeight::Multiple(1.5))
                            .into_element()
                    } else {
                        view().into_element()
                    }
                })),
        )
        .child(dynamic(move || {
            let rb = s.update_check.with(|u| u.rollback.clone());
            let blocked = rollback_blocked(s);
            let show_web_fallback =
                !rb.downloading && !rb.launching && !rb.error.is_empty();
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(if show_web_fallback {
                    secondary("网页下载", move || {
                        s.spawn_app(async move {
                            if !nsh_core::element::open_url(
                                crate::identity::LEGACY_ROLLBACK_RELEASE_URL,
                            )
                            .await
                            {
                                s.message.set("无法打开发布页面".into());
                            }
                        });
                    })
                    .h(px(26.))
                    .into_element()
                } else {
                    view().into_element()
                })
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .when(rb.downloading, |v| {
                            v.child(
                                secondary("取消下载", move || cancel_update_download(s))
                                    .h(px(26.)),
                            )
                        })
                        .when(rb.launching, |v| {
                            v.child(button("正在打开…", true, || {}).h(px(26.)).disabled(true))
                        })
                        .when(!rb.downloading && !rb.launching, |v| {
                            let primary_label = if rb.error.is_empty() {
                                "确认回退"
                            } else {
                                "重试下载"
                            };
                            v.child(secondary("取消", close).h(px(26.))).child(
                                button(primary_label, true, move || start_legacy_rollback(s))
                                    .h(px(26.))
                                    .disabled(blocked),
                            )
                        }),
                )
        }))
}

pub fn reset_data_dialog(s: Studio) -> View {
    let t = theme();
    let err_msg = signal(String::new());
    let close = move || {
        if !s.resetting.get_untracked() {
            s.modal.set(None);
        }
    };
    view()
        .child(
            view()
                .px(px(20.))
                .py(px(16.))
                .gap(px(10.))
                .child(
                    line(
                        if crate::identity::IS_BETA {
                            "将清空测试版设置、历史记录、已安装插件和本地模型等全部本地数据，恢复到刚安装时的状态；已保存的 API 密钥/凭据与正式版数据不受影响。此操作不可撤销。"
                        } else {
                            "将清空设置、历史记录、已安装插件和本地模型等全部本地数据，恢复到刚安装时的状态；已保存的 API 密钥/凭据不受影响。此操作不可撤销。"
                        },
                        13.5,
                        t.subtle,
                    )
                        .line_height(nsh_core::LineHeight::Multiple(1.6)),
                )
                .child(when(
                    move || !err_msg.with(String::is_empty),
                    move || {
                        text(move || crate::i18n::t(&err_msg.get()).into_owned())
                            .font_family(FONT)
                            .text_size(px(13.))
                            .text_color(rgb(t.err))
                    },
                )),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(
                    danger_hover_dynamic(
                        "确认重置",
                        move || {
                            if s.resetting.get() {
                                "正在重置…"
                            } else {
                                "确认重置"
                            }
                        },
                        move || {
                            if s.resetting.get_untracked() {
                                return;
                            }
                            if s.preview {
                                close();
                                return;
                            }
                            if let Some(reason) = migration_blocker(s) {
                                err_msg.set(reason.into());
                                return;
                            }
                            let (Some(default_root), Some(active_root)) =
                                (default_data_dir(), effective_data_dir())
                            else {
                                err_msg.set(
                                    if crate::identity::IS_BETA {
                                        "无法定位测试版数据目录"
                                    } else {
                                        "无法定位数据目录"
                                    }
                                    .into(),
                                );
                                return;
                            };
                            // 重置开始前立即作废并取消在途云端热词同步及防抖定时器，避免异步重置窗口内写回旧配置。
                            crate::lexicon_panel::invalidate_binding(s, true);
                            s.resetting.set(true);
                            err_msg.set(String::new());
                            s.spawn_app(async move {
                                // 重置前必须关闭插件登录窗口与输入法服务，并排空 MCP 异步写队列，避免旧数据回写磁盘或复活回内存。
                                s.pause_and_drain_mcp().await;
                                s.plugins.close_login_and_wait(None).await;
                                #[cfg(windows)]
                                s.ime.stop_and_wait().await;
                                let res = nsh_core::element::blocking(move || {
                                    crate::engine::cloud::acp_shutdown_daemon_blocking();
                                    #[cfg(target_os = "macos")]
                                    crate::plugins::clear_all_browser_data_blocking();
                                    reset_isolated_test_data(&default_root, &active_root)
                                })
                                .await
                                .map_err(|e| e.to_string())
                                .and_then(|r| r);
                                match res {
                                    Ok(()) => {
                                        let mut fresh = crate::settings::fresh_install_preferences(true);
                                        if let Some(dir) = crate::services::directory()
                                            && let Ok(discovered) =
                                                crate::services::scan_saved_keys_in_vault(&dir, &fresh)
                                            && !discovered.is_empty()
                                        {
                                            crate::services::apply_discovered_saved_keys_initial(
                                                &mut fresh,
                                                &discovered,
                                            );
                                        }
                                        let reset_storage_res =
                                            crate::settings::reset_storage_for_factory_reset();
                                        if let Err(msg) = apply_factory_reset_after_disk_cleanup(
                                            s,
                                            fresh,
                                            reset_storage_res,
                                            crate::settings::save,
                                        ) {
                                            err_msg.try_set(msg);
                                        }
                                    }
                                    Err(err) => {
                                        s.resetting.set(false);
                                        s.resume_mcp(false);
                                        s.finish_exit();
                                        err_msg.try_set(format!("重置失败：{err}"));
                                    }
                                }
                            });
                        },
                    )
                    .h(px(26.))
                    .disabled(move || s.resetting.get()),
                )
                .child(
                    cancel_primary_button("取消", !s.preview, close)
                        .h(px(26.))
                        .disabled(move || s.resetting.get()),
                ),
        )
}

fn apply_factory_reset_after_disk_cleanup(
    s: Studio,
    fresh: crate::application::Preferences,
    reset_storage_res: Result<(), String>,
    save_fresh: impl FnOnce(&crate::application::Preferences) -> Result<(), String>,
) -> Result<(), String> {
    if let Err(err) = reset_storage_res {
        crate::dlog!("[reset] reset storage failed: {err}");
        s.resetting.set(false);
        s.resume_mcp(false);
        s.finish_exit();
        return Err(format!("重置未完成：本地设置文件重置失败（{err}），已保持只读保护"));
    }
    // 存储已安全重置后，先清空内存中的初始化错误与旧偏好再解除只读保护，避免解冻瞬间触发的 effect 回写旧配置；
    // 随后再清理历史存储键并按真实文件清理结果决定是否恢复历史可写状态。
    s.init_error.replace(None);
    s.upgrade_notice.set(false);
    s.prefs.set(fresh.clone());
    set_diagnostics_verbose(fresh.diagnostics_verbose);
    crate::settings::set_storage_corrupt_readonly(false);
    let history_reset_res = s.history.reset_all();
    s.floating.set(false);
    s.live_caption.set(String::new());
    s.translated.set(String::new());
    s.ctx_debug_open.set(false);
    crate::subtitle_overlay::hide();
    crate::recorder_overlay::hide();
    crate::indicator::finish(None);
    s.can_save.set(true);
    let _ = crate::settings::storage_remove_item("formal_pending_plugin_routes_v1");
    let save_res = save_fresh(&fresh);
    let models = engine::Models::detect(&fresh);
    crate::lexicon_panel::invalidate_binding(s, true);
    s.plugins.rescan();
    s.plugins.refresh_catalog(s);
    s.downloads.refresh_extra();
    s.installed.set(models);
    let keep_dev = cfg!(debug_assertions);
    s.developer.set(keep_dev);
    s.tools.deactivate_dev_mode();
    s.tools.clear();
    if keep_dev {
        s.tools.activate_dev_mode();
    }
    s.diag_log.set(Vec::new());
    s.diag_include_content.set(false);
    s.content_diag_until.set(None);
    s.update_gen.with(|g| *g = g.wrapping_add(1));
    s.update_check.set(UpdateSnapshot::default());
    s.lexicon.proposal.set(None);
    s.resetting.set(false);
    if let Some(v) = s.data_root_rev.try_get() {
        let _ = s.data_root_rev.try_set(v.wrapping_add(1));
    }
    s.resume_mcp(true);
    s.finish_exit();
    match (save_res, history_reset_res) {
        (Err(storage_err), Err(hist_err)) => Err(format!(
            "重置未完成：重置偏好写入失败（{storage_err}），且历史数据清理失败（{hist_err}）"
        )),
        (Err(storage_err), Ok(())) => {
            Err(format!("磁盘数据已清理，但重置偏好写入失败：{storage_err}"))
        }
        (Ok(()), Err(hist_err)) => {
            Err(format!("本地设置已重置，但历史数据重置失败：{hist_err}"))
        }
        (Ok(()), Ok(())) => {
            s.modal.set(Some(crate::onboarding::DIALOG));
            s.message.set(
                if crate::identity::IS_BETA {
                    "测试版本地数据已重置"
                } else {
                    "本地数据已重置"
                }
                .into(),
            );
            Ok(())
        }
    }
}

#[cfg(test)]
pub(crate) fn test_data_root_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sayit-nsh-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read_u16(b: &[u8], off: usize) -> u16 {
        u16::from_le_bytes([b[off], b[off + 1]])
    }
    fn read_u32(b: &[u8], off: usize) -> u32 {
        u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
    }

    fn parse_zip_entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        use flate2::read::DeflateDecoder;
        assert!(zip.len() >= 22);
        let eocd = zip.len() - 22;
        assert_eq!(read_u32(zip, eocd), 0x0605_4b50);
        let count = read_u16(zip, eocd + 10) as usize;
        let cd_size = read_u32(zip, eocd + 12) as usize;
        let cd_off = read_u32(zip, eocd + 16) as usize;
        assert_eq!(cd_off + cd_size, eocd);

        let mut pos = cd_off;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            assert_eq!(read_u32(zip, pos), 0x0201_4b50);
            let method = read_u16(zip, pos + 10);
            assert_eq!(method, 8, "ZIP entry must use Deflated compression");
            assert_eq!(read_u16(zip, pos + 14), 0x0021); // valid DOS date 1980-01-01
            let crc = read_u32(zip, pos + 16);
            let comp = read_u32(zip, pos + 20) as usize;
            let uncomp = read_u32(zip, pos + 24) as usize;
            let nlen = read_u16(zip, pos + 28) as usize;
            let local_off = read_u32(zip, pos + 42) as usize;
            let name = String::from_utf8(zip[pos + 46..pos + 46 + nlen].to_vec()).unwrap();
            pos += 46 + nlen;

            assert_eq!(read_u32(zip, local_off), 0x0403_4b50);
            assert_eq!(read_u16(zip, local_off + 8), 8);
            let lnlen = read_u16(zip, local_off + 26) as usize;
            assert_eq!(lnlen, nlen);
            let data_start = local_off + 30 + lnlen;
            let compressed = &zip[data_start..data_start + comp];
            let mut decoder = DeflateDecoder::new(compressed);
            let mut payload = Vec::new();
            decoder.read_to_end(&mut payload).unwrap();
            assert_eq!(payload.len(), uncomp);
            assert_eq!(crc32_ieee(&payload), crc);
            entries.push((name, payload));
        }
        assert_eq!(pos, eocd);
        entries
    }

    #[test]
    fn zip_diagnostic_bundle_is_valid_pkzip_filters_content_logs_and_never_includes_credentials() {
        let _serial = test_data_root_lock();
        let root = temp_dir("diagzip");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::create_dir_all(root.join("credentials")).unwrap();
        std::fs::write(root.join("logs/say-it-2026-01-01-000.jsonl"), b"ok-line").unwrap();
        std::fs::write(root.join("logs/say-it-content-2026-01-01-000.jsonl"), b"secret-live")
            .unwrap();
        std::fs::write(root.join("logs/Say-It-Content-2026-01-02-000.jsonl"), b"secret-b")
            .unwrap();
        std::fs::write(root.join("logs/unmanaged-note.txt"), b"should-not-touch").unwrap();
        std::fs::write(root.join("logs/runtime.log"), b"legacy-not-whitelisted").unwrap();
        std::fs::write(root.join("credentials/vault.enc"), b"master-secret").unwrap();

        let no_content = build_diagnostic_bundle(Some(&root), br#"{"ok":true}"#, false).unwrap();
        let parsed_nc = parse_zip_entries(&no_content);
        let names_nc: Vec<_> = parsed_nc.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names_nc,
            vec!["meta.json", "logs/say-it-2026-01-01-000.jsonl"]
        );
        assert_eq!(parsed_nc[1].1, b"ok-line");

        let with_content = build_diagnostic_bundle(Some(&root), br#"{"ok":true}"#, true).unwrap();
        let parsed_wc = parse_zip_entries(&with_content);
        assert_eq!(parsed_wc.len(), 4);
        assert!(parsed_wc
            .iter()
            .any(|(n, d)| n == "logs/say-it-content-2026-01-01-000.jsonl" && d == b"secret-live"));
        assert!(parsed_wc
            .iter()
            .any(|(n, d)| n == "logs/Say-It-Content-2026-01-02-000.jsonl" && d == b"secret-b"));
        assert!(!parsed_wc.iter().any(|(n, _)| n.contains("unmanaged-note")));
        assert!(!parsed_wc.iter().any(|(n, _)| n.contains("runtime.log")));
        assert!(!parsed_wc.iter().any(|(n, _)| n.contains("credentials")));

        assert_eq!(clear_diagnostic_logs(&root).unwrap(), 3);
        assert!(root.join("logs/unmanaged-note.txt").is_file());
        assert!(root.join("logs/runtime.log").is_file());
        assert!(root.join("credentials/vault.enc").is_file());

        // 结构化脱敏保留摘要指标并脱敏敏感键名与路径
        let sanitized = sanitize_diag_value(serde_json::json!({
            "rawText": "secret sentence",
            "apiKey": "sk-secret12345678",
            "message": "private message",
            "textChars": 15,
            "promptTokens": 128,
            "status": "ok"
        }));
        assert_eq!(sanitized["rawText"], "[redacted]");
        assert_eq!(sanitized["apiKey"], "[redacted]");
        assert_eq!(sanitized["message"], "[redacted]");
        assert_eq!(sanitized["textChars"], 15);
        assert_eq!(sanitized["promptTokens"], 128);
        assert_eq!(sanitized["status"], "ok");

        // 诊断包路径校验：拒绝非 .zip 与内部目录
        assert!(validate_diag_export_path(&root.join("out.txt"), Some(&root), None).is_err());
        assert!(validate_diag_export_path(&root.join("out.zip"), Some(&root), None).is_err());
        let outside = temp_dir("diagzip-out");
        assert!(validate_diag_export_path(&outside.join("diag.zip"), Some(&root), None).is_ok());
        let _ = std::fs::remove_dir_all(&outside);

        // 总字节上限裁剪：旧常规日志超限时删除最旧文件，且不碰正文日志与非托管 .log 文件
        let logs_dir = root.join("logs");
        std::fs::write(logs_dir.join("say-it-2026-01-01-000.jsonl"), vec![b'a'; 120]).unwrap();
        std::fs::write(logs_dir.join("say-it-2026-01-02-000.jsonl"), vec![b'b'; 120]).unwrap();
        std::fs::write(logs_dir.join("say-it-content-2026-01-01-000.jsonl"), vec![b'c'; 120]).unwrap();
        std::fs::write(logs_dir.join("runtime.log"), vec![b'd'; 200]).unwrap();
        std::fs::write(logs_dir.join("say-it-legacy.log"), vec![b'e'; 200]).unwrap();
        prune_log_category(
            &logs_dir,
            false,
            Duration::from_secs(u64::MAX),
            150,
            "say-it-2026-01-02-000.jsonl",
        );
        assert!(!logs_dir.join("say-it-2026-01-01-000.jsonl").exists());
        assert!(logs_dir.join("say-it-2026-01-02-000.jsonl").exists());
        assert!(logs_dir.join("say-it-content-2026-01-01-000.jsonl").exists());
        assert!(logs_dir.join("runtime.log").exists());
        assert!(logs_dir.join("say-it-legacy.log").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    struct RootSlotRestore(Option<PathBuf>);
    impl RootSlotRestore {
        fn capture() -> Self {
            Self(
                root_slot()
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .take(),
            )
        }
    }
    impl Drop for RootSlotRestore {
        fn drop(&mut self) {
            *root_slot().write().unwrap_or_else(|e| e.into_inner()) = self.0.take();
        }
    }

    #[test]
    fn isolated_migration_and_reset_reject_prod_nonempty_nested_and_unlock_after_restart() {
        let _serial = test_data_root_lock();
        let _restore_slot = RootSlotRestore::capture();
        let default_root = temp_dir("dataroot-src");
        let target_parent = temp_dir("dataroot-dst");
        let prod_dir = temp_dir("dataroot-prod").join("SayItData");
        std::fs::create_dir_all(&prod_dir).unwrap();
        std::fs::create_dir_all(default_root.join("credentials")).unwrap();
        std::fs::create_dir_all(default_root.join("logs")).unwrap();
        std::fs::create_dir_all(default_root.join("model-packs")).unwrap();
        std::fs::create_dir_all(default_root.join("connectors")).unwrap();
        std::fs::write(default_root.join("credentials/vault.enc"), b"keep-me").unwrap();
        std::fs::write(default_root.join("mcp-config.json"), b"{\"enabled\":true}").unwrap();
        for name in [
            crate::mcp::NSH_MCP_HISTORY_FILE,
            crate::mcp::NSH_MCP_PERSONA_FILE,
        ] {
            std::fs::write(default_root.join(name), b"{}").unwrap();
        }
        std::fs::write(default_root.join("logs/app.log"), b"hello").unwrap();
        std::fs::write(default_root.join("model-packs/m.bin"), b"weights").unwrap();
        std::fs::write(default_root.join("connectors/p.json"), b"{}").unwrap();

        // Beta 隔离模式禁止迁移到正式版目录；正式版模式允许迁移到空的 SayItData；所有模式均禁止自身子目录。
        assert!(resolve_target_root_for_mode(&prod_dir, &default_root, &default_root, true).is_err());
        if !crate::identity::IS_BETA {
            assert_eq!(
                resolve_target_root(&prod_dir, &default_root, &default_root).unwrap(),
                canonical_or_lexical(&prod_dir)
            );
        }
        let nested = default_root.join("sub");
        std::fs::create_dir_all(&nested).unwrap();
        assert!(resolve_target_root(&nested, &default_root, &default_root).is_err());

        // 禁止迁移到非空的 SayItBetaData 目录。
        let nonempty_parent = temp_dir("dataroot-nonempty");
        let nonempty_sub = nonempty_parent.join(CUSTOM_ROOT_SUBDIR);
        std::fs::create_dir_all(&nonempty_sub).unwrap();
        std::fs::write(nonempty_sub.join("other.txt"), b"existing").unwrap();
        assert!(resolve_target_root(&nonempty_parent, &default_root, &default_root).is_err());

        let stop = crate::cancellation::CancellationFlag::new(false);
        let external = target_parent.join(CUSTOM_ROOT_SUBDIR).join("external.txt");
        assert!(
            migrate_test_data_root(
                &default_root,
                &default_root,
                &target_parent,
                &stop,
                |c, t| {
                    if c == t {
                        std::fs::write(&external, b"external").unwrap();
                        stop.store(true, Ordering::Release);
                    }
                }
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&external).unwrap(), b"external");
        assert!(crate::mcp::read_enabled(&default_root));
        assert!(!crate::mcp::read_enabled(external.parent().unwrap()));
        std::fs::remove_file(external).unwrap();

        // 正常迁移创建独立的 SayItBetaData 子目录，写入归属标记，且实时切换无须重启；credentials 留在默认私有目录。
        let cancel = crate::cancellation::CancellationFlag::new(false);
        let mut last_progress = (0, 0);
        let outcome = migrate_test_data_root(
            &default_root,
            &default_root,
            &target_parent,
            &cancel,
            |c, t| {
                last_progress = (c, t);
            },
        )
        .unwrap();
        let st = outcome.status;
        assert!(st.is_custom);
        assert!(!st.restart_required);
        assert!(outcome.backup_dir.is_none());
        assert_eq!(last_progress, (4, 4));
        let expected_dst = canonical_or_lexical(&target_parent).join(CUSTOM_ROOT_SUBDIR);
        assert!(expected_dst.join("connectors").is_dir());
        assert!(crate::mcp::read_enabled(&expected_dst));
        assert!(
            expected_dst
                .join(crate::mcp::NSH_MCP_HISTORY_FILE)
                .is_file()
        );
        assert!(
            expected_dst
                .join(crate::mcp::NSH_MCP_PERSONA_FILE)
                .is_file()
        );
        assert!(expected_dst.join("logs/app.log").is_file());
        assert!(expected_dst.join("model-packs/m.bin").is_file());
        if crate::identity::IS_BETA {
            assert!(crate::mcp::verify_beta_root_marker(&expected_dst).is_ok());
        } else {
            assert!(!expected_dst.join(crate::mcp::BETA_ROOT_MARKER_FILE).exists());
        }
        assert!(!expected_dst.join("credentials").exists());
        assert!(default_root.join("credentials/vault.enc").is_file());
        // 旧目录 MCP 授权已立即撤回
        assert!(!crate::mcp::read_enabled(&default_root));
        // 自定义目录不得再嵌套迁移回 default_root 子目录
        assert!(resolve_target_root(&nested, &default_root, &expected_dst).is_err());

        let restarted = load_data_root_status(&default_root, &expected_dst);
        assert!(restarted.is_custom);
        assert!(!restarted.restart_required);
        assert!(restarted.fallback_notice.is_none());

        // 重置清理默认与自定义两处已验证归属目录的白名单数据（含 model-packs 和 connectors），保留 credentials 与 data-root.json。
        reset_isolated_test_data(&default_root, &expected_dst).unwrap();
        assert!(!expected_dst.join("model-packs").exists());
        assert!(!default_root.join("mcp-config.json").exists());
        assert!(!default_root.join("connectors").exists());
        assert!(default_root.join(POINTER_FILE).exists());
        assert!(default_root.join("credentials/vault.enc").is_file());

        // Windows 2 字符盘符预览与规范化一致
        let expected_drive = format!(r"D:\{}", CUSTOM_ROOT_SUBDIR);
        assert_eq!(preview_target_root("D:", &default_root), expected_drive);
        assert_eq!(preview_target_root(r"D:\", &default_root), expected_drive);
        #[cfg(windows)]
        assert!(normalize_user_input_path("D:").is_absolute());

        let _ = std::fs::remove_dir_all(&default_root);
        let _ = std::fs::remove_dir_all(&target_parent);
        let _ = std::fs::remove_dir_all(&nonempty_parent);
        let _ = std::fs::remove_dir_all(prod_dir.parent().unwrap());
    }

    #[test]
    fn migration_enforces_ownership_disk_space_cancel_rollback_non_destructive_restore_and_honest_reset() {
        let _serial = test_data_root_lock();
        let _restore_slot = RootSlotRestore::capture();
        let default_root = temp_dir("dataroot-policy-default");
        let custom_parent = temp_dir("dataroot-policy-custom-parent");
        let unowned_dir = temp_dir("dataroot-policy-unowned");
        let disguised_prod = temp_dir("dataroot-policy-disguised-prod");

        // 1. 业务写入守卫活跃时拒绝并发迁移（释放守卫后恢复正常）
        {
            let _writer = try_enter_data_write().expect("acquire write guard");
            let lock_attempt = MigrateLock::acquire_with_timeout(Duration::from_millis(40));
            assert!(lock_attempt.is_err(), "active writer must block migration");
        }

        // 2. Beta 隔离策略不依赖目录名黑名单：包含正式版特征文件的普通目录必须被归属校验与目标校验拒绝
        std::fs::write(disguised_prod.join("say-it-state.json"), b"{}").unwrap();
        assert!(verify_beta_owned_root(&disguised_prod, &default_root, false).is_err());
        assert!(
            resolve_target_root_for_mode(&disguised_prod, &default_root, &default_root, true)
                .is_err()
        );

        // 2b. 正式版模式通过 data-root.json 无缝沿用已有 formal SayItData 目录（含 say-it-state.json 且无 Beta 标记）
        if !crate::identity::IS_BETA {
            let formal_parent = temp_dir("dataroot-formal-custom");
            let formal_data = formal_parent.join("SayItData");
            std::fs::create_dir_all(&formal_data).unwrap();
            std::fs::write(formal_data.join("say-it-state.json"), b"{}").unwrap();
            let ptr = serde_json::to_vec_pretty(&PointerFile {
                root: formal_data.to_string_lossy().into_owned(),
            })
            .unwrap();
            std::fs::write(default_root.join(POINTER_FILE), ptr).unwrap();
            assert_eq!(
                resolve_initial_active_root(&default_root),
                canonical_or_lexical(&formal_data)
            );
            let formal_status = load_data_root_status(&default_root, &formal_data);
            assert!(formal_status.is_custom);
            assert!(!formal_status.restart_required);
            assert!(formal_status.fallback_notice.is_none());

            // 正式版 data-root.json 指向有效目录联接点/符号链接时同样沿用（对齐 v2.2.12）
            #[cfg(windows)]
            {
                let formal_junc = formal_parent.join("SayItLink");
                let ok = std::process::Command::new("cmd")
                    .args([
                        "/C",
                        "mklink",
                        "/J",
                        formal_junc.to_string_lossy().as_ref(),
                        formal_data.to_string_lossy().as_ref(),
                    ])
                    .status()
                    .is_ok_and(|s| s.success());
                if ok {
                    let jptr = serde_json::to_vec_pretty(&PointerFile {
                        root: formal_junc.to_string_lossy().into_owned(),
                    })
                    .unwrap();
                    std::fs::write(default_root.join(POINTER_FILE), jptr).unwrap();
                    let resolved = resolve_initial_active_root(&default_root);
                    assert_eq!(resolved, canonical_or_lexical(&formal_data));
                    let jstatus = load_data_root_status(&default_root, &resolved);
                    assert!(jstatus.is_custom);
                    assert!(!jstatus.restart_required);
                    assert!(jstatus.fallback_notice.is_none());
                    let _ = std::fs::remove_dir(&formal_junc);
                }
            }

            std::fs::remove_file(default_root.join(POINTER_FILE)).unwrap();
            let _ = std::fs::remove_dir_all(&formal_parent);
        }

        // 3. Beta 隔离策略下，来源不明（缺归属标记）的自定义目录在重置时绝不允许被清理任何文件
        std::fs::create_dir_all(unowned_dir.join("logs")).unwrap();
        std::fs::write(unowned_dir.join("logs/keep.log"), b"do-not-delete").unwrap();
        assert!(reset_isolated_test_data_for_mode(&default_root, &unowned_dir, true).is_err());
        assert_eq!(
            std::fs::read(unowned_dir.join("logs/keep.log")).unwrap(),
            b"do-not-delete"
        );

        // 4. 磁盘空间不足在复制前即失败，源目录与目标目录均保持原样
        std::fs::create_dir_all(default_root.join("logs")).unwrap();
        std::fs::create_dir_all(default_root.join("meetings")).unwrap();
        std::fs::write(default_root.join("logs/runtime.log"), b"log-v1").unwrap();
        std::fs::write(default_root.join("meetings/m1.wav"), b"audio-v1").unwrap();
        std::fs::write(default_root.join("subtitle-filter.json"), b"{\"enabled\":true}").unwrap();
        std::fs::write(default_root.join(crate::history_db::HISTORY_DB_FILE), b"sqlite-beta-v1").unwrap();
        std::fs::write(default_root.join(crate::history_db::HISTORY_DB_WAL_FILE), b"wal-v1").unwrap();
        std::fs::write(default_root.join(crate::history_db::HISTORY_DB_SHM_FILE), b"shm-v1").unwrap();
        let cancel = crate::cancellation::CancellationFlag::new(false);
        let low_space = migrate_test_data_root_impl(
            &default_root,
            &default_root,
            &custom_parent,
            &cancel,
            MigrationFaults {
                free_bytes: Some(1024),
                fail_after_files: None,
            },
            |_, _| {},
        );
        assert!(low_space.is_err());
        assert!(!custom_parent.join(CUSTOM_ROOT_SUBDIR).exists());
        assert!(!default_root.join(POINTER_FILE).exists());

        // 5. 复制中途失败回滚：清理新建文件与目录，保留源数据且指针未改
        let mid_fail = migrate_test_data_root_impl(
            &default_root,
            &default_root,
            &custom_parent,
            &cancel,
            MigrationFaults {
                free_bytes: None,
                fail_after_files: Some(1),
            },
            |_, _| {},
        );
        assert!(mid_fail.is_err());
        assert!(!custom_parent.join(CUSTOM_ROOT_SUBDIR).exists());
        assert!(!default_root.join(POINTER_FILE).exists());
        assert_eq!(
            std::fs::read(default_root.join("logs/runtime.log")).unwrap(),
            b"log-v1"
        );

        // 6. 复制进行中（已复制第 1 个文件后）用户取消迁移：立即中止并完整回滚已复制产物
        let mid_cancel = crate::cancellation::CancellationFlag::new(false);
        let mut saw_first_file = false;
        let cancelled_res = migrate_test_data_root(
            &default_root,
            &default_root,
            &custom_parent,
            &mid_cancel,
            |copied, _| {
                if copied >= 1 {
                    saw_first_file = true;
                    mid_cancel.store(true, Ordering::Release);
                }
            },
        );
        assert!(saw_first_file, "should have copied at least one file before cancel");
        assert!(cancelled_res.is_err());
        assert!(!custom_parent.join(CUSTOM_ROOT_SUBDIR).exists());
        assert!(!default_root.join(POINTER_FILE).exists());

        // 7. 正常迁移至自定义目录并产生新数据，同时在默认目录留下旧数据 -> 恢复默认目录时先测试中断回滚，再测试无损备份恢复
        let migrated = migrate_test_data_root(
            &default_root,
            &default_root,
            &custom_parent,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        let custom_dir = migrated.status.configured_root.clone();
        assert_eq!(
            std::fs::read(custom_dir.join(crate::history_db::HISTORY_DB_FILE)).unwrap(),
            b"sqlite-beta-v1",
            "history.sqlite3 must migrate cleanly instead of triggering production guard"
        );
        assert_eq!(
            resolve_initial_active_root(&default_root),
            canonical_or_lexical(&custom_dir),
            "restarting with history.sqlite3 in custom dir must keep custom root"
        );
        std::fs::create_dir_all(custom_dir.join("logs")).unwrap();
        std::fs::create_dir_all(default_root.join("logs")).unwrap();
        std::fs::write(custom_dir.join("logs/runtime.log"), b"log-v2-from-custom").unwrap();
        std::fs::write(default_root.join("logs/runtime.log"), b"old-default-precious").unwrap();

        // 7a. 恢复默认目录中途失败 -> 必须把 default_root 原有文件完好恢复到原位
        let restore_fail = migrate_test_data_root_impl(
            &default_root,
            &custom_dir,
            &default_root,
            &cancel,
            MigrationFaults {
                free_bytes: None,
                fail_after_files: Some(2),
            },
            |_, _| {},
        );
        assert!(restore_fail.is_err());
        assert_eq!(
            std::fs::read(default_root.join("logs/runtime.log")).unwrap(),
            b"old-default-precious",
            "failed restore-to-default must restore original default file"
        );
        assert!(default_root.join(POINTER_FILE).is_file());

        // 7b. 恢复默认目录成功 -> 新数据成为生效文件，原默认目录同名旧文件无损备份在 migrated-backups/，绝不静默覆盖
        let restored = migrate_test_data_root(
            &default_root,
            &custom_dir,
            &default_root,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert!(!restored.status.is_custom);
        assert!(!default_root.join(POINTER_FILE).exists());
        assert_eq!(
            std::fs::read(default_root.join("logs/runtime.log")).unwrap(),
            b"log-v2-from-custom"
        );
        let backup_dir = restored
            .backup_dir
            .expect("restore-to-default must preserve pre-existing files in backup dir");
        assert_eq!(
            std::fs::read(backup_dir.join("logs/runtime.log")).unwrap(),
            b"old-default-precious"
        );

        // 7c. 外置自定义目录失效后启动自动回退默认目录：UI 不得被永久锁定，且可直接恢复默认清理失效指针
        let missing_dir = custom_parent.join("unplugged-drive").join(CUSTOM_ROOT_SUBDIR);
        let stale_ptr = serde_json::to_vec_pretty(&PointerFile {
            root: missing_dir.to_string_lossy().into_owned(),
        })
        .unwrap();
        std::fs::write(default_root.join(POINTER_FILE), stale_ptr).unwrap();
        let fallback_status = load_data_root_status(&default_root, &default_root);
        assert!(fallback_status.is_custom);
        assert!(!fallback_status.restart_required, "fallback to default must not lock UI");
        assert!(fallback_status.fallback_notice.is_some());
        let cleaned = migrate_test_data_root(
            &default_root,
            &default_root,
            &default_root,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert!(!cleaned.status.is_custom);
        assert!(cleaned.status.fallback_notice.is_none());
        assert!(!default_root.join(POINTER_FILE).exists());

        // 8. Windows NTFS 目录联接点（junction）自身及作为祖先路径时必须被拒绝
        #[cfg(windows)]
        {
            let junc_real = temp_dir("dataroot-policy-junc-real");
            let junc_host = temp_dir("dataroot-policy-junc-host");
            let junc_link = junc_host.join("junc");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    junc_link.to_string_lossy().as_ref(),
                    junc_real.to_string_lossy().as_ref(),
                ])
                .status();
            if status.is_ok_and(|s| s.success()) {
                assert!(resolve_target_root(&junc_link, &default_root, &default_root).is_err());
                let child_in_junc = junc_link.join("child");
                std::fs::create_dir_all(&child_in_junc).unwrap();
                assert!(resolve_target_root(&child_in_junc, &default_root, &default_root).is_err());
                let _ = std::fs::remove_dir(&junc_link);
            }
            let _ = std::fs::remove_dir_all(&junc_real);
            let _ = std::fs::remove_dir_all(&junc_host);
        }

        // 9. 实时切换验证：进程内 cached_effective_data_dir 立即指向新目录，无重启分裂窗口
        let live_parent = temp_dir("dataroot-policy-live-parent");
        commit_active_root(canonical_or_lexical(&default_root));
        let live_out = migrate_test_data_root(
            &default_root,
            &default_root,
            &live_parent,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert!(!live_out.status.restart_required);
        assert_eq!(live_out.status.active_root, live_out.status.configured_root);
        assert_eq!(
            cached_effective_data_dir().as_deref(),
            Some(live_out.status.configured_root.as_path())
        );

        // 10. 重置前探测 storage.json 可写性：若 storage.json 只读，必须在删除任何磁盘文件前失败
        let storage_path = default_root.join("storage.json");
        std::fs::write(&storage_path, b"{}").unwrap();
        let mut perms = std::fs::metadata(&storage_path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&storage_path, perms).unwrap();
        assert!(reset_isolated_test_data(&default_root, &live_out.status.configured_root).is_err());
        assert!(
            live_out.status.configured_root.join("logs/runtime.log").is_file(),
            "read-only storage.json must abort reset before deleting files"
        );
        let mut perms = std::fs::metadata(&storage_path).unwrap().permissions();
        perms.set_readonly(false);
        std::fs::set_permissions(&storage_path, perms).unwrap();

        reset_isolated_test_data(&default_root, &live_out.status.configured_root).unwrap();
        assert_eq!(
            cached_effective_data_dir().as_deref(),
            Some(live_out.status.configured_root.as_path())
        );
        let _ = std::fs::remove_dir_all(&live_parent);

        let _ = std::fs::remove_dir_all(&default_root);
        let _ = std::fs::remove_dir_all(&custom_parent);
        let _ = std::fs::remove_dir_all(&unowned_dir);
        let _ = std::fs::remove_dir_all(&disguised_prod);
    }

    #[test]
    fn wire_release_info_sanitizes_date_and_non_https_release_url() {
        let valid = crate::engine::cloud::wire::WireAvailableUpdate {
            product_id: NSH_UPDATER_PRODUCT_ID.into(),
            channel: NSH_UPDATER_CHANNEL.into(),
            version: "2.3.0-beta.1".into(),
            tag: "v2.3.0-beta.1".into(),
            pub_date: "2026-12-18T10:00:00Z".into(),
            prerelease: true,
            notes: "  更新内容  ".into(),
            release_url: "https://github.com/henjicc/say-it/releases/tag/v2.3.0-beta.1".into(),
            filename: "SayIt-NSH-Beta_2.3.0-beta.1_x64-setup.exe".into(),
            size_bytes: 1024,
            sha256: "0".repeat(64),
            urls: vec![],
        };
        let info = wire_to_release_info(&valid);
        assert_eq!(info.version, "2.3.0-beta.1");
        assert_eq!(info.published_at, "2026-12-18");
        assert_eq!(info.body, "更新内容");
        assert_eq!(info.html_url, valid.release_url);

        let mut bad_url = valid;
        bad_url.release_url = "http://insecure.invalid/release".into();
        assert_eq!(wire_to_release_info(&bad_url).html_url, RELEASES_PAGE);
    }

    #[test]
    fn diagnostic_summary_redacts_device_paths_and_excludes_user_text() {
        let mut prefs = application::Preferences::default();
        prefs.hotwords.push(application::Hotword {
            text: "SECRET_HOTWORD_XYZ".into(),
            weight: 4,
        });
        prefs.context = "SECRET_CONTEXT_ABC".into();
        let stat = crate::engine::LocalAsrLoadStat {
            model_name: "Qwen3-ASR-0.6B".into(),
            device_name: format!(r"Vulkan0 (C:\{}\{}\driver)", "Users", "example"),
            on_gpu: true,
            load_model_ms: 420,
            warmup_ms: 180,
        };
        let summary = format_diagnostic_summary(&prefs, Some(&stat));
        assert!(summary.contains("SayIt 诊断摘要"));
        assert_eq!(summary.contains("NSH Beta"), crate::identity::IS_BETA);
        assert!(summary.contains("Qwen3-ASR-0.6B"));
        assert!(summary.contains("加载耗时 420 ms，预热 180 ms"));
        assert!(summary.contains(r"C:\Users\<user>\driver"));
        assert!(!summary.contains("SECRET_HOTWORD_XYZ"));
        assert!(!summary.contains("SECRET_CONTEXT_ABC"));
    }

    #[test]
    fn nsh_updater_guards_block_wrong_product_channel_asset_and_disabled_install() {
        let ext = expected_installer_ext();
        let valid_beta_name = format!("SayIt-NSH-Beta_0.1.0_x64-setup{ext}");
        let prod_name = format!("SayIt_2.2.9_x64-setup{ext}");

        assert!(validate_nsh_asset_ownership(
            NSH_UPDATER_PRODUCT_ID,
            NSH_UPDATER_CHANNEL,
            &valid_beta_name
        )
        .is_ok());
        // 错误产品 ID
        assert!(validate_nsh_asset_ownership(
            "com.henjicc.sayit",
            NSH_UPDATER_CHANNEL,
            &valid_beta_name
        )
        .is_err());
        // 错误通道（正式版 stable / beta 通道不得用于原生测试版）
        assert!(validate_nsh_asset_ownership(
            NSH_UPDATER_PRODUCT_ID,
            "stable",
            &valid_beta_name
        )
        .is_err());
        assert!(validate_nsh_asset_ownership(
            NSH_UPDATER_PRODUCT_ID,
            "beta",
            &valid_beta_name
        )
        .is_err());
        // 错误资产（正式版安装包名称不得被原生测试版接受）
        assert!(validate_nsh_asset_ownership(
            NSH_UPDATER_PRODUCT_ID,
            NSH_UPDATER_CHANNEL,
            &prod_name
        )
        .is_err());
        // 路径穿越资产
        assert!(validate_nsh_asset_ownership(
            NSH_UPDATER_PRODUCT_ID,
            NSH_UPDATER_CHANNEL,
            &format!("../{valid_beta_name}")
        )
        .is_err());

        // 原生测试版尚未建立独立发布通道前，下载与安装调用链全部硬拒绝（含旧缓存正式版安装包）。
        let dir = std::env::temp_dir().join(format!("sayit-nsh-upd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(&prod_name), b"prod-cached").unwrap();
        std::fs::write(dir.join(&valid_beta_name), b"beta-cached").unwrap();
        let wire_prod = crate::engine::cloud::wire::WireAvailableUpdate {
            product_id: "com.henjicc.sayit".into(),
            channel: "stable".into(),
            version: "2.3.0".into(),
            filename: prod_name.clone(),
            size_bytes: 11,
            sha256: "a".repeat(64),
            ..Default::default()
        };
        assert!(validate_nsh_update_download(&wire_prod).is_err());
        assert!(validate_nsh_update_install(
            NSH_UPDATER_PRODUCT_ID,
            &dir,
            &prod_name,
            11,
            &"a".repeat(64)
        )
        .is_err());
        assert!(validate_nsh_update_install(
            NSH_UPDATER_PRODUCT_ID,
            &dir,
            &valid_beta_name,
            11,
            &"a".repeat(64)
        )
        .is_err());

        if crate::identity::IS_BETA {
            // 测试版隔离模式：版本号与产品身份不得冒用正式版 tauri.conf.json。
            assert_eq!(crate::ID, NSH_UPDATER_PRODUCT_ID);
            assert!(app_version().contains("nsh-beta"));
            assert_ne!(app_version(), parity_base_version());
            assert!(validate_update_download(&wire_prod).is_err());
        } else {
            // 正式版模式：对齐正式产品身份与版本号，允许官方安装包通过校验，并拦截测试版隔离资产。
            assert_eq!(crate::ID, "com.henjicc.sayit");
            assert_eq!(app_version(), parity_base_version());
            assert!(validate_asset_ownership("com.henjicc.sayit", "stable", &prod_name).is_ok());
            assert!(validate_asset_ownership("com.henjicc.sayit", "beta", &prod_name).is_ok());
            assert!(
                validate_asset_ownership("com.henjicc.sayit", "stable", &valid_beta_name).is_err()
            );
            assert!(
                validate_asset_ownership(NSH_UPDATER_PRODUCT_ID, "stable", &prod_name).is_err()
            );
            assert!(validate_update_download(&wire_prod).is_ok());
            assert!(
                validate_update_install(
                    "com.henjicc.sayit",
                    &dir,
                    &prod_name,
                    11,
                    &"a".repeat(64)
                )
                .is_ok()
            );
            assert!(
                validate_update_install(
                    "com.henjicc.sayit",
                    &dir,
                    &valid_beta_name,
                    11,
                    &"a".repeat(64)
                )
                .is_err()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redact_diag_line_masks_query_keys_basic_auth_and_jwt() {
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let raw = format!(
            "GET https://api.example.com/v1?key=secretKey99&api_key=myApiKey123&access_token=tok_abc987654 | Authorization: Basic dXNlcjpwYXNzMTIzNA== | jwt={jwt}"
        );
        let cleaned = redact_diag_line(&raw);
        assert!(!cleaned.contains("secretKey99"), "{cleaned}");
        assert!(!cleaned.contains("myApiKey123"), "{cleaned}");
        assert!(!cleaned.contains("tok_abc987654"), "{cleaned}");
        assert!(!cleaned.contains("dXNlcjpwYXNzMTIzNA=="), "{cleaned}");
        assert!(!cleaned.contains("SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"), "{cleaned}");
        assert!(cleaned.contains("?key=***"), "{cleaned}");
        assert!(cleaned.contains("api_key=***"), "{cleaned}");
        assert!(cleaned.contains("access_token=***"), "{cleaned}");
        assert!(cleaned.contains("Basic ***"), "{cleaned}");
    }

    #[test]
    fn validate_update_install_for_channel_enforces_real_channel() {
        let ext = expected_installer_ext();
        let prod_name = format!("SayIt_2.2.12_x64-setup{ext}");
        let dir = temp_dir("upd-channel");
        std::fs::write(dir.join(&prod_name), b"installer-bytes").unwrap();
        if !crate::identity::IS_BETA {
            assert!(
                validate_update_install_for_channel(
                    "com.henjicc.sayit",
                    "beta",
                    &dir,
                    &prod_name,
                    15,
                    &"b".repeat(64)
                )
                .is_ok()
            );
            assert!(
                validate_update_install_for_channel(
                    "com.henjicc.sayit",
                    "nightly",
                    &dir,
                    &prod_name,
                    15,
                    &"b".repeat(64)
                )
                .is_err()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_plugin_markers_migrate_with_data_dir_and_formal_artifacts_delete_on_reset() {
        let _serial = test_data_root_lock();
        let _restore_slot = RootSlotRestore::capture();
        let default_root = temp_dir("dataroot-disabled-default");
        let target_parent = temp_dir("dataroot-disabled-custom");
        std::fs::create_dir_all(default_root.join("credentials")).unwrap();
        std::fs::write(default_root.join("credentials/vault.enc"), b"keep-vault").unwrap();
        std::fs::write(default_root.join("disabled-official.demo"), b"").unwrap();

        let cancel = crate::cancellation::CancellationFlag::new(false);
        let outcome = migrate_test_data_root(
            &default_root,
            &default_root,
            &target_parent,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        let custom_dir = outcome.status.configured_root.clone();
        assert!(custom_dir.join("disabled-official.demo").is_file());
        assert!(!default_root.join("disabled-official.demo").exists());

        // 恢复默认目录时，旧默认目录遗留的 disabled-stale 被安全备份而非复活。
        std::fs::write(default_root.join("disabled-stale"), b"").unwrap();
        let restored = migrate_test_data_root(
            &default_root,
            &custom_dir,
            &default_root,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert!(default_root.join("disabled-official.demo").is_file());
        assert!(!default_root.join("disabled-stale").exists());
        assert!(
            restored
                .backup_dir
                .as_ref()
                .is_some_and(|dir| dir.join("disabled-stale").is_file())
        );

        // 正式版重置：清理所有正式版残留隐私与升级文件以及 disabled-*，保留 credentials/ 与 data-root.json。
        let reset_default = temp_dir("reset-formal-default");
        let reset_active = temp_dir("reset-formal-active");
        std::fs::create_dir_all(reset_default.join("credentials")).unwrap();
        std::fs::write(reset_default.join("credentials/vault.enc"), b"keep-vault").unwrap();
        std::fs::write(
            reset_default.join(POINTER_FILE),
            serde_json::to_vec(&PointerFile {
                root: reset_active.to_string_lossy().into_owned(),
            })
            .unwrap(),
        )
        .unwrap();
        for name in [
            "say-it-state.json",
            "say-it-state.json.bak",
            "history.sqlite3.pre-native-upgrade.bak",
            "history.sqlite3.pre-native-upgrade.bak-wal",
            "model-hashes.json",
            "disabled-official.demo",
        ] {
            std::fs::write(reset_active.join(name), b"sensitive").unwrap();
            std::fs::write(reset_default.join(name), b"sensitive-default").unwrap();
        }
        reset_isolated_test_data_for_mode(&reset_default, &reset_active, false).unwrap();
        for name in [
            "say-it-state.json",
            "say-it-state.json.bak",
            "history.sqlite3.pre-native-upgrade.bak",
            "history.sqlite3.pre-native-upgrade.bak-wal",
            "model-hashes.json",
            "disabled-official.demo",
        ] {
            assert!(!reset_active.join(name).exists(), "{name} should be removed from active");
            assert!(!reset_default.join(name).exists(), "{name} should be removed from default");
        }
        assert!(reset_default.join("credentials/vault.enc").is_file());
        assert!(reset_default.join(POINTER_FILE).is_file());

        // 指向外部文件的符号链接不得被跟踪或破坏原文件。
        let outside = temp_dir("reset-formal-outside");
        let target_secret = outside.join("precious.json");
        std::fs::write(&target_secret, b"keep-outside").unwrap();
        let link_state = reset_active.join("say-it-state.json");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&target_secret, &link_state).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&target_secret, &link_state).is_ok();
        #[cfg(not(any(unix, windows)))]
        let linked = false;
        if linked {
            reset_isolated_test_data_for_mode(&reset_default, &reset_active, false).unwrap();
            assert_eq!(std::fs::read(&target_secret).unwrap(), b"keep-outside");
            assert!(std::fs::symlink_metadata(&link_state).is_ok());
            let _ = std::fs::remove_file(&link_state);
        }

        let _ = std::fs::remove_dir_all(&outside);
        let _ = std::fs::remove_dir_all(&default_root);
        let _ = std::fs::remove_dir_all(&target_parent);
        let _ = std::fs::remove_dir_all(&reset_default);
        let _ = std::fs::remove_dir_all(&reset_active);

        // Beta 隔离模式重置清理通用白名单文件（含 model-hashes.json），绝不得删除正式版残留文件（即使不含 say-it-state.json）。
        let beta_dir = temp_dir("reset-beta-preserve-formal");
        for name in [
            "say-it-state.json.bak",
            "history.sqlite3.pre-native-upgrade.bak",
            "history.sqlite3.pre-native-upgrade.bak-wal",
        ] {
            std::fs::write(beta_dir.join(name), b"keep-formal").unwrap();
        }
        std::fs::write(beta_dir.join("subtitle-filter.json"), b"remove-common").unwrap();
        std::fs::write(beta_dir.join("model-hashes.json"), b"remove-common").unwrap();
        clean_whitelisted_entries(&beta_dir, true, true).unwrap();
        assert!(!beta_dir.join("subtitle-filter.json").exists());
        assert!(!beta_dir.join("model-hashes.json").exists());
        for name in [
            "say-it-state.json.bak",
            "history.sqlite3.pre-native-upgrade.bak",
            "history.sqlite3.pre-native-upgrade.bak-wal",
        ] {
            assert!(
                beta_dir.join(name).is_file(),
                "beta_isolated must not remove formal file {name}"
            );
        }
        let _ = std::fs::remove_dir_all(&beta_dir);
    }

    #[test]
    fn effective_beta_channel_highlights_prerelease_auto_as_beta() {
        assert!(is_effective_beta_channel("beta", "2.3.0"));
        assert!(is_effective_beta_channel("beta", "2.3.0-beta.1"));
        assert!(!is_effective_beta_channel("stable", "2.3.0-beta.1"));
        assert!(!is_effective_beta_channel("stable", "2.3.0"));
        assert!(is_effective_beta_channel("auto", "2.3.0-beta.1"));
        assert!(!is_effective_beta_channel("auto", "2.3.0"));
        assert!(is_effective_beta_channel("", "2.3.0-rc.1"));
        assert!(!is_effective_beta_channel("", "2.3.0"));
    }

    #[test]
    fn updater_channel_switch_manual_unignore_catalog_errors_and_download_guard() {
        let _serial = test_data_root_lock();
        let mut prefs = crate::application::UpdaterPrefs::default();
        assert_eq!(prefs.channel, "auto");
        prefs.ignored_app_version = "2.4.0".into();
        prefs.dismissed_update_signature = "app:2.4.0".into();

        // auto 默认态下在正式版点击已高亮的「正式版」不应误清忽略或触发重检
        assert!(!apply_channel_change(&mut prefs, "2.3.0", false));
        assert_eq!(prefs.channel, "stable");
        assert_eq!(prefs.ignored_app_version, "2.4.0");
        assert_eq!(prefs.dismissed_update_signature, "app:2.4.0");

        // 真正切换到测试版：清空旧通道忽略与已阅签名，返回 true 触发重检
        assert!(apply_channel_change(&mut prefs, "2.3.0", true));
        assert_eq!(prefs.channel, "beta");
        assert!(prefs.ignored_app_version.is_empty());
        assert!(prefs.dismissed_update_signature.is_empty());

        // 忽略某版本后，手动检查发现该版本时解除忽略使其重新可见
        prefs.ignored_app_version = "2.4.0-beta.1".into();
        prefs.dismissed_update_signature = "app:2.4.0-beta.1".into();
        assert!(!unignore_version_on_manual_check(&mut prefs, "2.4.0-beta.2"));
        assert_eq!(prefs.ignored_app_version, "2.4.0-beta.1");
        assert!(unignore_version_on_manual_check(&mut prefs, "2.4.0-beta.1"));
        assert!(prefs.ignored_app_version.is_empty());
        assert!(prefs.dismissed_update_signature.is_empty());

        // 手动检查汇总主程序/模型/插件目录错误
        assert_eq!(
            combine_manual_update_errors("", "模型目录拉取失败", "插件目录超时", false),
            "模型目录拉取失败；插件目录超时"
        );
        assert_eq!(
            combine_manual_update_errors("网络错误", "", "", true),
            "网络错误；检查更新超时，请稍后重试"
        );
        assert_eq!(
            combine_manual_update_errors("", "模型目录拉取失败", "", true),
            "模型目录拉取失败；检查更新超时，请稍后重试"
        );
        assert_eq!(combine_manual_update_errors("", "", "", false), "");

        // 下载更新与迁移/重置数据互斥（复用现有 DATA_ROOT_GATE 写入守卫）
        {
            let _lock = MigrateLock::acquire_with_timeout(Duration::from_millis(50))
                .expect("acquire migrate lock");
            let err = try_enter_data_write()
                .err()
                .expect("迁移锁持有期间应阻止写入");
            assert!(err.contains("迁移或重置"));
        }
        assert!(try_enter_data_write().is_ok());
    }

    #[test]
    fn parse_release_notes_formats_headings_bullets_inline_and_paragraphs() {
        let md = "\r\n## v2.3.0 架构大升级\r\n\r\n### **核心亮点**\r\n- **原生渲染**：全面迁移至 `nsh` 引擎，修复 `INTERNAL_EXTRA_INFO` 截断\r\n  * 子项：支持 **多屏 `DPI`** 自适应\r\n\r\n\r\n普通段落保留**加粗**文字与未闭合 **标记。\r\n\r\n";
        let blocks = parse_release_notes(md);
        assert_eq!(
            blocks,
            vec![
                ReleaseNoteBlock::Heading {
                    level: 2,
                    text: "v2.3.0 架构大升级".into(),
                },
                ReleaseNoteBlock::Blank,
                ReleaseNoteBlock::Heading {
                    level: 3,
                    text: "核心亮点".into(),
                },
                ReleaseNoteBlock::Bullet {
                    indent: 0,
                    text: "原生渲染：全面迁移至 nsh 引擎，修复 INTERNAL_EXTRA_INFO 截断".into(),
                },
                ReleaseNoteBlock::Bullet {
                    indent: 1,
                    text: "子项：支持 多屏 DPI 自适应".into(),
                },
                ReleaseNoteBlock::Blank,
                ReleaseNoteBlock::Paragraph("普通段落保留加粗文字与未闭合 **标记。".into()),
            ]
        );
        assert!(parse_release_notes("  \r\n \n ").is_empty());
        assert_eq!(
            strip_inline_markdown("保留 `a**b**c` 与 **粗体 `code`**"),
            "保留 a**b**c 与 粗体 code"
        );
    }

    #[test]
    fn diagnostics_verbose_gates_debug_disk_events_while_keeping_info() {
        assert_eq!(diag_event_level("task", "start page=听写 activity=Mic"), "debug");
        assert_eq!(
            diag_event_level("file_asr", "waveform duration_ms=1000 peaks=10 elapsed_ms=5"),
            "debug"
        );
        assert_eq!(diag_event_level("task", "complete page=听写 chars=12"), "info");
        assert_eq!(diag_event_level("meeting", "end status=失败 err=无设备"), "info");
        assert_eq!(
            diag_event_level("delivery", "clipboard_fallback reason=uia"),
            "info"
        );

        assert!(!should_write_disk_diag("debug", false));
        assert!(should_write_disk_diag("debug", true));
        assert!(should_write_disk_diag("info", false));
        assert!(should_write_disk_diag("info", true));
    }

    #[test]
    fn factory_reset_aborts_and_keeps_readonly_protection_when_storage_reset_fails() {
        let _serial = test_data_root_lock();
        struct CorruptGuard(bool);
        impl Drop for CorruptGuard {
            fn drop(&mut self) {
                crate::settings::set_storage_corrupt_readonly(self.0);
            }
        }
        let prev_corrupt = crate::settings::is_storage_corrupt_readonly();
        let _corrupt_guard = CorruptGuard(prev_corrupt);

        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, std::sync::atomic::Ordering::Release);
        #[component]
        fn ResetAbortProbe() -> impl IntoElement {
            let s = Studio::new(false);
            crate::settings::set_storage_corrupt_readonly(true);
            s.init_error
                .replace(Some("本地设置文件已损坏，已进入只读保护".into()));
            s.can_save.set(false);
            s.resetting.set(true);
            let mut save_called = false;
            let err = apply_factory_reset_after_disk_cleanup(
                s,
                crate::application::Preferences::default(),
                Err("storage.json 被占用".into()),
                |_| {
                    save_called = true;
                    Ok(())
                },
            )
            .expect_err("存储重置失败时必须中止并返回错误");
            assert!(err.contains("只读保护"));
            assert!(err.contains("storage.json 被占用"));
            assert!(!save_called);
            assert!(!s.resetting.get_untracked());
            assert!(!s.can_save.get_untracked());
            assert!(s.init_error.with(|e| e.is_some()));
            assert!(crate::settings::is_storage_corrupt_readonly());
            assert!(!s.history.is_writable_untracked());
            FINISHED.store(true, std::sync::atomic::Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<ResetAbortProbe>(|| ()));
        core.commit().expect("存储重置失败保护验证");
        assert!(FINISHED.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn legacy_rollback_constants_validation_and_sha256_verification() {
        let win = crate::identity::LEGACY_ROLLBACK_WINDOWS;
        let mac = crate::identity::LEGACY_ROLLBACK_MACOS;
        assert_eq!(win.version, "2.2.12");
        assert_eq!(win.tag, "v2.2.12");
        assert_eq!(win.filename, "SayIt_2.2.12_x64-setup.exe");
        assert_eq!(win.size_bytes, 38_978_205);
        assert_eq!(
            win.sha256,
            "8c58bb3bce64ba9699801e3e90fe7029f0ea4c6d0e24dd2968ff3173bc35e314"
        );
        assert_eq!(win.urls.len(), 2);
        assert!(win.urls[0].starts_with("https://cnb.cool/henjicc/say-it/-/releases/download/v2.2.12/"));
        assert!(win.urls[1].starts_with("https://github.com/henjicc/say-it/releases/download/v2.2.12/"));

        assert_eq!(mac.version, "2.2.12");
        assert_eq!(mac.tag, "v2.2.12");
        assert_eq!(mac.filename, "SayIt_2.2.12_arm64.dmg");
        assert_eq!(mac.size_bytes, 38_092_126);
        assert_eq!(
            mac.sha256,
            "6b33b7ebe19b57bd3f9b255ed2a0d29fa4e231ce8a6f943ba3e1cfc91076eb02"
        );
        assert_eq!(mac.urls.len(), 2);
        assert!(mac.urls[0].starts_with("https://cnb.cool/henjicc/say-it/-/releases/download/v2.2.12/"));
        assert!(mac.urls[1].starts_with("https://github.com/henjicc/say-it/releases/download/v2.2.12/"));

        if crate::identity::IS_BETA {
            assert!(legacy_rollback_wire_update().is_err());
        } else {
            let wire = legacy_rollback_wire_update().expect("formal build should construct v2.2.12 wire update");
            assert_eq!(wire.version, "2.2.12");
            assert_eq!(wire.channel, "stable");
            assert!(validate_update_download(&wire).is_ok());

            // 校验本地缓存安装包 SHA-256（仅使用临时目录与编造字节，绝不启动安装器）。
            use sha2::{Digest, Sha256};
            let dir = temp_dir("rollback-sha256");
            let payload = b"fabricated-v2.2.12-installer-payload";
            let file_path = dir.join(&wire.filename);
            std::fs::write(&file_path, payload).unwrap();
            let mut hasher = Sha256::new();
            hasher.update(payload);
            let digest = hasher.finalize();
            let mut expected_sha = String::with_capacity(64);
            for b in digest {
                use std::fmt::Write as _;
                let _ = write!(&mut expected_sha, "{b:02x}");
            }
            let verified = verify_downloaded_installer_file(
                &wire.product_id,
                &wire.channel,
                &dir,
                &wire.filename,
                payload.len() as u64,
                &expected_sha,
            )
            .expect("matching sha256 and size must pass");
            assert_eq!(verified, file_path);

            let bad_sha = "0".repeat(64);
            assert!(
                verify_downloaded_installer_file(
                    &wire.product_id,
                    &wire.channel,
                    &dir,
                    &wire.filename,
                    payload.len() as u64,
                    &bad_sha,
                )
                .is_err(),
                "tampered sha256 must be rejected"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn rollback_blocker_blocks_active_tasks_updates_migration_and_reset() {
        let _serial = test_data_root_lock();
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, std::sync::atomic::Ordering::Release);
        #[component]
        fn RollbackBlockerProbe() -> impl IntoElement {
            let s = Studio::new(false);
            if !crate::identity::IS_BETA && crate::identity::legacy_rollback_asset().is_some() {
                assert!(!rollback_blocked(s));
                assert!(rollback_blocker(s).is_none());

                s.busy.set(Some((Page::Dictation, Activity::Mic)));
                assert!(rollback_blocked(s));
                assert!(rollback_blocker(s).is_some());
                s.busy.set(None);
                assert!(!rollback_blocked(s));

                s.file_busy.set(Some(Page::Transcript));
                assert!(rollback_blocked(s));
                s.file_busy.set(None);

                s.summary_busy.set(true);
                assert!(rollback_blocked(s));
                s.summary_busy.set(false);

                s.update_check.update(|u| u.downloading = true);
                assert!(rollback_blocked(s));
                s.update_check.update(|u| u.downloading = false);

                s.update_check.update(|u| u.rollback.downloading = true);
                assert!(rollback_blocked(s));
                assert!(migration_blocker(s).is_some());
                s.update_check.update(|u| u.rollback.downloading = false);

                s.migrating_data_root.set(true);
                assert!(rollback_blocked(s));
                s.migrating_data_root.set(false);

                s.resetting.set(true);
                assert!(rollback_blocked(s));
                s.resetting.set(false);

                {
                    let _lock = MigrateLock::acquire_with_timeout(Duration::from_millis(50))
                        .expect("acquire migrate lock");
                    assert!(rollback_blocked(s));
                    assert!(rollback_blocker(s).is_some());
                }
                assert!(!rollback_blocked(s));
            }
            FINISHED.store(true, std::sync::atomic::Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<RollbackBlockerProbe>(|| ()));
        core.commit().expect("回退阻塞状态验证");
        assert!(FINISHED.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn legacy_upgrade_and_native_writes_preserve_say_it_state_bytes_and_legacy_history_columns() {
        let _serial = test_data_root_lock();
        let _restore_slot = RootSlotRestore::capture();
        struct EnvGuard(Option<std::ffi::OsString>);
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(prev) => unsafe { std::env::set_var("SAYIT_DATA_DIR", prev) },
                    None => unsafe { std::env::remove_var("SAYIT_DATA_DIR") },
                }
            }
        }
        let dir = temp_dir("rollback-compat");
        let _env_guard = EnvGuard(std::env::var_os("SAYIT_DATA_DIR"));
        unsafe { std::env::set_var("SAYIT_DATA_DIR", &dir) };
        swap_active_root_for_test(Some(dir.clone()));

        // 1. 写入带自定义缩进与字段顺序的编造旧版 say-it-state.json，验证新版迁移与写设置后逐字节不变。
        let legacy_state_path = dir.join("say-it-state.json");
        let legacy_state_bytes = b"{\n  \"app_settings\": {\n    \"schemaVersion\": 11,\n    \"uiPrefs\": { \"locale\": \"zh-Hans\", \"proMode\": false },\n    \"dictationPrefs\": { \"smartProcessingEnabled\": true }\n  },\n  \"dictation\": { \"inject_method\": \"paste\" },\n  \"custom_legacy_marker\": \"keep-exact-bytes\"\n}\n".to_vec();
        std::fs::write(&legacy_state_path, &legacy_state_bytes).unwrap();

        // 2. 创建旧版 v2.2.12 history.sqlite3 并插入一条编造的旧历史记录。
        let db_path = dir.join(crate::history_db::HISTORY_DB_FILE);
        let seed_conn = rusqlite::Connection::open(&db_path).unwrap();
        seed_conn
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE history_entries (
                   id TEXT PRIMARY KEY,
                   created_at INTEGER NOT NULL,
                   task_kind TEXT NOT NULL,
                   source_text TEXT NOT NULL,
                   output_text TEXT NOT NULL,
                   final_text TEXT,
                   final_text_baseline TEXT,
                   final_text_confidence TEXT,
                   final_text_source TEXT,
                   final_text_observed_at INTEGER,
                   smart_processing_applied INTEGER NOT NULL DEFAULT 0,
                   learning_status TEXT NOT NULL DEFAULT 'none',
                   correction_kind TEXT,
                   learning_scope TEXT,
                   applied_rule_ids TEXT NOT NULL DEFAULT '[]',
                   smart_input TEXT,
                   instruction TEXT NOT NULL DEFAULT '',
                   app_name TEXT NOT NULL DEFAULT '',
                   process_name TEXT NOT NULL DEFAULT '',
                   provider_id TEXT NOT NULL DEFAULT '',
                   model_id TEXT NOT NULL DEFAULT '',
                   status TEXT NOT NULL,
                   error TEXT,
                   duration_ms INTEGER NOT NULL DEFAULT 0,
                   audio_path TEXT,
                   assistant_meta TEXT
                 );",
            )
            .unwrap();
        seed_conn
            .execute(
                "INSERT INTO history_entries
                 (id, created_at, task_kind, source_text, output_text, final_text,
                  smart_processing_applied, learning_status, instruction, app_name, process_name,
                  provider_id, model_id, status, duration_ms)
                 VALUES ('legacy-v2212-entry-01', 1740100000, 'dictation',
                         '旧版听写原文', '旧版听写结果。', '旧版听写终稿。',
                         1, 'active', '', 'Notes', 'notes.exe',
                         'local', 'sensevoice', 'succeeded', 1800)",
                [],
            )
            .unwrap();
        drop(seed_conn);

        // 3. 在引擎上下文中执行真实的新版迁移，并模拟用户在新版中修改设置并保存。
        static MIGRATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        MIGRATED.store(false, std::sync::atomic::Ordering::Release);
        #[component]
        fn LegacyCompatProbe() -> impl IntoElement {
            let fresh = crate::settings::fresh_install_preferences(true);
            let imported = crate::formal_migration::import_once(None, &fresh)
                .expect("formal migration should succeed")
                .expect("should import fabricated legacy state");
            crate::settings::storage_set_items_atomic(&imported.storage_items)
                .expect("write migration markers");
            let mut modified = imported.prefs;
            modified.pro = true;
            modified.ui_locale = "en".into();
            modified.polish = false;
            crate::settings::save(&modified).expect("native save should write storage.json");
            MIGRATED.store(true, std::sync::atomic::Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<LegacyCompatProbe>(|| ()));
        core.commit().expect("旧版迁移与新版写入验证");
        assert!(MIGRATED.load(std::sync::atomic::Ordering::Acquire));

        // 4. 通过新版历史库加载旧记录并写入一条新版记录。
        let loaded = crate::history_db::load_from(&dir);
        assert!(loaded.writable);
        assert_eq!(loaded.records.len(), 1);
        assert_eq!(loaded.records[0].source, "旧版听写原文");

        let mut native_rec =
            crate::history::Record::new("语音输入", "已完成", "新版新增听写结果。".into());
        native_rec.mark_persisted_loaded();
        native_rec.created_at = 1_740_200_000;
        native_rec.source = "新版新增听写原文".into();
        native_rec.app_name = "Editor".into();
        native_rec.spoken_ms = 2400;
        native_rec.smart_processing_applied = true;
        crate::history_db::upsert_record(&dir, &native_rec).expect("native history write");
        crate::history_db::wal_checkpoint_truncate(&dir);
        crate::history_db::release_cached_connection();

        // 5. 校验旧版 say-it-state.json 逐字节不变，且新版设置确实已写入 storage.json。
        assert_eq!(
            std::fs::read(&legacy_state_path).unwrap(),
            legacy_state_bytes,
            "新版迁移与写设置后不得改动旧版 say-it-state.json"
        );
        let storage_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("storage.json")).unwrap())
                .unwrap();
        let saved_prefs: serde_json::Value =
            serde_json::from_str(storage_json["preferences"].as_str().unwrap()).unwrap();
        assert_eq!(saved_prefs["ui_locale"], "en");
        assert_eq!(saved_prefs["pro"], true);

        // 6. 用旧版 v2.2.12 的完整列清单查询 history_entries，确认旧记录仍在、新记录也能正常读出。
        let verify_conn = rusqlite::Connection::open(&db_path).unwrap();
        type LegacyRow = (
            String,
            i64,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
            i64,
            String,
            Option<String>,
            Option<String>,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
            i64,
            Option<String>,
        );
        let mut stmt = verify_conn
            .prepare(
                "SELECT id, created_at, task_kind, source_text, output_text, final_text, final_text_baseline,
                        final_text_confidence, final_text_source, final_text_observed_at,
                        smart_processing_applied, learning_status, correction_kind, learning_scope,
                        applied_rule_ids, instruction, app_name, process_name, provider_id,
                        model_id, status, error, duration_ms, audio_path
                 FROM history_entries
                 ORDER BY created_at DESC",
            )
            .unwrap();
        let rows: Vec<LegacyRow> = stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                    row.get(11)?,
                    row.get(12)?,
                    row.get(13)?,
                    row.get(14)?,
                    row.get(15)?,
                    row.get(16)?,
                    row.get(17)?,
                    row.get(18)?,
                    row.get(19)?,
                    row.get(20)?,
                    row.get(21)?,
                    row.get(22)?,
                    row.get(23)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, native_rec.id.to_string());
        assert_eq!(rows[0].1, 1_740_200_000);
        assert_eq!(rows[0].2, "dictation");
        assert_eq!(rows[0].3, "新版新增听写原文");
        assert_eq!(rows[0].4, "新版新增听写结果。");
        assert_eq!(rows[0].10, 1);
        assert_eq!(rows[0].16, "Editor");
        assert_eq!(rows[0].20, "succeeded");
        assert_eq!(rows[0].22, 2400);

        assert_eq!(rows[1].0, "legacy-v2212-entry-01");
        assert_eq!(rows[1].1, 1_740_100_000);
        assert_eq!(rows[1].3, "旧版听写原文");
        assert_eq!(rows[1].4, "旧版听写结果。");
        assert_eq!(rows[1].5.as_deref(), Some("旧版听写终稿。"));
        assert_eq!(rows[1].16, "Notes");
        assert_eq!(rows[1].20, "succeeded");
        drop(stmt);
        drop(verify_conn);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_launch_order_preserves_mcp_clears_ready_path_and_adapts_dialog_notices() {
        let _serial = test_data_root_lock();
        // 1. 正常更新保留 /UPDATE，回退旧安装器不传 /UPDATE。
        assert_eq!(installer_launch_args(true), &["/UPDATE"]);
        assert!(installer_launch_args(false).is_empty());

        // 2. 开始回退下载时同步清空旧正常更新的 ready_path 与 installer_opened。
        let mut snap = UpdateSnapshot {
            ready_path: Some(PathBuf::from(r"C:\Users\example\updates\SayIt_2.3.0.exe")),
            installer_opened: true,
            ..Default::default()
        };
        begin_rollback_download_state(&mut snap, 38_978_205);
        assert!(snap.ready_path.is_none());
        assert!(!snap.installer_opened);
        assert!(snap.rollback.downloading);
        assert_eq!(snap.rollback.total_bytes, 38_978_205);

        // 3. 回退启动顺序：先校验 → 再收尾 DB/模型 → 再启动安装器 → 成功后才删快照且不改 MCP 开关。
        let dir = temp_dir("rollback-order-mcp");
        std::fs::write(dir.join(crate::mcp::MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        std::fs::write(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE), b"{}").unwrap();
        std::fs::write(dir.join(crate::mcp::NSH_MCP_PERSONA_FILE), b"{}").unwrap();

        // 3a. 校验失败时，DB、MCP 开关与两份明文快照全部保持原样。
        let steps = std::cell::RefCell::new(Vec::new());
        let verify_err = run_legacy_rollback_launch_steps(
            || {
                steps.borrow_mut().push("verify");
                Err("校验失败".into())
            },
            || {
                steps.borrow_mut().push("finalize");
                finalize_db_and_local_llm_for_rollback(Some(&dir))
            },
            |_| {
                steps.borrow_mut().push("launch");
                Ok(())
            },
            || {
                steps.borrow_mut().push("cleanup");
                crate::mcp::clear_snapshots_for_rollback(&dir)
            },
        );
        assert!(verify_err.is_err());
        assert_eq!(*steps.borrow(), vec!["verify"]);
        assert!(crate::mcp::read_enabled(&dir));
        assert!(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE).is_file());
        assert!(dir.join(crate::mcp::NSH_MCP_PERSONA_FILE).is_file());

        // 3b. 启动安装器失败时，不删快照、不改 MCP 开关。
        steps.borrow_mut().clear();
        let launch_err = run_legacy_rollback_launch_steps(
            || {
                steps.borrow_mut().push("verify");
                Ok(dir.join("fake-installer.exe"))
            },
            || {
                steps.borrow_mut().push("finalize");
                finalize_db_and_local_llm_for_rollback(Some(&dir))
            },
            |_| {
                steps.borrow_mut().push("launch");
                Err("启动失败".into())
            },
            || {
                steps.borrow_mut().push("cleanup");
                crate::mcp::clear_snapshots_for_rollback(&dir)
            },
        );
        assert!(launch_err.is_err());
        assert_eq!(*steps.borrow(), vec!["verify", "finalize", "launch"]);
        assert!(crate::mcp::read_enabled(&dir));
        assert!(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE).is_file());
        assert!(dir.join(crate::mcp::NSH_MCP_PERSONA_FILE).is_file());

        // 3c. 数据库损坏时在收尾阶段中止回退，绝不启动安装器也不删快照。
        let bad_db_dir = temp_dir("rollback-bad-db");
        std::fs::write(bad_db_dir.join(crate::history_db::HISTORY_DB_FILE), b"corrupt").unwrap();
        steps.borrow_mut().clear();
        let db_err = run_legacy_rollback_launch_steps(
            || {
                steps.borrow_mut().push("verify");
                Ok(bad_db_dir.join("fake-installer.exe"))
            },
            || {
                steps.borrow_mut().push("finalize");
                finalize_db_and_local_llm_for_rollback(Some(&bad_db_dir))
            },
            |_| {
                steps.borrow_mut().push("launch");
                Ok(())
            },
            || {
                steps.borrow_mut().push("cleanup");
                Ok(())
            },
        );
        assert!(db_err.is_err());
        assert_eq!(*steps.borrow(), vec!["verify", "finalize"]);
        let _ = std::fs::remove_dir_all(&bad_db_dir);

        // 3d. 全部成功时严格按 verify -> finalize -> launch -> cleanup 顺序，删两份明文快照但保留 MCP 开关。
        steps.borrow_mut().clear();
        run_legacy_rollback_launch_steps(
            || {
                steps.borrow_mut().push("verify");
                Ok(dir.join("fake-installer.exe"))
            },
            || {
                steps.borrow_mut().push("finalize");
                finalize_db_and_local_llm_for_rollback(Some(&dir))
            },
            |_| {
                steps.borrow_mut().push("launch");
                Ok(())
            },
            || {
                steps.borrow_mut().push("cleanup");
                crate::mcp::clear_snapshots_for_rollback(&dir)
            },
        )
        .unwrap();
        assert_eq!(*steps.borrow(), vec!["verify", "finalize", "launch", "cleanup"]);
        assert!(crate::mcp::read_enabled(&dir));
        assert!(!dir.join(crate::mcp::NSH_MCP_HISTORY_FILE).exists());
        assert!(!dir.join(crate::mcp::NSH_MCP_PERSONA_FILE).exists());

        // 4. 重置正式版数据时一并撤销 MCP 与两份快照。
        std::fs::write(dir.join(crate::mcp::MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        std::fs::write(dir.join(crate::mcp::NSH_MCP_HISTORY_FILE), b"{}").unwrap();
        std::fs::write(dir.join(crate::mcp::NSH_MCP_PERSONA_FILE), b"{}").unwrap();
        reset_isolated_test_data_for_mode(&dir, &dir, false).unwrap();
        assert!(!dir.join(crate::mcp::MCP_CONFIG_FILE).exists());
        assert!(!dir.join(crate::mcp::NSH_MCP_HISTORY_FILE).exists());
        assert!(!dir.join(crate::mcp::NSH_MCP_PERSONA_FILE).exists());

        // 5. 回退弹窗提示按 say-it-state.json 存在性与平台裁剪，包含「插件密钥」。
        assert!(!has_legacy_state_file(Some(&dir)));
        let win_fresh = rollback_dialog_notices(false, false);
        assert!(win_fresh.iter().any(|s| s.contains("全新安装启动")));
        assert!(!win_fresh.iter().any(|s| s.contains("升级那一刻")));
        assert!(!win_fresh.iter().any(|s| s.contains("辅助功能")));
        assert!(win_fresh.iter().any(|s| s.contains("本地模型")));
        assert!(win_fresh.iter().any(|s| s.contains("插件密钥") && s.contains("OBS 密码")));
        assert!(win_fresh.iter().any(|s| s.contains("外部 AI 工具")));

        std::fs::write(dir.join("say-it-state.json"), b"{}").unwrap();
        assert!(has_legacy_state_file(Some(&dir)));
        let mac_upgrade = rollback_dialog_notices(true, true);
        assert!(mac_upgrade.iter().any(|s| s.contains("升级那一刻")));
        assert!(!mac_upgrade.iter().any(|s| s.contains("全新安装启动")));
        assert!(mac_upgrade.iter().any(|s| s.contains("辅助功能")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_blocks_unified_busy_entries_navigation_and_exit_guards() {
        let _serial = test_data_root_lock();
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, std::sync::atomic::Ordering::Release);
        #[component]
        fn RollbackMutexProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.modal.set(Some(ROLLBACK_LEGACY_DIALOG));
            s.update_check.update(|u| u.rollback.downloading = true);
            assert!(s.rollback_active_untracked());
            assert!(s.maintenance_busy_untracked().is_some());
            assert!(!s.try_go(Page::Settings));
            assert_eq!(s.modal.get_untracked(), Some(ROLLBACK_LEGACY_DIALOG));
            s.start(Page::Dictation, engine::Source::Live);
            assert!(s.busy.get_untracked().is_none());
            s.start(Page::Captions, engine::Source::Live);
            assert!(s.busy.get_untracked().is_none());
            s.transform_text(crate::engine::Task::Polish, "测试".into());
            assert!(s.busy.get_untracked().is_none());

            // 下载中退出必须等待 rollback.downloading 归零，不能提前派发退出。
            s.exiting.replace(true);
            s.finish_exit();
            assert!(!s.exit_dispatched.get());

            // 启动阶段退出不得打断（quit 返回且不置 exiting）。
            s.exiting.replace(false);
            s.update_check.update(|u| {
                u.rollback.downloading = false;
                u.rollback.launching = true;
            });
            assert!(s.maintenance_busy_untracked().is_some());
            assert!(!s.try_go(Page::Transcript));
            s.quit();
            assert!(!s.exiting.get());
            assert!(!s.exit_dispatched.get());

            s.update_check.update(|u| u.rollback.launching = false);
            assert!(s.maintenance_busy_untracked().is_none());
            FINISHED.store(true, std::sync::atomic::Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<RollbackMutexProbe>(|| ()));
        core.commit().expect("回退统一互斥与退出守卫验证");
        assert!(FINISHED.load(std::sync::atomic::Ordering::Acquire));
    }
}
