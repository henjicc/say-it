use super::*;
use crate::application::{ExecutionMode, Service};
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
    pub thinking: services::Thinking,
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
        if !self.services.is_empty() && p.execution == ExecutionMode::Local {
            return Err("纯本地模式已暂停云端服务");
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
    pub total: Option<u64>,
    pub tokens: Option<f64>,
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
                    "content_block_delta" => {
                        let delta = &event["delta"];
                        if let Some(text) = delta["text"].as_str() {
                            if !text.is_empty() {
                                self.sample.first.get_or_insert(ms);
                                self.sample.total = Some(ms);
                                self.sample.output.push_str(text);
                            }
                        } else if let Some(thought) = delta["thinking"].as_str() {
                            if !thought.is_empty() {
                                self.sample.first.get_or_insert(ms);
                                self.sample.total = Some(ms);
                                self.notes.push_str(thought);
                            }
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) = event["delta"]["stop_reason"].as_str()
                            && !matches!(reason, "end_turn" | "stop_sequence")
                        {
                            return Err("模型未完整输出".into());
                        }
                        if let Some(tokens) = event["usage"]["output_tokens"].as_f64() {
                            self.usage = Some(tokens);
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
                                self.sample.first.get_or_insert(ms);
                                self.sample.total = Some(ms);
                                if part["thought"].as_bool().unwrap_or(false) {
                                    self.notes.push_str(txt);
                                } else {
                                    self.sample.output.push_str(txt);
                                }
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
                if let Some(tokens) = event["usageMetadata"]["candidatesTokenCount"].as_f64() {
                    self.usage = Some(tokens);
                }
                continue;
            }
            let choice = &event["choices"][0];
            self.sample
                .content(&choice["delta"], Some(ms), &mut self.notes);
            if let Some(reason) = choice["finish_reason"].as_str() {
                if reason != "stop" {
                    return Err("模型未完整输出".into());
                }
                self.finished = true;
            }
            if let Some(tokens) = event["usage"]["completion_tokens"].as_f64() {
                self.usage = Some(tokens);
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

pub(super) async fn cloud(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    thinking: services::Thinking,
    progress: impl FnMut(Measurement, &str, &str),
) -> Result<Measurement, String> {
    cloud_with_options(service, dir, system, text, &[], thinking, false, None, progress).await
}

pub(super) async fn cloud_with_options(
    service: &Service,
    dir: Option<PathBuf>,
    system: &str,
    text: &str,
    images: &[String],
    thinking: services::Thinking,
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
        Some(thinking),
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
            let client=if request.local{
                self.send(Event::Status("载入本地模型"))?;
                let loaded=match llm_model(&self.settings,self.settings.selection.local_polish){
                    Ok((file,_))=>LocalModel::open(file,&self.cancel).await,
                    Err(e)=>Err(e),
                };
                match loaded{
                    Ok(client)=>Some(client),
                    Err(e)=>{self.send(Event::Measured(0,0,Measurement::failed(e)))?;None}
                }
            }else{None};
            if self.cancel.load(Ordering::Acquire){return Err("已取消测试".into());}
            self.send(Event::Status("正在测试模型"))?;
            let mut tasks=tokio::task::JoinSet::new();
            let text:Arc<str>=request.text.as_str().into();
            let settings_snapshot = self.settings.clone();
            for (index,service) in services.into_iter().enumerate(){
                let row=index+usize::from(request.local);
                let tx=self.tx.clone();
                let dir=self.credentials.clone();
                let cancel=self.cancel.clone();
                let rounds=request.rounds;
                let thinking=request.thinking;
                let (system,text)=(system.clone(),text.clone());
                let prefs=settings_snapshot.clone();
                tasks.spawn(async move{
                    let mut ok=false;
                    for round in 0..rounds{
                        let send=|sample|tx.send(Event::Measured(row,round,sample));
                        let result=if service.endpoint.starts_with("plugin:") {
                            let effort=thinking.sdk_effort(service.thinking.as_deref());
                            match services::plugin_llm_wire_request(
                                &prefs,
                                &service,
                                dir.clone(),
                                system.clone(),
                                text.to_string(),
                                Vec::new(),
                                effort,
                                false,
                            ) {
                                Ok(req) => {
                                    let cancel_run = cancel.clone();
                                    let tx_progress = tx.clone();
                                    tokio::task::spawn_blocking(move || {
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
                                                let _ = tx_progress.send(Event::Measured(row, round, sample.clone()));
                                            }
                                        })?;
                                        let total_ms = start.elapsed().as_millis() as u64;
                                        if sample.output.is_empty() && !res.output.is_empty() {
                                            let delta = serde_json::json!({ "content": res.output });
                                            sample.content(&delta, Some(total_ms), &mut notes);
                                        }
                                        if sample.output.trim().is_empty() {
                                            return Err("模型未返回文本".into());
                                        }
                                        sample.count(None, sample.total.unwrap_or(total_ms));
                                        sample.finished = true;
                                        Ok(sample)
                                    })
                                    .await
                                    .map_err(|_| "模型测速线程异常退出".to_owned())
                                    .and_then(|v| v)
                                }
                                Err(e) => Err(e),
                            }
                        } else if service.endpoint.starts_with("acp:") {
                            if cancel.load(Ordering::Acquire) {
                                break;
                            }
                            let effort = thinking.sdk_effort(service.thinking.as_deref());
                            match services::acp_wire_profile(&prefs, &service) {
                                Ok(profile) => {
                                    let req = cloud::wire::AcpPromptRequest {
                                        profile,
                                        system_prompt: system.clone(),
                                        user_prompt: text.to_string(),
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
                                    let tx_progress = tx.clone();
                                    tokio::task::spawn_blocking(move || {
                                        if cancel_run.load(Ordering::Acquire) {
                                            return Err("已取消处理".into());
                                        }
                                        let mut start = Instant::now();
                                        let mut sample = Measurement::default();
                                        let mut notes = String::new();
                                        let res = cloud::acp_prompt_stream(req, &cancel_run, None, |ev| match ev {
                                            cloud::AskEvent::Started => {
                                                // 拿到独占通道并准备发送时才开始计时，避免并发排队等锁污染 TTFT 与总耗时。
                                                start = Instant::now();
                                            }
                                            cloud::AskEvent::Delta { text, reasoning } => {
                                                let ms = start.elapsed().as_millis() as u64;
                                                let delta = serde_json::json!({
                                                    "content": text,
                                                    "reasoning": reasoning,
                                                });
                                                sample.content(&delta, Some(ms), &mut notes);
                                                let _ = tx_progress.send(Event::Measured(row, round, sample.clone()));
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
                                        sample.count(None, sample.total.unwrap_or(total_ms));
                                        sample.finished = true;
                                        Ok(sample)
                                    })
                                    .await
                                    .map_err(|_| "模型测速线程异常退出".to_owned())
                                    .and_then(|v| v)
                                }
                                Err(e) => Err(e),
                            }
                        } else if services::supports_sdk_llm(&service)
                            && !(services::service_adapter(&service) == "bailian"
                                && services::bailian_workspace(&prefs).is_some())
                        {
                            if cancel.load(Ordering::Acquire) {
                                break;
                            }
                            let effort = thinking.sdk_effort(service.thinking.as_deref());
                            let account = service.account();
                            match services::credential(dir.clone(), &account).and_then(|k| {
                                k.filter(|s| !s.trim().is_empty())
                                    .ok_or_else(|| "请先在模型与服务中填写 API Key".to_owned())
                            }) {
                                Ok(key) => {
                                    let req = cloud::wire::SdkLlmRequest {
                                        sdk_llm: true,
                                        adapter: services::service_adapter(&service).to_owned(),
                                        model: service.model.clone(),
                                        key,
                                        workspace_id: None,
                                        system: system.clone(),
                                        user: text.to_string(),
                                        images: Vec::new(),
                                        reasoning: effort,
                                        web_search: false,
                                    };
                                    let cancel_run = cancel.clone();
                                    let tx_progress = tx.clone();
                                    tokio::task::spawn_blocking(move || {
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
                                                let _ = tx_progress.send(Event::Measured(row, round, sample.clone()));
                                            }
                                        })?;
                                        let total_ms = start.elapsed().as_millis() as u64;
                                        if sample.output.is_empty() && !res.output.is_empty() {
                                            let delta = serde_json::json!({ "content": res.output });
                                            sample.content(&delta, Some(total_ms), &mut notes);
                                        }
                                        if sample.output.trim().is_empty() {
                                            return Err("模型未返回文本".into());
                                        }
                                        sample.count(None, sample.total.unwrap_or(total_ms));
                                        sample.finished = true;
                                        Ok(sample)
                                    })
                                    .await
                                    .map_err(|_| "模型测速线程异常退出".to_owned())
                                    .and_then(|v| v)
                                }
                                Err(e) => Err(e),
                            }
                        } else {
                            tokio::select!{
                                biased;
                                _=cancel.cancelled()=>break,
                                result=cloud(&service,dir.clone(),&system,&text,thinking,|v,_,_|{let _=send(v);})=>result
                            }
                        };
                        if cancel.load(Ordering::Acquire) { break; }
                        ok|=result.is_ok();
                        let mut sample=result.unwrap_or_else(Measurement::failed);
                        if rounds>1{sample.output.clear();}
                        if send(sample).is_err(){break;}
                    }
                    ok
                });
            }
            let mut succeeded=false;
            if let Some(mut client)=client{
                let result=local(&mut client,request,&system).await;
                succeeded=result.is_ok();
                self.send(Event::Measured(0,0,result.unwrap_or_else(Measurement::failed)))?;
            }
            while let Some(task)=tasks.join_next().await{
                succeeded|=task.map_err(|_|"模型测速线程异常退出")?;
            }
            if self.cancel.load(Ordering::Acquire){return Err("已取消测试".into());}
            if !succeeded{return Err("所有模型都没有测出结果".into());}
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
