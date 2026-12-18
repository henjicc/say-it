//! 每个任务一个进程，只接受目录中的识别模型与该供应商的单次凭据。
use crate::application::customization::{self, CustomizationPrefs};
use crate::nsh_wire::{Interpret, Interpreted, Reply, Request, Segment, MAX_HEADER};
use crate::providers::{
    self,
    alibabacloud::{HotwordEntry, TranscriptionParams},
    credential_store::{CredentialKey, CredentialStore, CredentialStoreHandle},
    registry::{self, BuiltinSdkAsrRoute},
    sdk_runtime::{
        online::{BuiltinSdkRuntime, BuiltinSdkScope},
        SDK_FILE_RECOGNITION_LIMITS,
    },
    ProviderProfile, RequestCustomization,
};
use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

struct ScopedKeys(Vec<(CredentialKey, Zeroizing<String>)>);
impl CredentialStore for ScopedKeys {
    fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
        if let Some((_, secret)) = self.0.iter().find(|(k, _)| k == key) {
            return Ok(Some(secret.to_string()));
        }
        Err("凭据范围不匹配".into())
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

fn credentials(id: &str, key: Zeroizing<String>) -> Result<CredentialStoreHandle, String> {
    if key.trim().is_empty() {
        return Err("请填写 API Key".into());
    }
    Ok(CredentialStoreHandle::from_store(Arc::new(ScopedKeys(
        vec![(CredentialKey::provider(id, "apiKey")?, key)],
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
    service: providers::capabilities::TranslationProvider,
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
        let result = tauri::async_runtime::block_on(service.translate_streaming(
            &model,
            &text,
            &pair.source,
            &pair.target,
            tokio_util::sync::CancellationToken::new(),
            |_| {},
        ))
        .map_err(|_| "翻译失败，请检查语言组合、密钥、额度与网络")?;
        send(Reply::Translated(result))?;
    }
}

fn read_aloud(task: crate::nsh_wire::ReadAloud) -> Result<(), String> {
    use crate::application::assistant_tts;
    use crate::nsh_wire::VoiceProvider;
    let key = Zeroizing::new(task.key);
    let profile = match task.voice_provider {
        VoiceProvider::Bailian => providers::bailian_profile(),
        VoiceProvider::Volcengine => providers::volcengine_profile(),
        VoiceProvider::DeepSeek => ProviderProfile {
            id: "llm-deepseek".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek".into(),
            auth_kind: "api-key".into(),
            enabled: true,
            keep_loaded: false,
            capabilities: vec!["llm".into()],
            config: serde_json::json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        },
    };
    let keys = credentials(&profile.id, key)?;
    let backend = assistant_tts::with_speech_key(&profile).ok_or("当前服务不支持语音播报")?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let disconnected = cancel.clone();
    // 父进程关闭管道时停止合成和播放，不能留下独立播音的后台进程。
    std::thread::Builder::new()
        .name("nsh-voice-lifetime".into())
        .spawn(move || {
            let _ = io::stdin().read(&mut [0u8; 1]);
            disconnected.cancel();
        })
        .map_err(|_| "无法监听语音播报会话")?;
    tauri::async_runtime::block_on(assistant_tts::speak_answer(
        backend,
        keys,
        &task.answer,
        cancel,
    ))
    .map_err(|_| "播报失败，请检查语音权限、额度和输出设备")?;
    send(Reply::Done)
}

struct BailianVocabApi<'a>(&'a str);

impl crate::commands::customization::VocabularyApi for BailianVocabApi<'_> {
    fn targets(&self) -> &'static [(&'static str, &'static str)] {
        providers::alibabacloud::VOCABULARY_TARGETS
    }
    async fn create(
        &self,
        model: &str,
        prefix: &str,
        words: &[HotwordEntry],
    ) -> Result<String, String> {
        providers::alibabacloud::create_vocabulary(self.0, model, prefix, words).await
    }
    async fn update(&self, id: &str, words: &[HotwordEntry]) -> Result<(), String> {
        providers::alibabacloud::update_vocabulary(self.0, id, words).await
    }
    async fn list(&self, prefix: &str) -> Result<Vec<String>, String> {
        providers::alibabacloud::list_vocabulary(self.0, prefix).await
    }
}

async fn clear_bailian_vocabularies(
    key: &str,
    existing_ids: std::collections::BTreeMap<String, String>,
    ok_message: &str,
    err_prefix: &str,
) -> crate::nsh_wire::CustomizationResult {
    let mut remaining = existing_ids.clone();
    let mut failures = Vec::new();
    for (model, id) in existing_ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            remaining.remove(&model);
            continue;
        }
        match providers::alibabacloud::delete_vocabulary(key, trimmed).await {
            Ok(()) => {
                remaining.remove(&model);
            }
            Err(err) => failures.push(format!("{model}：{err}")),
        }
    }
    if failures.is_empty() {
        crate::nsh_wire::CustomizationResult {
            ok: true,
            vocabulary_ids: remaining,
            hotwords: None,
            message: ok_message.into(),
        }
    } else {
        crate::nsh_wire::CustomizationResult {
            ok: false,
            vocabulary_ids: remaining,
            hotwords: None,
            message: format!("{err_prefix}：{}", failures.join("；")),
        }
    }
}

async fn execute_customization(
    key: &str,
    op: crate::nsh_wire::CustomizationOp,
) -> Result<crate::nsh_wire::CustomizationResult, String> {
    use crate::nsh_wire::{CustomizationOp, CustomizationResult};
    use crate::providers::alibabacloud as api;

    match op {
        CustomizationOp::Push {
            hotwords,
            existing_ids,
        } => {
            let prefs = customization::normalize(&CustomizationPrefs {
                hotwords: hotwords
                    .into_iter()
                    .map(|(text, weight)| HotwordEntry { text, weight })
                    .collect(),
                context_template: String::new(),
            });
            if prefs.hotwords.is_empty() {
                return Ok(clear_bailian_vocabularies(
                    key,
                    existing_ids,
                    "热词已清空，云端词表同步清除",
                    "部分云端词表清除失败",
                )
                .await);
            }
            let existing_map: std::collections::HashMap<String, String> = existing_ids
                .into_iter()
                .filter_map(|(k, v)| {
                    let trimmed = v.trim().to_owned();
                    (!trimmed.is_empty()).then_some((k, trimmed))
                })
                .collect();
            let (updated, failures) = crate::commands::customization::push_vocabularies(
                &BailianVocabApi(key),
                &existing_map,
                &prefs.hotwords,
            )
            .await;
            let vocabulary_ids: std::collections::BTreeMap<String, String> =
                updated.into_iter().collect();
            Ok(if failures.is_empty() {
                CustomizationResult {
                    ok: true,
                    vocabulary_ids,
                    hotwords: None,
                    message: format!("已同步 {} 条热词", prefs.hotwords.len()),
                }
            } else {
                CustomizationResult {
                    ok: false,
                    vocabulary_ids,
                    hotwords: None,
                    message: format!(
                        "部分模型的热词同步失败，已成功的部分不受影响，可重试：{}",
                        failures.join("；")
                    ),
                }
            })
        }
        CustomizationOp::Pull => {
            let mut vocabulary_ids = std::collections::BTreeMap::new();
            let mut hotwords: Option<Vec<HotwordEntry>> = None;
            let mut query_err: Option<String> = None;
            let mut list_err: Option<String> = None;
            let mut list_ok = false;
            let mut found_any_id = false;
            for (target_model, prefix) in api::VOCABULARY_TARGETS {
                let ids = match api::list_vocabulary(key, prefix).await {
                    Ok(ids) => {
                        list_ok = true;
                        ids
                    }
                    Err(err) => {
                        if list_err.is_none() {
                            list_err = Some(err);
                        }
                        continue;
                    }
                };
                let Some(vocab_id) = ids.into_iter().next() else {
                    continue;
                };
                found_any_id = true;
                if hotwords.is_none() {
                    match api::query_vocabulary(key, &vocab_id).await {
                        Ok(content) => hotwords = Some(content),
                        Err(err) => query_err = Some(err),
                    }
                }
                vocabulary_ids.insert((*target_model).to_owned(), vocab_id);
            }
            let entries = match hotwords {
                Some(content) => content,
                None if found_any_id => {
                    return Err(query_err.unwrap_or_else(|| "查询热词列表内容失败".into()));
                }
                None if !list_ok => {
                    return Err(list_err.unwrap_or_else(|| "查询云端热词列表失败".into()));
                }
                None => return Err("云端未找到该账号下的热词列表".into()),
            };
            let normalized = customization::normalize(&CustomizationPrefs {
                hotwords: entries,
                context_template: String::new(),
            });
            let words = normalized
                .hotwords
                .into_iter()
                .map(|h| (h.text, h.weight))
                .collect::<Vec<_>>();
            Ok(CustomizationResult {
                ok: true,
                vocabulary_ids,
                hotwords: Some(words),
                message: "获取热词完成".into(),
            })
        }
        CustomizationOp::Clear { existing_ids } => Ok(clear_bailian_vocabularies(
            key,
            existing_ids,
            "云端词表已清除",
            "清除云端词表失败",
        )
        .await),
    }
}

fn customization_op(task: crate::nsh_wire::CustomizationRequest) -> Result<(), String> {
    let key = Zeroizing::new(task.key);
    if task.provider != providers::BAILIAN_PROVIDER_ID {
        return Err("暂不支持该供应商的云端词表同步".into());
    }
    if key.trim().is_empty() {
        return Err("请先配置阿里云百炼 API Key".into());
    }
    let result = tauri::async_runtime::block_on(execute_customization(&key, task.op))?;
    send(Reply::Customization(result))
}

fn acp_wire_to_profile(wire: crate::nsh_wire::AcpWireProfile) -> Result<ProviderProfile, String> {
    let preset = providers::acp::presets::acp_preset_from_kind(&wire.kind)
        .ok_or_else(|| format!("无效的 ACP 供应商类型：{}", wire.kind))?;
    let id = if wire.id.trim().is_empty() {
        format!("acp-{}", preset.as_str())
    } else {
        wire.id.trim().to_owned()
    };
    let display_name = if wire.display_name.trim().is_empty() {
        preset.default_display_name().to_owned()
    } else {
        wire.display_name.trim().to_owned()
    };
    let mut cfg = serde_json::Map::new();
    let command = wire.command.trim();
    if !command.is_empty() {
        cfg.insert("command".into(), serde_json::json!(command));
    }
    if !wire.args.is_empty() {
        cfg.insert("args".into(), serde_json::json!(wire.args));
    }
    Ok(ProviderProfile {
        id,
        kind: preset.kind().into(),
        display_name,
        auth_kind: "external".into(),
        capabilities: vec!["llm".into()],
        enabled: true,
        keep_loaded: wire.keep_loaded,
        config: serde_json::Value::Object(cfg),
        config_fields: Vec::new(),
        actions: Vec::new(),
    })
}

fn acp_op(op: crate::nsh_wire::AcpRequest) -> Result<(), String> {
    use crate::nsh_wire::{
        AcpModelInfo, AcpModelOption, AcpPresetInfo, AcpProbeInfo, AcpReply, AcpRequest,
    };
    match op {
        AcpRequest::DetectPresets => {
            let presets = providers::acp::detect_acp_presets()
                .into_iter()
                .map(|p| AcpPresetInfo {
                    id: p.id,
                    name: p.name,
                    detected: p.detected,
                    runtime_label: p.runtime_label,
                    missing_hint: p.missing_hint,
                    needs_node: p.needs_node,
                    compliance_warning: p.compliance_warning,
                    compliance_note: p.compliance_note,
                })
                .collect();
            send(Reply::Acp(AcpReply::Presets(presets)))
        }
        AcpRequest::Probe(wire) => {
            let profile = acp_wire_to_profile(wire)?;
            let runtime = providers::acp::AcpRuntime::default();
            let result = tauri::async_runtime::block_on(async {
                match tokio::time::timeout(
                    Duration::from_secs(55),
                    runtime.probe_profile(&profile),
                )
                .await
                {
                    Ok(res) => res,
                    Err(_) => Err("ACP Agent 连接探测超时".into()),
                }
            });
            // 在写出响应与退出进程之前同步终结整棵子进程树，避免 npx 孙进程孤儿泄漏。
            runtime.invalidate_provider_blocking(&profile.id);
            let probe = result?;
            let models = probe
                .models
                .into_iter()
                .map(|m| {
                    let meta = probe.snapshot.model_reasoning.get(&m.id);
                    AcpModelInfo {
                        label: m.label.unwrap_or_else(|| m.id.clone()),
                        default_reasoning: meta
                            .and_then(|x| x.default_value.clone())
                            .unwrap_or_default(),
                        reasoning_options: meta
                            .map(|x| {
                                x.options
                                    .iter()
                                    .map(|o| AcpModelOption {
                                        value: o.value.clone(),
                                        label: o.label.clone(),
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                        id: m.id,
                    }
                })
                .collect();
            send(Reply::Acp(AcpReply::Probe(AcpProbeInfo {
                ready: probe.snapshot.ready,
                auth_required: probe.snapshot.auth_required,
                agent_name: probe.snapshot.agent_name,
                agent_title: probe.snapshot.agent_title,
                agent_version: probe.snapshot.agent_version,
                detected_runtime: probe.snapshot.detected_runtime,
                supports_image: probe.snapshot.supports_image,
                auth_hint: probe.snapshot.auth_hint,
                last_error: probe.snapshot.last_error,
                models,
            })))
        }
        AcpRequest::LaunchLogin(wire) => {
            let profile = acp_wire_to_profile(wire)?;
            let message = providers::acp::launch_acp_login(&profile)?;
            send(Reply::Acp(AcpReply::Login(message)))
        }
    }
}

fn merge_non_sensitive_config(
    target: &mut serde_json::Value,
    extra: serde_json::Map<String, serde_json::Value>,
) {
    if extra.is_empty() {
        return;
    }
    if !target.is_object() {
        *target = serde_json::json!({});
    }
    if let Some(obj) = target.as_object_mut() {
        for (k, v) in extra {
            if !providers::is_sensitive_config_key(&k) {
                obj.insert(k, v);
            }
        }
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
        ReadAloud(crate::nsh_wire::ReadAloud),
        Customization(crate::nsh_wire::CustomizationRequest),
        Acp(crate::nsh_wire::AcpRequest),
        Packages(crate::nsh_wire::Packages),
    }
    let mut request = match serde_json::from_slice(&header).map_err(|_| "无效的工作任务")? {
        Command::Speech(task) => task,
        Command::ReadAloud(task) => {
            drop(header);
            return read_aloud(task);
        }
        Command::Customization(task) => {
            drop(header);
            return customization_op(task);
        }
        Command::Acp(op) => {
            drop(header);
            return acp_op(op);
        }
        Command::Packages(op) => {
            drop(header);
            return send(Reply::Packages(providers::plugin_package::native::run(op)?));
        }
    };
    drop(header);
    let key = Zeroizing::new(std::mem::take(&mut request.key));
    let extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>> =
        std::mem::take(&mut request.extra_secrets)
            .into_iter()
            .map(|(k, v)| (k, Zeroizing::new(v)))
            .collect();
    let provider_config = std::mem::take(&mut request.provider_config);
    let active = request
        .extension
        .as_ref()
        .map(|(id, digest)| {
            providers::plugin_package::native::open(id, digest, &request.provider, &request.model)
        })
        .transpose()?;
    let (mut profile, route) = if request.interpret.is_some() {
        let plugin = active.as_ref().ok_or("同声传译需要插件")?;
        if request.audio.is_some()
            || request.translation.is_some()
            || plugin.model.category != "liveInterpret"
        {
            return Err("同传任务与插件用途不匹配".into());
        }
        (plugin.profile.clone(), None)
    } else if let Some(plugin) = &active {
        let (kind, category) = match (&request.translation, &request.audio) {
            (Some(_), None) => ("translation", "translation"),
            (Some(_), Some(_)) => return Err("翻译任务不接受音频".into()),
            (None, None) => ("speech-recognition", "realtime"),
            (None, Some(_)) => ("speech-recognition", "file"),
        };
        if plugin.model.category != category {
            return Err("插件模型用途不匹配".into());
        }
        plugin
            .spec
            .capability_id(&request.model, kind, category == "realtime")?;
        (plugin.profile.clone(), None)
    } else if request.translation.is_some() {
        if request.audio.is_some() {
            return Err("翻译任务不接受音频".into());
        }
        (
            translation_profile(&request.model, &request.provider)?,
            None,
        )
    } else {
        let (p, route) = profile_for(&request)?;
        (p, Some(route))
    };
    let (keys, spec) = if let Some(plugin) = &active {
        let spec = plugin.spec.clone();
        let primary_field = spec
            .secret_fields
            .first()
            .map(String::as_str)
            .unwrap_or("apiKey");
        if !spec.secret_fields.is_empty()
            && key.trim().is_empty()
            && !extra_secrets
                .get(primary_field)
                .is_some_and(|v| !v.trim().is_empty())
        {
            return Err("请先配置插件密钥".into());
        }
        let mut scoped = Vec::new();
        let make_key = |field: &str| -> Result<CredentialKey, String> {
            match &spec.credential_provider_id {
                Some(shared) if spec.official_signed => CredentialKey::provider(shared, field),
                Some(_) => Err("插件不能使用内置供应商密钥".into()),
                None => CredentialKey::plugin(&spec.plugin_id, &request.provider, field),
            }
        };
        if !key.trim().is_empty() {
            scoped.push((make_key(primary_field)?, key));
        }
        for (field, secret) in extra_secrets {
            if secret.trim().is_empty() || !spec.secret_fields.iter().any(|f| f == &field) {
                continue;
            }
            let ck = make_key(&field)?;
            if !scoped.iter().any(|(existing, _)| existing == &ck) {
                scoped.push((ck, secret));
            }
        }
        let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(scoped)));
        (keys.clone(), Some(spec.bind_credentials(keys)))
    } else {
        (credentials(&profile.id, key)?, None)
    };
    merge_non_sensitive_config(&mut profile.config, provider_config.clone());

    if let Some(pair) = request.translation {
        let service = providers::capabilities::translation_for_with_plugin(&profile, spec, keys)
            .map_err(|e| e.to_string())?;
        return translate(service, request.model, pair);
    }

    let mut language_hints = Vec::new();
    if request.interpret.is_none() && profile.id == providers::BAILIAN_PROVIDER_ID {
        let mut options = request.bailian;
        options
            .language_hints
            .retain(|v| matches!(v.as_str(), "zh" | "en" | "ja"));
        language_hints = options.language_hints.clone();
        let mut cfg = serde_json::to_value(options).map_err(|_| "识别配置无效")?;
        if !request.bailian_vocab_ids.is_empty() {
            if let Some(obj) = cfg.as_object_mut() {
                obj.insert(
                    "vocabularyIds".into(),
                    serde_json::to_value(&request.bailian_vocab_ids)
                        .map_err(|_| "热词词表配置无效")?,
                );
            }
        }
        merge_non_sensitive_config(&mut cfg, provider_config);
        profile.config = cfg;
    }
    let Request {
        model,
        audio,
        weighted_terms,
        context,
        interpret,
        language_hints: req_language_hints,
        diarization_enabled,
        speaker_count,
        ..
    } = request;
    let (file_language_hints, speaker_count) = resolve_file_params(
        req_language_hints,
        language_hints,
        diarization_enabled,
        speaker_count,
    );
    let hotwords = weighted_terms
        .into_iter()
        .map(|(text, weight)| HotwordEntry {
            text,
            weight: weight.clamp(1, 5),
        })
        .collect();
    let prefs = customization::normalize(&CustomizationPrefs {
        hotwords,
        context_template: context,
    });
    let custom = RequestCustomization {
        context: if active.as_ref().map_or_else(
            || registry::supports_context(&model),
            |v| v.model.supports_context.unwrap_or(false),
        ) {
            customization::render_context(&prefs)
        } else {
            String::new()
        },
        hotwords: if active.as_ref().map_or_else(
            || registry::supports_vocabulary(&model),
            |v| v.model.supports_vocabulary,
        ) {
            prefs.hotwords
        } else {
            Vec::new()
        },
    };
    if let Some(options) = interpret {
        let rx = providers::plugin_runtime::spawn_js_worker("nsh-interpret", move || {
            stream(profile, keys, route, spec, model, custom, Some(options))
        })?;
        tauri::async_runtime::block_on(rx)
            .map_err(|_| "同传线程退出")?
            .map_err(|_| "同声传译失败，请检查插件、密钥、额度与网络")?;
        return send(Reply::Done);
    }
    if let Some(path) = audio {
        let size = path.metadata().map_err(|_| "无法读取待识别音频")?.len();
        if let Some(limits) = route
            .as_ref()
            .and_then(|r| SDK_FILE_RECOGNITION_LIMITS.get(&r.module_id))
        {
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
        let service = providers::capabilities::file_recognition_for_with_extensions(
            &profile, spec, None, keys, custom,
        )
        .map_err(|e| e.to_string())?;
        let result = tauri::async_runtime::block_on(service.recognize_short(
            path.to_str().ok_or("音频路径无效")?,
            &TranscriptionParams {
                model,
                language_hints: file_language_hints,
                diarization_enabled: Some(diarization_enabled),
                speaker_count,
                ..Default::default()
            },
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
                    speaker_id: None,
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
                        speaker_id: speaker_id_to_string(s.speaker_id),
                    }
                }));
            }
        }
        send(Reply::Transcript(segments))?;
    } else {
        let rx = providers::plugin_runtime::spawn_js_worker("nsh-asr", move || {
            stream(profile, keys, route, spec, model, custom, None)
        })?;
        tauri::async_runtime::block_on(rx)
            .map_err(|_| "云端识别线程退出")?
            .map_err(|_| "实时识别失败，请检查密钥、额度与网络")?;
    }
    send(Reply::Done)
}

fn interpret_event(e: &serde_json::Value, audio: bool) -> Result<Option<Interpreted>, String> {
    let text = || {
        e["text"]
            .as_str()
            .filter(|s| s.len() <= 65536)
            .map(str::to_owned)
            .ok_or("同传文本无效")
    };
    Ok(Some(match e["type"].as_str().unwrap_or_default() {
        kind @ ("sourceDelta" | "sourceFinal") => {
            Interpreted::Source(text()?, kind == "sourceFinal")
        }
        kind @ ("translationDelta" | "translationFinal") => Interpreted::Translation(
            if kind == "translationFinal" && e["text"].is_null() {
                String::new()
            } else {
                text()?
            },
            kind == "translationFinal",
        ),
        "audio" if audio => {
            let rate = match e.get("sampleRate") {
                None => 24000,
                Some(rate) => rate
                    .as_u64()
                    .filter(|r| (8000..=96000).contains(r))
                    .ok_or("采样率无效")? as u32,
            };
            let data = e["dataBase64"]
                .as_str()
                .filter(|s| s.len() <= 524288)
                .ok_or("同传音频帧无效")?;
            Interpreted::Audio {
                rate,
                data: data.to_owned(),
            }
        }
        _ => return Ok(None),
    }))
}

fn stream(
    profile: ProviderProfile,
    credentials: CredentialStoreHandle,
    route: Option<BuiltinSdkAsrRoute>,
    spec: Option<providers::plugin::PluginRuntimeSpec>,
    model: String,
    custom: RequestCustomization,
    interpret: Option<Interpret>,
) -> Result<(), String> {
    let id = uuid::Uuid::new_v4().to_string();
    enum Session {
        Builtin(BuiltinSdkRuntime),
        Connector(providers::plugin_runtime::JsProviderRuntime),
        Interpreter(providers::plugin_runtime::JsProviderRuntime),
    }
    let cancelled = Arc::new(crate::cancellation::CancellationFlag::new(false));
    let runtime = if let Some(options) = &interpret {
        let rt = providers::plugin_runtime::JsProviderRuntime::create(
            spec.ok_or("缺少同传插件")?,
            &profile,
            Duration::from_secs(20),
            cancelled,
            Default::default(),
        )?;
        let mut input = serde_json::json!({
            "providerId": profile.id, "model": model,"sampleRate":16000,
            "targetLanguage":options.target,"voiceMode":options.voice,
            "presetVoice":options.preset,"outputAudio":options.audio,"config":profile.config
        });
        if let serde_json::Value::Object(ref mut payload) = input {
            custom.write_into(payload)
        }
        rt.call("realtimeStart", &input, Duration::from_secs(20))?;
        Session::Interpreter(rt)
    } else if let Some(spec) = spec {
        let module = spec
            .capability_id(&model, "speech-recognition", true)?
            .to_string();
        let rt = providers::plugin_runtime::create_plugin_capability_runtime(
            spec,
            &profile,
            &id,
            Duration::from_secs(20),
            cancelled,
            Default::default(),
        )?;
        let mut input = serde_json::Map::new();
        input.insert("providerId".into(), serde_json::json!(profile.id));
        input.insert("model".into(), serde_json::json!(model));
        input.insert("sampleRate".into(), serde_json::json!(16000));
        input.insert("config".into(), profile.config);
        custom.write_into(&mut input);
        rt.open_capability_session(
            &module,
            &serde_json::Value::Object(input),
            &id,
            Duration::from_secs(20),
        )?;
        Session::Connector(rt)
    } else {
        let route = route.ok_or("缺少内置模型信息")?;
        let rt = BuiltinSdkRuntime::create(
            &profile,
            credentials,
            BuiltinSdkScope::speech_recognition(&profile)?,
            id.clone(),
            cancelled,
            Default::default(),
        )?;
        let input = crate::commands::asr::sdk_session::realtime_input_with_customization(
            &profile, &model, &custom,
        );
        rt.realtime_start(&route.source, &route.module_id, input, &id)?;
        Session::Builtin(rt)
    };
    let mut ready = interpret.is_none();
    if ready {
        send(Reply::Ready)?;
    }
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
        let (events, notify) = match &runtime {
            Session::Builtin(r) => {
                r.dispatch_host_events()?;
                (r.take_events(), r.host_events_ready())
            }
            Session::Connector(r) | Session::Interpreter(r) => {
                r.dispatch_host_events()?;
                (r.take_events(), r.host_events_ready())
            }
        };
        for value in events {
            let e = value.get("event").unwrap_or(&value);
            if let Some(options) = &interpret {
                match e["type"].as_str() {
                    Some("ready") if !ready => {
                        ready = true;
                        send(Reply::Ready)?;
                    }
                    Some("finished") if deadline.is_some() => return Ok(()),
                    Some("error" | "finished") => return Err("同传会话提前结束".into()),
                    _ if ready => {
                        if let Some(part) = interpret_event(e, options.audio)? {
                            send(Reply::Interpreted(part))?;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let text = || e["text"].as_str().unwrap_or_default().to_owned();
            match e["type"].as_str() {
                Some("final") => send(Reply::Final(text()))?,
                Some("partial") => send(Reply::Partial(text()))?,
                Some("completed" | "finished") if deadline.is_some() => return Ok(()),
                Some("error" | "completed" | "finished") => return Err("会话提前结束".into()),
                _ => {}
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("等待识别结果超时".into());
        }
        let frame = tauri::async_runtime::block_on(async {
            tokio::select! {
               input=rx.recv(),if deadline.is_none()=>Some(input),
               _=notify.notified()=>None,
               _=tokio::time::sleep(Duration::from_millis(250)),if deadline.is_some()=>None,
            }
        });
        match frame {
            Some(Some(data)) if data.is_empty() => {
                match &runtime {
                    Session::Interpreter(r) => {
                        r.call(
                            "realtimeFinish",
                            &serde_json::json!({}),
                            Duration::from_secs(8),
                        )?;
                    }
                    Session::Builtin(r) => {
                        r.realtime_finish()?;
                    }
                    Session::Connector(r) => {
                        r.finish_capability_session(Duration::from_secs(8))?;
                    }
                };
                deadline = Some(Instant::now() + Duration::from_secs(8));
            }
            Some(Some(data)) => match &runtime {
                Session::Builtin(r) => r.realtime_audio(data)?,
                Session::Connector(r) => r.send_capability_audio(data)?,
                Session::Interpreter(r) if ready => r.call_audio(data)?,
                Session::Interpreter(_) => return Err("同传尚未就绪".into()),
            },
            Some(None) => {
                match &runtime {
                    Session::Builtin(r) => r.realtime_stop()?,
                    Session::Connector(r) => r.close_capability_session()?,
                    Session::Interpreter(r) => {
                        r.call(
                            "realtimeStop",
                            &serde_json::json!({}),
                            Duration::from_secs(2),
                        )?;
                    }
                }
                return Err("识别已取消".into());
            }
            None => {}
        }
    }
}
fn resolve_file_params(
    req_language_hints: Option<Vec<String>>,
    bailian_language_hints: Vec<String>,
    diarization_enabled: bool,
    speaker_count: Option<u32>,
) -> (Vec<String>, Option<u32>) {
    let hints = match req_language_hints {
        Some(list) => list
            .into_iter()
            .filter(|v| matches!(v.as_str(), "zh" | "en" | "ja"))
            .collect(),
        None => bailian_language_hints,
    };
    let count = diarization_enabled
        .then_some(speaker_count)
        .flatten()
        .filter(|n| (2..=100).contains(n));
    (hints, count)
}

fn speaker_id_to_string(value: Option<serde_json::Value>) -> Option<String> {
    match value {
        Some(serde_json::Value::String(v)) => {
            let trimmed = v.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpreter_respects_text_only_sessions_and_limits_audio() {
        let event = serde_json::json!({"type":"audio","dataBase64":"AAAA","sampleRate":0});
        assert_eq!(interpret_event(&event, false).unwrap(), None);
        assert!(interpret_event(&event, true).is_err());
        assert_eq!(
            interpret_event(&serde_json::json!({"type":"translationFinal"}), false).unwrap(),
            Some(Interpreted::Translation(String::new(), true))
        );
    }
    #[test]
    fn translation_only_accepts_catalogued_models_for_their_provider() {
        assert!(translation_profile("qwen-mt-lite", "bailian").is_ok());
        assert!(translation_profile("qwen-mt-lite", "volcengine").is_err());
        assert!(translation_profile("seed-asr-realtime-2.0", "volcengine").is_err());
    }
    #[test]
    fn speech_playback_requires_a_scoped_key_before_synthesis() {
        assert!(read_aloud(crate::nsh_wire::ReadAloud {
            voice_provider: crate::nsh_wire::VoiceProvider::Bailian,
            answer: "测试朗读".into(),
            key: String::new(),
        })
        .unwrap_err()
        .contains("API Key"));
    }
    #[test]
    fn worker_rejects_cross_provider_and_wrong_audio_mode() {
        let mut r = Request {
            interpret: None,
            extension: None,
            translation: None,
            model: registry::default_realtime_model().into(),
            provider: "bailian".into(),
            key: String::new(),
            extra_secrets: Default::default(),
            provider_config: Default::default(),
            audio: None,
            weighted_terms: vec![],
            context: String::new(),
            bailian: Default::default(),
            bailian_vocab_ids: Default::default(),
            language_hints: None,
            diarization_enabled: false,
            speaker_count: None,
        };
        assert!(profile_for(&r).is_ok());
        r.audio = Some("example.wav".into());
        assert!(profile_for(&r).is_err());
        r.audio = None;
        r.provider = "siliconflow".into();
        assert!(profile_for(&r).is_err());
    }

    #[test]
    fn scoped_keys_and_non_sensitive_config_enforce_isolation() {
        let k1 = CredentialKey::plugin("demo", "demo", "apiKey").unwrap();
        let k2 = CredentialKey::plugin("demo", "demo", "appSecret").unwrap();
        let other = CredentialKey::provider("bailian", "apiKey").unwrap();
        let store = ScopedKeys(vec![
            (k1.clone(), Zeroizing::new("s1".into())),
            (k2.clone(), Zeroizing::new("s2".into())),
        ]);
        assert_eq!(store.get(&k1).unwrap().as_deref(), Some("s1"));
        assert_eq!(store.get(&k2).unwrap().as_deref(), Some("s2"));
        assert!(store.get(&other).is_err());

        let mut cfg = serde_json::json!({});
        let mut extra = serde_json::Map::new();
        extra.insert("workspaceId".into(), serde_json::json!("ws-123"));
        extra.insert("apiKey".into(), serde_json::json!("leaked"));
        extra.insert("accessToken".into(), serde_json::json!("leaked-2"));
        merge_non_sensitive_config(&mut cfg, extra);
        assert_eq!(cfg["workspaceId"], "ws-123");
        assert!(cfg.get("apiKey").is_none());
        assert!(cfg.get("accessToken").is_none());

        assert!(acp_wire_to_profile(crate::nsh_wire::AcpWireProfile {
            id: "acp-codex".into(),
            kind: "acp:codex".into(),
            display_name: "Codex".into(),
            keep_loaded: true,
            command: String::new(),
            args: vec![],
        })
        .is_ok());
        assert!(acp_wire_to_profile(crate::nsh_wire::AcpWireProfile {
            id: "bad".into(),
            kind: "llm:openai".into(),
            display_name: "Bad".into(),
            keep_loaded: false,
            command: String::new(),
            args: vec![],
        })
        .is_err());
    }

    #[test]
    fn file_params_keep_explicit_auto_hints_and_sanitize_speakers() {
        // 显式「自动」（Some([])）不回退百炼配置；未指定（None）才沿用百炼配置。
        assert_eq!(
            resolve_file_params(Some(vec![]), vec!["zh".into()], false, Some(4)),
            (Vec::<String>::new(), None)
        );
        assert_eq!(
            resolve_file_params(None, vec!["zh".into()], true, Some(4)),
            (vec!["zh".into()], Some(4))
        );
        assert_eq!(
            resolve_file_params(Some(vec!["en".into(), "bad".into()]), vec![], true, Some(1)),
            (vec!["en".into()], None)
        );
        assert_eq!(speaker_id_to_string(Some(serde_json::json!(2))), Some("2".into()));
        assert_eq!(speaker_id_to_string(Some(serde_json::json!("  A "))), Some("A".into()));
        assert_eq!(speaker_id_to_string(Some(serde_json::json!("   "))), None);
        assert_eq!(speaker_id_to_string(Some(serde_json::Value::Null)), None);
    }
}
