use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareStatus {
    Idle,
    Queued,
    Connecting,
    Streaming,
    Uploading,
    Recognizing,
    Done,
    Error,
}

pub enum Compared {
    Status(CompareStatus),
    Text { finals: String, partial: String },
    Error(String),
    Done,
}

fn emit(job: &Job, model: &str, out: recognition::Output) -> Result<(), String> {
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
        model.to_owned(),
        Compared::Text {
            finals,
            partial: out.partial.unwrap_or_default(),
        },
    ))
}

enum CompareSession {
    Local(recognition::Session),
    Cloud(cloud::Session, bool),
}

impl CompareSession {
    fn is_file_cloud(&self) -> bool {
        matches!(self, Self::Cloud(_, true))
    }

    fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    fn accept(
        &mut self,
        pcm: &[f32],
        elapsed: u64,
        stop: &AtomicBool,
    ) -> Result<recognition::Output, String> {
        match self {
            Self::Local(s) => s.accept(pcm, elapsed, stop),
            Self::Cloud(s, _) => s.accept(pcm, elapsed, stop),
        }
    }

    fn finish(self, elapsed: u64) -> Result<recognition::Output, String> {
        match self {
            Self::Local(s) => s.finish(elapsed),
            Self::Cloud(s, _) => s.finish(elapsed),
        }
    }
}

fn resolve_cloud_choice(prefs: &Preferences, key: &str) -> Option<cloud::Choice> {
    if let Some(m) = cloud::models().find(|m| {
        m.id == key
            && (prefs.offers_asr(m, Recognition::Dictation)
                || prefs.offers_asr(m, Recognition::File))
    }) {
        return Some(cloud::Choice::builtin(
            &m.id,
            &m.label,
            &m.provider_id,
            &m.category,
            m.supports_alignment_timestamps,
        ));
    }
    for u in [Recognition::Dictation, Recognition::File] {
        if let Some(c) = prefs.custom_asr_choices(u).into_iter().find(|c| c.id == key) {
            return Some(c);
        }
        if let Some(c) = prefs.plugin_choices(Some(u)).find(|c| c.id == key) {
            return Some(c);
        }
    }
    None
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
    let format = match symphonia::default::get_probe().probe(
        &hint,
        stream,
        Default::default(),
        Default::default(),
    ) {
        Ok(format) => format,
        #[cfg(target_os = "macos")]
        Err(_) => return Ok(None),
        #[cfg(not(target_os = "macos"))]
        Err(e) => return Err(format!("无法识别音频文件格式：{e}")),
    };
    let Some(track) = format.default_track(TrackType::Audio) else {
        #[cfg(target_os = "macos")]
        return Ok(None);
        #[cfg(not(target_os = "macos"))]
        return Err("未找到音轨".into());
    };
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
        let compare_started = std::time::Instant::now();
        let usage = self.settings.comparison.usage();
        let selected = self.settings.comparison.models();
        for key in &selected {
            self.send(Event::Compared(
                key.clone(),
                Compared::Status(CompareStatus::Queued),
            ))?;
        }
        let open = || {
            let mut sessions = Vec::new();
            let mut prefs = self.settings.clone();
            for key in &selected {
                if self.cancel.load(Ordering::Acquire) {
                    return Err("已取消对比".into());
                }
                self.send(Event::Compared(
                    key.clone(),
                    Compared::Status(CompareStatus::Connecting),
                ))?;
                if let Some(local_model) = SpeechModel::from_key(key) {
                    if self.settings.execution == crate::application::ExecutionMode::Cloud {
                        self.send(Event::Compared(
                            key.clone(),
                            Compared::Error("纯云端模式下已暂停本地模型".into()),
                        ))?;
                        continue;
                    }
                    prefs.selection.extra_local_asr.remove(&usage);
                    prefs.selection.recognition.insert(usage, local_model);
                    match recognition::Session::prepare(&prefs, usage, self.cancel.clone())
                        .and_then(|open| open())
                    {
                        Ok(session) => {
                            let active_status = if matches!(self.source, Source::File(..)) {
                                CompareStatus::Recognizing
                            } else {
                                CompareStatus::Streaming
                            };
                            self.send(Event::Compared(
                                key.clone(),
                                Compared::Status(active_status),
                            ))?;
                            sessions.push((key.clone(), CompareSession::Local(session)));
                        }
                        Err(e) => {
                            if self.cancel.load(Ordering::Acquire) {
                                return Err("已取消对比".into());
                            }
                            self.send(Event::Compared(key.clone(), Compared::Error(e)))?
                        }
                    }
                } else if let Some(extra) = crate::packs::find_installed_extra_pack(key)
                    .filter(|e| e.kind() == crate::packs::ExtraPackKind::Asr)
                {
                    if self.settings.execution == crate::application::ExecutionMode::Cloud {
                        self.send(Event::Compared(
                            key.clone(),
                            Compared::Error("纯云端模式下已暂停本地模型".into()),
                        ))?;
                        continue;
                    }
                    prefs.select_extra_local_asr(usage, extra.manifest.id);
                    match recognition::Session::prepare(&prefs, usage, self.cancel.clone())
                        .and_then(|open| open())
                    {
                        Ok(session) => {
                            let active_status = if matches!(self.source, Source::File(..)) {
                                CompareStatus::Recognizing
                            } else {
                                CompareStatus::Streaming
                            };
                            self.send(Event::Compared(
                                key.clone(),
                                Compared::Status(active_status),
                            ))?;
                            sessions.push((key.clone(), CompareSession::Local(session)));
                        }
                        Err(e) => {
                            if self.cancel.load(Ordering::Acquire) {
                                return Err("已取消对比".into());
                            }
                            self.send(Event::Compared(key.clone(), Compared::Error(e)))?
                        }
                    }
                } else if let Some(choice) = resolve_cloud_choice(&self.settings, key) {
                    if self.settings.execution == crate::application::ExecutionMode::Cloud
                        && cloud::is_apple_speech_id(key)
                    {
                        self.send(Event::Compared(
                            key.clone(),
                            Compared::Error("纯云端模式下已暂停本地模型".into()),
                        ))?;
                        continue;
                    }
                    if self.settings.execution == crate::application::ExecutionMode::Local
                        && !cloud::is_apple_speech_id(key)
                    {
                        self.send(Event::Compared(
                            key.clone(),
                            Compared::Error("纯本地模式下已暂停云端模型".into()),
                        ))?;
                        continue;
                    }
                    let is_file = choice.category == "file";
                    match cloud::Session::open(self, &choice) {
                        Ok(session) => {
                            let active_status = if is_file {
                                CompareStatus::Uploading
                            } else {
                                CompareStatus::Streaming
                            };
                            self.send(Event::Compared(
                                key.clone(),
                                Compared::Status(active_status),
                            ))?;
                            sessions.push((key.clone(), CompareSession::Cloud(session, is_file)));
                        }
                        Err(e) => {
                            if self.cancel.load(Ordering::Acquire) {
                                return Err("已取消对比".into());
                            }
                            self.send(Event::Compared(key.clone(), Compared::Error(e)))?
                        }
                    }
                } else {
                    self.send(Event::Compared(
                        key.clone(),
                        Compared::Error("所选模型不可用，请检查密钥、插件或本地模型状态".into()),
                    ))?;
                }
            }
            if sessions.is_empty() {
                return Err("没有可用的识别模型".into());
            }
            Ok(sessions)
        };
        let mut samples = 0u64;
        let is_file_source = matches!(self.source, Source::File(..));
        let mut pace_origin: Option<std::time::Instant> = None;
        let chunk_100ms = (TARGET_SAMPLE_RATE as usize) / 10;
        let mut feed_sessions = |sessions: &mut Vec<(String, CompareSession)>,
                                 pcm: &[f32]|
         -> Result<(), String> {
            let needs_realtime_pace = is_file_source
                && sessions
                    .iter()
                    .any(|(_, s)| matches!(s, CompareSession::Cloud(_, false)));
            if needs_realtime_pace && pace_origin.is_none() {
                pace_origin = Some(std::time::Instant::now());
            }
            let slices: Vec<&[f32]> = if needs_realtime_pace && pcm.len() > chunk_100ms {
                pcm.chunks(chunk_100ms).collect()
            } else {
                vec![pcm]
            };
            'slices: for slice in slices {
                samples += slice.len() as u64;
                let elapsed = samples * 1000 / u64::from(TARGET_SAMPLE_RATE);
                if let Some(origin) = pace_origin
                    && needs_realtime_pace
                {
                    let target = Duration::from_millis(elapsed);
                    while origin.elapsed() < target {
                        if self.cancel.load(Ordering::Acquire)
                            || self.stop.capture.load(Ordering::Acquire)
                        {
                            break 'slices;
                        }
                        let rem = target.saturating_sub(origin.elapsed());
                        std::thread::sleep(rem.min(Duration::from_millis(15)));
                    }
                }
                let mut i = 0;
                while i < sessions.len() {
                    let (model, session) = &mut sessions[i];
                    match session.accept(slice, elapsed, &self.stop.capture) {
                        Ok(out) => {
                            emit(self, model, out)?;
                            i += 1;
                        }
                        Err(e) => {
                            if self.cancel.load(Ordering::Acquire) {
                                return Err("已取消对比".into());
                            }
                            self.send(Event::Compared(model.clone(), Compared::Error(e)))?;
                            sessions.swap_remove(i);
                        }
                    }
                }
                if sessions.is_empty() {
                    return Err("所有识别模型均已停止".into());
                }
            }
            Ok(())
        };
        let (sessions, skipped_decode) = if let Source::File(path, _) = &self.source {
            let opened = open()?;
            if self.cancel.load(Ordering::Acquire) {
                return Err("已取消对比".into());
            }
            if !opened.is_empty() && opened.iter().all(|(_, s)| s.is_file_cloud()) {
                (opened, true)
            } else {
                if let Some(ms) = duration_ms(path)? {
                    self.send(Event::CompareDuration(ms))?;
                }
                let fed = self.audio(|| Ok(opened), &mut feed_sessions, None)?;
                (fed, false)
            }
        } else {
            let fed = self.audio(open, &mut feed_sessions, None)?;
            (fed, false)
        };
        if self.cancel.load(Ordering::Acquire) {
            return Err("已取消对比".into());
        }
        self.send(Event::Status(if skipped_decode {
            "正在上传并识别…"
        } else {
            "正在收尾…"
        }))?;
        let elapsed_total = samples * 1000 / u64::from(TARGET_SAMPLE_RATE);
        // 实时/流式云端会话优先并行收尾，防止被慢速整段文件云端上传/识别阻塞导致流式连接超时；
        // 多本地模型收尾经互斥锁串行执行，避免并行推理竞争显存导致 OOM。
        let (file_sessions, live_sessions): (Vec<_>, Vec<_>) = sessions
            .into_iter()
            .partition(|(_, session)| session.is_file_cloud());
        let ordered: Vec<_> = live_sessions.into_iter().chain(file_sessions).collect();
        let local_finish_lock = Mutex::new(());
        let ticker_stop = (Mutex::new(false), std::sync::Condvar::new());
        if skipped_decode {
            let _ = self.send(Event::Level(0.0, compare_started.elapsed().as_millis() as u64));
        }
        std::thread::scope(|scope| -> Result<(), String> {
            let local_finish_lock = &local_finish_lock;
            let ticker_stop = &ticker_stop;
            let ticker = skipped_decode.then(|| {
                scope.spawn(move || {
                    let (lock, cvar) = ticker_stop;
                    let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while !*stopped && !self.cancel.load(Ordering::Acquire) {
                        let (next, _) = cvar
                            .wait_timeout(stopped, Duration::from_millis(250))
                            .unwrap_or_else(|e| e.into_inner());
                        stopped = next;
                        if *stopped || self.cancel.load(Ordering::Acquire) {
                            break;
                        }
                        if self
                            .send(Event::Level(
                                0.0,
                                compare_started.elapsed().as_millis() as u64,
                            ))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
            });
            let handles: Vec<_> = ordered
                .into_iter()
                .map(|(model, session)| {
                    let is_file = session.is_file_cloud();
                    let is_local = session.is_local();
                    scope.spawn(move || {
                        if self.cancel.load(Ordering::Acquire) {
                            return;
                        }
                        if is_file {
                            let _ = self.send(Event::Compared(
                                model.clone(),
                                Compared::Status(CompareStatus::Recognizing),
                            ));
                        }
                        let _local_guard = is_local.then(|| {
                            local_finish_lock
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                        });
                        if self.cancel.load(Ordering::Acquire) {
                            return;
                        }
                        let state = match session.finish(elapsed_total) {
                            Ok(out) => {
                                if self.cancel.load(Ordering::Acquire) {
                                    return;
                                }
                                let _ = emit(self, &model, out);
                                Compared::Done
                            }
                            Err(e) => {
                                if self.cancel.load(Ordering::Acquire) {
                                    return;
                                }
                                Compared::Error(e)
                            }
                        };
                        let _ = self.send(Event::Compared(model, state));
                    })
                })
                .collect();
            for handle in handles {
                let _ = handle.join();
            }
            {
                let (lock, cvar) = ticker_stop;
                let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                *stopped = true;
                cvar.notify_all();
            }
            if let Some(handle) = ticker {
                let _ = handle.join();
            }
            Ok(())
        })?;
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
                Some(SpeechModel::SenseVoice.key().into()),
                None,
                Some(SpeechModel::SenseVoice.key().into()),
            ],
        };
        comparison.normalize();
        assert_eq!(comparison.slots.len(), 4);
        assert_eq!(comparison.models(), [SpeechModel::SenseVoice.key()]);
    }

    #[test]
    fn duration_ms_defers_unprobed_containers_to_coreaudio_on_macos() {
        let path = std::env::temp_dir().join(format!(
            "sayit-compare-alac-{}.m4a",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, b"non-symphonia-m4a-payload").unwrap();
        let res = duration_ms(&path);
        let _ = std::fs::remove_file(&path);
        #[cfg(target_os = "macos")]
        assert_eq!(res, Ok(None));
        #[cfg(not(target_os = "macos"))]
        assert!(res.is_err());

        let missing = std::env::temp_dir().join(format!(
            "sayit-compare-missing-{}.m4a",
            uuid::Uuid::new_v4().simple()
        ));
        assert!(duration_ms(&missing).is_err());
    }

    #[test]
    fn cancelled_compare_never_marks_cells_as_error() {
        let mut settings = Preferences::default();
        settings.comparison.upload = true;
        settings.comparison.slots = vec![Some(SpeechModel::SenseVoice.key().into())];
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(true));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = Job {
            corrections: Vec::new(),
            page: Page::Models,
            command: String::new(),
            dev_screen: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: None,
            source: Source::File(
                std::env::temp_dir().join("sayit-cancel-compare.wav"),
                Recognition::File,
            ),
            settings,
            ask: Default::default(),
            stop: Arc::default(),
            cancel,
            tx,
        };
        let err = job.compare().expect_err("取消对比必须返回错误");
        assert!(err.contains("已取消"));
        let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Event::Compared(_, Compared::Error(_)))),
            "取消对比时不应向单元格发送 Compared::Error"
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
        settings.comparison.slots = vec![
            Some(SpeechModel::Paraformer.key().into()),
            Some(SpeechModel::FunAsr.key().into()),
        ];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = Job {
            corrections: Vec::new(),
            page: Page::Models,
            command: String::new(),
            dev_screen: String::new(),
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
        assert_eq!(
            done,
            [SpeechModel::Paraformer.key(), SpeechModel::FunAsr.key()]
        );
        assert!(job.settings.selection.recognition.is_empty());
    }
}
