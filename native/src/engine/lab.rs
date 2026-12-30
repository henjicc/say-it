use super::*;
use crate::audio_dsp::Clip;
use tokio::sync::{oneshot, watch};

pub(crate) fn record(device: String, mut stop: oneshot::Receiver<()>) -> Result<Clip, String> {
    if stop.try_recv() != Err(oneshot::error::TryRecvError::Empty) {
        return Err("录音已取消".into());
    }
    let (stream, input) = Device::Input(device).capture()?;
    let mut samples = Vec::new();
    let limit = input.rate as usize * 60;
    stream.play().map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    while samples.len() < limit && started.elapsed() < Duration::from_secs(60) {
        match stop.try_recv() {
            Ok(()) => break,
            Err(oneshot::error::TryRecvError::Closed) => return Err("录音已取消".into()),
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
        if input.overrun.load(Ordering::Acquire) {
            return Err("输入缓冲已满，请重新录音".into());
        }
        match input.rx.recv_timeout(Duration::from_millis(50)) {
            Ok(block) => samples.extend(block?.samples.into_iter().take(limit - samples.len())),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err("麦克风已断开".into()),
        }
    }
    drop(stream);
    Clip::new(samples, input.rate)
}

pub(crate) fn play(
    clip: Arc<Clip>,
    start: f32,
    progress: watch::Sender<f32>,
) -> Result<(), String> {
    let output = cpal::default_host()
        .default_output_device()
        .ok_or("没有音频输出设备")?;
    let fmt = output.default_output_config().map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::sync_channel(1);
    let position = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let size = clip.pcm.len();
    let stream = match fmt.sample_format() {
        SampleFormat::F32 => build::<f32>,
        SampleFormat::I16 => build::<i16>,
        SampleFormat::U16 => build::<u16>,
        SampleFormat::I32 => build::<i32>,
        _ => return Err("输出设备的采样格式不受支持".into()),
    }(&output, &fmt.config(), clip, start, position.clone(), tx)?;
    if progress.is_closed() {
        return Ok(());
    }
    stream.play().map_err(|e| e.to_string())?;
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("音频输出已断开".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if progress
            .send(position.load(Ordering::Relaxed) as f32 / size as f32)
            .is_err()
        {
            return Ok(());
        }
    }
}
fn build<T: SizedSample + FromSample<f32>>(
    output: &cpal::Device,
    fmt: &cpal::StreamConfig,
    clip: Arc<Clip>,
    start: f32,
    position: Arc<std::sync::atomic::AtomicUsize>,
    done: mpsc::SyncSender<Result<(), String>>,
) -> Result<cpal::Stream, String> {
    let step = clip.rate as f64 / fmt.sample_rate.0 as f64;
    let mut at = clip.pcm.len() as f64 * start as f64;
    let channels = fmt.channels as usize;
    let error = done.clone();
    output
        .build_output_stream(
            fmt,
            move |buffer: &mut [T], _: &cpal::OutputCallbackInfo| {
                if at as usize >= clip.pcm.len() {
                    buffer.fill(T::EQUILIBRIUM);
                    let _ = done.try_send(Ok(()));
                    return;
                }
                for frame in buffer.chunks_exact_mut(channels) {
                    let i = at as usize;
                    let a = clip.pcm.get(i).copied().unwrap_or(0.);
                    let b = clip.pcm.get(i + 1).copied().unwrap_or(a);
                    frame.fill(T::from_sample(
                        (a + (b - a) * at.fract() as f32).clamp(-1., 1.),
                    ));
                    at += step;
                }
                position.store((at as usize).min(clip.pcm.len()), Ordering::Relaxed)
            },
            move |e| {
                let _ = error.try_send(Err(e.to_string()));
            },
            None,
        )
        .map_err(|e| e.to_string())
}
