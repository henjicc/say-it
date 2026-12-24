use super::*;
use crate::application::{ExecutionMode, Service};
use crate::cancellation::CancellationFlag;
use crate::services;
use std::time::Instant;

pub const SCENES: [(&str, &str); 6] = [
    ("assistant", "向 AI 提需求"),
    ("code", "写代码"),
    ("chat", "聊天"),
    ("writing", "写作"),
    ("search", "搜索框"),
    ("general", "通用"),
];
pub const STANDARD: &str = "请用中文写一段 300 字左右的文字，介绍语音输入相比键盘打字的优势。";

pub struct Request {
    pub services: Vec<String>,
    pub text: String,
    pub rounds: usize,
    pub thinking: Option<services::Thinking>,
    pub scene: Option<&'static str>,
    pub local: bool,
    pub trained: bool,
}
impl Request {
    pub fn validate(&self, p: &Preferences) -> Result<(), &'static str> {
        if self.services.is_empty() && !self.local {
            return Err("请先选择模型");
        }
        if self.local && p.execution == ExecutionMode::Cloud {
            return Err("纯云端模式已暂停本地处理");
        }
        if self.text.trim().is_empty() {
            return Err("请先输入测试文本或完成一次语音输入");
        }
        if self.local && self.rounds != 1 || !matches!(self.rounds, 1 | 3 | 5) {
            return Err("请选择测速轮数");
        }
        Ok(())
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Measurement {
    pub first: Option<u64>,
    pub visible: Option<u64>,
    pub first_reasoning: Option<u64>,
    pub total: Option<u64>,
    pub tokens: Option<f64>,
    pub prompt_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub reasoning_chars: usize,
    pub runtime_start_ms: Option<u64>,
    pub http_ms: Option<u64>,
    pub estimated: bool,
    pub rate: Option<f64>,
    pub output: String,
    pub error: Option<String>,
    pub finished: bool,
}
impl Measurement {
    fn failed(error: String) -> Self {
        Self {
            error: Some(error),
            finished: true,
            ..Default::default()
        }
    }
    fn count(&mut self, tokens: Option<f64>, total: u64) {
        if let Some(actual) = tokens.filter(|&n| n > 0.) {
            self.tokens = Some(actual);
            self.estimated = false;
        }
        self.total = Some(total);
        self.rate = self
            .first
            .and_then(|ms| total.checked_sub(ms))
            .filter(|&dt| dt >= 200)
            .and_then(|dt| self.tokens.map(|n| n * 1000. / dt as f64));
    }
    fn content(&mut self, delta: &Value, ms: Option<u64>, notes: &mut String) {
        let reasoning = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
            .unwrap_or_default();
        let text = delta["content"].as_str().unwrap_or_default();
        if reasoning.is_empty() && text.is_empty() {
            return;
        }
        notes.push_str(reasoning);
        self.reasoning_chars += reasoning.chars().count();
        self.output.push_str(text);
        self.estimated = true;
        let added: f64 = reasoning
            .chars()
            .chain(text.chars())
            .map(|c| match c {
                '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' => 1. / 1.6,
                _ => 0.25,
            })
            .sum();
        *self.tokens.get_or_insert(0.) += added;
        if let Some(at) = ms {
            self.first.get_or_insert(at);
            if !reasoning.is_empty() {
                self.first_reasoning.get_or_insert(at);
            }
            if !text.is_empty() {
                self.visible.get_or_insert(at);
            }
            self.count(None, at);
        }
    }
}

#[derive(Default)]
struct Stream {
    sample: Measurement,
    usage: Option<f64>,
    finished: bool,
    pending: Vec<u8>,
    notes: String,
}
impl Stream {
    fn push(&mut self, bytes: &[u8], ms: u64) -> Result<(), String> {
        // HTTP 块可以在 UTF-8 字符内部截断，收齐一行再解码。
        for span in bytes.split_inclusive(|&b| b == b'\n') {
            self.pending.extend_from_slice(span);
            if !span.ends_with(b"\n") {
                break;
            }
            let row = std::mem::take(&mut self.pending);
            let line = std::str::from_utf8(&row).map_err(|_| "模型响应编码错误")?;
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                self.finished = true;
                continue;
            }
            let event: Value = serde_json::from_str(data).map_err(|_| "模型返回的流格式不正确")?;
            if event.get("error").is_some_and(|e| !e.is_null()) {
                return Err("模型服务中断了请求".into());
            }
            if let Some(kind) = event["type"].as_str() {
                match kind {
                    "message_start" => {
                        if let Some(pt) = event["message"]["usage"]["input_tokens"].as_u64() {
                            self.sample.prompt_tokens = Some(pt);
                        }
                    }
                    "content_block_delta" => {
                        let delta = &event["delta"];
                        if let Some(text) = delta["text"].as_str()
                            && !text.is_empty()
                        {
                            let mapped = serde_json::json!({ "content": text });
                            self.sample.content(&mapped, Some(ms), &mut self.notes);
                        } else if let Some(thought) = delta["thinking"].as_str()
                            && !thought.is_empty()
                        {
                            let mapped = serde_json::json!({ "reasoning": thought });
                            self.sample.content(&mapped, Some(ms), &mut self.notes);
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) = event["delta"]["stop_reason"].as_str()
                            && !matches!(reason, "end_turn" | "stop_sequence" | "max_tokens")
                        {
                            return Err("模型未完整输出".into());
                        }
                        if let Some(tokens) = event["usage"]["output_tokens"].as_f64() {
                            self.usage = Some(tokens);
                            self.sample.output_tokens = Some(tokens as u64);
                        }
                        if let Some(rt) = event["usage"]["output_tokens_details"]["thinking_tokens"]
                            .as_u64()
                            .or_else(|| {
                                event["usage"]["output_tokens_details"]["reasoning_tokens"].as_u64()
                            })
                            .or_else(|| event["usage"]["reasoning_tokens"].as_u64())
                        {
                            self.sample.reasoning_tokens = Some(rt);
                        }
                    }
                    "message_stop" => {
                        self.finished = true;
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(candidates) = event.get("candidates").and_then(|c| c.as_array()) {
                if let Some(cand) = candidates.first() {
                    if let Some(parts) = cand["content"]["parts"].as_array() {
                        for part in parts {
                            if let Some(txt) = part["text"].as_str()
                                && !txt.is_empty()
                            {
                                let mapped = if part["thought"].as_bool().unwrap_or(false) {
                                    serde_json::json!({ "reasoning": txt })
                                } else {
                                    serde_json::json!({ "content": txt })
                                };
                                self.sample.content(&mapped, Some(ms), &mut self.notes);
                            }
                        }
                    }
                    if let Some(reason) = cand["finishReason"].as_str() {
                        if !matches!(reason, "STOP" | "MAX_TOKENS") {
                            return Err("模型未完整输出".into());
                        }
                        self.finished = true;
                    }
                }
                if let Some(pt) = event["usageMetadata"]["promptTokenCount"].as_u64() {
                    self.sample.prompt_tokens = Some(pt);
                }
                if let Some(tokens) = event["usageMetadata"]["candidatesTokenCount"].as_f64() {
                    self.usage = Some(tokens);
                    self.sample.output_tokens = Some(tokens as u64);
                }
                if let Some(rt) = event["usageMetadata"]["thoughtsTokenCount"].as_u64() {
                    self.sample.reasoning_tokens = Some(rt);
                }
                continue;
            }
            let choice = &event["choices"][0];
            self.sample
                .content(&choice["delta"], Some(ms), &mut self.notes);
            if let Some(reason) = choice["finish_reason"].as_str() {
                if !matches!(reason, "stop" | "length") {
                    return Err("模型未完整输出".into());
                }
                self.finished = true;
            }
            if let Some(pt) = event["usage"]["prompt_tokens"].as_u64() {
                self.sample.prompt_tokens = Some(pt);
            }
            if let Some(tokens) = event["usage"]["completion_tokens"].as_f64() {
                self.usage = Some(tokens);
                self.sample.output_tokens = Some(tokens as u64);
            }
            if let Some(rt) = event["usage"]["completion_tokens_details"]["reasoning_tokens"]
                .as_u64()
                .or_else(|| event["usage"]["reasoning_tokens"].as_u64())
                .or_else(|| event["usage"]["reasoningTokens"].as_u64())
            {
                self.sample.reasoning_tokens = Some(rt);
            }
        }
        Ok(())
    }
    fn finish(mut self, ms: u64) -> Result<Measurement, String> {
        if !self.pending.is_empty() {
            self.push(b"\n", ms)?;
        }
        if !self.finished {
            return Err("模型响应中断".into());
        }
        if self.sample.output.trim().is_empty() {
            return Err("模型未返回文本".into());
        }
        self.sample
            .count(self.usage, self.sample.total.unwrap_or(ms));
        self.sample.finished = true;
        Ok(self.sample)
    }
}

pub(crate) async fn cloud(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    thinking: Option<services::Thinking>,
    progress: impl FnMut(Measurement, &str, &str),
) -> Result<Measurement, String> {
    cloud_with_options(service, dir, system, text, &[], thinking, false, None, progress).await
}

pub(crate) async fn cloud_with_options(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    images: &[String],
    thinking: Option<services::Thinking>,
    web_search: bool,
    workspace_id: Option<&str>,
    mut progress: impl FnMut(Measurement, &str, &str),
) -> Result<Measurement, String> {
    let start = Instant::now();
    let elapsed = || start.elapsed().as_millis() as u64;
    let mut response = services::chat_with_full_options(
        service,
        dir,
        system,
        text,
        images,
        true,
        thinking,
        web_search,
        workspace_id,
    )
    .await?;
    if response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("application/json"))
    {
        let value = services::read_response(&mut response).await?;
        let text_out = services::response_text(&value)?;
        let mut sample = Measurement::default();
        let mut notes = String::new();
        if value.get("content").and_then(Value::as_array).is_some() {
            sample.output = text_out;
        } else {
            sample.content(&value["choices"][0]["message"], None, &mut notes);
        }
        if !notes.is_empty() {
            progress(Measurement::default(), "", &notes);
        }
        let tokens = value["usage"]["completion_tokens"]
            .as_f64()
            .or_else(|| value["usage"]["output_tokens"].as_f64());
        sample.count(tokens, elapsed());
        sample.finished = true;
        return Ok(sample);
    }
    let mut stream = Stream::default();
    let mut size = 0;
    let mut last = 0;
    let mut shown = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| "模型响应中断")? {
        size += chunk.len();
        if size > services::MAX_REPLY_BYTES {
            return Err("模型返回内容过长".into());
        }
        let ms = elapsed();
        stream.push(&chunk, ms)?;
        if ms - last >= 250
            || ((shown < stream.sample.output.len() || !stream.notes.is_empty())
                && (last == 0 || ms - last >= 48))
        {
            last = ms;
            let output = std::mem::take(&mut stream.sample.output);
            progress(stream.sample.clone(), &output[shown..], &stream.notes);
            stream.notes.clear();
            shown = output.len();
            stream.sample.output = output;
        }
    }
    if !stream.pending.is_empty() {
        stream.push(b"\n", elapsed())?
    }
    if !stream.notes.is_empty() {
        progress(Measurement::default(), "", &stream.notes);
    }
    stream.finish(elapsed())
}

pub(crate) fn benchmarkable_services(p: &Preferences) -> Vec<Service> {
    p.services
        .iter()
        .filter(|svc| {
            let Some(pid) = svc.provider_id.as_deref() else {
                return true;
            };
            !p.remote_missing_models
                .get(pid)
                .is_some_and(|missing| missing.iter().any(|m| m == &svc.model))
        })
        .cloned()
        .collect()
}

#[cfg(debug_assertions)]
const FT_LOCAL_PORT: u16 = 5157;
#[cfg(debug_assertions)]
const FT_MODEL_FILE: &str = "ft-0.8b-Q8_0.gguf";
#[cfg(debug_assertions)]
const FT_SYSTEM_PROMPT: &str =
    "你是听写整理引擎：把语音识别的口述原文整理成用户真正想输出的文本，只输出整理结果。";
#[cfg(debug_assertions)]
static FT_SERVER_CHILD: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);

#[cfg(debug_assertions)]
fn ft_local_paths() -> Option<(PathBuf, PathBuf)> {
    if cfg!(test) {
        return None;
    }
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent()?.join(".local-data");
    let model = root.join("smart-text-ft").join("gguf").join(FT_MODEL_FILE);
    #[cfg(windows)]
    let server = root
        .join("llama.cpp")
        .join("bin-vulkan")
        .join("llama-server.exe");
    #[cfg(not(windows))]
    let server = root.join("llama.cpp").join("bin").join("llama-server");
    if model.exists() && server.exists() {
        Some((model, server))
    } else {
        None
    }
}

#[cfg(not(debug_assertions))]
fn ft_local_paths() -> Option<(PathBuf, PathBuf)> {
    None
}

pub(crate) fn ft_local_available() -> bool {
    ft_local_paths().is_some()
}

pub(crate) fn shutdown_ft_local_server() {
    #[cfg(debug_assertions)]
    if let Ok(mut guard) = FT_SERVER_CHILD.lock()
        && let Some(mut child) = guard.take()
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(debug_assertions)]
async fn ensure_ft_local_server(
    client: &reqwest::Client,
    model: &std::path::Path,
    server: &std::path::Path,
    cancel: &Arc<CancellationFlag>,
) -> Result<Option<u64>, String> {
    let health_url = format!("http://127.0.0.1:{FT_LOCAL_PORT}/health");
    if client
        .get(&health_url)
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
        .ok()
        .is_some_and(|r| r.status().is_success())
    {
        return Ok(None);
    }
    let started = Instant::now();
    {
        let mut guard = FT_SERVER_CHILD
            .lock()
            .map_err(|_| "本地微调模型进程锁失败".to_owned())?;
        let still_running = guard
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if !still_running {
            let mut cmd = std::process::Command::new(server);
            cmd.arg("-m")
                .arg(model)
                .args([
                    "--port",
                    &FT_LOCAL_PORT.to_string(),
                    "-c",
                    "8192",
                    "-ngl",
                    "99",
                    "--no-webui",
                    "--reasoning-budget",
                    "0",
                ])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            *guard = Some(
                cmd.spawn()
                    .map_err(|e| format!("启动 llama-server 失败：{e}"))?,
            );
        }
    }
    let timeout = std::time::Duration::from_secs(60);
    while started.elapsed() < timeout {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消测试".into());
        }
        if client
            .get(&health_url)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .ok()
            .is_some_and(|r| r.status().is_success())
        {
            return Ok(Some(started.elapsed().as_millis() as u64));
        }
        let exited = FT_SERVER_CHILD
            .lock()
            .ok()
            .and_then(|mut g| g.as_mut().map(|c| !matches!(c.try_wait(), Ok(None))))
            .unwrap_or(true);
        if exited {
            return Err("llama-server 启动后退出了，可在终端手动运行它查看原因".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    shutdown_ft_local_server();
    Err("等待本地模型加载超时".into())
}

#[cfg(debug_assertions)]
async fn measure_ft_local(
    client: &reqwest::Client,
    request: &Request,
    system: &str,
    cancel: &Arc<CancellationFlag>,
    mut on_progress: impl FnMut(Measurement),
) -> Result<Measurement, String> {
    let (sys_prompt, user_prompt) = if request.trained {
        let scene = request.scene.unwrap_or("general");
        (
            FT_SYSTEM_PROMPT.to_owned(),
            format!("<scene>{scene}</scene>\n<text>{}</text>", request.text),
        )
    } else {
        (system.to_owned(), request.text.clone())
    };
    let body = serde_json::json!({
        "messages": [
            {"role": "system", "content": sys_prompt},
            {"role": "user", "content": user_prompt},
        ],
        "temperature": 0,
        "max_tokens": request.text.chars().count() * 2 + 64,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    let started = Instant::now();
    let mut response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("已取消测试".into()),
        res = client
            .post(format!("http://127.0.0.1:{FT_LOCAL_PORT}/v1/chat/completions"))
            .json(&body)
            .send() => res.map_err(|e| format!("本地微调模型请求失败：{e}"))?,
    };
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(format!("HTTP {status}：{text}"));
    }
    let mut stream = Stream::default();
    let mut last_push = 0u64;
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("已取消测试".into()),
            c = response.chunk() => c.map_err(|_| "模型响应中断".to_owned())?,
        };
        let Some(chunk) = chunk else { break };
        let now = started.elapsed().as_millis() as u64;
        stream.push(&chunk, now)?;
        if now.saturating_sub(last_push) >= 60 {
            last_push = now;
            on_progress(stream.sample.clone());
        }
    }
    stream.finish(started.elapsed().as_millis() as u64)
}

pub(crate) async fn measure_service<F>(
    prefs: &Preferences,
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    thinking: Option<services::Thinking>,
    cancel: &Arc<CancellationFlag>,
    on_progress: F,
) -> Result<Measurement, String>
where
    F: FnMut(Measurement) + Send + 'static,
{
    measure_service_with_mode(
        prefs,
        service,
        dir,
        system,
        text,
        thinking,
        false,
        cancel,
        on_progress,
    )
    .await
}

pub(crate) async fn measure_service_non_stream(
    prefs: &Preferences,
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    thinking: Option<services::Thinking>,
    cancel: &Arc<CancellationFlag>,
) -> Result<Measurement, String> {
    measure_service_with_mode(prefs, service, dir, system, text, thinking, true, cancel, |_| {})
        .await
}

async fn measure_service_with_mode<F>(
    prefs: &Preferences,
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    thinking: Option<services::Thinking>,
    non_stream: bool,
    cancel: &Arc<CancellationFlag>,
    mut on_progress: F,
) -> Result<Measurement, String>
where
    F: FnMut(Measurement) + Send + 'static,
{
    if cancel.load(Ordering::Acquire) {
        return Err("已取消测试".into());
    }
    if service.endpoint.starts_with("plugin:") {
        let effort = services::Thinking::sdk_effort_opt(thinking, service.thinking.as_deref());
        let mut req = services::plugin_llm_wire_request(
            prefs,
            service,
            dir,
            system.to_owned(),
            text.to_owned(),
            Vec::new(),
            effort,
            false,
            cancel,
        )?;
        req.non_stream = non_stream;
        let cancel_run = cancel.clone();
        return tokio::task::spawn_blocking(move || {
            let start = Instant::now();
            let mut sample = Measurement::default();
            let mut notes = String::new();
            let res = cloud::plugin_llm_stream(req, &cancel_run, |ev| {
                if let cloud::AskEvent::Delta { text, reasoning } = ev {
                    let ms = start.elapsed().as_millis() as u64;
                    let delta = serde_json::json!({
                        "content": text,
                        "reasoning": reasoning,
                    });
                    sample.content(&delta, Some(ms), &mut notes);
                    on_progress(sample.clone());
                }
            })?;
            let total_ms = start.elapsed().as_millis() as u64;
            if sample.output.is_empty() && !res.output.is_empty() {
                let delta = serde_json::json!({ "content": res.output });
                sample.content(&delta, Some(total_ms), &mut notes);
            }
            if sample.reasoning_chars == 0 && !res.reasoning.is_empty() {
                sample.reasoning_chars = res.reasoning.chars().count();
            }
            if sample.output.trim().is_empty() {
                return Err("模型未返回文本".into());
            }
            sample.prompt_tokens = res.prompt_tokens;
            sample.output_tokens = res.output_tokens;
            sample.reasoning_tokens = res.reasoning_tokens;
            sample.runtime_start_ms = res.runtime_start_ms;
            sample.http_ms = res.http_ms;
            sample.count(
                res.output_tokens.map(|n| n as f64),
                sample.total.unwrap_or(total_ms),
            );
            sample.finished = true;
            Ok(sample)
        })
        .await
        .map_err(|_| "模型测速线程异常退出".to_owned())?;
    }
    if service.endpoint.starts_with("acp:") {
        let effort = services::Thinking::sdk_effort_opt(thinking, service.thinking.as_deref());
        let profile = services::acp_wire_profile(prefs, service)?;
        let req = cloud::wire::AcpPromptRequest {
            request_id: uuid::Uuid::new_v4().to_string(),
            profile,
            system_prompt: system.to_owned(),
            user_prompt: text.to_owned(),
            images: Vec::new(),
            history_prefix: String::new(),
            model: service.model.clone(),
            reasoning_effort: effort,
            permission_mode: "noTools".into(),
            allow_web: false,
            workspace_dir: None,
            resume_session_id: None,
            resume_cwd: None,
            resume_permission_mode: None,
            resume_allow_web: None,
            reuse_session_key: None,
        };
        let cancel_run = cancel.clone();
        return tokio::task::spawn_blocking(move || {
            if cancel_run.load(Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            let mut start = Instant::now();
            let mut sample = Measurement::default();
            let mut notes = String::new();
            let res = cloud::acp_prompt_stream(req, &cancel_run, None, |ev| match ev {
                cloud::AskEvent::Started => {
                    start = Instant::now();
                }
                cloud::AskEvent::Delta { text, reasoning } => {
                    let ms = start.elapsed().as_millis() as u64;
                    let delta = serde_json::json!({
                        "content": text,
                        "reasoning": reasoning,
                    });
                    sample.content(&delta, Some(ms), &mut notes);
                    on_progress(sample.clone());
                }
                _ => {}
            })?;
            let total_ms = start.elapsed().as_millis() as u64;
            if sample.output.is_empty() && !res.output.is_empty() {
                let delta = serde_json::json!({ "content": res.output });
                sample.content(&delta, Some(total_ms), &mut notes);
            }
            if sample.output.trim().is_empty() {
                return Err("模型未返回文本".into());
            }
            sample.prompt_tokens = res.prompt_tokens;
            sample.output_tokens = res.output_tokens;
            sample.reasoning_tokens = res.reasoning_tokens;
            sample.count(
                res.output_tokens.map(|n| n as f64),
                sample.total.unwrap_or(total_ms),
            );
            sample.finished = true;
            Ok(sample)
        })
        .await
        .map_err(|_| "模型测速线程异常退出".to_owned())?;
    }
    let adapter = services::service_adapter(service);
    if services::supports_sdk_llm(service) || adapter == "custom" {
        let effort = services::Thinking::sdk_effort_opt(thinking, service.thinking.as_deref());
        let account = service.account();
        let key = services::credential(dir, &account)?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "请先在模型与服务中填写 API Key".to_owned())?;
        let req = cloud::wire::SdkLlmRequest {
            sdk_llm: true,
            adapter: adapter.to_owned(),
            model: service.model.clone(),
            key,
            endpoint: (adapter == "custom").then(|| service.endpoint.clone()),
            workspace_id: services::bailian_workspace(prefs).map(str::to_owned),
            system: system.to_owned(),
            user: text.to_owned(),
            images: Vec::new(),
            reasoning: effort,
            web_search: false,
            non_stream,
        };
        let cancel_run = cancel.clone();
        return tokio::task::spawn_blocking(move || {
            if cancel_run.load(Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            let start = Instant::now();
            let mut sample = Measurement::default();
            let mut notes = String::new();
            let res = cloud::sdk_llm_stream(req, &cancel_run, |ev| {
                if let cloud::AskEvent::Delta { text, reasoning } = ev {
                    let ms = start.elapsed().as_millis() as u64;
                    let delta = serde_json::json!({
                        "content": text,
                        "reasoning": reasoning,
                    });
                    sample.content(&delta, Some(ms), &mut notes);
                    on_progress(sample.clone());
                }
            })?;
            let total_ms = start.elapsed().as_millis() as u64;
            if sample.output.is_empty() && !res.output.is_empty() {
                let delta = serde_json::json!({ "content": res.output });
                sample.content(&delta, Some(total_ms), &mut notes);
            }
            if sample.reasoning_chars == 0 && !res.reasoning.is_empty() {
                sample.reasoning_chars = res.reasoning.chars().count();
            }
            if sample.output.trim().is_empty() {
                return Err("模型未返回文本".into());
            }
            sample.prompt_tokens = res.prompt_tokens;
            sample.output_tokens = res.output_tokens;
            sample.reasoning_tokens = res.reasoning_tokens;
            sample.runtime_start_ms = res.runtime_start_ms;
            sample.http_ms = res.http_ms;
            sample.count(
                res.output_tokens.map(|n| n as f64),
                sample.total.unwrap_or(total_ms),
            );
            sample.finished = true;
            Ok(sample)
        })
        .await
        .map_err(|_| "模型测速线程异常退出".to_owned())?;
    }
    let ws = services::bailian_workspace(prefs).map(str::to_owned);
    if non_stream {
        let start = Instant::now();
        return tokio::select! {
            biased;
            _ = cancel.cancelled() => Err("已取消测试".into()),
            result = services::complete_with_workspace(service, dir, system, text, ws.as_deref()) => {
                let out = result?;
                let total_ms = start.elapsed().as_millis() as u64;
                let mut m = Measurement::default();
                m.output = out;
                m.total = Some(total_ms);
                m.runtime_start_ms = Some(0);
                m.http_ms = Some(total_ms);
                m.finished = true;
                Ok(m)
            }
        };
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("已取消测试".into()),
        result = cloud_with_options(
            service,
            dir,
            system,
            text,
            &[],
            thinking,
            false,
            ws.as_deref(),
            |v, _, _| on_progress(v),
        ) => result.map(|mut m| {
            m.runtime_start_ms = Some(0);
            if m.http_ms.is_none() {
                m.http_ms = m.total;
            }
            m
        }),
    }
}

pub(crate) async fn measure_local_polish(
    prefs: &Preferences,
    system: &str,
    text: &str,
    cancel: &Arc<CancellationFlag>,
) -> Result<Measurement, String> {
    measure_local_polish_model(prefs, None, system, text, cancel).await
}

pub(crate) async fn measure_local_polish_model(
    prefs: &Preferences,
    model_id: Option<&str>,
    system: &str,
    text: &str,
    cancel: &Arc<CancellationFlag>,
) -> Result<Measurement, String> {
    let file = if let Some(id) = model_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(polish) = crate::application::Polish::from_key(id) {
            llm_model(prefs, polish)?.0
        } else if let Some(extra) = crate::packs::find_installed_extra_pack(id) {
            if extra.kind() != crate::packs::ExtraPackKind::Polish {
                return Err(format!("本地模型 {id} 不是润色模型"));
            }
            extra.ensure_enabled(prefs)?;
            extra.model_file()?
        } else {
            return Err(format!("未找到已安装的本地润色模型：{id}"));
        }
    } else {
        llm_model_for_task(prefs, None)?.0
    };
    let mut client = LocalModel::open(file, cancel).await?;
    let req = Request {
        services: Vec::new(),
        text: text.to_owned(),
        rounds: 1,
        thinking: Some(services::Thinking::Off),
        scene: None,
        local: true,
        trained: false,
    };
    local(&mut client, &req, system).await
}

impl Job {
    pub(super) fn benchmark(&self, request: &Request) -> Result<String, String> {
        let services = request
            .services
            .iter()
            .map(|id| {
                self.settings
                    .services
                    .iter()
                    .find(|s| s.id == *id)
                    .cloned()
                    .ok_or("模型服务已移除")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let system = if request.scene.is_some() {
            services::polish_prompt(&self.settings)
        } else {
            "你是写作助手。直接输出正文，不要解释。".into()
        };
        let runtime = local_runtime()?;
        runtime.block_on(async {
            let ft_paths = if request.local { ft_local_paths() } else { None };
            #[cfg(debug_assertions)]
            let ft_client = if let Some((ref model_path, ref server_path)) = ft_paths {
                self.send(Event::Status("载入本地微调模型"))?;
                let cli = reqwest::Client::builder()
                    .no_proxy()
                    .timeout(std::time::Duration::from_secs(120))
                    .build()
                    .map_err(|e| e.to_string())?;
                match ensure_ft_local_server(&cli, model_path, server_path, &self.cancel).await {
                    Ok(load_ms) => {
                        if let Some(ms) = load_ms {
                            let _ = self.send(Event::LocalPreloaded(ms));
                        }
                        Some(cli)
                    }
                    Err(e) => {
                        self.send(Event::Measured(0, 0, Measurement::failed(e)))?;
                        None
                    }
                }
            } else {
                None
            };
            #[cfg(not(debug_assertions))]
            let ft_client: Option<reqwest::Client> = None;
            let client = if request.local && ft_paths.is_none() {
                self.send(Event::Status("载入本地模型"))?;
                let load_started = Instant::now();
                let loaded = match llm_model_for_task(&self.settings, None) {
                    Ok((file, _)) => LocalModel::open(file, &self.cancel).await,
                    Err(e) => Err(e),
                };
                match loaded {
                    Ok(client) => {
                        let _ = self.send(Event::LocalPreloaded(
                            load_started.elapsed().as_millis() as u64,
                        ));
                        Some(client)
                    }
                    Err(e) => {
                        self.send(Event::Measured(0, 0, Measurement::failed(e)))?;
                        None
                    }
                }
            } else {
                None
            };
            if self.cancel.load(Ordering::Acquire) {
                return Err("已取消测试".into());
            }
            self.send(Event::Status("正在测试模型"))?;
            let mut tasks = tokio::task::JoinSet::new();
            let text: Arc<str> = request.text.as_str().into();
            let settings_snapshot = self.settings.clone();
            for (index, service) in services.into_iter().enumerate() {
                let row = index + usize::from(request.local);
                let tx = self.tx.clone();
                let dir = self.credentials.clone();
                let cancel = self.cancel.clone();
                let rounds = request.rounds;
                let thinking = request.thinking;
                let (system, text) = (system.clone(), text.clone());
                let prefs = settings_snapshot.clone();
                tasks.spawn(async move {
                    let mut ok = false;
                    for round in 0..rounds {
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        let tx_progress = tx.clone();
                        let result = measure_service(
                            &prefs,
                            &service,
                            dir.clone(),
                            &system,
                            &text,
                            thinking,
                            &cancel,
                            move |v| {
                                let _ = tx_progress.send(Event::Measured(row, round, v));
                            },
                        )
                        .await;
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        ok |= result.is_ok();
                        let mut sample = result.unwrap_or_else(Measurement::failed);
                        if rounds > 1 {
                            sample.output.clear();
                        }
                        if tx.send(Event::Measured(row, round, sample)).is_err() {
                            break;
                        }
                    }
                    ok
                });
            }
            let mut succeeded = false;
            #[cfg(debug_assertions)]
            if let Some(cli) = ft_client {
                let tx_local = self.tx.clone();
                let result = measure_ft_local(&cli, request, &system, &self.cancel, move |v| {
                    let _ = tx_local.send(Event::Measured(0, 0, v));
                })
                .await;
                succeeded = result.is_ok();
                self.send(Event::Measured(0, 0, result.unwrap_or_else(Measurement::failed)))?;
            } else if let Some(mut client) = client {
                let result = local(&mut client, request, &system).await;
                succeeded = result.is_ok();
                self.send(Event::Measured(0, 0, result.unwrap_or_else(Measurement::failed)))?;
            }
            #[cfg(not(debug_assertions))]
            {
                let _ = ft_client;
                if let Some(mut client) = client {
                    let result = local(&mut client, request, &system).await;
                    succeeded = result.is_ok();
                    self.send(Event::Measured(0, 0, result.unwrap_or_else(Measurement::failed)))?;
                }
            }
            while let Some(task) = tasks.join_next().await {
                succeeded |= task.map_err(|_| "模型测速线程异常退出")?;
            }
            if self.cancel.load(Ordering::Acquire) {
                return Err("已取消测试".into());
            }
            if !succeeded {
                return Err("所有模型都没有测出结果".into());
            }
            Ok(String::new())
        })
    }
}

async fn local(
    client: &mut LocalModel<'_>,
    request: &Request,
    system: &str,
) -> Result<Measurement, String> {
    let (head, body, tail) = if request.trained {
        let (head, body) = prompt::PolishInput {
            scene: request.scene.unwrap_or("general"),
            level: "",
            hotwords: vec![],
            note: String::new(),
            screen: String::new(),
            intent: None,
            text: request.text.clone(),
        }
        .prompt();
        (
            head,
            body,
            format!(
                "{}{}",
                prompt::V12_FORCED_TAIL,
                prompt::Intent::Dictate.tag()
            ),
        )
    } else {
        (
            format!("<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n"),
            prompt::plain(&request.text),
            "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n".into(),
        )
    };
    let start = Instant::now();
    let reply = client
        .generate_reply(&request.text, &head, &body, &tail)
        .await?;
    let output = complete_text(&reply)?;
    let tokens = reply["outputTokens"].as_f64();
    let rate = reply["generateMs"]
        .as_f64()
        .filter(|&ms| ms >= 200.)
        .and_then(|ms| tokens.map(|v| v * 1000. / ms));
    // 子进程仅返回完整输出，不能把提示词耗时当作首字耗时。
    Ok(Measurement {
        output,
        tokens,
        rate,
        total: Some(start.elapsed().as_millis() as u64),
        finished: true,
        ..Default::default()
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn benchmark_local_load_error_keeps_requested_cloud_row() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut settings = Preferences::default();
        settings.models = std::env::temp_dir()
            .join(uuid::Uuid::new_v4().to_string())
            .to_string_lossy()
            .to_string();
        settings.services.push(Service {
            id: "demo".into(),
            model: "demo".into(),
            endpoint: "https://example.org".into(),
            ..Default::default()
        });
        let job = Job {
            page: Page::Developer,
            dev_screen: String::new(),
            settings,
            ask: Default::default(),
            source: Source::Benchmark(Request {
                local: true,
                trained: false,
                scene: Some("general"),
                services: vec!["demo".into()],
                text: "示例".into(),
                rounds: 1,
                thinking: Default::default(),
            }),
            tx,
            credentials: None,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            corrections: vec![],
            cancel: Arc::default(),
            stop: Arc::default(),
        };
        assert!(job.run().is_err());
        let rows = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|e| match e {
                Event::Measured(row, _, sample) if sample.error.is_some() => Some(row),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(rows, [0, 1]);
    }
    #[test]
    fn benchmark_stream_counts_reasoning_before_visible_text_and_rejects_cutoffs() {
        let mut s = Stream::default();
        s.push(
            b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"a\"}}]}\r\n",
            90,
        )
        .unwrap();
        let line = "data: {\"choices\":[{\"delta\":{\"content\":\"中\"}}]}\n";
        let offset = line.find('中').unwrap() + 1;
        s.push(&line.as_bytes()[..offset], 170).unwrap();
        s.push(&line.as_bytes()[offset..], 390).unwrap();
        s.push(
            b"data: {\"usage\":{\"completion_tokens\":6}}\n\ndata: [DONE]",
            430,
        )
        .unwrap();
        assert_eq!(s.notes, "a");
        let sample = s.finish(510).unwrap();
        assert_eq!(
            (
                sample.first,
                sample.visible,
                sample.total,
                sample.rate,
                sample.estimated
            ),
            (Some(90), Some(390), Some(390), Some(20.), false)
        );
        assert_eq!(sample.output, "中");
        let mut cutoff = Stream::default();
        cutoff.push(line.as_bytes(), 20).unwrap();
        assert!(cutoff.finish(50).is_err());
    }
}
