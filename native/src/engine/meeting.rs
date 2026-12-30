use super::*;
use hound::{WavSpec, WavWriter};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const RATE: usize = TARGET_SAMPLE_RATE as usize;
const HOLD: usize = RATE / 5;
const HEADER_SYNC_SAMPLES: usize = RATE * 5;
// 按 4 GB WAV RIFF 上限收口，预留 1 MiB 尾帧与重采样刷出余量（16kHz PCM16 约 37 小时）。
const LIMIT: usize = ((u32::MAX as usize) - WAV_HEADER_BYTES - 1024 * 1024) / 2;
const MIX_BLOCK: usize = 4096;
const WAV_HEADER_BYTES: usize = 44;
type Writer = WavWriter<BufWriter<File>>;

#[derive(Default)]
struct TrackMonitor {
    energy_sum: f64,
    sample_count: usize,
    error: Option<String>,
    done: bool,
}

/// 保证主循环正常退出、提前出错或 panic 时，都会先置 `stopping` 再释放全部采集流，
/// 使各路独立阻塞消费线程立刻排空尾包并自然退出，不会在 `std::thread::scope` 处死锁。
struct StopStreams {
    stopping: Arc<AtomicBool>,
    streams: Vec<Option<CaptureStream>>,
}

impl Drop for StopStreams {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.streams.clear();
    }
}

struct TrackWriter {
    path: PathBuf,
    wav: Option<Writer>,
    written: usize,
}

impl TrackWriter {
    fn create(path: PathBuf) -> Result<Self, String> {
        let wav = writer(&path)?;
        Ok(Self {
            path,
            wav: Some(wav),
            written: 0,
        })
    }

    fn append(&mut self, samples: &[f32]) -> Result<(), String> {
        let wav = self.wav.as_mut().ok_or("会议录音轨道已关闭")?;
        let before = self.written;
        for &v in samples {
            wav.write_sample((v.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
                .map_err(|e| format!("写入会议录音失败：{e}"))?;
        }
        self.written += samples.len();
        if before / HEADER_SYNC_SAMPLES != self.written / HEADER_SYNC_SAMPLES {
            // hound 3.5 的 WavWriter::flush() 会同步回写 RIFF/data 头，意外退出时分轨仍可播放。
            wav.flush().map_err(|e| format!("写入会议录音失败：{e}"))?;
        }
        Ok(())
    }

    fn write_chunk(
        &mut self,
        start: Instant,
        converter: &mut MonoResampler,
        chunk: Chunk,
    ) -> Result<(f64, usize), String> {
        let silence = [0.0f32; MIX_BLOCK];
        let mut resampled = Vec::new();
        converter.push(&chunk.samples, &mut |pcm| {
            resampled.extend_from_slice(pcm);
            Ok(())
        })?;
        let at = samples(chunk.at.saturating_duration_since(start));
        let incoming = resampled.len();
        if at > self.written + incoming + HOLD {
            let mut gap = at - self.written - incoming;
            while gap > 0 {
                let n = gap.min(MIX_BLOCK);
                self.append(&silence[..n])?;
                gap -= n;
            }
        }
        if !resampled.is_empty() {
            let energy = resampled
                .iter()
                .map(|&v| f64::from(v) * f64::from(v))
                .sum::<f64>();
            let count = resampled.len();
            self.append(&resampled)?;
            Ok((energy, count))
        } else {
            Ok((0.0, 0))
        }
    }

    /// 独立阻塞消费一路采集通道并写入所属分轨文件，避免某一路 5 秒落盘 flush 抖动阻塞另一路导致 overrun。
    fn consume_capture(
        &mut self,
        start: Instant,
        mut input: Capture,
        stopping: &AtomicBool,
        monitor: &Mutex<TrackMonitor>,
    ) -> Result<(), String> {
        if input.overrun.load(Ordering::Acquire) {
            let _ = input.converter.finish(&mut |v| self.append(v));
            return Err("录音缓冲已满".into());
        }
        loop {
            match input.rx.recv() {
                Ok(Ok(chunk)) => {
                    let (energy, count) = self.write_chunk(start, &mut input.converter, chunk)?;
                    if count > 0 {
                        let mut m = monitor.lock().unwrap_or_else(|e| e.into_inner());
                        m.energy_sum += energy;
                        m.sample_count += count;
                    }
                    if input.overrun.load(Ordering::Acquire) {
                        let _ = input.converter.finish(&mut |v| self.append(v));
                        return Err("录音缓冲已满".into());
                    }
                }
                Ok(Err(e)) => {
                    let _ = input.converter.finish(&mut |v| self.append(v));
                    return Err(e);
                }
                Err(mpsc::RecvError) => {
                    let _ = input.converter.finish(&mut |v| self.append(v));
                    if !stopping.load(Ordering::Acquire) {
                        return Err("录音设备已断开".into());
                    }
                    break;
                }
            }
        }
        if input.overrun.load(Ordering::Acquire) {
            return Err("录音缓冲已满".into());
        }
        Ok(())
    }

    fn finalize(mut self) -> Result<(PathBuf, usize), String> {
        if let Some(wav) = self.wav.take() {
            wav.finalize()
                .map_err(|e| format!("保存分轨录音失败：{e}"))?;
        }
        Ok((self.path, self.written))
    }
}

fn writer(path: &Path) -> Result<Writer, String> {
    let file = File::create_new(path).map_err(|e| format!("无法创建会议录音：{e}"))?;
    WavWriter::new(
        BufWriter::new(file),
        WavSpec {
            channels: 1,
            sample_rate: TARGET_SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|e| e.to_string())
}

fn samples(time: Duration) -> usize {
    (time.as_secs_f64() * RATE as f64).round() as usize
}

/// 离线把各分轨 WAV 按样本位置相加混成单一 16kHz 单声道 WAV；短轨末尾补静音，相加削顶。
fn mix_tracks(output: &Path, tracks: &[(PathBuf, usize)]) -> Result<(), String> {
    let len = tracks.iter().map(|(_, n)| *n).max().unwrap_or(0);
    if len == 0 {
        return Err("没有录到声音".into());
    }
    let read_err = |e: std::io::Error| format!("读取分轨录音失败：{e}");
    let mut readers: Vec<(BufReader<File>, usize)> = tracks
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(path, n)| {
            let mut r = BufReader::new(File::open(path)?);
            let mut hdr = [0u8; WAV_HEADER_BYTES];
            r.read_exact(&mut hdr)?;
            Ok((r, *n))
        })
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(read_err)?;
    let mut mixed = writer(output)?;
    let mut bytes = vec![0u8; MIX_BLOCK * 2];
    let mut sum = vec![0.0f32; MIX_BLOCK];
    for start in (0..len).step_by(MIX_BLOCK) {
        let size = MIX_BLOCK.min(len - start);
        sum[..size].fill(0.0);
        for (reader, total_samples) in &mut readers {
            let avail = total_samples.saturating_sub(start).min(size);
            if avail == 0 {
                continue;
            }
            reader
                .read_exact(&mut bytes[..avail * 2])
                .map_err(read_err)?;
            for (acc, pair) in sum.iter_mut().zip(bytes[..avail * 2].chunks_exact(2)) {
                *acc += i16::from_le_bytes([pair[0], pair[1]]) as f32 / i16::MAX as f32;
            }
        }
        for &v in &sum[..size] {
            mixed
                .write_sample((v.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
                .map_err(|e| format!("合成会议录音失败：{e}"))?;
        }
    }
    mixed
        .finalize()
        .map_err(|e| format!("合成会议录音失败：{e}"))
}

impl Job {
    pub fn record_meeting(&self, dir: &Path) -> Result<(PathBuf, String), String> {
        let _write_guard = crate::settings_ext::try_enter_data_write()?;
        let live_dir = crate::settings_ext::cached_effective_data_dir()
            .map(|r| r.join("meetings"))
            .unwrap_or_else(|| dir.to_path_buf());
        let dir = live_dir.as_path();
        let stopped = || self.stop.requested();
        if stopped() {
            return Err("已取消录音".into());
        }
        let sources = [
            Device::Input(self.settings.mic.clone()),
            Device::Output(String::new()),
        ];
        let (streams, inputs): (Vec<_>, Vec<_>) = sources
            .iter()
            .map(|source| {
                source
                    .capture()
                    .map(|(stream, input)| (Some(stream), input))
            })
            .collect::<Result<_, _>>()?;
        std::fs::create_dir_all(dir).map_err(|e| format!("无法打开录音文件夹：{e}"))?;
        if stopped() {
            return Err("已取消录音".into());
        }
        let started_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let stem = format!("meeting-{started_ms}");
        let track_names = ["mic", "system"];
        let tracks: Vec<TrackWriter> = (0..streams.len())
            .map(|i| TrackWriter::create(dir.join(format!("{stem}.{}.wav", track_names[i]))))
            .collect::<Result<_, _>>()?;
        let monitors: Vec<Mutex<TrackMonitor>> = (0..streams.len())
            .map(|_| Mutex::new(TrackMonitor::default()))
            .collect();
        let stopping = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let mut warnings = Vec::new();
        let labels = ["麦克风", "系统音频"];
        let (loop_result, joined_tracks) = std::thread::scope(|scope| {
            let mut stream_guard = StopStreams {
                stopping: Arc::clone(&stopping),
                streams,
            };
            let mut handles = Vec::with_capacity(inputs.len());
            let mut remaining_tracks = Vec::new();
            let mut spawn_err = None;
            let mut track_iter = tracks.into_iter().enumerate();
            for (input, (idx, mut track)) in inputs.into_iter().zip(&mut track_iter) {
                let stopping_ref = stopping.as_ref();
                let monitor = &monitors[idx];
                match std::thread::Builder::new()
                    .name(format!("sayit-meeting-{}", track_names[idx]))
                    .spawn_scoped(scope, move || {
                        let res = track.consume_capture(start, input, stopping_ref, monitor);
                        let mut m = monitor.lock().unwrap_or_else(|e| e.into_inner());
                        if let Err(ref e) = res {
                            m.error = Some(e.clone());
                        }
                        m.done = true;
                        drop(m);
                        (idx, track, res)
                    }) {
                    Ok(handle) => handles.push(handle),
                    Err(e) => {
                        spawn_err = Some(format!("无法启动会议录音线程：{e}"));
                        break;
                    }
                }
            }
            for (idx, track) in track_iter {
                remaining_tracks.push((idx, track, Ok(())));
            }

            let loop_result = if let Some(err) = spawn_err {
                Err(err)
            } else {
                (|| -> Result<(), String> {
                    for stream in stream_guard.streams.iter().flatten() {
                        stream.play()?;
                    }
                    self.send(Event::MeetingRecording)?;
                    while !stopped() {
                        let now = samples(start.elapsed());
                        if now >= LIMIT {
                            warnings
                                .push("会议录音已达到 4 GB WAV 文件上限，已自动结束".to_string());
                            break;
                        }
                        let mut levels = [None; 2];
                        for track_idx in 0..stream_guard.streams.len() {
                            if stream_guard.streams[track_idx].is_none() {
                                continue;
                            }
                            let (energy, count, err, done) = {
                                let mut m = monitors[track_idx]
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                let energy = std::mem::take(&mut m.energy_sum);
                                let count = std::mem::take(&mut m.sample_count);
                                (energy, count, m.error.take(), m.done)
                            };
                            if let Some(e) = err {
                                stream_guard.streams[track_idx].take();
                                let message = format!("{}停止录制：{e}", labels[track_idx]);
                                self.send(Event::MeetingNotice(message.clone()))?;
                                warnings.push(message);
                            } else if done {
                                stream_guard.streams[track_idx].take();
                            } else {
                                levels[track_idx] =
                                    Some((energy / count.max(1) as f64).sqrt() as f32);
                            }
                        }
                        if stream_guard.streams.iter().all(Option::is_none) {
                            break;
                        }
                        self.send(Event::MeetingLevel(levels, (now * 1000 / RATE) as u64))?;
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Ok(())
                })()
            };

            drop(stream_guard);
            let save_result = if loop_result.is_ok() {
                self.send(Event::MeetingSaving)
            } else {
                Ok(())
            };
            let mut done_tracks = remaining_tracks;
            for handle in handles {
                match handle.join() {
                    Ok(item) => done_tracks.push(item),
                    Err(_) => {
                        let msg = "会议录音消费线程异常退出".to_string();
                        if !warnings.contains(&msg) {
                            warnings.push(msg);
                        }
                    }
                }
            }
            done_tracks.sort_by_key(|(idx, _, _)| *idx);
            (loop_result.and(save_result), done_tracks)
        });
        let mut finished_tracks = Vec::new();
        for (idx, track, res) in joined_tracks {
            if let Err(e) = res {
                let message = format!("{}停止录制：{e}", labels[idx]);
                if !warnings.contains(&message) {
                    warnings.push(message);
                }
            }
            match track.finalize() {
                Ok(done) => finished_tracks.push(done),
                Err(e) => {
                    if !warnings.contains(&e) {
                        warnings.push(e);
                    }
                }
            }
        }
        if let Err(e) = loop_result {
            return Err(format!(
                "{e}。分轨录音保留在 {}",
                dir.display()
            ));
        }
        if finished_tracks.iter().all(|(_, n)| *n == 0) {
            for (path, _) in &finished_tracks {
                let _ = std::fs::remove_file(path);
            }
            return Err(if warnings.is_empty() {
                "没有录到声音".into()
            } else {
                warnings.join("；")
            });
        }
        let output = dir.join(format!("{stem}.wav"));
        match mix_tracks(&output, &finished_tracks) {
            Ok(()) => {
                // 合成成功后清理分轨文件，只保留最终成品。
                for (path, _) in &finished_tracks {
                    let _ = std::fs::remove_file(path);
                }
                Ok((output, warnings.join("；")))
            }
            Err(e) => {
                // 合成失败保留分轨文件，确保会议录音不丢。
                let _ = std::fs::remove_file(&output);
                Err(format!(
                    "{e}。分轨录音保留在 {}",
                    dir.display()
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_track(samples: &[f32]) -> (PathBuf, usize) {
        let path = std::env::temp_dir().join(format!("sayit-track-{}.wav", uuid::Uuid::new_v4()));
        let mut tw = TrackWriter::create(path).unwrap();
        tw.append(samples).unwrap();
        tw.finalize().unwrap()
    }

    #[test]
    fn offline_mix_tracks_adds_peaks_clamps_and_pads_shorter_track() {
        let t1 = make_track(&[0.75, -0.75, 0.25, 0.5]);
        let t2 = make_track(&[0.75, -0.75]);
        let out = std::env::temp_dir().join(format!("sayit-mix-{}.wav", uuid::Uuid::new_v4()));
        mix_tracks(&out, &[t1.clone(), t2.clone()]).unwrap();
        let mut reader = hound::WavReader::open(&out).unwrap();
        let data: Vec<i16> = reader.samples::<i16>().map(Result::unwrap).collect();
        drop(reader);
        let _ = std::fs::remove_file(&t1.0);
        let _ = std::fs::remove_file(&t2.0);
        let _ = std::fs::remove_file(&out);
        assert_eq!(data.len(), 4);
        assert_eq!(data[0], i16::MAX);
        assert_eq!(data[1], -i16::MAX);
        assert!((data[2] - 8192).abs() <= 2);
        assert!((data[3] - 16384).abs() <= 2);
    }

    #[test]
    fn empty_tracks_fail_without_creating_output() {
        let t1 = make_track(&[]);
        let t2 = make_track(&[]);
        let out = std::env::temp_dir().join(format!("sayit-mix-empty-{}.wav", uuid::Uuid::new_v4()));
        assert!(mix_tracks(&out, &[t1.clone(), t2.clone()]).is_err());
        assert!(!out.exists());
        let _ = std::fs::remove_file(&t1.0);
        let _ = std::fs::remove_file(&t2.0);
    }

    #[test]
    fn consume_capture_blocks_until_stop_drains_chunks_and_reports_levels() {
        let path = std::env::temp_dir().join(format!("sayit-block-{}.wav", uuid::Uuid::new_v4()));
        let mut tw = TrackWriter::create(path.clone()).unwrap();
        let (tx, rx) = mpsc::sync_channel(8);
        let start = Instant::now();
        let stopping = AtomicBool::new(false);
        let monitor = Mutex::new(TrackMonitor::default());
        let cap = Capture {
            rate: TARGET_SAMPLE_RATE,
            converter: MonoResampler::new(TARGET_SAMPLE_RATE).unwrap(),
            rx,
            overrun: Arc::new(AtomicBool::new(false)),
        };
        let chunk_len = RATE / 10;
        let res = std::thread::scope(|scope| {
            let stopping_ref = &stopping;
            let monitor_ref = &monitor;
            let worker = scope.spawn(move || {
                let res = tw.consume_capture(start, cap, stopping_ref, monitor_ref);
                (tw, res)
            });
            tx.send(Ok(Chunk {
                at: start + Duration::from_millis(100),
                samples: vec![0.25; chunk_len],
            }))
            .unwrap();
            tx.send(Ok(Chunk {
                at: start + Duration::from_millis(1100),
                samples: vec![0.5; chunk_len],
            }))
            .unwrap();
            stopping.store(true, Ordering::Release);
            drop(tx);
            worker.join().unwrap()
        });
        assert!(res.1.is_ok());
        let (_, written) = res.0.finalize().unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, samples(Duration::from_millis(1100)));
        let m = monitor.lock().unwrap();
        assert_eq!(m.sample_count, chunk_len * 2);
        assert!(m.energy_sum > 0.0);
    }

    #[test]
    fn consume_capture_reports_unexpected_disconnect_and_overrun() {
        // 1. 未主动停录时发送端意外断开，必须报设备断开。
        let path1 = std::env::temp_dir().join(format!("sayit-disc-{}.wav", uuid::Uuid::new_v4()));
        let mut tw1 = TrackWriter::create(path1.clone()).unwrap();
        let (tx1, rx1) = mpsc::sync_channel(4);
        drop(tx1);
        let cap1 = Capture {
            rate: TARGET_SAMPLE_RATE,
            converter: MonoResampler::new(TARGET_SAMPLE_RATE).unwrap(),
            rx: rx1,
            overrun: Arc::new(AtomicBool::new(false)),
        };
        let err1 = tw1
            .consume_capture(
                Instant::now(),
                cap1,
                &AtomicBool::new(false),
                &Mutex::new(TrackMonitor::default()),
            )
            .unwrap_err();
        let _ = tw1.finalize();
        let _ = std::fs::remove_file(&path1);
        assert!(err1.contains("断开"), "{err1}");

        // 2. 缓冲溢出标志置位时立即回报 overrun。
        let path2 = std::env::temp_dir().join(format!("sayit-ovr-{}.wav", uuid::Uuid::new_v4()));
        let mut tw2 = TrackWriter::create(path2.clone()).unwrap();
        let (tx2, rx2) = mpsc::sync_channel(4);
        let overrun = Arc::new(AtomicBool::new(true));
        tx2.send(Ok(Chunk {
            at: Instant::now(),
            samples: vec![0.1; 160],
        }))
        .unwrap();
        drop(tx2);
        let cap2 = Capture {
            rate: TARGET_SAMPLE_RATE,
            converter: MonoResampler::new(TARGET_SAMPLE_RATE).unwrap(),
            rx: rx2,
            overrun,
        };
        let err2 = tw2
            .consume_capture(
                Instant::now(),
                cap2,
                &AtomicBool::new(true),
                &Mutex::new(TrackMonitor::default()),
            )
            .unwrap_err();
        let _ = tw2.finalize();
        let _ = std::fs::remove_file(&path2);
        assert!(err2.contains("已满"), "{err2}");
    }
}
