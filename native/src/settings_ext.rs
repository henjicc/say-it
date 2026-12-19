//! 设置页扩展能力：独立测试版数据目录迁移、全局系统毛玻璃、本地 MCP 接入、软件更新、静音断流、完整诊断包与隔离重置。
//!
//! 所有磁盘与配置操作严格限定于测试版独立目录（`com.henjicc.sayit.nshbeta` 及经校验的 `SayItBetaData`），
//! 绝不读写正式版目录（`SayItData` / `com.henjicc.sayit`），且绝不移动或删除 `credentials/` 本地凭据库。

use super::*;
use nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog};
use nsh_core::platform::Lifecycle;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

pub const UPDATE_DIALOG: (Page, usize) = (Page::Settings, 10);
pub const CONTENT_DIAG_DIALOG: (Page, usize) = (Page::Settings, 11);
pub const CLEAR_LOGS_DIALOG: (Page, usize) = (Page::Settings, 12);
pub const RESET_DATA_DIALOG: (Page, usize) = (Page::Settings, 13);

const RELEASES_PAGE: &str = "https://github.com/henjicc/say-it/releases";
const CUSTOM_ROOT_SUBDIR: &str = "SayItBetaData";
const FORBIDDEN_PROD_NAMES: &[&str] = &["SayItData", "com.henjicc.sayit"];
const POINTER_FILE: &str = "data-root.json";
const LOGS_DIR: &str = "logs";
const RUNTIME_LOG_FILE: &str = "runtime.log";
const CONTENT_LOG_FILE: &str = "say-it-content.log";
const CONTENT_DIAG_DURATION: Duration = Duration::from_secs(30 * 60);
const MAX_DIAG_LOG_LINES: usize = 200;
const MAX_BUNDLE_FILES: usize = 64;
const MAX_BUNDLE_FILE_BYTES: usize = 4 * 1024 * 1024;
const MAX_BUNDLE_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// 可随 `effective_data_dir()` 迁移且生效的条目白名单（绝不包含 `credentials/` 与 `data-root.json`）。
const MIGRATABLE_FILES: &[&str] = &[
    "mcp-config.json",
    "persona-proposal.json",
    "subtitle-filter.json",
];
const MIGRATABLE_DIRS: &[&str] = &["model-packs", "cues", "logs", "meetings", "dev-traces", "ime"];
/// 仅在执行测试版完整重置时额外清理的默认私有目录子项（`sayit-sdk` 固定读取默认私有目录下的插件）。
const RESETTABLE_DEFAULT_DIRS: &[&str] = &["connectors"];

static ACTIVE_ROOT: OnceLock<PathBuf> = OnceLock::new();
static MIGRATING: AtomicBool = AtomicBool::new(false);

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

pub(crate) use crate::engine::cloud::wire::{
    NSH_PRODUCT_ID as NSH_UPDATER_PRODUCT_ID, NSH_UPDATER_ASSET_PREFIXES, NSH_UPDATER_CHANNEL,
    NSH_UPDATER_DISABLED_REASON, NSH_UPDATER_INSTALL_SUPPORTED,
};

/// 原生测试版独立版本号（绝不冒用正式版版本号参与更新判定，避免误拉正式版安装包）。
pub(crate) fn app_version() -> &'static str {
    static VER: OnceLock<String> = OnceLock::new();
    VER.get_or_init(|| format!("{}-nsh-beta", env!("CARGO_PKG_VERSION")))
}

/// 仅用于展示当前原生版对齐的正式版功能基线版本，不参与更新比较与安装。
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

/// 校验资产归属：必须匹配原生测试版产品身份、通道、安全文件名与测试版前缀。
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
    if !updates_dir.is_absolute() || touches_production_dir(updates_dir) {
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub prerelease: bool,
    pub published_at: String,
    pub body: String,
    pub html_url: String,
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
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataRootStatus {
    pub active_root: PathBuf,
    pub configured_root: PathBuf,
    pub default_root: PathBuf,
    pub is_custom: bool,
    pub restart_required: bool,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct PointerFile {
    root: String,
}

struct MigrateLock;
impl MigrateLock {
    fn acquire() -> Result<Self, String> {
        MIGRATING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| "已有数据目录迁移正在进行，请等待完成".to_owned())
    }
}
impl Drop for MigrateLock {
    fn drop(&mut self) {
        MIGRATING.store(false, Ordering::Release);
    }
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
            p
        } else {
            format!("{p}\\")
        };
        c.starts_with(&p_sep)
    }
    #[cfg(not(windows))]
    {
        child.starts_with(&parent) && child != parent
    }
}

pub(crate) fn touches_production_dir(path: &Path) -> bool {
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

fn read_configured_root(default_root: &Path) -> PathBuf {
    std::fs::read_to_string(default_root.join(POINTER_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<PointerFile>(&s).ok())
        .map(|p| PathBuf::from(p.root.trim()))
        .filter(|p| p.is_absolute() && !touches_production_dir(p))
        .unwrap_or_else(|| default_root.to_path_buf())
}

/// 返回已初始化的进程有效数据目录（纯内存读取，不触碰 UI 线程上下文，可安全在后台线程与测试中调用）。
pub(crate) fn cached_effective_data_dir() -> Option<PathBuf> {
    ACTIVE_ROOT.get().cloned()
}

/// 返回本进程启动时解析并锁定的有效数据目录（支持自定义迁移目录，失败时安全回退默认测试目录）。
pub(crate) fn effective_data_dir() -> Option<PathBuf> {
    if let Some(root) = ACTIVE_ROOT.get() {
        return Some(root.clone());
    }
    let default_root = nsh_core::element::data_dir()?;
    Some(
        ACTIVE_ROOT
            .get_or_init(|| {
                let candidate = read_configured_root(&default_root);
                if !path_eq(&candidate, &default_root)
                    && let Ok(meta) = std::fs::symlink_metadata(&candidate)
                    && !meta.file_type().is_symlink()
                    && meta.is_dir()
                    && let Ok(canon) = std::fs::canonicalize(&candidate).map(strip_verbatim)
                    && !touches_production_dir(&canon)
                {
                    return canon;
                }
                default_root
            })
            .clone(),
    )
}

pub(crate) fn load_data_root_status(default_root: &Path, active_root: &Path) -> DataRootStatus {
    let configured = read_configured_root(default_root);
    let is_custom = !path_eq(&configured, default_root);
    let restart_required = !path_eq(active_root, &configured);
    DataRootStatus {
        active_root: active_root.to_path_buf(),
        configured_root: configured,
        default_root: default_root.to_path_buf(),
        is_custom,
        restart_required,
    }
}

pub(crate) fn resolve_target_root(
    picked: &Path,
    default_root: &Path,
    active_root: &Path,
) -> Result<PathBuf, String> {
    if !picked.is_absolute() {
        return Err("请选择有效的绝对目录路径".into());
    }
    let meta = std::fs::symlink_metadata(picked).map_err(|_| "所选目录不存在或无法访问")?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("不支持将符号链接或非目录路径作为数据目录".into());
    }
    let canon_picked =
        std::fs::canonicalize(picked).map(strip_verbatim).map_err(|_| "无法解析目标目录真实路径")?;
    let canon_default = canonical_or_lexical(default_root);
    let canon_active = canonical_or_lexical(active_root);

    if touches_production_dir(picked) || touches_production_dir(&canon_picked) {
        return Err("禁止选择正式版数据目录，请选择独立文件夹".into());
    }

    let restoring_default = path_eq(&canon_picked, &canon_default);
    let target = if restoring_default
        || canon_picked
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(CUSTOM_ROOT_SUBDIR))
    {
        canon_picked.clone()
    } else {
        canon_picked.join(CUSTOM_ROOT_SUBDIR)
    };

    if touches_production_dir(&target) {
        return Err("禁止迁移到正式版数据目录".into());
    }

    let canon_target = if let Ok(tmeta) = std::fs::symlink_metadata(&target) {
        if tmeta.file_type().is_symlink() || !tmeta.is_dir() {
            return Err("目标路径是符号链接或非目录文件，已拒绝迁移".into());
        }
        let resolved = std::fs::canonicalize(&target)
            .map(strip_verbatim)
            .map_err(|_| "无法解析目标目录真实路径")?;
        if touches_production_dir(&resolved) {
            return Err("目标路径指向正式版数据目录，已拒绝迁移".into());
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

    // 除恢复到默认目录外，要求目标目录为空（或尚不存在），避免覆盖无关文件。
    if !restoring_default
        && canon_target.exists()
        && std::fs::read_dir(&canon_target)
            .map_err(|e| format!("无法检查目标目录内容：{e}"))?
            .next()
            .is_some()
    {
        return Err(format!(
            "目标目录 {} 非空，请选择空目录或其他位置",
            CUSTOM_ROOT_SUBDIR
        ));
    }

    Ok(canon_target)
}

fn count_dir_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            total += 1;
        } else if meta.is_dir() {
            total += count_dir_files(&entry.path());
        }
    }
    total
}

fn copy_dir_recursive(
    src: &Path,
    dst: &Path,
    copied: &mut usize,
    total: usize,
    on_progress: &mut impl FnMut(usize, usize),
) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("创建目录失败：{e}"))?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("读取目录失败：{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("枚举文件失败：{e}"))?;
        let from = entry.path();
        let meta = std::fs::symlink_metadata(&from).map_err(|e| format!("读取文件属性失败：{e}"))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let to = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_recursive(&from, &to, copied, total, on_progress)?;
        } else if meta.is_file() {
            std::fs::copy(&from, &to).map_err(|e| format!("复制文件失败：{e}"))?;
            *copied += 1;
            on_progress(*copied, total);
        }
    }
    Ok(())
}

pub(crate) fn migrate_test_data_root(
    default_root: &Path,
    active_root: &Path,
    picked: &Path,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<DataRootStatus, String> {
    let _guard = MigrateLock::acquire()?;
    let target = resolve_target_root(picked, default_root, active_root)?;
    let target_existed = target.exists();
    if !target_existed {
        std::fs::create_dir_all(&target).map_err(|e| format!("无法创建目标目录：{e}"))?;
    }

    let mut total = 0usize;
    for name in MIGRATABLE_FILES {
        let p = active_root.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && meta.is_file()
        {
            total += 1;
        }
    }
    for name in MIGRATABLE_DIRS {
        let p = active_root.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
        {
            total += count_dir_files(&p);
        }
    }

    let mut created_entries: Vec<(PathBuf, bool)> = Vec::new();
    let mut copied = 0usize;
    on_progress(0, total);

    let copy_result: Result<(), String> = (|| {
        for name in MIGRATABLE_FILES {
            let from = active_root.join(name);
            if let Ok(meta) = std::fs::symlink_metadata(&from)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                let dst = target.join(name);
                let existed = dst.exists();
                std::fs::copy(&from, &dst).map_err(|e| format!("复制 {name} 失败：{e}"))?;
                if !existed {
                    created_entries.push((dst, false));
                }
                copied += 1;
                on_progress(copied, total);
            }
        }
        for name in MIGRATABLE_DIRS {
            let from = active_root.join(name);
            if let Ok(meta) = std::fs::symlink_metadata(&from)
                && !meta.file_type().is_symlink()
                && meta.is_dir()
            {
                let dst = target.join(name);
                let existed = dst.exists();
                if !existed {
                    created_entries.push((dst.clone(), true));
                }
                copy_dir_recursive(&from, &dst, &mut copied, total, &mut on_progress)?;
            }
        }
        Ok(())
    })();

    if let Err(err) = copy_result {
        // 复制中断时清理本次新建的目标条目，避免残留半成品并保持原目录指针不变。
        for (path, is_dir) in created_entries.into_iter().rev() {
            if is_dir {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
        if !target_existed {
            let _ = std::fs::remove_dir(&target);
        }
        return Err(err);
    }

    let pointer = default_root.join(POINTER_FILE);
    let is_custom = !path_eq(&target, default_root);
    let commit_result: Result<(), String> = (|| {
        crate::mcp::ensure_beta_root_marker(&target)?;
        if is_custom {
            let payload = serde_json::to_vec_pretty(&PointerFile {
                root: target.to_string_lossy().into_owned(),
            })
            .map_err(|e| e.to_string())?;
            services::write_private_file_atomically(&pointer, &payload)?;
        } else if pointer.exists() {
            std::fs::remove_file(&pointer).map_err(|e| format!("清理目录指针失败：{e}"))?;
        }
        Ok(())
    })();
    if let Err(err) = commit_result {
        for (path, is_dir) in created_entries.into_iter().rev() {
            if is_dir {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
        if !target_existed {
            let _ = std::fs::remove_dir_all(&target);
        }
        return Err(err);
    }
    // 切换目录后立即撤回旧目录 MCP 授权并清理快照，避免旧客户端配置继续访问旧目录。
    crate::mcp::revoke_dir(active_root);

    Ok(DataRootStatus {
        active_root: active_root.to_path_buf(),
        configured_root: target,
        default_root: default_root.to_path_buf(),
        is_custom,
        restart_required: true,
    })
}

fn clean_whitelisted_entries(root: &Path, include_default_extras: bool) -> Result<(), String> {
    if !root.exists() || touches_production_dir(root) {
        return Ok(());
    }
    for name in MIGRATABLE_FILES {
        let p = root.join(name);
        if let Ok(meta) = std::fs::symlink_metadata(&p)
            && !meta.file_type().is_symlink()
            && meta.is_file()
        {
            std::fs::remove_file(&p).map_err(|e| format!("删除 {name} 失败：{e}"))?;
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

/// 严格只清理测试版默认目录与当前激活目录中白名单内的数据条目，绝不触碰 `credentials/` 与正式版目录。
pub(crate) fn reset_isolated_test_data(
    default_root: &Path,
    active_root: &Path,
) -> Result<(), String> {
    let _guard = MigrateLock::acquire()?;
    crate::mcp::revoke_dir(active_root);
    crate::mcp::revoke_dir(default_root);
    if !path_eq(active_root, default_root) {
        clean_whitelisted_entries(active_root, false)?;
    }
    clean_whitelisted_entries(default_root, true)?;
    let pointer = default_root.join(POINTER_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&pointer)
        && !meta.file_type().is_symlink()
        && meta.is_file()
    {
        std::fs::remove_file(&pointer).map_err(|e| format!("清理目录指针失败：{e}"))?;
    }
    Ok(())
}

pub(crate) fn clear_diagnostic_logs(root: &Path) -> Result<usize, String> {
    let dir = root.join(LOGS_DIR);
    if !dir.is_dir() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in std::fs::read_dir(&dir).map_err(|e| format!("读取日志目录失败：{e}"))? {
        let entry = entry.map_err(|e| format!("枚举日志文件失败：{e}"))?;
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

fn append_log_line(root: &Path, file_name: &str, line: &str) {
    let dir = root.join(LOGS_DIR);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(file_name);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// 记录运行元数据日志；正文仅在用户显式开启且未过期的 30 分钟临时正文日志窗口内写入独立文件。
pub(crate) fn record_diag(s: Studio, tag: &str, meta: &str, content: Option<&str>) {
    if s.preview {
        return;
    }
    let stamp = chrono::Local::now().format("%H:%M:%S");
    let entry = format!("[{stamp}] [{tag}] {meta}");
    let verbose = s.prefs.with_untracked(|p| p.diagnostics_verbose);
    if s.developer.get_untracked() || verbose {
        s.diag_log.update(|lines| {
            lines.push(entry.clone());
            if lines.len() > MAX_DIAG_LOG_LINES {
                let drop_n = lines.len() - MAX_DIAG_LOG_LINES;
                lines.drain(..drop_n);
            }
        });
    }
    let content_allowed = s
        .content_diag_until
        .get_untracked()
        .is_some_and(|deadline| Instant::now() < deadline);
    let content_line = if content_allowed {
        content
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| format!("[{stamp}] [{tag}] {t}"))
    } else {
        None
    };
    if let Some(root) = effective_data_dir() {
        spawn(async move {
            let _ = nsh_core::element::blocking(move || {
                append_log_line(&root, RUNTIME_LOG_FILE, &entry);
                if let Some(body) = content_line {
                    append_log_line(&root, CONTENT_LOG_FILE, &body);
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

/// 零外部依赖的标准 PKZIP（STORE 模式）写入器，用于打包诊断包。
pub(crate) fn write_zip_store(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let entry_count = u16::try_from(entries.len()).map_err(|_| "诊断包文件数超过 ZIP 限制")?;
    let mut out = Vec::new();
    let mut central = Vec::new();
    // 有效 DOS 日期：1980-01-01（0x0021），时间 00:00:00（0x0000）。
    let dos_time: u16 = 0x0000;
    let dos_date: u16 = 0x0021;

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| "日志文件名过长")?;
        let crc = crc32_ieee(data);
        let size = u32::try_from(data.len()).map_err(|_| "单个日志文件超出 ZIP 上限")?;
        let offset = u32::try_from(out.len()).map_err(|_| "诊断包体积超出 ZIP 上限")?;

        // Local file header (30 bytes + name + data)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&0u16.to_le_bytes()); // STORE
        out.extend_from_slice(&dos_time.to_le_bytes());
        out.extend_from_slice(&dos_date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header (46 bytes + name)
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&dos_time.to_le_bytes());
        central.extend_from_slice(&dos_date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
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

fn is_content_log_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("content-") || lower.starts_with("say-it-content-")
}

pub(crate) fn build_diagnostic_bundle(
    root: Option<&Path>,
    meta_json: &[u8],
    include_content: bool,
) -> Result<Vec<u8>, String> {
    let mut owned: Vec<(String, Vec<u8>)> = vec![("meta.json".into(), meta_json.to_vec())];
    let mut total_bytes = meta_json.len();
    if let Some(root) = root {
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
                if !include_content && is_content_log_name(&name) {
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
    write_zip_store(&refs)
}

pub(crate) fn format_diagnostic_summary(
    prefs: &application::Preferences,
    asr_stat: Option<&crate::engine::LocalAsrLoadStat>,
) -> String {
    let asr_route = match prefs.online_asr(application::Recognition::Dictation) {
        Ok(Some(m)) => format!("{} (cloud)", m.id),
        Ok(None) => format!(
            "{} (local)",
            prefs
                .speech_model(application::Recognition::Dictation)
                .title(application::Recognition::Dictation)
        ),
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
    } else {
        format!("{} (local)", prefs.selection.local_polish.label())
    };
    let mut lines = vec![
        "SayIt Diagnostics Summary (NSH Beta · Redacted)".to_owned(),
        format!("App: sayit-nsh (beta) v{}", app_version()),
        format!("Platform: {} / {}", std::env::consts::OS, std::env::consts::ARCH),
        format!(
            "Layout: {} · Execution: {:?}",
            if prefs.pro { "pro" } else { "simple" },
            prefs.execution
        ),
        format!("Dictation ASR: {asr_route}"),
        format!(
            "Dictation Polish: {polish_route} (minChars={})",
            prefs.polish_min_chars
        ),
        format!(
            "Verbose Logging: {} · Custom Providers: {} · Extensions: {}",
            prefs.diagnostics_verbose,
            prefs.custom_providers.len(),
            prefs.extensions.len()
        ),
    ];
    if let Some(stat) = asr_stat {
        lines.push(format!(
            "Last Local ASR Load: model={}, backend={}, device={}, load={}ms, warmup={}ms",
            stat.model_name,
            if stat.on_gpu { "gpu" } else { "cpu" },
            crate::engine::redact_paths(&stat.device_name),
            stat.load_model_ms,
            stat.warmup_ms
        ));
    }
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
    spawn(async move {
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

pub fn export_diagnostic_bundle_dialog(
    s: Studio,
    include_content: bool,
    feedback: Option<Signal<String>>,
) {
    if s.preview {
        return;
    }
    let summary = s.prefs.with_untracked(|p| {
        format_diagnostic_summary(p, crate::engine::last_local_asr_stat().as_ref())
    });
    let meta = serde_json::json!({
        "app": "sayit-nsh",
        "channel": "nsh-beta",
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
    spawn(async move {
        let dialog = SaveDialog::new()
            .file_name("say-it-diagnostics.zip")
            .filter(FileFilter::new("ZIP 压缩包", ["zip"]));
        let Ok(Some(dest)) = pick_save_path(dialog).await else {
            return;
        };
        let root = effective_data_dir();
        let res = nsh_core::element::blocking(move || {
            let bytes = build_diagnostic_bundle(root.as_deref(), &meta_bytes, include_content)?;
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
    let slot = s.update_cancel.get();
    if let Ok(mut guard) = slot.lock()
        && let Some(flag) = guard.take()
    {
        flag.store(true, Ordering::Release);
    }
}

pub fn check_updates_now(s: Studio, manual: bool) {
    if s.preview {
        return;
    }
    if !NSH_UPDATER_INSTALL_SUPPORTED {
        s.update_check.update(|u| {
            u.checking = false;
            u.checked = true;
            u.available = None;
            u.wire_available = None;
            u.ready_path = None;
            u.downloaded_bytes = 0;
            u.total_bytes = 0;
            u.error.clear();
        });
        if manual {
            s.message.set(NSH_UPDATER_DISABLED_REASON.into());
        }
        return;
    }
    let busy = s
        .update_check
        .with_untracked(|u| u.checking || u.downloading || u.installing);
    if busy {
        return;
    }
    let Ok(dir) = updates_dir() else {
        if manual {
            s.update_check
                .update(|u| u.error = "无法定位更新缓存目录".into());
        }
        return;
    };
    let channel = NSH_UPDATER_CHANNEL.to_owned();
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
    spawn(async move {
        let res = nsh_core::element::blocking(move || {
            engine::cloud::updater_check(version, Some(channel), dir)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);

        if s.update_gen.get() != my_gen {
            return;
        }
        s.update_check.update(|u| {
            if u.downloading || u.installing {
                u.checking = false;
                return;
            }
            u.checking = false;
            match res {
                Ok(engine::cloud::wire::UpdaterReply::Disabled { .. }) => {
                    u.checked = true;
                    u.available = None;
                    u.wire_available = None;
                    u.ready_path = None;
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
                    u.downloaded_bytes = 0;
                    u.total_bytes = 0;
                    u.error.clear();
                }
                Ok(engine::cloud::wire::UpdaterReply::Available {
                    source,
                    available,
                    ready_path,
                }) => {
                    if let Err(err) = validate_nsh_asset_ownership(
                        &available.product_id,
                        &available.channel,
                        &available.filename,
                    ) {
                        u.checked = true;
                        u.available = None;
                        u.wire_available = None;
                        u.ready_path = None;
                        u.error = err;
                        return;
                    }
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
                    u.wire_available = Some(available);
                    u.error.clear();
                }
                Ok(_) => {
                    if manual {
                        u.error = "无效的更新检查响应".into();
                    }
                }
                Err(err) => {
                    if manual {
                        u.error = err;
                    }
                }
            }
        });
    });
}

fn start_update_download(s: Studio) {
    if s.preview {
        return;
    }
    if !NSH_UPDATER_INSTALL_SUPPORTED {
        s.update_check.update(|u| {
            u.error = NSH_UPDATER_DISABLED_REASON.into();
        });
        return;
    }
    let Some(wire) = s.update_check.with_untracked(|u| {
        (!u.downloading && !u.installing)
            .then(|| u.wire_available.clone())
            .flatten()
    }) else {
        return;
    };
    if let Err(err) = validate_nsh_update_download(&wire) {
        s.update_check.update(|u| u.error = err);
        return;
    }
    let dir = match updates_dir() {
        Ok(d) => d,
        Err(e) => {
            s.update_check.update(|u| u.error = e);
            return;
        }
    };
    let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
    if let Ok(mut guard) = s.update_cancel.get().lock() {
        if let Some(prev) = guard.replace(cancel.clone()) {
            prev.store(true, Ordering::Release);
        }
    }
    s.update_check.update(|u| {
        u.downloading = true;
        u.downloaded_bytes = 0;
        u.total_bytes = wire.size_bytes;
        u.ready_path = None;
        u.error.clear();
    });
    spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let cancel_run = cancel.clone();
        let work = nsh_core::element::blocking(move || {
            engine::cloud::updater_download(wire, dir, &cancel_run, |downloaded, total| {
                let _ = tx.send((downloaded, total));
            })
        });
        tokio::pin!(work);
        let res = loop {
            tokio::select! {
                Some((downloaded, total)) = rx.recv() => {
                    s.update_check.update(|u| {
                        u.downloaded_bytes = downloaded;
                        if total > 0 {
                            u.total_bytes = total;
                        }
                    });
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
        s.finish_exit();
    });
}

fn install_downloaded_update(s: Studio) {
    if s.preview {
        return;
    }
    if !NSH_UPDATER_INSTALL_SUPPORTED {
        s.update_check.update(|u| {
            u.installing = false;
            u.error = NSH_UPDATER_DISABLED_REASON.into();
        });
        return;
    }
    #[cfg(windows)]
    if s.busy.get_untracked().is_some()
        || s.downloads.progress.get_untracked().is_some()
        || s.plugins.busy.get_untracked()
        || s.broadcast.busy.get_untracked()
    {
        s.update_check.update(|u| {
            u.error = "请先结束当前录音、转写、字幕输出或下载任务后再安装更新".into();
        });
        return;
    }
    let Some(wire) = s.update_check.with_untracked(|u| {
        (!u.downloading && !u.installing && u.ready_path.is_some())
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
    if let Err(err) = validate_nsh_update_install(
        &wire.product_id,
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
    spawn(async move {
        let filename = wire.filename.clone();
        let size_bytes = wire.size_bytes;
        let sha256 = wire.sha256.clone();
        let res = nsh_core::element::blocking(move || {
            engine::cloud::updater_install(dir, filename, size_bytes, sha256)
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
                #[cfg(not(windows))]
                {
                    s.update_check.update(|u| u.installing = false);
                    s.message
                        .set("已打开安装包映像，请将应用拖入「应用程序」文件夹完成更新".into());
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

/// 启动后仅当当前产品具备独立发布通道时才执行自动检查更新；原生测试版未建独立通道前绝不拉取正式版更新清单。
pub fn watch_updates(s: Studio) {
    if s.preview || !NSH_UPDATER_INSTALL_SUPPORTED {
        return;
    }
    spawn(async move {
        timer(Duration::from_secs(4)).await;
        if !s.prefs.with_untracked(|p| p.updater.auto_check) {
            return;
        }
        if s.update_check.with_untracked(|u| u.checking || u.checked) {
            return;
        }
        check_updates_now(s, false);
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
    let sample_root = if cfg!(target_os = "macos") {
        "/Volumes/SSD"
    } else {
        r"D:\"
    };

    view()
        .gap(px(14.))
        .child(
            text(crate::i18n::t(&format!(
                "支持直接选择或输入路径（如 {sample_root}），将自动在该目录下创建独立的 {CUSTOM_ROOT_SUBDIR} 文件夹，与正式版数据完全隔离。"
            )).into_owned())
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
                        .child(line("目标位置", 12.5, t.muted).font_weight(FontWeight::MEDIUM))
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
                                    secondary("浏览…", move || {
                                        if s.preview || busy.get_untracked() {
                                            return;
                                        }
                                        error.set(String::new());
                                        spawn(async move {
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
                    .font_family("Consolas, monospace")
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
                .child(line("实际将使用目录", 12., t.accent).font_weight(FontWeight::MEDIUM))
                .child(dynamic(move || {
                    let preview = status.with(|st| preview_target_root(&draft.get(), &st.default_root));
                    text(if preview.is_empty() { "—".into() } else { preview })
                        .font_family("Consolas, monospace")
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
                    .text_color(rgb(RED))
            },
        ))
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(secondary("取消", move || {
                    if !busy.get_untracked() {
                        close();
                    }
                })
                .disabled(move || busy.get()))
                .child(
                    button("确认更改", true, move || {
                        if busy.get_untracked() {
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
                        if path_eq(Path::new(&preview), &st.configured_root) {
                            close();
                            return;
                        }
                        busy.set(true);
                        error.set(String::new());
                        let target = normalize_user_input_path(&raw);
                        let default_root = st.default_root;
                        let active_root = st.active_root;
                        spawn(async move {
                            s.pause_and_drain_mcp().await;
                            let res = nsh_core::element::blocking(move || {
                                migrate_test_data_root(&default_root, &active_root, &target, |_, _| {})
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            s.resume_mcp(false);
                            busy.try_set(false);
                            match res {
                                Ok(next) => {
                                    status.try_set(next);
                                    close();
                                }
                                Err(err) => {
                                    error.try_set(err);
                                }
                            }
                        });
                    })
                    .disabled(move || busy.get() || draft.with(|v| v.trim().is_empty())),
                ),
        )
}

pub fn data_root_section(s: Studio) -> View {
    let t = theme();
    let initial = if s.preview {
        DataRootStatus {
            active_root: PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit.nshbeta"),
            configured_root: PathBuf::from(
                r"C:\Users\example\AppData\Local\com.henjicc.sayit.nshbeta",
            ),
            default_root: PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit.nshbeta"),
            is_custom: false,
            restart_required: false,
        }
    } else if let (Some(default_root), Some(active_root)) =
        (nsh_core::element::data_dir(), effective_data_dir())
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

    let run_migrate = move |target: PathBuf| {
        if s.preview {
            return;
        }
        let Some(false) = migrating.try_get() else {
            return;
        };
        let Some(st) = status.try_get() else {
            return;
        };
        if st.restart_required {
            return;
        }
        migrating.try_set(true);
        progress.try_set((0, 0));
        message.try_set(String::new());
        is_error.try_set(false);
        let default_root = st.default_root.clone();
        let active_root = st.active_root.clone();
        spawn(async move {
            s.pause_and_drain_mcp().await;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let work = nsh_core::element::blocking(move || {
                migrate_test_data_root(&default_root, &active_root, &target, |c, tot| {
                    let _ = tx.send((c, tot));
                })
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
            s.resume_mcp(false);
            migrating.try_set(false);
            match res {
                Ok(next) => {
                    status.try_set(next);
                    is_error.try_set(false);
                    message.try_set("测试版数据目录迁移完成，重启测试版后生效。".into());
                }
                Err(err) => {
                    is_error.try_set(true);
                    message.try_set(format!("迁移失败：{err}"));
                }
            }
        });
    };

    view()
        .child(group("数据目录").pt(px(22.)).pb(px(6.)))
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
                                    spawn(async move {
                                        if let Ok(Some(paths)) =
                                            pick_paths(OpenDialog::folders()).await
                                            && let Some(picked) = paths.into_iter().next()
                                        {
                                            run_migrate(picked);
                                        }
                                    });
                                })
                                .disabled(move || {
                                    migrating.get() || status.with(|st| st.restart_required)
                                }),
                            )
                            .child(when(
                                move || status.with(|st| st.is_custom && !st.restart_required),
                                move || {
                                    secondary("恢复默认位置", move || {
                                        let def = status.with_untracked(|st| st.default_root.clone());
                                        run_migrate(def);
                                    })
                                    .disabled(move || migrating.get())
                                },
                            )),
                    )
                    .tooltip(line(
                        "测试版模型包、提示音、录音、日志与 MCP 配置保存在独立文件夹中，与正式版完全隔离；本地偏好、历史记录、插件包与加密凭据留在测试版默认私有目录。",
                        12.,
                        t.fg,
                    )),
                )
                .child(dynamic(move || {
                    let st = status.get();
                    let path_text = st.configured_root.to_string_lossy().into_owned();
                    let msg = message.get();
                    let err = is_error.get();
                    let busy = migrating.get();
                    let (copied, total) = progress.get();
                    view()
                        .gap(px(4.))
                        .when(!s.preview && !path_text.is_empty(), |v| {
                            v.child(
                                text(path_text)
                                    .font_family("Consolas, monospace")
                                    .text_size(px(11.5))
                                    .text_color(rgb(t.subtle)),
                            )
                        })
                        .when(st.restart_required, |v| {
                            v.child(
                                line("上一次更改尚未生效，重启测试版后才会切换到该目录；在此之前无法再次更改位置。", 12., 0xd97706),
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
                                            .bg(rgb(t.strong))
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
                                    )),
                            )
                        })
                        .when(!msg.is_empty(), |v| {
                            v.child(line(msg, 12., if err { RED } else { t.subtle }))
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
            .tooltip(line(
                "开启后，测试版悬浮球将应用半透明底色与边框强度参数；不修改系统桌面或正式版窗口特效。",
                12.,
                t.fg,
            )),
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
            data_dir: r"C:\Users\example\AppData\Local\com.henjicc.sayit.nshbeta".into(),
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
            if let Some(dir) = crate::mcp::data_dir() {
                status.set(crate::mcp::build_status(&dir));
                let locked = nsh_core::element::data_dir()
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
                        if toggling.get_untracked() || root_restart_locked.get_untracked() {
                            return;
                        }
                        let next = !status.with_untracked(|st| st.enabled);
                        if s.preview {
                            status.update(|st| st.enabled = next);
                            return;
                        }
                        let Some(dir) = crate::mcp::data_dir() else {
                            s.message.set("无法定位测试版数据目录".into());
                            return;
                        };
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
                        spawn(async move {
                            let res = nsh_core::element::blocking(move || {
                                let updated = crate::mcp::set_enabled(&dir, next)?;
                                if let Some((records, history_enabled, save_history, persona)) =
                                    snapshot_args
                                {
                                    crate::mcp::sync_history_snapshot(
                                        &dir,
                                        &records,
                                        history_enabled,
                                        save_history,
                                    )?;
                                    crate::mcp::sync_persona_snapshot(&dir, &persona)?;
                                }
                                Ok::<_, String>(updated)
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
                                    s.message.try_set(err);
                                }
                            }
                        });
                    },
                )
                .disabled(move || toggling.get() || root_restart_locked.get()),
            )
            .tooltip(line(
                "在测试版隔离数据目录中写入 MCP 开关配置与客户端连接片段，供外部 AI 通过本地 stdio 提交「个性设定」提案，不访问正式版数据。",
                12.,
                t.fg,
            )),
        )
        .child(dynamic(move || {
            let st = status.get();
            if st.enabled && !st.binary_ready {
                line("尚未检测到 sayit-mcp 可执行文件，开发环境下运行 cargo build --bin sayit-mcp 后即可使用。", 12., 0xd97706)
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
                                    spawn(async move {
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
                            .tooltip(line(
                                "复制到 Claude Desktop、Cursor、Antigravity 或 Claude Code 的 mcpServers 配置中即可连接。",
                                12.,
                                t.fg,
                            )),
                        )
                        .child(
                            row(
                                "一键分析提示词",
                                action("复制提示词", move || {
                                    spawn(async move {
                                        match set_clipboard_text(crate::mcp::ANALYSIS_PROMPT).await {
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
                            .tooltip(line(
                                "连上后把这段提示词发给外部 AI，它会自动分析你的历史听写并生成个性设定建议。",
                                12.,
                                t.fg,
                            )),
                        ),
                    -4.,
                    true,
                    160.,
                )
            },
        ))
}

pub fn update_section(s: Studio) -> View {
    let t = theme();
    let version = app_version();
    let base_ver = parity_base_version();
    let check_now = move || check_updates_now(s, true);

    view()
        .child(group("软件更新").pt(px(22.)).pb(px(6.)))
        .child(dynamic(move || {
            let snap = s.update_check.get();
            view()
                .child(row(
                    "当前版本",
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(line(format!("v{version}"), 13., t.muted))
                        .child(if !NSH_UPDATER_INSTALL_SUPPORTED {
                            secondary("查看发布页", move || {
                                spawn(async move {
                                    if !nsh_core::element::open_url(RELEASES_PAGE).await {
                                        s.message.set("无法打开发布页面".into());
                                    }
                                });
                            })
                        } else if let Some(rel) = snap.available.clone() {
                            let label = if snap.ready_path.is_some() {
                                format!("安装 v{}", rel.version)
                            } else if snap.downloading {
                                "下载中…".into()
                            } else {
                                format!("更新 v{}", rel.version)
                            };
                            button(&label, true, move || {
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
                        }),
                ))
                .when(!NSH_UPDATER_INSTALL_SUPPORTED, |v| {
                    let warn_fg = if dark() { 0xf59e0b } else { 0xb45309 };
                    v.child(
                        view()
                            .gap(px(2.))
                            .child(
                                line(
                                    format!(
                                        "{} v{base_ver} · {NSH_UPDATER_PRODUCT_ID}",
                                        crate::i18n::t("开发测试版 · 对齐正式版")
                                    ),
                                    11.5,
                                    t.muted,
                                ),
                            )
                            .child(
                                line(NSH_UPDATER_DISABLED_REASON, 12., warn_fg)
                                    .line_height(nsh_core::LineHeight::Multiple(1.5)),
                            ),
                    )
                })
                .when(!snap.error.is_empty(), |v| {
                    v.child(line(snap.error.clone(), 12., RED))
                })
                .when(
                    NSH_UPDATER_INSTALL_SUPPORTED
                        && snap.error.is_empty()
                        && snap.checked
                        && snap.available.is_none(),
                    |v| v.child(line("软件已是当前通道最新", 12., t.subtle)),
                )
                .when_some(
                    (NSH_UPDATER_INSTALL_SUPPORTED && snap.error.is_empty())
                        .then_some(snap.available)
                        .flatten(),
                    |v, rel| {
                        let hint = if snap.ready_path.is_some() {
                            format!("新版本 v{} 安装包已校验就绪，点击立即安装", rel.version)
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
                view()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .px(px(8.))
                    .py(px(3.))
                    .child(line(
                        if NSH_UPDATER_INSTALL_SUPPORTED {
                            NSH_UPDATER_CHANNEL
                        } else {
                            "独立通道筹备中"
                        },
                        12.,
                        t.muted,
                    )),
            )
            .tooltip(line(
                "原生测试版与正式版完全隔离，待建立独立 nsh-beta 发布通道后启用应用内更新。",
                12.,
                t.fg,
            )),
        )
        .child(
            row(
                "自动检查更新",
                switch(
                    "自动检查更新",
                    move || NSH_UPDATER_INSTALL_SUPPORTED && s.prefs.with(|p| p.updater.auto_check),
                    move || {
                        if NSH_UPDATER_INSTALL_SUPPORTED {
                            s.prefs.update(|p| p.updater.auto_check = !p.updater.auto_check);
                        }
                    },
                )
                .disabled(!NSH_UPDATER_INSTALL_SUPPORTED),
            )
            .tooltip(line(
                "原生测试版尚未建立独立发布通道，已暂停自动检查更新，绝不拉取正式版安装包。",
                12.,
                t.fg,
            )),
        )
}

pub fn update_dialog(s: Studio) -> View {
    let t = theme();
    let version = app_version();
    let close = move || s.modal.set(None);
    view().child(dynamic(move || {
        let snap = s.update_check.get();
        let mut body = view().gap(px(14.));
        if let Some(rel) = snap.available.clone() {
            let url = rel.html_url.clone();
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
            body = body
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            line(format!("当前 v{version} → v{}", rel.version), 13.5, t.fg)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .when(rel.prerelease, |v| {
                            v.child(
                                view()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(t.line))
                                    .bg(rgb(t.surface))
                                    .px(px(6.))
                                    .py(px(1.))
                                    .child(line("测试版", 11., t.muted)),
                            )
                        })
                        .when(!rel.published_at.is_empty(), |v| {
                            v.child(line(format!("发布于 {}", rel.published_at), 12., t.subtle))
                        })
                        .when_some(size_text, |v, sz| v.child(line(sz, 12., t.subtle)))
                        .when_some(source_label, |v, src| {
                            v.child(line(format!("源：{src}"), 12., t.faint))
                        }),
                )
                .child(
                    text(if rel.body.is_empty() {
                        crate::i18n::t("暂无文字更新说明，可前往发布页查看完整变更。").into_owned()
                    } else {
                        rel.body
                    })
                    .font_family(FONT)
                    .text_size(px(13.))
                    .line_height(nsh_core::LineHeight::Multiple(1.6))
                    .text_color(rgb(t.muted)),
                );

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
                body = body.child(
                    view()
                        .gap(px(6.))
                        .child(line(status_text, 12., t.muted))
                        .child(
                            view()
                                .h(px(6.))
                                .rounded_full()
                                .bg(rgb(t.strong))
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
                body = body.child(line(
                    if NSH_UPDATER_INSTALL_SUPPORTED {
                        "安装包已完成 SHA-256 完整性校验，点击「立即安装」启动安装程序。"
                    } else {
                        NSH_UPDATER_DISABLED_REASON
                    },
                    12.,
                    if !NSH_UPDATER_INSTALL_SUPPORTED {
                        if dark() { 0xf59e0b } else { 0xb45309 }
                    } else if dark() {
                        t.success
                    } else {
                        0x047857
                    },
                ));
            } else if !snap.error.is_empty() {
                body = body.child(
                    line(snap.error.clone(), 12., RED)
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                );
            }

            let mut footer = view()
                .flex_row()
                .justify_end()
                .items_center()
                .gap(px(8.));

            if snap.downloading {
                footer = footer
                    .child(secondary("后台继续", close))
                    .child(secondary("取消下载", move || cancel_update_download(s)));
            } else if let Some(ready) = snap.ready_path.clone() {
                let dir = ready.parent().map(Path::to_path_buf);
                footer = footer
                    .child(secondary("稍后", close))
                    .when_some(dir, |v, folder| {
                        v.child(secondary("打开目录", move || {
                            let target = folder.clone();
                            spawn(async move {
                                let _ = nsh_core::element::open_path(target).await;
                            });
                        }))
                    })
                    .when(NSH_UPDATER_INSTALL_SUPPORTED, |v| {
                        v.child(
                            button(
                                if snap.installing {
                                    "正在启动…"
                                } else {
                                    "立即安装"
                                },
                                true,
                                move || install_downloaded_update(s),
                            )
                            .disabled(snap.installing),
                        )
                    });
            } else {
                let web_url = url.clone();
                footer = footer
                    .child(secondary("关闭", close))
                    .child(secondary("网页下载", move || {
                        let link = web_url.clone();
                        spawn(async move {
                            if !nsh_core::element::open_url(&link).await {
                                s.message.set("无法打开发布页面".into());
                            }
                        });
                    }))
                    .when(NSH_UPDATER_INSTALL_SUPPORTED && has_package, |v| {
                        v.child(button("下载更新", true, move || start_update_download(s)))
                    });
            }
            body = body.child(footer);
        } else {
            body = body
                .child(line("全部已是最新版本", 14., t.fg))
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .child(button("关闭", true, close)),
                );
        }
        body
    }))
}

fn level_bar_row(level: Signal<f32>, threshold: impl Fn() -> f32 + Copy + 'static) -> View {
    let t = theme();
    row(
        "实时电平",
        view()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .child(
                view()
                    .relative()
                    .w(px(184.))
                    .h(px(6.))
                    .rounded_full()
                    .bg(rgb(t.strong))
                    .child(
                        view()
                            .h_full()
                            .w(move || {
                                Length::from(relative((level.get() * 10.0).clamp(0.0, 1.0)))
                            })
                            .rounded_full()
                            .bg(move || {
                                let v = level.get();
                                rgb(if v >= threshold() {
                                    t.success
                                } else {
                                    t.accent
                                })
                            })
                            .transition()
                            .duration(duration(80.)),
                    )
                    .child(
                        view()
                            .absolute()
                            .top(px(-2.))
                            .left(move || {
                                Length::from(px((threshold() * 10.0).clamp(0.0, 1.0) * 182.))
                            })
                            .w(px(2.))
                            .h(px(10.))
                            .rounded_full()
                            .bg(rgb(t.fg)),
                    ),
            )
            .child(
                view()
                    .w(px(62.))
                    .items_end()
                    .child(dynamic(move || {
                        line(format!("{:.4}", level.get()), 12., t.subtle)
                    })),
            ),
    )
}

pub fn silence_section(s: Studio) -> View {
    let t = theme();
    let level = signal(0.0f32);

    if !s.preview {
        let active = computed(move || {
            let enabled = s
                .prefs
                .with(|p| p.silence.dictation_enabled || p.silence.subtitle_enabled);
            (enabled
                && s.busy.get().is_none()
                && s.page.get() == Page::Settings
                && s.tab.get() == 1
                && desk::window_state().is_some_and(|w| w.visible)
                && lifecycle() != Lifecycle::Background)
                .then(|| s.prefs.with(|p| (p.mic.clone(), p.dsp.clone())))
        });
        effect(move || {
            level.set(0.0);
            let Some((device, params)) = active.get() else {
                return;
            };
            let Ok(mut rx) = s.input.get().meter(device, params) else {
                return;
            };
            spawn(async move {
                while rx.changed().await.is_ok() {
                    match rx.borrow_and_update().clone() {
                        Ok(v) => {
                            if !level.try_set((v * 0.1).clamp(0.0, 1.0)) {
                                break;
                            }
                        }
                        Err(_) => {
                            level.try_set(0.0);
                            break;
                        }
                    }
                }
            });
        });
    }

    view()
        .child(
            group("静音断流")
                .pt(px(26.))
                .pb(px(4.))
                .tooltip(line(
                    "开启后，有声音时才向云端流式识别上传音频；持续安静达到设定时间后会暂停上传，再次有声音时自动恢复。本地识别模型不断开。",
                    12.,
                    t.fg,
                )),
        )
        .child(toggle(
            "语音输入",
            move || s.prefs.with(|p| p.silence.dictation_enabled),
            move || {
                s.prefs
                    .update(|p| p.silence.dictation_enabled = !p.silence.dictation_enabled)
            },
        ))
        .child(when(
            move || s.prefs.with(|p| p.silence.dictation_enabled),
            move || {
                slide(
                    view()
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
                        .child(level_bar_row(level, move || {
                            s.prefs.with(|p| p.silence.dictation_threshold)
                        })),
                    -4.,
                    true,
                    160.,
                )
            },
        ))
        .child(
            view().pt(px(8.)).child(toggle(
                "实时字幕",
                move || s.prefs.with(|p| p.silence.subtitle_enabled),
                move || {
                    s.prefs
                        .update(|p| p.silence.subtitle_enabled = !p.silence.subtitle_enabled)
                },
            )),
        )
        .child(when(
            move || s.prefs.with(|p| p.silence.subtitle_enabled),
            move || {
                slide(
                    view()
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
                        .child(level_bar_row(level, move || {
                            s.prefs.with(|p| p.silence.subtitle_threshold)
                        })),
                    -4.,
                    true,
                    160.,
                )
            },
        ))
}

fn danger_button(label: &'static str, click: impl Fn() + 'static) -> View {
    let t = theme();
    let tint = blend(t.bg, RED, 10);
    let hover_bg = blend(t.bg, RED, 18);
    action(label, click)
        .h(px(28.))
        .px(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(blend(t.bg, RED, 32)))
        .bg(rgb(tint))
        .hover(move |v| v.bg(rgb(hover_bg)))
        .child(line(label, 12.5, RED))
}

pub fn diagnostics_panel(s: Studio) -> View {
    let t = theme();
    let doc = s.document(Page::Dictation);
    let include_content = signal(false);
    let tick = signal(0u64);

    if !s.preview {
        effect(move || {
            let Some(deadline) = s.content_diag_until.get() else {
                return;
            };
            let _ = tick.get();
            if Instant::now() >= deadline {
                s.content_diag_until.set(None);
                return;
            }
            spawn(async move {
                timer(Duration::from_secs(15)).await;
                if s.content_diag_until.try_get().flatten().is_some()
                    && let Some(n) = tick.try_get()
                {
                    tick.try_set(n.wrapping_add(1));
                }
            });
        });
    }

    let remaining_minutes = move || -> Option<u64> {
        let _ = tick.get();
        let deadline = s.content_diag_until.get()?;
        let left = deadline.checked_duration_since(Instant::now())?;
        Some((left.as_secs() + 59) / 60)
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
                        s.prefs
                            .update(|p| p.diagnostics_verbose = !p.diagnostics_verbose)
                    },
                ))
                .child(
                    view()
                        .child(
                            row(
                                "临时正文日志",
                                switch(
                                    "临时正文日志",
                                    move || remaining_minutes().is_some(),
                                    move || {
                                        if s.content_diag_until.get_untracked().is_some() {
                                            s.content_diag_until.set(None);
                                        } else {
                                            s.modal.set(Some(CONTENT_DIAG_DIALOG));
                                        }
                                    },
                                ),
                            )
                            .tooltip(line(
                                "默认关闭；开启后记录输入文本，30 分钟后自动关闭，重启不会恢复。",
                                12.,
                                t.fg,
                            )),
                        )
                        .child(dynamic(move || {
                            if let Some(mins) = remaining_minutes() {
                                line(
                                    format!("包含输入文本，将在 {mins} 分钟内自动关闭。"),
                                    12.,
                                    0xd97706,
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
                        let Some(root) = effective_data_dir() else {
                            s.message.set("无法定位测试版日志目录".into());
                            return;
                        };
                        let dir = root.join(LOGS_DIR);
                        if let Err(e) = std::fs::create_dir_all(&dir) {
                            s.message.set(format!("无法创建日志目录：{e}"));
                            return;
                        }
                        spawn(async move {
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
                    .tooltip(line(
                        "复制不含隐私的软硬件配置与本地模型耗时摘要，适合直接粘贴到 GitHub Issue 或邮件。",
                        12.,
                        t.fg,
                    )),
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
                            .tooltip(line(
                                "默认仅包含版本、平台、不含隐私的设置和运行日志，不包含历史记录、密钥、音频或截图。",
                                12.,
                                t.fg,
                            )),
                        )
                        .child(when(
                            move || include_content.get(),
                            move || line("风险：导出包包含输入文本", 12., RED),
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
                                if s.try_go(Page::Developer) {
                                    s.tab.set(2);
                                }
                            }),
                        )
                        .tooltip(line(
                            "前往开发者运行记录检查软件上下文与听写诊断信息。",
                            12.,
                            t.fg,
                        )),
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
                                    .bg(rgb(t.surface))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .child(dynamic(move || {
                                        let lines = s.diag_log.get();
                                        if lines.is_empty() {
                                            view().into_element()
                                        } else {
                                            text(lines.join("\n"))
                                                .font_family("Consolas, monospace")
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
                    danger_button("重置测试版数据", move || {
                        s.modal.set(Some(RESET_DATA_DIALOG));
                    }),
                ))
                .child(
                    line("清空测试版设置、历史记录、已安装插件和本地模型等全部本地数据，恢复到刚安装时的状态；已保存的 API 密钥/凭据与正式版数据不受影响。不可撤销，请谨慎操作。", 12., t.subtle)
                        .line_height(nsh_core::LineHeight::Multiple(1.5)),
                ),
        )
}

pub fn content_diag_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || s.modal.set(None);
    view()
        .gap(px(16.))
        .child(
            line("临时正文日志会记录输入文本，可能包含隐私内容。确定开启 30 分钟吗？", 14., t.muted)
                .line_height(nsh_core::LineHeight::Multiple(1.6)),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(secondary("取消", close))
                .child(button("开启 30 分钟", true, move || {
                    s.content_diag_until
                        .set(Some(Instant::now() + CONTENT_DIAG_DURATION));
                    close();
                })),
        )
}

pub fn clear_logs_dialog(s: Studio) -> View {
    let t = theme();
    let close = move || s.modal.set(None);
    view()
        .gap(px(16.))
        .child(
            line("将清空测试版全部诊断日志，包括正文日志。此操作不可撤销。", 14., t.muted)
                .line_height(nsh_core::LineHeight::Multiple(1.6)),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(secondary("取消", close))
                .child(
                    action("清空日志", move || {
                        close();
                        if s.preview {
                            return;
                        }
                        if let Some(root) = effective_data_dir() {
                            match clear_diagnostic_logs(&root) {
                                Ok(_) => {
                                    s.content_diag_until.set(None);
                                    s.diag_log.set(Vec::new());
                                    s.message.set("诊断日志已清空".into());
                                }
                                Err(err) => s.message.set(err),
                            }
                        }
                    })
                    .h(px(30.))
                    .px(px(14.))
                    .rounded(px(6.))
                    .bg(rgb(RED))
                    .child(line("清空日志", 13., 0xffffff)),
                ),
        )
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
        .gap(px(16.))
        .child(
            line("将清空测试版设置、历史记录、已安装插件和本地模型等全部本地数据，恢复到刚安装时的状态；已保存的 API 密钥/凭据与正式版数据不受影响。此操作不可撤销。", 14., t.muted)
                .line_height(nsh_core::LineHeight::Multiple(1.6)),
        )
        .child(when(
            move || !err_msg.with(String::is_empty),
            move || {
                text(move || crate::i18n::t(&err_msg.get()).into_owned())
                    .font_family(FONT)
                    .text_size(px(13.))
                    .text_color(rgb(RED))
            },
        ))
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(
                    secondary("确认重置", move || {
                        if s.resetting.get_untracked() {
                            return;
                        }
                        if s.preview {
                            close();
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
                        if s.busy.get_untracked().is_some()
                            || s.downloads.progress.get_untracked().is_some()
                            || s.plugins.busy.get_untracked()
                            || s.update_check
                                .with_untracked(|u| u.downloading || u.installing)
                            || ime_busy
                        {
                            err_msg.set("请先结束当前录音、转写、输入法、插件或更新下载任务后再重置".into());
                            return;
                        }
                        let (Some(default_root), Some(active_root)) =
                            (nsh_core::element::data_dir(), effective_data_dir())
                        else {
                            err_msg.set("无法定位测试版数据目录".into());
                            return;
                        };
                        // 重置开始前立即作废并取消在途云端热词同步及防抖定时器，避免异步重置窗口内写回旧配置。
                        crate::lexicon_panel::invalidate_binding(s, true);
                        s.resetting.set(true);
                        err_msg.set(String::new());
                        spawn(async move {
                            // 重置前必须关闭插件登录窗口与输入法服务，并排空 MCP 异步写队列，避免旧数据回写磁盘或复活回内存。
                            s.pause_and_drain_mcp().await;
                            s.plugins.close_login_and_wait(None).await;
                            #[cfg(windows)]
                            s.ime.stop_and_wait().await;
                            let res = nsh_core::element::blocking(move || {
                                reset_isolated_test_data(&default_root, &active_root)
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            match res {
                                Ok(()) => {
                                    let _ = nsh_core::storage::Storage::remove_item("preferences");
                                    s.history.reset_all();
                                    let fresh = crate::settings::fresh_install_preferences(true);
                                    let models = engine::Models::detect(&fresh);
                                    s.prefs.set(fresh);
                                    crate::lexicon_panel::invalidate_binding(s, true);
                                    s.available.set(models);
                                    s.developer.set(false);
                                    s.diag_log.set(Vec::new());
                                    s.content_diag_until.set(None);
                                    s.update_check.set(UpdateSnapshot::default());
                                    s.lexicon.proposal.set(None);
                                    s.resetting.set(false);
                                    s.resume_mcp(true);
                                    s.modal.set(None);
                                    s.message.set(
                                        "测试版本地数据已重置；若曾更改数据目录，重启测试版后完全生效"
                                            .into(),
                                    );
                                }
                                Err(err) => {
                                    s.resetting.set(false);
                                    s.resume_mcp(false);
                                    err_msg.set(format!("重置失败：{err}"));
                                }
                            }
                        });
                    })
                    .hover(|v| v.border_color(rgb(RED)))
                    .disabled(move || s.resetting.get()),
                )
                .child(button("取消", true, close).disabled(move || s.resetting.get())),
        )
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
            assert_eq!(read_u16(zip, pos + 14), 0x0021); // valid DOS date 1980-01-01
            let crc = read_u32(zip, pos + 16);
            let comp = read_u32(zip, pos + 20) as usize;
            let uncomp = read_u32(zip, pos + 24) as usize;
            assert_eq!(comp, uncomp);
            let nlen = read_u16(zip, pos + 28) as usize;
            let local_off = read_u32(zip, pos + 42) as usize;
            let name = String::from_utf8(zip[pos + 46..pos + 46 + nlen].to_vec()).unwrap();
            pos += 46 + nlen;

            assert_eq!(read_u32(zip, local_off), 0x0403_4b50);
            let lnlen = read_u16(zip, local_off + 26) as usize;
            assert_eq!(lnlen, nlen);
            let data_start = local_off + 30 + lnlen;
            let payload = zip[data_start..data_start + comp].to_vec();
            assert_eq!(crc32_ieee(&payload), crc);
            entries.push((name, payload));
        }
        assert_eq!(pos, eocd);
        entries
    }

    #[test]
    fn zip_diagnostic_bundle_is_valid_pkzip_filters_content_logs_and_never_includes_credentials() {
        let root = temp_dir("diagzip");
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::create_dir_all(root.join("credentials")).unwrap();
        std::fs::write(root.join("logs/runtime.log"), b"ok-line").unwrap();
        std::fs::write(root.join("logs/content-2026.log"), b"secret-a").unwrap();
        std::fs::write(root.join("logs/Say-It-Content-2026.log"), b"secret-b").unwrap();
        std::fs::write(root.join("credentials/vault.enc"), b"master-secret").unwrap();

        let no_content = build_diagnostic_bundle(Some(&root), br#"{"ok":true}"#, false).unwrap();
        let parsed_nc = parse_zip_entries(&no_content);
        let names_nc: Vec<_> = parsed_nc.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names_nc, vec!["meta.json", "logs/runtime.log"]);
        assert_eq!(parsed_nc[1].1, b"ok-line");

        let with_content = build_diagnostic_bundle(Some(&root), br#"{"ok":true}"#, true).unwrap();
        let parsed_wc = parse_zip_entries(&with_content);
        assert_eq!(parsed_wc.len(), 4);
        assert!(parsed_wc.iter().any(|(n, d)| n == "logs/content-2026.log" && d == b"secret-a"));
        assert!(parsed_wc
            .iter()
            .any(|(n, d)| n == "logs/Say-It-Content-2026.log" && d == b"secret-b"));
        assert!(!parsed_wc.iter().any(|(n, _)| n.contains("credentials")));

        assert_eq!(clear_diagnostic_logs(&root).unwrap(), 3);
        assert!(root.join("credentials/vault.enc").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn isolated_migration_and_reset_reject_prod_nonempty_nested_and_unlock_after_restart() {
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
        std::fs::write(default_root.join("logs/app.log"), b"hello").unwrap();
        std::fs::write(default_root.join("model-packs/m.bin"), b"weights").unwrap();
        std::fs::write(default_root.join("connectors/p.json"), b"{}").unwrap();

        // 禁止迁移到正式版目录或自身子目录。
        assert!(resolve_target_root(&prod_dir, &default_root, &default_root).is_err());
        let nested = default_root.join("sub");
        std::fs::create_dir_all(&nested).unwrap();
        assert!(resolve_target_root(&nested, &default_root, &default_root).is_err());

        // 禁止迁移到非空的 SayItBetaData 目录。
        let nonempty_parent = temp_dir("dataroot-nonempty");
        let nonempty_sub = nonempty_parent.join(CUSTOM_ROOT_SUBDIR);
        std::fs::create_dir_all(&nonempty_sub).unwrap();
        std::fs::write(nonempty_sub.join("other.txt"), b"existing").unwrap();
        assert!(resolve_target_root(&nonempty_parent, &default_root, &default_root).is_err());

        // 正常迁移创建独立的 SayItBetaData 子目录，且 credentials 留在默认私有目录。
        let mut last_progress = (0, 0);
        let st = migrate_test_data_root(&default_root, &default_root, &target_parent, |c, t| {
            last_progress = (c, t);
        })
        .unwrap();
        assert!(st.is_custom);
        assert!(st.restart_required);
        assert_eq!(last_progress, (3, 3));
        let expected_dst = canonical_or_lexical(&target_parent).join(CUSTOM_ROOT_SUBDIR);
        assert!(expected_dst.join("mcp-config.json").is_file());
        assert!(expected_dst.join("logs/app.log").is_file());
        assert!(expected_dst.join("model-packs/m.bin").is_file());
        assert!(!expected_dst.join("credentials").exists());
        assert!(default_root.join("credentials/vault.enc").is_file());

        // 模拟重启后 active_root == configured_root，应自动解除锁定并允许恢复默认位置。
        let restarted = load_data_root_status(&default_root, &expected_dst);
        assert!(restarted.is_custom);
        assert!(!restarted.restart_required);

        // 重置清理默认与自定义两处目录的白名单数据（含 model-packs 和 connectors），绝不触碰 credentials。
        reset_isolated_test_data(&default_root, &expected_dst).unwrap();
        assert!(!expected_dst.join("model-packs").exists());
        assert!(!default_root.join("mcp-config.json").exists());
        assert!(!default_root.join("connectors").exists());
        assert!(!default_root.join(POINTER_FILE).exists());
        assert!(default_root.join("credentials/vault.enc").is_file());

        // Windows 2 字符盘符预览与规范化一致
        assert_eq!(preview_target_root("D:", &default_root), r"D:\SayItBetaData");
        assert_eq!(preview_target_root(r"D:\", &default_root), r"D:\SayItBetaData");
        #[cfg(windows)]
        assert!(normalize_user_input_path("D:").is_absolute());

        let _ = std::fs::remove_dir_all(&default_root);
        let _ = std::fs::remove_dir_all(&target_parent);
        let _ = std::fs::remove_dir_all(&nonempty_parent);
        let _ = std::fs::remove_dir_all(prod_dir.parent().unwrap());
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
        assert!(summary.contains("SayIt Diagnostics Summary"));
        assert!(summary.contains("Qwen3-ASR-0.6B"));
        assert!(summary.contains("load=420ms, warmup=180ms"));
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
        let _ = std::fs::remove_dir_all(&dir);

        // 版本号与产品身份不得冒用正式版 tauri.conf.json。
        assert_eq!(crate::ID, NSH_UPDATER_PRODUCT_ID);
        assert!(app_version().contains("nsh-beta"));
        assert_ne!(app_version(), parity_base_version());
    }
}
