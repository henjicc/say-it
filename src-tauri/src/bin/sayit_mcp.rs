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
const HISTORY_DB_FILE: &str = "history.sqlite3";

const MAX_LIMIT: i64 = 200;
const MAX_PROPOSAL_HOTWORDS: usize = 50;
const MAX_PROPOSAL_RULES: usize = 30;
const MAX_HOTWORD_CHARS: usize = 64;
const MAX_CONTEXT_CHARS: usize = 400;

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

fn resolve_data_dir(cli_dir: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = cli_dir {
        return dir;
    }
    if let Some(env_dir) = std::env::var_os("SAYIT_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(env_dir);
    }
    let Some(base) = default_app_data_dir() else {
        return PathBuf::from(".");
    };
    let pointer = base.join("data-root.json");
    if let Ok(text) = std::fs::read_to_string(&pointer) {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Some(root) = value.get("root").and_then(Value::as_str) {
                let candidate = PathBuf::from(root.trim());
                if candidate.is_absolute() && candidate.is_dir() {
                    return candidate;
                }
            }
        }
    }
    base
}

fn is_mcp_enabled(data_dir: &Path) -> bool {
    std::fs::read_to_string(data_dir.join(MCP_CONFIG_FILE))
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

fn run_get_recent_dictations(data_dir: &Path, args: &Value) -> Result<Value, String> {
    let db_path = data_dir.join(HISTORY_DB_FILE);
    if !db_path.is_file() {
        return Ok(json!({
            "total": 0,
            "topApps": [],
            "entries": [],
            "note": "尚未找到听写历史数据库，可能还没有产生听写记录。"
        }));
    }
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

    // history_entries.created_at 存 Unix 秒，截止时间按秒比较。
    let cutoff_secs = now_secs().saturating_sub((days as u64) * 86_400);
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("打开历史数据库失败：{e}"))?;
    let _ = conn.busy_timeout(std::time::Duration::from_secs(3));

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
        .query_map([cutoff_secs as i64], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .map_err(|e| format!("读取听写历史失败：{e}"))?;

    let mut entries = Vec::new();
    let mut app_counts: HashMap<String, usize> = HashMap::new();
    for row in rows.flatten() {
        let (created_at, app_name, source_text, output_text, final_text, smart_applied) = row;
        if let Some(ref filter) = app_filter {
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
                "smartProcessingApplied": smart_applied != 0,
            }));
        }
    }

    let mut top_apps: Vec<(String, usize)> = app_counts.into_iter().collect();
    top_apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top_apps.truncate(12);

    Ok(json!({
        "days": days,
        "returned": entries.len(),
        "topApps": top_apps.into_iter().map(|(app, count)| json!({"appName": app, "count": count})).collect::<Vec<_>>(),
        "entries": entries,
    }))
}

fn run_get_persona_settings(data_dir: &Path) -> Result<Value, String> {
    let state_path = data_dir.join(STATE_FILE);
    if !state_path.is_file() {
        return Ok(json!({
            "hotwords": [],
            "contextTemplate": "",
            "localRulesEnabled": false,
            "replaceRules": [],
        }));
    }
    let text = std::fs::read_to_string(&state_path).map_err(|e| format!("读取设置文件失败：{e}"))?;
    let root: Value = serde_json::from_str(&text).map_err(|e| format!("解析设置文件失败：{e}"))?;
    let custom = root.get("customizationPrefs").or_else(|| root.get("customization_prefs"));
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

    let dict = root.get("dictationPrefs").or_else(|| root.get("dictation_prefs"));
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
    let tmp = data_dir.join(format!(
        "{PROPOSAL_FILE}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let payload = serde_json::to_string_pretty(&proposal).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, payload).map_err(|e| format!("写入提案失败：{e}"))?;
    if let Err(err) = std::fs::rename(&tmp, &target) {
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
    let Ok(meta) = std::fs::metadata(&path) else {
        return Ok(shared_local_rules::SubtitleFilterConfig::default());
    };
    if !meta.is_file() || meta.len() > shared_local_rules::MAX_FILTER_FILE_BYTES {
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

fn handle_request(data_dir: &Path, req: &Value) -> Option<Value> {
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
                    "get_recent_dictations" => run_get_recent_dictations(data_dir, args),
                    "get_persona_settings" => run_get_persona_settings(data_dir),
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

fn parse_data_dir_arg() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--data-dir" {
            return args.next().map(PathBuf::from);
        }
        if let Some(rest) = arg.strip_prefix("--data-dir=") {
            return Some(PathBuf::from(rest));
        }
    }
    None
}

#[path = "../active_app_context/redact.rs"]
mod shared_redact;

#[path = "../application/local_rules_schema.rs"]
mod shared_local_rules;

/// 外发给外部 AI 客户端前的统一敏感信息脱敏（与主程序 `active_app_context/redact.rs` 共用实现）。
fn redact_mcp_text(text: &str) -> String {
    shared_redact::redact_sensitive_text(text)
}

fn main() {
    use std::io::Read;
    const MAX_MCP_LINE_BYTES: usize = 256 * 1024;
    let data_dir = resolve_data_dir(parse_data_dir_arg());
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = io::stdout().lock();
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
            let _ = writeln!(stdout, "{err_resp}");
            let _ = stdout.flush();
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
                let _ = writeln!(stdout, "{err_resp}");
                let _ = stdout.flush();
                continue;
            }
        };
        if let Some(resp) = handle_request(&data_dir, &parsed) {
            if writeln!(stdout, "{resp}").and_then(|_| stdout.flush()).is_err() {
                break;
            }
        }
    }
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
}
