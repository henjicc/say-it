use super::*;
use crate::application::ExecutionMode;
use recognition::Output;
use std::{
    io::{BufRead, BufReader, BufWriter, Write},
    process::{Child, Command, Stdio},
    time::Instant,
};
use zeroize::Zeroizing;

#[path = "../../../src-tauri/src/nsh_wire.rs"]
mod wire;
pub use wire::Bailian;
use wire::{Reply, Request};
#[path = "../../../src-tauri/src/providers/registry.rs"]
pub(crate) mod registry;
#[path = "../../../src-tauri/src/temporary_audio.rs"]
mod temporary_audio;
use temporary_audio::TemporaryFile;

pub(crate) const PROVIDERS: [(&str, &str); 9] = [
    ("bailian", "阿里云百炼"),
    ("volcengine", "火山引擎"),
    ("siliconflow", "硅基流动"),
    ("llm-groq", "Groq"),
    ("llm-deepseek", "DeepSeek"),
    ("llm-mimo", "小米 MiMo"),
    ("llm-bigmodel", "智谱 AI"),
    ("llm-minimax", "MiniMax"),
    ("llm-gemini", "Gemini"),
];

pub(crate) fn account(id: &str) -> String {
    format!("credential:v1:provider:{id}:apiKey")
}
pub(crate) fn models() -> impl Iterator<Item = &'static registry::ModelInfo> {
    registry::models().iter().filter(|m| {
        matches!(m.category.as_str(), "file" | "realtime")
            && m.sdk_capability_source.is_some()
            && m.capability_id.is_some()
            && PROVIDERS.iter().any(|(id, _)| *id == m.provider_id)
    })
}
pub(crate) fn by_label(label: &str) -> Option<&'static registry::ModelInfo> {
    models().find(|m| m.label == label)
}
impl Preferences {
    pub(crate) fn visible_asr(&self, m: &registry::ModelInfo) -> bool {
        self.asr_visibility
            .get(&m.id)
            .copied()
            .or(m.shown_by_default)
            .unwrap_or(true)
    }
    pub(crate) fn offers_asr(&self, m: &registry::ModelInfo, usage: Recognition) -> bool {
        self.execution != ExecutionMode::Local
            && self.asr_keys.contains(&m.provider_id)
            && self.visible_asr(m)
            && m.scenes.iter().any(|scene| match usage {
                Recognition::Dictation => {
                    matches!(scene.as_str(), "dictationRealtime" | "dictationFile")
                }
                Recognition::Captions => scene == "subtitles",
                Recognition::Recording | Recognition::File => scene == "transcription",
            })
    }
    pub(crate) fn online_asr(
        &self,
        usage: Recognition,
    ) -> Result<Option<&'static registry::ModelInfo>, &'static str> {
        if self.execution == ExecutionMode::Local {
            return Ok(None);
        }
        if let Some(id) = self.selection.online_asr.get(&usage) {
            return models()
                .find(|m| m.id == *id && self.offers_asr(m, usage))
                .map(Some)
                .ok_or("所选云端模型不可用，请检查密钥和模型显示设置");
        }
        if self.execution == ExecutionMode::Cloud {
            return Err("请先为此用途选择云端识别模型");
        }
        Ok(None)
    }
}
fn executable() -> Result<PathBuf, String> {
    let path = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("sayit-sdk{}", std::env::consts::EXE_SUFFIX));
    path.is_file()
        .then_some(path)
        .ok_or("缺少云端识别组件，请重新构建原生版".into())
}

struct Process {
    child: Child,
    input: mpsc::SyncSender<Vec<u8>>,
    replies: mpsc::Receiver<Reply>,
}
impl Drop for Process {
    fn drop(&mut self) {
        if let Err(e) = self.child.kill() {
            eprintln!("停止识别进程失败：{e}")
        }
        if let Err(e) = self.child.wait() {
            eprintln!("等待识别进程退出失败：{e}")
        }
    }
}
impl Process {
    fn start(mut request: Request) -> Result<Self, String> {
        let mut header =
            Zeroizing::new(serde_json::to_vec(&request).map_err(|_| "无法编码识别参数")?);
        zeroize::Zeroize::zeroize(&mut request.key);
        header.push(b'\n');
        if header.len() as u64 >= wire::MAX_HEADER {
            return Err("热词与上下文过长".into());
        }
        let mut cmd = Command::new(executable()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let child = cmd
            .arg(wire::ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("启动识别进程失败：{e}"))?;
        let (input, rx) = mpsc::sync_channel::<Vec<u8>>(64);
        let (tx, replies) = mpsc::sync_channel(128);
        let mut process = Self {
            child,
            input,
            replies,
        };
        let mut writer = process.child.stdin.take().ok_or("无法打开识别输入")?;
        let reader = process.child.stdout.take().ok_or("无法打开识别输出")?;
        std::thread::Builder::new()
            .name("sdk-write".into())
            .spawn(move || {
                if writer.write_all(&header).is_err() {
                    return;
                }
                drop(header);
                for bytes in rx {
                    if writer
                        .write_all(&(bytes.len() as u32).to_le_bytes())
                        .and_then(|_| writer.write_all(&bytes))
                        .is_err()
                        || bytes.is_empty()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("sdk-read".into())
            .spawn(move || {
                for line in BufReader::new(reader).lines() {
                    let Ok(reply) = line
                        .map_err(|_| ())
                        .and_then(|line| serde_json::from_str::<Reply>(&line).map_err(|_| ()))
                    else {
                        break;
                    };
                    if tx.send(reply).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(process)
    }
    fn next(
        &self,
        cancel: &crate::cancellation::CancellationFlag,
        until: Instant,
    ) -> Result<Reply, String> {
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err("已取消识别".into());
            }
            if Instant::now() >= until {
                return Err("云端识别超时".into());
            }
            match self.replies.recv_timeout(Duration::from_millis(50)) {
                Ok(Reply::Error(msg)) => return Err(msg),
                Ok(r) => return Ok(r),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("云端识别进程已退出".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

enum Input {
    Live(Process),
    Wave(
        TemporaryFile,
        hound::WavWriter<BufWriter<std::fs::File>>,
        Request,
    ),
}
pub(super) struct Session {
    input: Input,
    cancel: Arc<crate::cancellation::CancellationFlag>,
    start: u64,
}
fn sample(s: f32) -> i16 {
    (s.clamp(-1., 1.) * 32767.).round() as i16
}
impl Session {
    pub(super) fn open(job: &Job, m: &registry::ModelInfo) -> Result<Self, String> {
        executable()?;
        let p = &job.settings;
        let key = crate::services::credential(job.credentials.clone(), &account(&m.provider_id))?
            .filter(|s| !s.trim().is_empty())
            .ok_or("无法读取该供应商的 API Key")?;
        let mut req = Request {
            model: m.id.clone(),
            provider: m.provider_id.clone(),
            key,
            audio: None,
            terms: p.hotwords().collect(),
            context: p.context.clone(),
            bailian: p.bailian.clone(),
        };
        let cancel = job.cancel.clone();
        if cancel.load(Ordering::Acquire) {
            return Err("已取消识别".into());
        }
        let input = if m.category == "file" {
            let file = TemporaryFile::create_readable().map_err(|e| e.to_string())?;
            req.audio = Some(file.readable_path().into());
            let writer = hound::WavWriter::new(
                BufWriter::new(file.writer().try_clone().map_err(|e| e.to_string())?),
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 16000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
            .map_err(|e| e.to_string())?;
            Input::Wave(file, writer, req)
        } else {
            let proc = Process::start(req)?;
            if !matches!(
                proc.next(&cancel, Instant::now() + Duration::from_secs(25))?,
                Reply::Ready
            ) {
                return Err("云端连接失败".into());
            }
            Input::Live(proc)
        };
        Ok(Self {
            input,
            cancel,
            start: 0,
        })
    }

    pub(super) fn accept(&mut self, pcm: &[f32], elapsed: u64) -> Result<Output, String> {
        let mut out = Output::default();
        if self.cancel.load(Ordering::Acquire) {
            return Err("已取消识别".into());
        }
        match &mut self.input {
            Input::Wave(_, writer, _) => {
                for &s in pcm {
                    writer.write_sample(sample(s)).map_err(|e| e.to_string())?
                }
            }
            Input::Live(proc) => {
                while let Ok(reply) = proc.replies.try_recv() {
                    consume(&mut out, &mut self.start, elapsed, reply)?;
                }
                for frame in pcm.chunks(32000) {
                    let bytes = frame
                        .iter()
                        .flat_map(|&s| sample(s).to_le_bytes())
                        .collect();
                    proc.input
                        .try_send(bytes)
                        .map_err(|_| "云端识别连接中断或处理过慢")?;
                }
            }
        }
        Ok(out)
    }
    pub(super) fn finish(mut self, elapsed: u64) -> Result<Output, String> {
        if self.cancel.load(Ordering::Acquire) {
            return Err("已取消识别".into());
        }
        if elapsed == 0 {
            return Err("没有可识别的音频".into());
        }
        let (proc, _file, timeout) = match self.input {
            Input::Wave(file, writer, req) => {
                writer.finalize().map_err(|e| e.to_string())?;
                (Process::start(req)?, Some(file), 1810)
            }
            Input::Live(proc) => {
                proc.input
                    .try_send(vec![])
                    .map_err(|_| "云端识别连接中断或处理过慢")?;
                (proc, None, 20)
            }
        };
        let until = Instant::now() + Duration::from_secs(timeout);
        let mut out = Output::default();
        loop {
            let reply = proc.next(&self.cancel, until)?;
            if matches!(reply, Reply::Done) {
                out.partial = None;
                return Ok(out);
            }
            consume(&mut out, &mut self.start, elapsed, reply)?;
        }
    }
}
fn consume(out: &mut Output, start: &mut u64, elapsed: u64, reply: Reply) -> Result<(), String> {
    match reply {
        Reply::Partial(text) => out.partial = Some(text),
        Reply::Final(text) => {
            if !text.trim().is_empty() {
                let end = elapsed.max(*start + 1);
                out.finals.push((
                    Cue {
                        start: *start,
                        end,
                        text,
                    },
                    vec![],
                ));
                *start = end;
            }
            out.partial = None;
        }
        Reply::Transcript(segments) => {
            for s in segments {
                if s.text.trim().is_empty() {
                    continue;
                }
                let words = s
                    .words
                    .into_iter()
                    .filter(|(a, b, v)| a < b && !v.is_empty())
                    .map(|(start, end, text)| Cue { start, end, text })
                    .collect::<Vec<_>>();
                let begin = if s.end > s.start {
                    s.start
                } else {
                    words.first().map_or(*start, |w| w.start)
                };
                let end = if s.end > begin {
                    s.end
                } else {
                    words.last().map_or(elapsed, |w| w.end).max(begin + 1)
                };
                out.finals.push((
                    Cue {
                        start: begin,
                        end,
                        text: s.text,
                    },
                    words,
                ));
                *start = end;
            }
        }
        Reply::Error(e) => return Err(e),
        _ => return Err("云端识别响应顺序异常".into()),
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asr_route_gates_by_scene_key_and_visibility() {
        let mut p = Preferences::default();
        let usage = Recognition::Captions;
        let model = models().find(|m| m.id == "seed-asr-realtime-2.0").unwrap();
        p.selection.online_asr.insert(usage, model.id.clone());
        assert!(p.online_asr(usage).is_err());
        p.asr_keys.insert(model.provider_id.clone());
        assert_eq!(p.online_asr(usage).unwrap().unwrap().id, model.id);
        assert!(!p.offers_asr(model, Recognition::Recording));
        p.asr_visibility.insert(model.id.clone(), false);
        assert!(p.online_asr(usage).is_err());
        p.execution = ExecutionMode::Local;
        assert!(p.online_asr(usage).unwrap().is_none());
        p.execution = ExecutionMode::Custom;
        p.select_local_asr(usage, SpeechModel::FunAsr);
        assert!(p.online_asr(usage).unwrap().is_none());
    }
    #[test]
    fn sdk_transcript_preserves_words_and_missing_duration() {
        let mut out = Output::default();
        consume(
            &mut out,
            &mut 0,
            2000,
            Reply::Transcript(vec![wire::Segment {
                start: 0,
                end: 0,
                text: "示例".into(),
                words: vec![(150, 600, "示例".into())],
            }]),
        )
        .unwrap();
        assert_eq!(out.finals[0].0.start, 150);
        assert_eq!(out.finals[0].1[0].end, 600);
    }
}
