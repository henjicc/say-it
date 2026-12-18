#[path = "../../src-tauri/src/providers/credential_vault.rs"]
mod credential_vault;
pub(crate) use credential_vault::write_private_file_atomically;

use super::*;
use application::{ExecutionMode, Polish, Preferences, Recognition, Service, SpeechModel};
use credential_vault::LocalCredentialVault;
use engine::Task;
use reqwest::Url;
use std::path::PathBuf;
use zeroize::Zeroizing;

pub(crate) fn credential(dir: Option<PathBuf>, key: &str) -> Result<Option<String>, String> {
    LocalCredentialVault::open(dir.ok_or("无法定位测试版凭据目录")?)?.get(key)
}
pub(crate) fn save_credential(
    s: Studio,
    next: Preferences,
    key: &str,
    secret: &str,
) -> Result<(), String> {
    change_service(s, next, |vault| {
        if secret.is_empty() {
            vault.delete(key)
        } else {
            vault.write_verified(key, secret)
        }
    })
}

// 先检查普通偏好的存储容量，密钥操作失败时恢复原有服务清单。
fn change_service(
    s: Studio,
    next: Preferences,
    update: impl FnOnce(&LocalCredentialVault) -> Result<(), String>,
) -> Result<(), String> {
    if !s.can_save {
        return Err("偏好不可保存，未更改凭据".into());
    }
    let vault = LocalCredentialVault::open(directory().ok_or("无法定位测试版凭据目录")?)?;
    crate::settings::save(&next)?;
    if let Err(error) = update(&vault) {
        crate::settings::save(&s.prefs.get_untracked())
            .map_err(|e| format!("{error}，恢复服务列表失败：{e}"))?;
        return Err(error);
    }
    s.prefs.set(next);
    Ok(())
}

fn endpoint(value: &str) -> Result<Url, String> {
    let mut url = Url::parse(value.trim()).map_err(|_| "请填写完整的服务地址")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("地址中不能包含账号、密码、查询参数或片段".into());
    }
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    if !(url.scheme() == "https" || local && url.scheme() == "http") || url.host().is_none() {
        return Err("远程服务必须使用 HTTPS".into());
    }
    if url.path().ends_with("/chat/completions/") {
        url.path_segments_mut()
            .map_err(|_| "服务地址不正确")?
            .pop_if_empty();
    }
    if !url.path().ends_with("/chat/completions") {
        url.path_segments_mut()
            .map_err(|_| "服务地址不正确")?
            .pop_if_empty()
            .extend(["chat", "completions"]);
    }
    Ok(url)
}

pub fn directory() -> Option<PathBuf> {
    nsh_core::element::data_dir().map(|v| v.join("credentials"))
}

impl Service {
    fn account(&self) -> String {
        // 密钥与保存时的请求目标绑定，更改普通偏好中的地址不能重定向凭据。
        format!("{}:{}:{}", self.id.len(), self.id, self.endpoint)
    }
    pub fn title(&self) -> String {
        if let Some(agent) = self.endpoint.strip_prefix("acp:") {
            let label = if agent.is_empty() { "ACP" } else { agent };
            return format!("{} · {}", self.model, label);
        }
        let host = Url::parse(&self.endpoint)
            .ok()
            .and_then(|v| v.host_str().map(str::to_owned))
            .unwrap_or_default();
        if host.is_empty() {
            self.model.clone()
        } else {
            format!("{} · {}", self.model, host)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AskCapabilities {
    pub is_deepseek: bool,
    pub is_acp: bool,
    pub reasoning: bool,
    pub web_search: bool,
    pub vision: bool,
    pub tts: bool,
    pub model_name: String,
    pub display_label: String,
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn service_adapter(service: &Service) -> &'static str {
    if service.endpoint.starts_with("acp:") {
        return "acp";
    }
    let host = Url::parse(&service.endpoint)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    if host_matches(&host, "deepseek.com") {
        "deepseek"
    } else if host_matches(&host, "dashscope.aliyuncs.com") {
        "bailian"
    } else if host_matches(&host, "volces.com") {
        "volcengine"
    } else if host_matches(&host, "openai.com") {
        "openai"
    } else if host_matches(&host, "anthropic.com") {
        "anthropic"
    } else if host_matches(&host, "generativelanguage.googleapis.com") {
        "gemini"
    } else if host_matches(&host, "moonshot.cn") || host_matches(&host, "moonshot.ai") {
        "kimi"
    } else if host_matches(&host, "bigmodel.cn") {
        "bigmodel"
    } else if host_matches(&host, "xiaomimimo.com") {
        "mimo"
    } else if host_matches(&host, "minimaxi.com") || host_matches(&host, "minimax.chat") {
        "minimax"
    } else {
        "custom"
    }
}

/// 仅当原生 HTTP 协议实际支持并下发联网参数时返回 true（阿里云百炼 Chat 模式仅 qwen*/deepseek* 支持 enable_search）。
pub(crate) fn supports_native_web_search(service: &Service) -> bool {
    if service_adapter(service) != "bailian" {
        return false;
    }
    let lower = service.model.trim().to_ascii_lowercase();
    lower.starts_with("qwen") || lower.starts_with("deepseek")
}

pub(crate) fn service_ask_capabilities(service: &Service, tts: bool) -> AskCapabilities {
    let adapter = service_adapter(service);
    let lower_model = service.model.trim().to_ascii_lowercase();
    let is_acp = adapter == "acp";
    let is_deepseek = adapter == "deepseek";
    let reasoning = is_acp
        || matches!(
            adapter,
            "deepseek"
                | "openai"
                | "anthropic"
                | "gemini"
                | "bailian"
                | "volcengine"
                | "kimi"
                | "bigmodel"
                | "mimo"
                | "minimax"
        );
    let web_search = if is_acp {
        true
    } else {
        match adapter {
            "minimax" => matches!(lower_model.as_str(), "minimax-m3" | "minimax-m4"),
            "deepseek"
            | "openai"
            | "gemini"
            | "bailian"
            | "volcengine"
            | "kimi"
            | "bigmodel"
            | "mimo" => true,
            _ => false,
        }
    };
    let vision = if is_acp {
        true
    } else if is_deepseek {
        lower_model.contains("flash")
    } else {
        lower_model.contains("gpt-4o")
            || lower_model.contains("gpt-4.1")
            || lower_model.contains("gpt-5")
            || lower_model.contains("claude")
            || lower_model.contains("gemini")
            || lower_model.contains("glm-5v")
            || lower_model.contains("glm-5.4")
            || lower_model.contains("glm-5-4")
            || lower_model.contains("qwen4-max")
            || lower_model.contains("qwen4-35b-a3b")
            || lower_model.contains("minimax-m4")
            || lower_model.contains("minimax-m3.1-flash")
            || lower_model.contains("omni")
            || lower_model.contains("vl")
    };
    AskCapabilities {
        is_deepseek,
        is_acp,
        reasoning,
        web_search,
        vision,
        tts,
        model_name: service.model.clone(),
        display_label: service.title(),
    }
}

pub const DICTATION_POLISH: &str = "语音输入整理";
pub const DEFAULT_MODEL: &str = "默认大模型";
pub const FOLLOW: &str = "跟随默认大模型";
impl Preferences {
    pub(crate) fn ask_capabilities(&self) -> Option<AskCapabilities> {
        let service = self.service(Task::Ask)?;
        #[cfg(windows)]
        let tts = self.voice().is_some();
        #[cfg(not(windows))]
        let tts = false;
        Some(service_ask_capabilities(service, tts))
    }
    #[cfg(windows)]
    pub(crate) fn voice(&self) -> Option<(engine::cloud::wire::VoiceProvider, String)> {
        use engine::cloud::wire::VoiceProvider::*;
        let service = self.service(Task::Ask)?;
        // 只有官方问答地址能复用对应凭据。方舟和豆包语音使用不同密钥。
        match service.endpoint.as_str() {
            "https://api.deepseek.com/v1/chat/completions"
            | "https://api.deepseek.com/chat/completions" => Some((DeepSeek, service.account())),
            "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions" => {
                Some((Bailian, service.account()))
            }
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions"
                if self.asr_keys.contains("volcengine") =>
            {
                Some((Volcengine, engine::cloud::account("volcengine")))
            }
            _ => None,
        }
    }
    #[cfg(windows)]
    pub(crate) fn auto_speak(&self) -> bool {
        self.assistant
            .auto_speak
            .as_ref()
            .is_some_and(|id| self.service(Task::Ask).is_some_and(|s| &s.id == id))
            && self.voice().is_some()
    }

    fn caption_service_id(&self) -> Option<&str> {
        if !self.cloud_captions() {
            return None;
        }
        match self.route(Task::Translate)? {
            FOLLOW => self.default_service().map(|s| s.id.as_str()),
            id => Some(id),
        }
    }

    // 在其他页面更改模型时，不能把已开启的实时翻译直接交给另一家服务。
    pub(crate) fn change_models(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = self.caption_service_id().map(str::to_owned);
        let dictation = self.dictation_service().cloned();
        change(self);
        if self.dictation_service() != dictation.as_ref() {
            self.clear_polish_access();
            if self.dictation_service().is_some() {
                self.polish = false;
            }
        }
        if self.style.translate
            && self
                .caption_service_id()
                .is_some_and(|id| Some(id) != before.as_deref())
        {
            self.style.translate = false;
            return true;
        }
        false
    }

    pub fn switch_execution(&mut self, target: ExecutionMode, models: engine::Models) {
        if self.execution == target {
            return;
        }
        let active = std::mem::replace(&mut self.execution, target);
        self.saved_choices
            .insert(active, std::mem::take(&mut self.selection));
        self.selection = self.saved_choices.remove(&target).unwrap_or_else(|| {
            self.saved_choices
                .get(&ExecutionMode::Custom)
                .cloned()
                .unwrap_or_default()
        });
        match target {
            ExecutionMode::Custom => {}
            ExecutionMode::Cloud => {
                if self.default_service().is_none()
                    && let Some(service) = self.services.first()
                {
                    self.selection
                        .routes
                        .insert(DEFAULT_MODEL.into(), service.id.clone());
                }
            }
            ExecutionMode::Local => {
                self.selection.routes.clear();
                self.selection.online_asr.clear();
                if let Some(speech) = SpeechModel::ALL
                    .into_iter()
                    .find(|&model| models.has(model))
                {
                    for usage in [
                        Recognition::Dictation,
                        Recognition::Captions,
                        Recognition::Recording,
                        Recognition::File,
                    ] {
                        if !models.has(self.speech_model(usage)) {
                            self.select_local_asr(usage, speech);
                        }
                    }
                }
                let current = Polish::ALL
                    .into_iter()
                    .find(|&m| models.local(m) == engine::Model::Current);
                let polish = current.or_else(|| {
                    Polish::ALL
                        .into_iter()
                        .find(|&m| models.local(m) == engine::Model::Legacy)
                });
                if models.local(self.selection.local_polish) == engine::Model::Missing
                    && let Some(model) = polish
                {
                    self.selection.local_polish = model;
                }
                if models.local(self.subtitle_model()) != engine::Model::Current
                    && current.is_some()
                {
                    self.selection.caption_model = current;
                }
                for task in [
                    Task::Edit,
                    Task::Translate,
                    Task::Summary,
                    Task::Polish,
                    Task::Optimize,
                ] {
                    let available = models.local(self.local_model(Some(task)));
                    let fallback = if task == Task::Polish {
                        polish
                    } else {
                        current
                    };
                    if !matches!(
                        (available, task),
                        (engine::Model::Current, _) | (engine::Model::Legacy, Task::Polish)
                    ) && let Some(model) = fallback
                    {
                        self.selection
                            .assistant_models
                            .insert(task.usage().into(), model);
                    }
                }
            }
        }
    }

    pub fn uses_service(&self, task: Task) -> bool {
        match self.execution {
            ExecutionMode::Cloud => true,
            ExecutionMode::Local => false,
            ExecutionMode::Custom => self.selection.routes.contains_key(task.usage()),
        }
    }

    pub fn route(&self, task: Task) -> Option<&str> {
        if !self.uses_service(task) {
            return None;
        }
        Some(
            self.selection
                .routes
                .get(task.usage())
                .map(String::as_str)
                .unwrap_or(FOLLOW),
        )
    }

    pub fn default_service(&self) -> Option<&Service> {
        if self.execution == ExecutionMode::Local {
            return None;
        }
        let id = self.selection.routes.get(DEFAULT_MODEL)?;
        self.services.iter().find(|s| s.id == *id)
    }
    // 助手的手动润色、纯云端模式的默认服务都不代表允许自动发送听写结果。
    pub fn dictation_route(&self) -> Option<&str> {
        if self.execution == ExecutionMode::Local {
            return None;
        }
        self.selection
            .routes
            .get(DICTATION_POLISH)
            .map(String::as_str)
    }
    pub fn dictation_service(&self) -> Option<&Service> {
        self.resolve_service(self.dictation_route()?)
    }
    pub fn service(&self, task: Task) -> Option<&Service> {
        self.resolve_service(self.route(task)?)
    }
    fn resolve_service(&self, id: &str) -> Option<&Service> {
        if id == FOLLOW {
            return self.default_service();
        }
        self.services.iter().find(|v| v.id == id)
    }
    fn remove_service(&mut self, id: &str) {
        #[cfg(windows)]
        if self.assistant.auto_speak.as_deref() == Some(id) {
            self.assistant.auto_speak = None;
        }
        if self.dictation_service().is_some_and(|s| s.id == id) {
            self.polish = false;
        }
        for choices in std::iter::once(&mut self.selection).chain(self.saved_choices.values_mut()) {
            let default = choices.routes.get(DEFAULT_MODEL).is_some_and(|v| v == id);
            choices
                .routes
                .retain(|_, v| v != id && !(default && v == FOLLOW));
        }
        self.services.retain(|v| v.id != id);
    }
}

pub(crate) fn polish_prompt(p: &Preferences) -> String {
    format!(
        "整理口述文字，纠正改口、补全标点，整理程度为{}，仅输出整理结果。",
        ["标准", "轻度", "深度"][p.level]
    )
}
#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    #[default]
    Model,
    Off,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}
impl Thinking {
    pub const LEVELS: [Self; 7] = [
        Self::Model,
        Self::Off,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
        Self::Max,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Model => "模型默认",
            Self::Off => "关",
            Self::Low => "低",
            Self::Medium => "中",
            Self::High => "高",
            Self::XHigh => "超高",
            Self::Max => "最大",
        }
    }
    fn effort(self) -> Option<&'static str> {
        match self {
            Self::Model => None,
            Self::Off => Some("none"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::XHigh => Some("xhigh"),
            Self::Max => Some("max"),
        }
    }
}

pub async fn request(
    service: &Service,
    dir: Option<PathBuf>,
    task: Task,
    text: &str,
    command: &str,
    p: &Preferences,
) -> Result<String, String> {
    let web_search =
        task == Task::Ask && p.assistant.web_search_enabled && supports_native_web_search(service);
    let system = match task {
        Task::Ask => p.assistant.system_with_web(task, command, web_search),
        Task::Edit | Task::Translate => p.assistant.system(task, command),
        Task::Summary => format!(
            "将录音转写内容整理为{}，仅使用原文提供的信息。",
            ["会议纪要", "简报", "待办事项"][p.summary_style]
        ),
        Task::Polish => polish_prompt(p),
        Task::Optimize => return Err("请从字幕编辑器启动 AI 优化".into()),
    };
    complete_with_web(service, dir, &system, text, web_search).await
}

pub async fn complete(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
) -> Result<String, String> {
    complete_with_web(service, dir, system, text, false).await
}

async fn complete_with_web(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    web_search: bool,
) -> Result<String, String> {
    let mut response = chat_with_options(service, dir, system, text, None, web_search).await?;
    let value = read_response(&mut response).await?;
    response_text(&value)
}

pub(crate) async fn chat(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    stream: Option<Thinking>,
) -> Result<reqwest::Response, String> {
    chat_with_options(service, dir, system, text, stream, false).await
}

pub(crate) async fn chat_with_options(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    stream: Option<Thinking>,
    web_search: bool,
) -> Result<reqwest::Response, String> {
    let url = endpoint(&service.endpoint)?;
    let vault = LocalCredentialVault::open(dir.ok_or("无法定位测试版凭据目录")?)?;
    let key = Zeroizing::new(vault.get(&service.account())?.ok_or("请重新填写 API Key")?);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(90))
        .build()
        .map_err(|_| "无法初始化模型服务")?;
    let mut request = serde_json::json!({
        "model":service.model,"messages":[{"role":"system","content":system},{"role":"user","content":text}]
    });
    if web_search && supports_native_web_search(service) {
        request["enable_search"] = true.into();
    }
    if let Some(effort) = stream {
        request["stream"] = true.into();
        request["stream_options"] = serde_json::json!({"include_usage":true});
        if let Some(value) = effort.effort() {
            request["reasoning_effort"] = value.into();
        }
    }
    let response = client
        .post(url)
        .bearer_auth(key.as_str())
        .json(&request)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "模型响应超时"
            } else {
                "连接模型服务失败，请检查服务地址"
            }
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "模型请求失败（HTTP {}）",
            response.status().as_u16()
        ));
    }

    Ok(response)
}

pub(crate) const MAX_REPLY_BYTES: usize = 4 * 1024 * 1024;
pub(crate) async fn read_response(
    response: &mut reqwest::Response,
) -> Result<serde_json::Value, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "模型响应中断")? {
        if bytes.len() + chunk.len() > MAX_REPLY_BYTES {
            return Err("模型返回内容过长".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "服务返回的内容格式不正确".into())
}

pub(crate) fn response_text(value: &serde_json::Value) -> Result<String, String> {
    if value["choices"][0]["finish_reason"]
        .as_str()
        .is_some_and(|reason| reason != "stop")
    {
        return Err("模型未完整输出".into());
    }
    value["choices"][0]["message"]["content"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .ok_or("模型未返回文本".into())
}

pub fn form(s: Studio) -> View {
    let addr = signal(String::new());
    let model = signal(String::new());
    let secret = signal(String::new());
    let error = signal(String::new());
    let t = theme();
    let save = move || -> Result<(), String> {
        let url = endpoint(&addr.get_untracked())?;
        let model = model.get_untracked().trim().to_owned();
        let key = Zeroizing::new(secret.get_untracked());
        if model.is_empty() || key.trim().is_empty() {
            return Err("请填写模型 ID 和 API Key".into());
        }
        let mut service = Service {
            id: uuid::Uuid::new_v4().to_string(),
            endpoint: url.into(),
            model,
        };
        if let Some(existing) = s.prefs.with_untracked(|p| {
            p.services
                .iter()
                .find(|v| v.title() == service.title())
                .cloned()
        }) {
            if existing.endpoint != service.endpoint {
                return Err("同名模型已使用其他服务路径".into());
            }
            service.id = existing.id;
        }
        let mut next = s.prefs.get_untracked();
        let account = service.account();
        if !next.services.contains(&service) {
            next.services.push(service)
        }
        save_credential(s, next, &account, key.trim())?;
        secret.set(String::new());
        s.modal.set(None);
        Ok(())
    };
    view()
        .gap(px(10.))
        .child(line("服务地址 · OpenAI 兼容", 13., t.fg))
        .child(editor(
            "服务地址",
            "https://example.com/v1/",
            34.,
            move || addr.get(),
            move |v| addr.set(v.into()),
        ))
        .child(line("模型 ID", 13., t.fg))
        .child(editor(
            "模型 ID",
            "输入模型 ID",
            34.,
            move || model.get(),
            move |v| model.set(v.into()),
        ))
        .child(line("API Key", 13., t.fg))
        .child(
            editor(
                "API Key",
                "输入 API Key",
                34.,
                move || secret.get(),
                move |v| secret.set(v.into()),
            )
            .masked(true),
        )
        .child(line(
            "同一服务与模型再次保存会更新密钥。助手在提交时发送文本，开启云端实时翻译后会逐句发送字幕。服务商可能收费。",
            12.,
            t.muted,
        ))
        .child(
            text(move || error.get())
                .font_family(FONT)
                .text_size(px(12.))
                .text_color(rgb(RED)),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap(px(8.))
                .child(button("取消", false, move || s.modal.set(None)))
                .child(
                    button("保存", true, move || {
                        if let Err(e) = save() {
                            error.set(e)
                        }
                    })
                    .disabled(move || {
                        addr.with(|v| v.trim().is_empty())
                            || model.with(|v| v.trim().is_empty())
                            || secret.with(|v| v.trim().is_empty())
                    }),
                ),
        )
}

pub fn list(s: Studio) -> View {
    view()
        .gap(px(8.))
        .child(row(
            "大模型服务",
            button("添加服务", true, move || {
                s.modal.set(Some((Page::Models, 0)))
            }),
        ))
        .child(dynamic(move || {
            view().children(
                s.prefs
                    .with(|p| p.services.clone())
                    .into_iter()
                    .map(move |service| {
                        let title = service.title();
                        let confirming = signal(false);
                        let id = service.id.clone();
                        let account = service.account();
                        let remove = move || {
                            if !confirming.get_untracked() {
                                confirming.set(true);
                                return;
                            }
                            let mut next = s.prefs.get_untracked();
                            next.remove_service(&id);
                            if let Err(e) = save_credential(s, next, &account, "") {
                                s.message.set(e)
                            }
                        };
                        row(
                            &title,
                            view()
                                .flex_row()
                                .child(when(
                                    move || confirming.get(),
                                    move || button("取消", false, move || confirming.set(false)),
                                ))
                                .child(
                                    action("移除服务", remove).child(
                                        text(move || {
                                            if confirming.get() {
                                                "确认移除密钥"
                                            } else {
                                                "移除"
                                            }
                                        })
                                        .font_family(FONT)
                                        .text_color(rgb(RED))
                                        .text_size(px(13.)),
                                    ),
                                ),
                        )
                    }),
            )
        }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    const INSTALLED: engine::Models = engine::Models {
        speech: {
            let mut ready = [false; SpeechModel::ALL.len()];
            ready[SpeechModel::FunAsr as usize] = true;
            ready
        },
        polish: [
            engine::Model::Current,
            engine::Model::Missing,
            engine::Model::Missing,
        ],
        punctuation: false,
        text_engine: true,
    };
    #[test]
    fn switching_a_shared_model_does_not_start_uploading_live_captions() {
        let mut p = Preferences::default();
        p.style.translate = true;
        assert!(p.change_models(|p| {
            p.selection.shared_translation = true;
            p.selection
                .routes
                .insert(Task::Translate.usage().into(), "example".into());
        }));
        assert!(!p.style.translate);
    }
    #[test]
    fn execution_cloud_pauses_recording_and_never_falls_back_to_local() {
        let mut p = Preferences::default();
        p.switch_execution(ExecutionMode::Cloud, INSTALLED);
        assert!(
            p.check_source(Page::Transcript, &engine::Source::Live)
                .is_err()
        );
        assert!(
            p.check_source(
                Page::Assistant,
                &engine::Source::Text(Task::Edit, "测试".into())
            )
            .is_err()
        );
    }
    #[test]
    fn execution_mode_restores_old_choices_and_removes_inactive_routes() {
        let mut p:Preferences = serde_json::from_str(r#"{"recognition":{"Dictation":"SenseVoice"},"routes":{"默认大模型":"mock","智能助手":"跟随默认大模型"}}"#).unwrap();
        p.services.push(Service {
            id: "mock".into(),
            model: "test".into(),
            endpoint: "https://example.org".into(),
        });
        p.switch_execution(ExecutionMode::Local, INSTALLED);
        assert_eq!(p.speech_model(Recognition::Dictation), SpeechModel::FunAsr);
        assert_eq!(p.selection.local_polish, Polish::Light);
        assert!(!p.uses_service(Task::Ask));
        assert!(p.default_service().is_none());
        p.selection
            .recognition
            .insert(Recognition::Dictation, SpeechModel::FunAsr);
        p.switch_execution(ExecutionMode::Cloud, INSTALLED);
        assert_eq!(p.service(Task::Translate), p.services.first());
        let mut p: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        p.switch_execution(ExecutionMode::Custom, INSTALLED);
        assert_eq!(
            p.speech_model(Recognition::Dictation),
            SpeechModel::SenseVoice
        );
        assert_eq!(p.service(Task::Ask), p.services.first());
        assert!(!p.uses_service(Task::Translate));
        p.switch_execution(ExecutionMode::Local, INSTALLED);
        assert_eq!(p.speech_model(Recognition::Dictation), SpeechModel::FunAsr);
        p.remove_service("mock");
        assert!(p.saved_choices.values().all(|v| v.routes.is_empty()));
        p.switch_execution(ExecutionMode::Cloud, INSTALLED);
        assert!(p.uses_service(Task::Translate));
        assert!(p.service(Task::Translate).is_none());
    }
    #[test]
    #[cfg(windows)]
    fn answer_voice_binds_only_to_explicit_official_services() {
        use engine::cloud::wire::VoiceProvider;
        let mut p = Preferences::default();
        p.selection
            .routes
            .insert(Task::Ask.usage().into(), "test".into());
        p.services.push(Service {
            id: "test".into(),
            model: "fixture".into(),
            endpoint: "https://api.deepseek.com.example.org/v1/chat/completions".into(),
        });
        assert!(p.voice().is_none());
        p.services[0].endpoint = "https://api.deepseek.com/v1/chat/completions".into();
        assert_eq!(
            p.voice(),
            Some((VoiceProvider::DeepSeek, p.services[0].account()))
        );
        assert!(!p.auto_speak());
        p.services[0].endpoint = "https://ark.cn-beijing.volces.com/api/v3/chat/completions".into();
        assert!(p.voice().is_none());
        p.asr_keys.insert("volcengine".into());
        assert_eq!(
            p.voice(),
            Some((
                VoiceProvider::Volcengine,
                engine::cloud::account("volcengine")
            ))
        );
        p.assistant.auto_speak = Some("test".into());
        assert!(p.auto_speak());
        p.execution = ExecutionMode::Local;
        assert!(!p.auto_speak());
    }
    #[test]
    fn service_targets_require_transport_security_and_keep_credentials_separate() {
        assert_eq!(
            endpoint("https://example.com/v1/").unwrap().as_str(),
            "https://example.com/v1/chat/completions"
        );
        for bad in [
            "http://example.com",
            "https://example.com/?key=x",
            "https://user@example.com",
        ] {
            assert!(endpoint(bad).is_err())
        }
        let mut service = Service {
            id: "a".into(),
            endpoint: "https://example.com".into(),
            model: "demo".into(),
        };
        let first = service.account();
        service.endpoint = "https://example.org".into();
        assert_ne!(first, service.account());
    }

    #[test]
    fn default_service_only_applies_to_explicit_followers() {
        let mut p = Preferences::default();
        p.services.push(Service {
            id: "mock".into(),
            model: "test".into(),
            endpoint: "https://example.org".into(),
        });
        p.selection
            .routes
            .insert(DEFAULT_MODEL.into(), "mock".into());
        p.selection
            .routes
            .insert(Task::Ask.usage().into(), FOLLOW.into());
        assert!(p.service(Task::Polish).is_none());
        assert_eq!(p.service(Task::Ask), p.services.first());
        p.selection.routes.remove(DEFAULT_MODEL);
        assert!(p.service(Task::Ask).is_none());
    }

    #[test]
    fn incomplete_online_response_cannot_be_delivered() {
        let reply = serde_json::json!({"choices":[{"finish_reason":"length","message":{"content":"部分文本"}}]});
        assert!(response_text(&reply).is_err());
    }
    #[test]
    fn dictation_upload_requires_a_separate_choice_and_pauses_on_switch() {
        let mut p = Preferences {
            polish: true,
            ..Default::default()
        };
        for id in ["one", "two"] {
            p.services.push(Service {
                id: id.into(),
                endpoint: "https://example.org".into(),
                model: id.into(),
            });
        }
        p.selection
            .routes
            .insert(DEFAULT_MODEL.into(), "one".into());
        p.selection
            .routes
            .insert(Task::Polish.usage().into(), FOLLOW.into());
        assert!(p.dictation_service().is_none());
        p.change_models(|p| {
            p.selection
                .routes
                .insert(DICTATION_POLISH.into(), FOLLOW.into());
        });
        assert!(!p.polish);
        p.polish = true;
        p.polish_consent = p.dictation_service().cloned();
        p.change_models(|p| {
            p.selection
                .routes
                .insert(DEFAULT_MODEL.into(), "two".into());
        });
        assert!(!p.polish);
        assert!(p.polish_consent.is_none());
        assert_eq!(p.dictation_service().unwrap().id, "two");
        p.execution = ExecutionMode::Local;
        assert!(p.dictation_service().is_none());
    }

    pub(crate) fn mock_service() -> (std::net::TcpListener, Service, PathBuf) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let service = Service {
            id: "mock".into(),
            endpoint: format!("http://{}/v1", listener.local_addr().unwrap()),
            model: "sample".into(),
        };
        let dir = std::env::temp_dir().join(format!("sayit-mock-{}", uuid::Uuid::new_v4()));
        LocalCredentialVault::open(dir.clone())
            .unwrap()
            .write_verified(&service.account(), "sample")
            .unwrap();
        (listener, service, dir)
    }

    #[test]
    fn cancelling_optimization_stops_before_next_chunk() {
        check_cancel(Task::Optimize, "已取消字幕优化");
    }

    #[test]
    fn cancelling_translation_stops_before_the_next_line() {
        check_cancel(Task::Translate, "已取消翻译");
    }

    fn check_cancel(task: Task, expected: &str) {
        use std::io::{BufRead, BufReader, Write};
        let (listener, service, dir) = mock_service();
        let mut settings = Preferences::default();
        settings.selection.shared_translation = task == Task::Translate;
        settings
            .selection
            .routes
            .insert(task.usage().into(), service.id.clone());
        settings.services.push(service);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let job = engine::Job {
            corrections: Vec::new(),
            page: Page::Captions,
            source: engine::Source::Text(
                task,
                if task == Task::Translate {
                    "示例一\n示例二".into()
                } else {
                    "演示字幕。".repeat(500)
                },
            ),
            settings,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: Some(dir.clone()),
            stop: Default::default(),
            cancel: Default::default(),
            tx,
        };
        let cancel = job.cancel.clone();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            while reader.read_line(&mut headers).unwrap() > 0 && !headers.ends_with("\r\n\r\n") {}
            assert!(headers.starts_with("POST /v1/chat/completions "));
            cancel.store(true, std::sync::atomic::Ordering::Release);
            let body = r#"{"choices":[{"message":{"content":"演示"}}]}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            listener
        });
        let result = job.run();
        let listener = worker.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap_err(), expected);
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    #[test]
    fn manual_polish_uses_the_chosen_service_then_applies_local_rules() {
        use std::io::{BufRead, BufReader, Write};
        let (listener, service, dir) = mock_service();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("POST /v1/chat/completions "));
            let mut authorized = false;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                    break;
                }
                authorized |= line
                    .trim()
                    .eq_ignore_ascii_case("authorization: Bearer sample")
            }
            assert!(authorized);
            let body = r#"{"choices":[{"message":{"content":"示列"}}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let mut settings = Preferences {
            rules: true,
            substitutions: "示列 → 示例".into(),
            ..Default::default()
        };
        settings
            .selection
            .routes
            .insert(Task::Polish.usage().into(), service.id.clone());
        settings.services.push(service);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let job = engine::Job {
            corrections: Vec::new(),
            page: Page::Assistant,
            source: engine::Source::Text(Task::Polish, "测试输入".into()),
            settings,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: Some(dir.clone()),
            stop: Default::default(),
            cancel: Default::default(),
            tx,
        };
        let result = job.run();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap(), "示例");
        worker.join().unwrap();
    }
}
