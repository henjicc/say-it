#[cfg(target_os = "macos")]
mod apple_session;
mod local_session;
mod plugin_session;
pub(crate) mod sdk_session;
mod session_wait;
mod startup;
pub(crate) use startup::PreparedAsrStream;

use crate::commands::common::*;
use crate::prelude::*;
use crate::state::*;

/// 识别会话用的音频处理；开发者模式下按开关保存这条链路的录音。
/// 单通道降噪会显著拉高远场与低电平识别字错率，会话路径固定关闭，防止历史配置里残留开启态生效。
fn stream_dsp(params: Option<DspParams>, input_sample_rate: u32) -> StreamDsp {
    let mut effective = params.unwrap_or_default();
    effective.denoise_enabled = false;
    let mut dsp = StreamDsp::new(effective, input_sample_rate);
    dsp.record_for_dev();
    dsp
}

/// 模型是否在本机识别（模型包）。静音断流对它没有省流省钱的意义，断开只会让
/// 仍在加载或积压的会话被取消，已录的话随之丢失，因此调用方对本地模型不断流。
pub(crate) fn is_local_asr_model(state: &RuntimeState, model: &str) -> bool {
    state
        .plugin_registry
        .lock()
        .is_ok_and(|plugins| plugins.local_model_for_model(model).is_some())
}

pub(crate) async fn prepare_asr_stream_inner(
    app: tauri::AppHandle,
    state: &RuntimeState,
    provider_id: Option<String>,
    model_override: Option<String>,
    sample_rate: Option<u32>,
    params: Option<DspParams>,
) -> Result<PreparedAsrStream, String> {
    let provider_id = match provider_id {
        Some(provider_id) if !provider_id.trim().is_empty() => {
            resolve_provider_id(&state, "asr", Some(provider_id))?
        }
        _ => {
            let model_provider = model_override.as_deref().and_then(|model| {
                crate::providers::registry::model_info(model)
                    .map(|info| {
                        read_provider_settings(state)
                            .map(|settings| {
                                crate::providers::resolve_catalog_provider_id(
                                    &settings,
                                    &info.provider_id,
                                )
                            })
                            .unwrap_or_else(|_| info.provider_id.clone())
                    })
                    .or_else(|| {
                        state
                            .plugin_registry
                            .lock()
                            .ok()
                            .and_then(|plugins| plugins.provider_id_for_model(model))
                    })
            });
            resolve_provider_id(&state, "asr", model_provider)?
        }
    };
    let profile = provider_profile_for_execution(&state, &provider_id)?;
    if profile.kind == crate::providers::apple_speech::PROVIDER_KIND {
        let model = model_override
            .filter(|model| !model.trim().is_empty())
            .ok_or_else(|| "Apple 本地语音识别必须指定模型".to_string())?;
        #[cfg(target_os = "macos")]
        return apple_session::start_apple_speech_stream(
            app,
            state,
            model,
            sample_rate.unwrap_or(48_000),
            params,
        )
        .await;
        #[cfg(not(target_os = "macos"))]
        return Err("Apple 系统本地识别仅支持 macOS".into());
    }
    let local_model = model_override.as_deref().and_then(|model| {
        state
            .plugin_registry
            .lock()
            .ok()
            .and_then(|plugins| plugins.local_model_for_model(model))
    });
    if let Some(local_model) = local_model {
        let model = model_override
            .filter(|model| !model.trim().is_empty())
            .ok_or_else(|| "本地识别必须指定模型".to_string())?;
        return local_session::start_local_asr_stream(
            app,
            state,
            local_model,
            model,
            sample_rate.unwrap_or(48_000),
            params,
        )
        .await;
    }
    crate::application::execution_mode::ensure_online_data_allowed(state, "实时语音识别")?;
    if let Some(route) = model_override
        .as_deref()
        .and_then(crate::providers::registry::builtin_sdk_asr_route)
    {
        if !crate::providers::builtin_asr_route_matches_profile(&route.provider_id, &profile) {
            return Err(format!(
                "模型 {} 属于供应商 {}，不能由 {} 执行",
                route.module_id, route.provider_id, profile.id
            ));
        }
        if !route.realtime {
            return Err(format!("模型 {} 不是实时识别模型", route.module_id));
        }
        let model = model_override
            .filter(|model| !model.trim().is_empty())
            .ok_or_else(|| "内置 SDK 实时识别必须指定模型".to_string())?;
        return sdk_session::start_sdk_stream(
            app,
            state,
            profile,
            model,
            route,
            sample_rate.unwrap_or(48_000),
            params,
        )
        .await;
    }
    let plugin = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?
        .runtime_for_provider(&provider_id)?
        .map(|spec| spec.bind_credentials(state.credentials.clone()));
    if let Some(plugin) = plugin {
        let model = model_override
            .filter(|model| !model.trim().is_empty())
            .ok_or_else(|| "插件实时识别必须指定模型".to_string())?;
        return plugin_session::start_plugin_asr_stream(
            app,
            state,
            plugin,
            profile,
            model,
            sample_rate.unwrap_or(48_000),
            params,
        )
        .await;
    }
    Err(format!(
        "实时识别供应商 {} 没有可注册的 SDK、插件或本地能力",
        profile.display_name
    ))
}

pub(crate) fn asr_stream_finish_inner(
    session_id: &str,
    state: &RuntimeState,
) -> Result<(), String> {
    let handle = state
        .asr_streams
        .lock()
        .map_err(|_| "ASR stream lock failed".to_string())?
        .get(session_id)
        .ok_or_else(|| "ASR stream not found".to_string())?
        .clone();
    handle.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_dsp_params_still_produce_realtime_pcm() {
        let mut dsp = stream_dsp(None, 48_000);
        let pcm = dsp.process(&vec![0.25; 4_800]);
        assert!(!pcm.is_empty());
    }
}

pub(crate) fn stop_asr_stream_inner(session_id: &str, state: &RuntimeState) -> Result<(), String> {
    let handle = state
        .asr_streams
        .lock()
        .map_err(|_| "ASR stream lock failed".to_string())?
        .remove(session_id);
    if let Some(handle) = handle {
        handle.stop();
    }
    Ok(())
}
