//! 说吧！本地 MCP Server（stdio / JSON-RPC 2.0）。
//!
//! 零常驻进程、零网络端口：由外部 AI 客户端（Claude Desktop / Cursor / Antigravity / Claude Code）按需拉起，
//! 支持读取本地听写历史与当前个性设定、通过提案文件提交个性化更新建议（由用户在主程序内确认应用），
//! 以及直接读写实时字幕过滤词库（`subtitle-filter.json`，主程序自动热重载生效）。

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "sayit-mcp";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

const MCP_CONFIG_FILE: &str = "mcp-config.json";
const PROPOSAL_FILE: &str = "persona-proposal.json";
const STATE_FILE: &str = "say-it-state.json";
const STORAGE_FILE: &str = "storage.json";
const HISTORY_DB_FILE: &str = "history.sqlite3";
const BETA_ROOT_MARKER_FILE: &str = ".sayit-nsh-beta-root.json";
const PRODUCTION_PRODUCT_ID: &str = "com.henjicc.sayit";
const BETA_PRODUCT_ID: &str = "com.henjicc.sayit.nshbeta";
const NSH_HISTORY_FILE: &str = "nsh-mcp-history.json";
const NSH_PERSONA_FILE: &str = "nsh-mcp-persona.json";
const FORBIDDEN_PROD_NAMES: &[&str] = &["SayItData", "com.henjicc.sayit"];

const MAX_LIMIT: i64 = 200;
const MAX_PROPOSAL_HOTWORDS: usize = 50;
const MAX_PROPOSAL_RULES: usize = 30;
const MAX_HOTWORD_CHARS: usize = 64;
const MAX_CONTEXT_CHARS: usize = 400;
const MAX_NSH_HISTORY_BYTES: u64 = 4 * 1024 * 1024;
const MAX_NSH_PERSONA_BYTES: u64 = 1024 * 1024;
const MAX_STORAGE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_MARKER_BYTES: u64 = 4 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct McpConfig {
    enabled: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProposedReplaceRule {
    find: String,
    replacement: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PersonaProposal {
    id: String,
    created_at: u64,
    source: String,
    summary: String,
    add_hotwords: Vec<String>,
    context_template: Option<String>,
    add_replace_rules: Vec<ProposedReplaceRule>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BetaRootMarker {
    product_id: String,
    schema_version: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct NshHistoryEntry {
    created_at: i64,
    app_name: String,
    source_text: String,
    output_text: String,
    final_text: Option<String>,
    smart_processing_applied: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct NshHistorySnapshot {
    schema_version: u32,
    product_id: String,
    history_enabled: bool,
    save_history: Option<bool>,
    entries: Vec<NshHistoryEntry>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct NshPersonaRule {
    find: String,
    replacement: String,
    enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct NshPersonaSnapshot {
    schema_version: u32,
    product_id: String,
    hotwords: Vec<String>,
    context_template: String,
    local_rules_enabled: bool,
    replace_rules: Vec<NshPersonaRule>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NshDbRecord {
    kind: String,
    status: String,
    text: String,
    created_at: i64,
    source: String,
    original: String,
    app_name: String,
    smart_processing_applied: bool,
}

/// 统一链接判定：Rust 标准库在 Windows 上已将符号链接（`IO_REPARSE_TAG_SYMLINK`）与
/// NTFS 目录联接点（`IO_REPARSE_TAG_MOUNT_POINT`）均识别为 `is_symlink()`，且不误拦 OneDrive 云占位文件。
fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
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
        s.trim_start_matches('/') == expected_suffix
    })
}

#[cfg(not(target_os = "macos"))]
fn is_macos_system_root_symlink(_ancestor: &Path) -> bool {
    false
}

/// 校验目标数据目录及其所有已存在祖先均不含符号链接/目录联接点（排除 macOS `/var`/`/tmp`/`/etc` 系统根软链）。
fn validate_no_symlink_ancestors(dir: &Path, require_existing_dir: bool) -> Result<(), String> {
    for ancestor in dir.ancestors() {
        let meta = match std::fs::symlink_metadata(ancestor) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if ancestor == dir && require_existing_dir {
                    return Err("目标数据目录不存在或无法访问".into());
                }
                continue;
            }
            Err(err) => return Err(format!("读取目录属性失败：{err}")),
        };
        if is_symlink_or_reparse_point(&meta) {
            if is_macos_system_root_symlink(ancestor) {
                continue;
            }
            return Err("拒绝符号链接或目录联接点数据路径".into());
        }
        if ancestor == dir && !meta.is_dir() {
            return Err("目标数据路径不是有效目录".into());
        }
    }
    Ok(())
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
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

fn touches_production_dir(path: &Path) -> bool {
    path.components().any(|comp| {
        if let std::path::Component::Normal(seg) = comp {
            let text = seg.to_string_lossy();
            FORBIDDEN_PROD_NAMES
                .iter()
                .any(|bad| text.eq_ignore_ascii_case(bad))
        } else {
            false
        }
    })
}

fn validate_strict_beta_dir(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err("严格模式要求通过 --data-dir 传入绝对路径，禁止回退默认目录".into());
    }
    if touches_production_dir(dir) {
        return Err("严格模式拒绝访问正式版数据目录".into());
    }
    validate_no_symlink_ancestors(dir, true)?;
    let canon = std::fs::canonicalize(dir)
        .map(strip_verbatim)
        .map_err(|_| "无法解析严格模式数据目录真实路径".to_string())?;
    if touches_production_dir(&canon) {
        return Err("严格模式解析后的真实路径指向正式版数据目录，已拒绝".into());
    }
    let marker_path = canon.join(BETA_ROOT_MARKER_FILE);
    let marker_meta = std::fs::symlink_metadata(&marker_path)
        .map_err(|_| "目标数据目录缺少原生测试版归属标记，已拒绝访问".to_string())?;
    if is_symlink_or_reparse_point(&marker_meta)
        || !marker_meta.is_file()
        || marker_meta.len() > MAX_MARKER_BYTES
    {
        return Err("原生测试版归属标记文件无效，已拒绝访问".into());
    }
    let marker_text = std::fs::read_to_string(&marker_path)
        .map_err(|e| format!("读取原生测试版归属标记失败：{e}"))?;
    let marker: BetaRootMarker = serde_json::from_str(&marker_text)
        .map_err(|e| format!("解析原生测试版归属标记失败：{e}"))?;
    if marker.product_id != BETA_PRODUCT_ID || marker.schema_version != 1 {
        return Err("数据目录归属产品与原生测试版不匹配，已拒绝访问".into());
    }
    Ok(canon)
}

fn read_regular_file_capped(path: &Path, max_bytes: u64) -> Result<Option<String>, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("读取文件属性失败：{err}")),
    };
    if is_symlink_or_reparse_point(&meta) || !meta.is_file() {
        return Err("目标数据文件是符号链接或非普通文件，已拒绝读取".into());
    }
    if meta.len() > max_bytes {
        return Err(format!("数据文件体积超出安全上限（{} bytes）", meta.len()));
    }
    std::fs::read_to_string(path)
        .map(Some)
        .map_err(|e| format!("读取数据文件失败：{e}"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn default_app_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("com.henjicc.sayit"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|dir| dir.join("Library").join("Application Support").join("com.henjicc.sayit"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|dir| dir.join("com.henjicc.sayit"))
    }
}

fn read_data_root_pointer(base: &Path) -> Result<Option<PathBuf>, String> {
    let pointer = base.join("data-root.json");
    let Some(text) = read_regular_file_capped(&pointer, MAX_MARKER_BYTES)? else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Ok(None);
    };
    let Some(root) = value.get("root").and_then(Value::as_str).map(str::trim) else {
        return Ok(None);
    };
    if root.is_empty() {
        return Ok(None);
    }
    let candidate = PathBuf::from(root);
    if !candidate.is_absolute() {
        return Err("data-root.json 中的自定义数据目录必须为绝对路径".into());
    }
    validate_no_symlink_ancestors(&candidate, false)?;
    if candidate.is_dir() {
        Ok(Some(candidate))
    } else {
        Ok(None)
    }
}

fn resolve_data_dir(cli_dir: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(dir) = cli_dir {
        if !dir.is_absolute() {
            return Err("通过 --data-dir 传入的数据目录必须为绝对路径".into());
        }
        validate_no_symlink_ancestors(&dir, false)?;
        return Ok(dir);
    }
    if let Some(env_dir) = std::env::var_os("SAYIT_DATA_DIR").filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(env_dir);
        if !dir.is_absolute() {
            return Err("环境变量 SAYIT_DATA_DIR 必须为绝对路径".into());
        }
        validate_no_symlink_ancestors(&dir, false)?;
        return Ok(dir);
    }
    let base = default_app_data_dir().ok_or_else(|| "无法定位默认应用数据目录".to_string())?;
    validate_no_symlink_ancestors(&base, false)?;
    if let Some(custom) = read_data_root_pointer(&base)? {
        return Ok(custom);
    }
    Ok(base)
}

fn is_mcp_enabled(data_dir: &Path) -> bool {
    let path = data_dir.join(MCP_CONFIG_FILE);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if is_symlink_or_reparse_point(&meta) || !meta.is_file() || meta.len() > MAX_MARKER_BYTES {
        return false;
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<McpConfig>(&text).ok())
        .is_some_and(|cfg| cfg.enabled)
}

fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "get_recent_dictations",
                "description": "只读查询「说吧!」近期成功的语音听写记录与用户修改对比，用于分析高频专有名词、常用软件场景、口语表达习惯与常见纠错模式。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "days": {
                            "type": "integer",
                            "description": "查询最近多少天的记录，默认 30，最大 365。",
                            "minimum": 1,
                            "maximum": 365
                        },
                        "limit": {
                            "type": "integer",
                            "description": "最多返回多少条记录，默认 50，最大 200。",
                            "minimum": 1,
                            "maximum": 200
                        },
                        "app_name": {
                            "type": "string",
                            "description": "可选：按目标软件名称模糊筛选。"
                        },
                        "only_corrected": {
                            "type": "boolean",
                            "description": "可选：为 true 时仅返回用户手动修改过最终文本的记录。"
                        }
                    }
                }
            },
            {
                "name": "get_persona_settings",
                "description": "读取当前「说吧!」里已保存的常用词（热词表）、个人背景（全局上下文）以及自动替换规则。",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            },
            {
                "name": "propose_persona_update",
                "description": "向「说吧!」提交一份个性设定更新建议（新增常用词、改写后的个人背景、建议的自动替换规则）。不会直接覆盖用户配置，而是在主程序「个性设定」弹窗中展示供用户一键确认应用。",
                "inputSchema": {
                    "type": "object",
                    "required": ["summary"],
                    "properties": {
                        "summary": {
                            "type": "string",
                            "description": "一两句话概括本次分析发现和建议理由。"
                        },
                        "add_hotwords": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "建议新增的常用词（人名、产品名、术语），单条不超过 64 字符，最多 50 条。"
                        },
                        "context_template": {
                            "type": "string",
                            "description": "可选：建议替换的「个人背景」说明（纯自然语言，不超过 400 字符）。"
                        },
                        "add_replace_rules": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "required": ["find", "replacement"],
                                "properties": {
                                    "find": { "type": "string", "description": "容易被听错的词" },
                                    "replacement": { "type": "string", "description": "正确的目标写法" }
                                }
                            },
                            "description": "可选：建议新增的自动替换规则，最多 30 条。"
                        }
                    }
                }
            },
            {
                "name": "get_subtitle_filter",
                "description": "读取「说吧!」实时字幕的本地词语过滤配置、过滤词与别名列表（用于直播/录屏防敏感词与隐私遮挡）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            },
            {
                "name": "update_subtitle_filter",
                "description": "管理「说吧!」实时字幕的过滤规则（与本地规则共用同一引擎，支持查找替换 find 与正则表达式 regex、别名、上下文黑名单、场景切换与开关调整），保存后运行中的实时字幕自动热重载生效。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean", "description": "可选：是否开启实时字幕过滤。" },
                        "filter_original": { "type": "boolean", "description": "可选：是否过滤识别原文。" },
                        "filter_translation": { "type": "boolean", "description": "可选：是否过滤实时译文。" },
                        "mask_mode": {
                            "type": "string",
                            "enum": ["stars", "custom"],
                            "description": "可选：find 规则未指定 replacement 时的默认遮挡方式（stars 等长星号 / custom 自定义文字）。"
                        },
                        "custom_mask": { "type": "string", "description": "可选：默认自定义替换文字（不超过 128 字符）。" },
                        "holdback_enabled": { "type": "boolean", "description": "可选：是否启用流式出字防闪烁（暂留句尾可能命中的词组前缀）。" },
                        "replace_all_rules": {
                            "type": "array",
                            "description": "可选：整体替换为一套新的过滤规则列表（适合一键切换直播场景词库）。",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "mode": { "type": "string", "enum": ["find", "regex"], "description": "规则类型，默认 find；传入 pattern 时为 regex" },
                                    "find": { "type": "string", "description": "find 模式主查找词（亦兼容字段名 term）" },
                                    "term": { "type": "string", "description": "find 的兼容别名字段" },
                                    "aliases": { "type": "array", "items": { "type": "string" }, "description": "find 模式额外别名/变体" },
                                    "name": { "type": "string", "description": "regex 模式规则名称" },
                                    "pattern": { "type": "string", "description": "regex 模式正则表达式源串" },
                                    "flags": { "type": "string", "description": "正则/查找标志（如 gi、g、gm）" },
                                    "blacklist": { "type": "array", "items": { "type": "string" }, "description": "上下文黑名单：句中出现任一词时跳过本条规则" },
                                    "replacement": { "type": "string", "description": "替换文字（find 模式留空使用默认遮挡；regex 模式支持 $1 引用，留空删除）" },
                                    "enabled": { "type": "boolean", "description": "是否启用，默认 true" }
                                }
                            }
                        },
                        "upsert_rules": {
                            "type": "array",
                            "description": "可选：新增或更新过滤规则（find 按主词合并别名与黑名单；regex 按 name 或 pattern 更新）。",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "mode": { "type": "string", "enum": ["find", "regex"] },
                                    "find": { "type": "string" },
                                    "term": { "type": "string" },
                                    "aliases": { "type": "array", "items": { "type": "string" } },
                                    "name": { "type": "string" },
                                    "pattern": { "type": "string" },
                                    "flags": { "type": "string" },
                                    "blacklist": { "type": "array", "items": { "type": "string" } },
                                    "replacement": { "type": "string" },
                                    "enabled": { "type": "boolean" }
                                }
                            }
                        },
                        "remove_terms": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：按主查找词、正则名称或规则 id 删除对应规则。"
                        }
                    }
                }
            }
        ]
    })
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        [name],
        |_| Ok(()),
    )
    .is_ok()
}

fn format_dictation_rows<I>(
    rows: I,
    days: i64,
    limit: i64,
    app_filter: Option<&str>,
    only_corrected: bool,
) -> Value
where
    I: IntoIterator<Item = (i64, String, String, String, Option<String>, bool)>,
{
    let mut entries = Vec::new();
    let mut app_counts: HashMap<String, usize> = HashMap::new();
    for (created_at, app_name, source_text, output_text, final_text, smart_applied) in rows {
        if let Some(filter) = app_filter {
            if !app_name.to_lowercase().contains(filter) {
                continue;
            }
        }
        let corrected = final_text
            .as_deref()
            .is_some_and(|ft| !ft.trim().is_empty() && ft.trim() != output_text.trim());
        if only_corrected && !corrected {
            continue;
        }
        if !app_name.trim().is_empty() {
            *app_counts.entry(app_name.clone()).or_default() += 1;
        }
        if (entries.len() as i64) < limit {
            entries.push(json!({
                "createdAt": created_at,
                "appName": app_name,
                "sourceText": redact_mcp_text(&source_text),
                "outputText": redact_mcp_text(&output_text),
                "finalText": final_text.as_deref().map(redact_mcp_text),
                "corrected": corrected,
                "smartProcessingApplied": smart_applied,
            }));
        }
    }
    let mut top_apps: Vec<(String, usize)> = app_counts.into_iter().collect();
    top_apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top_apps.truncate(12);
    json!({
        "days": days,
        "returned": entries.len(),
        "topApps": top_apps.into_iter().map(|(app, count)| json!({"appName": app, "count": count})).collect::<Vec<_>>(),
        "entries": entries,
    })
}

fn read_nsh_history_snapshot(
    data_dir: &Path,
    expected_product_id: &str,
    days: i64,
    limit: i64,
    cutoff_secs: i64,
    app_filter: Option<&str>,
    only_corrected: bool,
) -> Result<Option<Value>, String> {
    let Some(text) = read_regular_file_capped(
        &data_dir.join(NSH_HISTORY_FILE),
        MAX_NSH_HISTORY_BYTES,
    )?
    else {
        return Ok(None);
    };
    let snapshot: NshHistorySnapshot = serde_json::from_str(&text)
        .map_err(|e| format!("解析原生版听写历史快照失败：{e}"))?;
    if snapshot.product_id != expected_product_id || snapshot.schema_version != 1 {
        return Err("原生版听写历史快照归属标识无效，已拒绝读取".into());
    }
    if !snapshot.history_enabled || snapshot.save_history == Some(false) {
        return Ok(Some(json!({
            "days": days,
            "returned": 0,
            "topApps": [],
            "entries": [],
            "note": "听写历史记录功能已关闭。"
        })));
    }
    let rows = snapshot
        .entries
        .into_iter()
        .filter(|item| item.created_at >= cutoff_secs)
        .map(|item| {
            (
                item.created_at,
                item.app_name,
                item.source_text,
                item.output_text,
                item.final_text,
                item.smart_processing_applied,
            )
        });
    Ok(Some(format_dictation_rows(
        rows,
        days,
        limit,
        app_filter,
        only_corrected,
    )))
}

/// 检查当前数据目录中的配置是否显式关闭了听写历史记录。
/// 优先级：原生 `storage.json` > 原生快照 `nsh-mcp-history.json` > 正式版 `say-it-state.json`。
fn is_history_recording_disabled(data_dir: &Path) -> bool {
    if let Ok(Some(text)) =
        read_regular_file_capped(&data_dir.join(STORAGE_FILE), MAX_STORAGE_BYTES)
    {
        if let Ok(storage) = serde_json::from_str::<Value>(&text) {
            if let Some(raw_prefs) = storage.get("preferences").and_then(Value::as_str) {
                if let Ok(prefs) = serde_json::from_str::<Value>(raw_prefs) {
                    let history = prefs.get("history").and_then(Value::as_bool);
                    let save_history = prefs.get("save_history").and_then(Value::as_bool);
                    if history == Some(false) || save_history == Some(false) {
                        return true;
                    }
                    if history == Some(true) || save_history == Some(true) {
                        return false;
                    }
                }
            }
        }
    }
    if let Ok(Some(text)) =
        read_regular_file_capped(&data_dir.join(NSH_HISTORY_FILE), MAX_NSH_HISTORY_BYTES)
    {
        if let Ok(snapshot) = serde_json::from_str::<NshHistorySnapshot>(&text) {
            if snapshot.product_id == PRODUCTION_PRODUCT_ID && snapshot.schema_version == 1 {
                return !snapshot.history_enabled || snapshot.save_history == Some(false);
            }
        }
    }
    if let Ok(Some(text)) = read_regular_file_capped(&data_dir.join(STATE_FILE), MAX_STATE_BYTES) {
        if let Ok(root) = serde_json::from_str::<Value>(&text) {
            let app = root.get("app_settings").unwrap_or(&root);
            let hist = app.get("historyPrefs").or_else(|| app.get("history_prefs"));
            if hist
                .and_then(|h| h.get("enabled"))
                .and_then(Value::as_bool)
                == Some(false)
            {
                return true;
            }
        }
    }
    false
}

fn run_get_recent_dictations(
    data_dir: &Path,
    args: &Value,
    strict_beta: bool,
) -> Result<Value, String> {
    let days = args
        .get("days")
        .and_then(Value::as_i64)
        .unwrap_or(30)
        .clamp(1, 365);
    let limit = args
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(50)
        .clamp(1, MAX_LIMIT);
    let app_filter = args
        .get("app_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let only_corrected = args
        .get("only_corrected")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cutoff_secs = now_secs().saturating_sub((days as u64) * 86_400) as i64;

    if strict_beta {
        if let Some(res) = read_nsh_history_snapshot(
            data_dir,
            BETA_PRODUCT_ID,
            days,
            limit,
            cutoff_secs,
            app_filter.as_deref(),
            only_corrected,
        )? {
            return Ok(res);
        }
        return Ok(json!({
            "days": days,
            "returned": 0,
            "topApps": [],
            "entries": [],
            "note": "尚未找到原生版听写历史快照，可能还没有产生已保存的听写记录。"
        }));
    }

    if is_history_recording_disabled(data_dir) {
        return Ok(json!({
            "days": days,
            "returned": 0,
            "topApps": [],
            "entries": [],
            "note": "听写历史记录功能已关闭。"
        }));
    }

    let db_path = data_dir.join(HISTORY_DB_FILE);
    match std::fs::symlink_metadata(&db_path) {
        Ok(meta) if is_symlink_or_reparse_point(&meta) || !meta.is_file() => {
            return Err("历史数据库路径是符号链接或非普通文件，已拒绝读取".into());
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Ok(Some(res)) = read_nsh_history_snapshot(
                data_dir,
                PRODUCTION_PRODUCT_ID,
                days,
                limit,
                cutoff_secs,
                app_filter.as_deref(),
                only_corrected,
            ) {
                return Ok(res);
            }
            return Ok(json!({
                "total": 0,
                "topApps": [],
                "entries": [],
                "note": "尚未找到听写历史数据库，可能还没有产生听写记录。"
            }));
        }
        Err(err) => return Err(format!("检查历史数据库属性失败：{err}")),
    }

    // history_entries / nsh_history_records 的 created_at 均存 Unix 秒，截止时间按秒比较。
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("打开历史数据库失败：{e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));

    let mut raw_rows: Vec<(i64, String, String, String, Option<String>, bool)> = Vec::new();
    if table_exists(&conn, "history_entries") {
        let mut stmt = conn
            .prepare(
                "SELECT created_at, app_name, source_text, output_text, final_text, smart_processing_applied
                 FROM history_entries
                 WHERE status = 'succeeded'
                   AND task_kind = 'dictation'
                   AND created_at >= ?1
                 ORDER BY created_at DESC
                 LIMIT 1000",
            )
            .map_err(|e| format!("查询听写历史失败：{e}"))?;
        let rows = stmt
            .query_map([cutoff_secs], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i64>(5)? != 0,
                ))
            })
            .map_err(|e| format!("读取听写历史失败：{e}"))?;
        for row in rows.flatten() {
            raw_rows.push(row);
        }
    }

    if raw_rows.is_empty() && table_exists(&conn, "nsh_history_records") {
        let mut stmt = conn
            .prepare(
                "SELECT created_at, payload_json
                 FROM nsh_history_records
                 WHERE created_at >= ?1
                 ORDER BY created_at DESC
                 LIMIT 1000",
            )
            .map_err(|e| format!("查询原生听写历史失败：{e}"))?;
        let rows = stmt
            .query_map([cutoff_secs], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| format!("读取原生听写历史失败：{e}"))?;
        for (created_at, payload) in rows.flatten() {
            let Ok(rec) = serde_json::from_str::<NshDbRecord>(&payload) else {
                continue;
            };
            if !matches!(rec.kind.as_str(), "语音输入" | "dictation")
                || !matches!(rec.status.as_str(), "已完成" | "succeeded")
            {
                continue;
            }
            let (output_text, final_text) = if !rec.original.is_empty() {
                (rec.original, Some(rec.text))
            } else {
                (rec.text, None)
            };
            let source_text = if !rec.source.is_empty() {
                rec.source
            } else {
                output_text.clone()
            };
            let smart_applied = rec.smart_processing_applied
                || (!source_text.is_empty() && source_text != output_text);
            raw_rows.push((
                if rec.created_at > 0 {
                    rec.created_at
                } else {
                    created_at
                },
                rec.app_name,
                source_text,
                output_text,
                final_text,
                smart_applied,
            ));
        }
    }

    Ok(format_dictation_rows(
        raw_rows,
        days,
        limit,
        app_filter.as_deref(),
        only_corrected,
    ))
}

fn run_get_persona_settings(data_dir: &Path, strict_beta: bool) -> Result<Value, String> {
    if strict_beta {
        let Some(text) = read_regular_file_capped(
            &data_dir.join(NSH_PERSONA_FILE),
            MAX_NSH_PERSONA_BYTES,
        )?
        else {
            return Ok(json!({
                "hotwords": [],
                "contextTemplate": "",
                "localRulesEnabled": false,
                "replaceRules": [],
            }));
        };
        let snapshot: NshPersonaSnapshot = serde_json::from_str(&text)
            .map_err(|e| format!("解析原生版个性设定快照失败：{e}"))?;
        if snapshot.product_id != BETA_PRODUCT_ID || snapshot.schema_version != 1 {
            return Err("原生版个性设定快照归属标识无效，已拒绝读取".into());
        }
        return Ok(json!({
            "hotwords": snapshot.hotwords,
            "contextTemplate": snapshot.context_template,
            "localRulesEnabled": snapshot.local_rules_enabled,
            "replaceRules": snapshot.replace_rules,
        }));
    }

    if let Ok(Some(text)) = read_regular_file_capped(
        &data_dir.join(NSH_PERSONA_FILE),
        MAX_NSH_PERSONA_BYTES,
    ) {
        if let Ok(snapshot) = serde_json::from_str::<NshPersonaSnapshot>(&text) {
            if snapshot.product_id == PRODUCTION_PRODUCT_ID && snapshot.schema_version == 1 {
                return Ok(json!({
                    "hotwords": snapshot.hotwords,
                    "contextTemplate": snapshot.context_template,
                    "localRulesEnabled": snapshot.local_rules_enabled,
                    "replaceRules": snapshot.replace_rules,
                }));
            }
        }
    }

    let state_path = data_dir.join(STATE_FILE);
    let Some(text) = read_regular_file_capped(&state_path, MAX_STATE_BYTES)? else {
        return Ok(json!({
            "hotwords": [],
            "contextTemplate": "",
            "localRulesEnabled": false,
            "replaceRules": [],
        }));
    };
    let root: Value = serde_json::from_str(&text).map_err(|e| format!("解析设置文件失败：{e}"))?;
    let app = root.get("app_settings").unwrap_or(&root);
    let custom = app
        .get("customizationPrefs")
        .or_else(|| app.get("customization_prefs"));
    let hotwords: Vec<String> = custom
        .and_then(|c| c.get("hotwords"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str).map(str::trim))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let context_template = custom
        .and_then(|c| c.get("contextTemplate"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let dict = app
        .get("dictationPrefs")
        .or_else(|| app.get("dictation_prefs"));
    let local_rules_enabled = dict
        .and_then(|d| d.get("localRulesEnabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let replace_rules: Vec<Value> = dict
        .and_then(|d| d.get("localRules"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|r| r.get("mode").and_then(Value::as_str) == Some("find"))
                .filter_map(|r| {
                    let find = r.get("find").and_then(Value::as_str)?.trim();
                    if find.is_empty() {
                        return None;
                    }
                    let replacement = r.get("replacement").and_then(Value::as_str).unwrap_or_default();
                    let enabled = r.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                    Some(json!({ "find": find, "replacement": replacement, "enabled": enabled }))
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(json!({
        "hotwords": hotwords,
        "contextTemplate": context_template,
        "localRulesEnabled": local_rules_enabled,
        "replaceRules": replace_rules,
    }))
}

fn run_propose_persona_update(data_dir: &Path, args: &Value) -> Result<Value, String> {
    let summary = args
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("缺少 summary（请用一两句话概括本次建议理由）")?
        .chars()
        .take(240)
        .collect::<String>();

    let mut seen = std::collections::HashSet::new();
    let add_hotwords: Vec<String> = args
        .get("add_hotwords")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|w| !w.is_empty() && w.chars().count() <= MAX_HOTWORD_CHARS)
                .filter(|w| seen.insert(w.to_lowercase()))
                .take(MAX_PROPOSAL_HOTWORDS)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let context_template = args
        .get("context_template")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(MAX_CONTEXT_CHARS).collect::<String>());

    let add_replace_rules: Vec<ProposedReplaceRule> = args
        .get("add_replace_rules")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let find = item.get("find").and_then(Value::as_str)?.trim();
                    let replacement = item.get("replacement").and_then(Value::as_str)?.trim();
                    if find.is_empty() || find == replacement || find.chars().count() > 64 || replacement.chars().count() > 64 {
                        return None;
                    }
                    Some(ProposedReplaceRule {
                        find: find.to_string(),
                        replacement: replacement.to_string(),
                    })
                })
                .take(MAX_PROPOSAL_RULES)
                .collect()
        })
        .unwrap_or_default();

    if add_hotwords.is_empty() && context_template.is_none() && add_replace_rules.is_empty() {
        return Err("提案里至少需要提供 add_hotwords、context_template 或 add_replace_rules 之一".into());
    }

    let ts = now_secs();
    let proposal = PersonaProposal {
        id: format!("mcp-{ts}"),
        created_at: ts,
        source: "mcp".into(),
        summary,
        add_hotwords,
        context_template,
        add_replace_rules,
    };

    std::fs::create_dir_all(data_dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let target = data_dir.join(PROPOSAL_FILE);
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if is_symlink_or_reparse_point(&meta) || !meta.is_file() {
            return Err("提案文件目标路径是符号链接或非普通文件，已拒绝写入".into());
        }
    }
    let tmp = data_dir.join(format!(
        "{PROPOSAL_FILE}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let payload = serde_json::to_string_pretty(&proposal).map_err(|e| e.to_string())?;
    let write_res = (|| -> Result<(), String> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp)
            .map_err(|e| format!("创建临时提案文件失败：{e}"))?;
        file.write_all(payload.as_bytes())
            .map_err(|e| format!("写入提案失败：{e}"))?;
        file.sync_all()
            .map_err(|e| format!("落盘提案失败：{e}"))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = shared_local_rules::replace_file_atomically(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("保存提案失败：{err}"));
    }

    Ok(json!({
        "ok": true,
        "proposalId": proposal.id,
        "addedHotwords": proposal.add_hotwords.len(),
        "hasContextTemplate": proposal.context_template.is_some(),
        "addedReplaceRules": proposal.add_replace_rules.len(),
        "message": "已保存个性设定建议，用户在「说吧!」打开「个性设定」即可预览并一键应用。",
    }))
}

fn read_subtitle_filter(
    data_dir: &Path,
) -> Result<shared_local_rules::SubtitleFilterConfig, String> {
    let path = data_dir.join(shared_local_rules::SUBTITLE_FILTER_FILE);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(shared_local_rules::SubtitleFilterConfig::default());
        }
        Err(err) => return Err(format!("读取字幕过滤配置元数据失败：{err}")),
    };
    if is_symlink_or_reparse_point(&meta)
        || !meta.is_file()
        || meta.len() > shared_local_rules::MAX_FILTER_FILE_BYTES
    {
        return Err("实时字幕过滤配置文件无效或体积超出上限".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("读取字幕过滤配置失败：{e}"))?;
    let parsed = serde_json::from_str::<shared_local_rules::SubtitleFilterConfig>(&text)
        .map_err(|e| format!("解析字幕过滤配置失败：{e}"))?;
    Ok(shared_local_rules::sanitize_subtitle_filter_config(parsed))
}

struct ParsedMcpRuleInput {
    is_find: bool,
    find: String,
    name: String,
    pattern: String,
    flags: Option<String>,
    aliases: Option<Vec<String>>,
    blacklist: Option<Vec<String>>,
    replacement: Option<String>,
    enabled: Option<bool>,
}

fn parse_string_list(item: &Value, key: &str) -> Option<Vec<String>> {
    item.get(key).and_then(Value::as_array).map(|arr| {
        arr.iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    })
}

fn parse_rule_input(item: &Value) -> Option<ParsedMcpRuleInput> {
    let mode_raw = item.get("mode").and_then(Value::as_str).map(str::trim);
    let pattern = item
        .get("pattern")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let find = item
        .get("find")
        .or_else(|| item.get("term"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let is_find = match mode_raw {
        Some("regex") => false,
        Some("find") => true,
        _ => pattern.is_empty(),
    };
    if is_find {
        if find.is_empty() || shared_local_rules::normalize_fuzzy_key(&find).is_empty() {
            return None;
        }
    } else if pattern.is_empty() {
        return None;
    }
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let flags = item
        .get("flags")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string());
    let aliases = parse_string_list(item, "aliases");
    let blacklist = parse_string_list(item, "blacklist");
    let replacement = item
        .get("replacement")
        .and_then(Value::as_str)
        .map(|s| s.to_string());
    let enabled = item.get("enabled").and_then(Value::as_bool);
    Some(ParsedMcpRuleInput {
        is_find,
        find,
        name,
        pattern,
        flags,
        aliases,
        blacklist,
        replacement,
        enabled,
    })
}

fn into_local_rule(input: ParsedMcpRuleInput) -> shared_local_rules::LocalRule {
    if input.is_find {
        shared_local_rules::LocalRule {
            id: String::new(),
            enabled: input.enabled.unwrap_or(true),
            mode: "find".into(),
            find: input.find,
            aliases: input.aliases.unwrap_or_default(),
            blacklist: input.blacklist.unwrap_or_default(),
            flags: input.flags.unwrap_or_else(|| "gi".into()),
            replacement: input.replacement.unwrap_or_default(),
            ..shared_local_rules::LocalRule::default()
        }
    } else {
        let name = if input.name.is_empty() {
            input.pattern.chars().take(24).collect()
        } else {
            input.name
        };
        shared_local_rules::LocalRule {
            id: String::new(),
            enabled: input.enabled.unwrap_or(true),
            name,
            mode: "regex".into(),
            pattern: input.pattern,
            flags: input.flags.unwrap_or_else(|| "g".into()),
            blacklist: input.blacklist.unwrap_or_default(),
            replacement: input.replacement.unwrap_or_default(),
            ..shared_local_rules::LocalRule::default()
        }
    }
}

fn run_get_subtitle_filter(data_dir: &Path) -> Result<Value, String> {
    let config = read_subtitle_filter(data_dir)?;
    serde_json::to_value(&config).map_err(|e| e.to_string())
}

fn run_update_subtitle_filter(data_dir: &Path, args: &Value) -> Result<Value, String> {
    let mut config = read_subtitle_filter(data_dir)?;
    let mut touched = false;

    if let Some(v) = args.get("enabled").and_then(Value::as_bool) {
        config.enabled = v;
        touched = true;
    }
    if let Some(v) = args.get("filter_original").and_then(Value::as_bool) {
        config.filter_original = v;
        touched = true;
    }
    if let Some(v) = args.get("filter_translation").and_then(Value::as_bool) {
        config.filter_translation = v;
        touched = true;
    }
    if let Some(v) = args.get("mask_mode").and_then(Value::as_str) {
        if v != "stars" && v != "custom" {
            return Err("mask_mode 仅支持 \"stars\" 或 \"custom\"".into());
        }
        config.mask_mode = v.to_string();
        touched = true;
    }
    if let Some(v) = args.get("custom_mask").and_then(Value::as_str) {
        config.custom_mask = v.to_string();
        touched = true;
    }
    if let Some(v) = args.get("holdback_enabled").and_then(Value::as_bool) {
        config.holdback_enabled = v;
        touched = true;
    }

    if let Some(replace_arr) = args.get("replace_all_rules").and_then(Value::as_array) {
        config.rules = replace_arr
            .iter()
            .filter_map(parse_rule_input)
            .map(into_local_rule)
            .collect();
        touched = true;
    }

    if let Some(upsert_arr) = args.get("upsert_rules").and_then(Value::as_array) {
        for item in upsert_arr {
            let Some(parsed) = parse_rule_input(item) else {
                continue;
            };
            if parsed.is_find {
                let key = shared_local_rules::normalize_fuzzy_key(&parsed.find);
                if let Some(existing) = config.rules.iter_mut().find(|r| {
                    r.is_find_mode() && shared_local_rules::normalize_fuzzy_key(&r.find) == key
                }) {
                    if let Some(extra_aliases) = parsed.aliases {
                        existing.aliases.extend(extra_aliases);
                    }
                    if let Some(extra_bl) = parsed.blacklist {
                        existing.blacklist.extend(extra_bl);
                    }
                    if let Some(rep) = parsed.replacement {
                        existing.replacement = rep;
                    }
                    if let Some(fl) = parsed.flags {
                        existing.flags = fl;
                    }
                    if let Some(en) = parsed.enabled {
                        existing.enabled = en;
                    }
                } else {
                    config.rules.push(into_local_rule(parsed));
                }
            } else if let Some(existing) = config.rules.iter_mut().find(|r| {
                !r.is_find_mode()
                    && ((!parsed.name.is_empty() && r.name == parsed.name)
                        || r.pattern == parsed.pattern)
            }) {
                existing.pattern = parsed.pattern;
                if !parsed.name.is_empty() {
                    existing.name = parsed.name;
                }
                if let Some(fl) = parsed.flags {
                    existing.flags = fl;
                }
                if let Some(extra_bl) = parsed.blacklist {
                    existing.blacklist.extend(extra_bl);
                }
                if let Some(rep) = parsed.replacement {
                    existing.replacement = rep;
                }
                if let Some(en) = parsed.enabled {
                    existing.enabled = en;
                }
            } else {
                config.rules.push(into_local_rule(parsed));
            }
        }
        touched = true;
    }

    if let Some(remove_arr) = args.get("remove_terms").and_then(Value::as_array) {
        let remove_raw: std::collections::HashSet<String> = remove_arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let remove_keys: std::collections::HashSet<String> = remove_raw
            .iter()
            .map(|s| shared_local_rules::normalize_fuzzy_key(s))
            .filter(|k| !k.is_empty())
            .collect();
        if !remove_raw.is_empty() {
            config.rules.retain(|r| {
                if remove_raw.contains(&r.id) || (!r.name.is_empty() && remove_raw.contains(&r.name))
                {
                    return false;
                }
                if r.is_find_mode() {
                    !remove_keys.contains(&shared_local_rules::normalize_fuzzy_key(&r.find))
                } else {
                    !remove_raw.contains(&r.pattern)
                }
            });
            touched = true;
        }
    }

    if !touched {
        return Err("至少需要提供一个可更新的字段或规则操作参数".into());
    }

    let sanitized = shared_local_rules::sanitize_subtitle_filter_config(config);
    for rule in sanitized.rules.iter().filter(|r| r.enabled) {
        shared_local_rules::validate_rule_flags(rule)?;
    }
    let target = data_dir.join(shared_local_rules::SUBTITLE_FILTER_FILE);
    shared_local_rules::write_filter_config_atomically(&target, &sanitized)?;

    Ok(json!({
        "ok": true,
        "ruleCount": sanitized.rules.len(),
        "config": sanitized,
        "message": "已保存实时字幕过滤配置，运行中的实时字幕将自动热重载生效。",
    }))
}

#[cfg(test)]
fn handle_request(data_dir: &Path, req: &Value) -> Option<Value> {
    handle_request_with_mode(data_dir, false, req)
}

fn handle_request_with_mode(data_dir: &Path, strict_beta: bool, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or_default();

    // JSON-RPC 通知没有 id，无需回包
    if id.is_none() {
        return None;
    }
    let id = id.unwrap();

    let result: Result<Value, (i64, String)> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tool_definitions()),
        "tools/call" => {
            let dir_check = if strict_beta {
                validate_strict_beta_dir(data_dir).map(|_| ())
            } else {
                validate_no_symlink_ancestors(data_dir, false)
            };
            if let Err(reason) = dir_check {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "isError": true,
                        "content": [{ "type": "text", "text": reason }]
                    }
                }));
            }
            if !is_mcp_enabled(data_dir) {
                Ok(json!({
                    "isError": true,
                    "content": [{
                        "type": "text",
                        "text": "外部 AI 连接（MCP）尚未在「说吧!」设置中开启，请先在设置中启用后再试。"
                    }]
                }))
            } else {
                let params = req.get("params").unwrap_or(&Value::Null);
                let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
                let args = params.get("arguments").unwrap_or(&Value::Null);
                let tool_res = match name {
                    "get_recent_dictations" => run_get_recent_dictations(data_dir, args, strict_beta),
                    "get_persona_settings" => run_get_persona_settings(data_dir, strict_beta),
                    "propose_persona_update" => run_propose_persona_update(data_dir, args),
                    "get_subtitle_filter" => run_get_subtitle_filter(data_dir),
                    "update_subtitle_filter" => run_update_subtitle_filter(data_dir, args),
                    other => Err(format!("未知工具：{other}")),
                };
                match tool_res {
                    Ok(value) => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&value).unwrap_or_default()
                        }]
                    })),
                    Err(msg) => Ok(json!({
                        "isError": true,
                        "content": [{ "type": "text", "text": msg }]
                    })),
                }
            }
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message }
        }),
    })
}

#[derive(Debug, Default)]
struct CliOptions {
    data_dir: Option<PathBuf>,
    strict_data_dir: bool,
}

fn parse_cli_options<I>(iter: I) -> CliOptions
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CliOptions::default();
    let mut args = iter.into_iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--strict-data-dir" || arg == "--strict-beta" {
            opts.strict_data_dir = true;
        } else if arg == "--data-dir" {
            if args.peek().is_some_and(|next| !next.starts_with("--")) {
                if let Some(val) = args.next() {
                    if !val.trim().is_empty() {
                        opts.data_dir = Some(PathBuf::from(val));
                    }
                }
            }
        } else if let Some(rest) = arg.strip_prefix("--data-dir=") {
            if !rest.trim().is_empty() {
                opts.data_dir = Some(PathBuf::from(rest));
            }
        }
    }
    opts
}

fn resolve_runtime_dir(opts: CliOptions) -> Result<(PathBuf, bool), String> {
    if opts.strict_data_dir {
        let dir = opts
            .data_dir
            .ok_or_else(|| "启用 --strict-data-dir 时必须显式传入 --data-dir，禁止回退正式版目录".to_string())?;
        let validated = validate_strict_beta_dir(&dir)?;
        return Ok((validated, true));
    }
    Ok((resolve_data_dir(opts.data_dir)?, false))
}

#[path = "../atomic_file.rs"]
mod atomic_file;

#[path = "../active_app_context/redact.rs"]
mod shared_redact;

#[path = "../application/local_rules_schema.rs"]
mod shared_local_rules;

/// 外发给外部 AI 客户端前的统一敏感信息脱敏（与主程序 `active_app_context/redact.rs` 共用实现）。
fn redact_mcp_text(text: &str) -> String {
    shared_redact::redact_sensitive_text(text)
}

fn serve_stdio<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    data_dir: &Path,
    strict_beta: bool,
) {
    use std::io::Read;
    const MAX_MCP_LINE_BYTES: usize = 256 * 1024;
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let mut limited = reader.by_ref().take((MAX_MCP_LINE_BYTES + 1) as u64);
        let Ok(read) = limited.read_until(b'\n', &mut buf) else {
            break;
        };
        if read == 0 {
            break;
        }
        if buf.len() > MAX_MCP_LINE_BYTES {
            if !buf.ends_with(b"\n") {
                let mut discard = Vec::with_capacity(4096);
                loop {
                    discard.clear();
                    let n = reader
                        .by_ref()
                        .take(4096)
                        .read_until(b'\n', &mut discard)
                        .unwrap_or(0);
                    if n == 0 || discard.ends_with(b"\n") {
                        break;
                    }
                }
            }
            let err_resp = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32600, "message": "Request exceeds 256 KiB limit" }
            });
            let _ = writeln!(writer, "{err_resp}");
            let _ = writer.flush();
            continue;
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                });
                let _ = writeln!(writer, "{err_resp}");
                let _ = writer.flush();
                continue;
            }
        };
        if let Some(resp) = handle_request_with_mode(data_dir, strict_beta, &parsed) {
            if writeln!(writer, "{resp}").and_then(|_| writer.flush()).is_err() {
                break;
            }
        }
    }
}

fn main() {
    let opts = parse_cli_options(std::env::args().skip(1));
    let (data_dir, strict_beta) = match resolve_runtime_dir(opts) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("[sayit-mcp] {err}");
            std::process::exit(2);
        }
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve_stdio(stdin.lock(), stdout.lock(), &data_dir, strict_beta);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sayit-mcp-test-{name}-{}", now_secs()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mcp_blocks_tool_calls_until_enabled_and_writes_proposal() {
        let dir = temp_dir("flow");
        // 未启用时拒绝调用工具
        let denied = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_persona_settings", "arguments": {} }
            }),
        )
        .unwrap();
        assert_eq!(denied["result"]["isError"], true);

        // 启用后可读取设置并提交提案
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        std::fs::write(
            dir.join(STATE_FILE),
            r#"{"customizationPrefs":{"hotwords":[{"text":"Tauri","weight":4}],"contextTemplate":"桌面端开发"}}"#,
        )
        .unwrap();

        let persona = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "get_persona_settings", "arguments": {} }
            }),
        )
        .unwrap();
        assert!(persona["result"]["content"][0]["text"].as_str().unwrap().contains("Tauri"));

        let proposed = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "propose_persona_update",
                    "arguments": {
                        "summary": "高频提到 Rust 与 SayIt-Polish",
                        "add_hotwords": ["SayIt-Polish", "Rust"],
                        "context_template": "桌面语音软件开发者",
                        "add_replace_rules": [{"find": "智能认色", "replacement": "智能润色"}]
                    }
                }
            }),
        )
        .unwrap();
        assert!(proposed["result"]["isError"].is_null());
        let saved: PersonaProposal =
            serde_json::from_str(&std::fs::read_to_string(dir.join(PROPOSAL_FILE)).unwrap()).unwrap();
        assert_eq!(saved.add_hotwords, vec!["SayIt-Polish", "Rust"]);
        assert_eq!(saved.context_template.as_deref(), Some("桌面语音软件开发者"));
        assert_eq!(saved.add_replace_rules.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_reads_unix_seconds_history_and_redacts_secrets() {
        let dir = temp_dir("history-secs");
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        let conn = Connection::open(dir.join(HISTORY_DB_FILE)).unwrap();
        conn.execute(
            "CREATE TABLE history_entries (
                created_at INTEGER NOT NULL,
                app_name TEXT NOT NULL,
                source_text TEXT NOT NULL,
                output_text TEXT NOT NULL,
                final_text TEXT,
                smart_processing_applied INTEGER NOT NULL,
                status TEXT NOT NULL,
                task_kind TEXT NOT NULL
            )",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO history_entries VALUES (?1, 'Notes', 'key sk-1234567890abcdefghij', 'out Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9', NULL, 0, 'succeeded', 'dictation')",
            [now_secs() as i64],
        )
        .unwrap();
        drop(conn);

        let resp = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": { "name": "get_recent_dictations", "arguments": { "days": 7 } }
            }),
        )
        .unwrap();
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("[已脱敏密钥]"), "{text}");
        assert!(!text.contains("sk-1234567890"), "{text}");
        assert!(!text.contains("eyJhbGciOiJI"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_manages_subtitle_filter_rules_and_aliases() {
        let dir = temp_dir("subtitle-filter");
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();

        // 新增查找词（兼容 term）与正则规则并启用过滤
        let upsert = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "update_subtitle_filter",
                    "arguments": {
                        "enabled": true,
                        "upsert_rules": [
                            { "term": "President Xi", "aliases": ["Xi"] },
                            { "find": "CCP", "replacement": "[MASK]" },
                            { "mode": "regex", "name": "手机号", "pattern": "1[3-9]\\d{9}", "flags": "g", "replacement": "[PHONE]" }
                        ]
                    }
                }
            }),
        )
        .unwrap();
        assert!(upsert["result"]["isError"].is_null());

        // 同主词再次 upsert 时合并别名，且支持删除词条
        let merged = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "update_subtitle_filter",
                    "arguments": {
                        "upsert_rules": [
                            { "find": "president   xi", "aliases": ["XJP", "xi"], "blacklist": ["history"] }
                        ],
                        "remove_terms": ["C.C.P."]
                    }
                }
            }),
        )
        .unwrap();
        assert!(merged["result"]["isError"].is_null());

        let got = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": { "name": "get_subtitle_filter", "arguments": {} }
            }),
        )
        .unwrap();
        let parsed: shared_local_rules::SubtitleFilterConfig =
            serde_json::from_str(got["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(parsed.enabled);
        assert_eq!(parsed.rules.len(), 2);
        assert_eq!(parsed.rules[0].mode, "find");
        assert_eq!(parsed.rules[0].find, "President Xi");
        assert_eq!(parsed.rules[0].aliases, vec!["Xi", "XJP"]);
        assert_eq!(parsed.rules[0].blacklist, vec!["history"]);
        assert_eq!(parsed.rules[1].mode, "regex");
        assert_eq!(parsed.rules[1].name, "手机号");
        assert_eq!(parsed.rules[1].pattern, r"1[3-9]\d{9}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strict_mode_rejects_missing_dir_prod_dir_and_missing_marker() {
        // 1. 缺 --data-dir（含 `--data-dir --strict-data-dir` 漏传值）绝不回退默认正式版目录
        let missing = resolve_runtime_dir(parse_cli_options(["--strict-data-dir".to_string()]));
        assert!(missing.is_err());
        let missing_val = resolve_runtime_dir(parse_cli_options([
            "--data-dir".to_string(),
            "--strict-data-dir".to_string(),
        ]));
        assert!(missing_val.is_err());

        // 2. 命中正式版目录名直接拒绝
        let prod = std::env::temp_dir().join("SayItData");
        let rejected_prod = resolve_runtime_dir(parse_cli_options([
            "--data-dir".to_string(),
            prod.to_string_lossy().into_owned(),
            "--strict-data-dir".to_string(),
        ]));
        assert!(rejected_prod.is_err());

        // 3. 缺原生测试版归属标记拒绝
        let unmarked = temp_dir("strict-unmarked");
        std::fs::write(unmarked.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        let rejected_unmarked = resolve_runtime_dir(parse_cli_options([
            "--data-dir".to_string(),
            unmarked.to_string_lossy().into_owned(),
            "--strict-data-dir".to_string(),
        ]));
        assert!(rejected_unmarked.is_err());

        // 4. 即使目录里放了正式版 say-it-state.json / history.sqlite3，strict 模式也绝不读取
        std::fs::write(
            unmarked.join(BETA_ROOT_MARKER_FILE),
            r#"{"productId":"com.henjicc.sayit.nshbeta","schemaVersion":1}"#,
        )
        .unwrap();
        std::fs::write(
            unmarked.join(STATE_FILE),
            r#"{"customizationPrefs":{"hotwords":[{"text":"ProdSecret","weight":4}]}}"#,
        )
        .unwrap();
        let (validated, strict) = resolve_runtime_dir(parse_cli_options([
            "--data-dir".to_string(),
            unmarked.to_string_lossy().into_owned(),
            "--strict-data-dir".to_string(),
        ]))
        .expect("marked beta dir");
        assert!(strict);
        let persona = handle_request_with_mode(
            &validated,
            true,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_persona_settings", "arguments": {} }
            }),
        )
        .unwrap();
        let text = persona["result"]["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains("ProdSecret"), "strict mode leaked say-it-state.json: {text}");

        let _ = std::fs::remove_dir_all(&unmarked);
    }

    #[test]
    fn strict_mode_stdio_roundtrip_reads_native_snapshots_overwrites_proposal_and_blocks_on_disable() {
        let dir = temp_dir("strict-stdio");
        std::fs::write(
            dir.join(BETA_ROOT_MARKER_FILE),
            r#"{"productId":"com.henjicc.sayit.nshbeta","schemaVersion":1}"#,
        )
        .unwrap();
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        std::fs::write(
            dir.join(NSH_HISTORY_FILE),
            json!({
                "schemaVersion": 1,
                "productId": BETA_PRODUCT_ID,
                "historyEnabled": true,
                "saveHistory": true,
                "entries": [
                    {
                        "createdAt": now_secs() as i64,
                        "appName": "Code.exe",
                        "sourceText": "口述 key sk-1234567890abcdefghij",
                        "outputText": "口述侧试 sk-1234567890abcdefghij",
                        "finalText": "口述测试 sk-1234567890abcdefghij",
                        "smartProcessingApplied": true
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join(NSH_PERSONA_FILE),
            json!({
                "schemaVersion": 1,
                "productId": BETA_PRODUCT_ID,
                "hotwords": ["SayItNSH", "Rust"],
                "contextTemplate": "原生界面重构",
                "localRulesEnabled": true,
                "replaceRules": [{ "find": "侧试", "replacement": "测试", "enabled": true }]
            })
            .to_string(),
        )
        .unwrap();

        // 通过真实 JSON-RPC stdio 循环一次跑完 initialize + 全部 5 个工具（含二次覆盖提案）
        let requests = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_recent_dictations","arguments":{"days":7,"only_corrected":true}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_persona_settings","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"propose_persona_update","arguments":{"summary":"第一次提案","add_hotwords":["NSH"]}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"propose_persona_update","arguments":{"summary":"第二次覆盖提案","add_hotwords":["NSHv2"]}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"update_subtitle_filter","arguments":{"enabled":true,"upsert_rules":[{"find":"机密词","replacement":"[隐藏]"}]}}}),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"get_subtitle_filter","arguments":{}}}),
        ]
        .iter()
        .map(|v| format!("{v}\n"))
        .collect::<String>();

        let mut out = Vec::new();
        serve_stdio(io::Cursor::new(requests.as_bytes()), &mut out, &dir, true);
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], SERVER_NAME);

        let dict_text = lines[1]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(dict_text.contains("口述测试"));
        assert!(dict_text.contains("[已脱敏密钥]"));
        assert!(!dict_text.contains("sk-1234567890"));

        let persona_text = lines[2]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(persona_text.contains("SayItNSH"));
        assert!(persona_text.contains("原生界面重构"));
        assert!(persona_text.contains("侧试"));

        assert!(lines[3]["result"]["isError"].is_null());
        assert!(lines[4]["result"]["isError"].is_null(), "second proposal overwrite must succeed on Windows");
        let saved: PersonaProposal =
            serde_json::from_str(&std::fs::read_to_string(dir.join(PROPOSAL_FILE)).unwrap()).unwrap();
        assert_eq!(saved.summary, "第二次覆盖提案");
        assert_eq!(saved.add_hotwords, vec!["NSHv2"]);

        assert!(lines[5]["result"]["isError"].is_null());
        let filter_text = lines[6]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(filter_text.contains("机密词"));

        // 关闭 MCP 后，同一目录下后续 tools/call 立即被拒绝
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":false}"#).unwrap();
        let blocked = handle_request_with_mode(
            &dir,
            true,
            &json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_persona_settings","arguments":{}}}),
        )
        .unwrap();
        assert_eq!(blocked["result"]["isError"], true);

        // 移除归属标记后（即使误开了 enabled），strict 模式同样立即拒绝
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        std::fs::remove_file(dir.join(BETA_ROOT_MARKER_FILE)).unwrap();
        let blocked_marker = handle_request_with_mode(
            &dir,
            true,
            &json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"get_persona_settings","arguments":{}}}),
        )
        .unwrap();
        assert_eq!(blocked_marker["result"]["isError"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn production_mode_reads_nsh_history_records_fallback_persona_snapshot_and_strict_beta_alias() {
        let base = temp_dir("prod-nsh-fallback");
        let prod_dir = base.join("SayItData");
        std::fs::create_dir_all(&prod_dir).unwrap();
        std::fs::write(prod_dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();

        // 1. 正式目录 history.sqlite3 中 history_entries 为空、nsh_history_records 有记录时自动回退读取并脱敏
        let conn = Connection::open(prod_dir.join(HISTORY_DB_FILE)).unwrap();
        conn.execute_batch(
            "CREATE TABLE history_entries (
                created_at INTEGER NOT NULL,
                app_name TEXT NOT NULL,
                source_text TEXT NOT NULL,
                output_text TEXT NOT NULL,
                final_text TEXT,
                smart_processing_applied INTEGER NOT NULL,
                status TEXT NOT NULL,
                task_kind TEXT NOT NULL
            );
            CREATE TABLE nsh_history_records (
                id TEXT PRIMARY KEY,
                created_at INTEGER NOT NULL,
                payload_json TEXT NOT NULL
            );",
        )
        .unwrap();
        let ts = now_secs() as i64;
        let payload = json!({
            "id": "rec-1",
            "kind": "语音输入",
            "status": "已完成",
            "text": "请发正式报告 sk-1234567890abcdefghij",
            "original": "请发侧试报告 sk-1234567890abcdefghij",
            "source": "原始口述 sk-1234567890abcdefghij",
            "created_at": ts,
            "app_name": "Code.exe",
            "smart_processing_applied": true
        })
        .to_string();
        conn.execute(
            "INSERT INTO nsh_history_records (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            rusqlite::params!["rec-1", ts, payload],
        )
        .unwrap();
        drop(conn);

        let dict = handle_request(
            &prod_dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_recent_dictations", "arguments": { "days": 7, "only_corrected": true } }
            }),
        )
        .unwrap();
        let dict_text = dict["result"]["content"][0]["text"].as_str().unwrap();
        assert!(dict_text.contains("请发正式报告"), "{dict_text}");
        assert!(dict_text.contains("Code.exe"), "{dict_text}");
        assert!(dict_text.contains("[已脱敏密钥]"), "{dict_text}");
        assert!(!dict_text.contains("sk-1234567890"), "{dict_text}");

        // 2. 正式目录同时存在旧 say-it-state.json 与新 nsh-mcp-persona.json 时优先读取正式版原生快照
        std::fs::write(
            prod_dir.join(STATE_FILE),
            r#"{"customizationPrefs":{"hotwords":[{"text":"StaleWord","weight":4}]}}"#,
        )
        .unwrap();
        std::fs::write(
            prod_dir.join(NSH_PERSONA_FILE),
            json!({
                "schemaVersion": 1,
                "productId": PRODUCTION_PRODUCT_ID,
                "hotwords": ["FreshNativeProd"],
                "contextTemplate": "正式版原生环境",
                "localRulesEnabled": true,
                "replaceRules": [{ "find": "侧试", "replacement": "测试", "enabled": true }]
            })
            .to_string(),
        )
        .unwrap();
        let persona = handle_request(
            &prod_dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "get_persona_settings", "arguments": {} }
            }),
        )
        .unwrap();
        let persona_text = persona["result"]["content"][0]["text"].as_str().unwrap();
        assert!(persona_text.contains("FreshNativeProd"), "{persona_text}");
        assert!(!persona_text.contains("StaleWord"), "{persona_text}");

        // 3. --strict-beta 作为 --strict-data-dir 别名，依然严格拒绝正式版 SayItData 目录
        let rejected = resolve_runtime_dir(parse_cli_options([
            "--data-dir".to_string(),
            prod_dir.to_string_lossy().into_owned(),
            "--strict-beta".to_string(),
        ]));
        assert!(rejected.is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn empty_sqlite_never_falls_back_to_stale_nsh_snapshot_and_respects_disabled_setting() {
        let dir = temp_dir("empty-db-no-stale-fallback");
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();

        let conn = Connection::open(dir.join(HISTORY_DB_FILE)).unwrap();
        conn.execute(
            "CREATE TABLE history_entries (
                created_at INTEGER NOT NULL,
                app_name TEXT NOT NULL,
                source_text TEXT NOT NULL,
                output_text TEXT NOT NULL,
                final_text TEXT,
                smart_processing_applied INTEGER NOT NULL,
                status TEXT NOT NULL,
                task_kind TEXT NOT NULL
            )",
            [],
        )
        .unwrap();
        drop(conn);

        std::fs::write(
            dir.join(NSH_HISTORY_FILE),
            json!({
                "schemaVersion": 1,
                "productId": PRODUCTION_PRODUCT_ID,
                "historyEnabled": true,
                "saveHistory": true,
                "entries": [
                    {
                        "createdAt": now_secs() as i64,
                        "appName": "Code.exe",
                        "sourceText": "已删旧听写",
                        "outputText": "已删旧听写",
                        "finalText": null,
                        "smartProcessingApplied": false
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();

        // 1. history.sqlite3 存在且为空时绝不回退读取陈旧 nsh-mcp-history.json
        let resp = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_recent_dictations", "arguments": { "days": 7 } }
            }),
        )
        .unwrap();
        let body: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["returned"], 0);
        assert!(body["entries"].as_array().unwrap().is_empty());

        // 2. history.sqlite3 有记录但 storage.json 显式关闭历史记录时必须返回空 + 关闭提示
        let conn = Connection::open(dir.join(HISTORY_DB_FILE)).unwrap();
        conn.execute(
            "INSERT INTO history_entries VALUES (?1, 'Notes', '有效听写', '有效听写。', NULL, 0, 'succeeded', 'dictation')",
            [now_secs() as i64],
        )
        .unwrap();
        drop(conn);
        std::fs::write(
            dir.join(STORAGE_FILE),
            json!({
                "preferences": json!({ "history": false, "save_history": false }).to_string()
            })
            .to_string(),
        )
        .unwrap();
        let disabled_storage = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "get_recent_dictations", "arguments": { "days": 7 } }
            }),
        )
        .unwrap();
        let disabled_body: Value = serde_json::from_str(
            disabled_storage["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(disabled_body["returned"], 0);
        assert!(disabled_body["note"].as_str().unwrap().contains("已关闭"));

        // 3. 无 storage.json / nsh-mcp-history.json 时，say-it-state.json 中 app_settings.historyPrefs.enabled=false 同样拦截
        let _ = std::fs::remove_file(dir.join(STORAGE_FILE));
        let _ = std::fs::remove_file(dir.join(NSH_HISTORY_FILE));
        std::fs::write(
            dir.join(STATE_FILE),
            json!({ "app_settings": { "historyPrefs": { "enabled": false } } }).to_string(),
        )
        .unwrap();
        let disabled_state = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "get_recent_dictations", "arguments": { "days": 7 } }
            }),
        )
        .unwrap();
        let state_body: Value = serde_json::from_str(
            disabled_state["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(state_body["returned"], 0);
        assert!(state_body["note"].as_str().unwrap().contains("已关闭"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persona_settings_reads_nested_app_settings_from_say_it_state() {
        let dir = temp_dir("nested-app-settings");
        std::fs::write(dir.join(MCP_CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        std::fs::write(
            dir.join(STATE_FILE),
            json!({
                "app_settings": {
                    "customizationPrefs": {
                        "hotwords": [
                            { "text": "SayItNested", "weight": 5 },
                            { "text": "Qwen3", "weight": 4 }
                        ],
                        "contextTemplate": "音频与桌面软件开发"
                    },
                    "dictationPrefs": {
                        "localRulesEnabled": true,
                        "localRules": [
                            { "mode": "find", "find": "开汇", "replacement": "开会", "enabled": true }
                        ]
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        let resp = handle_request(
            &dir,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "get_persona_settings", "arguments": {} }
            }),
        )
        .unwrap();
        let parsed: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(parsed["hotwords"], json!(["SayItNested", "Qwen3"]));
        assert_eq!(parsed["contextTemplate"], "音频与桌面软件开发");
        assert_eq!(parsed["localRulesEnabled"], true);
        assert_eq!(parsed["replaceRules"][0]["find"], "开汇");
        assert_eq!(parsed["replaceRules"][0]["replacement"], "开会");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn production_mode_rejects_symlink_or_junction_data_dir_and_pointer() {
        let base = temp_dir("prod-symlink-reject");
        let real_dir = base.join("real");
        std::fs::create_dir_all(&real_dir).unwrap();

        #[cfg(windows)]
        {
            let junc = base.join("junc");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    junc.to_string_lossy().as_ref(),
                    real_dir.to_string_lossy().as_ref(),
                ])
                .status();
            if status.is_ok_and(|s| s.success()) {
                assert!(
                    resolve_runtime_dir(parse_cli_options([
                        "--data-dir".to_string(),
                        junc.to_string_lossy().into_owned(),
                    ]))
                    .is_err(),
                    "非严格模式也必须拒绝目录联接点 --data-dir"
                );
                assert!(
                    resolve_runtime_dir(parse_cli_options([
                        "--data-dir".to_string(),
                        junc.join("child").to_string_lossy().into_owned(),
                    ]))
                    .is_err(),
                    "非严格模式必须拒绝联接点祖先路径"
                );
                std::fs::write(
                    base.join("data-root.json"),
                    json!({ "root": junc.to_string_lossy() }).to_string(),
                )
                .unwrap();
                assert!(
                    read_data_root_pointer(&base).is_err(),
                    "data-root.json 指向目录联接点时必须拒绝"
                );
                let _ = std::fs::remove_dir(&junc);
            }
        }

        #[cfg(unix)]
        {
            let sym = base.join("sym");
            if std::os::unix::fs::symlink(&real_dir, &sym).is_ok() {
                assert!(
                    resolve_runtime_dir(parse_cli_options([
                        "--data-dir".to_string(),
                        sym.to_string_lossy().into_owned(),
                    ]))
                    .is_err(),
                    "非严格模式也必须拒绝符号链接 --data-dir"
                );
                assert!(
                    resolve_runtime_dir(parse_cli_options([
                        "--data-dir".to_string(),
                        sym.join("child").to_string_lossy().into_owned(),
                    ]))
                    .is_err(),
                    "非严格模式必须拒绝符号链接祖先路径"
                );
                std::fs::write(
                    base.join("data-root.json"),
                    json!({ "root": sym.to_string_lossy() }).to_string(),
                )
                .unwrap();
                assert!(
                    read_data_root_pointer(&base).is_err(),
                    "data-root.json 指向符号链接时必须拒绝"
                );
                let _ = std::fs::remove_file(&sym);
            }
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
