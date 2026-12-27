use super::audio_player::StreamingAudioPlayer;
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cloud::{
    TemporaryFile,
    wire::{Interpret, Interpreted, Reply},
};
use std::time::Instant;

pub(crate) type Bus = tokio::sync::broadcast::Sender<Arc<Vec<u8>>>;
pub(crate) const TARGETS: [(&str, &str); 29] = [
    ("en", "英语 (English)"),
    ("zh", "中文 (简体/普通话)"),
    ("ja", "日语 (日本語)"),
    ("ko", "韩语 (한국어)"),
    ("fr", "法语 (Français)"),
    ("de", "德语 (Deutsch)"),
    ("es", "西班牙语 (Español)"),
    ("pt", "葡萄牙语 (Português)"),
    ("ru", "俄语 (Русский)"),
    ("it", "意大利语 (Italiano)"),
    ("ar", "阿拉伯语 (العربية)"),
    ("th", "泰语 (ไทย)"),
    ("vi", "越南语 (Tiếng Việt)"),
    ("id", "印度尼西亚语"),
    ("ms", "马来语"),
    ("hi", "印地语"),
    ("tr", "土耳其语"),
    ("nl", "荷兰语"),
    ("pl", "波兰语"),
    ("sv", "瑞典语"),
    ("nb", "挪威语"),
    ("da", "丹麦语"),
    ("fi", "芬兰语"),
    ("cs", "捷克语"),
    ("he", "希伯来语"),
    ("fa", "波斯语"),
    ("ur", "乌尔都语"),
    ("is", "冰岛语"),
    ("fil", "菲律宾语"),
];
pub(crate) const PRESETS: [&str; 6] = ["Tina", "Cherry", "Nofish", "Jada", "Dylan", "Sunny"];
pub(crate) const VOICES: [(&str, &str); 3] = [
    ("once", "声音克隆（首次锁定）"),
    ("always", "声音克隆（每句跟随）"),
    ("preset", "预设音色"),
];

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum Route {
    #[default]
    Obs,
    Device,
    Both,
    Silent,
}
impl Route {
    pub fn obs(self) -> bool {
        matches!(self, Self::Obs | Self::Both)
    }
    pub fn local(self) -> bool {
        matches!(self, Self::Device | Self::Both)
    }
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub model: String,
    pub input: String,
    pub system: bool,
    #[serde(default)]
    pub system_device: String,
    pub target: String,
    pub voice: String,
    pub preset: String,
    pub route: Route,
    pub output: String,
    pub monitor: bool,
    pub headphones: String,
    pub subtitles: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            model: String::new(),
            input: String::new(),
            system: false,
            system_device: String::new(),
            target: "en".into(),
            voice: "once".into(),
            preset: "Tina".into(),
            route: Route::Obs,
            output: String::new(),
            monitor: false,
            headphones: String::new(),
            subtitles: true,
        }
    }
}
impl Settings {
    pub fn device(&self) -> Device {
        if self.system {
            Device::Output(self.system_device.clone())
        } else {
            Device::Input(self.input.clone())
        }
    }
    fn options(&self) -> Interpret {
        Interpret {
            target: self.target.clone(),
            voice: self.voice.clone(),
            preset: self.preset.clone(),
            audio: self.route != Route::Silent,
        }
    }
}
impl Preferences {
    pub(crate) fn interpreter(&self) -> Result<cloud::Choice, &'static str> {
        if self.execution == crate::application::ExecutionMode::Local {
            return Err("纯本地模式下无法使用云端同传");
        }
        let p = &self.interpret;
        if !TARGETS.iter().any(|e| e.0 == p.target)
            || !VOICES.iter().any(|e| e.0 == p.voice)
            || !PRESETS.contains(&p.preset.as_str())
        {
            return Err("请重新选择目标语言与音色");
        }
        if let Some(found) = self.interpreters().find(|m| m.id == p.model) {
            return Ok(found);
        }
        // 仅在尚未显式选过同传模型时回落到首个可用连接器；已显式绑定模型但不可用时必须拒绝，避免静默切换至另一家付费插件。
        if p.model.trim().is_empty() {
            return self
                .interpreters()
                .next()
                .ok_or("请选择可用的同传模型并配置密钥");
        }
        if let Some(rest) = p.model.strip_prefix("plugin:") {
            let mut parts = rest.splitn(3, ':');
            if let (Some(ext_id), Some(pinned_digest), Some(_)) =
                (parts.next(), parts.next(), parts.next())
                && self
                    .extensions
                    .iter()
                    .any(|e| e.id == ext_id && e.digest != pinned_digest)
            {
                return Err("同传插件版本已变化，请重新选择同传模型");
            }
        }
        Err("所选同传模型不可用，请重新选择同传模型")
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Turn {
    pub source: String,
    pub translation: String,
    pub source_done: bool,
    pub translation_done: bool,
    start: u64,
    end: u64,
    offset: u64,
    bytes: u64,
}
impl Turn {
    pub fn example(source: &str, translation: &str) -> Self {
        Self {
            source: source.into(),
            translation: translation.into(),
            source_done: true,
            translation_done: true,
            ..Default::default()
        }
    }
    pub fn text(&self, mode: usize) -> String {
        let src = self.source.trim();
        let tr = self.translation.trim();
        match mode {
            1 => src.to_owned(),
            2 => {
                // 仅译文模式下译文为空时回退保留原文，避免静默丢弃轮次（对齐主分支 live_interpret.rs）。
                if tr.is_empty() { src } else { tr }.to_owned()
            }
            _ => [src, tr]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
    pub fn empty(&self) -> bool {
        self.source.is_empty() && self.translation.is_empty()
    }
}
#[derive(Default)]
pub struct Record {
    pub turns: Vec<Turn>,
    pcm: Option<TemporaryFile>,
    rate: u32,
    written: u64,
    current: Turn,
}
impl Record {
    pub fn audio_ms(&self) -> u64 {
        (self.written * 500).div_ceil(u64::from(self.rate.max(1)))
    }
    fn text(
        &mut self,
        source: bool,
        text: String,
        done: bool,
        ms: u64,
    ) -> Result<(Turn, bool), String> {
        let turn = &mut self.current;
        if turn.empty() && turn.bytes == 0 {
            turn.start = ms;
        }
        let field = if source {
            &mut turn.source
        } else {
            &mut turn.translation
        };
        if done {
            if !text.trim().is_empty() {
                *field = text
            }
            if source {
                turn.source_done = true;
            } else {
                turn.translation_done = true;
            }
        } else if field.len() + text.len() <= 65536 {
            field.push_str(&text)
        } else {
            return Err("同传单句过长".into());
        }
        let closed = !source && done;
        let snapshot = turn.clone();
        if closed {
            self.commit(ms)
        }
        Ok((snapshot, closed))
    }
    fn commit(&mut self, ms: u64) {
        if self.current.empty() && self.current.bytes == 0 {
            return;
        }
        self.current.end = ms.max(self.current.start + 1);
        self.turns.push(std::mem::take(&mut self.current));
    }
    fn append(&mut self, pcm: &[u8], rate: u32, ms: u64) -> Result<(), String> {
        if self.rate != 0 && rate != self.rate {
            return Err("译音采样率发生变化".into());
        }
        if self.pcm.is_none() {
            self.pcm = Some(TemporaryFile::create().map_err(|e| e.to_string())?)
        }
        self.pcm
            .as_ref()
            .unwrap()
            .write_all_at(pcm, self.written)
            .map_err(|e| e.to_string())?;
        self.rate = rate;
        // 插件可能先结束文本，再发出最后几个语音包。
        let turn = if self.current.translation.is_empty()
            && self.current.bytes == 0
            && let Some(last) = self
                .turns
                .last_mut()
                .filter(|v| ms.saturating_sub(v.end) <= 600)
        {
            last
        } else {
            &mut self.current
        };
        if turn.bytes == 0 {
            turn.offset = self.written;
            if turn.empty() {
                turn.start = ms
            }
        }
        turn.bytes += pcm.len() as u64;
        self.written += pcm.len() as u64;
        Ok(())
    }
}

struct Outputs<'a> {
    players: Vec<StreamingAudioPlayer>,
    bus: Option<&'a Bus>,
}
impl<'a> Outputs<'a> {
    fn open(settings: &Settings, bus: Option<&'a Bus>) -> Result<Self, String> {
        let mut players = Vec::new();
        if settings.route.obs() && bus.is_none() {
            return Err("请先准备 OBS 译音源".into());
        }
        for (active, name) in [
            (settings.route.local(), &settings.output),
            (
                settings.route != Route::Silent && settings.monitor,
                &settings.headphones,
            ),
        ] {
            if !active {
                continue;
            }
            let player = StreamingAudioPlayer::open(Some(name))?;
            if !players
                .iter()
                .any(|v: &StreamingAudioPlayer| v.device_name() == player.device_name())
            {
                players.push(player)
            }
        }
        Ok(Self { players, bus })
    }
    fn play(&self, rate: u32, pcm: &[u8]) {
        if let Some(bus) = self.bus {
            let mut packet = Vec::with_capacity(pcm.len() + 4);
            packet.extend_from_slice(&rate.to_le_bytes());
            packet.extend_from_slice(pcm);
            // 没有 OBS 客户端时广播通道不缓存语音。
            let _ = bus.send(Arc::new(packet));
        }
        if !self.players.is_empty() {
            for player in &self.players {
                player.push_pcm16_mono(pcm, rate)
            }
        }
    }
    fn clear(&self) {
        for player in &self.players {
            player.clear();
        }
    }
}

impl Job {
    pub(super) fn interpret(&self, bus: Option<&Bus>) -> Result<(), String> {
        let settings = &self.settings.interpret;
        let model = self.settings.interpreter()?;
        settings.device().check_input()?;
        let outputs = Outputs::open(settings, bus)?;
        if self.stop.requested() {
            return Ok(());
        }
        self.send(Event::Status("正在连接…"))?;
        let process = match cloud::Process::interpreter(self, model, settings.options()) {
            Err(_) if self.stop.requested() => return Ok(()),
            other => other?,
        };
        if self.stop.requested() {
            return Ok(());
        }
        let start = Instant::now();
        let elapsed = || start.elapsed().as_millis() as u64;
        let mut log = Record::default();
        let mut receive = |reply, play_audio: bool| -> Result<(), String> {
            match reply {
                Reply::Interpreted(Interpreted::Audio { rate, data }) => {
                    if !play_audio || settings.route == Route::Silent {
                        return Ok(());
                    }
                    let pcm = STANDARD.decode(data).map_err(|_| "译音格式无效")?;
                    if pcm.is_empty() {
                        return Ok(());
                    }
                    if pcm.len() % 2 != 0 || !(8000..=96000).contains(&rate) {
                        return Err("译音帧无效".into());
                    }
                    log.append(&pcm, rate, elapsed())?;
                    outputs.play(rate, &pcm);
                }
                Reply::Interpreted(part) => {
                    let (source, text, done) = match part {
                        Interpreted::Source(s, d) => (true, s, d),
                        Interpreted::Translation(s, d) => (false, s, d),
                        _ => unreachable!(),
                    };
                    let (turn, closed) = log.text(source, text, done, elapsed())?;
                    self.send(Event::Interpret(turn, closed))?
                }
                Reply::Error(e) => return Err(e),
                _ => return Err("同传会话意外结束".into()),
            }
            Ok(())
        };
        let result = (|| {
            let mut pending = Vec::new();
            let mut last_send = Instant::now();
            self.audio(
                || Ok(()),
                |_, pcm| {
                    if self.cancel.load(Ordering::Acquire) {
                        return Err("已取消同传".into());
                    }
                    for _ in 0..128 {
                        match process.replies.try_recv() {
                            Ok(reply) => receive(reply, true)?,
                            Err(mpsc::TryRecvError::Empty) => break,
                            Err(_) => return Err("同传服务已退出".into()),
                        }
                    }
                    pending.extend_from_slice(pcm);
                    if pending.len() >= 1600
                        || (!pending.is_empty()
                            && last_send.elapsed() >= Duration::from_millis(120))
                    {
                        last_send = Instant::now();
                        process.audio(&pending)?;
                        pending.clear()
                    }
                    Ok(())
                },
                None,
            )?;
            // 停录收尾前立刻静音截断播放；排空循环只收尾句文本不再推音频，2s 超时视为正常结束。
            outputs.clear();
            if self.cancel.load(Ordering::Acquire) {
                return Err("已取消同传".into());
            }
            process.audio(&pending)?;
            process
                .input
                .as_ref()
                .ok_or("同传服务已关闭")?
                .try_send(Vec::new())
                .map_err(|_| "同传服务中断")?;
            let until = Instant::now() + Duration::from_secs(2);
            loop {
                let r = match process.next(&self.cancel, until) {
                    Ok(Reply::Done) => break,
                    Ok(r) => r,
                    Err(err) => {
                        if self.cancel.load(Ordering::Acquire) {
                            return Err(err);
                        }
                        if Instant::now() >= until || err == "云端同传超时" {
                            break;
                        }
                        return Err(err);
                    }
                };
                receive(r, false)?;
            }
            Ok(())
        })();
        outputs.clear();
        log.commit(elapsed());
        if !log.turns.is_empty() {
            self.send(Event::Interpreted(Arc::new(log)))?;
        }
        result
    }
}

pub(crate) fn outputs() -> Result<Vec<Device>, String> {
    let mut list = vec![Device::Output(String::new())];
    for out in cpal::default_host()
        .output_devices()
        .map_err(|e| e.to_string())?
    {
        list.push(Device::Output(out.name().map_err(|e| e.to_string())?));
    }
    Ok(list)
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct ExportOptions {
    pub kind: usize,
    pub realtime: bool,
    pub translated: bool,
}
impl Record {
    pub fn files(&self, kind: usize) -> Vec<&'static str> {
        match kind {
            1 => vec!["srt"],
            2 => vec!["txt"],
            3 => vec!["wav"],
            _ if self.written > 0 => vec!["wav", "srt", "txt"],
            _ => vec!["srt", "txt"],
        }
    }
    fn timeline(&self, realtime: bool) -> Vec<(u64, u64)> {
        let mut cursor = 0;
        self.turns
            .iter()
            .map(|turn| {
                let start = if realtime {
                    cursor.max(turn.start)
                } else {
                    cursor
                };
                let duration = if turn.bytes > 0 {
                    (turn.bytes * 500 / u64::from(self.rate)).max(300)
                } else {
                    turn.end
                        .saturating_sub(turn.start)
                        .clamp(800, if realtime { u64::MAX } else { 5000 })
                };
                let end = start + duration;
                cursor = end + if !realtime { 250 } else { 0 };
                (start, end)
            })
            .collect()
    }
    fn wav(&self, file: std::fs::File, positions: &[(u64, u64)]) -> Result<(), String> {
        let pcm = self.pcm.as_ref().ok_or("没有可导出的译音")?;
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: self.rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(std::io::BufWriter::new(file), spec)
            .map_err(|e| e.to_string())?;
        let mut buf = [0; 32768];
        let mut cursor = 0;
        for (turn, &(start, end)) in self.turns.iter().zip(positions) {
            let target = if turn.bytes == 0 { end } else { start } * u64::from(self.rate) / 1000;
            if target.max(cursor) + turn.bytes / 2 > u64::from(u32::MAX - 64) / 2 {
                return Err("超过 WAV 文件长度上限".into());
            }
            while cursor < target {
                writer.write_sample(0i16).map_err(|e| e.to_string())?;
                cursor += 1
            }
            let mut done = 0;
            while done < turn.bytes {
                let n = (turn.bytes - done).min(buf.len() as u64) as usize;
                pcm.read_exact_at(&mut buf[..n], turn.offset + done)
                    .map_err(|e| e.to_string())?;
                for pair in buf[..n].chunks_exact(2) {
                    writer
                        .write_sample(i16::from_le_bytes([pair[0], pair[1]]))
                        .map_err(|e| e.to_string())?;
                }
                cursor += n as u64 / 2;
                done += n as u64;
            }
        }
        writer.finalize().map_err(|e| e.to_string())
    }

    pub(crate) fn export(&self, path: PathBuf, options: ExportOptions) -> Result<usize, String> {
        use crate::application::{Export, export_text};
        use std::io::Write;
        let positions = self.timeline(options.realtime);
        let cues = self
            .turns
            .iter()
            .zip(&positions)
            .filter_map(|(turn, &(start, end))| {
                let text = turn
                    .text(if options.translated { 2 } else { 0 })
                    .replace(['\r', '\n'], "\u{2028}");
                (!text.is_empty()).then_some(Cue {
                    start,
                    end,
                    text,
                    speaker: None,
                })
            })
            .collect::<Vec<_>>();
        let srt_lines = cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let plain = cues
            .iter()
            .map(|c| c.text.replace('\u{2028}', "\n"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let files = self.files(options.kind);
        if plain.is_empty() && options.kind != 3 {
            return Err("没有可导出的文字".into());
        }
        let srt = if files.contains(&"srt") {
            export_text(&cues, &srt_lines, Export::Srt)?
        } else {
            String::new()
        };
        let raw_base = path.to_string_lossy();
        let base_str = ["wav", "srt", "txt"]
            .into_iter()
            .find_map(|known| {
                let suffix = format!(".{known}");
                let cut = raw_base.len().checked_sub(suffix.len())?;
                (cut > 0
                    && raw_base.is_char_boundary(cut)
                    && raw_base[cut..].eq_ignore_ascii_case(&suffix))
                .then(|| &raw_base[..cut])
            })
            .unwrap_or(&raw_base);
        for ext in &files {
            let out_path = PathBuf::from(format!("{base_str}.{ext}"));
            let mut file = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
            if *ext == "wav" {
                self.wav(file, &positions)?
            } else {
                let data = if *ext == "srt" {
                    srt.clone()
                } else {
                    plain.clone()
                };
                file.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
            }
        }
        Ok(files.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpreter_auto_selects_default_and_guards_local_mode_and_digest_change() {
        let mut p = Preferences::default();
        assert!(p.interpreter().is_err());
        p.extensions.push(cloud::wire::Extension {
            id: "example".into(),
            digest: "test".into(),
            models: vec![cloud::wire::ExtensionModel {
                id: "speech".into(),
                category: "liveInterpret".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let id = p.interpreters().next().unwrap().id;
        assert_eq!(p.interpreter().unwrap().id, id);
        p.interpret.model = id;
        assert!(p.interpreter().is_ok());
        assert!(p.plugin_choices(None).next().is_none());
        p.execution = crate::application::ExecutionMode::Local;
        assert!(p.interpreter().is_err());
        p.execution = crate::application::ExecutionMode::Custom;
        p.extensions[0].digest = "other".into();
        assert!(p.interpreter().is_err());
        // 原选插件被卸载且存在另一家插件时，绝不静默切换到未选定的付费插件。
        p.extensions[0].id = "another-paid".into();
        assert!(p.interpreter().is_err());
    }

    #[test]
    fn interpreter_closes_deltas_and_preserves_partial_tail() {
        let mut r = Record::default();
        r.text(true, "测试".into(), false, 20).unwrap();
        r.text(true, "测试文本".into(), true, 160).unwrap();
        r.text(false, "Test".into(), false, 200).unwrap();
        r.text(false, String::new(), true, 260).unwrap();
        r.text(true, "末句".into(), false, 500).unwrap();
        r.commit(800);
        assert_eq!(r.turns[0].text(0), "测试文本\nTest");
        assert_eq!(r.turns[1].text(0), "末句");
        assert_eq!(r.timeline(false), [(0, 800), (1050, 1850)]);
    }

    #[test]
    fn interpreter_bundle_aligns_trailing_pcm_with_captions_and_allows_overwrite() {
        let mut r = Record::default();
        r.text(true, "测试".into(), true, 10).unwrap();
        r.text(false, "Test".into(), true, 40).unwrap();
        r.append(&[0; 1600], 8000, 50).unwrap();
        r.text(false, "Example".into(), false, 1200).unwrap();
        r.append(&[0; 800], 8000, 1230).unwrap();
        r.commit(1300);
        assert_eq!(r.timeline(true), [(10, 310), (1200, 1500)]);
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        assert_eq!(r.export(path.clone(), Default::default()).unwrap(), 3);
        assert_eq!(r.export(path.clone(), Default::default()).unwrap(), 3);
        let text = std::fs::read_to_string(path.with_extension("srt")).unwrap();
        assert!(text.contains("00:00:00,550 --> 00:00:00,850"));
        assert_eq!(
            hound::WavReader::open(path.with_extension("wav"))
                .unwrap()
                .duration(),
            4800
        );
        for ext in r.files(0) {
            std::fs::remove_file(path.with_extension(ext)).unwrap()
        }
    }

    #[test]
    fn settings_system_device_defaults_empty_and_flows_to_output_device() {
        let legacy: Settings = serde_json::from_str(r#"{"system":true}"#).unwrap();
        assert_eq!(legacy.system_device, "");
        assert_eq!(legacy.device(), Device::Output(String::new()));

        let custom = Settings {
            system: true,
            system_device: "Virtual Cable".into(),
            ..Default::default()
        };
        assert_eq!(custom.device(), Device::Output("Virtual Cable".into()));
    }
}
