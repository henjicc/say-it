//! ACP v1 JSON-RPC 2.0 协议编解码与能力解析（纯函数，不依赖子进程）。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

use super::presets::AcpPresetId;

pub const ACP_PROTOCOL_VERSION: u64 = 1;

/// 智能助手调用 ACP Agent 时的工具权限级别。
/// 听写润色、选区改写与语音翻译输入始终强制锁定 `NoTools`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcpPermissionMode {
    /// 禁用所有工具与文件/终端访问，仅纯文本与图片对话。
    NoTools,
    /// 保守模式：允许只读与联网操作，写入文件或执行命令前在回答窗弹行内审批。
    Conservative,
    /// 默认自动批准模式：放行常规非破坏性操作（读取、编辑、常规命令等），仅在删除、系统目录写入或高危命令前询问。
    #[default]
    Auto,
    /// 完全放开（Bypass Permissions），跳过全部权限确认。
    Bypass,
}

impl AcpPermissionMode {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim() {
            "noTools" | "no_tools" => Self::NoTools,
            "conservative" => Self::Conservative,
            "bypass" => Self::Bypass,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoTools => "noTools",
            Self::Conservative => "conservative",
            Self::Auto => "auto",
            Self::Bypass => "bypass",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpConfigOptionChoice {
    pub value: String,
    pub label: String,
}

/// 单个 ACP 模型对应的思考档位元数据（来自 `configOptions[category="thought_level"]`
/// 或无 `configOptions` 时的 legacy 变体折叠）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AcpModelReasoningMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default)]
    pub options: Vec<AcpConfigOptionChoice>,
    /// 仅当 Agent 不支持 `configOptions`、仅提供 legacy `models.availableModels` 笛卡尔展开时使用：
    /// `effort -> wire modelId`（如 `"high" -> "gpt-5.3-codex/high"`）。
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub legacy_variant_models: HashMap<String, String>,
}

/// 握手与探测后持久化的 ACP 能力快照（写入 `profile.config["acpSnapshot"]`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AcpAgentSnapshot {
    pub agent_name: String,
    pub agent_title: String,
    pub agent_version: String,
    pub supports_image: bool,
    pub supports_system_prompt_append: bool,
    pub supports_system_prompt_override: bool,
    pub supports_close: bool,
    pub auth_methods: Vec<String>,
    pub auth_required: bool,
    pub auth_hint: String,
    pub detected_runtime: String,
    pub ready: bool,
    pub last_error: String,
    pub model_config_id: Option<String>,
    pub reasoning_config_id: Option<String>,
    pub mode_config_id: Option<String>,
    pub available_reasoning_values: Vec<String>,
    pub available_modes: Vec<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub model_reasoning: HashMap<String, AcpModelReasoningMeta>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpDiscoveredModel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpProbeResult {
    pub snapshot: AcpAgentSnapshot,
    pub models: Vec<AcpDiscoveredModel>,
    pub current_model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpImageInput {
    pub mime_type: String,
    pub base64_data: String,
}

impl AcpImageInput {
    /// 解析 `data:image/<sub-type>;base64,<payload>` 数据 URL。
    pub fn from_data_url(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("data:")?;
        let (meta, payload) = rest.split_once(',')?;
        let mime = meta.strip_suffix(";base64")?.trim();
        if !mime.starts_with("image/") || payload.trim().is_empty() {
            return None;
        }
        Some(Self {
            mime_type: mime.to_string(),
            base64_data: payload.trim().to_string(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpToolStep {
    pub id: String,
    pub title: String,
    pub status: String,
}

#[derive(Clone, Debug)]
pub enum AcpStreamEvent {
    TextDelta(String),
    ThoughtDelta(String),
    ToolStep(AcpToolStep),
}

#[derive(Clone, Debug, Default)]
pub struct AcpPromptResult {
    pub output: String,
    pub reasoning: String,
    pub stop_reason: String,
    pub session_id: String,
    pub cwd: String,
}

#[derive(Clone, Debug, Default)]
pub struct ParsedInit {
    pub agent_name: String,
    pub agent_title: String,
    pub agent_version: String,
    pub supports_image: bool,
    pub supports_load_session: bool,
    pub supports_system_prompt_append: bool,
    pub supports_system_prompt_override: bool,
    pub supports_close: bool,
    pub auth_methods: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ParsedConfigOptions {
    pub models: Vec<AcpDiscoveredModel>,
    pub current_model: Option<String>,
    pub model_config_id: Option<String>,
    pub reasoning_config_id: Option<String>,
    pub current_reasoning: Option<String>,
    pub reasoning_options: Vec<AcpConfigOptionChoice>,
    pub mode_config_id: Option<String>,
    pub available_modes: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ParsedSession {
    pub session_id: String,
    pub models: Vec<AcpDiscoveredModel>,
    pub current_model: Option<String>,
    pub model_config_id: Option<String>,
    pub reasoning_config_id: Option<String>,
    pub current_reasoning: Option<String>,
    pub reasoning_options: Vec<AcpConfigOptionChoice>,
    pub available_reasoning_values: Vec<String>,
    pub model_reasoning: HashMap<String, AcpModelReasoningMeta>,
    pub mode_config_id: Option<String>,
    pub available_modes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct PermissionOptionInfo {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct ParsedPermissionRequest {
    pub session_id: String,
    pub tool_kind: String,
    pub title: String,
    pub detail: String,
    pub options: Vec<PermissionOptionInfo>,
}

pub fn build_initialize_params() -> Value {
    json!({
        "protocolVersion": ACP_PROTOCOL_VERSION,
        "clientCapabilities": {
            "fs": {
                "readTextFile": false,
                "writeTextFile": false
            },
            "terminal": false
        },
        "clientInfo": {
            "name": "say-it",
            "title": "SayIt",
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

pub fn parse_initialize_result(value: &Value) -> ParsedInit {
    let agent_info = value.get("agentInfo").unwrap_or(&Value::Null);
    let agent_name = agent_info
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let agent_title = agent_info
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(&agent_name)
        .to_string();
    let agent_version = agent_info
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let caps = value.get("agentCapabilities").unwrap_or(&Value::Null);
    let supports_load_session = caps
        .get("loadSession")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let prompt_caps = caps.get("promptCapabilities").unwrap_or(&Value::Null);
    let supports_image = prompt_caps
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let session_caps = caps.get("sessionCapabilities").unwrap_or(&Value::Null);
    let supports_close = session_caps.get("close").is_some_and(|v| !v.is_null());
    let sp_cap = session_caps.get("systemPrompt");
    let supports_system_prompt_append = sp_cap.is_some_and(|v| !v.is_null());
    let supports_system_prompt_override = sp_cap
        .and_then(|v| v.pointer("/mode/override"))
        .is_some_and(|v| !v.is_null());

    let auth_methods = value
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    ParsedInit {
        agent_name,
        agent_title,
        agent_version,
        supports_image,
        supports_load_session,
        supports_system_prompt_append,
        supports_system_prompt_override,
        supports_close,
        auth_methods,
    }
}

pub fn build_new_session_params(
    cwd: &str,
    system_prompt: Option<&str>,
    init: &ParsedInit,
    preset: AcpPresetId,
    permission_mode: AcpPermissionMode,
) -> Value {
    let mut params = serde_json::Map::new();
    params.insert("cwd".into(), json!(cwd));
    params.insert("mcpServers".into(), json!([]));

    if let Some(prompt_text) = system_prompt.map(str::trim).filter(|s| !s.is_empty()) {
        if permission_mode == AcpPermissionMode::NoTools && init.supports_system_prompt_override {
            params.insert(
                "systemPrompt".into(),
                json!({
                    "mode": "override",
                    "content": [{ "type": "text", "text": prompt_text }]
                }),
            );
        } else if init.supports_system_prompt_append {
            params.insert(
                "systemPrompt".into(),
                json!({
                    "mode": "append",
                    "content": [{ "type": "text", "text": prompt_text }]
                }),
            );
        }
    }

    // Claude Agent ACP 原生支持通过 _meta.claudeCode.options.tools = [] 彻底关闭工具。
    if preset == AcpPresetId::Claude && permission_mode == AcpPermissionMode::NoTools {
        params.insert(
            "_meta".into(),
            json!({
                "claudeCode": {
                    "options": {
                        "tools": []
                    }
                }
            }),
        );
    }

    Value::Object(params)
}

fn collect_select_options(opt: &Value) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let Some(options) = opt.get("options").and_then(Value::as_array) else {
        return out;
    };
    for entry in options {
        if let Some(value) = entry.get("value").and_then(Value::as_str) {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            out.push((value.trim().to_string(), name));
        } else if let Some(group_options) = entry.get("options").and_then(Value::as_array) {
            for nested in group_options {
                if let Some(value) = nested.get("value").and_then(Value::as_str) {
                    let name = nested
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    out.push((value.trim().to_string(), name));
                }
            }
        }
    }
    out.retain(|(v, _)| !v.is_empty());
    out
}

/// 解析 `session/new` 或 `session/set_config_option` 返回的 `configOptions` 数组。
pub fn parse_config_options(options: &[Value]) -> ParsedConfigOptions {
    let mut parsed = ParsedConfigOptions::default();
    for opt in options {
        let id = opt
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let category = opt
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let lower_id = id.to_ascii_lowercase();
        let lower_cat = category.to_ascii_lowercase();

        if lower_cat == "model" || lower_id == "model" {
            parsed.model_config_id = Some(id.to_string());
            if let Some(cur) = opt
                .get("currentValue")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parsed.current_model = Some(cur.to_string());
            }
            for (val, label) in collect_select_options(opt) {
                if !parsed.models.iter().any(|m| m.id == val) {
                    parsed.models.push(AcpDiscoveredModel { id: val, label });
                }
            }
        } else if lower_cat == "thought_level"
            || matches!(
                lower_id.as_str(),
                "thought_level" | "reasoning_effort" | "effort" | "thinking" | "thinking_level"
            )
        {
            parsed.reasoning_config_id = Some(id.to_string());
            parsed.current_reasoning = opt
                .get("currentValue")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            parsed.reasoning_options = collect_select_options(opt)
                .into_iter()
                .map(|(value, label)| AcpConfigOptionChoice {
                    label: label.unwrap_or_else(|| value.clone()),
                    value,
                })
                .collect();
        } else if lower_cat == "mode" || lower_id == "mode" {
            parsed.mode_config_id = Some(id.to_string());
            parsed.available_modes = collect_select_options(opt)
                .into_iter()
                .map(|(v, _)| v)
                .collect();
        }
    }
    parsed
}

fn canonical_effort_rank(raw: &str) -> Option<(&'static str, &'static str, usize)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "none" | "off" | "disabled" => Some(("none", "None", 0)),
        "minimal" => Some(("minimal", "Minimal", 1)),
        "low" => Some(("low", "Low", 2)),
        "medium" | "med" => Some(("medium", "Medium", 3)),
        "high" => Some(("high", "High", 4)),
        "xhigh" | "extra" | "extra_high" | "extra-high" => Some(("xhigh", "Extra", 5)),
        "max" => Some(("max", "Max", 6)),
        _ => None,
    }
}

fn strip_parenthesized_effort(label: &str) -> Option<(String, &'static str, &'static str, usize)> {
    let trimmed = label.trim();
    let open = trimmed.rfind('(')?;
    let close = trimmed.rfind(')')?;
    if close <= open + 1 || close + 1 != trimmed.len() {
        return None;
    }
    let inside = &trimmed[open + 1..close];
    let (effort_val, effort_label, rank) = canonical_effort_rank(inside)?;
    let base_label = trimmed[..open].trim();
    if base_label.is_empty() {
        return None;
    }
    Some((base_label.to_string(), effort_val, effort_label, rank))
}

fn parse_legacy_effort_variant(
    id: &str,
    label: Option<&str>,
) -> Option<(String, Option<String>, &'static str, &'static str, usize, bool)> {
    // 1. `model/effort`（如 codex-acp / claude-agent-acp legacy `gpt-5.3-codex/high`）
    if let Some((base_id, suffix)) = id.rsplit_once('/') {
        let base_id = base_id.trim();
        if !base_id.is_empty() {
            if let Some((effort_val, effort_label, rank)) = canonical_effort_rank(suffix) {
                let base_label = label.map(|l| {
                    strip_parenthesized_effort(l)
                        .map(|(b, _, _, _)| b)
                        .unwrap_or_else(|| l.to_string())
                });
                return Some((
                    base_id.to_string(),
                    base_label,
                    effort_val,
                    effort_label,
                    rank,
                    true,
                ));
            }
        }
    }
    // 2. `model-effort` + `Model Name (Effort)`（如 agy legacy `gemini-4-neon-high`）
    if let Some((base_id, suffix)) = id.rsplit_once('-') {
        let base_id = base_id.trim();
        if !base_id.is_empty() {
            if let Some((id_effort, id_label, rank)) = canonical_effort_rank(suffix) {
                if let Some(raw_label) = label {
                    if let Some((base_label, label_effort, _, _)) =
                        strip_parenthesized_effort(raw_label)
                    {
                        if label_effort == id_effort {
                            return Some((
                                base_id.to_string(),
                                Some(base_label),
                                id_effort,
                                id_label,
                                rank,
                                false,
                            ));
                        }
                    }
                }
            }
        }
    }
    None
}

/// 仅用于无 `configOptions`、仅提供 legacy `models.availableModels` 的旧版 ACP Agent：
/// 把按思考档位笛卡尔展开的 `model/effort` 或 `model-effort` 条目归并回单个模型 + 思考档位映射。
fn collapse_legacy_effort_variants(
    raw_models: Vec<AcpDiscoveredModel>,
    raw_current: Option<String>,
) -> (
    Vec<AcpDiscoveredModel>,
    Option<String>,
    HashMap<String, AcpModelReasoningMeta>,
) {
    struct VariantEntry {
        wire_id: String,
        effort_val: &'static str,
        effort_label: &'static str,
        rank: usize,
        is_slash: bool,
    }
    let mut grouped: HashMap<String, (Option<String>, Vec<VariantEntry>)> = HashMap::new();
    let mut parsed_rows = Vec::with_capacity(raw_models.len());

    for item in raw_models {
        let variant = parse_legacy_effort_variant(&item.id, item.label.as_deref());
        if let Some((base_id, base_label, effort_val, effort_label, rank, is_slash)) = &variant {
            let entry = grouped
                .entry(base_id.clone())
                .or_insert_with(|| (base_label.clone(), Vec::new()));
            if entry.0.is_none() {
                entry.0 = base_label.clone();
            }
            entry.1.push(VariantEntry {
                wire_id: item.id.clone(),
                effort_val,
                effort_label,
                rank: *rank,
                is_slash: *is_slash,
            });
        }
        parsed_rows.push((item, variant));
    }

    let mut collapsed_models: Vec<AcpDiscoveredModel> = Vec::new();
    let mut model_reasoning: HashMap<String, AcpModelReasoningMeta> = HashMap::new();
    let mut wire_to_base: HashMap<String, (String, String)> = HashMap::new();

    for (item, variant) in parsed_rows {
        if let Some((base_id, _, _, _, _, _)) = variant {
            let already_collapsed = model_reasoning.contains_key(&base_id);
            let should_collapse = already_collapsed
                || grouped
                    .get(&base_id)
                    .is_some_and(|(_, list)| list.len() >= 2 || list.iter().any(|v| v.is_slash));
            if should_collapse {
                if !already_collapsed {
                    if let Some((base_label, mut variants)) = grouped.remove(&base_id) {
                        variants.sort_by_key(|v| v.rank);
                        let mut options = Vec::with_capacity(variants.len());
                        let mut variant_map = HashMap::with_capacity(variants.len());
                        for v in &variants {
                            if !variant_map.contains_key(v.effort_val) {
                                options.push(AcpConfigOptionChoice {
                                    value: v.effort_val.to_string(),
                                    label: v.effort_label.to_string(),
                                });
                                variant_map.insert(v.effort_val.to_string(), v.wire_id.clone());
                            }
                            wire_to_base.insert(
                                v.wire_id.clone(),
                                (base_id.clone(), v.effort_val.to_string()),
                            );
                        }
                        let default_value = options.first().map(|o| o.value.clone());
                        collapsed_models.push(AcpDiscoveredModel {
                            id: base_id.clone(),
                            label: base_label,
                        });
                        model_reasoning.insert(
                            base_id,
                            AcpModelReasoningMeta {
                                config_id: None,
                                default_value,
                                options,
                                legacy_variant_models: variant_map,
                            },
                        );
                    }
                }
                continue;
            }
        }
        if !collapsed_models.iter().any(|m| m.id == item.id) {
            collapsed_models.push(item);
        }
    }

    let resolved_current = raw_current.map(|cur| {
        if let Some((base_id, effort)) = wire_to_base.get(&cur) {
            if let Some(meta) = model_reasoning.get_mut(base_id) {
                meta.default_value = Some(effort.clone());
            }
            base_id.clone()
        } else {
            cur
        }
    });

    (collapsed_models, resolved_current, model_reasoning)
}

pub fn parse_new_session_result(value: &Value) -> Result<ParsedSession, String> {
    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "ACP session/new 响应缺少 sessionId".to_string())?
        .to_string();
    Ok(parse_session_payload(session_id, value))
}

/// 解析 `session/load` 响应：ACP 规范允许响应省略 `sessionId` 或仅返回空对象，
/// 复用传入的 `session_id` 并尽可能提取返回的配置项与模式。
pub fn parse_load_session_result(session_id: String, value: &Value) -> ParsedSession {
    parse_session_payload(session_id, value)
}

fn parse_session_payload(session_id: String, value: &Value) -> ParsedSession {
    let mut parsed = ParsedSession {
        session_id,
        ..Default::default()
    };

    // 1. 优先解析 ACP v1 标准 `configOptions`（将模型与 `thought_level` 正交分离）。
    if let Some(options) = value.get("configOptions").and_then(Value::as_array) {
        let cfg = parse_config_options(options);
        parsed.models = cfg.models;
        parsed.current_model = cfg.current_model;
        parsed.model_config_id = cfg.model_config_id;
        parsed.reasoning_config_id = cfg.reasoning_config_id;
        parsed.current_reasoning = cfg.current_reasoning;
        parsed.available_reasoning_values = cfg
            .reasoning_options
            .iter()
            .map(|item| item.value.clone())
            .collect();
        parsed.reasoning_options = cfg.reasoning_options;
        parsed.mode_config_id = cfg.mode_config_id;
        parsed.available_modes = cfg.available_modes;
    }

    // 2. 仅当 `configOptions` 未提供模型列表时，才回退读取 legacy `models.availableModels`，
    // 避免把旧协议为兼容性展开的 `model (High)/(Low)` 笛卡尔组合重复并入模型列表。
    if parsed.models.is_empty() {
        if let Some(models_obj) = value.get("models").and_then(Value::as_object) {
            let legacy_current = parsed.current_model.take().or_else(|| {
                models_obj
                    .get("currentModelId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });
            let mut raw_models = Vec::new();
            if let Some(list) = models_obj.get("availableModels").and_then(Value::as_array) {
                for item in list {
                    let Some(id) = item
                        .get("modelId")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    if !raw_models.iter().any(|m: &AcpDiscoveredModel| m.id == id) {
                        let label = item
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        raw_models.push(AcpDiscoveredModel {
                            id: id.to_string(),
                            label,
                        });
                    }
                }
            }
            let (collapsed, resolved_current, collapsed_reasoning) =
                collapse_legacy_effort_variants(raw_models, legacy_current);
            parsed.models = collapsed;
            parsed.current_model = resolved_current;
            if parsed.available_reasoning_values.is_empty() {
                let mut union = Vec::new();
                for meta in collapsed_reasoning.values() {
                    for opt in &meta.options {
                        if !union.iter().any(|v| v == &opt.value) {
                            union.push(opt.value.clone());
                        }
                    }
                }
                parsed.available_reasoning_values = union;
            }
            parsed.model_reasoning = collapsed_reasoning;
        }
    }

    // 3. 兼容传统 `modes` 字段。
    if parsed.available_modes.is_empty() {
        if let Some(list) = value
            .pointer("/modes/availableModes")
            .and_then(Value::as_array)
        {
            for item in list {
                if let Some(id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    parsed.available_modes.push(id.to_string());
                }
            }
        }
    }

    parsed
}

/// 将思考档位（如 Agent 原生枚举值或说吧的 zero/low/medium/high/xhigh/max）映射到目标 Agent 实际支持的枚举值。
pub fn match_reasoning_option(requested: &str, available: &[String]) -> Option<String> {
    if available.is_empty() {
        return None;
    }
    let trimmed = requested.trim();
    if !trimmed.is_empty() {
        if let Some(exact) = available.iter().find(|v| v.eq_ignore_ascii_case(trimmed)) {
            return Some(exact.clone());
        }
    }
    let find_any = |candidates: &[&str]| -> Option<String> {
        for cand in candidates {
            if let Some(hit) = available.iter().find(|v| v.eq_ignore_ascii_case(cand)) {
                return Some(hit.clone());
            }
        }
        None
    };

    let order: &[&str] = match trimmed.to_ascii_lowercase().as_str() {
        "zero" | "off" | "none" => &["none", "off", "zero", "minimal", "disabled", "low"],
        "minimal" => &["minimal", "low", "none"],
        "low" => &["low", "minimal", "medium", "none"],
        "medium" => &["medium", "med", "default", "low", "high"],
        "high" => &["high", "medium", "extra", "xhigh", "max"],
        "xhigh" | "extra" => &["xhigh", "extra", "extra_high", "max", "high"],
        "max" => &["max", "xhigh", "extra", "high"],
        _ => &["low", "medium", "default"],
    };
    find_any(order)
}

/// 将说吧四级权限映射到目标 Agent 支持的 `mode` ID。
pub fn match_mode_option(mode: AcpPermissionMode, available: &[String]) -> Option<String> {
    if available.is_empty() {
        return None;
    }
    let find_any = |candidates: &[&str]| -> Option<String> {
        for cand in candidates {
            if let Some(hit) = available.iter().find(|v| v.eq_ignore_ascii_case(cand)) {
                return Some(hit.clone());
            }
        }
        None
    };
    match mode {
        AcpPermissionMode::NoTools => find_any(&["read-only", "readonly", "plan"]),
        AcpPermissionMode::Conservative => {
            find_any(&["default", "read-only", "readonly", "standard", "ask"])
        }
        AcpPermissionMode::Auto => find_any(&[
            "auto",
            "auto_review",
            "auto-review",
            "accept-edits",
            "acceptEdits",
            "workspace-write",
            "default",
        ]),
        AcpPermissionMode::Bypass => find_any(&[
            "bypassPermissions",
            "bypass-permissions",
            "bypass",
            "full_access",
            "full-access",
            "danger-full-access",
            "yolo",
            "auto",
        ]),
    }
}

pub fn build_prompt_blocks(text: &str, images: &[AcpImageInput]) -> Vec<Value> {
    let mut blocks = Vec::with_capacity(1 + images.len());
    blocks.push(json!({
        "type": "text",
        "text": text,
    }));
    for img in images {
        blocks.push(json!({
            "type": "image",
            "mimeType": img.mime_type,
            "data": img.base64_data,
        }));
    }
    blocks
}

pub fn parse_session_update(params: &Value) -> Option<AcpStreamEvent> {
    let update = params.get("update")?;
    let kind = update.get("sessionUpdate").and_then(Value::as_str)?;
    match kind {
        "agent_message_chunk" => {
            let text = update
                .pointer("/content/text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if text.is_empty() {
                None
            } else {
                Some(AcpStreamEvent::TextDelta(text.to_string()))
            }
        }
        "agent_thought_chunk" => {
            let text = update
                .pointer("/content/text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if text.is_empty() {
                None
            } else {
                Some(AcpStreamEvent::ThoughtDelta(text.to_string()))
            }
        }
        "tool_call" | "tool_call_update" => {
            let id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let explicit_title = update
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    update
                        .get("kind")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(tool_kind_label)
                });
            let title = if kind == "tool_call_update" {
                explicit_title.unwrap_or_default()
            } else {
                explicit_title.unwrap_or_else(|| {
                    crate::i18n::tr3("执行工具", "執行工具", "Run tool").to_string()
                })
            };
            let status = update
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("in_progress")
                .to_string();
            Some(AcpStreamEvent::ToolStep(AcpToolStep { id, title, status }))
        }
        _ => None,
    }
}

fn tool_kind_label(kind: &str) -> String {
    match kind {
        "read" => crate::i18n::tr3("读取文件", "讀取檔案", "Read file").into(),
        "edit" => crate::i18n::tr3("修改文件", "修改檔案", "Edit file").into(),
        "delete" => crate::i18n::tr3("删除文件", "刪除檔案", "Delete file").into(),
        "move" => crate::i18n::tr3("移动文件", "移動檔案", "Move file").into(),
        "search" => crate::i18n::tr3("搜索内容", "搜尋內容", "Search").into(),
        "execute" => crate::i18n::tr3("运行命令", "執行命令", "Run command").into(),
        "fetch" => crate::i18n::tr3("获取网页", "擷取網頁", "Fetch web page").into(),
        "think" => crate::i18n::tr3("分析规划", "分析規劃", "Plan & analyze").into(),
        _ => crate::i18n::tr3("执行工具", "執行工具", "Run tool").into(),
    }
}

fn value_as_command_or_path(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    if let Some(arr) = val.as_array() {
        let parts: Vec<&str> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !parts.is_empty() {
            return Some(parts.join(" "));
        }
    }
    None
}

fn extract_permission_detail(tool_call: &Value) -> String {
    if let Some(input) = tool_call.get("rawInput") {
        // 命令类字段优先（兼容字符串与字符串数组 argv 形式）。
        for key in ["command", "cmd", "argv", "args"] {
            if let Some(v) = input.get(key).and_then(value_as_command_or_path) {
                return v;
            }
        }
        // 路径/目标类字段（兼容不同 ACP 适配器的命名差异，多字段合并保留全部待检路径）。
        let mut paths = Vec::new();
        for key in [
            "path",
            "file_path",
            "filePath",
            "target_file",
            "targetPath",
            "destination",
            "dest",
            "to",
            "from",
            "source",
            "url",
        ] {
            if let Some(v) = input.get(key).and_then(value_as_command_or_path) {
                if !paths.contains(&v) {
                    paths.push(v);
                }
            }
        }
        if !paths.is_empty() {
            return paths.join("\n");
        }
    }
    // ACP 标准字段：`toolCall.locations[].path`
    if let Some(locs) = tool_call.get("locations").and_then(Value::as_array) {
        let mut paths = Vec::new();
        for loc in locs {
            if let Some(p) = loc
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let owned = p.to_string();
                if !paths.contains(&owned) {
                    paths.push(owned);
                }
            }
        }
        if !paths.is_empty() {
            return paths.join("\n");
        }
    }
    // 未识别字段但存在非空对象/字符串载荷时提取精简摘要，避免 detail 退化为空白导致审批展示失真。
    if let Some(input) = tool_call.get("rawInput") {
        if let Some(s) = input.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return s.chars().take(240).collect();
        }
        if input.as_object().is_some_and(|m| !m.is_empty()) {
            let serialized = input.to_string();
            return serialized.chars().take(240).collect();
        }
    }
    String::new()
}

pub fn parse_permission_request(params: &Value) -> ParsedPermissionRequest {
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
    let tool_kind = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let raw_title = tool_call
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            (!tool_kind.is_empty()).then(|| tool_kind_label(&tool_kind))
        })
        .unwrap_or_else(|| {
            crate::i18n::tr3("执行敏感操作", "執行敏感操作", "Perform privileged action")
                .to_string()
        });

    let detail = extract_permission_detail(tool_call);

    let options = params
        .get("options")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let option_id = item.get("optionId").and_then(Value::as_str)?.to_string();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let kind = item
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    Some(PermissionOptionInfo {
                        option_id,
                        name,
                        kind,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    ParsedPermissionRequest {
        session_id,
        tool_kind,
        title: raw_title,
        detail,
        options,
    }
}

/// 构造 `session/request_permission` 响应。
/// 按 ACP v1 规范：取消时必须返回 `{"outcome": {"outcome": "cancelled"}}`。
pub fn build_permission_response(
    options: &[PermissionOptionInfo],
    allow: bool,
    cancelled: bool,
) -> Value {
    if cancelled {
        return json!({ "outcome": { "outcome": "cancelled" } });
    }
    let target_kinds: &[&str] = if allow {
        &["allow_once", "allow_always"]
    } else {
        &["reject_once", "reject_always"]
    };
    for kind in target_kinds {
        if let Some(opt) = options.iter().find(|o| o.kind == *kind) {
            return json!({
                "outcome": {
                    "outcome": "selected",
                    "optionId": opt.option_id,
                }
            });
        }
    }
    if allow {
        if let Some(first) = options.first() {
            return json!({
                "outcome": {
                    "outcome": "selected",
                    "optionId": first.option_id,
                }
            });
        }
    }
    json!({ "outcome": { "outcome": "cancelled" } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_initialize_and_session_config_options() {
        let init = parse_initialize_result(&json!({
            "protocolVersion": 1,
            "agentInfo": { "name": "codex-acp", "title": "Codex", "version": "2.15.0" },
            "agentCapabilities": {
                "promptCapabilities": { "image": true, "audio": false },
                "sessionCapabilities": {
                    "close": {},
                    "systemPrompt": { "mode": { "override": {} } }
                }
            },
            "authMethods": [{ "id": "chat-gpt" }, { "id": "api-key" }]
        }));
        assert_eq!(init.agent_name, "codex-acp");
        assert!(init.supports_image);
        assert!(init.supports_close);
        assert!(init.supports_system_prompt_append);
        assert!(init.supports_system_prompt_override);
        assert_eq!(init.auth_methods, vec!["chat-gpt", "api-key"]);

        let session = parse_new_session_result(&json!({
            "sessionId": "sess-1",
            "configOptions": [
                {
                    "id": "model",
                    "name": "Model",
                    "category": "model",
                    "type": "select",
                    "currentValue": "gpt-5.3-codex",
                    "options": [
                        { "value": "gpt-5.3-codex", "name": "GPT-5.3 Codex" },
                        { "value": "gpt-5.3-codex-mini", "name": "GPT-5.3 Codex Mini" }
                    ]
                },
                {
                    "id": "thought_level",
                    "name": "Thinking",
                    "category": "thought_level",
                    "type": "select",
                    "currentValue": "Medium",
                    "options": [
                        { "value": "None", "name": "None" },
                        { "value": "Low", "name": "Low" },
                        { "value": "Medium", "name": "Medium" },
                        { "value": "High", "name": "High" }
                    ]
                },
                {
                    "id": "mode",
                    "name": "Mode",
                    "category": "mode",
                    "type": "select",
                    "currentValue": "default",
                    "options": [
                        { "value": "default", "name": "Default" },
                        { "value": "auto", "name": "Auto" }
                    ]
                }
            ]
        }))
        .unwrap();
        assert_eq!(session.session_id, "sess-1");
        assert_eq!(session.current_model.as_deref(), Some("gpt-5.3-codex"));
        assert_eq!(session.models.len(), 2);
        assert_eq!(
            match_reasoning_option("zero", &session.available_reasoning_values).as_deref(),
            Some("None")
        );
        assert_eq!(
            match_mode_option(AcpPermissionMode::Auto, &session.available_modes).as_deref(),
            Some("auto")
        );
        assert_eq!(
            match_mode_option(AcpPermissionMode::NoTools, &session.available_modes),
            None
        );

        let update = parse_session_update(&json!({
            "sessionId": "sess-1",
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-1",
                "status": "completed"
            }
        }));
        assert_eq!(
            update.map(|ev| match ev {
                AcpStreamEvent::ToolStep(s) => (s.id, s.title, s.status),
                _ => panic!("expected tool step"),
            }),
            Some(("tc-1".to_string(), String::new(), "completed".to_string()))
        );
    }

    #[test]
    fn builds_permission_outcomes_and_parses_image_data_url() {
        let img = AcpImageInput::from_data_url("data:image/png;base64,QUJD").unwrap();
        assert_eq!(img.mime_type, "image/png");
        assert_eq!(img.base64_data, "QUJD");

        let opts = vec![
            PermissionOptionInfo {
                option_id: "allow-1".into(),
                name: "Allow once".into(),
                kind: "allow_once".into(),
            },
            PermissionOptionInfo {
                option_id: "deny-1".into(),
                name: "Reject once".into(),
                kind: "reject_once".into(),
            },
        ];
        assert_eq!(
            build_permission_response(&opts, true, false),
            json!({ "outcome": { "outcome": "selected", "optionId": "allow-1" } })
        );
        assert_eq!(
            build_permission_response(&opts, false, false),
            json!({ "outcome": { "outcome": "selected", "optionId": "deny-1" } })
        );
        assert_eq!(
            build_permission_response(&opts, false, true),
            json!({ "outcome": { "outcome": "cancelled" } })
        );
    }

    #[test]
    fn config_options_supersedes_legacy_cartesian_available_models() {
        let session = parse_new_session_result(&json!({
            "sessionId": "sess-agy",
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "gemini-4-neon-low", "name": "Gemini 4 Neon (Low)" },
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-pro-orchestrator", "name": "Orchestrator (Carbon)" }
                ]
            },
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "type": "select",
                    "currentValue": "gemini-4-neon",
                    "options": [
                        { "value": "gemini-4-neon", "name": "Gemini 4 Neon" },
                        { "value": "gemini-pro-orchestrator", "name": "Orchestrator (Carbon)" }
                    ]
                },
                {
                    "id": "thought_level",
                    "category": "thought_level",
                    "type": "select",
                    "currentValue": "high",
                    "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "high", "name": "High" },
                        { "value": "xhigh", "name": "Extra" }
                    ]
                }
            ]
        }))
        .unwrap();
        let ids: Vec<&str> = session.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["gemini-4-neon", "gemini-pro-orchestrator"]);
        assert_eq!(session.current_model.as_deref(), Some("gemini-4-neon"));
        assert_eq!(session.current_reasoning.as_deref(), Some("high"));
    }

    #[test]
    fn legacy_only_available_models_collapses_effort_variants_and_preserves_non_effort_parens() {
        let session = parse_new_session_result(&json!({
            "sessionId": "sess-legacy",
            "models": {
                "currentModelId": "gpt-5.3-codex/high",
                "availableModels": [
                    { "modelId": "gpt-5.3-codex/high", "name": "GPT-5.3 Codex (High)" },
                    { "modelId": "gpt-5.3-codex/low", "name": "GPT-5.3 Codex (Low)" },
                    { "modelId": "gemini-4-neon-medium", "name": "Gemini 4 Neon (Medium)" },
                    { "modelId": "gemini-4-neon-low", "name": "Gemini 4 Neon (Low)" },
                    { "modelId": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)" }
                ]
            }
        }))
        .unwrap();
        let ids: Vec<&str> = session.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["gpt-5.3-codex", "gemini-4-neon", "gemini-pro-orchestrator-neon"]
        );
        assert_eq!(session.current_model.as_deref(), Some("gpt-5.3-codex"));
        let codex = session.model_reasoning.get("gpt-5.3-codex").unwrap();
        assert_eq!(codex.default_value.as_deref(), Some("high"));
        assert_eq!(
            codex.options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(),
            vec!["low", "high"]
        );
        assert_eq!(
            codex.legacy_variant_models.get("high").map(String::as_str),
            Some("gpt-5.3-codex/high")
        );
        assert!(!session.model_reasoning.contains_key("gemini-pro-orchestrator-neon"));
    }

    #[test]
    fn parse_initialize_detects_load_session_and_parse_load_session_handles_empty_payload() {
        let init = parse_initialize_result(&json!({
            "agentInfo": { "name": "codex", "version": "1.0.0" },
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": { "image": true }
            }
        }));
        assert!(init.supports_load_session);
        assert!(init.supports_image);

        let loaded_empty = parse_load_session_result("sess-hist-1".into(), &json!({}));
        assert_eq!(loaded_empty.session_id, "sess-hist-1");

        let loaded_opts = parse_load_session_result(
            "sess-hist-2".into(),
            &json!({
                "configOptions": [
                    {
                        "id": "model",
                        "category": "model",
                        "currentValue": "gpt-5",
                        "options": [{ "value": "gpt-5", "name": "GPT-5" }]
                    }
                ]
            }),
        );
        assert_eq!(loaded_opts.session_id, "sess-hist-2");
        assert_eq!(loaded_opts.model_config_id.as_deref(), Some("model"));
    }

    #[test]
    fn parse_permission_request_extracts_array_commands_alt_paths_and_locations() {
        let arr_cmd = parse_permission_request(&json!({
            "sessionId": "s1",
            "toolCall": {
                "kind": "execute",
                "title": "Run command",
                "rawInput": { "command": ["rm", "-rf", "./tmp"] }
            },
            "options": []
        }));
        assert_eq!(arr_cmd.detail, "rm -rf ./tmp");

        let alt_path = parse_permission_request(&json!({
            "sessionId": "s1",
            "toolCall": {
                "kind": "edit",
                "title": "Write",
                "rawInput": { "filePath": "/etc/hosts" }
            },
            "options": []
        }));
        assert_eq!(alt_path.detail, "/etc/hosts");

        let from_locs = parse_permission_request(&json!({
            "sessionId": "s1",
            "toolCall": {
                "kind": "edit",
                "title": "Edit",
                "locations": [{ "path": "C:\\Windows\\win.ini" }]
            },
            "options": []
        }));
        assert_eq!(from_locs.detail, "C:\\Windows\\win.ini");
    }
}
