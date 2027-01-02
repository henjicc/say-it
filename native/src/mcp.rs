//! 外部 AI（MCP）数据桥接、目录归属校验与字幕过滤单源同步。
//!
//! 正式版直接读写当前有效数据目录，测试版隔离模式（`beta-isolated`）严格校验 `.sayit-nsh-beta-root.json` 归属标记。
//! - 听写历史与个性设定：原生版为主权威源，开启 MCP 时向 `nsh-mcp-history.json` / `nsh-mcp-persona.json`
//!   单向原子投影，关闭 MCP 或切换/重置目录时立即撤权并清理投影文件。
//! - 实时字幕过滤：`subtitle-filter.json` 为桌面端唯一持久化权威源，与 `sayit-mcp` 共享同一文件并热同步。
//! - 个性设定提案：`persona-proposal.json` 由 `sayit-mcp` 原子写入，原生版读取并确认应用或忽略。

use crate::application::{
    Preferences,
    local_rules_schema::{
        MAX_FILTER_FILE_BYTES, SUBTITLE_FILTER_FILE, SubtitleFilterConfig,
        sanitize_subtitle_filter_config, write_filter_config_atomically,
    },
};
use crate::settings_ext::{path_is_production_dir, strip_verbatim, touches_production_dir};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub const MCP_CONFIG_FILE: &str = "mcp-config.json";
pub const PROPOSAL_FILE: &str = "persona-proposal.json";
pub const BETA_ROOT_MARKER_FILE: &str = ".sayit-nsh-beta-root.json";
pub const BETA_PRODUCT_ID: &str = "com.henjicc.sayit.nshbeta";
pub const NSH_MCP_HISTORY_FILE: &str = "nsh-mcp-history.json";
pub const NSH_MCP_PERSONA_FILE: &str = "nsh-mcp-persona.json";
const MAX_MARKER_BYTES: u64 = 4 * 1024;

pub const ANALYSIS_PROMPT: &str = "请使用 sayit MCP 工具：先调用 get_recent_dictations（读取我最近 30 天的听写记录）和 get_persona_settings（读取当前个性设定），分析我的高频专有名词、行业/工作背景以及常见口误/听错词，然后调用 propose_persona_update 为我生成一份精炼的「常用词 + 个人背景 + 自动替换规则」优化建议。";

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct McpConfig {
    enabled: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct BetaRootMarker {
    product_id: String,
    schema_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NshHistoryEntry {
    created_at: i64,
    app_name: String,
    source_text: String,
    output_text: String,
    final_text: Option<String>,
    smart_processing_applied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NshHistorySnapshot {
    schema_version: u32,
    product_id: String,
    history_enabled: bool,
    save_history: bool,
    entries: Vec<NshHistoryEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonaReplaceRule {
    pub find: String,
    pub replacement: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonaSnapshotData {
    pub hotwords: Vec<String>,
    pub context_template: String,
    pub local_rules_enabled: bool,
    pub replace_rules: Vec<PersonaReplaceRule>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NshPersonaSnapshot {
    schema_version: u32,
    product_id: String,
    hotwords: Vec<String>,
    context_template: String,
    local_rules_enabled: bool,
    replace_rules: Vec<PersonaReplaceRule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpStatus {
    pub enabled: bool,
    pub binary_path: String,
    pub binary_ready: bool,
    pub data_dir: String,
    pub config_json: String,
    pub pending_proposal: Option<PersonaProposal>,
}

const MAX_PROPOSAL_FILE_BYTES: u64 = 64 * 1024;
const MAX_PROPOSAL_HOTWORDS: usize = 50;
const MAX_PROPOSAL_RULES: usize = 50;
const MAX_PROPOSAL_CONTEXT_CHARS: usize = 2_000;
const MAX_PROPOSAL_SUMMARY_CHARS: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedReplaceRule {
    pub find: String,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonaProposal {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub add_hotwords: Vec<String>,
    #[serde(default)]
    pub context_template: Option<String>,
    #[serde(default)]
    pub add_replace_rules: Vec<ProposedReplaceRule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

/// 统一链接判定：Rust 标准库在 Windows 上已将符号链接（`IO_REPARSE_TAG_SYMLINK`）与
/// NTFS 目录联接点（`IO_REPARSE_TAG_MOUNT_POINT`）均识别为 `is_symlink()`，且不误拦 OneDrive 云占位文件。
pub fn is_link_or_junction(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// 校验已有目录为非链接且在测试版隔离模式下不指向正式版数据目录；绝不穿越符号链接或联接点操作文件。
fn validate_existing_beta_dir(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_absolute() || touches_production_dir(dir) {
        return Err("数据目录非法或指向正式版目录，已拒绝操作".into());
    }
    let meta =
        std::fs::symlink_metadata(dir).map_err(|e| format!("读取数据目录属性失败：{e}"))?;
    if is_link_or_junction(&meta) || !meta.is_dir() {
        return Err("数据目录是符号链接、联接点或非目录，已拒绝操作".into());
    }
    let canon = std::fs::canonicalize(dir)
        .map(strip_verbatim)
        .map_err(|e| format!("解析数据目录真实路径失败：{e}"))?;
    if touches_production_dir(&canon) {
        return Err("数据目录真实路径指向正式版目录，已拒绝操作".into());
    }
    Ok(canon)
}

fn validate_existing_beta_dir_strict(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_absolute() || path_is_production_dir(dir) {
        return Err("数据目录非法或指向正式版目录，已拒绝操作".into());
    }
    let meta =
        std::fs::symlink_metadata(dir).map_err(|e| format!("读取数据目录属性失败：{e}"))?;
    if is_link_or_junction(&meta) || !meta.is_dir() {
        return Err("数据目录是符号链接、联接点或非目录，已拒绝操作".into());
    }
    let canon = std::fs::canonicalize(dir)
        .map(strip_verbatim)
        .map_err(|e| format!("解析数据目录真实路径失败：{e}"))?;
    if path_is_production_dir(&canon) {
        return Err("数据目录真实路径指向正式版目录，已拒绝操作".into());
    }
    Ok(canon)
}

pub fn ensure_beta_root_marker_strict(dir: &Path) -> Result<(), String> {
    if !dir.is_absolute() || path_is_production_dir(dir) {
        return Err("数据目录非法或指向正式版目录，拒绝写入原生测试版归属标记".into());
    }
    crate::settings_ext::verify_no_link_in_ancestors_for_mode(dir, true)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let canon = validate_existing_beta_dir_strict(dir)?;
    let marker_path = canon.join(BETA_ROOT_MARKER_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&marker_path)
        && (is_link_or_junction(&meta) || !meta.is_file())
    {
        return Err("归属标记路径是符号链接或非普通文件，已拒绝".into());
    }
    if verify_beta_root_marker(&canon).is_ok() {
        return Ok(());
    }
    let payload = serde_json::to_vec_pretty(&BetaRootMarker {
        product_id: BETA_PRODUCT_ID.to_owned(),
        schema_version: 1,
    })
    .map_err(|e| e.to_string())?;
    crate::services::write_private_file_atomically(&marker_path, &payload)
        .map_err(|e| format!("写入原生测试版归属标记失败：{e}"))
}

pub fn ensure_beta_root_marker(dir: &Path) -> Result<(), String> {
    if crate::identity::IS_BETA {
        return ensure_beta_root_marker_strict(dir);
    }
    if !dir.is_absolute() {
        return Err("数据目录非法，已拒绝操作".into());
    }
    crate::settings_ext::verify_no_link_in_ancestors(dir)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let _ = validate_existing_beta_dir(dir)?;
    Ok(())
}

pub fn verify_beta_root_marker(dir: &Path) -> Result<(), String> {
    let canon = validate_existing_beta_dir_strict(dir)?;
    let marker_path = canon.join(BETA_ROOT_MARKER_FILE);
    let meta = std::fs::symlink_metadata(&marker_path)
        .map_err(|_| "目录缺少原生测试版归属标记".to_string())?;
    if is_link_or_junction(&meta) || !meta.is_file() || meta.len() > MAX_MARKER_BYTES {
        return Err("原生测试版归属标记无效".into());
    }
    let text =
        std::fs::read_to_string(&marker_path).map_err(|e| format!("读取归属标记失败：{e}"))?;
    let marker: BetaRootMarker =
        serde_json::from_str(&text).map_err(|e| format!("解析归属标记失败：{e}"))?;
    if marker.product_id != BETA_PRODUCT_ID || marker.schema_version != 1 {
        return Err("目录归属产品与原生测试版不匹配".into());
    }
    Ok(())
}

pub fn read_file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if is_link_or_junction(&meta) || !meta.is_file() {
        return None;
    }
    Some(FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

pub fn data_dir() -> Option<PathBuf> {
    crate::settings_ext::effective_data_dir()
}

pub fn sanitize_proposal(mut proposal: PersonaProposal) -> PersonaProposal {
    proposal.summary = proposal
        .summary
        .trim()
        .chars()
        .take(MAX_PROPOSAL_SUMMARY_CHARS)
        .collect();
    proposal.add_hotwords.truncate(MAX_PROPOSAL_HOTWORDS);
    proposal.add_hotwords.retain(|word| {
        let trimmed = word.trim();
        !trimmed.is_empty() && trimmed.chars().count() <= crate::application::MAX_HOTWORD_CHARS
    });
    for word in &mut proposal.add_hotwords {
        *word = word.trim().to_owned();
    }
    proposal.add_replace_rules.truncate(MAX_PROPOSAL_RULES);
    proposal.add_replace_rules.retain(|rule| {
        let find = rule.find.trim();
        !find.is_empty() && find.chars().count() <= 128 && rule.replacement.chars().count() <= 128
    });
    for rule in &mut proposal.add_replace_rules {
        rule.find = rule.find.trim().to_owned();
    }
    if let Some(template) = proposal.context_template.as_mut() {
        let trimmed: String = template
            .trim()
            .chars()
            .take(MAX_PROPOSAL_CONTEXT_CHARS)
            .collect();
        if trimmed.is_empty() {
            proposal.context_template = None;
        } else {
            *template = trimmed;
        }
    }
    proposal
}

pub fn read_proposal(dir: &Path) -> Option<PersonaProposal> {
    let canon = validate_existing_beta_dir(dir).ok()?;
    let path = canon.join(PROPOSAL_FILE);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if is_link_or_junction(&meta) || !meta.is_file() || meta.len() > MAX_PROPOSAL_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let proposal = serde_json::from_str::<PersonaProposal>(&text).ok()?;
    Some(sanitize_proposal(proposal))
}

pub fn dismiss_proposal(dir: &Path) -> Result<(), String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let canon = validate_existing_beta_dir(dir)?;
    let path = canon.join(PROPOSAL_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&path)
        && !is_link_or_junction(&meta)
        && meta.is_file()
    {
        std::fs::remove_file(&path).map_err(|e| format!("清理提案失败：{e}"))?;
    }
    Ok(())
}

pub fn resolve_mcp_binary() -> (PathBuf, bool) {
    let suffix = std::env::consts::EXE_SUFFIX;
    let bin_name = format!("sayit-mcp{suffix}");
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let sibling = parent.join(&bin_name);
        if sibling.is_file() {
            return (sibling, true);
        }
    }
    #[cfg(debug_assertions)]
    {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        for candidate in [
            manifest_dir.join("target").join("debug").join(&bin_name),
            manifest_dir
                .join("target")
                .join("sdk")
                .join("debug")
                .join(&bin_name),
        ] {
            if candidate.is_file() {
                return (candidate, true);
            }
        }
        if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
            let nsh_sdk = PathBuf::from(&target_dir)
                .join("nsh")
                .join("sdk")
                .join("debug")
                .join(&bin_name);
            if nsh_sdk.is_file() {
                return (nsh_sdk, true);
            }
            let from_env = PathBuf::from(target_dir).join("debug").join(&bin_name);
            if from_env.is_file() {
                return (from_env, true);
            }
        }
        let dev_bin = manifest_dir
            .join("..")
            .join("src-tauri")
            .join("target")
            .join("debug")
            .join(&bin_name);
        let ready = dev_bin.is_file();
        return (dev_bin, ready);
    }
    #[cfg(not(debug_assertions))]
    {
        (PathBuf::from(bin_name), false)
    }
}

pub fn read_enabled(dir: &Path) -> bool {
    let Ok(canon) = validate_existing_beta_dir(dir) else {
        return false;
    };
    let path = canon.join(MCP_CONFIG_FILE);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if is_link_or_junction(&meta) || !meta.is_file() || meta.len() > MAX_MARKER_BYTES {
        return false;
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<McpConfig>(&text).ok())
        .is_some_and(|cfg| cfg.enabled)
}

// 写快照和切换授权必须串行，避免关闭后仍有在途写入重新生成私人数据。
static SNAPSHOT_LOCK: Mutex<()> = Mutex::new(());

fn remove_file_if_regular(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if !is_link_or_junction(&meta) && meta.is_file() => {
            std::fs::remove_file(path).map_err(|e| format!("清理 MCP 文件失败：{e}"))
        }
        Ok(_) => Err("MCP 文件不是普通文件，已拒绝清理".into()),
        Err(e) => Err(format!("检查 MCP 文件失败：{e}")),
    }
}

fn clear_snapshots(dir: &Path) -> Result<(), String> {
    clear_files(dir, &[NSH_MCP_HISTORY_FILE, NSH_MCP_PERSONA_FILE])
}

fn clear_files(dir: &Path, names: &[&str]) -> Result<(), String> {
    let errors: Vec<_> = names
        .iter()
        .filter_map(|name| {
            remove_file_if_regular(&dir.join(name))
                .err()
                .map(|e| format!("{name}：{e}"))
        })
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

#[cfg(test)]
fn set_enabled(dir: &Path, enabled: bool) -> Result<McpStatus, String> {
    configure(dir, enabled, |_| Ok(()))
}

/// 正式版由 `sayit-mcp` 直读 `history.sqlite3` 与 `storage.json`，无需落盘明文听写历史快照；
/// 仅测试版严格隔离模式依赖 `nsh-mcp-history.json`。
const WRITE_HISTORY_SNAPSHOT: bool = crate::identity::IS_BETA;

pub fn disable(dir: &Path) -> Result<McpStatus, String> {
    configure(dir, false, |_| Ok(()))
}

/// 回退启动旧版安装器成功后清理明文快照，保持 `mcp-config.json` 原开关不变。
pub fn clear_snapshots_for_rollback(dir: &Path) -> Result<(), String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let _serial = SNAPSHOT_LOCK.lock().map_err(|_| "MCP 同步异常")?;
    let canon = match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        _ => validate_existing_beta_dir(dir)?,
    };
    clear_snapshots(&canon)
}

/// 清空历史后立即清理明文历史快照；若 MCP 未启用，同时清理残留的个性设定快照。
/// 调用方已持有数据写门控，此处不再重入 `try_enter_data_write`。
pub fn clear_snapshots_on_history_clear(dir: &Path) -> Result<(), String> {
    let _serial = SNAPSHOT_LOCK.lock().map_err(|_| "MCP 同步异常")?;
    let canon = match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        _ => validate_existing_beta_dir(dir)?,
    };
    if read_enabled(&canon) {
        remove_file_if_regular(&canon.join(NSH_MCP_HISTORY_FILE))
    } else {
        clear_snapshots(&canon)
    }
}

fn configure(
    dir: &Path,
    enabled: bool,
    prepare: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<McpStatus, String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let _serial = SNAPSHOT_LOCK.lock().map_err(|_| "MCP 同步异常")?;
    let canon = if enabled {
        ensure_beta_root_marker(dir)?;
        validate_existing_beta_dir(dir)?
    } else {
        match std::fs::symlink_metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(build_status(dir)),
            _ => validate_existing_beta_dir(dir)?,
        }
    };
    let cfg_path = canon.join(MCP_CONFIG_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&cfg_path)
        && (is_link_or_junction(&meta) || !meta.is_file())
    {
        return Err("MCP 配置文件是符号链接或非普通文件，已拒绝写入".into());
    }
    let payload = serde_json::to_vec_pretty(&McpConfig { enabled }).map_err(|e| e.to_string())?;
    // 快照准备失败时不发布授权，且清除本次写入的部分数据。
    let publish = || {
        crate::services::write_private_file_atomically(&cfg_path, &payload)
            .map_err(|e| format!("保存 MCP 配置失败：{e}"))
    };
    if enabled {
        if !read_enabled(&canon) {
            clear_snapshots(&canon)?;
            if let Err(error) = prepare(&canon).and_then(|_| publish()) {
                clear_snapshots(&canon).map_err(|e| format!("{error}；{e}"))?;
                return Err(error);
            }
        }
    } else {
        publish()?;
    }
    if !enabled {
        clear_snapshots(&canon)?;
    }
    Ok(build_status(&canon))
}

pub fn revoke_dir(dir: &Path) -> Result<(), String> {
    let canon = validate_existing_beta_dir(dir)?;
    clear_files(
        &canon,
        &[
            MCP_CONFIG_FILE,
            NSH_MCP_HISTORY_FILE,
            NSH_MCP_PERSONA_FILE,
            PROPOSAL_FILE,
        ],
    )
}

pub fn build_status(dir: &Path) -> McpStatus {
    let enabled = read_enabled(dir);
    let (binary_path, binary_ready) = resolve_mcp_binary();
    let binary_str = binary_path.to_string_lossy().into_owned();
    let data_str = dir.to_string_lossy().into_owned();
    let args = if crate::identity::IS_BETA {
        vec![
            "--data-dir".to_owned(),
            data_str.clone(),
            "--strict-data-dir".to_owned(),
        ]
    } else {
        vec!["--data-dir".to_owned(), data_str.clone()]
    };
    let config_json = serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "sayit": {
                "command": binary_str,
                "args": args
            }
        }
    }))
    .unwrap_or_default();
    McpStatus {
        enabled,
        binary_path: binary_str,
        binary_ready,
        data_dir: data_str,
        config_json,
        pending_proposal: read_proposal(dir),
    }
}

pub fn extract_persona_snapshot(prefs: &Preferences) -> PersonaSnapshotData {
    let hotwords = prefs
        .hotwords
        .iter()
        .map(|h| h.text.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let replace_rules = prefs
        .rule_table
        .iter()
        .filter(|r| r.is_find_mode() && !r.find.trim().is_empty())
        .map(|r| PersonaReplaceRule {
            find: r.find.trim().to_owned(),
            replacement: r.replacement.clone(),
            enabled: r.enabled,
        })
        .collect();
    PersonaSnapshotData {
        hotwords,
        context_template: prefs.context.clone(),
        local_rules_enabled: prefs.rules,
        replace_rules,
    }
}

pub fn sync_history_snapshot(
    dir: &Path,
    records: &[crate::history::Record],
    history_enabled: bool,
    save_history: bool,
) -> Result<(), String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let _serial = SNAPSHOT_LOCK.lock().map_err(|_| "MCP 同步异常")?;
    let canon = validate_existing_beta_dir(dir)?;
    if !WRITE_HISTORY_SNAPSHOT || !read_enabled(&canon) {
        return remove_file_if_regular(&canon.join(NSH_MCP_HISTORY_FILE));
    }
    if history_enabled && save_history && !records.iter().any(|r| r.is_persisted_dictation()) {
        return remove_file_if_regular(&canon.join(NSH_MCP_HISTORY_FILE));
    }
    write_history(&canon, records, history_enabled, save_history)
}

fn write_history(
    canon: &Path,
    records: &[crate::history::Record],
    history_enabled: bool,
    save_history: bool,
) -> Result<(), String> {
    let entries = if history_enabled {
        records
            .iter()
            .filter(|r| r.is_persisted_dictation())
            .map(|r| {
                let (output_text, final_text) = if !r.original.is_empty() {
                    (r.original.clone(), Some(r.text.clone()))
                } else {
                    (r.text.clone(), None)
                };
                let source_text = if !r.source.is_empty() {
                    r.source.clone()
                } else {
                    output_text.clone()
                };
                let smart_processing_applied = r.smart_processing_applied
                    || (!r.source.is_empty() && r.source != output_text);
                NshHistoryEntry {
                    created_at: r.created_at,
                    app_name: r.app_name.clone(),
                    source_text,
                    output_text,
                    final_text,
                    smart_processing_applied,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let snapshot = NshHistorySnapshot {
        schema_version: 1,
        product_id: crate::identity::PRODUCT_ID.to_owned(),
        history_enabled,
        save_history: history_enabled && save_history,
        entries,
    };
    let payload = serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
    crate::services::write_private_file_atomically(&canon.join(NSH_MCP_HISTORY_FILE), &payload)
        .map_err(|e| format!("同步 MCP 听写历史快照失败：{e}"))
}

pub fn sync_persona_snapshot(dir: &Path, data: &PersonaSnapshotData) -> Result<(), String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let _serial = SNAPSHOT_LOCK.lock().map_err(|_| "MCP 同步异常")?;
    let canon = validate_existing_beta_dir(dir)?;
    if !read_enabled(&canon) {
        return remove_file_if_regular(&canon.join(NSH_MCP_PERSONA_FILE));
    }
    write_persona(&canon, data)
}

pub fn enable_with_snapshots(
    dir: &Path,
    records: &[crate::history::Record],
    history_enabled: bool,
    save_history: bool,
    data: &PersonaSnapshotData,
) -> Result<McpStatus, String> {
    configure(dir, true, |canon| {
        if WRITE_HISTORY_SNAPSHOT
            && (!history_enabled
                || !save_history
                || records.iter().any(|r| r.is_persisted_dictation()))
        {
            write_history(canon, records, history_enabled, save_history)?;
        } else {
            remove_file_if_regular(&canon.join(NSH_MCP_HISTORY_FILE))?;
        }
        write_persona(canon, data)
    })
}

fn write_persona(canon: &Path, data: &PersonaSnapshotData) -> Result<(), String> {
    let snapshot = NshPersonaSnapshot {
        schema_version: 1,
        product_id: crate::identity::PRODUCT_ID.to_owned(),
        hotwords: data.hotwords.clone(),
        context_template: data.context_template.clone(),
        local_rules_enabled: data.local_rules_enabled,
        replace_rules: data.replace_rules.clone(),
    };
    let payload = serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
    crate::services::write_private_file_atomically(&canon.join(NSH_MCP_PERSONA_FILE), &payload)
        .map_err(|e| format!("同步 MCP 个性设定快照失败：{e}"))
}

pub fn load_subtitle_filter_file(
    dir: &Path,
) -> Result<Option<(SubtitleFilterConfig, FileStamp)>, String> {
    let canon = validate_existing_beta_dir(dir)?;
    let path = canon.join(SUBTITLE_FILTER_FILE);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("读取字幕过滤文件属性失败：{err}")),
    };
    if is_link_or_junction(&meta) || !meta.is_file() || meta.len() > MAX_FILTER_FILE_BYTES {
        return Err("字幕过滤配置文件无效或超出大小限制".into());
    }
    let stamp = FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    };
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("读取字幕过滤配置失败：{e}"))?;
    let parsed = serde_json::from_str::<SubtitleFilterConfig>(&text)
        .map_err(|e| format!("解析字幕过滤配置失败：{e}"))?;
    Ok(Some((sanitize_subtitle_filter_config(parsed), stamp)))
}

pub fn save_subtitle_filter_file(
    dir: &Path,
    config: &SubtitleFilterConfig,
) -> Result<(SubtitleFilterConfig, FileStamp), String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    ensure_beta_root_marker(dir)?;
    let canon = validate_existing_beta_dir(dir)?;
    let sanitized = sanitize_subtitle_filter_config(config.clone());
    let path = canon.join(SUBTITLE_FILTER_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&path)
        && (is_link_or_junction(&meta) || !meta.is_file())
    {
        return Err("字幕过滤配置文件是符号链接或非普通文件，已拒绝写入".into());
    }
    write_filter_config_atomically(&path, &sanitized)?;
    let stamp = read_file_stamp(&path).unwrap_or(FileStamp {
        modified: None,
        len: 0,
    });
    Ok((sanitized, stamp))
}

#[derive(Default)]
struct FilterSyncState {
    dir: Option<PathBuf>,
    /// UI 侧期望落盘的最新配置；仅在收到新 UI 编辑或已确认外部变更时推进，防止旧写盘回调倒退引发 ABA 分裂。
    desired_config: SubtitleFilterConfig,
    /// 最近一次已确认落盘或从磁盘读回的元数据指纹。
    disk_stamp: Option<FileStamp>,
    write_seq: u64,
    inflight: usize,
    last_write_failed: bool,
    initialized: bool,
}

/// 桌面端 `subtitle-filter.json` 单源同步协调器：
/// - 启动时以磁盘 `subtitle-filter.json` 为权威（缺失时从旧偏好一次性迁移写入）；
/// - UI 修改分配单调写序号 `write_seq` 并串行写盘，旧写盘回调绝不覆盖较新编辑（防 ABA）；
/// - 轮询外部变更携带捕获时的 `seen_seq`，回到主线程应用前再核对 `write_seq` 与在途写计数，绝不覆盖并发 UI 编辑。
#[derive(Clone, Default)]
pub struct SubtitleFilterBridge {
    inner: Arc<Mutex<FilterSyncState>>,
}

impl SubtitleFilterBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// 重置数据后清空内部缓存状态并递增写序号，使一切在途轮询结果自动失效。
    pub fn reset(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.dir = None;
        guard.desired_config = SubtitleFilterConfig::default();
        guard.disk_stamp = None;
        guard.write_seq = guard.write_seq.wrapping_add(1);
        guard.inflight = 0;
        guard.last_write_failed = false;
        guard.initialized = false;
    }

    /// 启动初始化：优先从 `subtitle-filter.json` 读取；若文件尚不存在，将当前偏好一次性落盘为权威源。
    pub fn bootstrap(
        &self,
        dir: &Path,
        current_pref: &SubtitleFilterConfig,
    ) -> SubtitleFilterConfig {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let resolved = match load_subtitle_filter_file(dir) {
            Ok(Some((loaded, stamp))) => {
                guard.dir = Some(dir.to_path_buf());
                guard.desired_config = loaded.clone();
                guard.disk_stamp = Some(stamp);
                guard.last_write_failed = false;
                guard.initialized = true;
                loaded
            }
            Ok(None) => {
                let sanitized = sanitize_subtitle_filter_config(current_pref.clone());
                let saved = save_subtitle_filter_file(dir, &sanitized);
                guard.dir = Some(dir.to_path_buf());
                guard.desired_config = sanitized.clone();
                guard.disk_stamp = saved.as_ref().ok().map(|(_, st)| *st);
                guard.last_write_failed = saved.is_err();
                guard.initialized = true;
                sanitized
            }
            Err(_) => {
                let sanitized = sanitize_subtitle_filter_config(current_pref.clone());
                guard.dir = Some(dir.to_path_buf());
                guard.desired_config = sanitized.clone();
                guard.disk_stamp = read_file_stamp(&dir.join(SUBTITLE_FILTER_FILE));
                guard.last_write_failed = false;
                guard.initialized = true;
                sanitized
            }
        };
        resolved
    }

    /// 原子判定本次 UI 变更是否需要写盘并登记一次在途写入；返回 `Some(write_seq)` 表示需要入队写盘。
    pub fn begin_ui_write(&self, dir: &Path, next: &SubtitleFilterConfig) -> Option<u64> {
        let sanitized = sanitize_subtitle_filter_config(next.clone());
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.initialized
            && !guard.last_write_failed
            && guard.dir.as_deref() == Some(dir)
            && guard.desired_config == sanitized
        {
            return None;
        }
        guard.write_seq = guard.write_seq.wrapping_add(1);
        guard.dir = Some(dir.to_path_buf());
        guard.desired_config = sanitized;
        guard.inflight += 1;
        guard.last_write_failed = false;
        guard.initialized = true;
        Some(guard.write_seq)
    }

    pub fn finish_ui_write(
        &self,
        dir: &Path,
        seq: u64,
        saved: Result<(SubtitleFilterConfig, FileStamp), String>,
    ) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.inflight = guard.inflight.saturating_sub(1);
        let is_latest = seq == guard.write_seq;
        match saved {
            Ok((_cfg, stamp)) => {
                if is_latest {
                    guard.dir = Some(dir.to_path_buf());
                    guard.disk_stamp = Some(stamp);
                    guard.last_write_failed = false;
                    guard.initialized = true;
                }
                Ok(())
            }
            Err(err) => {
                if is_latest {
                    guard.last_write_failed = true;
                }
                Err(err)
            }
        }
    }

    /// 在后台线程轮询磁盘 `subtitle-filter.json`；发现外部变更时返回 `(seen_seq, config, stamp)`，
    /// 由主线程在真正应用到 `prefs` 前再调用 `commit_external_load` 做最终并发核验。
    pub fn poll_external_change(
        &self,
        dir: &Path,
    ) -> Option<(u64, SubtitleFilterConfig, Option<FileStamp>)> {
        let seen_seq = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.inflight > 0 {
                return None;
            }
            let disk_stamp = read_file_stamp(&dir.join(SUBTITLE_FILTER_FILE));
            if guard.initialized
                && guard.dir.as_deref() == Some(dir)
                && guard.disk_stamp == disk_stamp
            {
                return None;
            }
            guard.write_seq
        };

        let loaded = match load_subtitle_filter_file(dir) {
            Ok(Some((cfg, stamp))) => (cfg, Some(stamp)),
            Ok(None) => (SubtitleFilterConfig::default(), None),
            Err(_) => {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if guard.inflight == 0 && guard.write_seq == seen_seq {
                    guard.dir = Some(dir.to_path_buf());
                    guard.disk_stamp = read_file_stamp(&dir.join(SUBTITLE_FILTER_FILE));
                }
                return None;
            }
        };

        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.inflight > 0 || guard.write_seq != seen_seq {
            return None;
        }
        Some((seen_seq, loaded.0, loaded.1))
    }

    /// 主线程收到轮询结果后提交为当前已同步状态；若期间发生了更新的 UI 编辑或重置，返回 `false` 丢弃过期轮询结果。
    pub fn commit_external_load(
        &self,
        dir: &Path,
        seen_seq: u64,
        loaded: &SubtitleFilterConfig,
        stamp: Option<FileStamp>,
    ) -> bool {
        let sanitized = sanitize_subtitle_filter_config(loaded.clone());
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.inflight > 0 || guard.write_seq != seen_seq {
            return false;
        }
        guard.dir = Some(dir.to_path_buf());
        guard.disk_stamp = stamp;
        guard.last_write_failed = false;
        guard.initialized = true;
        if guard.desired_config == sanitized {
            return false;
        }
        guard.desired_config = sanitized;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{Hotword, Page, local_rules_schema::LocalRule};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    #[test]
    fn proposal_sanitizes_limits_and_reads_from_isolated_dir() {
        let dir = std::env::temp_dir().join(format!("sayit-nsh-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = serde_json::json!({
            "id": "p-1",
            "createdAt": 1700000000u64,
            "source": "claude",
            "summary": "  根据近期听写提炼高频词  ",
            "addHotwords": [" Antigravity ", "", "x".repeat(70), "Qwen"],
            "contextTemplate": "  日常开发使用 Rust 和 React  ",
            "addReplaceRules": [
                {"find": " 克劳德 ", "replacement": "Claude"},
                {"find": "   ", "replacement": "bad"}
            ]
        });
        std::fs::write(dir.join(PROPOSAL_FILE), raw.to_string()).unwrap();

        let p = read_proposal(&dir).expect("proposal");
        assert_eq!(p.summary, "根据近期听写提炼高频词");
        assert_eq!(p.add_hotwords, vec!["Antigravity", "Qwen"]);
        assert_eq!(
            p.context_template.as_deref(),
            Some("日常开发使用 Rust 和 React")
        );
        assert_eq!(p.add_replace_rules.len(), 1);
        assert_eq!(p.add_replace_rules[0].find, "克劳德");
        assert_eq!(p.add_replace_rules[0].replacement, "Claude");

        dismiss_proposal(&dir).unwrap();
        assert!(read_proposal(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_config_toggles_atomically_emits_strict_args_and_cleans_snapshots_on_disable() {
        let _serial = crate::settings_ext::test_data_root_lock();
        let dir = std::env::temp_dir().join(format!("sayit-nsh-mcpcfg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!read_enabled(&dir));
        let failed = configure(&dir, true, |d| {
            write_history(d, &[], true, true)?;
            Err("模拟个性设定写入失败".into())
        });
        assert!(failed.is_err());
        assert!(!read_enabled(&dir));
        assert!(!dir.join(NSH_MCP_HISTORY_FILE).exists());
        let st = set_enabled(&dir, true).unwrap();
        assert!(st.enabled);
        assert!(read_enabled(&dir));
        if crate::identity::IS_BETA {
            assert!(verify_beta_root_marker(&dir).is_ok());
        } else {
            assert!(!dir.join(BETA_ROOT_MARKER_FILE).exists());
        }
        let parsed: serde_json::Value = serde_json::from_str(&st.config_json).unwrap();
        assert_eq!(parsed["mcpServers"]["sayit"]["args"][0], "--data-dir");
        assert_eq!(
            parsed["mcpServers"]["sayit"]["args"][1],
            canonical_str(&dir)
        );
        if crate::identity::IS_BETA {
            assert_eq!(parsed["mcpServers"]["sayit"]["args"][2], "--strict-data-dir");
        } else {
            assert_eq!(parsed["mcpServers"]["sayit"]["args"].as_array().unwrap().len(), 2);
        }

        let mut rec = crate::history::Record::new(Page::Dictation.name(), "已完成", "测试内容".into());
        rec.mark_persisted();
        // 正式版不写明文历史快照，且会顺手清理历史遗留文件；个性快照在关闭/回退时清除。
        if !WRITE_HISTORY_SNAPSHOT {
            std::fs::write(dir.join(NSH_MCP_HISTORY_FILE), b"{}").unwrap();
        }
        sync_history_snapshot(&dir, &[rec], true, true).unwrap();
        if WRITE_HISTORY_SNAPSHOT {
            assert!(dir.join(NSH_MCP_HISTORY_FILE).is_file());
        } else {
            assert!(!dir.join(NSH_MCP_HISTORY_FILE).exists());
        }
        sync_persona_snapshot(&dir, &extract_persona_snapshot(&Preferences::default())).unwrap();
        assert!(dir.join(NSH_MCP_PERSONA_FILE).is_file());

        let st_off = set_enabled(&dir, false).unwrap();
        assert!(!st_off.enabled);
        assert!(!dir.join(NSH_MCP_HISTORY_FILE).exists());
        assert!(!dir.join(NSH_MCP_PERSONA_FILE).exists());

        // 回退清理明文快照时保持 mcp-config.json 开关不变。
        set_enabled(&dir, true).unwrap();
        std::fs::write(dir.join(NSH_MCP_HISTORY_FILE), b"{}").unwrap();
        sync_persona_snapshot(&dir, &extract_persona_snapshot(&Preferences::default())).unwrap();
        clear_snapshots_for_rollback(&dir).unwrap();
        assert!(read_enabled(&dir));
        assert!(!dir.join(NSH_MCP_HISTORY_FILE).exists());
        assert!(!dir.join(NSH_MCP_PERSONA_FILE).exists());

        set_enabled(&dir, true).unwrap();
        std::fs::create_dir(dir.join(NSH_MCP_HISTORY_FILE)).unwrap();
        std::fs::write(dir.join(NSH_MCP_PERSONA_FILE), b"{}").unwrap();
        assert!(disable(&dir).is_err());
        assert!(!read_enabled(&dir));
        assert!(!dir.join(NSH_MCP_PERSONA_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn canonical_str(dir: &Path) -> String {
        std::fs::canonicalize(dir)
            .map(strip_verbatim)
            .unwrap_or_else(|_| dir.to_path_buf())
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn subtitle_filter_bridge_prevents_aba_split_and_stale_poll_overwrite() {
        let _serial = crate::settings_ext::test_data_root_lock();
        let dir = std::env::temp_dir().join(format!("sayit-nsh-mcpsf-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        ensure_beta_root_marker(&dir).unwrap();

        let bridge = SubtitleFilterBridge::new();
        let initial = SubtitleFilterConfig::default();
        let loaded = bridge.bootstrap(&dir, &initial);
        assert!(!loaded.enabled);
        assert!(dir.join(SUBTITLE_FILTER_FILE).is_file());

        // 1. 外部进程（如 sayit-mcp）更新 subtitle-filter.json
        let mut ext = SubtitleFilterConfig {
            enabled: true,
            ..Default::default()
        };
        ext.rules.push(LocalRule {
            mode: "find".into(),
            find: "外部热词".into(),
            replacement: "[MASK]".into(),
            ..Default::default()
        });
        write_filter_config_atomically(&dir.join(SUBTITLE_FILTER_FILE), &ext).unwrap();

        let (seen_seq, hot, stamp) = bridge
            .poll_external_change(&dir)
            .expect("external change detected");
        assert!(bridge.commit_external_load(&dir, seen_seq, &hot, stamp));
        assert!(hot.enabled);
        assert_eq!(hot.rules[0].find, "外部热词");
        // 界面将 hot 写回 prefs 后不应触发冗余回写
        assert!(bridge.begin_ui_write(&dir, &hot).is_none());

        // 2. 快速编辑 ABA：UI 连续改 A -> B，A 落盘完成时绝不能把 desired_config 倒退为 A
        let cfg_a = SubtitleFilterConfig {
            enabled: false,
            ..hot.clone()
        };
        let cfg_b = SubtitleFilterConfig {
            enabled: true,
            custom_mask: "[B]".into(),
            ..hot.clone()
        };
        let seq_a = bridge.begin_ui_write(&dir, &cfg_a).expect("seq_a");
        let seq_b = bridge.begin_ui_write(&dir, &cfg_b).expect("seq_b");
        let res_a = save_subtitle_filter_file(&dir, &cfg_a);
        bridge.finish_ui_write(&dir, seq_a, res_a).unwrap();
        // 此时用户又改回 A，因 desired_config 仍为 B，必须触发新写盘 seq_a2（绝不跳过）
        let seq_a2 = bridge
            .begin_ui_write(&dir, &cfg_a)
            .expect("ABA revert must schedule write");
        assert!(seq_a2 > seq_b);
        let res_b = save_subtitle_filter_file(&dir, &cfg_b);
        bridge.finish_ui_write(&dir, seq_b, res_b).unwrap();
        let res_a2 = save_subtitle_filter_file(&dir, &cfg_a);
        bridge.finish_ui_write(&dir, seq_a2, res_a2).unwrap();
        assert!(!load_subtitle_filter_file(&dir).unwrap().unwrap().0.enabled);

        // 3. 轮询并发核验：后台读出外部 E 后、主线程提交前若用户已发起编辑 U，commit_external_load 必须拒绝过期 E
        let mut ext2 = cfg_a.clone();
        ext2.custom_mask = "[EXT2]".into();
        write_filter_config_atomically(&dir.join(SUBTITLE_FILTER_FILE), &ext2).unwrap();
        let (poll_seq, polled_ext2, polled_stamp) = bridge.poll_external_change(&dir).unwrap();
        let mut user_u = cfg_a.clone();
        user_u.custom_mask = "[USER_U]".into();
        let seq_u = bridge.begin_ui_write(&dir, &user_u).expect("user edit U");
        assert!(
            !bridge.commit_external_load(&dir, poll_seq, &polled_ext2, polled_stamp),
            "stale poll must never overwrite newer UI edit"
        );
        let res_u = save_subtitle_filter_file(&dir, &user_u);
        bridge.finish_ui_write(&dir, seq_u, res_u).unwrap();

        // 4. 再次重启时以磁盘 subtitle-filter.json 为权威，不被空偏好覆盖
        let bridge2 = SubtitleFilterBridge::new();
        let reloaded = bridge2.bootstrap(&dir, &SubtitleFilterConfig::default());
        assert_eq!(reloaded.custom_mask, "[USER_U]");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_mcp_real_stdio_e2e_roundtrip_and_revocation() {
        let _serial = crate::settings_ext::test_data_root_lock();
        let (bin, ready) = resolve_mcp_binary();
        let require_bin = std::env::var_os("SAYIT_MCP_REQUIRE_BIN").is_some();
        if !ready {
            if require_bin {
                panic!("SAYIT_MCP_REQUIRE_BIN 已设置但未找到 sayit-mcp 二进制：{}", bin.display());
            }
            return;
        }

        let dir = std::env::temp_dir().join(format!("sayit-nsh-e2e-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        set_enabled(&dir, true).unwrap();

        // 1. 写入原生听写历史（包含瞬时未保存项与已持久化纠错项 + 敏感密钥）与个性设定
        let transient_rec = crate::history::Record::new(
            Page::Dictation.name(),
            "已完成",
            "瞬时记录绝不应写入磁盘快照".into(),
        );
        let mut persisted_rec = crate::history::Record::new(
            Page::Dictation.name(),
            "已完成",
            "请把侧试报告 sk-1234567890abcdefghij 发出来".into(),
        );
        persisted_rec.mark_persisted();
        persisted_rec.app_name = "Code.exe".into();
        persisted_rec.edit("请把测试报告 sk-1234567890abcdefghij 发出来".into());
        if !WRITE_HISTORY_SNAPSHOT {
            crate::history_db::upsert_record(&dir, &persisted_rec).unwrap();
            crate::history_db::wal_checkpoint_truncate(&dir);
            crate::history_db::release_cached_connection();
        }
        sync_history_snapshot(&dir, &[transient_rec, persisted_rec], true, true).unwrap();
        if !WRITE_HISTORY_SNAPSHOT {
            assert!(!dir.join(NSH_MCP_HISTORY_FILE).exists());
        }

        let mut prefs = Preferences::default();
        prefs.hotwords = vec![Hotword {
            text: "SayItNshBeta".into(),
            weight: 4,
        }];
        prefs.context = "Rust 原生桌面开发".into();
        prefs.rules = true;
        prefs.rule_table.push(LocalRule {
            id: "r-find-1".into(),
            enabled: true,
            mode: "find".into(),
            find: "侧试".into(),
            replacement: "测试".into(),
            ..Default::default()
        });
        sync_persona_snapshot(&dir, &extract_persona_snapshot(&prefs)).unwrap();

        let bridge = SubtitleFilterBridge::new();
        bridge.bootstrap(&dir, &prefs.subtitle_filter);

        // 2. 启动真实 sayit-mcp 子进程，通过真实 stdio JSON-RPC 交互
        let mut mcp_args = vec!["--data-dir".to_owned(), dir.to_string_lossy().into_owned()];
        if crate::identity::IS_BETA {
            mcp_args.push("--strict-data-dir".to_owned());
        }
        let mut child = Command::new(&bin)
            .args(&mcp_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sayit-mcp");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());

        let mut call = |req: serde_json::Value| -> serde_json::Value {
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("invalid json `{line}`: {e}"))
        };

        let init = call(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
        assert_eq!(init["result"]["serverInfo"]["name"], "sayit-mcp");

        // get_recent_dictations：仅返回已持久化项，不含瞬时项，且完成密钥脱敏与 appName/topApps 汇总
        let dict = call(json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"get_recent_dictations","arguments":{"days":7,"only_corrected":true,"app_name":"code"}}
        }));
        let dict_body = dict["result"]["content"][0]["text"].as_str().unwrap();
        assert!(dict_body.contains("请把测试报告"), "{dict_body}");
        assert!(dict_body.contains("Code.exe"), "{dict_body}");
        assert!(dict_body.contains("[已脱敏密钥]"), "{dict_body}");
        assert!(!dict_body.contains("sk-1234567890"), "{dict_body}");
        assert!(!dict_body.contains("瞬时记录绝不应写入磁盘快照"), "{dict_body}");

        // get_persona_settings
        let persona = call(json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"get_persona_settings","arguments":{}}
        }));
        let persona_body = persona["result"]["content"][0]["text"].as_str().unwrap();
        assert!(persona_body.contains("SayItNshBeta"), "{persona_body}");
        assert!(persona_body.contains("Rust 原生桌面开发"), "{persona_body}");
        assert!(persona_body.contains("侧试"), "{persona_body}");

        // propose_persona_update（连续提交两次验证原子覆盖，且原生端可读回）
        let prop1 = call(json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"propose_persona_update","arguments":{"summary":"首次提案","add_hotwords":["TermA"]}}
        }));
        assert!(prop1["result"]["isError"].is_null());
        let prop2 = call(json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"propose_persona_update","arguments":{"summary":"更新后提案","add_hotwords":["TermB"]}}
        }));
        assert!(prop2["result"]["isError"].is_null());
        let read_back = read_proposal(&dir).expect("native reads mcp proposal");
        assert_eq!(read_back.summary, "更新后提案");
        assert_eq!(read_back.add_hotwords, vec!["TermB"]);

        // update_subtitle_filter + 原生端热重载回读
        let upd = call(json!({
            "jsonrpc":"2.0","id":6,"method":"tools/call",
            "params":{"name":"update_subtitle_filter","arguments":{"enabled":true,"upsert_rules":[{"find":"直播敏感词","replacement":"[已遮挡]"}]}}
        }));
        assert!(upd["result"]["isError"].is_null());
        let (seen_seq, reloaded_filter, stamp) = bridge
            .poll_external_change(&dir)
            .expect("native bridge detects live MCP subtitle filter update");
        assert!(bridge.commit_external_load(&dir, seen_seq, &reloaded_filter, stamp));
        assert!(reloaded_filter.enabled);
        assert_eq!(reloaded_filter.rules[0].find, "直播敏感词");

        // 3. 运行中关闭 MCP（同一条活 stdio 连接上的下一次调用必须立即被拒）
        set_enabled(&dir, false).unwrap();
        let blocked_after_off = call(json!({
            "jsonrpc":"2.0","id":7,"method":"tools/call",
            "params":{"name":"get_persona_settings","arguments":{}}
        }));
        assert_eq!(blocked_after_off["result"]["isError"], true);

        // 重新开启后模拟目录切换撤权（revoke_dir），同一连接同样立即失效
        set_enabled(&dir, true).unwrap();
        revoke_dir(&dir).unwrap();
        let blocked_after_revoke = call(json!({
            "jsonrpc":"2.0","id":8,"method":"tools/call",
            "params":{"name":"get_persona_settings","arguments":{}}
        }));
        assert_eq!(blocked_after_revoke["result"]["isError"], true);

        drop(stdin);
        let status = child.wait().unwrap();
        assert!(status.success());

        // 4. 负向 CLI 测试：--strict-data-dir 缺 --data-dir 时非零退出，绝不回退正式版
        let bad_cli = Command::new(&bin)
            .args(["--strict-data-dir"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("spawn strict bad cli");
        assert!(!bad_cli.status.success());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
