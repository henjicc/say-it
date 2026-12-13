use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::commands::audio::emit_asr_stream_event;
use crate::prelude::*;
use crate::providers::local_asr::{LocalAsrOutput, OfflineVadSession, OnlineSession};
use crate::providers::plugin::LocalModelSpec;
use crate::state::*;

pub(super) async fn start_local_asr_stream(
    app: tauri::AppHandle,
    state: &RuntimeState,
    spec: LocalModelSpec,
    model: String,
    input_sample_rate: u32,
    params: Option<DspParams>,
) -> Result<super::PreparedAsrStream, String> {
    let customization = crate::application::customization::resolve_for_model(state, &model);
    let itn_enabled = state
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| settings.dictation_prefs.get("localItnEnabled").and_then(|v| v.as_bool()))
        .unwrap_or(true);
    let session_id = Uuid::new_v4().to_string();
    let (handle, rx) = AsrStreamHandle::channel();
    let dynamic_vocab = handle.dynamic_vocabulary();
    let preview_stop = handle.preview_stop();
    state
        .asr_streams
        .lock()
        .map_err(|_| "ASR stream lock failed".to_string())?
        .insert(session_id.clone(), handle);

    let streams = state.asr_streams.clone();
    let task_id = session_id.clone();
    Ok(super::PreparedAsrStream::new(
        session_id,
        streams.clone(),
        move || {
            // 在调用方线程上登记，调用方紧接着发起的其他模型预载才一定排在它后面。
            let opening = crate::providers::local_asr::opening::begin();
            tauri::async_runtime::spawn_blocking(move || {
                run_local_session(
                    app,
                    task_id,
                    streams,
                    rx,
                    super::stream_dsp(params, input_sample_rate),
                    model,
                    spec,
                    customization,
                    dynamic_vocab,
                    preview_stop,
                    itn_enabled,
                    opening,
                );
            });
            Ok(())
        },
    ))
}

enum Session {
    Online(OnlineSession),
    Offline(OfflineVadSession),
}

fn run_local_session(
    app: tauri::AppHandle,
    session_id: String,
    streams: Arc<Mutex<HashMap<String, AsrStreamHandle>>>,
    mut rx: AsrStreamReceiver,
    mut dsp: StreamDsp,
    model: String,
    spec: LocalModelSpec,
    customization: crate::providers::RequestCustomization,
    dynamic_vocab: Arc<Mutex<Vec<String>>>,
    preview_stop: Arc<crate::cancellation::CancellationFlag>,
    itn_enabled: bool,
    opening: crate::providers::local_asr::opening::Opening,
) {
    if rx.is_cancelled() {
        if let Some(error) = rx.take_failure() {
            emit_asr_stream_event(&app, &session_id, "error", json!({ "message": error }));
        }
        cleanup_stream(&streams, &session_id);
        emit_asr_stream_event(
            &app,
            &session_id,
            "ended",
            json!({ "message": "ASR cancelled before initialization" }),
        );
        return;
    }
    let cancel = rx.cancellation_flag();
    let session = match spec.engine.as_str() {
        "sherpa-onnx-online" => OnlineSession::create_realtime(&spec, Some(&cancel)).map(Session::Online),
        "sherpa-onnx-offline" | "transcribe-cpp" => {
            OfflineVadSession::create_realtime(&spec, customization).map(|mut session| {
                session.set_dynamic_vocabulary(dynamic_vocab);
                session.set_preview_stop(preview_stop);
                Session::Offline(session)
            })
        }
        engine => Err(format!("模型引擎 {engine} 不支持本地 ASR 会话")),
    };
    drop(opening);
    let mut session = match session {
        Ok(session) => session,
        Err(error) => {
            let error = rx.take_failure().unwrap_or(error);
            emit_asr_stream_event(&app, &session_id, "error", json!({ "message": error }));
            cleanup_stream(&streams, &session_id);
            emit_asr_stream_event(
                &app,
                &session_id,
                "ended",
                json!({ "message": "ASR initialization failed" }),
            );
            return;
        }
    };
    if rx.is_cancelled() {
        if let Some(error) = rx.take_failure() {
            emit_asr_stream_event(&app, &session_id, "error", json!({ "message": error }));
        }
        cleanup_stream(&streams, &session_id);
        emit_asr_stream_event(
            &app,
            &session_id,
            "ended",
            json!({ "message": "ASR cancelled during initialization" }),
        );
        return;
    }
    emit_asr_stream_event(
        &app,
        &session_id,
        "opened",
        json!({
            "message": "Local ASR opened",
            "model": model,
            "pluginId": spec.plugin_id,
            "providerId": spec.provider_id
        }),
    );

    loop {
        match rx.blocking_recv() {
            Some(AsrStreamInput::RawF32(samples)) => {
                let pcm = dsp.process(&samples);
                if pcm.is_empty() {
                    continue;
                }
                let samples = pcm16_to_f32(&pcm);
                let result = match &mut session {
                    Session::Online(session) => session.accept(&samples, Some(&cancel)),
                    Session::Offline(session) => {
                        session.accept(&samples, Some(&cancel)).map(|segments| LocalAsrOutput {
                            finals: segments.into_iter().map(|item| item.text).collect(),
                            partial: session.take_preview(),
                        })
                    }
                };
                if rx.is_cancelled() {
                    break;
                }
                match result {
                    Ok(output) => emit_output(&app, &session_id, output, itn_enabled),
                    Err(error) => {
                        emit_asr_stream_event(
                            &app,
                            &session_id,
                            "error",
                            json!({ "message": error }),
                        );
                        break;
                    }
                }
            }
            Some(AsrStreamInput::Finish) => {
                let tail = pcm16_to_f32(&dsp.finish());
                if !tail.is_empty() {
                    let result = match &mut session {
                        Session::Online(session) => session.accept(&tail, Some(&cancel)),
                        Session::Offline(session) => session.accept(&tail, Some(&cancel)).map(|segments| LocalAsrOutput {
                            finals: segments.into_iter().map(|item| item.text).collect(),
                            partial: session.take_preview(),
                        }),
                    };
                    if rx.is_cancelled() {
                        break;
                    }
                    match result {
                        Ok(output) => emit_output(&app, &session_id, output, itn_enabled),
                        Err(error) => {
                            emit_asr_stream_event(&app, &session_id, "error", json!({ "message": error }));
                            break;
                        }
                    }
                }
                let result = match session {
                    Session::Online(session) => session.finish(Some(&cancel)),
                    // 最后一句识别为空时，要靠这条预览把已显示的那句清掉，否则它会被当成结果提交。
                    Session::Offline(mut session) => session.flush_and_reset(Some(&cancel)).map(|segments| LocalAsrOutput {
                        finals: segments.into_iter().map(|item| item.text).collect(),
                        partial: session.take_preview(),
                    }),
                };
                if rx.is_cancelled() {
                    break;
                }
                match result {
                    Ok(output) => {
                        emit_output(&app, &session_id, output, itn_enabled);
                        emit_asr_stream_event(&app, &session_id, "finish", json!({}));
                    }
                    Err(error) => emit_asr_stream_event(
                        &app,
                        &session_id,
                        "error",
                        json!({ "message": error }),
                    ),
                }
                break;
            }
            Some(AsrStreamInput::Failed(error)) => {
                let _ = rx.take_failure();
                emit_asr_stream_event(&app, &session_id, "error", json!({ "message": error }));
                break;
            }
            Some(AsrStreamInput::Stop) | None => break,
        }
    }
    if let Some(error) = rx.take_failure() {
        emit_asr_stream_event(&app, &session_id, "error", json!({ "message": error }));
    }
    cleanup_stream(&streams, &session_id);
    emit_asr_stream_event(
        &app,
        &session_id,
        "ended",
        json!({ "message": "Local ASR ended" }),
    );
}

fn emit_output(app: &tauri::AppHandle, session_id: &str, output: LocalAsrOutput, itn_enabled: bool) {
    let normalize = |text: String| -> String {
        if itn_enabled {
            crate::providers::local_asr::apply_chinese_itn(&text)
        } else {
            text
        }
    };
    for text in output.finals {
        emit_asr_stream_event(
            app,
            session_id,
            "result",
            json!({ "text": normalize(text), "final": true }),
        );
    }
    // 中间结果属于最后一个 final 之后正在说的那句，必须排在后面。
    if let Some(text) = output.partial {
        emit_asr_stream_event(
            app,
            session_id,
            "result",
            json!({ "text": normalize(text), "final": false }),
        );
    }
}

fn pcm16_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|sample| i16::from_le_bytes([sample[0], sample[1]]) as f32 / i16::MAX as f32)
        .collect()
}

fn cleanup_stream(streams: &Arc<Mutex<HashMap<String, AsrStreamHandle>>>, session_id: &str) {
    if let Ok(mut streams) = streams.lock() {
        streams.remove(session_id);
    }
}
