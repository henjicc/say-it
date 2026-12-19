use super::*;
use hound::{WavSpec, WavWriter};
use std::{collections::VecDeque, fs::File, io::BufWriter, time::Instant};

const RATE: usize = TARGET_SAMPLE_RATE as usize;
const HOLD: usize = RATE / 5;
const LIMIT: usize = 12 * 3600 * RATE;
type Writer = WavWriter<BufWriter<File>>;

#[derive(Default)]
struct Mix {
    pending: VecDeque<f32>,
    written: usize,
    end: [usize; 2],
}
impl Mix {
    // 回环在播放停止时可能完全没有回调。按同一个时钟定位恢复后的首包，
    // 连续包仍按样本计数，避免调度抖动造成重叠或断音。
    fn add(&mut self, track: usize, at: usize, pcm: &[f32]) -> Result<(), String> {
        let expected = self.end[track];
        let start = if expected == 0 || at > expected + HOLD / 2 {
            at
        } else {
            expected
        };
        let start = start.max(self.written);
        let end = start + pcm.len();
        if end - self.written > 3 * RATE {
            return Err("录音写入过慢，请检查磁盘".into());
        }
        self.end[track] = end;
        self.pending
            .resize(self.pending.len().max(end - self.written), 0.);
        for (out, v) in self.pending.iter_mut().skip(start - self.written).zip(pcm) {
            *out += v;
        }
        Ok(())
    }
    fn read(
        &mut self,
        track: usize,
        start: Instant,
        input: &mut Capture,
        finished: bool,
    ) -> Result<f32, String> {
        let mut energy = 0.;
        let mut count = 0;
        loop {
            let chunk = match input.rx.try_recv() {
                Ok(value) => value?,
                Err(mpsc::TryRecvError::Disconnected) if !finished => {
                    return Err("录音设备已断开".into());
                }
                Err(_) => break,
            };
            let mut at = samples(chunk.at.saturating_duration_since(start));
            input.converter.push(&chunk.samples, &mut |pcm| {
                energy += pcm.iter().map(|v| v * v).sum::<f32>();
                count += pcm.len();
                self.add(track, at, pcm)?;
                at += pcm.len();
                Ok(())
            })?;
        }
        if input.overrun.load(Ordering::Acquire) {
            return Err("录音缓冲已满".into());
        }
        Ok((energy / count.max(1) as f32).sqrt())
    }
    fn drain(&mut self, wav: &mut Writer, to: usize) -> Result<(), String> {
        let last = self.written;
        for _ in self.written..to {
            let v = self.pending.pop_front().unwrap_or_default().clamp(-1., 1.);
            wav.write_sample((v * i16::MAX as f32).round() as i16)
                .map_err(|e| e.to_string())?;
            self.written += 1;
        }
        if last / (5 * RATE) != self.written / (5 * RATE) {
            wav.flush().map_err(|e| e.to_string())?
        }
        Ok(())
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
        let (mut streams, mut inputs): (Vec<_>, Vec<_>) = sources
            [..if cfg!(windows) { 2 } else { 1 }]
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
        let start = Instant::now();
        for input in streams.iter().flatten() {
            input.play().map_err(|e| e.to_string())?;
        }
        let name = format!("会议-{}.wav", uuid::Uuid::new_v4());
        let path = dir.join(&name);
        let mut wav = writer(&path)?;
        let mut mix = Mix::default();
        let mut warnings = Vec::new();
        let labels = ["麦克风", "系统音频"];
        let result = (|| -> Result<(), String> {
            self.send(Event::Recording)?;
            while !stopped() {
                let now = samples(start.elapsed());
                if now >= LIMIT {
                    warnings.push("会议已达到 12 小时录制上限，已自动结束".to_string());
                    break;
                }
                let mut levels = [None; 2];
                for (track, input) in inputs.iter_mut().enumerate() {
                    if streams[track].is_none() {
                        continue;
                    }
                    match mix.read(track, start, input, false) {
                        Ok(v) => levels[track] = Some(v),
                        Err(e) => {
                            streams[track].take();
                            let message = format!("{}停止录制：{e}", labels[track]);
                            self.send(Event::Notice(message.clone()))?;
                            warnings.push(message);
                        }
                    }
                }
                if streams.iter().all(Option::is_none) {
                    break;
                }
                mix.drain(&mut wav, now.saturating_sub(HOLD))?;
                self.send(Event::MeetingLevel(levels, (now * 1000 / RATE) as u64))?;
                std::thread::sleep(Duration::from_millis(50));
            }
            let now = samples(start.elapsed());
            drop(streams);
            self.send(Event::Saving)?;
            for (track, mut input) in inputs.into_iter().enumerate() {
                if let Err(e) = mix.read(track, start, &mut input, true) {
                    let message = format!("{}停止录制：{e}", labels[track]);
                    if !warnings.contains(&message) {
                        warnings.push(message)
                    }
                }
                input.converter.finish(&mut |v| mix.add(track, 0, v))?;
            }
            mix.drain(&mut wav, now.max(mix.written + mix.pending.len()))
        })();
        wav.finalize()
            .map_err(|e| format!("会议录音写入失败（{name}）：{e}"))?;
        result.map_err(|e| format!("{e}。可在录音文件夹检查 {name}"))?;
        Ok((path, warnings.join("；")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_packets_never_mix_with_previous_samples_of_the_same_track() {
        let mut mix = Mix::default();
        let packet = [0.1; RATE / 100];
        for _ in 0..15 {
            mix.add(0, 0, &packet).unwrap();
        }
        assert_eq!(mix.pending.len(), 15 * packet.len());
        assert!(mix.pending.iter().all(|v| *v == 0.1));
    }
    #[test]
    fn mix_keeps_silence_between_loopback_packets_and_limits_peaks() {
        let path = std::env::temp_dir().join(format!("{}.wav", uuid::Uuid::new_v4()));
        let mut wav = writer(&path).unwrap();
        assert!(writer(&path).is_err());
        let mut mix = Mix::default();
        mix.add(0, 0, &[0.75, -0.75, 0.25]).unwrap();
        mix.add(1, 0, &[0.75, -0.75]).unwrap();
        mix.drain(&mut wav, RATE / 2).unwrap();
        mix.add(1, RATE - 1, &[0.5]).unwrap();
        mix.drain(&mut wav, RATE).unwrap();
        wav.finalize().unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        let data: Vec<_> = reader.samples::<i16>().map(Result::unwrap).collect();
        drop(reader);
        std::fs::remove_file(path).unwrap();
        assert_eq!(data.len(), RATE);
        assert_eq!(&data[..3], &[32767, -32767, 8192]);
        assert!(data[3..RATE - 1].iter().all(|v| *v == 0));
        assert_eq!(data[RATE - 1], 16384);
    }
}
