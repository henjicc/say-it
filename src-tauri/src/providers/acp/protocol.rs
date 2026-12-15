//! ACP v1 JSON-RPC 2.0 协议编解码与能力解析（纯函数，不依赖子进程）。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::presets::AcpPresetId;

pub const ACP_PROTOCOL_VERSION: u64 = 1;

/// 智能助手调用 ACP Agent 时的工具权限级别。
/// 听写润色、选区改写与语音翻译输入始终强制锁定 `NoTools`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcpPermissionMode {
    /// 禁用所有工具与文件/终端访问，仅纯文本与图片对话。
    NoTools,
    /// 默认保守模式：允许只读操作，写入或执行命令前在回答窗弹行内审批。
    #[default]
    Conservative,
    /// 自动批准工作区安全编辑与常规命令，高危/越界操作仍询问。
    Auto,
    /// 完全放开（Bypass Permissions），跳过全部权限确认。
    Bypass,
}

impl AcpPermissionMode {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim() {
            "noTools" | "no_tools" => Self::NoTools,
            "auto" => Self::Auto,
            "bypass" => Self::Bypass,
            _ => Self::Conservative,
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
}

#[derive(Clone, Debug, Default)]
pub struct ParsedInit {
    pub agent_name: String,
    pub agent_title: String,
    pub agent_version: String,
    pub supports_image: bool,
    pub supports_system_prompt_append: bool,
    pub supports_system_prompt_override: bool,
    pub supports_close: bool,
    pub auth_methods: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ParsedSession {
    pub session_id: String,
    pub models: Vec<AcpDiscoveredModel>,
    pub current_model: Option<String>,
    pub model_config_id: Option<String>,
    pub reasoning_config_id: Option<String>,
    pub available_reasoning_values: Vec<String>,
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

pub fn parse_new_session_result(value: &Value) -> Result<ParsedSession, String> {
    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "ACP session/new 响应缺少 sessionId".to_string())?
        .to_string();

    let mut parsed = ParsedSession {
        session_id,
        ..Default::default()
    };

    // 1. 解析 configOptions（ACP 推荐标准字段，覆盖 Codex / Antigravity / Claude Code）。
    if let Some(options) = value.get("configOptions").and_then(Value::as_array) {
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
                parsed.available_reasoning_values = collect_select_options(opt)
                    .into_iter()
                    .map(|(v, _)| v)
                    .collect();
            } else if lower_cat == "mode" || lower_id == "mode" {
                parsed.mode_config_id = Some(id.to_string());
                parsed.available_modes = collect_select_options(opt)
                    .into_iter()
                    .map(|(v, _)| v)
                    .collect();
            }
        }
    }

    // 2. 兼容传统 `models` 字段（部分 ACP v1 Agent 未迁移到 configOptions 时提供）。
    if let Some(models_obj) = value.get("models").and_then(Value::as_object) {
        if parsed.current_model.is_none() {
            parsed.current_model = models_obj
                .get("currentModelId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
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
                if !parsed.models.iter().any(|m| m.id == id) {
                    let label = item
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    parsed.models.push(AcpDiscoveredModel {
                        id: id.to_string(),
                        label,
                    });
                }
            }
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

    Ok(parsed)
}

/// 将说吧统一的思考档位（zero/low/medium/high/xhigh/max）映射到目标 Agent 实际支持的枚举值。
pub fn match_reasoning_option(requested: &str, available: &[String]) -> Option<String> {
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

    let order: &[&str] = match requested.trim().to_ascii_lowercase().as_str() {
        "zero" | "off" | "none" => &["none", "off", "zero", "minimal", "disabled", "low"],
        "low" => &["low", "minimal", "medium", "none"],
        "medium" => &["medium", "med", "default", "low", "high"],
        "high" => &["high", "medium", "extra", "xhigh", "max"],
        "xhigh" | "extra" => &["xhigh", "extra", "extra_high", "max", "high"],
        "max" => &["max", "xhigh", "extra", "high"],
        other => {
            if let Some(exact) = available.iter().find(|v| v.eq_ignore_ascii_case(other)) {
                return Some(exact.clone());
            }
            &["low", "medium", "default"]
        }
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

    let detail = tool_call
        .get("rawInput")
        .and_then(|input| {
            input
                .get("command")
                .or_else(|| input.get("path"))
                .or_else(|| input.get("file_path"))
                .or_else(|| input.get("url"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();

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
}
