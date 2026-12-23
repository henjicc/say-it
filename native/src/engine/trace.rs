//! 仅主窗口的手动听写可以进入采集路径。开关只在当次开发者模式中有效。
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
pub(super) struct Recording {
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
        let mut count = 0;
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            if entry
                .map_err(|e| e.to_string())?
                .file_name()
                .to_string_lossy()
                .ends_with("-raw.wav")
            {
                count += 1;
            }
        }
        if count >= MAX_RECORDINGS {
            return Err("已有 40 次录音，请先移出旧录音再采集".into());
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
        let output = self.recognize(None, record.as_mut(), Some(&mut raw), None);
        if let Ok(super::Output::IdleStopped(text)) = output {
            return Event::IdleStopped { text };
        }
        let result = output.and_then(super::Output::text);
        Event::Complete(self.finish_trial_dictation(trace, record, raw, result))
    }

    fn finish_trial_dictation(
        &self,
        trace: Trace,
        record: Option<Recording>,
        raw: String,
        result: Result<String, String>,
    ) -> Result<String, String> {
        let active =
            || trace.active.load(Ordering::Acquire) && !self.cancel.load(Ordering::Acquire);
        if !active() {
            return result;
        }
        let _write_guard = match crate::settings_ext::try_enter_data_write() {
            Ok(guard) => guard,
            Err(_) => return result,
        };
        let trace_dir = crate::settings_ext::cached_effective_data_dir()
            .map(|d| d.join("dev-traces"))
            .unwrap_or_else(|| trace.directory.clone());
        let time = chrono::Local::now().timestamp_millis();
        let id = format!("{}-{}", time, uuid::Uuid::new_v4());
        let mut errors = Vec::new();
        let polished =
            self.settings.should_polish(&raw) && self.settings.supports_polish_template();
        if trace.samples
            && !(polished && self.settings.dictation_service().is_some())
            && matches!(self.settings.online_asr(Recognition::Dictation), Ok(None))
            && !raw.is_empty()
            && let Ok(text) = &result
        {
            let path = trace_dir.join("samples");
            let sample = json!({
                "time":time,"traceId":id,"rawText":raw,"outputText":text,
                "asrModel":self.settings.speech_model(Recognition::Dictation),
                "smartApplied":polished
            });
            let write = std::fs::create_dir_all(&path)
                .map_err(|e| e.to_string())
                .and_then(|_| {
                    let line = format!("{sample}\n");
                    if !active() {
                        return Ok(());
                    }
                    write_private_file_atomically(
                        &path.join(format!("{id}.jsonl")),
                        line.as_bytes(),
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
