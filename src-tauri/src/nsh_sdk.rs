//! 每个任务一个进程，只接受目录中的识别模型与该供应商的单次凭据。
use crate::application::customization::{self, CustomizationPrefs};
use crate::nsh_wire::{Reply, Request, Segment, MAX_HEADER};
use crate::providers::{
    self,
    alibabacloud::{HotwordEntry, TranscriptionParams},
    credential_store::{CredentialKey, CredentialStore, CredentialStoreHandle},
    registry::{self, BuiltinSdkAsrRoute},
    sdk_runtime::{
        online::{recognize_sdk_file, BuiltinSdkRuntime, BuiltinSdkScope},
        SDK_FILE_RECOGNITION_LIMITS,
    },
    ProviderProfile, RequestCustomization,
};
use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

struct SingleKey(CredentialKey, Zeroizing<String>);
impl CredentialStore for SingleKey {
    fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
        if key != &self.0 {
            return Err("凭据范围不匹配".into());
        }
        Ok(Some(self.1.to_string()))
    }
    fn set(&self, _: &CredentialKey, _: &str) -> Result<(), String> {
        Err("只读凭据".into())
    }
    fn delete(&self, _: &CredentialKey) -> Result<(), String> {
        Err("只读凭据".into())
    }
}

fn send(value: Reply) -> Result<(), String> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &value).map_err(|_| "发送结果失败")?;
    out.write_all(b"\n")
        .and_then(|_| out.flush())
        .map_err(|_| "发送结果失败".into())
}

pub(crate) fn run() {
    if let Err(e) = dispatch() {
        if send(Reply::Error(e)).is_err() {
            std::process::exit(1)
        }
    }
}

fn profile_for(req: &Request) -> Result<(ProviderProfile, BuiltinSdkAsrRoute), String> {
    let route = registry::builtin_sdk_asr_route(&req.model).ok_or("不支持的云端识别模型")?;
    if route.provider_id != req.provider || route.realtime == req.audio.is_some() {
        return Err("云端模型与任务不匹配".into());
    }
    let profile = if let Some(kind) = providers::catalog_provider_id_to_llm_kind(&route.provider_id)
    {
        let mut p = providers::groq_llm_profile();
        p.id = route.provider_id.clone();
        p.kind = kind.into();
        p.display_name = p.id.clone();
        p.config = serde_json::json!({});
        p
    } else {
        providers::builtin_profiles()
            .into_iter()
            .find(|p| p.id == route.provider_id)
            .ok_or("不支持的供应商")?
    };
    BuiltinSdkScope::speech_recognition(&profile)?;
    Ok((profile, route))
}

fn credentials(id: &str, key: String) -> Result<CredentialStoreHandle, String> {
    if key.trim().is_empty() {
        return Err("请填写 API Key".into());
    }
    Ok(CredentialStoreHandle::from_store(Arc::new(SingleKey(
        CredentialKey::provider(id, "apiKey")?,
        Zeroizing::new(key),
    ))))
}

fn translation_profile(model: &str, provider: &str) -> Result<ProviderProfile, String> {
    if provider == providers::BAILIAN_PROVIDER_ID
        && crate::nsh_wire::QWEN_MT
            .iter()
            .any(|m| m.value == model && !m.label.is_empty())
    {
        return Ok(providers::bailian_profile());
    }
    if provider == providers::VOLCENGINE_PROVIDER_ID
        && registry::builtin_translation_model(model).is_some_and(|m| m.provider_id == provider)
    {
        return Ok(providers::volcengine_profile());
    }
    Err("供应商与翻译模型不匹配".into())
}

// 每句只处理一次。调用方消费译文后才发送下一句，关闭管道即结束任务。
fn translate(
    profile: ProviderProfile,
    keys: CredentialStoreHandle,
    model: String,
    pair: crate::nsh_wire::Translation,
) -> Result<(), String> {
    send(Reply::Ready)?;
    let mut reader = io::stdin().lock();
    loop {
        let mut size = [0; 4];
        if let Err(e) = reader.read_exact(&mut size) {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                return Ok(());
            }
            return Err("翻译输入中断".into());
        }
        let len = u32::from_le_bytes(size) as usize;
        if len == 0 || len > MAX_HEADER as usize {
            return Err("翻译文本长度无效".into());
        }
        let mut bytes = vec![0; len];
        reader
            .read_exact(&mut bytes)
            .map_err(|_| "读取翻译文本失败")?;
        let text = String::from_utf8(bytes).map_err(|_| "翻译文本编码无效")?;
        let result = tauri::async_runtime::block_on(providers::sdk_runtime::online::translate_sdk(
            profile.clone(),
            keys.clone(),
            model.clone(),
            text,
            pair.source.clone(),
            pair.target.clone(),
            tokio_util::sync::CancellationToken::new(),
            |_| {},
        ))
        .map_err(|_| "翻译失败，请检查语言组合、密钥、额度与网络")?;
        send(Reply::Translated(result))?;
    }
}

fn dispatch() -> Result<(), String> {
    let mut header = Zeroizing::new(Vec::new());
    io::stdin()
        .lock()
        .take(MAX_HEADER)
        .read_until(b'\n', &mut header)
        .map_err(|_| "读取任务失败")?;
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Command {
        Speech(Request),
        Packages(crate::nsh_wire::Packages),
    }
    let request = match serde_json::from_slice(&header).map_err(|_| "无效的工作任务")? {
        Command::Speech(task) => task,
        Command::Packages(op) => {
            return send(Reply::Packages(providers::plugin_package::native::run(op)?))
        }
    };
    drop(header);
    if let Some(pair) = request.translation {
        if request.audio.is_some() {
            return Err("翻译任务不接受音频".into());
        }
        let profile = translation_profile(&request.model, &request.provider)?;
        let keys = credentials(&profile.id, request.key)?;
        return translate(profile, keys, request.model, pair);
    }
    let (mut profile, route) = profile_for(&request)?;
    let mut language_hints = Vec::new();
    if profile.id == providers::BAILIAN_PROVIDER_ID {
        let mut options = request.bailian;
        options
            .language_hints
            .retain(|v| matches!(v.as_str(), "zh" | "en" | "ja"));
        language_hints = options.language_hints.clone();
        profile.config = serde_json::to_value(options).map_err(|_| "识别配置无效")?;
    }
    let Request {
        key,
        model,
        audio,
        terms,
        context,
        ..
    } = request;
    let credentials = credentials(&profile.id, key)?;
    let prefs = customization::normalize(&CustomizationPrefs {
        hotwords: terms
            .into_iter()
            .map(|text| HotwordEntry { text, weight: 1 })
            .collect(),
        context_template: context,
    });
    let custom = RequestCustomization {
        context: if registry::supports_context(&model) {
            customization::render_context(&prefs)
        } else {
            String::new()
        },
        hotwords: if registry::supports_vocabulary(&model) {
            prefs.hotwords
        } else {
            Vec::new()
        },
    };
    if let Some(path) = audio {
        let size = path.metadata().map_err(|_| "无法读取待识别音频")?.len();
        if let Some(limits) = SDK_FILE_RECOGNITION_LIMITS.get(&route.module_id) {
            if limits.max_bytes > 0 && size > limits.max_bytes {
                return Err("音频超过该模型的大小限制".into());
            }
            if !limits.extensions.is_empty()
                && !limits
                    .extensions
                    .iter()
                    .any(|s| s.trim_start_matches('.').eq_ignore_ascii_case("wav"))
            {
                return Err("该模型不支持 WAV 音频".into());
            }
        }
        let result = tauri::async_runtime::block_on(recognize_sdk_file(
            profile,
            credentials,
            path.to_str().ok_or("音频路径无效")?.into(),
            TranscriptionParams {
                model,
                language_hints,
                ..Default::default()
            },
            custom,
            None,
        ))
        .map_err(|_| "云端转写失败，请检查密钥、额度、音频限制与网络")?;
        let mut segments = Vec::new();
        for track in result.transcripts {
            if track.sentences.is_empty() && !track.text.trim().is_empty() {
                segments.push(Segment {
                    start: 0,
                    end: result.duration_ms.unwrap_or_default(),
                    text: track.text,
                    words: vec![],
                });
            } else {
                segments.extend(track.sentences.into_iter().map(|s| {
                    Segment {
                        start: s.begin_time,
                        end: s.end_time,
                        text: s.text,
                        words: s
                            .words
                            .into_iter()
                            .map(|w| {
                                (
                                    w.begin_time,
                                    w.end_time,
                                    w.text + &w.punctuation.unwrap_or_default(),
                                )
                            })
                            .collect(),
                    }
                }));
            }
        }
        send(Reply::Transcript(segments))?;
    } else {
        let rx = providers::plugin_runtime::spawn_js_worker("nsh-asr", move || {
            stream(profile, credentials, route, model, custom)
        })?;
        tauri::async_runtime::block_on(rx)
            .map_err(|_| "云端识别线程退出")?
            .map_err(|_| "实时识别失败，请检查密钥、额度与网络")?;
    }
    send(Reply::Done)
}

fn stream(
    profile: ProviderProfile,
    credentials: CredentialStoreHandle,
    route: BuiltinSdkAsrRoute,
    model: String,
    custom: RequestCustomization,
) -> Result<(), String> {
    let id = uuid::Uuid::new_v4().to_string();
    let runtime = BuiltinSdkRuntime::create(
        &profile,
        credentials,
        BuiltinSdkScope::speech_recognition(&profile)?,
        id.clone(),
        Arc::new(crate::cancellation::CancellationFlag::new(false)),
        Default::default(),
    )?;
    let input = crate::commands::asr::sdk_session::realtime_input_with_customization(
        &profile, &model, &custom,
    );
    runtime.realtime_start(&route.source, &route.module_id, input, &id)?;
    send(Reply::Ready)?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    std::thread::Builder::new()
        .name("nsh-input".into())
        .spawn(move || {
            let mut reader = io::stdin().lock();
            loop {
                let mut len = [0; 4];
                if reader.read_exact(&mut len).is_err() {
                    break;
                }
                let n = u32::from_le_bytes(len) as usize;
                if n > 65536 || n % 2 != 0 {
                    break;
                }
                let mut frame = vec![0; n];
                if reader.read_exact(&mut frame).is_err()
                    || tx.blocking_send(frame).is_err()
                    || n == 0
                {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let mut deadline = None;
    loop {
        runtime.dispatch_host_events()?;
        for value in runtime.take_events() {
            let e = value.get("event").unwrap_or(&value);
            let text = || e["text"].as_str().unwrap_or_default().to_owned();
            match e["type"].as_str() {
                Some("final") => send(Reply::Final(text()))?,
                Some("partial") => send(Reply::Partial(text()))?,
                Some("completed") if deadline.is_some() => return Ok(()),
                Some("error" | "completed") => return Err("会话提前结束".into()),
                _ => {}
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("等待识别结果超时".into());
        }
        let frame = tauri::async_runtime::block_on(async {
            tokio::select! {
               input=rx.recv(),if deadline.is_none()=>Some(input),
               _=runtime.host_events_ready().notified()=>None,
               _=tokio::time::sleep(Duration::from_millis(250)),if deadline.is_some()=>None,
            }
        });
        match frame {
            Some(Some(data)) if data.is_empty() => {
                runtime.realtime_finish()?;
                deadline = Some(Instant::now() + Duration::from_secs(8));
            }
            Some(Some(data)) => runtime.realtime_audio(data)?,
            Some(None) => {
                runtime.realtime_stop()?;
                return Err("识别已取消".into());
            }
            None => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translation_only_accepts_catalogued_models_for_their_provider() {
        assert!(translation_profile("qwen-mt-lite", "bailian").is_ok());
        assert!(translation_profile("qwen-mt-lite", "volcengine").is_err());
        assert!(translation_profile("seed-asr-realtime-2.0", "volcengine").is_err());
    }
    #[test]
    fn worker_rejects_cross_provider_and_wrong_audio_mode() {
        let mut r = Request {
            translation: None,
            model: registry::default_realtime_model().into(),
            provider: "bailian".into(),
            key: String::new(),
            audio: None,
            terms: vec![],
            context: String::new(),
            bailian: Default::default(),
        };
        assert!(profile_for(&r).is_ok());
        r.audio = Some("example.wav".into());
        assert!(profile_for(&r).is_err());
        r.audio = None;
        r.provider = "siliconflow".into();
        assert!(profile_for(&r).is_err());
    }
}
