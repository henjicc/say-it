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
    let payload = Zeroizing::new(serde_json::to_vec(&value).map_err(|_| "发送结果失败")?);
    let mut out = io::stdout().lock();
    out.write_all(&payload)
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
        .map_err(|_| "发送结果失败".into())
}

fn zeroize_json_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) => zeroize::Zeroize::zeroize(s),
        serde_json::Value::Array(items) => {
            for item in items {
                zeroize_json_strings(item);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values_mut() {
                zeroize_json_strings(v);
            }
        }
        _ => {}
    }
}

pub(crate) fn run() {
    if let Ok(pref) = std::env::var("SAYIT_UI_LOCALE") {
        crate::i18n::set_preference(crate::i18n::LocalePreference::parse(Some(&pref)));
    }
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
            |partial| {
                let _ = send(Reply::TranslationDelta(partial.to_owned()));
            },
        ))
        .map_err(|_| "翻译失败，请检查语言组合、密钥、额度与网络")?;
        send(Reply::Translated(result))?;
    }
}

fn normalize_deepseek_tts_endpoint(raw: &str) -> Option<String> {
    let mut ep = raw.trim().trim_end_matches('/');
    if ep.is_empty() {
        return None;
    }
    for suffix in ["/chat/completions", "/messages", "/completions"] {
        if let Some(stripped) = ep.strip_suffix(suffix) {
            ep = stripped.trim_end_matches('/');
            break;
        }
    }
    if let Some(stripped) = ep.strip_suffix("/v1") {
        ep = stripped.trim_end_matches('/');
    }
    (!ep.is_empty()).then(|| ep.to_owned())
}

fn read_aloud(task: crate::nsh_wire::ReadAloud) -> Result<(), String> {
    use crate::application::assistant_tts;
    use crate::nsh_wire::VoiceProvider;
    let key = Zeroizing::new(task.key);
    let mut profile = match task.voice_provider {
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
    if task.voice_provider == VoiceProvider::DeepSeek {
        if let Some(ep) = task
            .endpoint
            .as_deref()
            .and_then(normalize_deepseek_tts_endpoint)
        {
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("endpoint".into(), serde_json::json!(ep));
            }
        }
    }
    if task.voice_provider == VoiceProvider::Bailian {
        if let Some(ws) = task
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("workspaceId".into(), serde_json::json!(ws));
            }
        }
    }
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
    .map_err(|e| {
        let msg = e.to_string();
        if msg.trim().is_empty() {
            "播报失败，请检查语音权限、额度和输出设备".to_owned()
        } else {
            msg
        }
    })?;
    send(Reply::Done)
}

trait NshVocabularyApi {
    fn create(
        &self,
        model: &str,
        prefix: &str,
        words: &[HotwordEntry],
    ) -> impl std::future::Future<Output = Result<String, String>>;
    fn update(
        &self,
        id: &str,
        words: &[HotwordEntry],
    ) -> impl std::future::Future<Output = Result<(), String>>;
    fn delete(&self, id: &str) -> impl std::future::Future<Output = Result<(), String>>;
    fn list(
        &self,
        prefix: &str,
        only_ok: bool,
    ) -> impl std::future::Future<Output = Result<Vec<String>, String>>;
    fn query(
        &self,
        id: &str,
    ) -> impl std::future::Future<Output = Result<Vec<HotwordEntry>, String>>;
}

struct BailianNshVocabApi<'a> {
    key: &'a str,
}

impl NshVocabularyApi for BailianNshVocabApi<'_> {
    async fn create(
        &self,
        model: &str,
        prefix: &str,
        words: &[HotwordEntry],
    ) -> Result<String, String> {
        providers::alibabacloud::create_vocabulary(self.key, model, prefix, words).await
    }
    async fn update(&self, id: &str, words: &[HotwordEntry]) -> Result<(), String> {
        providers::alibabacloud::update_vocabulary(self.key, id, words).await
    }
    async fn delete(&self, id: &str) -> Result<(), String> {
        providers::alibabacloud::delete_vocabulary(self.key, id).await
    }
    async fn list(&self, prefix: &str, only_ok: bool) -> Result<Vec<String>, String> {
        providers::alibabacloud::list_vocabulary_all_pages(self.key, prefix, only_ok).await
    }
    async fn query(&self, id: &str) -> Result<Vec<HotwordEntry>, String> {
        providers::alibabacloud::query_vocabulary(self.key, id).await
    }
}

/// 严格按原生测试版独立前缀命名空间清理云端词表：
/// 1. 仅删除通过 `list(nshbhw*)` 确认归属当前账号与业务空间的测试版词表；
/// 2. 旧测试版遗留的正式版前缀或来源不明词表 ID 仅在本地安全解绑，绝不调用云端删除接口。
async fn clear_bailian_vocabularies<A: NshVocabularyApi>(
    api: &A,
    existing_ids: std::collections::BTreeMap<String, String>,
    ok_message: &str,
    err_prefix: &str,
) -> crate::nsh_wire::CustomizationResult {
    use crate::nsh_wire::{is_nsh_beta_vocab_id_for, NSH_BETA_VOCABULARY_TARGETS};

    let mut remaining = std::collections::BTreeMap::new();
    let mut failures = Vec::new();
    let mut detached_legacy = 0usize;
    let mut deleted_cloud = 0usize;

    for (model, raw_id) in &existing_ids {
        let trimmed = raw_id.trim();
        if !trimmed.is_empty() && !is_nsh_beta_vocab_id_for(model, trimmed) {
            detached_legacy += 1;
        }
    }

    for &(target_model, prefix) in NSH_BETA_VOCABULARY_TARGETS {
        let local_beta_id = existing_ids
            .get(target_model)
            .map(|v| v.trim().to_owned())
            .filter(|v| is_nsh_beta_vocab_id_for(target_model, v));

        let cloud_ids = match api.list(prefix, false).await {
            Ok(ids) => ids
                .into_iter()
                .filter(|id| is_nsh_beta_vocab_id_for(target_model, id))
                .collect::<Vec<_>>(),
            Err(err) => {
                if let Some(id) = local_beta_id {
                    remaining.insert(target_model.to_owned(), id);
                }
                failures.push(format!("{target_model}：核验测试版云端词表失败（{err}）"));
                continue;
            }
        };

        let mut model_failed = None;
        for id in cloud_ids {
            match api.delete(&id).await {
                Ok(()) => {
                    deleted_cloud += 1;
                }
                Err(err) => {
                    if model_failed.is_none() {
                        model_failed = Some(id.clone());
                    }
                    failures.push(format!("{target_model}：{err}"));
                }
            }
        }
        if let Some(failed_id) = model_failed {
            remaining.insert(target_model.to_owned(), failed_id);
        }
    }

    if failures.is_empty() {
        let message = if detached_legacy > 0 && deleted_cloud == 0 {
            "已解绑旧共享词表（未删除正式版云端资源）".into()
        } else if detached_legacy > 0 {
            format!("{ok_message}（已安全跳过 {detached_legacy} 条非测试版共享词表）")
        } else {
            ok_message.into()
        };
        crate::nsh_wire::CustomizationResult {
            ok: true,
            vocabulary_ids: remaining,
            hotwords: None,
            message,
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

async fn execute_customization<A: NshVocabularyApi>(
    api: &A,
    op: crate::nsh_wire::CustomizationOp,
) -> Result<crate::nsh_wire::CustomizationResult, String> {
    use crate::nsh_wire::{
        is_nsh_beta_vocab_id_for, CustomizationOp, CustomizationResult,
        NSH_BETA_VOCABULARY_TARGETS,
    };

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
                    api,
                    existing_ids,
                    "热词已清空，云端词表同步清除",
                    "部分云端词表清除失败",
                )
                .await);
            }

            let mut vocabulary_ids = std::collections::BTreeMap::new();
            let mut failures = Vec::new();
            for &(target_model, prefix) in NSH_BETA_VOCABULARY_TARGETS {
                // 任何非测试版命名空间（含旧测试版保存的正式版 deskhw* ID）一律本地解绑，绝不修改正式版云端词表。
                let local_beta_id = existing_ids
                    .get(target_model)
                    .map(|v| v.trim().to_owned())
                    .filter(|v| is_nsh_beta_vocab_id_for(target_model, v));

                let cloud_ids = match api.list(prefix, false).await {
                    Ok(ids) => ids
                        .into_iter()
                        .filter(|id| is_nsh_beta_vocab_id_for(target_model, id))
                        .collect::<Vec<_>>(),
                    Err(err) => {
                        if let Some(id) = local_beta_id {
                            vocabulary_ids.insert(target_model.to_owned(), id);
                        }
                        failures.push(format!("{target_model}：核验测试版云端词表失败（{err}）"));
                        continue;
                    }
                };

                // 优先更新已确认归属当前账号/空间的本地测试版 ID；其次复用云端已有测试版 ID 防重试产生孤儿词表；最后才新建。
                let chosen_existing = local_beta_id
                    .as_deref()
                    .filter(|id| cloud_ids.iter().any(|c| c == id))
                    .map(str::to_owned)
                    .or_else(|| cloud_ids.first().cloned());

                let result = if let Some(target_id) = chosen_existing {
                    match api.update(&target_id, &prefs.hotwords).await {
                        Ok(()) => Ok(target_id),
                        Err(err) => {
                            // 词表确在云端，保留有效绑定以供下次重试，绝不盲目新建孤儿词表。
                            vocabulary_ids.insert(target_model.to_owned(), target_id);
                            Err(err)
                        }
                    }
                } else {
                    match api.create(target_model, prefix, &prefs.hotwords).await {
                        Ok(created_id) if is_nsh_beta_vocab_id_for(target_model, &created_id) => {
                            Ok(created_id)
                        }
                        Ok(created_id) => Err(format!(
                            "服务端返回的词表 ID「{created_id}」不符合测试版命名空间（{prefix}），已拒绝绑定"
                        )),
                        Err(err) => Err(err),
                    }
                };

                match result {
                    Ok(id) => {
                        vocabulary_ids.insert(target_model.to_owned(), id);
                    }
                    Err(err) => failures.push(format!("{target_model}：{err}")),
                }
            }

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
            for &(target_model, prefix) in NSH_BETA_VOCABULARY_TARGETS {
                let ids = match api.list(prefix, true).await {
                    Ok(ids) => {
                        list_ok = true;
                        ids.into_iter()
                            .filter(|id| is_nsh_beta_vocab_id_for(target_model, id))
                            .collect::<Vec<_>>()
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
                    match api.query(&vocab_id).await {
                        Ok(content) => hotwords = Some(content),
                        Err(err) => query_err = Some(err),
                    }
                }
                vocabulary_ids.insert(target_model.to_owned(), vocab_id);
            }
            let entries = match hotwords {
                Some(content) => content,
                None if found_any_id => {
                    return Err(query_err.unwrap_or_else(|| "查询热词列表内容失败".into()));
                }
                None if !list_ok => {
                    return Err(list_err.unwrap_or_else(|| "查询云端热词列表失败".into()));
                }
                None => return Err("云端未找到测试版独立命名空间下的热词列表".into()),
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
            api,
            existing_ids,
            "云端词表已清除",
            "清除云端词表失败",
        )
        .await),
    }
}

fn customization_op(task: crate::nsh_wire::CustomizationRequest) -> Result<(), String> {
    if task.product_id.trim() != crate::nsh_wire::NSH_PRODUCT_ID {
        return Err("云端热词同步请求缺少有效的原生测试版产品身份，已拒绝操作".into());
    }
    let key = Zeroizing::new(task.key);
    if let Some((plugin_id, digest)) = task.extension {
        let extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>> = task
            .extra_secrets
            .into_iter()
            .map(|(k, v)| (k, v.into_zeroizing()))
            .collect();
        let browser_session = task
            .browser_session
            .map(crate::nsh_wire::SecretString::into_zeroizing);
        let active = providers::plugin_package::native::open_customization(
            &plugin_id,
            &digest,
            &task.provider,
        )?;
        let mut profile = active.profile;
        let (keys, bound_spec) = bind_plugin_credentials(
            active.spec,
            &task.provider,
            key,
            extra_secrets,
            browser_session,
        )?;
        merge_non_sensitive_config(&mut profile.config, task.provider_config);
        let provider = providers::capabilities::customization_for_with_plugin(
            &profile,
            Some(bound_spec),
            keys,
        )
        .map_err(|e| e.to_string())?;
        let res = tauri::async_runtime::block_on(async {
            match task.op {
                crate::nsh_wire::CustomizationOp::Push { hotwords, .. } => {
                    let prefs = customization::normalize(&CustomizationPrefs {
                        hotwords: hotwords
                            .into_iter()
                            .map(|(text, weight)| HotwordEntry { text, weight })
                            .collect(),
                        context_template: String::new(),
                    });
                    if prefs.hotwords.is_empty() {
                        provider.clear_hotwords().await?;
                        Ok::<_, String>(crate::nsh_wire::CustomizationResult {
                            ok: true,
                            vocabulary_ids: Default::default(),
                            hotwords: None,
                            message: "热词已清空，云端词表同步清除".into(),
                        })
                    } else {
                        let count = prefs.hotwords.len();
                        provider.set_hotwords(&prefs.hotwords).await?;
                        Ok(crate::nsh_wire::CustomizationResult {
                            ok: true,
                            vocabulary_ids: Default::default(),
                            hotwords: None,
                            message: format!("已同步 {count} 条热词"),
                        })
                    }
                }
                crate::nsh_wire::CustomizationOp::Pull => {
                    let entries = provider.get_hotwords().await?;
                    let normalized = customization::normalize(&CustomizationPrefs {
                        hotwords: entries,
                        context_template: String::new(),
                    });
                    let words = normalized
                        .hotwords
                        .into_iter()
                        .map(|h| (h.text, h.weight))
                        .collect();
                    Ok(crate::nsh_wire::CustomizationResult {
                        ok: true,
                        vocabulary_ids: Default::default(),
                        hotwords: Some(words),
                        message: "获取热词完成".into(),
                    })
                }
                crate::nsh_wire::CustomizationOp::Clear { .. } => {
                    provider.clear_hotwords().await?;
                    Ok(crate::nsh_wire::CustomizationResult {
                        ok: true,
                        vocabulary_ids: Default::default(),
                        hotwords: None,
                        message: "云端词表已清除".into(),
                    })
                }
            }
        })?;
        return send(Reply::Customization(res));
    }
    if task.provider != providers::BAILIAN_PROVIDER_ID {
        return Err("暂不支持该供应商的云端词表同步".into());
    }
    if key.trim().is_empty() {
        return Err("请先配置阿里云百炼 API Key".into());
    }
    let api = BailianNshVocabApi { key: &key };
    let result = tauri::async_runtime::block_on(execute_customization(&api, task.op))?;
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
        AcpRequest::Daemon => acp_daemon_op(),
    }
}

fn acp_daemon_op() -> Result<(), String> {
    use crate::nsh_wire::AcpDaemonInput;
    use providers::acp::{
        AcpImageInput, AcpPermissionMode, AcpPromptInput, AcpResumeSession, AcpRuntime,
        AcpStreamEvent,
    };
    let runtime = Arc::new(AcpRuntime::default());
    let pending: Arc<
        std::sync::Mutex<
            std::collections::HashMap<String, (String, tokio::sync::oneshot::Sender<bool>)>,
        >,
    > = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let active_cancels: Arc<
        std::sync::Mutex<std::collections::HashMap<String, tokio_util::sync::CancellationToken>>,
    > = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let stdout_lock = Arc::new(std::sync::Mutex::new(()));
    let send_locked = {
        let lock = stdout_lock.clone();
        move |reply: Reply| {
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            send(reply)
        }
    };
    enum DaemonCmd {
        Prompt {
            req_id: String,
            req: crate::nsh_wire::AcpPromptRequest,
            cancel: tokio_util::sync::CancellationToken,
        },
        CloseSession(String),
        SetKeepLoaded {
            id: String,
            keep_loaded: bool,
        },
        Invalidate(String),
    }

    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<DaemonCmd>();
    let shutting_down = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_stdin = shutting_down.clone();
    let pending_stdin = pending.clone();
    let cancel_stdin = active_cancels.clone();
    std::thread::Builder::new()
        .name("nsh-acp-daemon-stdin".into())
        .spawn(move || {
            let mut reader = io::stdin().lock();
            loop {
                let mut len = [0u8; 4];
                if reader.read_exact(&mut len).is_err() {
                    break;
                }
                let n = u32::from_le_bytes(len) as usize;
                if n == 0 || n > MAX_HEADER as usize {
                    break;
                }
                let mut buf = vec![0u8; n];
                if reader.read_exact(&mut buf).is_err() {
                    break;
                }
                match serde_json::from_slice::<AcpDaemonInput>(&buf) {
                    Ok(AcpDaemonInput::Prompt(req)) => {
                        let req_id = if req.request_id.trim().is_empty() {
                            uuid::Uuid::new_v4().to_string()
                        } else {
                            req.request_id.clone()
                        };
                        let cancel = tokio_util::sync::CancellationToken::new();
                        if let Ok(mut map) = cancel_stdin.lock() {
                            map.insert(req_id.clone(), cancel.clone());
                        }
                        if cmd_tx
                            .send(DaemonCmd::Prompt {
                                req_id: req_id.clone(),
                                req,
                                cancel,
                            })
                            .is_err()
                        {
                            if let Ok(mut map) = cancel_stdin.lock() {
                                map.remove(&req_id);
                            }
                        }
                    }
                    Ok(AcpDaemonInput::Permission(decision)) => {
                        if let Ok(mut map) = pending_stdin.lock() {
                            if let Some((_, tx)) = map.remove(&decision.request_id) {
                                let _ = tx.send(decision.allow);
                            }
                        }
                    }
                    Ok(AcpDaemonInput::Cancel { request_id }) => {
                        if request_id.trim().is_empty() {
                            if let Ok(map) = cancel_stdin.lock() {
                                for tok in map.values() {
                                    tok.cancel();
                                }
                            }
                            if let Ok(mut map) = pending_stdin.lock() {
                                map.clear();
                            }
                        } else {
                            if let Ok(map) = cancel_stdin.lock() {
                                if let Some(tok) = map.get(&request_id) {
                                    tok.cancel();
                                }
                            }
                            if let Ok(mut map) = pending_stdin.lock() {
                                map.retain(|_, (owner, _)| owner != &request_id);
                            }
                        }
                    }
                    Ok(AcpDaemonInput::CloseSession(key)) => {
                        let _ = cmd_tx.send(DaemonCmd::CloseSession(key));
                    }
                    Ok(AcpDaemonInput::SetKeepLoaded { id, keep_loaded }) => {
                        let _ = cmd_tx.send(DaemonCmd::SetKeepLoaded { id, keep_loaded });
                    }
                    Ok(AcpDaemonInput::Invalidate(id)) => {
                        let _ = cmd_tx.send(DaemonCmd::Invalidate(id));
                    }
                    Err(_) => {}
                }
            }
            shutdown_stdin.store(true, std::sync::atomic::Ordering::Release);
            if let Ok(map) = cancel_stdin.lock() {
                for tok in map.values() {
                    tok.cancel();
                }
            }
            if let Ok(mut map) = pending_stdin.lock() {
                map.clear();
            }
        })
        .map_err(|_| "无法启动 ACP 常驻通道监听")?;

    send_locked(Reply::Ready)?;
    tauri::async_runtime::block_on(async {
        let mut reclaim = tokio::time::interval(Duration::from_secs(30));
        loop {
            tokio::select! {
                _ = reclaim.tick() => {
                    runtime.reclaim_idle();
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else { break; };
                    if shutting_down.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    let (req_id, req, cancel) = match cmd {
                        DaemonCmd::CloseSession(key) => {
                            runtime.close_session_by_key(&key);
                            continue;
                        }
                        DaemonCmd::SetKeepLoaded { id, keep_loaded } => {
                            runtime.set_provider_keep_loaded(&id, keep_loaded);
                            continue;
                        }
                        DaemonCmd::Invalidate(id) => {
                            runtime.invalidate_provider(&id);
                            continue;
                        }
                        DaemonCmd::Prompt { req_id, req, cancel } => (req_id, req, cancel),
                    };
                    if cancel.is_cancelled() {
                        if let Ok(mut map) = active_cancels.lock() {
                            map.remove(&req_id);
                        }
                        continue;
                    }
                    let emit = {
                        let lock = stdout_lock.clone();
                        let rid = req_id.clone();
                        move |inner: Reply| {
                            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = send(Reply::AcpEvent {
                                request_id: rid.clone(),
                                inner: Box::new(inner),
                            });
                        }
                    };
                    let profile = match acp_wire_to_profile(req.profile) {
                        Ok(p) => p,
                        Err(e) => {
                            if let Ok(mut map) = active_cancels.lock() {
                                map.remove(&req_id);
                            }
                            emit(Reply::Error(e));
                            continue;
                        }
                    };
                    if req.model.trim().is_empty() {
                        if let Ok(mut map) = active_cancels.lock() {
                            map.remove(&req_id);
                        }
                        emit(Reply::Error("请先选择 ACP Agent 模型".into()));
                        continue;
                    }
                    let permission_mode = AcpPermissionMode::from_str_lossy(&req.permission_mode);
                    let images: Vec<AcpImageInput> = req
                        .images
                        .iter()
                        .filter_map(|url| AcpImageInput::from_data_url(url))
                        .collect();
                    let workspace_dir = req
                        .workspace_dir
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(std::path::PathBuf::from);
                    let resume_session = match (
                        req.resume_session_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                        req.resume_cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                        req.resume_permission_mode.as_deref(),
                        req.resume_allow_web,
                    ) {
                        (Some(sid), Some(cwd), Some(saved_mode), Some(saved_web)) => Some(AcpResumeSession {
                            session_id: sid.to_owned(),
                            cwd: cwd.to_owned(),
                            permission_mode: AcpPermissionMode::from_str_lossy(saved_mode),
                            allow_web: saved_web,
                        }),
                        _ => None,
                    };
                    let reuse_session_key = req
                        .reuse_session_key
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let input = AcpPromptInput {
                        system_prompt: req.system_prompt,
                        user_prompt: req.user_prompt,
                        images,
                        history_prefix: req.history_prefix,
                        model: req.model.trim().to_owned(),
                        reasoning_effort: req.reasoning_effort.trim().to_owned(),
                        permission_mode,
                        allow_web: req.allow_web,
                        workspace_dir,
                        reuse_session_key,
                        resume_session,
                    };
                    let rt_task = runtime.clone();
                    let cancels_task = active_cancels.clone();
                    let pending_task = pending.clone();
                    let lock_task = stdout_lock.clone();
                    tokio::spawn(async move {
                        let emit_stream = {
                            let lock = lock_task.clone();
                            let rid = req_id.clone();
                            move |inner: Reply| {
                                let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                                let _ = send(Reply::AcpEvent {
                                    request_id: rid.clone(),
                                    inner: Box::new(inner),
                                });
                            }
                        };
                        let pending_cb = pending_task.clone();
                        let rid_perm = req_id.clone();
                        let emit_perm = emit_stream.clone();
                        let res = rt_task
                            .run_prompt(
                                &profile,
                                input,
                                cancel,
                                move |event| match event {
                                    AcpStreamEvent::TextDelta(text) => {
                                        if !text.is_empty() {
                                            emit_stream(Reply::LlmDelta {
                                                text,
                                                reasoning: String::new(),
                                            });
                                        }
                                    }
                                    AcpStreamEvent::ThoughtDelta(reasoning) => {
                                        if !reasoning.is_empty() {
                                            emit_stream(Reply::LlmDelta {
                                                text: String::new(),
                                                reasoning,
                                            });
                                        }
                                    }
                                    AcpStreamEvent::ToolStep(step) => {
                                        emit_stream(Reply::AcpToolStep {
                                            id: step.id,
                                            title: step.title,
                                            status: step.status,
                                        });
                                    }
                                },
                                move |prompt| {
                                    let id = prompt.request_id.clone();
                                    if let Ok(mut map) = pending_cb.lock() {
                                        map.insert(id.clone(), (rid_perm.clone(), prompt.decision));
                                    }
                                    emit_perm(Reply::AcpPermissionRequest {
                                        request_id: id,
                                        title: prompt.title,
                                        detail: prompt.detail,
                                    });
                                },
                            )
                            .await;
                        if let Ok(mut map) = cancels_task.lock() {
                            map.remove(&req_id);
                        }
                        if let Ok(mut map) = pending_task.lock() {
                            map.retain(|_, (owner, _)| owner != &req_id);
                        }
                        if !profile.keep_loaded {
                            rt_task.reclaim_idle();
                        }
                        let final_reply = match res {
                            Ok(done) => Reply::LlmDone {
                                output: done.output,
                                reasoning: done.reasoning,
                                session_id: (!done.session_id.trim().is_empty())
                                    .then_some(done.session_id),
                                cwd: (!done.cwd.trim().is_empty()).then_some(done.cwd),
                                prompt_tokens: None,
                                output_tokens: None,
                                reasoning_tokens: None,
                                runtime_start_ms: None,
                                http_ms: None,
                            },
                            Err(e) => Reply::Error(e),
                        };
                        let _guard = lock_task.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = send(Reply::AcpEvent {
                            request_id: req_id,
                            inner: Box::new(final_reply),
                        });
                    });
                }
            }
        }
    });
    runtime.shutdown_all_blocking();
    Ok(())
}

fn normalize_custom_sdk_base_url(raw: &str) -> String {
    let mut base = raw.trim().trim_end_matches('/');
    for suffix in ["/chat/completions", "/completions"] {
        if let Some(stripped) = base.strip_suffix(suffix) {
            base = stripped.trim_end_matches('/');
            break;
        }
    }
    base.to_owned()
}

fn sdk_llm_profile_for(adapter: &str, endpoint: Option<&str>) -> Result<ProviderProfile, String> {
    if adapter == "custom" {
        let ep = endpoint
            .map(normalize_custom_sdk_base_url)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "自定义大模型缺少接口地址".to_owned())?;
        return Ok(ProviderProfile {
            id: "llm-custom".into(),
            kind: "llm:custom".into(),
            display_name: "custom".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: false,
            config: serde_json::json!({ "endpoint": ep }),
            config_fields: Vec::new(),
            actions: Vec::new(),
        });
    }
    if adapter == "anthropic" {
        return Ok(ProviderProfile {
            id: "llm-anthropic".into(),
            kind: "llm:anthropic".into(),
            display_name: "Anthropic".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: false,
            config: serde_json::json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        });
    }
    sdk_llm_profile(adapter)
}

fn sdk_llm_profile(adapter: &str) -> Result<ProviderProfile, String> {
    match adapter {
        "bailian" => Ok(providers::bailian_profile()),
        "volcengine" => Ok(providers::volcengine_profile()),
        "siliconflow" => Ok(providers::siliconflow_profile()),
        "groq" => Ok(providers::groq_llm_profile()),
        // Anthropic 走 /v1/messages 原生直连（当前 SDK 轻量入口拒绝 anthropic-messages）。
        "deepseek" | "mimo" | "bigmodel" | "minimax" | "gemini" | "openai" | "kimi" | "ppio"
        | "open_router" => Ok(ProviderProfile {
            id: format!("llm-{adapter}"),
            kind: format!("llm:{adapter}"),
            display_name: adapter.to_owned(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: false,
            config: serde_json::json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        }),
        _ => Err(format!("不支持的 SDK 大模型供应商：{adapter}")),
    }
}

fn parse_sdk_reasoning(raw: &str) -> Option<serde_json::Value> {
    match raw.trim() {
        // 默认（空串）与显式关闭一致下发 enabled: false，避免省略字段时供应商/SDK 默认开启思考。
        "" | "zero" | "off" | "none" => Some(serde_json::json!({ "enabled": false })),
        "minimal" | "low" => Some(serde_json::json!({ "enabled": true, "effort": "low" })),
        "med" | "medium" => Some(serde_json::json!({ "enabled": true, "effort": "medium" })),
        "high" => Some(serde_json::json!({ "enabled": true, "effort": "high" })),
        "extra" | "extra_high" | "extra-high" | "xhigh" => {
            Some(serde_json::json!({ "enabled": true, "effort": "xhigh" }))
        }
        "max" => Some(serde_json::json!({ "enabled": true, "effort": "max" })),
        _ => None,
    }
}

fn build_sdk_llm_payload(
    profile: &ProviderProfile,
    model: &str,
    system: &str,
    user: &str,
    images: &[String],
    reasoning: &str,
    web_search: bool,
) -> Result<(String, Option<String>, serde_json::Value), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("请先设置模型名称".into());
    }
    let (provider_id, base_url) = providers::sdk_llm_endpoint(profile)?;
    let mut messages = Vec::new();
    if !system.trim().is_empty() {
        messages.push(serde_json::json!({ "role": "system", "content": system }));
    }
    let inline_images: Vec<&str> = images
        .iter()
        .map(String::as_str)
        .filter(|url| url.starts_with("data:image/") && url.len() <= 12 * 1024 * 1024)
        .collect();
    if inline_images.is_empty() {
        messages.push(serde_json::json!({ "role": "user", "content": user }));
    } else {
        let mut parts = vec![serde_json::json!({ "type": "text", "text": user })];
        for url in inline_images {
            parts.push(serde_json::json!({
                "type": "image_url",
                "imageUrl": { "url": url, "detail": "auto" }
            }));
        }
        messages.push(serde_json::json!({ "role": "user", "content": parts }));
    }
    let mut request = serde_json::json!({
        "providerId": provider_id,
        "modelId": model,
        "messages": messages,
        "temperature": providers::DEFAULT_LLM_TEMPERATURE,
    });
    if let Some(url) = &base_url {
        request["baseUrl"] = serde_json::json!(url);
    }
    if let Some(r) = parse_sdk_reasoning(reasoning) {
        request["reasoning"] = r;
    }
    if web_search {
        request["webSearch"] = serde_json::json!(true);
        if profile.kind == "llm:deepseek" && model == "deepseek-v4-pro" {
            request["apiProtocol"] = serde_json::json!("openai-responses");
        } else if profile.kind == "llm:mimo" {
            request["apiProtocol"] = serde_json::json!("openai-compatible");
        }
    }
    Ok((provider_id, base_url, request))
}

fn build_plugin_llm_payload(
    provider_id: &str,
    capability: &providers::plugin_capability::PluginCapabilityManifest,
    system: &str,
    user: &str,
    images: &[String],
    reasoning: &str,
    web_search: bool,
) -> Result<(bool, serde_json::Value), String> {
    let model = capability.model_id.trim();
    if model.is_empty() {
        return Err("插件模型名称为空".into());
    }
    let mut messages = Vec::new();
    if !system.trim().is_empty() {
        messages.push(serde_json::json!({ "role": "system", "content": system }));
    }
    let supports_vision = capability
        .accepted_input_kinds
        .iter()
        .any(|k| k == "image");
    let inline_images: Vec<&str> = if supports_vision {
        images
            .iter()
            .map(String::as_str)
            .filter(|url| url.starts_with("data:image/") && url.len() <= 12 * 1024 * 1024)
            .collect()
    } else {
        Vec::new()
    };
    if inline_images.is_empty() {
        messages.push(serde_json::json!({ "role": "user", "content": user }));
    } else {
        let mut parts = vec![serde_json::json!({ "type": "text", "text": user })];
        for url in inline_images {
            parts.push(serde_json::json!({
                "type": "image_url",
                "imageUrl": { "url": url, "detail": "auto" }
            }));
        }
        messages.push(serde_json::json!({ "role": "user", "content": parts }));
    }
    let supports_reasoning = capability.features.iter().any(|f| f == "reasoning");
    let supports_web_search = capability.features.iter().any(|f| f == "web-search");
    let streaming = capability
        .execution_modes
        .iter()
        .any(|m| m == "event-stream");
    let mut request = serde_json::json!({
        "providerId": provider_id,
        "modelId": model,
        "messages": messages,
        "temperature": providers::DEFAULT_LLM_TEMPERATURE,
        "policy": { "maxTokens": 4096 },
    });
    if supports_reasoning {
        if let Some(r) = parse_sdk_reasoning(reasoning) {
            request["reasoning"] = r;
        }
    }
    if web_search && supports_web_search {
        request["webSearch"] = serde_json::Value::Bool(true);
    }
    Ok((streaming, request))
}

fn consume_sdk_llm_event(ev: &serde_json::Value, output: &mut String, reasoning: &mut String) {
    if ev.get("event").is_some()
        && ev
            .get("type")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|t| t != "llm")
    {
        return;
    }
    let ev = ev.get("event").unwrap_or(ev);
    match ev
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
    {
        "Token" => {
            let d = ev
                .get("data")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if !d.is_empty() {
                output.push_str(d);
                let _ = send(Reply::LlmDelta {
                    text: d.to_owned(),
                    reasoning: String::new(),
                });
            }
        }
        "ReasoningToken" => {
            let d = ev
                .get("data")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if !d.is_empty() {
                reasoning.push_str(d);
                let _ = send(Reply::LlmDelta {
                    text: String::new(),
                    reasoning: d.to_owned(),
                });
            }
        }
        _ => {}
    }
}

fn extract_usage_tokens(value: &serde_json::Value) -> (Option<u64>, Option<u64>, Option<u64>) {
    let usage = value.get("usage");
    let prompt_tokens = usage.and_then(|u| {
        u.get("inputTokens")
            .or_else(|| u.get("promptTokens"))
            .or_else(|| u.get("prompt_tokens"))
            .and_then(serde_json::Value::as_u64)
    });
    let output_tokens = usage.and_then(|u| {
        u.get("outputTokens")
            .or_else(|| u.get("completionTokens"))
            .or_else(|| u.get("completion_tokens"))
            .and_then(serde_json::Value::as_u64)
    });
    let reasoning_tokens = usage.and_then(|u| {
        u.get("reasoningTokens")
            .or_else(|| u.get("reasoning_tokens"))
            .or_else(|| u.pointer("/completion_tokens_details/reasoning_tokens"))
            .or_else(|| u.pointer("/output_tokens_details/reasoning_tokens"))
            .or_else(|| u.pointer("/output_tokens_details/thinking_tokens"))
            .and_then(serde_json::Value::as_u64)
    });
    (prompt_tokens, output_tokens, reasoning_tokens)
}

fn sdk_llm_op(mut task: crate::nsh_wire::SdkLlmRequest) -> Result<(), String> {
    let key = Zeroizing::new(std::mem::take(&mut task.key));
    if key.trim().is_empty() {
        return Err("请重新填写 API Key".into());
    }
    let adapter = task.adapter.trim();
    if adapter == "anthropic" {
        return Err("Anthropic 聊天不支持 SDK 轻量通道".into());
    }
    let mut profile = sdk_llm_profile_for(adapter, task.endpoint.as_deref())?;
    if profile.id == providers::BAILIAN_PROVIDER_ID {
        if let Some(ws) = task
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("workspaceId".into(), serde_json::json!(ws));
            }
        }
    }
    let (provider_id, base_url, payload) = build_sdk_llm_payload(
        &profile,
        &task.model,
        &task.system,
        &task.user,
        &task.images,
        &task.reasoning,
        task.web_search,
    )?;
    let scope = BuiltinSdkScope::llm(&profile, &provider_id, base_url.as_deref())?;
    let key_field = providers::llm_api_key_field(&profile);
    let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(vec![(
        CredentialKey::provider(&profile.id, &key_field)?,
        key,
    )])));
    let cancelled = Arc::new(crate::cancellation::CancellationFlag::new(false));
    let cancel_reader = cancelled.clone();
    std::thread::Builder::new()
        .name("nsh-llm-lifetime".into())
        .spawn(move || {
            let _ = io::stdin().read(&mut [0u8; 1]);
            cancel_reader.store(true, std::sync::atomic::Ordering::Release);
        })
        .map_err(|_| "无法监听大模型会话")?;

    let request_id = format!("nsh-llm-{}", uuid::Uuid::new_v4());
    let streaming = !task.non_stream;
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(128);
    let worker_cancelled = cancelled.clone();
    let worker_req_id = request_id.clone();
    let mut task_rx = providers::plugin_runtime::spawn_js_worker("nsh-sdk-llm", move || {
        let rt_started = std::time::Instant::now();
        let runtime = BuiltinSdkRuntime::create_with_event_sender(
            &profile,
            keys,
            scope,
            worker_req_id.clone(),
            worker_cancelled,
            std::collections::HashMap::new(),
            streaming.then_some(event_tx),
        )?;
        let runtime_start_ms = rt_started.elapsed().as_millis() as u64;
        let http_started = std::time::Instant::now();
        let value = runtime.run_llm(payload, &worker_req_id, streaming, Duration::from_secs(180))?;
        let http_ms = http_started.elapsed().as_millis() as u64;
        Ok::<_, String>((value, runtime_start_ms, http_ms))
    })?;

    let (
        output,
        reasoning,
        prompt_tokens,
        output_tokens,
        reasoning_tokens,
        runtime_start_ms,
        http_ms,
    ) = tauri::async_runtime::block_on(async {
        let mut output = String::new();
        let mut reasoning = String::new();
        let mut event_rx_open = streaming;
        loop {
            tokio::select! {
                maybe_ev = event_rx.recv(), if event_rx_open => {
                    match maybe_ev {
                        Some(ev) => consume_sdk_llm_event(&ev, &mut output, &mut reasoning),
                        None => event_rx_open = false,
                    }
                }
                res = &mut task_rx => {
                    while let Ok(ev) = event_rx.try_recv() {
                        consume_sdk_llm_event(&ev, &mut output, &mut reasoning);
                    }
                    let (value, runtime_start_ms, http_ms) = res
                        .map_err(|_| "大语言模型工作线程退出".to_owned())??;
                    if output.is_empty() {
                        if let Some(text) = value.get("output").and_then(serde_json::Value::as_str) {
                            output.push_str(text);
                        }
                    }
                    if reasoning.is_empty() {
                        if let Some(r) = value.get("reasoningOutput").and_then(serde_json::Value::as_str) {
                            reasoning.push_str(r);
                        }
                    }
                    let (prompt_tokens, output_tokens, reasoning_tokens) = extract_usage_tokens(&value);
                    return Ok::<_, String>((
                        output,
                        reasoning,
                        prompt_tokens,
                        output_tokens,
                        reasoning_tokens,
                        runtime_start_ms,
                        http_ms,
                    ));
                }
            }
        }
    })?;
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    if output.trim().is_empty() {
        return Err("模型未返回文本".into());
    }
    send(Reply::LlmDone {
        output,
        reasoning,
        session_id: None,
        cwd: None,
        prompt_tokens,
        output_tokens,
        reasoning_tokens,
        runtime_start_ms: Some(runtime_start_ms),
        http_ms: Some(http_ms),
    })
}

fn discover_llm_op(req: crate::nsh_wire::DiscoverLlmRequest) -> Result<(), String> {
    const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(20);
    match req {
        crate::nsh_wire::DiscoverLlmRequest::DiscoverBuiltinLlm {
            adapter,
            key,
            endpoint,
            workspace_id,
        } => {
            let key = key.into_zeroizing();
            if key.trim().is_empty() {
                return Err("请先填写 API Key".into());
            }
            let mut profile = sdk_llm_profile_for(adapter.trim(), endpoint.as_deref())?;
            if profile.id == providers::BAILIAN_PROVIDER_ID {
                if let Some(ws) = workspace_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(obj) = profile.config.as_object_mut() {
                        obj.insert("workspaceId".into(), serde_json::json!(ws));
                    }
                }
            }
            let (provider_id, base_url) = providers::sdk_llm_endpoint(&profile)?;
            let scope = BuiltinSdkScope::llm(&profile, &provider_id, base_url.as_deref())?;
            let key_field = providers::llm_api_key_field(&profile);
            let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(vec![(
                CredentialKey::provider(&profile.id, &key_field)?,
                key,
            )])));
            let cancelled = Arc::new(crate::cancellation::CancellationFlag::new(false));
            let request_id = format!("nsh-llm-discovery-{}", uuid::Uuid::new_v4());
            let task_rx = providers::plugin_runtime::spawn_js_worker(
                "nsh-builtin-llm-discovery",
                move || {
                    let runtime = BuiltinSdkRuntime::create(
                        &profile,
                        keys,
                        scope,
                        request_id,
                        cancelled,
                        std::collections::HashMap::new(),
                    )?;
                    runtime.discover_llm(&provider_id, base_url.as_deref(), DISCOVERY_TIMEOUT)
                },
            )?;
            let value = tauri::async_runtime::block_on(task_rx)
                .map_err(|e| format!("模型发现工作线程失败：{e}"))?
                .map_err(|e| format!("获取模型列表失败：{e}"))?;
            let names: Vec<String> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item.get("modelId").and_then(serde_json::Value::as_str))
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            send(Reply::DiscoveredModels(names))
        }
        crate::nsh_wire::DiscoverLlmRequest::DiscoverPluginLlm {
            plugin_id,
            digest,
            provider,
            model,
            key,
            extra_secrets,
            browser_session,
            provider_config,
        } => {
            let key = key.into_zeroizing();
            let extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>> = extra_secrets
                .into_iter()
                .map(|(k, v)| (k, v.into_zeroizing()))
                .collect();
            let browser_session =
                browser_session.map(crate::nsh_wire::SecretString::into_zeroizing);
            let active =
                providers::plugin_package::native::open_llm(&plugin_id, &digest, &provider, &model)?;
            if !active.capability.model_discovery {
                return send(Reply::DiscoveredModels(active.declared));
            }
            let mut profile = active.profile;
            let (_keys, bound_spec) = bind_plugin_credentials(
                active.spec,
                &provider,
                key,
                extra_secrets,
                browser_session,
            )?;
            merge_non_sensitive_config(&mut profile.config, provider_config);
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("model".into(), serde_json::Value::String(model));
            }
            let request_id = format!("nsh-plugin-llm-discovery-{}", uuid::Uuid::new_v4());
            let module_id = active.capability.module_id;
            let declared = active.declared;
            let task_rx = providers::plugin_runtime::spawn_js_worker(
                "nsh-plugin-llm-discovery",
                move || {
                    let runtime = providers::plugin_runtime::create_plugin_llm_runtime(
                        bound_spec,
                        &profile,
                        &request_id,
                        DISCOVERY_TIMEOUT,
                        Arc::new(crate::cancellation::CancellationFlag::new(false)),
                        None,
                    )?;
                    runtime.discover_llm(&module_id, &request_id, DISCOVERY_TIMEOUT)
                },
            )?;
            let value = tauri::async_runtime::block_on(task_rx)
                .map_err(|e| format!("插件 LLM 模型发现工作线程失败：{e}"))??;
            let names: Vec<String> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item.get("modelId").and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .collect();
            if let Some(undeclared) = names.iter().find(|name| !declared.contains(name)) {
                return Err(format!(
                    "插件模型发现返回未静态注册的模型 {undeclared}；Plugin API v5 要求先声明对应 module"
                ));
            }
            send(Reply::DiscoveredModels(names))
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

#[cfg(any(windows, test))]
fn wire_to_ime_settings(w: crate::nsh_wire::ImeWireSettings) -> crate::state::ImeSettings {
    use crate::state::ImeRankingMode;
    let ranking_mode = match w.ranking_mode.trim() {
        "basic" => ImeRankingMode::Basic,
        "sayit" => ImeRankingMode::Sayit,
        "hybrid" => ImeRankingMode::Hybrid,
        _ => ImeRankingMode::Msime,
    };
    crate::state::ImeSettings {
        enabled: w.enabled,
        schema_id: crate::state::DEFAULT_IME_SCHEMA_ID.to_string(),
        shuangpin_scheme: w.shuangpin_schema,
        learning_enabled: w.learning_enabled,
        autocorrect_enabled: w.autocorrect_enabled,
        fuzzy_pinyin: w.fuzzy_pinyin,
        shift_toggle_en: w.shift_toggle_en,
        page_size: w.page_size,
        screen_hotwords_enabled: w.screen_hotwords_enabled,
        ranking_mode,
        ai_completion_enabled: false,
        ai_correction_enabled: w.ai_correction_enabled,
        grammar_model_enabled: false,
    }
    .normalized()
}

#[cfg(any(windows, test))]
fn wire_to_ime_snippets(
    items: Vec<crate::nsh_wire::ImeWireSnippet>,
) -> Vec<crate::ime::session::ImeSnippetEntry> {
    let pinyin = crate::application::snippets::shared_pinyin_table();
    let guard = pinyin.read().ok();
    items
        .into_iter()
        .filter(|s| !s.content.is_empty())
        .map(|s| {
            let shortcut_code =
                crate::application::snippets::normalize_shortcut_code(&s.shortcut_code);
            let mut trigger_pinyins = Vec::new();
            let mut trigger_initials = Vec::new();
            if let Some(table) = guard.as_deref() {
                for raw in
                    std::iter::once(s.trigger.as_str()).chain(s.aliases.iter().map(String::as_str))
                {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(py) = table.encode_term(trimmed) {
                        if !trigger_pinyins.contains(&py) {
                            trigger_pinyins.push(py);
                        }
                    }
                    if let Some(init) = table.encode_initials(trimmed) {
                        if init.len() >= 2 && !trigger_initials.contains(&init) {
                            trigger_initials.push(init);
                        }
                    }
                }
            }
            crate::ime::session::ImeSnippetEntry {
                trigger: s.trigger.trim().to_string(),
                shortcut_code,
                trigger_pinyins,
                trigger_initials,
                content: s.content,
            }
        })
        .collect()
}

#[cfg(any(windows, test))]
fn make_overlay_look(dark: bool, accent: u32, bg: u32) -> sayit_overlay_core::look::Look {
    use sayit_overlay_core::look::{Look, Tone};
    let mut look = Look::WINDOWS_LEGACY;
    let rgb = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    look.theme.tone = if dark { Tone::Dark } else { Tone::Light };
    look.theme.accent = rgb(accent);
    look.theme.custom_background = Some(rgb(bg));
    look
}

#[cfg(windows)]
fn ime_op(op: crate::nsh_wire::ImeRequest) -> Result<(), String> {
    use crate::ime::{
        dictionary, installer_windows, ipc_windows, msime::MsimeEngine,
        session::{CandidateUiUpdate, SessionManager},
    };
    use crate::nsh_wire::{ImeControl, ImeEvent, ImeRequest};

    match op {
        ImeRequest::Register {
            product_id,
            data_root,
        } => {
            installer_windows::ensure_nsh_ime_isolated(&product_id, Some(&data_root))?;
            if !data_root.is_absolute() {
                return Err("输入法数据目录必须为绝对路径".into());
            }
            let _ = send(Reply::Ime(ImeEvent::Progress {
                phase: "downloading".into(),
                filename: "sayit-tsf".into(),
                downloaded: 0,
                total: 0,
            }));
            let cache_dir = tauri::async_runtime::block_on(
                installer_windows::ensure_tsf_dlls_cached_in(&data_root, |p| {
                    let _ = send(Reply::Ime(ImeEvent::Progress {
                        phase: "downloading".into(),
                        filename: p.filename,
                        downloaded: p.downloaded_bytes,
                        total: p.total_bytes,
                    }));
                }),
            )?;
            tauri::async_runtime::block_on(dictionary::ensure_dictionary_ready_in(
                &data_root,
                |p| {
                    let _ = send(Reply::Ime(ImeEvent::Progress {
                        phase: "downloading".into(),
                        filename: p.filename,
                        downloaded: p.downloaded_bytes,
                        total: p.total_bytes,
                    }));
                },
            ))?;
            let _ = send(Reply::Ime(ImeEvent::Progress {
                phase: "registering".into(),
                filename: String::new(),
                downloaded: 0,
                total: 0,
            }));
            installer_windows::invoke_elevated_register(&cache_dir)?;
            send(Reply::Ime(ImeEvent::Done {
                registered: installer_windows::is_tsf_registered(),
            }))
        }
        ImeRequest::Unregister { product_id } => {
            installer_windows::ensure_nsh_ime_isolated(&product_id, None)?;
            if installer_windows::is_tsf_registered() {
                let _ = send(Reply::Ime(ImeEvent::Progress {
                    phase: "unregistering".into(),
                    filename: String::new(),
                    downloaded: 0,
                    total: 0,
                }));
                installer_windows::invoke_elevated_unregister()?;
            }
            send(Reply::Ime(ImeEvent::Done {
                registered: installer_windows::is_tsf_registered(),
            }))
        }
        ImeRequest::Serve {
            product_id,
            data_root,
            settings,
            snippets,
            dark,
            accent,
            bg,
        } => {
            installer_windows::ensure_nsh_ime_isolated(&product_id, Some(&data_root))?;
            if !data_root.is_absolute() {
                return Err("输入法数据目录必须为绝对路径".into());
            }
            if !installer_windows::is_tsf_registered() {
                return Err("系统输入法尚未注册，请先开启以完成注册".into());
            }
            let manifest = dictionary::load_ime_pack_manifest()?;
            let dirs = dictionary::default_ime_dirs(&data_root)?;
            if !dictionary::dictionary_ready(&dirs, &manifest.components.dictionary) {
                tauri::async_runtime::block_on(dictionary::ensure_dictionary_ready_in(
                    &data_root,
                    |p| {
                        let _ = send(Reply::Ime(ImeEvent::Progress {
                            phase: "downloading".into(),
                            filename: p.filename,
                            downloaded: p.downloaded_bytes,
                            total: p.total_bytes,
                        }));
                    },
                ))?;
            }
            if let Ok(readings) =
                crate::ime::hotword_extractor::PinyinTable::load_from_resources(&dirs.resources)
            {
                crate::application::snippets::refresh_shared_pinyin(readings);
            }
            let ime_settings = wire_to_ime_settings(settings);
            let engine = Arc::new(MsimeEngine::open(dirs, ime_settings.clone(), |app_name| {
                crate::active_app_context::is_blocked_app_name(app_name, &[])
            })?);
            let sessions = Arc::new(SessionManager::default());
            sessions.set_settings(ime_settings.clone());
            sessions.set_snippets(wire_to_ime_snippets(snippets));
            sessions.set_engine(engine.clone());

            let neural_io = Arc::new(tokio::sync::Mutex::new(()));
            let mut neural_cancel: Option<tokio_util::sync::CancellationToken> = None;
            let trigger_neural = |settings: &crate::state::ImeSettings,
                                  cancel_slot: &mut Option<tokio_util::sync::CancellationToken>| {
                if let Some(prev) = cancel_slot.take() {
                    prev.cancel();
                }
                if !settings.enabled || !settings.ranking_mode.uses_msime() {
                    let _ = send(Reply::Ime(ImeEvent::NeuralStatus {
                        tier: None,
                        error: None,
                    }));
                    return;
                }
                if let Some(Ok(tier)) = engine.model_status() {
                    let _ = send(Reply::Ime(ImeEvent::NeuralStatus {
                        tier: Some(tier.to_string()),
                        error: None,
                    }));
                    return;
                }
                let token = tokio_util::sync::CancellationToken::new();
                *cancel_slot = Some(token.clone());
                let root_clone = data_root.clone();
                let engine_clone = engine.clone();
                let io_lock = neural_io.clone();
                tauri::async_runtime::spawn(async move {
                    let _guard = io_lock.lock().await;
                    if token.is_cancelled() {
                        return;
                    }
                    let result = crate::ime::neural::Model::prepare_in(&root_clone, &token).await;
                    if token.is_cancelled() {
                        return;
                    }
                    let (tier, error) = match &result {
                        Ok(model) => (Some(model.tier.to_string()), None),
                        Err(err) => (None, Some(err.clone())),
                    };
                    engine_clone.set_model(result);
                    let _ = send(Reply::Ime(ImeEvent::NeuralStatus { tier, error }));
                });
            };

            crate::desktop::native_common::native_overlay_set_look(make_overlay_look(
                dark, accent, bg,
            ));
            let sessions_for_action = sessions.clone();
            crate::desktop::native_candidate::set_action_handler(Some(Arc::new(move |action| {
                sessions_for_action.handle_candidate_bar_action(action);
            })));
            sessions.set_candidate_observer(Some(Arc::new(move |update| match update {
                CandidateUiUpdate::Sync {
                    response,
                    caret,
                    ai_hint,
                } => crate::desktop::native_candidate::sync_candidate_bar(
                    &response, caret, ai_hint,
                ),
                CandidateUiUpdate::MoveCaret(rect) => {
                    crate::desktop::native_candidate::move_candidate_bar_caret(rect);
                }
                CandidateUiUpdate::Hide => {
                    crate::desktop::native_candidate::hide_candidate_bar();
                }
            })));
            sessions.set_enabled(true);
            let server = ipc_windows::IpcServerHandle::start(sessions.clone())?;
            let pipe_name = server.pipe_name().to_string();
            send(Reply::Ime(ImeEvent::Ready { pipe_name }))?;
            trigger_neural(&ime_settings, &mut neural_cancel);

            // 主循环持续接收父进程发来的配置/短语/主题热更新帧，直到父进程关闭 stdin（停用或退出）。
            let mut reader = io::stdin().lock();
            loop {
                let mut len = [0u8; 4];
                if reader.read_exact(&mut len).is_err() {
                    break;
                }
                let n = u32::from_le_bytes(len) as usize;
                if n == 0 || n > 1024 * 1024 {
                    break;
                }
                let mut buf = vec![0u8; n];
                if reader.read_exact(&mut buf).is_err() {
                    break;
                }
                if let Ok(ctrl) = serde_json::from_slice::<ImeControl>(&buf) {
                    match ctrl {
                        ImeControl::UpdateSettings(next) => {
                            let normalized = wire_to_ime_settings(next);
                            sessions.set_settings(normalized.clone());
                            let _ = engine.reconfigure(normalized.clone());
                            trigger_neural(&normalized, &mut neural_cancel);
                        }
                        ImeControl::UpdateSnippets(items) => {
                            sessions.set_snippets(wire_to_ime_snippets(items));
                        }
                        ImeControl::SetLook { dark, accent, bg } => {
                            crate::desktop::native_common::native_overlay_set_look(
                                make_overlay_look(dark, accent, bg),
                            );
                        }
                    }
                }
            }

            if let Some(prev) = neural_cancel.take() {
                prev.cancel();
            }
            sessions.set_enabled(false);
            server.stop_sync();
            sessions.set_candidate_observer(None);
            crate::desktop::native_candidate::set_action_handler(None);
            crate::desktop::native_candidate::hide_candidate_bar();
            engine.release();
            Ok(())
        }
    }
}

#[cfg(not(windows))]
fn ime_op(_: crate::nsh_wire::ImeRequest) -> Result<(), String> {
    Err("当前平台暂不支持 Windows TSF 输入法运行时".into())
}

fn validate_nsh_updates_dir(updates_dir: &std::path::Path) -> Result<(), String> {
    if !updates_dir.is_absolute() {
        return Err("更新缓存目录必须为绝对路径".into());
    }
    let touches_prod = updates_dir.components().any(|comp| {
        if let std::path::Component::Normal(seg) = comp {
            let text = seg.to_string_lossy();
            text.eq_ignore_ascii_case("SayItData")
                || text.eq_ignore_ascii_case(crate::nsh_wire::PRODUCT_ID_PRODUCTION)
        } else {
            false
        }
    });
    if touches_prod {
        return Err("原生测试版更新缓存目录不得指向正式版目录".into());
    }
    Ok(())
}

fn updater_op(op: crate::nsh_wire::UpdaterRequest) -> Result<(), String> {
    use crate::application::updater::{
        self, AvailableUpdate, StandaloneCheckOutcome, UpdateProductPolicy,
    };
    use crate::nsh_wire::{UpdaterReply, UpdaterRequest, WireAvailableUpdate};

    let to_wire = |product_id: &str, channel: &str, a: AvailableUpdate| WireAvailableUpdate {
        product_id: product_id.to_owned(),
        channel: channel.to_owned(),
        version: a.version,
        tag: a.tag,
        pub_date: a.pub_date,
        prerelease: a.prerelease,
        notes: a.notes,
        release_url: a.release_url,
        filename: a.filename,
        size_bytes: a.size_bytes,
        sha256: a.sha256,
        urls: a.urls,
    };
    let from_wire = |w: WireAvailableUpdate| AvailableUpdate {
        version: w.version,
        tag: w.tag,
        pub_date: w.pub_date,
        prerelease: w.prerelease,
        notes: w.notes,
        release_url: w.release_url,
        filename: w.filename,
        size_bytes: w.size_bytes,
        sha256: w.sha256,
        urls: w.urls,
    };

    match op {
        UpdaterRequest::Check {
            product_id,
            current_version,
            channel,
            updates_dir,
        } => {
            let policy = UpdateProductPolicy::for_nsh_worker(&product_id)?;
            validate_nsh_updates_dir(&updates_dir)?;
            if !policy.install_supported {
                return send(Reply::Updater(UpdaterReply::Disabled {
                    reason: crate::nsh_wire::NSH_UPDATER_DISABLED_REASON.into(),
                }));
            }
            let effective_ch = channel
                .as_deref()
                .unwrap_or(crate::nsh_wire::NSH_UPDATER_CHANNEL)
                .to_owned();
            let outcome = tauri::async_runtime::block_on(updater::check_for_updates_standalone(
                &policy,
                &current_version,
                Some(&effective_ch),
                &updates_dir,
            ))?;
            match outcome {
                StandaloneCheckOutcome::UpToDate { source } => {
                    send(Reply::Updater(UpdaterReply::UpToDate { source }))
                }
                StandaloneCheckOutcome::Available {
                    source,
                    available,
                    ready_path,
                } => send(Reply::Updater(UpdaterReply::Available {
                    source,
                    available: to_wire(policy.product_id, &effective_ch, available),
                    ready_path,
                })),
            }
        }
        UpdaterRequest::Download {
            product_id,
            available,
            updates_dir,
        } => {
            let policy = UpdateProductPolicy::for_nsh_worker(&product_id)?;
            validate_nsh_updates_dir(&updates_dir)?;
            if available.product_id != policy.product_id {
                return Err(format!(
                    "待下载安装包归属产品（{}）与当前产品（{}）不一致，已拒绝下载",
                    available.product_id, policy.product_id
                ));
            }
            updater::validate_channel_for_product(&available.channel, &policy)?;
            if !policy.install_supported {
                return Err(crate::nsh_wire::NSH_UPDATER_DISABLED_REASON.into());
            }
            let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
            let cancel_reader = cancel.clone();
            std::thread::Builder::new()
                .name("nsh-updater-cancel".into())
                .spawn(move || {
                    let _ = io::stdin().read(&mut [0u8; 1]);
                    cancel_reader.store(true, std::sync::atomic::Ordering::Release);
                })
                .map_err(|_| "无法监听下载取消通道")?;
            let avail = from_wire(available);
            let path = tauri::async_runtime::block_on(updater::download_update_standalone(
                &policy,
                &avail,
                &updates_dir,
                &cancel,
                |downloaded, total| {
                    let _ = send(Reply::Updater(UpdaterReply::Progress { downloaded, total }));
                },
            ))?;
            send(Reply::Updater(UpdaterReply::Ready { path }))
        }
        UpdaterRequest::Install {
            product_id,
            updates_dir,
            filename,
            size_bytes,
            sha256,
        } => {
            let policy = UpdateProductPolicy::for_nsh_worker(&product_id)?;
            validate_nsh_updates_dir(&updates_dir)?;
            if !policy.install_supported {
                return Err(crate::nsh_wire::NSH_UPDATER_DISABLED_REASON.into());
            }
            updater::verify_and_launch_installer_for_product(
                &policy,
                &updates_dir,
                &filename,
                size_bytes,
                &sha256,
            )?;
            send(Reply::Updater(UpdaterReply::Launched))
        }
    }
}

fn browser_login_op(req: crate::nsh_wire::BrowserLoginRequest) -> Result<(), String> {
    use tauri::Manager;
    let (_spec, browser, webview_dir) =
        providers::plugin_package::native::open_browser_login(&req.id, &req.digest, &req.provider)?;
    let browser_for_setup = browser.clone();
    let silent_refresh = req.silent_refresh;
    let app = tauri::Builder::default()
        .setup(move |app| {
            let window = crate::application::plugin_management::build_login_window_in(
                app.handle(),
                "plugin-login",
                webview_dir,
                &browser_for_setup,
                !silent_refresh,
            )
            .map_err(std::io::Error::other)?;
            if silent_refresh {
                let app_handle = app.handle().clone();
                let browser_sync = browser_for_setup.clone();
                // 挂到主事件循环启动后再触发后台同步与退出，避免 app.run() 尚未进入事件循环前调用 exit(0) 丢失退出信号。
                app.handle()
                    .run_on_main_thread(move || {
                        let app_handle_worker = app_handle.clone();
                        if let Err(err) = std::thread::Builder::new()
                            .name("nsh-plugin-silent-sync".into())
                            .spawn(move || {
                                let res = if let Some(win) =
                                    app_handle_worker.get_webview_window("plugin-login")
                                {
                                    tauri::async_runtime::block_on(
                                        crate::application::plugin_management::refresh_browser_session_silent_in(
                                            &win,
                                            &browser_sync,
                                        ),
                                    )
                                } else {
                                    Err("后台登录窗口初始化失败".into())
                                };
                                match res {
                                    Ok((cookie_count, mut session_val)) => {
                                        let session_json =
                                            crate::nsh_wire::SecretString::new(session_val.to_string());
                                        zeroize_json_strings(&mut session_val);
                                        let _ = send(Reply::BrowserSession {
                                            cookie_count,
                                            session_json,
                                        });
                                    }
                                    Err(err) => {
                                        let _ = send(Reply::Error(err));
                                    }
                                }
                                let exit_handle = app_handle_worker.clone();
                                let _ = app_handle_worker
                                    .run_on_main_thread(move || exit_handle.exit(0));
                            })
                        {
                            let _ = send(Reply::Error(err.to_string()));
                            app_handle.exit(0);
                        }
                    })
                    .map_err(std::io::Error::other)?;
                return Ok(());
            }
            let _ = send(Reply::Ready);
            let app_handle = app.handle().clone();
            let browser_sync = browser_for_setup.clone();
            std::thread::Builder::new()
                .name("nsh-plugin-login-stdin".into())
                .spawn(move || {
                    let mut reader = io::stdin().lock();
                    loop {
                        let mut len = [0u8; 4];
                        if reader.read_exact(&mut len).is_err() {
                            break;
                        }
                        let n = u32::from_le_bytes(len) as usize;
                        if n == 0 || n > 65536 {
                            break;
                        }
                        let mut buf = vec![0u8; n];
                        if reader.read_exact(&mut buf).is_err() {
                            break;
                        }
                        if buf.as_slice() == b"sync" {
                            let Some(win) = app_handle.get_webview_window("plugin-login") else {
                                let _ = send(Reply::Error("登录窗口已关闭，请重新打开登录窗口".into()));
                                break;
                            };
                            match tauri::async_runtime::block_on(
                                crate::application::plugin_management::capture_browser_session_cookies(
                                    &win,
                                    &browser_sync,
                                ),
                            ) {
                                Ok((cookie_count, mut session_val)) => {
                                    let session_json =
                                        crate::nsh_wire::SecretString::new(session_val.to_string());
                                    zeroize_json_strings(&mut session_val);
                                    let _ = send(Reply::BrowserSession {
                                        cookie_count,
                                        session_json,
                                    });
                                }
                                Err(err) => {
                                    let _ = send(Reply::Error(err));
                                }
                            }
                        } else if buf.as_slice() == b"focus" {
                            if let Some(win) = app_handle.get_webview_window("plugin-login") {
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        } else if buf.as_slice() == b"clear" {
                            if let Some(win) = app_handle.get_webview_window("plugin-login") {
                                let _ = win.clear_all_browsing_data();
                            }
                            let _ = send(Reply::Done);
                            break;
                        }
                    }
                    app_handle.exit(0);
                })
                .map_err(std::io::Error::other)?;

            let exit_handle = app.handle().clone();
            window.on_window_event(move |event| {
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    let _ = send(Reply::Done);
                    exit_handle.exit(0);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .map_err(|e| format!("初始化插件登录窗口失败：{e}"))?;
    app.run(|_, _| {});
    Ok(())
}

fn bind_plugin_credentials(
    spec: providers::plugin::PluginRuntimeSpec,
    provider: &str,
    key: Zeroizing<String>,
    extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>>,
    browser_session: Option<Zeroizing<String>>,
) -> Result<(CredentialStoreHandle, providers::plugin::PluginRuntimeSpec), String> {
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
    for field in spec.secret_fields.iter().skip(1) {
        if !extra_secrets
            .get(field)
            .is_some_and(|v| !v.trim().is_empty())
        {
            return Err(format!("请先配置插件密钥字段：{field}"));
        }
    }
    if spec.browser_session.is_some()
        && !browser_session
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
    {
        return Err("请先在插件页完成浏览器登录会话".into());
    }
    let mut scoped = Vec::new();
    let make_key = |field: &str| -> Result<CredentialKey, String> {
        match &spec.credential_provider_id {
            Some(shared) if spec.official_signed => CredentialKey::provider(shared, field),
            Some(_) => Err("插件不能使用内置供应商密钥".into()),
            None => CredentialKey::plugin(&spec.plugin_id, provider, field),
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
    if let Some(session_json) = browser_session.filter(|s| !s.trim().is_empty()) {
        let ck = CredentialKey::plugin_session(&spec.plugin_id)?;
        scoped.push((ck, session_json));
    }
    let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(scoped)));
    let bound_spec = spec.bind_credentials(keys.clone());
    Ok((keys, bound_spec))
}

fn ocr_op(req: crate::nsh_wire::OcrRequest) -> Result<(), String> {
    let crate::nsh_wire::OcrRequest::OcrRecognize {
        plugin_id,
        digest,
        provider,
        model,
        key,
        extra_secrets,
        browser_session,
        provider_config,
        image_bytes,
    } = req;
    let key = key.into_zeroizing();
    let extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>> = extra_secrets
        .into_iter()
        .map(|(k, v)| (k, v.into_zeroizing()))
        .collect();
    let browser_session = browser_session.map(crate::nsh_wire::SecretString::into_zeroizing);
    const MAX_OCR_IMAGE_BYTES: usize = 8 * 1024 * 1024;
    let len = image_bytes as usize;
    if len == 0 || len > MAX_OCR_IMAGE_BYTES {
        return Err("OCR 截图数据大小无效".into());
    }
    let mut png = vec![0u8; len];
    {
        let mut stdin = io::stdin().lock();
        let mut frame_hdr = [0u8; 4];
        stdin
            .read_exact(&mut frame_hdr)
            .map_err(|_| "读取 OCR 截图帧头失败")?;
        if u32::from_le_bytes(frame_hdr) != image_bytes {
            return Err("OCR 截图帧长度不匹配".into());
        }
        stdin
            .read_exact(&mut png)
            .map_err(|_| "读取 OCR 截图数据失败")?;
    }

    let plugin = providers::plugin_package::native::open(&plugin_id, &digest, &provider, &model)?;
    if plugin.model.category != "ocr" {
        return Err("插件模型用途不是屏幕文字识别".into());
    }
    plugin.spec.capability_id(&model, "ocr", false)?;
    let mut profile = plugin.profile;
    let (_keys, bound_spec) = bind_plugin_credentials(
        plugin.spec,
        &provider,
        key,
        extra_secrets,
        browser_session,
    )?;
    merge_non_sensitive_config(&mut profile.config, provider_config);
    profile
        .config
        .as_object_mut()
        .map(|m| m.insert("model".into(), serde_json::Value::String(model)));
    let ocr_provider = providers::capabilities::OcrProvider::Plugin {
        spec: bound_spec,
        profile,
    };
    let blocks = tauri::async_runtime::block_on(async {
        tokio::time::timeout(
            Duration::from_secs(15),
            ocr_provider.recognize(&png, "activeAppContext"),
        )
        .await
        .map_err(|_| "OCR 插件识别超时".to_owned())?
    })?;
    let wire_blocks = blocks
        .into_iter()
        .map(|b| crate::nsh_wire::WireOcrBlock {
            text: b.text,
            confidence: b.confidence,
            left: b.bounds.left,
            top: b.bounds.top,
            right: b.bounds.right,
            bottom: b.bounds.bottom,
        })
        .collect();
    send(Reply::OcrBlocks(wire_blocks))
}

fn plugin_llm_op(wire: crate::nsh_wire::PluginLlmWire) -> Result<(), String> {
    let crate::nsh_wire::PluginLlmWire::PluginLlm(task) = wire;
    let key = task.key.into_zeroizing();
    let extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>> = task
        .extra_secrets
        .into_iter()
        .map(|(k, v)| (k, v.into_zeroizing()))
        .collect();
    let browser_session = task
        .browser_session
        .map(crate::nsh_wire::SecretString::into_zeroizing);
    let active = providers::plugin_package::native::open_llm(
        &task.plugin_id,
        &task.digest,
        &task.provider,
        &task.model,
    )?;
    let (mut streaming, payload) = build_plugin_llm_payload(
        &active.profile.id,
        &active.capability,
        &task.system_prompt,
        &task.user_prompt,
        &task.images,
        &task.reasoning,
        task.web_search,
    )?;
    if task.non_stream {
        streaming = false;
    }
    let mut profile = active.profile;
    let (_keys, bound_spec) = bind_plugin_credentials(
        active.spec,
        &task.provider,
        key,
        extra_secrets,
        browser_session,
    )?;
    merge_non_sensitive_config(&mut profile.config, task.provider_config);
    if let Some(obj) = profile.config.as_object_mut() {
        obj.insert("model".into(), serde_json::Value::String(task.model));
    }

    let cancelled = Arc::new(crate::cancellation::CancellationFlag::new(false));
    let cancel_reader = cancelled.clone();
    std::thread::Builder::new()
        .name("nsh-plugin-llm-lifetime".into())
        .spawn(move || {
            let _ = io::stdin().read(&mut [0u8; 1]);
            cancel_reader.store(true, std::sync::atomic::Ordering::Release);
        })
        .map_err(|_| "无法监听插件大模型会话")?;

    let request_id = format!("nsh-plugin-llm-{}", uuid::Uuid::new_v4());
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(128);
    let worker_cancelled = cancelled.clone();
    let worker_req_id = request_id.clone();
    let module_id = active.capability.module_id;
    let sender = streaming.then_some(event_tx);
    let mut task_rx = providers::plugin_runtime::spawn_js_worker("nsh-plugin-llm", move || {
        let rt_started = std::time::Instant::now();
        let runtime = providers::plugin_runtime::create_plugin_llm_runtime(
            bound_spec,
            &profile,
            &worker_req_id,
            Duration::from_secs(180),
            worker_cancelled,
            sender,
        )?;
        let runtime_start_ms = rt_started.elapsed().as_millis() as u64;
        let http_started = std::time::Instant::now();
        let value = runtime.execute_llm(
            &module_id,
            &payload,
            &worker_req_id,
            streaming,
            Duration::from_secs(180),
        )?;
        let http_ms = http_started.elapsed().as_millis() as u64;
        Ok::<_, String>((value, runtime_start_ms, http_ms))
    })?;

    let (
        output,
        reasoning,
        prompt_tokens,
        output_tokens,
        reasoning_tokens,
        runtime_start_ms,
        http_ms,
    ) = tauri::async_runtime::block_on(async {
        let mut output = String::new();
        let mut reasoning = String::new();
        let mut event_rx_open = streaming;
        loop {
            tokio::select! {
                maybe_ev = event_rx.recv(), if event_rx_open => {
                    match maybe_ev {
                        Some(ev) => consume_sdk_llm_event(&ev, &mut output, &mut reasoning),
                        None => event_rx_open = false,
                    }
                }
                res = &mut task_rx => {
                    while let Ok(ev) = event_rx.try_recv() {
                        consume_sdk_llm_event(&ev, &mut output, &mut reasoning);
                    }
                    let (value, runtime_start_ms, http_ms) = res
                        .map_err(|_| "插件大语言模型工作线程退出".to_owned())??;
                    if output.is_empty() {
                        if let Some(text) = value.get("output").and_then(serde_json::Value::as_str) {
                            output.push_str(text);
                        }
                    }
                    if reasoning.is_empty() {
                        if let Some(r) = value.get("reasoningOutput").and_then(serde_json::Value::as_str) {
                            reasoning.push_str(r);
                        }
                    }
                    let (prompt_tokens, output_tokens, reasoning_tokens) = extract_usage_tokens(&value);
                    return Ok::<_, String>((
                        output,
                        reasoning,
                        prompt_tokens,
                        output_tokens,
                        reasoning_tokens,
                        runtime_start_ms,
                        http_ms,
                    ));
                }
            }
        }
    })?;
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    if output.trim().is_empty() {
        return Err("模型未返回文本".into());
    }
    send(Reply::LlmDone {
        output,
        reasoning,
        session_id: None,
        cwd: None,
        prompt_tokens,
        output_tokens,
        reasoning_tokens,
        runtime_start_ms: Some(runtime_start_ms),
        http_ms: Some(http_ms),
    })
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
        BrowserLogin(crate::nsh_wire::BrowserLoginRequest),
        Ocr(crate::nsh_wire::OcrRequest),
        DiscoverLlm(crate::nsh_wire::DiscoverLlmRequest),
        PluginLlm(crate::nsh_wire::PluginLlmWire),
        SdkLlm(crate::nsh_wire::SdkLlmRequest),
        Ime(crate::nsh_wire::ImeRequest),
        Updater(crate::nsh_wire::UpdaterRequest),
        Speech(Request),
        ReadAloud(crate::nsh_wire::ReadAloud),
        Customization(crate::nsh_wire::CustomizationRequest),
        Acp(crate::nsh_wire::AcpRequest),
        Packages(crate::nsh_wire::Packages),
    }
    let mut request = match serde_json::from_slice(&header).map_err(|_| "无效的工作任务")? {
        Command::BrowserLogin(req) => {
            drop(header);
            return browser_login_op(req);
        }
        Command::Ocr(req) => {
            drop(header);
            return ocr_op(req);
        }
        Command::DiscoverLlm(req) => {
            drop(header);
            return discover_llm_op(req);
        }
        Command::PluginLlm(req) => {
            drop(header);
            return plugin_llm_op(req);
        }
        Command::SdkLlm(task) => {
            drop(header);
            return sdk_llm_op(task);
        }
        Command::Ime(op) => {
            drop(header);
            return ime_op(op);
        }
        Command::Updater(op) => {
            drop(header);
            return updater_op(op);
        }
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
            let mut report = |percent: u8, message: String| {
                let _ = send(Reply::PackageProgress { percent, message });
            };
            return send(Reply::Packages(
                providers::plugin_package::native::run_with_progress(op, Some(&mut report))?,
            ));
        }
    };
    drop(header);
    let key = std::mem::take(&mut request.key).into_zeroizing();
    let extra_secrets: std::collections::BTreeMap<String, Zeroizing<String>> =
        std::mem::take(&mut request.extra_secrets)
            .into_iter()
            .map(|(k, v)| (k, v.into_zeroizing()))
            .collect();
    let browser_session =
        std::mem::take(&mut request.browser_session).map(crate::nsh_wire::SecretString::into_zeroizing);
    let provider_config = std::mem::take(&mut request.provider_config);
    let active = request
        .extension
        .as_ref()
        .map(|(id, digest)| {
            providers::plugin_package::native::open(id, digest, &request.provider, &request.model)
        })
        .transpose()?;
    #[cfg(target_os = "macos")]
    if active.is_none()
        && request.interpret.is_none()
        && request.translation.is_none()
        && request.audio.is_none()
        && request.provider == providers::apple_speech::PROVIDER_ID
    {
        run_apple_speech_realtime()?;
        return send(Reply::Done);
    }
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
        let (keys, bound) = bind_plugin_credentials(
            plugin.spec.clone(),
            &request.provider,
            key,
            extra_secrets,
            browser_session,
        )?;
        (keys, Some(bound))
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
        merge_non_sensitive_config(&mut cfg, provider_config);
        let beta_vocab_ids =
            crate::nsh_wire::filter_nsh_beta_vocab_ids(&request.bailian_vocab_ids);
        if let Some(obj) = cfg.as_object_mut() {
            obj.remove("vocabularyIds");
            if !beta_vocab_ids.is_empty() {
                obj.insert(
                    "vocabularyIds".into(),
                    serde_json::to_value(&beta_vocab_ids)
                        .map_err(|_| "热词词表配置无效")?,
                );
            }
        }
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
            .map_err(|e| {
                let msg = e.to_string();
                if msg.trim().is_empty() {
                    "同声传译失败，请检查插件、密钥、额度与网络".to_owned()
                } else {
                    msg
                }
            })?;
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
            if !limits.extensions.is_empty() {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .trim_start_matches('.');
                if ext.is_empty() {
                    return Err("该音频文件缺少扩展名，无法识别格式".into());
                }
                if !limits
                    .extensions
                    .iter()
                    .any(|s| s.trim_start_matches('.').eq_ignore_ascii_case(ext))
                {
                    return Err(format!("该模型不支持 .{ext} 格式音频"));
                }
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
        .map_err(|e| {
            let msg = e.to_string();
            if msg.trim().is_empty() {
                "云端转写失败，请检查密钥、额度、音频限制与网络".to_owned()
            } else {
                msg
            }
        })?;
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
            .map_err(|e| {
                let msg = e.to_string();
                if msg.trim().is_empty() {
                    "实时识别失败，请检查密钥、额度与网络".to_owned()
                } else {
                    msg
                }
            })?;
    }
    send(Reply::Done)
}

#[cfg(target_os = "macos")]
fn run_apple_speech_realtime() -> Result<(), String> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

    type DynReader = Box<dyn AsyncRead + Unpin + Send>;
    type DynWriter = Box<dyn AsyncWrite + Unpin + Send>;

    let mut capability = providers::apple_speech::refresh_status();
    if !capability.identity_valid {
        return Err(if capability.message.trim().is_empty() {
            "Apple 语音识别助手缺少 macOS 权限身份，请重新安装应用".into()
        } else {
            capability.message
        });
    }
    if !capability.available {
        return Err(if capability.message.trim().is_empty() {
            "当前设备或系统语言不支持 Apple 系统本地识别".into()
        } else {
            capability.message
        });
    }
    if matches!(capability.authorization.as_str(), "denied" | "restricted") {
        return Err(if capability.message.trim().is_empty() {
            "请在 macOS「系统设置 → 隐私与安全性 → 语音识别」中允许说吧!".into()
        } else {
            capability.message
        });
    }
    if !capability.installed {
        capability = tauri::async_runtime::block_on(providers::apple_speech::prepare())
            .map_err(|e| format!("准备 Apple 本地语音识别资源失败：{e}"))?;
    }
    if !capability.available || !capability.installed {
        return Err("macOS 未能准备当前系统语言的本地语音识别资源".into());
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
    std::thread::Builder::new()
        .name("nsh-apple-input".into())
        .spawn(move || {
            let mut reader = io::stdin().lock();
            loop {
                let mut len = [0u8; 4];
                if reader.read_exact(&mut len).is_err() {
                    break;
                }
                let n = u32::from_le_bytes(len) as usize;
                if n > 65536 || n % 2 != 0 {
                    break;
                }
                let mut frame = vec![0u8; n];
                if reader.read_exact(&mut frame).is_err()
                    || tx.blocking_send(frame).is_err()
                    || n == 0
                {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::block_on(async move {
        let (mut writer, mut lines, mut child, mut stderr): (
            Option<DynWriter>,
            tokio::io::Lines<tokio::io::BufReader<DynReader>>,
            Option<tokio::process::Child>,
            Option<tokio::process::ChildStderr>,
        ) = if providers::apple_speech::uses_development_bundle() {
            use std::os::unix::fs::PermissionsExt;
            let socket_dir =
                std::path::PathBuf::from(format!("/tmp/sayit-asr-{}", std::process::id()));
            std::fs::create_dir_all(&socket_dir)
                .map_err(|e| format!("创建 Apple 开发语音目录失败：{e}"))?;
            let _ = std::fs::set_permissions(&socket_dir, std::fs::Permissions::from_mode(0o700));
            let short_id = &uuid::Uuid::new_v4().simple().to_string()[..12];
            let socket_path = socket_dir.join(format!("{short_id}.sock"));
            let listener = tokio::net::UnixListener::bind(&socket_path)
                .map_err(|e| format!("创建 Apple 开发语音通道失败：{e}"))?;
            let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
            let bundle = providers::apple_speech::development_bundle_path();
            let output = tokio::process::Command::new("/usr/bin/open")
                .args(["-n", "-g"])
                .arg(&bundle)
                .args(["--args", "--socket"])
                .arg(&socket_path)
                .args(["--sample-rate", "16000"])
                .output()
                .await
                .map_err(|e| format!("启动 Apple 开发语音辅助进程失败：{e}"))?;
            if !output.status.success() {
                let _ = std::fs::remove_file(&socket_path);
                return Err(format!(
                    "启动 Apple 开发语音辅助进程失败：{}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            let accepted =
                tokio::time::timeout(Duration::from_secs(15), listener.accept()).await;
            let _ = std::fs::remove_file(&socket_path);
            let (stream, _) = accepted
                .map_err(|_| "等待 Apple 开发语音辅助进程连接超时".to_string())?
                .map_err(|e| format!("Apple 开发语音辅助进程连接失败：{e}"))?;
            if let Ok(cred) = stream.peer_cred() {
                unsafe extern "C" {
                    fn geteuid() -> u32;
                }
                let expected_uid = unsafe { geteuid() };
                if cred.uid() != expected_uid {
                    return Err("拒绝非当前用户的 Apple 开发语音连接".into());
                }
            }
            let (reader, writer) = stream.into_split();
            (
                Some(Box::new(writer) as DynWriter),
                tokio::io::BufReader::new(Box::new(reader) as DynReader).lines(),
                None,
                None,
            )
        } else {
            let mut cmd = providers::apple_speech::command(16000);
            let mut proc = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("启动 Apple 语音识别助手失败：{e}"))?;
            let w = proc
                .stdin
                .take()
                .ok_or_else(|| "Apple 语音识别标准输入不可用".to_string())?;
            let r = proc
                .stdout
                .take()
                .ok_or_else(|| "无法读取 Apple 语音识别输出".to_string())?;
            let err = proc.stderr.take();
            (
                Some(Box::new(w) as DynWriter),
                tokio::io::BufReader::new(Box::new(r) as DynReader).lines(),
                Some(proc),
                err,
            )
        };

        let mut opened = false;
        let res: Result<(), String> = loop {
            tokio::select! {
                frame = rx.recv(), if opened && writer.is_some() => match frame {
                    Some(bytes) if !bytes.is_empty() => {
                        let mut f32_bytes = Vec::with_capacity(bytes.len() * 2);
                        for chunk in bytes.chunks_exact(2) {
                            let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
                            f32_bytes.extend_from_slice(&sample.to_le_bytes());
                        }
                        if let Some(w) = writer.as_mut() {
                            if let Err(e) = w.write_all(&f32_bytes).await {
                                break Err(format!("发送音频到 Apple 本地识别失败：{e}"));
                            }
                        }
                    }
                    _ => {
                        if let Some(mut w) = writer.take() {
                            let _ = w.shutdown().await;
                        }
                    }
                },
                line = lines.next_line() => match line {
                    Ok(Some(raw)) => {
                        let Ok(ev) = serde_json::from_str::<serde_json::Value>(&raw) else {
                            continue;
                        };
                        match ev["kind"].as_str().unwrap_or_default() {
                            "opened" if !opened => {
                                opened = true;
                                if let Err(e) = send(Reply::Ready) {
                                    break Err(e);
                                }
                            }
                            "result" => {
                                let text = ev["text"].as_str().unwrap_or_default().to_owned();
                                if !text.is_empty() {
                                    let is_final = ev["final"].as_bool().unwrap_or(false);
                                    let reply = if is_final {
                                        Reply::Final(text)
                                    } else {
                                        Reply::Partial(text)
                                    };
                                    if let Err(e) = send(reply) {
                                        break Err(e);
                                    }
                                }
                            }
                            "finish" => break Ok(()),
                            "error" => {
                                let msg = ev["message"]
                                    .as_str()
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or("Apple 系统本地识别失败");
                                break Err(msg.to_owned());
                            }
                            _ => {}
                        }
                    }
                    Ok(None) => {
                        let mut err_buf = String::new();
                        if let Some(mut err_pipe) = stderr.take() {
                            let _ = err_pipe.read_to_string(&mut err_buf).await;
                        }
                        let detail = err_buf.trim();
                        if !detail.is_empty() {
                            break Err(format!("Apple 语音识别助手异常退出：{detail}"));
                        }
                        break Err("Apple 语音识别助手提前结束，未返回完成信号".into());
                    }
                    Err(e) => break Err(format!("读取 Apple 本地识别输出失败：{e}")),
                }
            }
        };
        if let Some(mut proc) = child.take() {
            let _ = proc.kill().await;
            let _ = proc.wait().await;
        }
        res
    })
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
    let mut last_keepalive = Instant::now();
    let event_error = |e: &serde_json::Value, fallback: &str| -> String {
        e.get("message")
            .and_then(serde_json::Value::as_str)
            .or_else(|| e.get("error").and_then(serde_json::Value::as_str))
            .or_else(|| {
                e.get("error")
                    .and_then(|err| err.get("message"))
                    .and_then(serde_json::Value::as_str)
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .to_owned()
    };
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
                    Some("error" | "finished") => {
                        return Err(event_error(e, "同传会话提前结束"));
                    }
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
                Some("error" | "completed" | "finished") => {
                    return Err(event_error(e, "会话提前结束"));
                }
                _ => {}
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("等待识别结果超时".into());
        }
        if last_keepalive.elapsed() >= Duration::from_secs(1) {
            match &runtime {
                Session::Connector(r) | Session::Interpreter(r) => {
                    let _ = r.refresh_deadline(Duration::from_secs(15));
                }
                Session::Builtin(r) => {
                    let _ = r.refresh_deadline(Duration::from_secs(15));
                }
            }
            last_keepalive = Instant::now();
        }
        let keepalive_wait = Duration::from_secs(1).saturating_sub(last_keepalive.elapsed());
        let frame = tauri::async_runtime::block_on(async {
            let mut keepalive = tokio::time::interval_at(
                tokio::time::Instant::now() + keepalive_wait,
                Duration::from_secs(1),
            );
            tokio::select! {
               input=rx.recv(),if deadline.is_none()=>Some(input),
               _=notify.notified()=>None,
               _=keepalive.tick(),if deadline.is_none()=>None,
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
            workspace_id: None,
            endpoint: None,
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
            key: Default::default(),
            extra_secrets: Default::default(),
            browser_session: None,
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
            acp_snapshot: None,
        })
        .is_ok());
        assert!(acp_wire_to_profile(crate::nsh_wire::AcpWireProfile {
            id: "bad".into(),
            kind: "llm:openai".into(),
            display_name: "Bad".into(),
            keep_loaded: false,
            command: String::new(),
            args: vec![],
            acp_snapshot: None,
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

    #[test]
    fn sdk_llm_payload_handles_multimodal_web_search_and_provider_protocols() {
        let ds = sdk_llm_profile("deepseek").unwrap();
        let (pid, _, payload) = build_sdk_llm_payload(
            &ds,
            "deepseek-v4-pro",
            "sys",
            "查一下天气",
            &[
                "data:image/png;base64,AAAA".into(),
                "https://evil.invalid/ssrf.png".into(),
            ],
            "high",
            true,
        )
        .unwrap();
        assert_eq!(pid, "deepseek");
        assert_eq!(payload["webSearch"], true);
        assert_eq!(payload["apiProtocol"], "openai-responses");
        assert_eq!(payload["reasoning"]["effort"], "high");
        let parts = payload["messages"][1]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(parts[1]["imageUrl"]["url"], "data:image/png;base64,AAAA");

        let mimo = sdk_llm_profile("mimo").unwrap();
        let (_, _, mimo_payload) =
            build_sdk_llm_payload(&mimo, "mimo-v2.6-flash", "", "hi", &[], "off", true).unwrap();
        assert_eq!(mimo_payload["apiProtocol"], "openai-compatible");
        assert_eq!(mimo_payload["reasoning"]["enabled"], false);

        let volc = sdk_llm_profile("volcengine").unwrap();
        assert_eq!(providers::llm_api_key_field(&volc), "arkApiKey");

        let gemini = sdk_llm_profile("gemini").unwrap();
        let (gpid, _, gpayload) =
            build_sdk_llm_payload(&gemini, "gemini-3.5-flash", "", "hi", &[], "", true).unwrap();
        assert_eq!(gpid, "google-ai-studio");
        assert_eq!(gpayload["temperature"], providers::DEFAULT_LLM_TEMPERATURE);
        assert_eq!(gpayload["reasoning"], serde_json::json!({ "enabled": false }));

        let custom = sdk_llm_profile_for("custom", Some("https://llm.example.com/v1/chat/completions")).unwrap();
        assert_eq!(custom.config["endpoint"], "https://llm.example.com/v1");
        let (cpid, cbase, cpayload) =
            build_sdk_llm_payload(&custom, "my-model", "", "hi", &[], "", false).unwrap();
        assert_eq!(cpid, "custom");
        assert_eq!(cbase.as_deref(), Some("https://llm.example.com/v1"));
        assert_eq!(cpayload["temperature"], providers::DEFAULT_LLM_TEMPERATURE);

        let (pt, ot, rt) = extract_usage_tokens(&serde_json::json!({
            "usage": { "inputTokens": 12, "outputTokens": 34, "reasoningTokens": 9 }
        }));
        assert_eq!((pt, ot, rt), (Some(12), Some(34), Some(9)));

        assert!(sdk_llm_profile("anthropic").is_err());
        assert!(sdk_llm_profile("custom").is_err());
        assert!(sdk_llm_profile("unknown").is_err());
    }

    #[test]
    fn ime_updater_and_browser_login_wire_mappings_work() {
        let settings = wire_to_ime_settings(crate::nsh_wire::ImeWireSettings {
            enabled: true,
            shuangpin_schema: Some("double_pinyin_flypy".into()),
            page_size: 99,
            fuzzy_pinyin: true,
            shift_toggle_en: false,
            learning_enabled: true,
            autocorrect_enabled: false,
            screen_hotwords_enabled: true,
            ranking_mode: "hybrid".into(),
            ai_correction_enabled: true,
        });
        assert!(settings.enabled);
        assert_eq!(settings.page_size, 9);
        assert_eq!(
            settings.ranking_mode,
            crate::state::ImeRankingMode::Hybrid
        );
        assert_eq!(
            settings.shuangpin_scheme.as_deref(),
            Some("double_pinyin_flypy")
        );

        let snippets = wire_to_ime_snippets(vec![
            crate::nsh_wire::ImeWireSnippet {
                trigger: "公司地址".into(),
                aliases: vec!["地址".into()],
                shortcut_code: "GS_DZ!".into(),
                content: "北京市示例路 1 号".into(),
            },
            crate::nsh_wire::ImeWireSnippet {
                trigger: "空内容".into(),
                aliases: vec![],
                shortcut_code: String::new(),
                content: String::new(),
            },
        ]);
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].shortcut_code, "gsdz");
        assert!(!snippets[0].trigger_pinyins.is_empty());

        let look = make_overlay_look(true, 0x2563eb, 0x111114);
        assert_eq!(look.theme.accent, [0x25, 0x63, 0xeb]);
        assert_eq!(look.theme.custom_background, Some([0x11, 0x11, 0x14]));

        assert_eq!(
            normalize_deepseek_tts_endpoint("https://api.deepseek.com/v1/chat/completions")
                .as_deref(),
            Some("https://api.deepseek.com")
        );
        assert_eq!(
            normalize_deepseek_tts_endpoint("https://proxy.example.com/v1/").as_deref(),
            Some("https://proxy.example.com")
        );
        assert_eq!(normalize_deepseek_tts_endpoint("   "), None);
    }

    #[test]
    fn nsh_sdk_updater_and_ime_ops_enforce_production_isolation() {
        use crate::nsh_wire::{ImeRequest, UpdaterRequest, WireAvailableUpdate};
        let dir = std::env::temp_dir().join(format!("sayit-sdk-iso-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // P0-01: 拒绝正式版产品身份、正式版缓存目录、空通道以及未开通独立渠道的下载/安装（不泄漏取消线程）。
        assert!(updater_op(UpdaterRequest::Check {
            product_id: crate::nsh_wire::PRODUCT_ID_PRODUCTION.into(),
            current_version: "2.2.9".into(),
            channel: Some("stable".into()),
            updates_dir: dir.clone(),
        })
        .is_err());

        let prod_updates =
            std::path::PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit\updates");
        assert!(updater_op(UpdaterRequest::Check {
            product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
            current_version: "0.1.0-nsh-beta".into(),
            channel: Some(crate::nsh_wire::NSH_UPDATER_CHANNEL.into()),
            updates_dir: prod_updates,
        })
        .is_err());

        assert!(updater_op(UpdaterRequest::Download {
            product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
            available: WireAvailableUpdate {
                product_id: crate::nsh_wire::PRODUCT_ID_PRODUCTION.into(),
                channel: "stable".into(),
                version: "2.3.0".into(),
                filename: "SayIt_2.3.0_x64-setup.exe".into(),
                size_bytes: 128,
                sha256: "0".repeat(64),
                ..Default::default()
            },
            updates_dir: dir.clone(),
        })
        .is_err());

        assert!(updater_op(UpdaterRequest::Download {
            product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
            available: WireAvailableUpdate {
                product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
                channel: String::new(),
                version: "0.2.0-nsh-beta".into(),
                filename: "SayIt-NSH-Beta_0.2.0-nsh-beta_x64-setup.exe".into(),
                size_bytes: 128,
                sha256: "0".repeat(64),
                ..Default::default()
            },
            updates_dir: dir.clone(),
        })
        .is_err());

        assert!(updater_op(UpdaterRequest::Download {
            product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
            available: WireAvailableUpdate {
                product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
                channel: crate::nsh_wire::NSH_UPDATER_CHANNEL.into(),
                version: "0.2.0-nsh-beta".into(),
                filename: "SayIt-NSH-Beta_0.2.0-nsh-beta_x64-setup.exe".into(),
                size_bytes: 128,
                sha256: "0".repeat(64),
                ..Default::default()
            },
            updates_dir: dir.clone(),
        })
        .is_err());

        assert!(updater_op(UpdaterRequest::Install {
            product_id: crate::nsh_wire::NSH_PRODUCT_ID.into(),
            updates_dir: dir.clone(),
            filename: "SayIt_2.3.0_x64-setup.exe".into(),
            size_bytes: 128,
            sha256: "0".repeat(64),
        })
        .is_err());

        // P0-02: 拒绝所有会与正式版冲突的 TSF 系统注册、卸载与管道启动请求。
        assert!(ime_op(ImeRequest::Register {
            product_id: "com.henjicc.sayit.nshbeta".into(),
            data_root: dir.clone(),
        })
        .is_err());
        assert!(ime_op(ImeRequest::Unregister {
            product_id: "com.henjicc.sayit.nshbeta".into(),
        })
        .is_err());
        assert!(ime_op(ImeRequest::Serve {
            product_id: "com.henjicc.sayit.nshbeta".into(),
            data_root: dir.clone(),
            settings: Default::default(),
            snippets: vec![],
            dark: false,
            accent: 0x2563eb,
            bg: 0xffffff,
        })
        .is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn nsh_customization_isolates_beta_namespace_and_never_mutates_production_vocabs() {
        use crate::nsh_wire::{CustomizationOp, NSH_BETA_VOCABULARY_TARGETS};
        use std::cell::RefCell;

        struct FakeNshVocab {
            // (id, status, words)
            cloud: RefCell<Vec<(String, String, Vec<HotwordEntry>)>>,
            updated: RefCell<Vec<String>>,
            deleted: RefCell<Vec<String>>,
            created: RefCell<Vec<String>>,
            fail_update_id: RefCell<Option<String>>,
        }

        impl FakeNshVocab {
            fn new(seed: &[(&str, &str, &str)]) -> Self {
                let cloud = seed
                    .iter()
                    .map(|(id, status, word)| {
                        (
                            (*id).to_owned(),
                            (*status).to_owned(),
                            vec![HotwordEntry {
                                text: (*word).to_owned(),
                                weight: 4,
                            }],
                        )
                    })
                    .collect();
                Self {
                    cloud: RefCell::new(cloud),
                    updated: RefCell::new(Vec::new()),
                    deleted: RefCell::new(Vec::new()),
                    created: RefCell::new(Vec::new()),
                    fail_update_id: RefCell::new(None),
                }
            }
        }

        impl NshVocabularyApi for FakeNshVocab {
            async fn create(
                &self,
                _model: &str,
                prefix: &str,
                words: &[HotwordEntry],
            ) -> Result<String, String> {
                let n = self.created.borrow().len() + 1;
                let id = format!("vocab-{prefix}-{n}");
                self.created.borrow_mut().push(id.clone());
                self.cloud
                    .borrow_mut()
                    .push((id.clone(), "OK".into(), words.to_vec()));
                Ok(id)
            }
            async fn update(&self, id: &str, words: &[HotwordEntry]) -> Result<(), String> {
                if self.fail_update_id.borrow().as_deref() == Some(id) {
                    return Err("429 限流".into());
                }
                self.updated.borrow_mut().push(id.to_owned());
                if let Some(entry) = self.cloud.borrow_mut().iter_mut().find(|(cid, _, _)| cid == id)
                {
                    entry.2 = words.to_vec();
                    Ok(())
                } else {
                    Err("404 词表不存在".into())
                }
            }
            async fn delete(&self, id: &str) -> Result<(), String> {
                self.deleted.borrow_mut().push(id.to_owned());
                self.cloud.borrow_mut().retain(|(cid, _, _)| cid != id);
                Ok(())
            }
            async fn list(&self, prefix: &str, only_ok: bool) -> Result<Vec<String>, String> {
                let want = format!("vocab-{prefix}-");
                Ok(self
                    .cloud
                    .borrow()
                    .iter()
                    .filter(|(id, status, _)| {
                        id.starts_with(&want) && (!only_ok || status == "OK")
                    })
                    .map(|(id, _, _)| id.clone())
                    .collect())
            }
            async fn query(&self, id: &str) -> Result<Vec<HotwordEntry>, String> {
                self.cloud
                    .borrow()
                    .iter()
                    .find(|(cid, _, _)| cid == id)
                    .map(|(_, _, w)| w.clone())
                    .ok_or_else(|| "404 词表不存在".into())
            }
        }

        // 1. 测试版前缀必须与正式版 deskhwrl / deskhwfa 严格隔离且 <=10 位小写字母/数字。
        for (model, beta_prefix) in NSH_BETA_VOCABULARY_TARGETS {
            assert!(beta_prefix.len() <= 10);
            assert!(beta_prefix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
            for (prod_model, prod_prefix) in providers::alibabacloud::VOCABULARY_TARGETS {
                if model == prod_model {
                    assert_ne!(beta_prefix, prod_prefix);
                }
            }
        }

        // 2. 账号下只有正式版词表（vocab-deskhwrl / vocab-deskhwfa）时，Pull 不得认领正式版词表。
        let api = FakeNshVocab::new(&[
            ("vocab-deskhwrl-prod1", "OK", "正式版热词"),
            ("vocab-deskhwfa-prod2", "OK", "正式版热词"),
        ]);
        assert!(execute_customization(&api, CustomizationOp::Pull).await.is_err());

        // 3. 旧测试版保存了正式版共享前缀 ID：Push 必须忽略旧 ID、新建测试版词表，绝不修改正式版词表。
        let mut legacy_ids = std::collections::BTreeMap::new();
        legacy_ids.insert(
            "fun-asr-realtime-2026-02-28".into(),
            "vocab-deskhwrl-prod1".into(),
        );
        legacy_ids.insert("fun-asr".into(), "vocab-deskhwfa-prod2".into());
        let pushed = execute_customization(
            &api,
            CustomizationOp::Push {
                hotwords: vec![("测试版词".into(), 4)],
                existing_ids: legacy_ids.clone(),
            },
        )
        .await
        .unwrap();
        assert!(pushed.ok);
        assert!(api.updated.borrow().is_empty());
        assert_eq!(api.created.borrow().len(), 2);
        assert!(pushed.vocabulary_ids["fun-asr-realtime-2026-02-28"].starts_with("vocab-nshbhwrl-"));
        assert!(pushed.vocabulary_ids["fun-asr"].starts_with("vocab-nshbhwfa-"));

        // 4. 词表处于 DEPLOYING 状态时再次 Push，必须识别并复用（绝不因非 OK 状态重复创建孤儿词表）。
        for entry in api.cloud.borrow_mut().iter_mut() {
            if entry.0.starts_with("vocab-nshbhw") {
                entry.1 = "DEPLOYING".into();
            }
        }
        let retry_deploying = execute_customization(
            &api,
            CustomizationOp::Push {
                hotwords: vec![("测试版词二".into(), 5)],
                existing_ids: std::collections::BTreeMap::new(),
            },
        )
        .await
        .unwrap();
        assert!(retry_deploying.ok);
        assert_eq!(api.created.borrow().len(), 2, "DEPLOYING 期间不得创建重复孤儿词表");
        assert_eq!(retry_deploying.vocabulary_ids, pushed.vocabulary_ids);
        // Pull 只拉 OK 状态词表：DEPLOYING 时不认领正式版。
        assert!(execute_customization(&api, CustomizationOp::Pull).await.is_err());
        // 恢复为 OK 后 Pull 仅读取测试版热词。
        for entry in api.cloud.borrow_mut().iter_mut() {
            if entry.0.starts_with("vocab-nshbhw") {
                entry.1 = "OK".into();
            }
        }
        let pulled = execute_customization(&api, CustomizationOp::Pull)
            .await
            .unwrap();
        assert!(pulled.ok);
        assert_eq!(pulled.hotwords.unwrap()[0].0, "测试版词二");

        // 5. 瞬时更新失败保留原测试版绑定、不新建孤儿词表。
        *api.fail_update_id.borrow_mut() =
            Some(pushed.vocabulary_ids["fun-asr-realtime-2026-02-28"].clone());
        let failed = execute_customization(
            &api,
            CustomizationOp::Push {
                hotwords: vec![("新词".into(), 4)],
                existing_ids: pushed.vocabulary_ids.clone(),
            },
        )
        .await
        .unwrap();
        assert!(!failed.ok);
        assert_eq!(api.created.borrow().len(), 2);
        assert_eq!(
            failed.vocabulary_ids["fun-asr-realtime-2026-02-28"],
            pushed.vocabulary_ids["fun-asr-realtime-2026-02-28"]
        );
        *api.fail_update_id.borrow_mut() = None;

        // 6. Clear 传入旧测试版保存的正式版 ID + 处于 UNDEPLOYED 状态的测试版词表：清除全部测试版词表且绝不删正式版！
        for entry in api.cloud.borrow_mut().iter_mut() {
            if entry.0.starts_with("vocab-nshbhw") {
                entry.1 = "UNDEPLOYED".into();
            }
        }
        let cleared = execute_customization(
            &api,
            CustomizationOp::Clear {
                existing_ids: legacy_ids,
            },
        )
        .await
        .unwrap();
        assert!(cleared.ok);
        assert!(cleared.vocabulary_ids.is_empty());
        assert_eq!(api.deleted.borrow().len(), 2);
        assert!(
            api.deleted
                .borrow()
                .iter()
                .all(|id| id.starts_with("vocab-nshbhw")),
            "绝不得删除任何正式版词表：{:?}",
            api.deleted.borrow()
        );
        assert!(
            api.cloud
                .borrow()
                .iter()
                .any(|(id, _, _)| id == "vocab-deskhwrl-prod1"),
            "正式版云端词表必须完好无损"
        );

        // 7. 拒绝缺少或冒用正式版 product_id 的 customization_op 请求。
        assert!(customization_op(crate::nsh_wire::CustomizationRequest {
            product_id: crate::nsh_wire::PRODUCT_ID_PRODUCTION.into(),
            provider: providers::BAILIAN_PROVIDER_ID.into(),
            key: "sk-test".into(),
            extension: None,
            extra_secrets: Default::default(),
            browser_session: None,
            provider_config: Default::default(),
            op: CustomizationOp::Pull,
        })
        .is_err());
    }

    #[test]
    fn plugin_llm_payload_gates_vision_reasoning_and_web_search_by_manifest() {
        use providers::plugin_capability::PluginCapabilityManifest;

        let plain_cap = PluginCapabilityManifest {
            module_id: "demo.chat-basic".into(),
            kind: "llm".into(),
            provider_ids: vec!["demo".into()],
            model_id: "demo-text".into(),
            operations: vec!["chat".into()],
            features: Vec::new(),
            tags: Vec::new(),
            execution_modes: vec!["request-response".into()],
            accepted_input_kinds: vec!["text".into()],
            model_discovery: false,
            context_window: None,
            max_output_tokens: None,
            pricing: None,
        };
        let images = vec!["data:image/png;base64,iVBORw0KGgo=".to_owned()];

        // 未声明 image / reasoning / web-search 时：忽略截图、任何思考档位（含默认 low）与 webSearch 均不下发。
        for effort in ["zero", "low", "high"] {
            let (stream, req) = build_plugin_llm_payload(
                "demo",
                &plain_cap,
                "sys",
                "hello",
                &images,
                effort,
                true,
            )
            .unwrap();
            assert!(!stream);
            assert_eq!(req["messages"][1]["content"], serde_json::json!("hello"));
            assert!(req.get("reasoning").is_none());
            assert!(req.get("webSearch").is_none());
        }

        // 声明 image / reasoning / web-search / event-stream 时：开启多模态、思考关闭下发、webSearch=true 与流式。
        let rich_cap = PluginCapabilityManifest {
            module_id: "demo.chat-pro".into(),
            features: vec!["reasoning".into(), "web-search".into()],
            execution_modes: vec!["request-response".into(), "event-stream".into()],
            accepted_input_kinds: vec!["text".into(), "image".into()],
            ..plain_cap
        };
        let (stream, req) = build_plugin_llm_payload(
            "demo",
            &rich_cap,
            "sys",
            "hello",
            &images,
            "zero",
            true,
        )
        .unwrap();
        assert!(stream);
        assert!(req["messages"][1]["content"].is_array());
        assert_eq!(req["reasoning"], serde_json::json!({ "enabled": false }));
        assert_eq!(req["webSearch"], serde_json::json!(true));

        let (_, req_no_web) = build_plugin_llm_payload(
            "demo",
            &rich_cap,
            "sys",
            "hello",
            &[],
            "high",
            false,
        )
        .unwrap();
        assert!(req_no_web.get("webSearch").is_none());
        assert_eq!(
            req_no_web["reasoning"],
            serde_json::json!({ "enabled": true, "effort": "high" })
        );
    }
}
