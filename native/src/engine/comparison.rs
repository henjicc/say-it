use super::*;

pub enum Compared {
    Text { finals: String, partial: String },
    Error(String),
    Done,
}
fn emit(job: &Job, model: SpeechModel, out: recognition::Output) -> Result<(), String> {
    if out.finals.is_empty() && out.partial.is_none() {
        return Ok(());
    }
    let finals = out
        .finals
        .into_iter()
        .map(|(c, _)| c.text)
        .collect::<Vec<_>>()
        .join("\n");
    job.send(Event::Compared(
        model,
        Compared::Text {
            finals,
            partial: out.partial.unwrap_or_default(),
        },
    ))
}
// 只读容器中的时长。没有时长的音轨照常解码，界面只显示已处理时间。
fn duration_ms(path: &Path) -> Result<Option<u64>, String> {
    use symphonia::core::{
        formats::{TrackType, probe::Hint},
        io::MediaSourceStream,
        units::Timestamp,
    };
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let format = symphonia::default::get_probe()
        .probe(&hint, stream, Default::default(), Default::default())
        .map_err(|e| format!("无法识别音频文件格式：{e}"))?;
    let track = format.default_track(TrackType::Audio).ok_or("未找到音轨")?;
    Ok(track
        .duration
        .zip(track.time_base)
        .and_then(|(duration, base)| {
            let ticks = i64::try_from(duration.get()).ok()?;
            base.calc_time(Timestamp::new(ticks))
                .map(|time| (time.as_secs_f64() * 1000.).round() as u64)
        }))
}
impl Job {
    pub(super) fn compare(&self) -> Result<(), String> {
        if let Source::File(path, _) = &self.source
            && let Some(ms) = duration_ms(path)?
        {
            self.send(Event::CompareDuration(ms))?
        }
        let open = || {
            let usage = self.settings.comparison.usage();
            let mut sessions = Vec::new();
            // 同一底座可以出现在多个格子里，只加载一次；所有识别器共用同一次采集或解码。
            let mut prefs = self.settings.clone();
            for model in self.settings.comparison.models() {
                if self.cancel.load(Ordering::Acquire) {
                    return Err("已取消对比".into());
                }
                prefs.selection.recognition.insert(usage, model);
                match recognition::Session::prepare(&prefs, usage, self.cancel.clone())
                    .and_then(|open| open())
                {
                    Ok(session) => sessions.push((model, session)),
                    Err(e) => self.send(Event::Compared(model, Compared::Error(e)))?,
                }
            }
            if sessions.is_empty() {
                return Err("没有可用的识别模型".into());
            }
            Ok(sessions)
        };
        let mut samples = 0u64;
        let sessions = self.audio(
            open,
            |sessions, pcm| {
                samples += pcm.len() as u64;
                let elapsed = samples * 1000 / u64::from(TARGET_SAMPLE_RATE);
                let mut i = 0;
                while i < sessions.len() {
                    let (model, session) = &mut sessions[i];
                    match session.accept(pcm, elapsed, &self.stop.capture) {
                        Ok(out) => {
                            emit(self, *model, out)?;
                            i += 1;
                        }
                        Err(e) => {
                            self.send(Event::Compared(*model, Compared::Error(e)))?;
                            sessions.swap_remove(i);
                        }
                    }
                }
                if sessions.is_empty() {
                    return Err("所有识别模型均已停止".into());
                }
                Ok(())
            },
            None,
        )?;
        self.send(Event::Status("正在收尾…"))?;
        for (model, session) in sessions {
            let state = match session.finish(samples * 1000 / u64::from(TARGET_SAMPLE_RATE)) {
                Ok(out) => {
                    emit(self, model, out)?;
                    Compared::Done
                }
                Err(e) => Compared::Error(e),
            };
            self.send(Event::Compared(model, state))?
        }
        self.check_file_cancelled()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_choices_share_one_session_and_fit_whole_rows() {
        let mut comparison = crate::application::Comparison {
            upload: true,
            slots: vec![
                Some(SpeechModel::SenseVoice),
                None,
                Some(SpeechModel::SenseVoice),
            ],
        };
        comparison.normalize();
        assert_eq!(comparison.slots.len(), 4);
        assert_eq!(
            comparison.models().collect::<Vec<_>>(),
            [SpeechModel::SenseVoice]
        );
    }

    #[test]
    #[ignore = "需要本地 Paraformer 和 Fun-ASR-Nano 模型"]
    fn compares_one_silent_wave_without_changing_dictation() {
        let path = std::env::temp_dir().join(format!("{}.wav", uuid::Uuid::new_v4()));
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wave = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..16000 {
            wave.write_sample(0i16).unwrap()
        }
        wave.finalize().unwrap();
        let mut settings = Preferences::default();
        settings.comparison.upload = true;
        settings.comparison.slots = vec![Some(SpeechModel::Paraformer), Some(SpeechModel::FunAsr)];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = Job {
            corrections: Vec::new(),
            page: Page::Models,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: None,
            source: Source::File(path.clone(), Recognition::File),
            settings,
            ask: Default::default(),
            stop: Arc::default(),
            cancel: Arc::default(),
            tx,
        };
        let result = job.run();
        let duration = rx.try_recv();
        std::fs::remove_file(path).unwrap();
        result.unwrap();
        assert!(matches!(duration, Ok(Event::CompareDuration(1000))));
        let done = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|e| match e {
                Event::Compared(m, Compared::Done) => Some(m),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(done, [SpeechModel::Paraformer, SpeechModel::FunAsr]);
        assert!(job.settings.selection.recognition.is_empty());
    }
}
