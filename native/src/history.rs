use crate::{
    application::Page,
    picker::{HISTORY_STATUS, HISTORY_TYPES, Picker, dropdown},
    state::Studio,
    widgets::*,
};
use chrono::{Local, TimeZone};
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};
use uuid::Uuid;

use crate::correction::{classify_correction, has_sensitive_content};
#[path = "expression.rs"]
mod expression;
#[cfg(windows)]
pub(crate) fn preview_learning(s: Studio, mode: &str) {
    expression::preview(s, mode)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
enum Learning {
    #[default]
    None,
    Pending,
    Candidate,
    Active,
    Disabled,
    Rejected,
}

const KEY: &str = "dictation-history";
const USAGE_KEY: &str = "sayit-usage-totals";
const LEARNING_KEY: &str = "sayit-learning-memory";
const PAGE_SIZE: usize = 30;
const AUTO_DISABLE_NEGATIVE_THRESHOLD: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StatusTone {
    Normal,
    Cancelled,
    Interrupted,
    Error,
    Live,
}

fn status_badge_spec<'a>(status: &'a str, error: &str) -> (StatusTone, &'a str) {
    match status {
        "已完成" => (StatusTone::Normal, "已完成"),
        "已取消" => (StatusTone::Cancelled, "主动取消"),
        "失败" => {
            if error.contains("中断") {
                (StatusTone::Interrupted, "异常中断")
            } else {
                (StatusTone::Error, "异常错误")
            }
        }
        "已识别" => (StatusTone::Live, "实时已保存"),
        "已处理" => (StatusTone::Live, "结果已保存，待输入"),
        other => (StatusTone::Normal, other),
    }
}

fn render_status_badge(status: &str, error: &str) -> View {
    let t = theme();
    let (tone, raw_label) = status_badge_spec(status, error);
    let label = crate::i18n::t(raw_label).into_owned();
    let dot = |color: Rgba| view().w(px(5.)).h(px(5.)).rounded(px(999.)).bg(color);
    match tone {
        StatusTone::Normal => view()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .child(dot(rgba((t.success << 8) | 0xb3)))
            .child(raw_line(label, 11.5, t.subtle)),
        StatusTone::Cancelled => view()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(4.))
            .bg(rgb(t.well))
            .border_1()
            .border_color(rgb(t.line))
            .child(dot(rgb(t.subtle)))
            .child(raw_line(label, 11.5, t.muted)),
        StatusTone::Interrupted => view()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(4.))
            .bg(rgba((t.warn << 8) | 0x1a))
            .border_1()
            .border_color(rgba((t.warn << 8) | 0x45))
            .child(dot(rgb(t.warn)))
            .child(raw_line(label, 11.5, t.warn)),
        StatusTone::Error => view()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(4.))
            .bg(rgba((t.err << 8) | 0x16))
            .border_1()
            .border_color(rgba((t.err << 8) | 0x3d))
            .child(dot(rgb(t.err)))
            .child(raw_line(label, 11.5, t.err)),
        StatusTone::Live => view()
            .flex_row()
            .items_center()
            .gap(px(5.))
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(4.))
            .bg(rgb(t.soft))
            .border_1()
            .border_color(rgb(t.soft_border))
            .child(dot(rgb(t.accent)))
            .child(raw_line(label, 11.5, t.accent)),
    }
}

fn cutoff_ts(retention_days: u32) -> i64 {
    Local::now().timestamp() - i64::from(retention_days.clamp(1, 3650)) * 86_400
}

fn history_dir() -> Option<std::path::PathBuf> {
    crate::settings_ext::cached_effective_data_dir()
        .or_else(crate::settings_ext::effective_data_dir)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageTotals {
    pub actions: u64,
    pub chars: u64,
    pub spoken_ms: u64,
    pub saved_ms: u64,
}

impl UsageTotals {
    pub fn add(&mut self, text: &str, spoken_ms: u64) {
        self.actions += 1;
        self.chars += text.chars().filter(|v| !v.is_whitespace()).count() as u64;
        let cjk = text
            .chars()
            .filter(|v| matches!(*v as u32, 0x3400..=0x9fff | 0xf900..=0xfaff))
            .count();
        let words = text
            .split_whitespace()
            .filter(|word| word.chars().any(|c| c.is_ascii_alphabetic()))
            .count();
        self.spoken_ms += spoken_ms;
        self.saved_ms += ((cjk + words) as u64 * 1500).saturating_sub(spoken_ms);
    }

    pub fn format_line(&self) -> String {
        format!(
            "成功 {} 次 · 输出 {} 字 · 口述 {} · 估算节省 {}",
            self.actions,
            self.chars,
            duration_text(self.spoken_ms),
            duration_text(self.saved_ms)
        )
    }

    fn seed_from(records: &[Record]) -> Self {
        let mut totals = Self::default();
        for e in records.iter().filter(|r| {
            !r.stats_excluded && r.kind == Page::Dictation.name() && r.status == "已完成"
        }) {
            let text = if e.text.trim().is_empty() {
                &e.original
            } else {
                &e.text
            };
            totals.add(text, e.spoken_ms);
        }
        totals
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LearnedRule {
    pub id: Uuid,
    pub record_id: Option<Uuid>,
    pub pairs: Vec<(String, String)>,
    pub app_name: String,
    pub scope: String,
    pub scope_locked_app: bool,
    pub origin: String,
    pub active: bool,
    #[serde(default)]
    pub candidate: bool,
    pub evidence_count: u32,
    pub confirmed_count: u32,
    pub negative_count: u32,
    pub created_at: i64,
    pub updated_at: Option<i64>,
    pub last_used_at: Option<i64>,
    pub seen_apps: Vec<String>,
}

impl Default for LearnedRule {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            record_id: None,
            pairs: Vec::new(),
            app_name: String::new(),
            scope: "app".into(),
            scope_locked_app: false,
            origin: "observed".into(),
            active: true,
            candidate: false,
            evidence_count: 1,
            confirmed_count: 1,
            negative_count: 0,
            created_at: Local::now().timestamp(),
            updated_at: None,
            last_used_at: None,
            seen_apps: Vec::new(),
        }
    }
}

impl LearnedRule {
    pub fn effective_ts(&self) -> i64 {
        [self.last_used_at, self.updated_at]
            .into_iter()
            .flatten()
            .filter(|&ts| ts > 0)
            .max()
            .unwrap_or(self.created_at)
    }

    pub fn matches_app(&self, app_name: &str) -> bool {
        if self.scope == "global" {
            return true;
        }
        let app = app_name.trim();
        let rule_app = self.app_name.trim();
        if app.is_empty() || rule_app.is_empty() {
            return false;
        }
        rule_app.eq_ignore_ascii_case(app)
    }

    pub fn hotword_suggestion(&self) -> Option<&str> {
        if self.evidence_count < 3 {
            return None;
        }
        self.pairs.iter().find_map(|(_, after)| {
            let trimmed = after.trim();
            (!trimmed.is_empty()
                && trimmed.chars().count() <= 32
                && trimmed.chars().any(|c| c.is_alphanumeric())
                && !has_sensitive_content(trimmed))
            .then_some(trimmed)
        })
    }

    fn note_app(&mut self, app_name: &str) {
        let app = app_name.trim();
        if app.is_empty() {
            return;
        }
        if self.app_name.is_empty() {
            self.app_name = app.to_owned();
        }
        if !self.seen_apps.iter().any(|a| a.eq_ignore_ascii_case(app)) {
            self.seen_apps.push(app.to_owned());
        }
        // 在至少两个不同应用中反复出现时自动提升为全局规则（手动锁定仅限此应用后不再自动反弹）。
        if !self.scope_locked_app && self.seen_apps.len() >= 2 {
            self.scope = "global".into();
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AssistantConversationTurn {
    pub question: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user_payload: String,
    pub assistant: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AssistantConversationMeta {
    pub turns: Vec<AssistantConversationTurn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_allow_web: Option<bool>,
}

fn history_audio_dir() -> Option<std::path::PathBuf> {
    history_dir().map(|d| d.join("history-audio"))
}

fn save_history_wav_in_dir(dir: &std::path::Path, record_id: Uuid, pcm: &[i16]) -> Option<String> {
    if pcm.is_empty() {
        return None;
    }
    std::fs::create_dir_all(dir).ok()?;
    let filename = format!("{record_id}.wav");
    let path = dir.join(&filename);
    let tmp_path = dir.join(format!("{record_id}.wav.tmp"));
    let write_res = (|| -> Result<(), String> {
        let file = std::fs::File::create(&tmp_path).map_err(|e| e.to_string())?;
        let mut writer = hound::WavWriter::new(
            std::io::BufWriter::new(file),
            hound::WavSpec {
                channels: 1,
                sample_rate: 16_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .map_err(|e| e.to_string())?;
        for &sample in pcm {
            writer.write_sample(sample).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
        crate::atomic_file::replace_file_io(&tmp_path, &path).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return None;
    }
    Some(filename)
}

pub(crate) fn save_history_wav(record_id: Uuid, pcm: &[i16]) -> Option<String> {
    let dir = history_audio_dir()?;
    save_history_wav_in_dir(&dir, record_id, pcm)
}

pub(crate) fn history_wav_path(filename: &str) -> Option<std::path::PathBuf> {
    let trimmed = filename.trim();
    if trimmed.is_empty() || trimmed.contains(['\\', '/', ':']) {
        return None;
    }
    let path = history_audio_dir()?.join(trimmed);
    path.is_file().then_some(path)
}

fn delete_history_wav_in_dir(dir: &std::path::Path, filename: &str) {
    let trimmed = filename.trim();
    if trimmed.is_empty() || trimmed.contains(['\\', '/', ':']) {
        return;
    }
    let _ = std::fs::remove_file(dir.join(trimmed));
}

pub(crate) fn delete_history_wav(filename: &str) {
    if let Some(dir) = history_audio_dir() {
        delete_history_wav_in_dir(&dir, filename);
    }
}

/// 设置处于只读保护时，内存中的保留天数只是回退默认值而非用户真实设置；
/// 统一在此关闭启动、24 小时定时与插入新记录路径的自动过期清理（不影响用户主动删除）。
fn auto_prune_allowed() -> bool {
    !crate::settings::is_storage_corrupt_readonly()
}

fn is_expired_record(record: &Record, cutoff: i64) -> bool {
    auto_prune_allowed() && !record.transient && record.created_at > 0 && record.created_at < cutoff
}

fn retain_unexpired_learned_rules(rules: &mut Vec<LearnedRule>, cutoff: i64) -> bool {
    if !auto_prune_allowed() {
        return false;
    }
    let before = rules.len();
    rules.retain(|r| r.effective_ts() <= 0 || r.effective_ts() >= cutoff);
    rules.len() != before
}

fn retain_unexpired_records(items: &mut Vec<Record>, cutoff: i64) -> (bool, Vec<String>) {
    let mut pruned_any = false;
    let mut expired_audio = Vec::new();
    items.retain(|record| {
        let expired = is_expired_record(record, cutoff);
        if expired {
            pruned_any = true;
            if !record.audio_file.is_empty() {
                expired_audio.push(record.audio_file.clone());
            }
        }
        !expired
    });
    (pruned_any, expired_audio)
}

/// 过期清理必须先写库成功再删录音，写库失败时保留记录与磁盘 WAV。
fn persist_pruned_records_in_dir(
    dir: &std::path::Path,
    items: &mut Vec<Record>,
    cutoff: i64,
    force_save: bool,
) -> Result<bool, String> {
    let mut next = items.clone();
    let (pruned_any, expired_audio) = retain_unexpired_records(&mut next, cutoff);
    if !pruned_any && !force_save {
        return Ok(false);
    }
    crate::history_db::save_all_records(dir, &next)?;
    *items = next;
    let audio_dir = dir.join("history-audio");
    for wav in &expired_audio {
        delete_history_wav_in_dir(&audio_dir, wav);
    }
    Ok(pruned_any)
}

fn cleanup_stale_wav_temps() {
    let Some(dir) = history_audio_dir() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".wav.tmp"))
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn clear_all_history_wavs() {
    if let Some(dir) = history_audio_dir() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

static AUDIO_PLAYBACK_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn stop_history_playback() {
    AUDIO_PLAYBACK_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

fn build_playback_stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Vec<f32>,
    channels: usize,
    step: f64,
    my_gen: u64,
    done_tx: std::sync::mpsc::SyncSender<()>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    use cpal::traits::DeviceTrait;
    let mut at = 0.0f64;
    dev.build_output_stream(
        config,
        move |buf: &mut [T], _| {
            if at as usize >= samples.len()
                || AUDIO_PLAYBACK_GEN.load(std::sync::atomic::Ordering::Acquire) != my_gen
            {
                buf.fill(T::from_sample(0.0f32));
                let _ = done_tx.try_send(());
                return;
            }
            for frame in buf.chunks_exact_mut(channels) {
                let i = at as usize;
                let a = samples.get(i).copied().unwrap_or(0.0);
                let b = samples.get(i + 1).copied().unwrap_or(a);
                let sample = T::from_sample((a + (b - a) * at.fract() as f32).clamp(-1.0, 1.0));
                frame.fill(sample);
                at += step;
            }
        },
        |_| {},
        None,
    )
}

fn play_history_wav(
    s: Studio,
    filename: &str,
    playing: Signal<Option<Uuid>>,
    id: Uuid,
    message: Signal<String>,
) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let Some(path) = history_audio_dir().map(|d| d.join(filename)) else {
        message.set("找不到历史录音目录".into());
        return;
    };
    let mut reader = match hound::WavReader::open(&path) {
        Ok(r) => r,
        Err(_) => {
            message.set("该条历史录音文件已不存在".into());
            return;
        }
    };
    let wav_rate = reader.spec().sample_rate.max(8_000);
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .filter_map(Result::ok)
        .map(|s| s as f32 / 32768.0)
        .collect();
    if samples.is_empty() {
        return;
    }
    let my_gen = AUDIO_PLAYBACK_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
    playing.set(Some(id));
    s.spawn_app(async move {
        let done_ok = nsh_core::element::blocking(move || -> Result<(), String> {
            let host = cpal::default_host();
            let device = host
                .default_output_device()
                .ok_or_else(|| "未找到系统默认音频输出设备".to_owned())?;
            let supported = device
                .default_output_config()
                .map_err(|e| format!("读取音频输出配置失败：{e}"))?;
            let fmt = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let channels = config.channels as usize;
            let step = wav_rate as f64 / config.sample_rate.0 as f64;
            let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<()>(1);
            let stream = match fmt {
                cpal::SampleFormat::F32 => {
                    build_playback_stream::<f32>(&device, &config, samples, channels, step, my_gen, done_tx)
                }
                cpal::SampleFormat::I16 => {
                    build_playback_stream::<i16>(&device, &config, samples, channels, step, my_gen, done_tx)
                }
                cpal::SampleFormat::U16 => {
                    build_playback_stream::<u16>(&device, &config, samples, channels, step, my_gen, done_tx)
                }
                cpal::SampleFormat::I32 => {
                    build_playback_stream::<i32>(&device, &config, samples, channels, step, my_gen, done_tx)
                }
                other => return Err(format!("不支持的音频输出格式：{other:?}")),
            }
            .map_err(|e| format!("播放历史录音失败：{e}"))?;
            stream
                .play()
                .map_err(|e| format!("启动录音回放失败：{e}"))?;
            while AUDIO_PLAYBACK_GEN.load(std::sync::atomic::Ordering::Acquire) == my_gen {
                if done_rx
                    .recv_timeout(std::time::Duration::from_millis(60))
                    .is_ok()
                {
                    break;
                }
            }
            Ok(())
        })
        .await;
        if AUDIO_PLAYBACK_GEN.load(std::sync::atomic::Ordering::Acquire) == my_gen {
            let _ = playing.try_set(None);
        }
        if let Ok(Err(err)) = done_ok {
            let _ = message.try_set(err);
        }
    });
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub(crate) id: Uuid,
    pub(crate) kind: String,
    pub(crate) status: String,
    pub text: String,
    pub created_at: i64,
    pub spoken_ms: u64,
    pub source: String,
    pub original: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub app_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub audio_file: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub smart_input: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub smart_output: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub smart_processing_applied: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub final_text_confidence: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub final_text_source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub correction_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub assistant_meta: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub applied_rule_ids: Vec<Uuid>,
    learning: Learning,
    pairs: Vec<(String, String)>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stats_excluded: bool,
    #[serde(skip)]
    transient: bool,
    #[serde(skip)]
    pub question_service: Option<crate::application::Service>,
}

impl Default for Record {
    fn default() -> Self {
        Self::new("语音输入", "已完成", String::new())
    }
}

impl Record {
    pub fn new(kind: &str, status: &str, text: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind: kind.into(),
            status: status.into(),
            text,
            created_at: Local::now().timestamp(),
            spoken_ms: 0,
            source: String::new(),
            original: String::new(),
            app_name: String::new(),
            audio_file: String::new(),
            smart_input: String::new(),
            smart_output: String::new(),
            error: String::new(),
            smart_processing_applied: false,
            final_text_confidence: String::new(),
            final_text_source: String::new(),
            correction_kind: String::new(),
            assistant_meta: String::new(),
            applied_rule_ids: Vec::new(),
            learning: Learning::None,
            pairs: vec![],
            stats_excluded: false,
            transient: true,
            question_service: None,
        }
    }
    pub(crate) fn is_transient(&self) -> bool {
        self.transient
    }
    pub(crate) fn mark_persisted_loaded(&mut self) {
        self.transient = false;
    }
    pub(crate) fn is_persisted_dictation(&self) -> bool {
        !self.transient && self.kind == Page::Dictation.name() && self.status == "已完成"
    }
    #[cfg(test)]
    pub(crate) fn mark_persisted(&mut self) {
        self.transient = false;
    }
    pub(crate) fn is_learnable_kind(&self) -> bool {
        self.kind == Page::Dictation.name() || self.kind == crate::engine::Task::Edit.usage()
    }
    pub(crate) fn primary_text(&self) -> &str {
        if self.text.trim().is_empty() && !self.source.trim().is_empty() {
            &self.source
        } else {
            &self.text
        }
    }
    pub fn edit(&mut self, next: String) {
        self.edit_with_learning(next, true);
    }
    pub fn edit_with_learning(&mut self, next: String, allow_learning: bool) {
        self.apply_edit_inner(next, "keyboard", "high", allow_learning, false);
    }
    pub fn edit_observed(
        &mut self,
        next: String,
        source: &str,
        confidence: &str,
        allow_learning: bool,
    ) {
        self.apply_edit_inner(next, source, confidence, allow_learning, false);
    }
    pub fn edit_manual(&mut self, next: String, allow_learning: bool) {
        self.apply_edit_inner(next, "manual", "confirmed", allow_learning, true);
    }
    fn apply_edit_inner(
        &mut self,
        next: String,
        source: &str,
        confidence: &str,
        allow_learning: bool,
        manual_confirm: bool,
    ) {
        let unchanged = self.primary_text() == next;
        if unchanged && !self.original.is_empty() {
            if manual_confirm {
                self.final_text_source = "manual".into();
                self.final_text_confidence = "confirmed".into();
                if allow_learning
                    && self.is_learnable_kind()
                    && self.original.len().max(self.text.len()) <= 4096
                {
                    let result = classify_correction(&self.original, &self.text);
                    self.correction_kind = result.kind.to_owned();
                    if result.kind == "lexical" {
                        self.pairs = result
                            .candidates
                            .into_iter()
                            .map(|c| (c.before, c.after))
                            .collect();
                        self.learning = if !self.pairs.is_empty() {
                            Learning::Active
                        } else {
                            Learning::Pending
                        };
                    } else if matches!(
                        result.kind,
                        "punctuation" | "format" | "style" | "rewrite"
                    ) {
                        self.pairs.clear();
                        self.learning = Learning::Active;
                    }
                }
            }
            return;
        }
        if unchanged {
            return;
        }
        if self.original.is_empty() {
            self.original = if self.text.trim().is_empty() && !self.source.trim().is_empty() {
                self.source.clone()
            } else {
                std::mem::take(&mut self.text)
            };
        }
        self.text = next;
        if self.original == self.text {
            self.original.clear();
            self.final_text_confidence.clear();
            self.final_text_source.clear();
            self.correction_kind.clear();
            self.learning = Learning::None;
            self.pairs.clear();
            return;
        }
        self.final_text_source = source.into();
        self.final_text_confidence = confidence.into();
        self.learning = Learning::None;
        self.pairs.clear();
        self.correction_kind.clear();
        if allow_learning
            && self.is_learnable_kind()
            && !self.original.is_empty()
            && self.original.len().max(self.text.len()) <= 4096
        {
            let result = classify_correction(&self.original, &self.text);
            self.correction_kind = result.kind.to_owned();
            if result.kind == "lexical" {
                self.pairs = result
                    .candidates
                    .into_iter()
                    .map(|c| (c.before, c.after))
                    .collect();
                self.learning = if manual_confirm && !self.pairs.is_empty() {
                    Learning::Active
                } else if confidence == "medium" {
                    Learning::Pending
                } else if !self.pairs.is_empty() {
                    Learning::Candidate
                } else {
                    Learning::Pending
                };
            } else if matches!(
                result.kind,
                "punctuation" | "format" | "style" | "rewrite"
            ) {
                self.learning = if manual_confirm {
                    Learning::Active
                } else {
                    Learning::Pending
                };
            }
        }
    }
    fn matches(&self, kind: usize, status: usize, query: &str) -> bool {
        (kind == 0 || self.kind == HISTORY_TYPES[kind])
            && (status == 0
                || self.status == crate::picker::HISTORY_STATUS_KEYS[status]
                || self.status == HISTORY_STATUS[status])
            && (query.is_empty()
                || [&self.text, &self.source, &self.original, &self.app_name, &self.error]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query)))
    }
}

#[derive(Clone, Copy)]
pub struct History {
    pub(crate) items: Signal<Vec<Record>>,
    pub(crate) learned: Signal<Vec<LearnedRule>>,
    totals: Signal<UsageTotals>,
    recovery_notice: Signal<Option<String>>,
    playing_audio: Signal<Option<Uuid>>,
    pub(crate) retranscribing: Signal<Option<Uuid>>,
    prefs: Signal<crate::application::Preferences>,
    profile: expression::Profile,
    writable_state: Signal<bool>,
}

#[cfg(test)]
fn encode(entries: &[Record]) -> Result<String, String> {
    let saved: Vec<_> = entries.iter().filter(|e| !e.transient).collect();
    serde_json::to_string(&saved).map_err(|e| e.to_string())
}

impl History {
    pub fn questions(self) -> Vec<sayit_overlay_core::answer::HistoryItem> {
        self.items.with_untracked(|items| {
            items
                .iter()
                .filter(|r| {
                    r.kind == crate::engine::Task::Ask.usage()
                        && r.status == "已完成"
                        && !r.text.is_empty()
                })
                .map(|r| sayit_overlay_core::answer::HistoryItem {
                    id: r.id.to_string(),
                    time_label: Local
                        .timestamp_opt(r.created_at, 0)
                        .single()
                        .map(|t| t.format("%m/%d %H:%M").to_string())
                        .unwrap_or_default(),
                    title: r.source.chars().take(34).collect(),
                    preview: r.text.chars().take(140).collect(),
                })
                .collect()
        })
    }
    pub fn question(self, id: &str) -> Option<Record> {
        let id = Uuid::parse_str(id).ok()?;
        self.items.with_untracked(|items| {
            items
                .iter()
                .find(|r| {
                    r.id == id
                        && r.kind == crate::engine::Task::Ask.usage()
                        && !r.text.is_empty()
                })
                .cloned()
        })
    }
    pub fn generating_profile(self) -> bool {
        self.profile.running.get()
    }
    pub fn new(
        persist: bool,
        prefs: Signal<crate::application::Preferences>,
        message: Signal<String>,
    ) -> Self {
        let (retention_days, learning_days) = prefs.with_untracked(|p| {
            (
                p.history_prefs.retention_days,
                p.history_prefs.learning_retention_days,
            )
        });
        let mut items: Vec<Record> = Vec::new();
        let mut learned: Vec<LearnedRule> = Vec::new();
        let mut totals = UsageTotals::default();
        let mut expression_draft = String::new();
        let mut recovery_notice: Option<String> = None;
        let mut writable = false;
        let mut dirty_records = false;
        let mut dirty_rules = false;
        let mut dirty_totals = false;

        if persist {
            if let Some(dir) = history_dir() {
                let db = crate::history_db::load_from(&dir);
                writable = db.writable;
                recovery_notice = db.recovery_notice;
                items = db.records;
                learned = db.learned;
                expression_draft = db.expression_draft;
                if writable && let Some(active_expr) = db.active_expression {
                    if prefs.with_untracked(|p| p.expression.trim().is_empty()) {
                        prefs.update(|p| {
                            if p.expression.trim().is_empty() {
                                p.expression = active_expr;
                            }
                        });
                    }
                    if !crate::settings::is_storage_corrupt_readonly() {
                        let _ = crate::history_db::mark_active_expression_imported(&dir);
                    }
                }
                if let Some(saved_totals) = db.totals {
                    totals = saved_totals;
                } else if !items.is_empty() {
                    totals = UsageTotals::seed_from(&items);
                    dirty_totals = true;
                }
                // 首次从旧 NSH Storage 一次性平滑迁移至 SQLite WAL。
                if writable
                    && items.is_empty()
                    && learned.is_empty()
                    && !crate::settings::is_storage_corrupt_readonly()
                {
                    if let Ok(Some(raw)) = crate::settings::storage_get_item(KEY)
                        && let Ok(mut old_items) = serde_json::from_str::<Vec<Record>>(&raw)
                    {
                        for item in &mut old_items {
                            item.mark_persisted_loaded();
                        }
                        if !old_items.is_empty() {
                            items = old_items;
                            dirty_records = true;
                        }
                    }
                    if let Ok(Some(raw)) = crate::settings::storage_get_item(LEARNING_KEY)
                        && let Ok(old_rules) = serde_json::from_str::<Vec<LearnedRule>>(&raw)
                    {
                        if !old_rules.is_empty() {
                            learned = old_rules;
                            dirty_rules = true;
                        }
                    }
                    if backfill_legacy_json_rules(&items, &mut learned) {
                        dirty_rules = true;
                    }
                    if db.totals.is_none() {
                        if let Ok(Some(raw)) = crate::settings::storage_get_item(USAGE_KEY)
                            && let Ok(old_totals) = serde_json::from_str::<UsageTotals>(&raw)
                        {
                            totals = old_totals;
                            dirty_totals = true;
                        } else if !items.is_empty() {
                            totals = UsageTotals::seed_from(&items);
                            dirty_totals = true;
                        }
                    }
                }
                // 启动恢复：上次异常退出遗留的“已识别/已处理”记录收口为失败，避免永久锁死编辑和重试。
                for rec in &mut items {
                    if matches!(rec.status.as_str(), "已识别" | "已处理") {
                        rec.status = "失败".into();
                        if rec.error.is_empty() {
                            rec.error = "上次任务因应用退出中断".into();
                        }
                        dirty_records = true;
                    }
                }
                // 过期清理
                if writable {
                    cleanup_stale_wav_temps();
                    let _ = persist_pruned_records_in_dir(
                        &dir,
                        &mut items,
                        cutoff_ts(retention_days),
                        dirty_records,
                    );
                    let learn_cutoff = cutoff_ts(learning_days);
                    if retain_unexpired_learned_rules(&mut learned, learn_cutoff) {
                        dirty_rules = true;
                    }
                    // 迁移旧版多词对合并规则为独立单词对规则，确保与按词对去重与独立管理语义一致。
                    if learned.iter().any(|r| r.pairs.len() > 1) {
                        let mut migrated = Vec::with_capacity(learned.len());
                        for rule in learned {
                            if rule.pairs.len() <= 1 {
                                migrated.push(rule);
                            } else {
                                for (idx, pair) in rule.pairs.into_iter().enumerate() {
                                    let mut single = LearnedRule {
                                        id: if idx == 0 { rule.id } else { Uuid::new_v4() },
                                        record_id: rule.record_id,
                                        pairs: vec![pair],
                                        app_name: rule.app_name.clone(),
                                        scope: rule.scope.clone(),
                                        scope_locked_app: rule.scope_locked_app,
                                        origin: rule.origin.clone(),
                                        active: rule.active,
                                        candidate: rule.candidate,
                                        evidence_count: rule.evidence_count,
                                        confirmed_count: rule.confirmed_count,
                                        negative_count: rule.negative_count,
                                        created_at: rule.created_at,
                                        updated_at: rule.updated_at,
                                        last_used_at: rule.last_used_at,
                                        seen_apps: rule.seen_apps.clone(),
                                    };
                                    if let Some(existing) = migrated
                                        .iter_mut()
                                        .find(|r: &&mut LearnedRule| r.pairs.len() == 1 && r.pairs[0] == single.pairs[0])
                                    {
                                        existing.evidence_count = existing.evidence_count.saturating_add(1);
                                        existing.active = existing.active || single.active;
                                    } else {
                                        single.note_app(&single.app_name.clone());
                                        migrated.push(single);
                                    }
                                }
                            }
                        }
                        learned = migrated;
                        dirty_rules = true;
                    }
                    if dirty_rules {
                        let _ = crate::history_db::save_all_rules(&dir, &learned);
                    }
                    if dirty_totals {
                        let _ = crate::history_db::save_totals(&dir, totals);
                    }
                }
            } else {
                message.set("无法解析历史数据目录，已暂停持久化".into());
            }
        }

        let items = signal(items);
        let learned = signal(learned);
        let totals = signal(totals);
        let recovery_notice = signal(recovery_notice);
        let writable_state = signal(writable);
        let history = Self {
            items,
            learned,
            totals,
            recovery_notice,
            playing_audio: signal(None),
            retranscribing: signal(None),
            prefs,
            profile: expression::Profile::new(
                items,
                learned,
                prefs,
                message,
                expression_draft,
                writable_state,
            ),
            writable_state,
        };
        if persist {
            // 每 24 小时自动清理过期历史与过期学习规则（对齐主分支）。
            spawn(async move {
                loop {
                    timer(std::time::Duration::from_secs(24 * 3600)).await;
                    if !history.is_writable_untracked() {
                        continue;
                    }
                    let Some((ret, lret)) = prefs.try_get().map(|p| {
                        (
                            p.history_prefs.retention_days,
                            p.history_prefs.learning_retention_days,
                        )
                    }) else {
                        break;
                    };
                    history.prune_expired(ret, message);
                    history.prune_learned(lret, message);
                }
            });
        }
        history
    }
    pub fn is_writable(self) -> bool {
        self.writable_state.get()
    }
    pub fn is_writable_untracked(self) -> bool {
        self.writable_state.get_untracked()
    }
    pub(super) fn evidence_untracked(self, retention_days: u32) -> expression::Evidence {
        self.items.with_untracked(|v| {
            self.learned
                .with_untracked(|l| expression::Evidence::collect_from(v, l, retention_days))
        })
    }
    pub(super) fn evidence_tracked(self, retention_days: u32) -> expression::Evidence {
        self.items.with(|v| {
            self.learned
                .with(|l| expression::Evidence::collect_from(v, l, retention_days))
        })
    }
    fn save_learned(&self, rules: &[LearnedRule], write: bool, message: Signal<String>) -> bool {
        if write {
            if !self.is_writable_untracked() {
                message.set("学习记忆不可写，未修改已有规则".into());
                return false;
            }
            let Some(dir) = history_dir() else {
                message.set("找不到历史数据目录".into());
                return false;
            };
            if let Err(e) = crate::history_db::save_all_rules(&dir, rules) {
                message.set(format!("学习记忆保存失败：{e}"));
                return false;
            }
        }
        true
    }
    fn clear_expression_draft(&self) {
        if !self.profile.draft.with_untracked(String::is_empty) {
            self.profile.draft.set(String::new());
        }
        if self.is_writable_untracked() && let Some(dir) = history_dir() {
            let _ = crate::history_db::save_expression_draft(&dir, "");
        }
    }
    fn commit_atomic(
        &self,
        items: Vec<Record>,
        rules: Option<Vec<LearnedRule>>,
        delete_id: Option<Uuid>,
        upserts: &[Record],
        write_disk: bool,
        message: Signal<String>,
    ) -> bool {
        if write_disk {
            if !self.is_writable_untracked() {
                message.set("听写历史或学习记忆不可写，未修改已有数据".into());
                return false;
            }
            let Some(dir) = history_dir() else {
                message.set("找不到历史数据目录".into());
                return false;
            };
            if let Err(e) = crate::history_db::commit_history_and_rules(
                &dir,
                delete_id,
                upserts,
                rules.as_deref(),
            ) {
                message.set(e);
                return false;
            }
        }
        let days = self
            .prefs
            .with_untracked(|p| p.history_prefs.learning_retention_days);
        if !self.profile.draft.with_untracked(String::is_empty) {
            let prev_ev = self.evidence_untracked(days);
            let next_ev = match rules.as_deref() {
                Some(next_rules) => expression::Evidence::collect_from(&items, next_rules, days),
                None => self
                    .learned
                    .with_untracked(|l| expression::Evidence::collect_from(&items, l, days)),
            };
            if prev_ev != next_ev {
                self.clear_expression_draft();
            }
        }
        self.items.set(items);
        if let Some(next_rules) = rules {
            self.learned.set(next_rules);
        }
        true
    }
    fn commit_items_in_memory(&self, items: Vec<Record>) {
        let days = self
            .prefs
            .with_untracked(|p| p.history_prefs.learning_retention_days);
        if !self.profile.draft.with_untracked(String::is_empty)
            && self.evidence_untracked(days)
                != self
                    .learned
                    .with_untracked(|l| expression::Evidence::collect_from(&items, l, days))
        {
            self.clear_expression_draft();
        }
        self.items.set(items);
    }
    fn commit(&self, items: Vec<Record>, write: bool, message: Signal<String>) -> bool {
        if write {
            if !self.is_writable_untracked() {
                message.set("听写历史不可写，未修改已有记录".into());
                return false;
            }
            let Some(dir) = history_dir() else {
                message.set("找不到历史数据目录".into());
                return false;
            };
            if let Err(e) = crate::history_db::save_all_records(&dir, &items) {
                message.set(format!("历史保存失败：{e}"));
                return false;
            }
        }
        self.commit_items_in_memory(items);
        true
    }
    fn commit_with_expired_cleanup(
        &self,
        mut items: Vec<Record>,
        retention_days: u32,
        upsert_entry: Option<&Record>,
        message: Signal<String>,
    ) -> bool {
        let cutoff = cutoff_ts(retention_days);
        let has_expired = items.iter().any(|record| is_expired_record(record, cutoff));
        if !has_expired {
            let Some(entry) = upsert_entry else {
                return false;
            };
            if !self.is_writable_untracked() {
                message.set("听写历史不可写，未修改已有记录".into());
                return false;
            }
            let Some(dir) = history_dir() else {
                message.set("找不到历史数据目录".into());
                return false;
            };
            if let Err(e) = crate::history_db::upsert_record(&dir, entry) {
                message.set(format!("历史保存失败：{e}"));
                return false;
            }
            self.commit_items_in_memory(items);
            return true;
        }
        if !self.is_writable_untracked() {
            message.set("听写历史不可写，未修改已有记录".into());
            return false;
        }
        let Some(dir) = history_dir() else {
            message.set("找不到历史数据目录".into());
            return false;
        };
        if let Err(e) =
            persist_pruned_records_in_dir(&dir, &mut items, cutoff, upsert_entry.is_some())
        {
            message.set(format!("历史保存失败：{e}"));
            return false;
        }
        self.commit_items_in_memory(items);
        true
    }
    pub fn record_usage(self, text: &str, spoken_ms: u64, persist: bool) {
        if text.trim().is_empty() {
            return;
        }
        let mut next = self.totals.get_untracked();
        next.add(text, spoken_ms);
        if persist && self.is_writable_untracked() {
            if let Some(dir) = history_dir() {
                let _ = crate::history_db::save_totals(&dir, next);
            }
        }
        self.totals.set(next);
    }
    pub fn insert(self, entry: Record, persist: bool, message: Signal<String>) {
        let days = self
            .prefs
            .with_untracked(|p| p.history_prefs.retention_days);
        let _ = self.insert_with_retention(entry, persist, days, message);
    }
    pub fn upsert_record(
        self,
        entry: Record,
        persist: bool,
        message: Signal<String>,
    ) -> Uuid {
        self.upsert_record_with_status(entry, persist, message).0
    }
    pub(crate) fn upsert_record_with_status(
        self,
        mut entry: Record,
        persist: bool,
        message: Signal<String>,
    ) -> (Uuid, bool) {
        let id = entry.id;
        let existing_pos = self
            .items
            .with_untracked(|items| items.iter().position(|r| r.id == id));
        let Some(pos) = existing_pos else {
            let days = self
                .prefs
                .with_untracked(|p| p.history_prefs.retention_days);
            return self.insert_with_retention_with_status(entry, persist, days, message);
        };
        entry.transient = !persist;
        let mut items = self.items.get_untracked();
        entry.created_at = items[pos].created_at;
        let entry_for_db = entry.clone();
        items[pos] = entry;
        if persist && self.is_writable_untracked() {
            let Some(dir) = history_dir() else {
                message.set("找不到历史数据目录".into());
                return (id, false);
            };
            if let Err(e) = crate::history_db::upsert_record(&dir, &entry_for_db) {
                message.set(format!("历史保存失败：{e}"));
                return (id, false);
            }
            self.items.set(items);
            return (id, true);
        }
        let ok = self.commit(items, persist, message);
        (id, ok)
    }
    pub fn insert_with_retention(
        self,
        entry: Record,
        persist: bool,
        retention_days: u32,
        message: Signal<String>,
    ) -> Uuid {
        self.insert_with_retention_with_status(entry, persist, retention_days, message)
            .0
    }
    pub(crate) fn insert_with_retention_with_status(
        self,
        mut entry: Record,
        persist: bool,
        retention_days: u32,
        message: Signal<String>,
    ) -> (Uuid, bool) {
        let id = entry.id;
        entry.transient = !persist;
        let mut items = self.items.get_untracked();
        let entry_for_db = entry.clone();
        items.insert(0, entry);
        let ok = if persist {
            self.commit_with_expired_cleanup(items, retention_days, Some(&entry_for_db), message)
        } else {
            self.commit(items, false, message)
        };
        (id, ok)
    }
    pub fn prune_expired(self, retention_days: u32, message: Signal<String>) {
        let items = self.items.get_untracked();
        let _ = self.commit_with_expired_cleanup(items, retention_days, None, message);
    }
    pub fn prune_learned(self, learning_retention_days: u32, message: Signal<String>) {
        let cutoff = cutoff_ts(learning_retention_days);
        let mut rules = self.learned.get_untracked();
        if retain_unexpired_learned_rules(&mut rules, cutoff)
            && self.save_learned(&rules, true, message)
        {
            self.learned.set(rules);
        }
    }
    pub(crate) fn record_selection_edit_learning(
        self,
        record_id: Uuid,
        before_text: String,
        after_text: String,
        app_name: String,
        persist: bool,
        message: Signal<String>,
    ) {
        if before_text.trim().is_empty() || before_text == after_text {
            return;
        }
        let mut items = self.items.get_untracked();
        let Some(idx) = items.iter().position(|e| e.id == record_id) else {
            return;
        };
        items[idx].text = before_text;
        items[idx].original.clear();
        items[idx].edit_manual(after_text, true);
        let pairs = items[idx].pairs.clone();
        let created_at = items[idx].created_at;
        let active_rules = items[idx].learning == Learning::Active && !pairs.is_empty();
        let mut rules_opt = None;
        if active_rules {
            let mut rules = self.learned.get_untracked();
            merge_learned_rules_in_mem(
                &mut rules,
                record_id,
                pairs.clone(),
                &pairs,
                &app_name,
                "manual",
                true,
                false,
                created_at,
            );
            rules_opt = Some(rules);
        }
        let upserts = vec![items[idx].clone()];
        let write_disk = persist && !items[idx].transient;
        let _ = self.commit_atomic(items, rules_opt, None, &upserts, write_disk, message);
    }

    pub(crate) fn apply_observed_edit(
        self,
        record_id: Uuid,
        final_text: String,
        source: String,
        confidence: String,
        allow_learning: bool,
        message: Signal<String>,
    ) {
        let mut items = self.items.get_untracked();
        let Some(idx) = items.iter().position(|e| e.id == record_id) else {
            return;
        };
        let applied_ids = items[idx].applied_rule_ids.clone();
        let app_name = items[idx].app_name.clone();
        let eff_source = if source.trim().is_empty() {
            "keyboard"
        } else {
            source.as_str()
        };
        let eff_confidence = if confidence.trim().is_empty() {
            "high"
        } else {
            confidence.as_str()
        };
        items[idx].edit_observed(
            final_text.clone(),
            eff_source,
            eff_confidence,
            allow_learning,
        );
        let save = !items[idx].transient;
        let candidate_pairs = items[idx].pairs.clone();
        let created_at = items[idx].created_at;

        let mut rules = self.learned.get_untracked();
        let mut rules_dirty = false;

        // 负反馈检测：若用户把自动应用过的规则又改回原词，累计 negative_count，达 2 次自动停用。
        if !applied_ids.is_empty() {
            for rule in rules.iter_mut().filter(|r| applied_ids.contains(&r.id)) {
                let reverted = rule.pairs.iter().any(|(before, after)| {
                    !before.is_empty()
                        && final_text.contains(before.as_str())
                        && !final_text.contains(after.as_str())
                });
                if reverted {
                    rule.negative_count = rule.negative_count.saturating_add(1);
                    if rule.negative_count >= AUTO_DISABLE_NEGATIVE_THRESHOLD {
                        rule.active = false;
                    }
                    rule.updated_at = Some(Local::now().timestamp());
                    rules_dirty = true;
                }
            }
        }

        // 仅高置信度捕获在同一应用内按单个词对独立统计独立记录重复次数（≥2 次才激活），
        // 中置信度或跨应用孤立样本留待用户在历史页手动确认（对齐主分支 learning.rs）。
        let same_app = |a: &str, b: &str| {
            let a = a.trim();
            let b = b.trim();
            (a.is_empty() && b.is_empty()) || (!a.is_empty() && a.eq_ignore_ascii_case(b))
        };
        let repeated_pairs: Vec<(String, String)> =
            if allow_learning && eff_confidence == "high" && !candidate_pairs.is_empty() {
                candidate_pairs
                    .iter()
                    .filter(|pair| {
                        items.iter().enumerate().any(|(i, other)| {
                            i != idx
                                && other.final_text_confidence != "medium"
                                && other.learning != Learning::Rejected
                                && same_app(&other.app_name, &app_name)
                                && other.pairs.contains(pair)
                        })
                    })
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };

        let mut upserts = Vec::new();
        if !repeated_pairs.is_empty() {
            items[idx].learning = Learning::Active;
            // 将同应用中提供前置证据的 Candidate 记录一并升级为 Active，并在同一事务内原子落盘。
            for (i, other) in items.iter_mut().enumerate() {
                if i != idx
                    && other.learning == Learning::Candidate
                    && same_app(&other.app_name, &app_name)
                    && repeated_pairs.iter().any(|pair| other.pairs.contains(pair))
                {
                    other.learning = Learning::Active;
                    upserts.push(other.clone());
                }
            }
            merge_learned_rules_in_mem(
                &mut rules,
                record_id,
                repeated_pairs.clone(),
                &candidate_pairs,
                &app_name,
                "observed",
                true,
                false,
                created_at,
            );
            rules_dirty = true;
        }
        // 单次高置信观察同样落入 learned_rules 作为候选规则（candidate），展示在学习规则区供查看与管理。
        let single_candidates: Vec<(String, String)> =
            if allow_learning && eff_confidence == "high" && !candidate_pairs.is_empty() {
                candidate_pairs
                    .iter()
                    .filter(|p| !repeated_pairs.contains(p))
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
        if !single_candidates.is_empty() {
            merge_learned_rules_in_mem(
                &mut rules,
                record_id,
                single_candidates,
                &candidate_pairs,
                &app_name,
                "observed",
                false,
                true,
                created_at,
            );
            rules_dirty = true;
        }
        upserts.push(items[idx].clone());
        let _ = self.commit_atomic(
            items,
            rules_dirty.then_some(rules),
            None,
            &upserts,
            save,
            message,
        );
    }

    fn save_manual_edit(
        self,
        id: Uuid,
        next_text: String,
        allow_learning: bool,
        message: Signal<String>,
    ) -> bool {
        let mut items = self.items.get_untracked();
        let Some(idx) = items.iter().position(|e| e.id == id) else {
            return false;
        };
        let prev_pairs = items[idx].pairs.clone();
        let app_name = items[idx].app_name.clone();
        let created_at = items[idx].created_at;
        let save = !items[idx].transient;
        items[idx].edit_manual(next_text, allow_learning);
        let learned_pairs = if items[idx].learning == Learning::Active && !items[idx].pairs.is_empty()
        {
            items[idx].pairs.clone()
        } else {
            Vec::new()
        };
        let mut rules = self.learned.get_untracked();
        let mut rules_dirty = false;
        let mut downgraded_ids = Vec::new();
        if !learned_pairs.is_empty() {
            let removed_old: Vec<(String, String)> = prev_pairs
                .iter()
                .filter(|p| !learned_pairs.contains(p))
                .cloned()
                .collect();
            if !removed_old.is_empty() {
                let (_changed, downgraded) =
                    recompute_learned_rules_after_delete(&mut rules, id, &removed_old, &mut items);
                downgraded_ids = downgraded;
            }
            merge_learned_rules_in_mem(
                &mut rules,
                id,
                learned_pairs.clone(),
                &learned_pairs,
                &app_name,
                "manual",
                true,
                false,
                created_at,
            );
            rules_dirty = true;
        } else if !prev_pairs.is_empty() {
            let (changed, downgraded) =
                recompute_learned_rules_after_delete(&mut rules, id, &prev_pairs, &mut items);
            rules_dirty |= changed;
            downgraded_ids = downgraded;
        }
        let mut upserts = vec![items[idx].clone()];
        for did in downgraded_ids {
            if did != id
                && let Some(rec) = items.iter().find(|r| r.id == did)
            {
                upserts.push(rec.clone());
            }
        }
        self.commit_atomic(
            items,
            rules_dirty.then_some(rules),
            None,
            &upserts,
            save,
            message,
        )
    }

    fn confirm_candidate_record(self, id: Uuid, message: Signal<String>) -> bool {
        let mut items = self.items.get_untracked();
        let Some(idx) = items.iter().position(|e| e.id == id) else {
            return false;
        };
        let pairs = items[idx].pairs.clone();
        let app_name = items[idx].app_name.clone();
        let created_at = items[idx].created_at;
        let save = !items[idx].transient;
        items[idx].learning = Learning::Active;
        items[idx].final_text_confidence = "confirmed".into();
        items[idx].final_text_source = "manual".into();
        let mut rules = self.learned.get_untracked();
        let mut rules_dirty = false;
        if !pairs.is_empty() {
            merge_learned_rules_in_mem(
                &mut rules,
                id,
                pairs.clone(),
                &pairs,
                &app_name,
                "manual",
                true,
                false,
                created_at,
            );
            rules_dirty = true;
        }
        let upserts = vec![items[idx].clone()];
        self.commit_atomic(
            items,
            rules_dirty.then_some(rules),
            None,
            &upserts,
            save,
            message,
        )
    }

    fn reject_record_learning(self, id: Uuid, message: Signal<String>) -> bool {
        let mut items = self.items.get_untracked();
        let Some(idx) = items.iter().position(|e| e.id == id) else {
            return false;
        };
        let rej_pairs = items[idx].pairs.clone();
        let save = !items[idx].transient;
        items[idx].learning = Learning::Rejected;
        let mut rules = self.learned.get_untracked();
        let (rules_changed, downgraded_ids) =
            recompute_learned_rules_after_delete(&mut rules, id, &rej_pairs, &mut items);
        let mut upserts = vec![items[idx].clone()];
        for did in downgraded_ids {
            if did != id
                && let Some(rec) = items.iter().find(|r| r.id == did)
            {
                upserts.push(rec.clone());
            }
        }
        self.commit_atomic(
            items,
            rules_changed.then_some(rules),
            None,
            &upserts,
            save,
            message,
        )
    }

    fn delete_learned_rule(self, rule_id: Uuid, message: Signal<String>) -> bool {
        let mut rules = self.learned.get_untracked();
        let Some(pos) = rules.iter().position(|r| r.id == rule_id) else {
            return false;
        };
        let del_pairs = rules.remove(pos).pairs;
        let mut items = self.items.get_untracked();
        let mut upserts = Vec::new();
        for entry in items.iter_mut() {
            let old_len = entry.pairs.len();
            entry.pairs.retain(|p| !del_pairs.contains(p));
            if entry.pairs.len() != old_len {
                if entry.pairs.is_empty() {
                    entry.learning = Learning::Rejected;
                }
                upserts.push(entry.clone());
            }
        }
        self.commit_atomic(items, Some(rules), None, &upserts, true, message)
    }
    pub(crate) fn snapshot_for_mcp(self) -> Vec<Record> {
        self.items.with_untracked(|items| {
            items
                .iter()
                .filter(|r| r.is_persisted_dictation())
                .cloned()
                .collect()
        })
    }
    pub(crate) fn track_for_mcp(self) -> Vec<Record> {
        self.items.with(|items| {
            items
                .iter()
                .filter(|r| r.is_persisted_dictation())
                .cloned()
                .collect()
        })
    }
    pub fn active_within(self, retention_days: u32) -> Vec<(String, String)> {
        self.active_rules_for_app("", retention_days)
            .into_iter()
            .map(|(_, a, b)| (a, b))
            .collect()
    }
    pub fn active_rules_for_app(
        self,
        app_name: &str,
        retention_days: u32,
    ) -> Vec<(Uuid, String, String)> {
        self.learned
            .with_untracked(|learned| collect_active_rules_for_app(learned, app_name, retention_days))
    }
    pub fn mark_rules_used(self, used_ids: &[Uuid], message: Signal<String>) {
        if used_ids.is_empty() {
            return;
        }
        let now = Local::now().timestamp();
        let mut rules = self.learned.get_untracked();
        let mut changed = false;
        for rule in &mut rules {
            if used_ids.contains(&rule.id) {
                rule.last_used_at = Some(now);
                rule.updated_at = Some(now);
                changed = true;
            }
        }
        if changed && self.save_learned(&rules, true, message) {
            self.learned.set(rules);
        }
    }
    pub fn clear_usage_stats(self, message: Signal<String>) -> bool {
        if !self.is_writable_untracked() {
            message.set("使用统计不可写，未清空统计".into());
            return false;
        }
        let zero = UsageTotals::default();
        if let Some(dir) = history_dir() {
            if let Err(e) = crate::history_db::save_totals(&dir, zero) {
                message.set(format!("清空使用统计失败：{e}"));
                return false;
            }
        }
        let mut items = self.items.get_untracked();
        let mut write_items = false;
        for entry in &mut items {
            if !entry.stats_excluded {
                entry.stats_excluded = true;
                write_items |= !entry.transient;
            }
        }
        if write_items {
            let _ = self.commit(items, true, message);
        } else {
            self.items.set(items);
        }
        self.totals.set(zero);
        true
    }
    pub fn clear_learning_memory(self, message: Signal<String>) -> bool {
        let mut items = self.items.get_untracked();
        let mut upserts = Vec::new();
        let mut write = false;
        for entry in &mut items {
            if entry.learning != Learning::None
                || !entry.pairs.is_empty()
                || !entry.correction_kind.is_empty()
                || !entry.applied_rule_ids.is_empty()
            {
                entry.learning = Learning::None;
                entry.pairs.clear();
                entry.correction_kind.clear();
                entry.applied_rule_ids.clear();
                if !entry.transient {
                    write = true;
                    upserts.push(entry.clone());
                }
            }
        }
        let write_disk =
            write || !self.learned.with_untracked(Vec::is_empty) || self.is_writable_untracked();
        if !self.commit_atomic(items, Some(Vec::new()), None, &upserts, write_disk, message) {
            return false;
        }
        self.clear_expression_draft();
        true
    }
    pub(crate) fn update(self, id: Uuid, message: Signal<String>, f: impl FnOnce(&mut Record)) -> bool {
        let mut items = self.items.get_untracked();
        if let Some(entry) = items.iter_mut().find(|e| e.id == id) {
            f(entry);
            let save = !entry.transient;
            if save && self.is_writable_untracked() {
                if let Some(dir) = history_dir() {
                    if let Err(e) = crate::history_db::upsert_record(&dir, entry) {
                        message.set(format!("历史保存失败：{e}"));
                        return false;
                    }
                }
                self.items.set(items);
                return true;
            }
            return self.commit(items, save, message);
        }
        false
    }
    pub(crate) fn find_record(self, id: Uuid) -> Option<Record> {
        self.items
            .with_untracked(|items| items.iter().find(|r| r.id == id).cloned())
    }
    pub(crate) fn remove_one(self, id: Uuid, message: Signal<String>) -> bool {
        let mut items = self.items.get_untracked();
        let mut write = false;
        let mut audio_to_remove = String::new();
        let mut removed_pairs: Vec<(String, String)> = Vec::new();
        items.retain(|entry| {
            let hit = id == entry.id;
            if hit {
                write |= !entry.transient;
                audio_to_remove.clone_from(&entry.audio_file);
                removed_pairs.extend(entry.pairs.iter().cloned());
            }
            !hit
        });
        let mut rules = self.learned.get_untracked();
        let (rules_changed, downgraded_ids) =
            recompute_learned_rules_after_delete(&mut rules, id, &removed_pairs, &mut items);
        let upserts: Vec<Record> = downgraded_ids
            .iter()
            .filter_map(|did| items.iter().find(|r| r.id == *did).cloned())
            .collect();
        if !self.commit_atomic(
            items,
            rules_changed.then_some(rules),
            Some(id),
            &upserts,
            write,
            message,
        ) {
            return false;
        }
        if self.playing_audio.get_untracked() == Some(id) {
            stop_history_playback();
            let _ = self.playing_audio.try_set(None);
        }
        delete_history_wav(&audio_to_remove);
        crate::delivery::cancel_draft_observer_for(Some(id));
        true
    }

    pub fn clear_all_history(self, message: Signal<String>) -> Option<Option<String>> {
        let items = self.items.get_untracked();
        let write = items.iter().any(|e| !e.transient) || self.is_writable_untracked();
        let mut snapshot_warning = None;
        if write {
            if !self.is_writable_untracked() {
                message.set("听写历史或学习记忆不可写，未修改已有数据".into());
                return None;
            }
            let Some(dir) = history_dir() else {
                message.set("找不到历史数据目录".into());
                return None;
            };
            match crate::history_db::clear_all_history_and_rules(&dir) {
                Ok(warn) => snapshot_warning = warn,
                Err(e) => {
                    message.set(e);
                    return None;
                }
            }
        }
        stop_history_playback();
        let _ = self.playing_audio.try_set(None);
        self.items.set(Vec::new());
        self.learned.set(Vec::new());
        self.clear_expression_draft();
        clear_all_history_wavs();
        crate::delivery::cancel_draft_observer_for(None);
        Some(snapshot_warning)
    }
    pub fn reset_all(self) -> Result<(), String> {
        stop_history_playback();
        let _ = self.playing_audio.try_set(None);
        let dir = history_dir().ok_or_else(|| "找不到历史数据目录".to_owned())?;
        crate::history_db::reset_files(&dir)?;
        let _ = crate::settings::storage_remove_item(KEY);
        let _ = crate::settings::storage_remove_item(USAGE_KEY);
        let _ = crate::settings::storage_remove_item(LEARNING_KEY);
        clear_all_history_wavs();
        crate::delivery::cancel_draft_observer_for(None);
        self.writable_state.set(true);
        self.recovery_notice.set(None);
        self.profile.draft.set(String::new());
        self.learned.set(Vec::new());
        self.totals.set(UsageTotals::default());
        self.items.set(Vec::new());
        Ok(())
    }
}

/// 仅从 `learned`（`nsh_learned_rules`）收集当前应用生效的纠错词对，彻底消除从 `items` 回退扫描导致的停用规则僵尸复活。
fn collect_active_rules_for_app(
    learned: &[LearnedRule],
    app_name: &str,
    retention_days: u32,
) -> Vec<(Uuid, String, String)> {
    let cutoff = cutoff_ts(retention_days);
    // 优先级排序：confirmed_count DESC → 应用级优先于全局 → 长词优先 → 创建时间倒序。
    let mut candidates: Vec<(u32, bool, usize, i64, Uuid, String, String)> = Vec::new();
    for r in learned.iter().filter(|r| {
        r.active
            && !r.candidate
            && r.matches_app(app_name)
            && (r.effective_ts() <= 0 || r.effective_ts() >= cutoff)
    }) {
        let is_app_specific = r.scope != "global";
        for pair in &r.pairs {
            candidates.push((
                r.confirmed_count,
                is_app_specific,
                pair.0.chars().count(),
                r.effective_ts(),
                r.id,
                pair.0.clone(),
                pair.1.clone(),
            ));
        }
    }
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.cmp(&a.3))
    });
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(candidates.len());
    for (_, _, _, _, id, before, after) in candidates {
        if seen.insert(before.clone()) {
            out.push((id, before, after));
        }
    }
    out
}

/// 仅在启动从极早期纯 JSON Storage 迁移至 SQLite 时一次性补齐缺失到 `learned` 中的激活词对。
fn backfill_legacy_json_rules(items: &[Record], learned: &mut Vec<LearnedRule>) -> bool {
    let mut added = false;
    for item in items
        .iter()
        .filter(|e| e.learning == Learning::Active && !e.pairs.is_empty())
    {
        let norm_app = item.app_name.trim();
        let target_scope = if norm_app.is_empty() { "global" } else { "app" };
        for pair in &item.pairs {
            let exists = learned.iter().any(|r| {
                r.record_id == Some(item.id) && r.pairs.contains(pair)
                    || (r.pairs.len() == 1
                        && r.pairs[0] == *pair
                        && ((r.scope == "global" && target_scope == "global")
                            || (r.scope == "app"
                                && target_scope == "app"
                                && r.app_name.trim().eq_ignore_ascii_case(norm_app))))
            });
            if !exists {
                let is_manual = item.final_text_source == "manual"
                    || item.final_text_confidence == "confirmed";
                let mut rule = LearnedRule {
                    id: Uuid::new_v4(),
                    record_id: Some(item.id),
                    pairs: vec![pair.clone()],
                    app_name: norm_app.to_owned(),
                    scope: target_scope.into(),
                    scope_locked_app: false,
                    origin: if is_manual { "manual" } else { "observed" }.into(),
                    active: true,
                    candidate: false,
                    evidence_count: if is_manual { 1 } else { 2 },
                    confirmed_count: u32::from(is_manual),
                    negative_count: 0,
                    created_at: item.created_at,
                    updated_at: None,
                    last_used_at: None,
                    seen_apps: Vec::new(),
                };
                rule.note_app(norm_app);
                learned.push(rule);
                added = true;
            }
        }
    }
    added
}

fn merge_learned_rules_in_mem(
    rules: &mut Vec<LearnedRule>,
    record_id: Uuid,
    pairs: Vec<(String, String)>,
    keep_pairs: &[(String, String)],
    app_name: &str,
    origin: &str,
    active: bool,
    candidate: bool,
    created_at: i64,
) {
    if pairs.is_empty() {
        return;
    }
    let norm_app = app_name.trim();
    let target_scope = if norm_app.is_empty() { "global" } else { "app" };
    let mut stale_idx = 0;
    while stale_idx < rules.len() {
        let owned_by_record = rules[stale_idx].record_id == Some(record_id);
        let still_present = rules[stale_idx]
            .pairs
            .first()
            .is_some_and(|p| keep_pairs.contains(p));
        if owned_by_record && !still_present {
            if rules[stale_idx].evidence_count <= 1 {
                rules.remove(stale_idx);
                continue;
            }
            rules[stale_idx].evidence_count = rules[stale_idx].evidence_count.saturating_sub(1);
            rules[stale_idx].record_id = None;
        }
        stale_idx += 1;
    }
    for (before, after) in pairs {
        let pair = (before, after);
        // 按 (pair, scope, app_name) 独立匹配，避免全局与应用级互覆盖；且尊重用户已手动停用的规则，绝不静默复活。
        if let Some(existing) = rules.iter_mut().find(|r| {
            r.pairs.len() == 1
                && r.pairs[0] == pair
                && ((r.scope == "global" && target_scope == "global")
                    || (r.scope == "app"
                        && target_scope == "app"
                        && r.app_name.trim().eq_ignore_ascii_case(norm_app)))
        }) {
            let manually_disabled = !existing.active && !existing.candidate;
            if active && (!manually_disabled || origin == "manual") {
                existing.active = true;
                existing.candidate = false;
            }
            existing.evidence_count = existing.evidence_count.saturating_add(1);
            if origin == "manual" {
                existing.confirmed_count = existing.confirmed_count.saturating_add(1);
            }
            existing.updated_at = Some(Local::now().timestamp().max(created_at));
            existing.note_app(app_name);
        } else {
            let mut rule = LearnedRule {
                id: Uuid::new_v4(),
                record_id: Some(record_id),
                pairs: vec![pair],
                app_name: norm_app.to_owned(),
                scope: target_scope.into(),
                scope_locked_app: false,
                origin: origin.into(),
                active,
                candidate,
                evidence_count: if origin == "observed" && active { 2 } else { 1 },
                confirmed_count: if origin == "manual" { 1 } else { 0 },
                negative_count: 0,
                created_at,
                updated_at: Some(created_at),
                last_used_at: None,
                seen_apps: Vec::new(),
            };
            rule.note_app(app_name);
            rules.insert(0, rule);
        }
    }
}

fn recompute_learned_rules_after_delete(
    rules: &mut Vec<LearnedRule>,
    deleted_id: Uuid,
    removed_pairs: &[(String, String)],
    remaining: &mut [Record],
) -> (bool, Vec<Uuid>) {
    let mut changed = false;
    let mut downgraded = Vec::<Uuid>::new();
    let mut idx = 0;
    while idx < rules.len() {
        if rules[idx].id == deleted_id {
            rules.remove(idx);
            changed = true;
            continue;
        }
        // 纯手动创建或从正式版迁移、未绑定原生历史记录的独立规则，不随历史记录删除而被移除。
        if rules[idx].record_id.is_none() {
            idx += 1;
            continue;
        }
        let primary_pair = rules[idx].pairs.first().cloned();
        let affected = rules[idx].record_id == Some(deleted_id)
            || primary_pair
                .as_ref()
                .is_some_and(|pair| removed_pairs.contains(pair));
        if !affected {
            idx += 1;
            continue;
        }
        let Some(pair) = primary_pair else {
            rules.remove(idx);
            changed = true;
            continue;
        };
        let supporting: Vec<(Uuid, String, bool)> = remaining
            .iter()
            .filter(|e| {
                e.final_text_confidence != "medium"
                    && e.learning != Learning::Rejected
                    && e.pairs.contains(&pair)
            })
            .map(|e| {
                let is_conf = e.final_text_confidence == "confirmed"
                    || (e.learning == Learning::Active && e.final_text_source == "manual");
                (e.id, e.app_name.clone(), is_conf)
            })
            .collect();
        let evidence = supporting.len() as u32;
        let confirmed = supporting.iter().filter(|(_, _, c)| *c).count() as u32;
        let survives = confirmed >= 1 || evidence >= 2;
        if !survives {
            rules.remove(idx);
            changed = true;
            // 规则降级移除后，将仍留在历史表中依赖该词对的非确认观察记录同步降回 Candidate，
            // 避免 active_rules_for_app 从 items 回退扫描时让规则僵尸复活。
            for rec in remaining.iter_mut() {
                if rec.learning == Learning::Active
                    && rec.final_text_confidence != "confirmed"
                    && rec.final_text_source != "manual"
                    && rec.pairs.contains(&pair)
                {
                    rec.learning = Learning::Candidate;
                    if !downgraded.contains(&rec.id) {
                        downgraded.push(rec.id);
                    }
                }
            }
            continue;
        }
        let rule = &mut rules[idx];
        let prev_ev = rule.evidence_count;
        let prev_conf = rule.confirmed_count;
        let prev_rid = rule.record_id;
        rule.evidence_count = evidence.max(1);
        rule.confirmed_count = confirmed;
        if rule.record_id == Some(deleted_id) {
            rule.record_id = supporting.first().map(|(rid, _, _)| *rid);
        }
        let mut next_apps: Vec<String> = Vec::new();
        for (_, app_raw, _) in &supporting {
            let app = app_raw.trim();
            if !app.is_empty() && !next_apps.iter().any(|a| a.eq_ignore_ascii_case(app)) {
                next_apps.push(app.to_owned());
            }
        }
        if rule.seen_apps != next_apps {
            rule.seen_apps = next_apps;
            changed = true;
        }
        if rule.evidence_count != prev_ev
            || rule.confirmed_count != prev_conf
            || rule.record_id != prev_rid
        {
            changed = true;
        }
        idx += 1;
    }
    (changed, downgraded)
}

fn deletion(s: Studio, id: Uuid) -> View {
    let confirming = signal(false);
    view()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(crate::widgets::danger_icon_text_button(
            "删除",
            "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
            14.,
            move || confirming.set(true),
        ))
        .child(dynamic(move || {
            if !confirming.get() {
                return view().into_element();
            }
            confirm_modal_overlay(
                "删除记录",
                "将删除本条记录及对应学习规则，无法撤销。",
                "删除",
                true,
                move || {
                    confirming.set(false);
                    let _ = s.history.remove_one(id, s.message);
                },
                move || confirming.set(false),
            )
            .into_element()
        }))
}

pub const SETTINGS_DIALOG: (Page, usize) = (Page::Settings, 15);

fn danger_confirm_action(
    button_label: &'static str,
    warning_text: &'static str,
    confirm_label: &'static str,
    on_confirm: impl Fn() + Copy + 'static,
) -> View {
    let confirming = signal(false);
    view()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(crate::widgets::danger_button(button_label, move || {
            confirming.set(true)
        }))
        .child(dynamic(move || {
            if !confirming.get() {
                return view().into_element();
            }
            confirm_modal_overlay(
                button_label,
                warning_text,
                confirm_label,
                true,
                move || {
                    confirming.set(false);
                    on_confirm();
                },
                move || confirming.set(false),
            )
            .into_element()
        }))
}

pub fn settings(s: Studio, pro: bool) -> View {
    let t = theme();
    let excluded_draft = signal(
        s.prefs
            .with_untracked(|p| p.history_prefs.excluded_apps.join("\n")),
    );
    let excluded_dirty = std::rc::Rc::new(std::cell::Cell::new(false));
    let cloud_confirm = signal(false);
    let writable = move || s.history.is_writable() || s.preview;
    let enabled = move || s.prefs.with(|p| p.history && p.save_history);
    let commit_excluded = {
        let excluded_dirty = excluded_dirty.clone();
        move || {
            if !excluded_dirty.get() {
                return;
            }
            let Some(raw) = excluded_draft.try_get() else {
                return;
            };
            excluded_dirty.set(false);
            let mut next_hp = crate::application::HistoryPrefs {
                excluded_apps: raw
                    .lines()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .collect(),
                ..Default::default()
            };
            next_hp.normalize();
            let next_apps = next_hp.excluded_apps;
            if s.prefs.try_get().is_some() {
                s.prefs.update(|p| {
                    if p.history_prefs.excluded_apps != next_apps {
                        p.history_prefs.excluded_apps = next_apps;
                        p.history_prefs.normalize();
                    }
                });
            }
        }
    };
    // 弹窗直接关闭或切换页面未触发 on_blur 时兜底提交已编辑的排除应用列表（未实际编辑过绝不回写，防重置后写回旧值）。
    cleanup(commit_excluded.clone());

    view()
        .child(group("本地历史").when(!pro, |v| v.pt(px(0.))))
        .child(
            row(
                "保存历史",
                switch(
                    "保存历史",
                    enabled,
                    move || {
                        let next = !enabled();
                        s.prefs.update(|p| {
                            p.history = next;
                            p.save_history = next;
                        });
                    },
                )
                .disabled(move || !writable()),
            )
            .tooltip(tip("关闭后新任务不再写入，已有记录不会自动删除。")),
        )
        .child(
            row(
                "保存历史录音",
                switch(
                    "保存历史录音",
                    move || s.prefs.with(|p| p.history_prefs.save_audio),
                    move || {
                        s.prefs
                            .update(|p| p.history_prefs.save_audio = !p.history_prefs.save_audio)
                    },
                )
                .disabled(move || !writable() || !enabled()),
            )
            .tooltip(tip("开启后同时保存单次语音输入的 WAV 录音文件（实时模式最长 5 分钟），可在历史页直接回放以诊断收音；删除记录或到期时自动清理。")),
        )
        .child(
            row(
                "保存智能处理输入",
                switch(
                    "保存智能处理输入",
                    move || s.prefs.with(|p| p.history_prefs.save_smart_input),
                    move || {
                        s.prefs.update(|p| {
                            p.history_prefs.save_smart_input = !p.history_prefs.save_smart_input
                        })
                    },
                )
                .disabled(move || !writable() || !enabled()),
            )
            .tooltip(tip("同时保存每次智能处理发给模型的完整内容（含屏幕识别出的文字）和模型原始输出，用于以后训练本地模型。屏幕文字较多时，每条记录会明显变大。")),
        )
        .child(
            row(
                "保留天数",
                number_input(
                    "历史保留天数",
                    (1, 3650, 1),
                    move || s.prefs.with(|p| p.history_prefs.retention_days),
                    move |days| {
                        let normalized = s.prefs.with_untracked(|p| {
                            let mut hp = p.history_prefs.clone();
                            hp.retention_days = days;
                            hp.normalize();
                            hp.retention_days
                        });
                        s.prefs.update(|p| {
                            p.history_prefs.retention_days = normalized;
                            p.history_prefs.normalize();
                        });
                        s.history.prune_expired(normalized, s.message);
                    },
                ),
            )
            .tooltip(tip("范围 1～3650 天，过期记录会自动清理。")),
        )
        .child(
            view()
                .py(px(10.))
                .gap(px(8.))
                .border_b_1()
                .border_color(rgb(t.line))
                .child(
                    line("排除应用", 13., t.fg)
                        .tooltip(tip("每行一个进程名或应用名，不区分大小写。")),
                )
                .child(
                    editor(
                        "历史排除应用",
                        if cfg!(target_os = "macos") {
                            "例如：1Password"
                        } else {
                            "例如：1Password.exe"
                        },
                        76.,
                        move || excluded_draft.get(),
                        {
                            let excluded_dirty = excluded_dirty.clone();
                            move |v| {
                                excluded_dirty.set(true);
                                excluded_draft.set(v.to_owned());
                            }
                        },
                    )
                    .on_blur(commit_excluded),
                ),
        )
        .child(group("个性化学习"))
        .child(
            row(
                "记录发送前修改",
                switch(
                    "记录发送前修改",
                    move || s.prefs.with(|p| p.history_prefs.observe_edits),
                    move || {
                        s.prefs.update(|p| {
                            p.history_prefs.observe_edits = !p.history_prefs.observe_edits;
                            p.history_prefs.normalize();
                        });
                        cloud_confirm.set(false);
                    },
                )
                .disabled(move || !writable() || !enabled()),
            )
            .tooltip(tip("仅限本次语音输入对应输入框，最长观察 120 秒；不会常驻采集键盘或其他文本。")),
        )
        .child(
            row(
                "个性化纠错",
                switch(
                    "个性化纠错",
                    move || s.prefs.with(|p| p.history_prefs.correction_learning),
                    move || {
                        s.prefs.update(|p| {
                            p.history_prefs.correction_learning =
                                !p.history_prefs.correction_learning;
                            p.history_prefs.normalize();
                        });
                        cloud_confirm.set(false);
                    },
                )
                .disabled(move || {
                    !writable() || !enabled() || !s.prefs.with(|p| p.history_prefs.observe_edits)
                }),
            )
            .tooltip(tip("同一处纠正重复两次或经你确认后，才会用于以后的自动纠错。")),
        )
        .child(
            row(
                "云端参考学习记录",
                switch(
                    "云端参考学习记录",
                    move || s.prefs.with(|p| p.history_prefs.cloud_learning),
                    move || {
                        if s.prefs.with_untracked(|p| p.history_prefs.cloud_learning) {
                            s.prefs.update(|p| p.history_prefs.cloud_learning = false);
                            cloud_confirm.set(false);
                        } else {
                            cloud_confirm.set(true);
                        }
                    },
                )
                .disabled(move || {
                    !writable()
                        || !enabled()
                        || !s.prefs.with(|p| p.history_prefs.correction_learning)
                }),
            )
            .tooltip(tip("开启后，会向云端模型提供最多三条已去除敏感信息的纠错片段，帮助它理解你的习惯。默认关闭。")),
        )
        .child(dynamic(move || {
            if !cloud_confirm.get() {
                return view().into_element();
            }
            confirm_modal_overlay(
                "开启云端学习上下文",
                "开启后，云端智能处理会接收最多三条与当前文本直接相关、已脱敏的局部纠错，以及一条已确认的表达偏好。是否继续？",
                "开启",
                false,
                move || {
                    s.prefs.update(|p| p.history_prefs.cloud_learning = true);
                    cloud_confirm.set(false);
                },
                move || cloud_confirm.set(false),
            )
            .into_element()
        }))
        .child(
            row(
                "学习记忆保留天数",
                number_input(
                    "学习记忆保留天数",
                    (1, 3650, 1),
                    move || s.prefs.with(|p| p.history_prefs.learning_retention_days),
                    move |days| {
                        let normalized = s.prefs.with_untracked(|p| {
                            let mut hp = p.history_prefs.clone();
                            hp.learning_retention_days = days;
                            hp.normalize();
                            hp.learning_retention_days
                        });
                        s.prefs.update(|p| {
                            p.history_prefs.learning_retention_days = normalized;
                            p.history_prefs.normalize();
                        });
                        s.history.prune_learned(normalized, s.message);
                    },
                ),
            )
            .tooltip(tip("已学会的纠错习惯单独保存，可保留 1～3650 天。")),
        )
        .when(pro, |v| v.child(crate::settings_ext::mcp_section(s)))
        .child(group("清理数据"))
        .child(
            view()
                .border_b_1()
                .border_color(rgb(t.line))
                .py(px(8.))
                .gap(px(2.))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(line("全部历史", 13., t.fg))
                        .child(danger_confirm_action(
                            "清空全部历史",
                            "将清空全部本地历史和纠错样本。此操作不可撤销。",
                            "清空历史",
                            move || {
                                if let Some(warning) = s.history.clear_all_history(s.message) {
                                    if s.can_save.get_untracked() {
                                        s.prefs.update(|p| p.expression.clear());
                                    }
                                    s.message.set(match warning {
                                        Some(err) => format!(
                                            "{}：{}",
                                            crate::i18n::t("历史已清空，但清理外部 AI 快照失败"),
                                            err
                                        ),
                                        None => "历史已清空".into(),
                                    });
                                }
                            },
                        )),
                )
                .child(line(
                    "立即删除全部历史及其纠错样本，此操作不可撤销。",
                    12.,
                    t.subtle,
                )),
        )
        .child(
            row(
                "使用统计",
                danger_confirm_action(
                    "清空使用统计",
                    "将清空本地累计使用统计，历史记录不会受到影响。",
                    "清空统计",
                    move || {
                        if s.history.clear_usage_stats(s.message) {
                            s.message.set("使用统计已清空".into());
                        }
                    },
                ),
            )
            .tooltip(tip("统计只包含次数、字数和时长；清空历史不会清除这些统计。")),
        )
        .child(
            row(
                "学习记忆",
                danger_confirm_action(
                    "清空学习记忆",
                    "将清空全部个性化学习记忆，历史正文会保留。此操作不可撤销。",
                    "清空记忆",
                    move || {
                        if !s.can_save.get_untracked() && !s.preview {
                            s.message.set("本机偏好不可写，未清空学习记忆".into());
                            return;
                        }
                        if s.history.clear_learning_memory(s.message) {
                            s.prefs.update(|p| p.expression.clear());
                            s.message.set("学习记忆已清空".into());
                        }
                    },
                ),
            )
            .tooltip(tip("清除纠错规则和表达偏好，但保留历史正文。")),
        )
}

fn duration_text(ms: u64) -> String {
    let minutes = (ms + 30_000) / 60_000;
    if minutes < 60 {
        format!("{minutes} 分钟")
    } else {
        format!("{} 小时 {} 分", minutes / 60, minutes % 60)
    }
}

fn learning_meta_label(record: &Record) -> Option<String> {
    let label = match record.learning {
        Learning::Active => "已学习",
        Learning::Candidate => "候选规则",
        Learning::Pending => {
            if record.final_text_confidence == "medium" {
                "待确认"
            } else {
                "已捕获"
            }
        }
        Learning::Rejected => "不参与学习",
        _ => match record.final_text_confidence.as_str() {
            "confirmed" => "已确认",
            "high" => "已捕获",
            "medium" => "待确认",
            _ => "",
        },
    };
    if label.is_empty() {
        return None;
    }
    let src = match record.final_text_source.as_str() {
        "manual" => "手工确认",
        "click" => "点击发送",
        "autoEnter" => "自动回车",
        "keyboard" => "回车发送",
        _ => "",
    };
    let label_t = crate::i18n::t(label);
    if src.is_empty() {
        Some(label_t.into_owned())
    } else {
        let src_t = crate::i18n::t(src);
        if crate::i18n::current() == crate::i18n::Locale::En {
            Some(format!("{label_t} ({src_t})"))
        } else {
            Some(format!("{label_t}（{src_t}）"))
        }
    }
}

fn correction_kind_label(kind: &str) -> Option<&'static str> {
    match kind {
        "lexical" => Some("词语纠错"),
        "punctuation" => Some("标点"),
        "format" => Some("格式"),
        "style" => Some("表达调整"),
        "rewrite" => Some("大幅改写"),
        "sensitive" => Some("敏感内容"),
        "unknown" => Some("未分类"),
        _ => None,
    }
}

fn render_diff_box(before: &str, after: &str) -> View {
    let t = theme();
    let diff = TextDiff::from_chars(before, after);
    let mut spans: Vec<View> = Vec::new();
    let mut cur_tag: Option<ChangeTag> = None;
    let mut buf = String::new();
    let flush = |tag: ChangeTag, text: String, spans: &mut Vec<View>| {
        if text.is_empty() {
            return;
        }
        let chip = match tag {
            ChangeTag::Delete => view()
                .px(px(2.))
                .rounded(px(3.))
                .bg(rgba((t.err << 8) | 0x24))
                .child(raw_line(text, 13., t.err).line_through()),
            ChangeTag::Insert => view()
                .px(px(2.))
                .rounded(px(3.))
                .bg(rgba((t.success << 8) | 0x24))
                .child(raw_line(text, 13., t.success)),
            ChangeTag::Equal => view().child(raw_line(text, 13., t.subtle)),
        };
        spans.push(chip);
    };
    for change in diff.iter_all_changes() {
        if cur_tag == Some(change.tag()) {
            buf.push_str(change.value());
        } else {
            if let Some(prev) = cur_tag {
                flush(prev, std::mem::take(&mut buf), &mut spans);
            }
            cur_tag = Some(change.tag());
            buf.push_str(change.value());
        }
    }
    if let Some(prev) = cur_tag {
        flush(prev, buf, &mut spans);
    }
    view()
        .p(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(t.canvas_bg())
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(2.))
        .children(spans)
}

fn learning(s: Studio) -> View {
    let t = theme();
    view().gap(px(8.)).child(dynamic(move || {
        let retention_days = s.prefs.with(|p| p.history_prefs.learning_retention_days);
        let cutoff = cutoff_ts(retention_days);
        let (summary, rules) = s.history.items.with(|items| {
            s.history.learned.with(|learned| {
                let pending = items
                    .iter()
                    .filter(|e| matches!(e.learning, Learning::Pending | Learning::Candidate))
                    .count();
                let evidence =
                    expression::Evidence::collect_from(items, learned, retention_days);
                let (samples, entries) = (evidence.samples, evidence.entries);
                let mut rules_view = Vec::new();
                let mut active_count = 0usize;
                for r in learned
                    .iter()
                    .filter(|r| r.effective_ts() <= 0 || r.effective_ts() >= cutoff)
                {
                    if r.active {
                        active_count += r.pairs.len().max(1);
                    }
                    let label = pair_text(&r.pairs);
                    let scope_label = if r.scope == "global" {
                        crate::i18n::t("全局").into_owned()
                    } else if !r.app_name.is_empty() {
                        r.app_name.clone()
                    } else {
                        crate::i18n::t("当前应用").into_owned()
                    };
                    let status_label = crate::i18n::t(if r.active {
                        "生效中"
                    } else if r.candidate {
                        "候选"
                    } else {
                        "已停用"
                    });
                    let ev_raw = format!("{} 次证据", r.evidence_count.max(1));
                    let evidence = crate::i18n::t(&ev_raw);
                    let meta = format!("{scope_label} · {evidence} · {status_label}");
                    let hotword = r.hotword_suggestion().map(str::to_owned);
                    rules_view.push((
                        r.id,
                        r.active,
                        r.candidate,
                        r.scope == "global",
                        label,
                        meta,
                        hotword,
                    ));
                }
                (
                    format!("{active_count} 条生效规则   ·   {pending} 条待处理   ·   {samples} 条有效证据 / {entries} 次语音输入"),
                    rules_view,
                )
            })
        });
        view()
            .gap(px(10.))
            .child(line("个性化学习", 12., t.muted).font_weight(FontWeight::MEDIUM))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .py(px(8.))
                    .child(glyph(
                        "M12 5C9-1 4 4 5 7C0 8 1 13 3 15C1 20 8 24 12 20M12 5C15-1 20 4 19 7C24 8 23 13 21 15C23 20 16 24 12 20V5M7 10q4 1 5 5m0 0q1-4 5-5",
                        t.subtle,
                        14.,
                    ))
                    .child(line(summary, 12., t.subtle).min_w(px(0.)).flex_1())
                    .tooltip(tip("在历史里修正听写文字，确认后用于本机听写。删除记录会一并移除对应规则。")),
            )
            .child(expression::panel(s))
            .children(
                rules
                    .into_iter()
                    .map(move |(id, active, candidate, is_global, pairs, meta, hotword)| {
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .py(px(6.))
                            .border_t_1()
                            .border_color(rgb(t.line))
                            .child(raw_line(pairs, 13., t.fg).min_w(px(120.)).flex_1())
                            .child(raw_line(meta, 12., t.subtle))
                            .when_some(hotword, |v, word| {
                                v.child(button("加入热词", false, move || {
                                    let exists = s.prefs.with_untracked(|p| {
                                        p.hotwords.iter().any(|h| {
                                            h.text.trim().eq_ignore_ascii_case(word.trim())
                                        })
                                    });
                                    if exists {
                                        s.message.set("该词已在热词库中".into());
                                        return;
                                    }
                                    let full = s.prefs.with_untracked(|p| {
                                        p.hotwords.len() >= crate::application::MAX_HOTWORDS
                                    });
                                    if full {
                                        s.message.set("热词数量已达上限".into());
                                        return;
                                    }
                                    s.prefs.update(|p| {
                                        p.hotwords.push(crate::application::Hotword {
                                            text: word.clone(),
                                            weight: crate::application::DEFAULT_HOTWORD_WEIGHT,
                                        });
                                    });
                                    s.lexicon.bump_list();
                                    crate::lexicon_panel::schedule_push(s);
                                    s.message.set(format!("已加入热词：{word}"));
                                }))
                            })
                            .when(active, |v| {
                                let scope_btn_label = if is_global { "限制应用" } else { "设为全局" };
                                v.child(
                                    action(scope_btn_label, move || {
                                        let mut rules = s.history.learned.get_untracked();
                                        if let Some(r) = rules.iter_mut().find(|r| r.id == id) {
                                            if is_global {
                                                if r.app_name.trim().is_empty()
                                                    && let Some(first) = r.seen_apps.first().cloned()
                                                {
                                                    r.app_name = first;
                                                }
                                                if r.app_name.trim().is_empty() {
                                                    s.message.set("该规则未关联具体应用，无法设为限制应用".into());
                                                    return;
                                                }
                                                r.scope = "app".into();
                                                r.scope_locked_app = true;
                                                let keep = r.app_name.trim().to_owned();
                                                r.seen_apps
                                                    .retain(|a| a.eq_ignore_ascii_case(&keep));
                                                if r.seen_apps.is_empty() {
                                                    r.seen_apps.push(keep);
                                                }
                                            } else {
                                                r.scope = "global".into();
                                                r.scope_locked_app = false;
                                            }
                                            r.updated_at = Some(Local::now().timestamp());
                                            if s.history.save_learned(&rules, true, s.message) {
                                                s.history.learned.set(rules);
                                            }
                                        }
                                    })
                                    .h(px(26.))
                                    .px(px(6.))
                                    .gap(px(4.))
                                    .hover(move |v| v.bg(t.hover_bg()))
                                    .child(glyph(
                                        "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20ZM2 12h20M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10Z",
                                        t.subtle,
                                        13.,
                                    ))
                                    .child(line(scope_btn_label, 12.5, t.fg)),
                                )
                            })
                            .when(!candidate, |v| {
                                v.child(
                                    action(if active { "停用" } else { "启用" }, move || {
                                        let next_active = !active;
                                        let mut rules = s.history.learned.get_untracked();
                                        if let Some(r) = rules.iter_mut().find(|r| r.id == id) {
                                            if r.candidate {
                                                return;
                                            }
                                            r.active = next_active;
                                            if next_active {
                                                r.negative_count = 0;
                                                r.confirmed_count =
                                                    r.confirmed_count.saturating_add(1);
                                            }
                                            r.updated_at = Some(Local::now().timestamp());
                                            if s.history.save_learned(&rules, true, s.message) {
                                                s.history.learned.set(rules);
                                            }
                                        }
                                    })
                                    .h(px(26.))
                                    .px(px(6.))
                                    .gap(px(4.))
                                    .child(glyph(
                                        if active {
                                            "M10 4h4v16h-4z"
                                        } else {
                                            "M6 4l13 8-13 8z"
                                        },
                                        t.muted,
                                        12.,
                                    ))
                                    .child(line(if active { "停用" } else { "启用" }, 12., t.muted)),
                                )
                            })
                            .child({
                                let confirming = signal(false);
                                let hovered = signal(false);
                                let hover_bg = blend(t.bg, t.err, 14);
                                view()
                                    .child(
                                        action("删除", move || confirming.set(true))
                                            .h(px(26.))
                                            .px(px(6.))
                                            .gap(px(4.))
                                            .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                                            .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                                            .hover(move |v| v.bg(rgb(hover_bg)))
                                            .child(dynamic(move || {
                                                let c = if hovered.get() { t.err } else { t.subtle };
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(glyph(
                                                        "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15",
                                                        c,
                                                        12.,
                                                    ))
                                                    .child(line("删除", 12., c))
                                            })),
                                    )
                                    .child(dynamic(move || {
                                        if !confirming.get() {
                                            return view().into_element();
                                        }
                                        confirm_modal_overlay(
                                            "删除学习规则",
                                            "确定要删除这条学习规则吗？删除后不再自动应用。",
                                            "删除",
                                            true,
                                            move || {
                                                confirming.set(false);
                                                let _ = s.history.delete_learned_rule(id, s.message);
                                            },
                                            move || confirming.set(false),
                                        )
                                        .into_element()
                                    }))
                            })
                    }),
            )
    }))
}

fn pair_text(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(a, b)| format!("{a} → {b}"))
        .collect::<Vec<_>>()
        .join("、")
}

fn disclosure(s: Studio, label: &'static str, value: String) -> View {
    let shown = signal(false);
    let t = theme();
    view()
        .child(
            action(label, move || {
                reveal();
                shown.update(|v| *v = !*v)
            })
            .px(px(0.))
            .justify_start()
            .child(
                view()
                    .transition_transform()
                    .duration(duration(FAST))
                    .rotate(move || deg(if shown.get() { 90. } else { 0. }))
                    .child(glyph(NEXT, t.subtle, 14.)),
            )
            .child(line(label, 13., t.subtle)),
        )
        .child(dynamic(move || {
            if !shown.get() {
                return view();
            }
            let copy = value.clone();
            view()
                .flex_row()
                .gap(px(8.))
                .child(raw_line(value.clone(), 13., t.fg).flex_1().min_w(px(0.)))
                .child(copy_button(move || copy.clone(), s.message))
        }))
}

#[derive(Clone, Copy)]
struct Draft {
    id: Signal<Option<Uuid>>,
    text: Signal<String>,
}

fn article(s: Studio, record: Record, draft: Draft) -> View {
    let t = theme();
    let id = record.id;
    let editing = draft.id;
    let value = draft.text;
    let output_text = record.text.clone();
    let primary = record.primary_text().to_owned();
    let timestamp = Local
        .timestamp_opt(record.created_at, 0)
        .single()
        .map(|v| {
            if crate::i18n::current() == crate::i18n::Locale::En {
                v.format("%b %d, %Y %H:%M").to_string()
            } else {
                v.format("%Y/%m/%d %H:%M").to_string()
            }
        })
        .unwrap_or_default();
    let kind = record.kind.clone();
    let dictation_kind = kind == Page::Dictation.name();
    let status = record.status.clone();
    let locked_status = matches!(status.as_str(), "已识别" | "已处理");
    let original = record.original.clone();
    let source = record.source.clone();
    let app_name = record.app_name.clone();
    let audio_file = record.audio_file.clone();
    let smart_input = record.smart_input.clone();
    let smart_output = record.smart_output.clone();
    let err_text = record.error.clone();
    let is_medium = record.final_text_confidence == "medium";
    let is_candidate = record.learning == Learning::Candidate;
    let is_pending_non_medium = record.learning == Learning::Pending && !is_medium;
    let description = pair_text(&record.pairs);

    let mut extra_meta: Vec<String> = Vec::new();
    if record.smart_processing_applied {
        extra_meta.push(crate::i18n::t("经过智能处理").into_owned());
    }
    if let Some(m) = learning_meta_label(&record) {
        extra_meta.push(m);
    }
    if let Some(ck) = correction_kind_label(&record.correction_kind) {
        extra_meta.push(crate::i18n::t(ck).into_owned());
    }
    if !app_name.is_empty() {
        extra_meta.push(app_name.clone());
    }
    let extra_meta_text = extra_meta.join("   ·   ");
    let kind_label = crate::i18n::t(&kind).into_owned();
    let status_badge = render_status_badge(&status, &err_text);

    view()
        .py(px(12.))
        .gap(px(8.))
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(raw_line(kind_label, 12., t.subtle))
                        .child(status_badge)
                        .when(!extra_meta_text.is_empty(), |v| {
                            v.child(raw_line(format!("·   {extra_meta_text}"), 12., t.subtle))
                        }),
                )
                .child(line(timestamp, 12., t.subtle)),
        )
        .child(dynamic(move || {
            if editing.get() == Some(id) {
                let old = primary.clone();
                return view()
                    .gap(px(8.))
                    .child(editor(
                        "编辑记录",
                        "输入文本",
                        100.,
                        move || value.get(),
                        move |v| value.set(v.into()),
                    ))
                    .child(
                        view()
                            .flex_row()
                            .gap(px(6.))
                            .child(
                                button("保存", true, move || {
                                    let allow_learning = s
                                        .prefs
                                        .with_untracked(|p| p.history_prefs.correction_learning);
                                    if s.history.save_manual_edit(
                                        id,
                                        value.get_untracked(),
                                        allow_learning,
                                        s.message,
                                    ) {
                                        editing.set(None);
                                    }
                                })
                                .disabled(move || value.with(|v| v.trim().is_empty())),
                            )
                            .child(button("取消", false, move || {
                                value.set(old.clone());
                                editing.set(None)
                            })),
                    );
            }
            let copy = primary.clone();
            let retry_text = output_text.clone();
            let edit = primary.clone();
            let err_copy = err_text.clone();
            let mut body = view().gap(px(6.)).child(if primary.is_empty() {
                if !audio_file.is_empty() {
                    line("尚未产出文字，已保留录音（可回放或重新识别）", 13., t.subtle)
                } else {
                    line("未获得识别文字", 13., t.fg)
                }
            } else {
                raw_line(primary.clone(), 13., t.fg)
            });
            if !original.is_empty() && original != primary {
                body = body.child(render_diff_box(&original, &primary));
            }
            if !err_text.is_empty() {
                body = body.child(line(err_text.clone(), 12., t.err));
            }
            if !original.is_empty() && original != primary {
                body = body.child(disclosure(s, "系统输出", original.clone()));
            }
            if !source.is_empty() && source != primary && source != original {
                body = body.child(disclosure(
                    s,
                    if dictation_kind { "识别原文" } else { "原始内容" },
                    source.clone(),
                ));
            }
            if s.developer.get_untracked() && !smart_input.is_empty() {
                body = body.child(disclosure(s, "智能处理输入", smart_input.clone()));
            }
            if s.developer.get_untracked() && !smart_output.is_empty() && smart_output != primary {
                body = body.child(disclosure(s, "模型原始输出", smart_output.clone()));
            }
            if is_medium {
                let confirm_text = primary.clone();
                body = body.child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(button("确认并学习", true, move || {
                            let allow_learning = s
                                .prefs
                                .with_untracked(|p| p.history_prefs.correction_learning);
                            let _ = s.history.save_manual_edit(
                                id,
                                confirm_text.clone(),
                                allow_learning,
                                s.message,
                            );
                        }))
                        .child(button("忽略", false, move || {
                            s.history.update(id, s.message, |e| {
                                if !e.original.is_empty() {
                                    e.text = std::mem::take(&mut e.original);
                                }
                                e.final_text_confidence.clear();
                                e.final_text_source.clear();
                                e.correction_kind.clear();
                                e.learning = Learning::None;
                                e.pairs.clear();
                            });
                        })),
                );
            } else if is_candidate {
                body = body
                    .when(!description.is_empty(), |v| {
                        v.child(raw_line(description.clone(), 13., t.subtle))
                    })
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(
                                button("确认学习", true, move || {
                                    let _ = s.history.confirm_candidate_record(id, s.message);
                                })
                                .tooltip(tip("在以后的本机听写中应用上面的替换。")),
                            )
                            .child(button("仅保留记录", false, move || {
                                let _ = s.history.reject_record_learning(id, s.message);
                            })),
                    );
            } else if is_pending_non_medium {
                body = body.child(
                    view().flex_row().gap(px(6.)).child(button("不参与学习", false, move || {
                        let _ = s.history.reject_record_learning(id, s.message);
                    })),
                );
            }
            body.child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_center()
                    .pt(px(4.))
                    .when(!audio_file.is_empty(), |v| {
                        let wav = audio_file.clone();
                        let playing = s.history.playing_audio;
                        v.child(dynamic(move || {
                            let is_playing = playing.get() == Some(id);
                            let wav_name = wav.clone();
                            button(
                                if is_playing { "停止" } else { "回放" },
                                is_playing,
                                move || {
                                    if is_playing {
                                        stop_history_playback();
                                        playing.set(None);
                                    } else {
                                        play_history_wav(s, &wav_name, playing, id, s.message);
                                    }
                                },
                            )
                        }))
                    })
                    .when(
                        dictation_kind
                            && !audio_file.is_empty()
                            && !locked_status
                            && (output_text.is_empty() || matches!(status.as_str(), "失败" | "已取消")),
                        |v| {
                            let wav = audio_file.clone();
                            let retranscribing = s.history.retranscribing;
                            v.child(dynamic(move || {
                                let this_running = retranscribing.get() == Some(id);
                                let disabled = retranscribing.get().is_some()
                                    || s.busy.get().is_some()
                                    || s.file_busy.get().is_some()
                                    || s.resetting.get()
                                    || s.migrating_data_root.get()
                                    || crate::settings_ext::is_data_root_op_active();
                                let wav_name = wav.clone();
                                button(
                                    if this_running { "识别中…" } else { "重新识别" },
                                    false,
                                    move || {
                                        s.retranscribe_history_record(id, wav_name.clone());
                                    },
                                )
                                .disabled(disabled)
                            }))
                        },
                    )
                    .child({
                        let no_text = primary.is_empty();
                        copy_button(move || copy.clone(), s.message).disabled(no_text)
                    })
                    .when(!err_copy.is_empty(), |v| {
                        v.child(button("复制错误", false, move || {
                            let text = err_copy.clone();
                            s.spawn_app(async move {
                                let _ = set_clipboard_text(text).await;
                                s.message.set("已复制错误".into());
                            });
                        }))
                    })
                    .child({
                        let retry_app = app_name.clone();
                        let no_text = output_text.is_empty();
                        button("重试注入", false, move || {
                            s.retry_history_injection(
                                retry_text.clone(),
                                retry_app.clone(),
                            );
                        })
                        .disabled(locked_status || no_text)
                    })
                    .child({
                        let no_text = primary.is_empty();
                        button("修正", false, move || {
                            value.set(edit.clone());
                            editing.set(Some(id))
                        })
                        .disabled(move || {
                            locked_status || no_text || editing.get().is_some()
                        })
                    })
                    .child(deletion(s, id)),
            )
        }))
}

pub fn page(s: Studio) -> View {
    cleanup(stop_history_playback);
    let t = theme();
    let search = signal(String::new());
    let draft = Draft {
        id: signal(None),
        text: signal(String::new()),
    };
    effect(move || {
        if let Some(id) = draft.id.get()
            && !s
                .history
                .items
                .with(|items| items.iter().any(|e| e.id == id))
        {
            draft.id.set(None);
            draft.text.set(String::new())
        }
    });
    let query = signal(String::new());
    let offset = signal(0usize);
    effect(move || {
        let value = search.get().trim().to_lowercase();
        if value.is_empty() {
            query.set(value);
            return;
        }
        spawn(async move {
            timer(std::time::Duration::from_millis(200)).await;
            if search
                .try_get()
                .is_some_and(|v| v.trim().to_lowercase() == value)
            {
                query.try_set(value);
            }
        });
    });
    effect(move || {
        let _ = (query.get(), s.history_kind.get(), s.history_status.get());
        offset.set(0)
    });
    view()
        .gap(px(16.))
        .child(
            line(
                "默认保留最近 30 天的本地语音输入与智能助手结果；在历史设置中开启「保存历史录音」后可回放诊断收音。",
                12.5,
                t.subtle,
            )
            .line_height(nsh_core::LineHeight::Multiple(1.5)),
        )
        .child(
            text(move || {
                s.history
                    .totals
                    .with(|totals| crate::i18n::t(&totals.format_line()).into_owned())
            })
            .font_family(FONT)
            .text_size(px(12.))
            .text_color(rgb(t.subtle))
            .tooltip(tip("只统计次数、字数和时长，不保存正文或音频。节省时间按每分钟输入 40 个汉字或 40 个英文单词估算。")),
        )
        .child(dynamic(move || {
            let Some(notice) = s.history.recovery_notice.get() else {
                return view();
            };
            view()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgba((t.warn << 8) | 0x66))
                .bg(rgba((t.warn << 8) | 0x1a))
                .child(line(notice, 13., t.fg).flex_1().min_w(px(0.)))
                .child(button("知道了", false, move || {
                    if let Some(dir) = history_dir() {
                        crate::history_db::dismiss_recovery_notice(&dir);
                    }
                    s.history.recovery_notice.set(None);
                }))
        }))
        .child(learning(s))
        .child(
            view()
                .flex_row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    view()
                        .relative()
                        .flex_1()
                        .min_w(px(160.))
                        .justify_center()
                        .child(
                            editor(
                                "搜索历史",
                                "搜索历史",
                                28.,
                                move || search.get(),
                                move |v| search.set(v.into()),
                            )
                            .pl(px(36.))
                            .py(px(3.))
                            .text_size(px(13.))
                            .rounded(px(6.)),
                        )
                        .child(view().absolute().left(px(12.)).child(glyph(
                            "M17 17l5 5M18 10a8 8 0 1 0-16 0 8 8 0 1 0 16 0",
                            t.faint,
                            16.,
                        ))),
                )
                .child(dropdown(s, Picker::HistoryStatus))
                .child(dropdown(s, Picker::HistoryType)),
        )
        .child(dynamic(move || {
            let needle = query.get();
            let kind = s.history_kind.get();
            let status = s.history_status.get();
            let (len, start, page) = s.history.items.with(|items| {
                let records = items
                    .iter()
                    .filter(|e| e.matches(kind, status, &needle))
                    .collect::<Vec<_>>();
                let len = records.len();
                let start = offset
                    .get()
                    .min(len.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE);
                let page = records
                    .into_iter()
                    .skip(start)
                    .take(PAGE_SIZE)
                    .cloned()
                    .collect::<Vec<_>>();
                (len, start, page)
            });
            let range = if len == 0 {
                "暂无记录".to_owned()
            } else {
                format!("{} – {} / {len}", start + 1, (start + PAGE_SIZE).min(len))
            };
            view()
                .gap(px(12.))
                .when(len == 0, |v| {
                    v.child(view().py(px(64.)).items_center().child(line(
                        "没有符合条件的记录",
                        13.,
                        t.subtle,
                    )))
                })
                .children(
                    page.into_iter()
                        .map(move |record| article(s, record, draft)),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .child(line(range, 12., t.subtle))
                        .child(
                            view()
                                .flex_row()
                                .gap(px(8.))
                                .child(
                                    secondary("上一页", move || {
                                        offset.set(start.saturating_sub(PAGE_SIZE))
                                    })
                                    .disabled(start == 0),
                                )
                                .child(
                                    secondary("下一页", move || offset.set(start + PAGE_SIZE))
                                        .disabled(start + PAGE_SIZE >= len),
                                ),
                        ),
                )
        }))
}

#[cfg(test)]
fn active_rules(records: &[Record]) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    records
        .iter()
        .filter(|e| e.learning == Learning::Active)
        .flat_map(|e| &e.pairs)
        .filter(|(before, _)| seen.insert(before.clone()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrections_only_match_the_original_utterance() {
        let rules = vec![("甲".into(), "乙".into()), ("乙".into(), "丙".into())];
        assert_eq!(crate::engine::correct(&rules, "甲".into()), "乙");
    }
    #[test]
    fn disk_history_omits_session_entries_and_preserves_manual_corrections() {
        let temporary = Record::new("翻译输入", "已完成", "不写入的样本".into());
        let mut saved = Record::new("语音输入", "已完成", "请把侧试报告发给测试组".into());
        saved.transient = false;
        saved.edit("请把测试报告发给测试组".into());
        let json = encode(&[temporary, saved]).unwrap();
        assert!(!json.contains("不写入的样本"));
        let mut records: Vec<Record> = serde_json::from_str(&json).unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].matches(0, 0, "侧试"));
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "侧试".into()),
            "侧试"
        );
        records[0].learning = Learning::Active;
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "侧试".into()),
            "测试"
        );
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "https://example.org/侧试".into()),
            "https://example.org/侧试"
        );
        records[0].edit("请把侧试报告发给测试组".into());
        assert!(records[0].original.is_empty());
        assert_eq!(
            crate::engine::correct(&active_rules(&records), "侧试".into()),
            "侧试"
        )
    }
    #[test]
    fn learned_rule_promotes_to_global_across_apps_and_suggests_hotword() {
        let mut rule = LearnedRule {
            pairs: vec![("侧试".into(), "测试".into())],
            evidence_count: 3,
            ..Default::default()
        };
        rule.note_app("Code.exe");
        assert_eq!(rule.scope, "app");
        rule.note_app("WeChat.exe");
        assert_eq!(rule.scope, "global");
        assert_eq!(rule.hotword_suggestion(), Some("测试"));
    }
    #[test]
    fn history_prefs_normalize_dependencies_and_match_excluded_apps() {
        let mut prefs = crate::application::HistoryPrefs {
            retention_days: 0,
            learning_retention_days: 99999,
            observe_edits: false,
            correction_learning: true,
            cloud_learning: true,
            excluded_apps: vec![
                " 1Password.exe ".into(),
                "1password.EXE".into(),
                "KeePassXC".into(),
            ],
            ..Default::default()
        };
        prefs.normalize();
        assert_eq!(prefs.retention_days, 30);
        assert_eq!(prefs.learning_retention_days, 3650);
        assert!(!prefs.correction_learning);
        assert!(!prefs.cloud_learning);
        assert_eq!(prefs.excluded_apps, vec!["1Password.exe", "KeePassXC"]);
        assert!(prefs.is_app_excluded("1password"));
        assert!(prefs.is_app_excluded("1Password.EXE"));
        assert!(prefs.is_app_excluded("1Password.Exe"));
        assert!(prefs.is_app_excluded(r"C:\Program Files\1Password\1Password.exe"));
        assert!(prefs.is_app_excluded("/Applications/KeePassXC.app"));
        assert!(prefs.is_app_excluded("keepassxc.exe"));
        assert!(!prefs.is_app_excluded("Code.exe"));
    }
    #[test]
    fn usage_totals_accumulate_independently_of_record_deletion() {
        let mut totals = UsageTotals::default();
        totals.add("你好世界 test", 2_000);
        assert_eq!(totals.actions, 1);
        assert_eq!(totals.chars, 8);
        assert_eq!(totals.spoken_ms, 2_000);
        assert!(totals.format_line().contains("成功 1 次"));
    }

    #[test]
    fn observed_medium_confidence_waits_for_confirmation_and_delete_recomputes_rules() {
        let mut r1 = Record::new("语音输入", "已完成", "请发给侧试组".into());
        r1.app_name = "Code.exe".into();
        r1.edit_observed("请发给测试组".into(), "click", "medium", true);
        assert_eq!(r1.learning, Learning::Pending);
        assert_eq!(r1.final_text_confidence, "medium");
        assert_eq!(r1.final_text_source, "click");
        assert!(!r1.pairs.is_empty());

        let make_high = |app: &str| {
            let mut r = Record::new("语音输入", "已完成", "请发给侧试组".into());
            r.app_name = app.into();
            r.edit_observed("请发给测试组".into(), "keyboard", "high", true);
            assert_eq!(r.final_text_confidence, "high");
            assert!(!r.pairs.is_empty());
            r
        };
        let a = make_high("Code.exe");
        let b = make_high("WeChat.exe");
        let mut c = make_high("Notes.exe");
        c.learning = Learning::Active;
        let pair = a.pairs[0].clone();
        let mut rules = vec![LearnedRule {
            id: Uuid::new_v4(),
            record_id: Some(a.id),
            origin: "observed".into(),
            pairs: vec![pair.clone()],
            evidence_count: 3,
            confirmed_count: 0,
            seen_apps: vec!["Code.exe".into(), "WeChat.exe".into(), "Notes.exe".into()],
            ..Default::default()
        }];
        // 删除 3 条中的第 1 条，仍剩 2 条支撑证据：规则应保留并重绑定 record_id。
        let mut rem_two = vec![b.clone(), c.clone()];
        let (changed, downgraded_1) =
            recompute_learned_rules_after_delete(&mut rules, a.id, &[pair.clone()], &mut rem_two);
        assert!(changed);
        assert!(downgraded_1.is_empty());
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].evidence_count, 2);
        assert_eq!(rules[0].record_id, Some(b.id));

        // 再删 1 条后仅剩 1 条未确认观察证据：规则被移除且剩余记录降级为 Candidate，防止僵尸复活。
        let mut rem_one = vec![c];
        let (changed2, downgraded_2) =
            recompute_learned_rules_after_delete(&mut rules, b.id, &[pair], &mut rem_one);
        assert!(changed2);
        assert!(rules.is_empty());
        assert_eq!(rem_one[0].learning, Learning::Candidate);
        assert_eq!(downgraded_2, vec![rem_one[0].id]);
    }

    #[test]
    fn manual_confirm_activates_non_lexical_and_reclassifies_previously_unlearned_edits() {
        // 1. 中置信度非词汇类修改（标点/改写等）点击「确认并学习」后应激活为 Learning::Active。
        let mut r_punct = Record::new("语音输入", "已完成", "今天天气真好".into());
        r_punct.edit_observed("今天天气真好！".into(), "click", "medium", true);
        assert_eq!(r_punct.learning, Learning::Pending);
        assert!(r_punct.pairs.is_empty());
        r_punct.apply_edit_inner("今天天气真好！".into(), "manual", "confirmed", true, true);
        assert_eq!(r_punct.learning, Learning::Active);
        assert_eq!(r_punct.final_text_source, "manual");
        assert_eq!(r_punct.final_text_confidence, "confirmed");

        // 2. 在学习关闭期间捕获的中置信度修改，开启学习后点击「确认并学习」应补分类并激活。
        let mut r_unlearned = Record::new("语音输入", "已完成", "请发给侧试组".into());
        r_unlearned.edit_observed("请发给测试组".into(), "click", "medium", false);
        assert_eq!(r_unlearned.learning, Learning::None);
        assert!(r_unlearned.pairs.is_empty());
        r_unlearned.apply_edit_inner("请发给测试组".into(), "manual", "confirmed", true, true);
        assert_eq!(r_unlearned.learning, Learning::Active);
        assert!(!r_unlearned.pairs.is_empty());
    }

    #[test]
    fn status_badge_distinguishes_normal_cancelled_interrupted_and_error() {
        assert_eq!(status_badge_spec("已完成", ""), (StatusTone::Normal, "已完成"));
        assert_eq!(status_badge_spec("已取消", ""), (StatusTone::Cancelled, "主动取消"));
        assert_eq!(
            status_badge_spec("失败", "上次任务因应用退出中断"),
            (StatusTone::Interrupted, "异常中断")
        );
        assert_eq!(
            status_badge_spec("失败", "网络连接超时"),
            (StatusTone::Error, "异常错误")
        );
        assert_eq!(
            status_badge_spec("已识别", ""),
            (StatusTone::Live, "实时已保存")
        );
        assert_eq!(
            status_badge_spec("已处理", ""),
            (StatusTone::Live, "结果已保存，待输入")
        );
    }

    #[test]
    fn atomic_wav_save_replaces_existing_file_without_leaving_tmp() {
        let dir = std::env::temp_dir().join(format!("sayit-wav-atomic-{}", Uuid::new_v4()));
        let id = Uuid::new_v4();
        let first = save_history_wav_in_dir(&dir, id, &[100i16; 160]).expect("first wav");
        let second = save_history_wav_in_dir(&dir, id, &[200i16; 320]).expect("second wav");
        assert_eq!(first, second);
        let path = dir.join(&second);
        let tmp = dir.join(format!("{id}.wav.tmp"));
        assert!(path.is_file());
        assert!(!tmp.exists());
        let reader = hound::WavReader::open(&path).expect("valid wav");
        assert_eq!(reader.len(), 320);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_rule_never_resurrects_and_migrated_rule_survives_history_deletion() {
        // 1. 停用规则后，collect_active_rules_for_app 只认 learned，不再被旧 items 回退扫描复活
        let disabled = LearnedRule {
            id: Uuid::new_v4(),
            record_id: None,
            pairs: vec![("开汇".into(), "开会".into())],
            app_name: "WeChat".into(),
            scope: "app".into(),
            origin: "observed".into(),
            active: false,
            candidate: false,
            evidence_count: 3,
            ..Default::default()
        };
        assert!(collect_active_rules_for_app(&[disabled], "WeChat", 365).is_empty());

        // 2. 从正式版迁移来的 observed 规则（record_id == None）在删除同词对历史记录时不被误删
        let mut rec = Record::new("语音输入", "已完成", "明天开会".into());
        rec.original = "明天开汇".into();
        rec.pairs = vec![("开汇".into(), "开会".into())];
        rec.learning = Learning::Active;
        let migrated_id = Uuid::new_v4();
        let mut rules = vec![LearnedRule {
            id: migrated_id,
            record_id: None,
            pairs: vec![("开汇".into(), "开会".into())],
            app_name: "WeChat".into(),
            scope: "app".into(),
            origin: "observed".into(),
            active: true,
            candidate: false,
            evidence_count: 2,
            ..Default::default()
        }];
        let mut remaining: Vec<Record> = Vec::new();
        let (changed, downgraded) = recompute_learned_rules_after_delete(
            &mut rules,
            rec.id,
            &[("开汇".into(), "开会".into())],
            &mut remaining,
        );
        assert!(!changed);
        assert!(downgraded.is_empty());
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].id, migrated_id);

        // 3. 早期纯 JSON 历史在一次性迁移时可将缺失的激活词对补齐到 learned
        let mut backfilled = Vec::new();
        assert!(backfill_legacy_json_rules(&[rec], &mut backfilled));
        assert_eq!(backfilled.len(), 1);
        assert_eq!(
            collect_active_rules_for_app(&backfilled, "", 365)
                .into_iter()
                .map(|(_, a, b)| (a, b))
                .collect::<Vec<_>>(),
            vec![("开汇".into(), "开会".into())]
        );
    }

    #[test]
    fn expired_cleanup_preserves_records_and_wav_when_db_write_fails_and_deletes_after_success() {
        let _serial = crate::settings_ext::test_data_root_lock();
        let dir = std::env::temp_dir().join(format!("sayit-hist-prune-{}", Uuid::new_v4()));
        let audio_dir = dir.join("history-audio");
        std::fs::create_dir_all(&audio_dir).unwrap();

        let mut expired = Record::new("语音输入", "已完成", "过期记录".into());
        expired.mark_persisted();
        expired.created_at = 1_700_000_000;
        expired.audio_file =
            save_history_wav_in_dir(&audio_dir, expired.id, &[120i16; 160]).expect("expired wav");

        let mut fresh = Record::new("语音输入", "已完成", "有效记录".into());
        fresh.mark_persisted();
        fresh.created_at = 1_750_000_000;
        fresh.audio_file =
            save_history_wav_in_dir(&audio_dir, fresh.id, &[240i16; 160]).expect("fresh wav");

        let expired_wav = audio_dir.join(&expired.audio_file);
        let fresh_wav = audio_dir.join(&fresh.audio_file);
        let cutoff = 1_740_000_000;
        let mut items = vec![fresh.clone(), expired.clone()];

        // 在数据库路径占位目录模拟写库失败：记录与磁盘 WAV 都必须完整保留。
        let db_blocker = dir.join(crate::history_db::HISTORY_DB_FILE);
        std::fs::create_dir(&db_blocker).unwrap();
        assert!(persist_pruned_records_in_dir(&dir, &mut items, cutoff, false).is_err());
        assert_eq!(items.len(), 2);
        assert!(expired_wav.is_file());
        assert!(fresh_wav.is_file());

        // 解除写库阻塞后重试：先落库成功再删过期 WAV，未过期记录和 WAV 保留。
        std::fs::remove_dir(&db_blocker).unwrap();
        assert_eq!(
            persist_pruned_records_in_dir(&dir, &mut items, cutoff, false),
            Ok(true)
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, fresh.id);
        assert!(!expired_wav.exists());
        assert!(fresh_wav.is_file());

        let loaded = crate::history_db::load_from(&dir);
        assert_eq!(loaded.records.len(), 1);
        assert_eq!(loaded.records[0].id, fresh.id);

        crate::history_db::wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_protection_blocks_auto_prune_of_records_wav_and_rules_while_keeping_updated_at_semantics() {
        let _serial = crate::settings_ext::test_data_root_lock();
        struct ReadonlyRestore(bool);
        impl Drop for ReadonlyRestore {
            fn drop(&mut self) {
                crate::settings::set_storage_corrupt_readonly(self.0);
            }
        }
        let _restore = ReadonlyRestore(crate::settings::is_storage_corrupt_readonly());

        let dir = std::env::temp_dir().join(format!("sayit-hist-ro-prune-{}", Uuid::new_v4()));
        let audio_dir = dir.join("history-audio");
        std::fs::create_dir_all(&audio_dir).unwrap();

        let now = Local::now().timestamp();
        let mut old_rec = Record::new("语音输入", "已完成", "60天前重要记录".into());
        old_rec.mark_persisted();
        old_rec.created_at = now - 60 * 86_400;
        old_rec.audio_file =
            save_history_wav_in_dir(&audio_dir, old_rec.id, &[100i16; 160]).expect("old wav");
        let old_wav = audio_dir.join(&old_rec.audio_file);
        crate::history_db::save_all_records(&dir, &[old_rec.clone()]).unwrap();

        let old_rule_edited = LearnedRule {
            pairs: vec![("旧词".into(), "新词".into())],
            created_at: now - 220 * 86_400,
            updated_at: Some(now - 5 * 86_400),
            last_used_at: None,
            ..Default::default()
        };
        let old_rule_stale = LearnedRule {
            pairs: vec![("过期词".into(), "删掉".into())],
            created_at: now - 220 * 86_400,
            updated_at: Some(now - 200 * 86_400),
            last_used_at: None,
            ..Default::default()
        };

        // 只读保护态：自动清理入口一律不删过期记录、录音与过期规则。
        crate::settings::set_storage_corrupt_readonly(true);
        let mut items = vec![old_rec.clone()];
        let mut rules = vec![old_rule_edited.clone(), old_rule_stale.clone()];
        assert!(!is_expired_record(&old_rec, cutoff_ts(30)));
        assert_eq!(
            persist_pruned_records_in_dir(&dir, &mut items, cutoff_ts(30), false),
            Ok(false)
        );
        assert_eq!(items.len(), 1);
        assert!(old_wav.is_file());
        assert!(!retain_unexpired_learned_rules(&mut rules, cutoff_ts(180)));
        assert_eq!(rules.len(), 2);

        // 解除只读保护后：180天前创建但近期编辑过的规则保留，未编辑过的真正过期规则才清理。
        crate::settings::set_storage_corrupt_readonly(false);
        assert!(retain_unexpired_learned_rules(&mut rules, cutoff_ts(180)));
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].id, old_rule_edited.id);

        crate::history_db::wal_checkpoint_truncate(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn source_only_record_falls_back_to_source_for_primary_text_and_manual_edit() {
        let mut rec = Record::new("语音输入", "失败", String::new());
        rec.source = "请发给侧试组".into();
        assert_eq!(rec.primary_text(), "请发给侧试组");

        // 未改动原文直接保存不应制造虚假修改或学习记录。
        rec.edit_manual("请发给侧试组".into(), true);
        assert!(rec.text.is_empty());
        assert!(rec.original.is_empty());
        assert_eq!(rec.learning, Learning::None);

        // 基于回退原文手工修正后，原文本成为对比基线并正常提取学习规则。
        rec.edit_manual("请发给测试组".into(), true);
        assert_eq!(rec.primary_text(), "请发给测试组");
        assert_eq!(rec.text, "请发给测试组");
        assert_eq!(rec.original, "请发给侧试组");
        assert_eq!(rec.learning, Learning::Active);
        assert_eq!(rec.pairs, vec![("侧".into(), "测".into())]);
    }

    #[test]
    fn history_reset_restores_writable_and_unwritable_upsert_reports_failure() {
        let _serial = crate::settings_ext::test_data_root_lock();
        struct RootRestore(Option<std::path::PathBuf>, std::path::PathBuf);
        impl Drop for RootRestore {
            fn drop(&mut self) {
                let _ = crate::settings_ext::swap_active_root_for_test(self.0.take());
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let temp_root =
            std::env::temp_dir().join(format!("sayit-hist-reset-{}", Uuid::new_v4()));
        let outside_dir =
            std::env::temp_dir().join(format!("sayit-hist-outside-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&temp_root).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        let outside_sentinel = outside_dir.join(crate::history_db::HISTORY_DB_FILE);
        std::fs::write(&outside_sentinel, b"outside-untouched").unwrap();
        let prev_root = crate::settings_ext::swap_active_root_for_test(Some(temp_root.clone()));
        let _guard = RootRestore(prev_root, temp_root.clone());

        assert_eq!(history_dir().as_deref(), Some(temp_root.as_path()));

        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, std::sync::atomic::Ordering::Release);
        thread_local! {
            static RESET_PATHS: std::cell::RefCell<(std::path::PathBuf, std::path::PathBuf)> =
                const { std::cell::RefCell::new((std::path::PathBuf::new(), std::path::PathBuf::new())) };
        }
        RESET_PATHS.with(|cell| *cell.borrow_mut() = (temp_root.clone(), outside_sentinel.clone()));
        #[component]
        fn HistoryResetProbe() -> impl IntoElement {
            let (temp_root, outside_sentinel) = RESET_PATHS.with(|cell| cell.borrow().clone());
            let prefs = signal(crate::application::Preferences::default());
            let message = signal(String::new());
            let history = History::new(false, prefs, message);
            history
                .recovery_notice
                .set(Some("历史库已损坏，进入只读保护".into()));
            assert!(!history.is_writable_untracked());

            // 处于只读保护态时写入应明确返回 false，以便调用方保留临时恢复录音。
            let rec = Record::new("语音输入", "已完成", "测试文本".into());
            let (_, saved_ok) = history.insert_with_retention_with_status(rec, true, 30, message);
            assert!(!saved_ok);

            // 放一份编造的录音与无法删除的库占位目录：reset_all 必须返回失败、保持只读且不清恢复提示与录音。
            let audio_dir = temp_root.join("history-audio");
            std::fs::create_dir_all(&audio_dir).unwrap();
            let wav_name =
                save_history_wav_in_dir(&audio_dir, Uuid::new_v4(), &[120i16; 160]).unwrap();
            let wav_path = audio_dir.join(&wav_name);
            let db_blocker = temp_root.join(crate::history_db::HISTORY_DB_FILE);
            std::fs::create_dir(&db_blocker).unwrap();

            assert!(history.reset_all().is_err());
            assert!(!history.is_writable_untracked());
            assert!(history.recovery_notice.get_untracked().is_some());
            assert!(wav_path.is_file());

            // 移除占位目录，放回编造的历史库与恢复提示文件（-shm 刻意不创建以验证 NotFound 算成功）。
            std::fs::remove_dir(&db_blocker).unwrap();
            let fake_db = temp_root.join(crate::history_db::HISTORY_DB_FILE);
            let fake_wal = temp_root.join(crate::history_db::HISTORY_DB_WAL_FILE);
            let fake_notice = temp_root.join(crate::history_db::RECOVERY_NOTICE_FILE);
            std::fs::write(&fake_db, b"fake-sqlite").unwrap();
            std::fs::write(&fake_wal, b"fake-wal").unwrap();
            std::fs::write(&fake_notice, b"{}").unwrap();

            assert!(history.reset_all().is_ok());
            assert!(history.is_writable_untracked());
            assert!(history.recovery_notice.get_untracked().is_none());
            assert!(!fake_db.exists());
            assert!(!fake_wal.exists());
            assert!(!fake_notice.exists());
            assert!(!wav_path.exists());
            assert!(outside_sentinel.is_file());

            FINISHED.store(true, std::sync::atomic::Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<HistoryResetProbe>(|| ()));
        core.commit().expect("历史重置可写性验证");
        assert!(FINISHED.load(std::sync::atomic::Ordering::Acquire));
        let _ = std::fs::remove_dir_all(&outside_dir);
    }
}
