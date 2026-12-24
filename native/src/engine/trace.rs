//! 开发者模式下的听写样本与录音采集（支持主窗口与外部听写，严格受敏感应用/黑名单/隐私脱敏及 Google AI 合规门禁保护）。
use super::*;
use crate::services::write_private_file_atomically;
use std::io::Cursor;

const MAX_SECONDS: usize = 600;
const MAX_RECORDINGS: usize = 40;

pub(crate) struct Trace {
    pub directory: PathBuf,
    pub samples: bool,
    pub audio: bool,
    pub active: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct Recording {
    rate: u32,
    raw: Vec<i16>,
    processed: Vec<i16>,
}

impl Recording {
    pub fn append(&mut self, rate: u32, input: &[f32], output: &[f32]) {
        self.rate = rate;
        let room = (rate as usize * MAX_SECONDS).saturating_sub(self.raw.len());
        self.raw.extend(
            input
                .iter()
                .take(room)
                .map(|&v| (v * 32768.).round() as i16),
        );
        let room = (TARGET_SAMPLE_RATE as usize * MAX_SECONDS).saturating_sub(self.processed.len());
        self.processed
            .extend(output.iter().take(room).map(|&v| (v * 32768.) as i16));
    }
    fn wave(samples: &[i16], rate: u32) -> Result<Vec<u8>, String> {
        let mut buf = Cursor::new(Vec::with_capacity(44 + samples.len() * 2));
        let mut writer = hound::WavWriter::new(
            &mut buf,
            hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .map_err(|e| e.to_string())?;
        for &s in samples {
            writer.write_sample(s).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
        Ok(buf.into_inner())
    }
    fn save(&self, dir: &Path, id: &str, active: impl Fn() -> bool) -> Result<(), String> {
        if self.raw.is_empty() || self.processed.is_empty() {
            return Ok(());
        }
        let dir = dir.join("audio");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut raw_stems: Vec<String> = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let name = entry
                .map_err(|e| e.to_string())?
                .file_name()
                .to_string_lossy()
                .into_owned();
            if let Some(stem) = name.strip_suffix("-raw.wav") {
                raw_stems.push(stem.to_owned());
            }
        }
        if raw_stems.len() >= MAX_RECORDINGS {
            raw_stems.sort();
            let remove_count = raw_stems.len() - MAX_RECORDINGS + 1;
            for old_stem in raw_stems.into_iter().take(remove_count) {
                let _ = std::fs::remove_file(dir.join(format!("{old_stem}-raw.wav")));
                let _ = std::fs::remove_file(dir.join(format!("{old_stem}-asr.wav")));
            }
        }
        for (name, pcm, rate) in [
            ("raw", &self.raw, self.rate),
            ("asr", &self.processed, TARGET_SAMPLE_RATE),
        ] {
            if !active() {
                break;
            }
            let bytes = Self::wave(pcm, rate)?;
            if !active() {
                break;
            }
            write_private_file_atomically(&dir.join(format!("{id}-{name}.wav")), &bytes)?;
        }
        Ok(())
    }
}

fn is_google_ai_asr(p: &crate::application::Preferences) -> bool {
    let Ok(Some(choice)) = p.online_asr(Recognition::Dictation) else {
        return false;
    };
    let any_google = |s: &str| {
        let low = s.to_ascii_lowercase();
        low.contains("gemini") || low.contains("vertex") || low.contains("google")
    };
    any_google(&choice.id) || any_google(&choice.model) || any_google(&choice.provider)
}

fn is_google_ai_service(svc: &crate::application::Service) -> bool {
    let id = svc.id.to_ascii_lowercase();
    let label = svc.label.as_deref().unwrap_or("").to_ascii_lowercase();
    let pid = svc
        .provider_id
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let ep = svc.endpoint.to_ascii_lowercase();
    let model = svc.model.to_ascii_lowercase();
    let any_google = |s: &str| {
        s.contains("gemini") || s.contains("vertex") || s.contains("google")
    };
    any_google(&id)
        || any_google(&label)
        || any_google(&pid)
        || ep.contains("googleapis.com")
        || ep.contains("generativelanguage")
        || ep.contains("aiplatform")
        || ep.contains("vertex")
        || model.contains("gemini")
        || model.contains("google/")
        || model.contains("vertex")
}

fn append_private_jsonl(path: &Path, line: &str) -> Result<(), String> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| e.to_string())?;
    writeln!(file, "{line}").map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DictationTraceMeta {
    pub smart_applied: bool,
    pub intent: Option<&'static str>,
}

impl Job {
    pub(crate) fn trial_dictation_event(&self, trace: Trace) -> Event {
        if let Err(e) = self.settings.check_source(self.page, &self.source) {
            return Event::Complete(Err(e.into()));
        }
        if self.page != Page::Dictation || !matches!(self.source, Source::Live) {
            return Event::Complete(Err("采集仅适用于手动听写".into()));
        }
        let mut record = trace.audio.then(Recording::default);
        let mut raw = String::new();
        let meta = std::cell::RefCell::new(DictationTraceMeta::default());
        let output = self.recognize(
            None,
            record.as_mut(),
            Some(&mut raw),
            Some(super::DictationContext {
                prepare: &|| {},
                collect: &|_| Ok(super::Focus::default()),
                try_ready_screen: None,
                note_transcript: None,
                annotate: None,
                trace_meta: Some(&meta),
            }),
        );
        if let Ok(super::Output::IdleStopped(text)) = output {
            return Event::IdleStopped { text };
        }
        let is_snippet = matches!(&output, Ok(super::Output::Snippet(_)));
        let result = output.and_then(super::Output::text);
        Event::Complete(self.finish_dictation_trace(
            trace,
            record,
            raw,
            is_snippet,
            *meta.borrow(),
            &[],
            "",
            "",
            false,
            result,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_dictation_trace(
        &self,
        trace: Trace,
        record: Option<Recording>,
        raw: String,
        is_snippet: bool,
        meta: DictationTraceMeta,
        app_candidates: &[&str],
        process_name: &str,
        app_context: &str,
        sensitive: bool,
        result: Result<String, String>,
    ) -> Result<String, String> {
        let active =
            || trace.active.load(Ordering::Acquire) && !self.cancel.load(Ordering::Acquire);
        if !active() || sensitive {
            return result;
        }
        let app_sensitive = app_candidates.iter().any(|a| crate::context::sensitive(a));
        let app_excluded = app_candidates
            .iter()
            .any(|a| self.settings.history_prefs.is_app_excluded(a));
        let has_sensitive_text = crate::context::has_sensitive_content(&raw)
            || crate::context::has_sensitive_content(app_context)
            || result
                .as_ref()
                .is_ok_and(|t| crate::context::has_sensitive_content(t));
        if app_sensitive || app_excluded || has_sensitive_text {
            return result;
        }
        let _write_guard = match crate::settings_ext::try_enter_data_write() {
            Ok(guard) => guard,
            Err(_) => return result,
        };
        let trace_dir = crate::settings_ext::cached_effective_data_dir()
            .map(|d| d.join("dev-traces"))
            .unwrap_or_else(|| trace.directory.clone());
        let time = chrono::Local::now().timestamp_millis() as u64;
        let id = format!("{}-{}", time, uuid::Uuid::new_v4());
        let mut errors = Vec::new();
        let polished = meta.smart_applied;
        // 合规红线：严禁将 Google Cloud / Vertex AI / Gemini API（含 Gemini ASR 与 Gemini 润色）的生成结果写入训练样本数据集。
        let google_ai_blocked = is_google_ai_asr(&self.settings)
            || (polished
                && self
                    .settings
                    .dictation_service()
                    .is_some_and(is_google_ai_service));
        if trace.samples
            && !is_snippet
            && !google_ai_blocked
            && !raw.is_empty()
            && let Ok(text) = &result
        {
            let asr_model = match self.settings.online_asr(Recognition::Dictation) {
                Ok(Some(c)) => c.id,
                _ => self.settings.speech_model(Recognition::Dictation).key().to_owned(),
            };
            let template_id = self.settings.polish_templates.current().id.clone();
            let app_name = app_candidates.first().copied().unwrap_or("");
            let proc_name = if !process_name.trim().is_empty() {
                process_name
            } else {
                app_name
            };
            let scene_str = self.settings.dictation_scene.unwrap_or("通用");
            let scene_tag = match scene_str {
                "聊天" => "chat",
                "邮件" => "email",
                "开发" => "dev",
                "终端" => "terminal",
                "AI 对话" => "ai",
                "文档" => "doc",
                _ => "general",
            };
            let polish_level = match self.settings.level {
                0 => "medium",
                1 => "light",
                _ => "high",
            };
            let hotwords: Vec<String> = self
                .settings
                .hotwords
                .iter()
                .map(|h| h.text.clone())
                .filter(|t| !t.trim().is_empty())
                .collect();
            let global_ctx = self.settings.render_context_preview();
            let sample = json!({
                "time": time,
                "rawText": raw,
                "outputText": text,
                "appContext": app_context,
                "appName": app_name,
                "processName": proc_name,
                "settings": {
                    "scene": scene_str,
                    "sceneTag": scene_tag,
                    "polishLevel": polish_level,
                    "hotwords": hotwords,
                    "globalContext": global_ctx,
                },
                "asrModel": asr_model,
                "smartApplied": polished,
                "smartTemplateId": template_id,
                "intent": meta.intent,
            });
            let write = std::fs::create_dir_all(&trace_dir)
                .map_err(|e| e.to_string())
                .and_then(|_| {
                    if !active() {
                        return Ok(());
                    }
                    append_private_jsonl(
                        &trace_dir.join("training-samples.jsonl"),
                        &sample.to_string(),
                    )
                });
            if let Err(e) = write {
                errors.push(format!("样本保存失败：{e}"));
            }
        }
        if let Some(audio) = record
            && active()
            && let Err(e) = audio.save(&trace_dir, &id, active)
        {
            errors.push(format!("录音保存失败：{e}"));
        }
        if !errors.is_empty() {
            let message = errors.join("，");
            if let Err(error) = result {
                return Err(format!("{error}，{message}"));
            }
            self.send(Event::Notice(message))?;
        }
        result
    }
}
#[cfg(test)]
#[test]
fn dev_recording_preserves_input_and_recognition_sample_rates() {
    let mut rec = Recording::default();
    rec.append(48000, &[-1., 0., 1.], &[1. / 32768.]);
    rec.append(48000, &[], &[-1. / 32768.]);
    assert_eq!(rec.raw, [-32768, 0, 32767]);
    let wave = Recording::wave(&rec.processed, TARGET_SAMPLE_RATE).unwrap();
    let mut reader = hound::WavReader::new(Cursor::new(wave)).unwrap();
    assert_eq!(reader.spec().sample_rate, 16000);
    assert_eq!(
        reader
            .samples::<i16>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
        [1, -1]
    );
}

#[cfg(test)]
#[test]
fn google_ai_services_are_blocked_from_training_samples() {
    let gemini = crate::application::Service {
        id: "provider:llm-gemini:gemini-2.5-flash".into(),
        provider_id: Some("llm-gemini".into()),
        endpoint: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions".into(),
        model: "gemini-2.5-flash".into(),
        ..Default::default()
    };
    let vertex = crate::application::Service {
        id: "custom-vertex".into(),
        endpoint: "https://us-central1-aiplatform.googleapis.com/v1/chat/completions".into(),
        model: "custom".into(),
        ..Default::default()
    };
    let openrouter_gemini = crate::application::Service {
        id: "provider:llm-openrouter:google/gemini-2.5-flash".into(),
        provider_id: Some("llm-openrouter".into()),
        endpoint: "https://openrouter.ai/api/v1/chat/completions".into(),
        model: "google/gemini-2.5-flash".into(),
        ..Default::default()
    };
    let deepseek = crate::application::Service {
        id: "provider:llm-deepseek:deepseek-chat".into(),
        provider_id: Some("llm-deepseek".into()),
        endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
        model: "deepseek-chat".into(),
        ..Default::default()
    };
    assert!(is_google_ai_service(&gemini));
    assert!(is_google_ai_service(&vertex));
    assert!(is_google_ai_service(&openrouter_gemini));
    assert!(!is_google_ai_service(&deepseek));
}

#[cfg(test)]
#[test]
fn google_ai_asr_is_blocked_even_without_google_polish() {
    let mut prefs = crate::application::Preferences::default();
    prefs.execution = crate::application::ExecutionMode::Cloud;
    prefs.polish = false;
    if let Some(m) = super::cloud::models().find(|m| {
        m.provider_id.to_ascii_lowercase().contains("gemini")
            || m.id.to_ascii_lowercase().contains("gemini")
    }) {
        prefs.asr_keys.insert(m.provider_id.clone());
        prefs
            .selection
            .online_asr
            .insert(Recognition::Dictation, m.id.clone());
        assert!(is_google_ai_asr(&prefs));
    }
    if let Some(m) = super::cloud::models().find(|m| {
        !m.provider_id.to_ascii_lowercase().contains("gemini")
            && !m.provider_id.to_ascii_lowercase().contains("google")
            && !m.id.to_ascii_lowercase().contains("gemini")
    }) {
        prefs.asr_keys.insert(m.provider_id.clone());
        prefs
            .selection
            .online_asr
            .insert(Recognition::Dictation, m.id.clone());
        assert!(!is_google_ai_asr(&prefs));
    }
}

#[cfg(test)]
#[test]
fn finish_dictation_trace_respects_all_app_candidates_and_writes_aligned_schema() {
    let _serial = crate::settings_ext::test_data_root_lock();
    let dir = std::env::temp_dir().join(format!("sayit-trace-test-{}", uuid::Uuid::new_v4()));
    let prev_root = crate::settings_ext::cached_effective_data_dir();
    crate::settings_ext::commit_active_root(dir.clone());
    let sample_path = dir.join("dev-traces").join("training-samples.jsonl");
    let mut prefs = crate::application::Preferences::default();
    prefs.history = true;
    prefs.polish = false;
    prefs.history_prefs.excluded_apps = vec!["com.secret.vault".into()];
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let job = Job {
        page: Page::Dictation,
        source: Source::Live,
        settings: prefs,
        ask: Default::default(),
        credentials: None,
        command: String::new(),
        dev_screen: String::new(),
        cue_dir: None,
        mic: Default::default(),
        corrections: Vec::new(),
        cancel: Arc::default(),
        stop: Arc::default(),
        tx,
    };
    let make_trace = || Trace {
        directory: dir.join("dev-traces"),
        samples: true,
        audio: false,
        active: Arc::new(AtomicBool::new(true)),
    };
    // 命中第 3 个候选（macOS bundle_id）或含敏感上下文时必须跳过写入训练样本。
    let _ = job.finish_dictation_trace(
        make_trace(),
        None,
        "今天下午开会".into(),
        false,
        DictationTraceMeta::default(),
        &["Secret", "secret-bin", "com.secret.vault"],
        "secret-bin",
        "",
        false,
        Ok("今天下午开会。".into()),
    );
    let _ = job.finish_dictation_trace(
        make_trace(),
        None,
        "今天下午开会".into(),
        false,
        DictationTraceMeta::default(),
        &["Notes", "Notes.exe"],
        "Notes.exe",
        "token: sk-1234567890abcdef1234567890abcdef",
        false,
        Ok("今天下午开会。".into()),
    );
    assert!(!sample_path.exists());

    // 正常应用写入且字段对齐主分支 schema。
    let _ = job.finish_dictation_trace(
        make_trace(),
        None,
        "今天下午开会".into(),
        false,
        DictationTraceMeta {
            smart_applied: true,
            intent: Some("edit"),
        },
        &["Notes", "Notes.exe"],
        "Notes.exe",
        "窗口：会议纪要",
        false,
        Ok("今天下午开会。".into()),
    );
    let content = std::fs::read_to_string(&sample_path).unwrap();
    let val: serde_json::Value = serde_json::from_str(content.lines().last().unwrap()).unwrap();
    assert_eq!(val["rawText"], "今天下午开会");
    assert_eq!(val["outputText"], "今天下午开会。");
    assert_eq!(val["appName"], "Notes");
    assert_eq!(val["processName"], "Notes.exe");
    assert_eq!(val["appContext"], "窗口：会议纪要");
    assert!(val["settings"]["sceneTag"].is_string());
    assert_eq!(val["settings"]["polishLevel"], "medium");
    assert_eq!(val["smartApplied"], true);
    assert_eq!(val["intent"], "edit");
    if let Some(prev) = prev_root {
        crate::settings_ext::commit_active_root(prev);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
