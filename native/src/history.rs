use crate::{
    application::Page,
    picker::{HISTORY_STATUS, HISTORY_TYPES, Picker, dropdown},
    state::Studio,
    widgets::*,
};
use chrono::{Local, TimeZone};
use nsh_core::{prelude::*, storage::Storage};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::correction::classify_correction;
#[path = "expression.rs"]
mod expression;
#[cfg(windows)]
pub(crate) fn preview_learning(s: Studio, mode: &str) {
    expression::preview(s, mode)
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
enum Learning {
    #[default]
    None,
    Pending,
    Active,
    Disabled,
}

const KEY: &str = "dictation-history";
const USAGE_KEY: &str = "sayit-usage-totals";
const LEARNING_KEY: &str = "sayit-learning-memory";
const LIMIT: usize = 100;
const PAGE_SIZE: usize = 30;

fn cutoff_ts(retention_days: u32) -> i64 {
    Local::now().timestamp() - i64::from(retention_days.clamp(1, 3650)) * 86_400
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
            let text = if e.original.is_empty() {
                &e.text
            } else {
                &e.original
            };
            totals.add(text, e.spoken_ms);
        }
        totals
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LearnedRule {
    pub id: Uuid,
    pub record_id: Option<Uuid>,
    pub pairs: Vec<(String, String)>,
    pub active: bool,
    pub created_at: i64,
}

fn history_audio_dir() -> Option<std::path::PathBuf> {
    crate::settings_ext::effective_data_dir().map(|d| d.join("history-audio"))
}

pub(crate) fn save_history_wav(record_id: Uuid, pcm: &[i16]) -> Option<String> {
    if pcm.is_empty() {
        return None;
    }
    let dir = history_audio_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let filename = format!("{record_id}.wav");
    let path = dir.join(&filename);
    let file = std::fs::File::create(&path).ok()?;
    let mut writer = hound::WavWriter::new(
        std::io::BufWriter::new(file),
        hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .ok()?;
    for &sample in pcm {
        writer.write_sample(sample).ok()?;
    }
    writer.finalize().ok()?;
    Some(filename)
}

fn delete_history_wav(filename: &str) {
    let trimmed = filename.trim();
    if trimmed.is_empty() || trimmed.contains(['\\', '/', ':']) {
        return;
    }
    if let Some(dir) = history_audio_dir() {
        let _ = std::fs::remove_file(dir.join(trimmed));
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

fn play_history_wav(filename: &str, playing: Signal<Option<Uuid>>, id: Uuid, message: Signal<String>) {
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
    spawn(async move {
        let done_ok = nsh_core::element::blocking(move || -> Result<(), String> {
            let host = cpal::default_host();
            let device = host
                .default_output_device()
                .ok_or_else(|| "未找到系统默认音频输出设备".to_owned())?;
            let supported = device
                .default_output_config()
                .map_err(|e| format!("读取音频输出配置失败：{e}"))?;
            let config: cpal::StreamConfig = supported.clone().into();
            let channels = config.channels as usize;
            let step = wav_rate as f64 / config.sample_rate.0 as f64;
            let mut at = 0.0f64;
            let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<()>(1);
            let build_f32 = |dev: &cpal::Device| {
                let tx = done_tx.clone();
                let pcm = samples.clone();
                dev.build_output_stream(
                    &config,
                    move |buf: &mut [f32], _| {
                        if at as usize >= pcm.len()
                            || AUDIO_PLAYBACK_GEN.load(std::sync::atomic::Ordering::Acquire)
                                != my_gen
                        {
                            buf.fill(0.0);
                            let _ = tx.try_send(());
                            return;
                        }
                        for frame in buf.chunks_exact_mut(channels) {
                            let i = at as usize;
                            let a = pcm.get(i).copied().unwrap_or(0.0);
                            let b = pcm.get(i + 1).copied().unwrap_or(a);
                            frame.fill((a + (b - a) * at.fract() as f32).clamp(-1.0, 1.0));
                            at += step;
                        }
                    },
                    |_| {},
                    None,
                )
            };
            let stream = build_f32(&device).map_err(|e| format!("播放历史录音失败：{e}"))?;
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

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub(crate) id: Uuid,
    kind: String,
    status: String,
    pub text: String,
    pub created_at: i64,
    pub spoken_ms: u64,
    pub source: String,
    pub original: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub audio_file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub smart_input: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub smart_output: String,
    learning: Learning,
    pairs: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stats_excluded: bool,
    #[serde(skip)]
    transient: bool,
    #[cfg(windows)]
    #[serde(skip)]
    pub question_service: Option<crate::application::Service>,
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
            learning: Learning::None,
            pairs: vec![],
            stats_excluded: false,
            transient: true,
            #[cfg(windows)]
            question_service: None,
        }
    }
    pub(crate) fn is_persisted_dictation(&self) -> bool {
        !self.transient && self.kind == Page::Dictation.name() && self.status == "已完成"
    }
    #[cfg(test)]
    pub(crate) fn mark_persisted(&mut self) {
        self.transient = false;
    }
    pub fn edit(&mut self, next: String) {
        self.edit_with_learning(next, true);
    }
    pub fn edit_with_learning(&mut self, next: String, allow_learning: bool) {
        if self.text == next {
            return;
        }
        if self.original.is_empty() {
            self.original = std::mem::take(&mut self.text);
        }
        self.text = next;
        if self.original == self.text {
            self.original.clear()
        }
        self.learning = Learning::None;
        self.pairs.clear();
        if allow_learning
            && self.kind == Page::Dictation.name()
            && !self.original.is_empty()
            && self.original.len().max(self.text.len()) <= 4096
        {
            let result = classify_correction(&self.original, &self.text);
            if result.kind == "lexical" {
                self.pairs = result
                    .candidates
                    .into_iter()
                    .map(|c| (c.before, c.after))
                    .collect();
                self.learning = Learning::Pending;
            }
        }
    }
    fn matches(&self, kind: usize, status: usize, query: &str) -> bool {
        (kind == 0 || self.kind == HISTORY_TYPES[kind])
            && (status == 0 || self.status == HISTORY_STATUS[status])
            && (query.is_empty()
                || [&self.text, &self.source, &self.original]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query)))
    }
}

#[derive(Clone, Copy)]
pub struct History {
    items: Signal<Vec<Record>>,
    learned: Signal<Vec<LearnedRule>>,
    totals: Signal<UsageTotals>,
    playing_audio: Signal<Option<Uuid>>,
    prefs: Signal<crate::application::Preferences>,
    profile: expression::Profile,
    writable: bool,
}
fn encode(entries: &[Record]) -> Result<String, String> {
    let saved: Vec<_> = entries.iter().filter(|e| !e.transient).collect();
    let data = serde_json::to_string(&saved).map_err(|e| e.to_string())?;
    // NSH 的整个应用共用 5 MiB，给词库和其他偏好留出空间。
    if data.len() > 2 * 1024 * 1024 {
        return Err("听写历史已满，请先清理部分记录".into());
    }
    Ok(data)
}
impl History {
    #[cfg(windows)]
    pub fn questions(self) -> Vec<sayit_overlay_core::answer::HistoryItem> {
        self.items.with_untracked(|items| {
            items
                .iter()
                .filter(|r| r.question_service.is_some() && !r.text.is_empty())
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
    #[cfg(windows)]
    pub fn question(self, id: &str) -> Option<Record> {
        let id = Uuid::parse_str(id).ok()?;
        self.items.with_untracked(|items| {
            items
                .iter()
                .find(|r| r.id == id && r.question_service.is_some())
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
        let loaded = if persist {
            Storage::get_item(KEY)
        } else {
            None
        };
        let (mut items, writable) = match loaded.map(|raw| serde_json::from_str(&raw)).transpose() {
            Ok(entries) => (entries.unwrap_or_default(), persist),
            Err(e) => {
                message.set(format!("无法读取听写历史，已暂停保存：{e}"));
                (Vec::new(), false)
            }
        };
        let (retention_days, learning_days) = prefs.with_untracked(|p| {
            (
                p.history_prefs.retention_days,
                p.history_prefs.learning_retention_days,
            )
        });
        let totals = if persist {
            match Storage::get_item(USAGE_KEY)
                .and_then(|raw| serde_json::from_str::<UsageTotals>(&raw).ok())
            {
                Some(saved) => saved,
                None => {
                    let seeded = UsageTotals::seed_from(&items);
                    if writable && seeded != UsageTotals::default() {
                        if let Ok(json) = serde_json::to_string(&seeded) {
                            let _ = Storage::set_item(USAGE_KEY, json);
                        }
                    }
                    seeded
                }
            }
        } else {
            UsageTotals::default()
        };
        let mut learned: Vec<LearnedRule> = if persist {
            match Storage::get_item(LEARNING_KEY)
                .and_then(|raw| serde_json::from_str::<Vec<LearnedRule>>(&raw).ok())
            {
                Some(saved) => saved,
                None => {
                    let seeded: Vec<LearnedRule> = items
                        .iter()
                        .filter(|e| {
                            matches!(e.learning, Learning::Active | Learning::Disabled)
                                && !e.pairs.is_empty()
                        })
                        .map(|e| LearnedRule {
                            id: e.id,
                            record_id: Some(e.id),
                            pairs: e.pairs.clone(),
                            active: e.learning == Learning::Active,
                            created_at: e.created_at,
                        })
                        .collect();
                    if writable && !seeded.is_empty() {
                        if let Ok(json) = serde_json::to_string(&seeded) {
                            let _ = Storage::set_item(LEARNING_KEY, json);
                        }
                    }
                    seeded
                }
            }
        } else {
            Vec::new()
        };
        if writable {
            let cutoff = cutoff_ts(retention_days);
            let before_len = items.len();
            items.retain(|r| {
                let expired = !r.transient && r.created_at > 0 && r.created_at < cutoff;
                if expired {
                    delete_history_wav(&r.audio_file);
                }
                !expired
            });
            if items.len() != before_len
                && let Ok(data) = encode(&items)
            {
                let _ = Storage::set_item(KEY, data);
            }
            let learn_cutoff = cutoff_ts(learning_days);
            let before_learn = learned.len();
            learned.retain(|r| r.created_at <= 0 || r.created_at >= learn_cutoff);
            if learned.len() != before_learn
                && let Ok(json) = serde_json::to_string(&learned)
            {
                let _ = Storage::set_item(LEARNING_KEY, json);
            }
        }
        let items = signal(items);
        let learned = signal(learned);
        let totals = signal(totals);
        Self {
            items,
            learned,
            totals,
            playing_audio: signal(None),
            prefs,
            profile: expression::Profile::new(items, learned, prefs, message),
            writable,
        }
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
            if !self.writable {
                message.set("学习记忆不可写，未修改已有规则".into());
                return false;
            }
            let res = serde_json::to_string(rules)
                .map_err(|e| e.to_string())
                .and_then(|json| Storage::set_item(LEARNING_KEY, json).map_err(|e| e.to_string()));
            if let Err(e) = res {
                message.set(format!("学习记忆保存失败：{e}"));
                return false;
            }
        }
        true
    }
    fn commit(&self, items: Vec<Record>, write: bool, message: Signal<String>) -> bool {
        if write {
            if !self.writable {
                message.set("听写历史不可写，未修改已有记录".into());
                return false;
            }
            if let Err(e) = encode(&items)
                .and_then(|data| Storage::set_item(KEY, data).map_err(|e| e.to_string()))
            {
                message.set(format!("历史保存失败：{e}"));
                return false;
            }
        }
        let days = self
            .prefs
            .with_untracked(|p| p.history_prefs.learning_retention_days);
        if !self.profile.draft.with_untracked(String::is_empty)
            && self.evidence_untracked(days)
                != self
                    .learned
                    .with_untracked(|l| expression::Evidence::collect_from(&items, l, days))
        {
            self.profile.draft.set(String::new())
        }
        self.items.set(items);
        true
    }
    pub fn record_usage(self, text: &str, spoken_ms: u64, persist: bool) {
        if text.trim().is_empty() {
            return;
        }
        let mut next = self.totals.get_untracked();
        next.add(text, spoken_ms);
        if persist && self.writable {
            if let Ok(json) = serde_json::to_string(&next) {
                let _ = Storage::set_item(USAGE_KEY, json);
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
    pub fn insert_with_retention(
        self,
        mut entry: Record,
        persist: bool,
        retention_days: u32,
        message: Signal<String>,
    ) -> Uuid {
        let id = entry.id;
        entry.transient = !persist;
        let cutoff = cutoff_ts(retention_days);
        let mut items = self.items.get_untracked();
        items.insert(0, entry);
        let items_are_transient = !persist;
        let mut count = 0;
        items.retain(|record| {
            if !record.transient && record.created_at > 0 && record.created_at < cutoff {
                delete_history_wav(&record.audio_file);
                return false;
            }
            if record.transient != items_are_transient {
                return true;
            }
            count += 1;
            let keep = count <= LIMIT;
            if !keep {
                delete_history_wav(&record.audio_file);
            }
            keep
        });
        if !self.commit(items, persist, message)
            && let Some(failed) = self.items.with_untracked(|v| v.first().cloned())
        {
            let _ = failed;
        }
        id
    }
    pub fn prune_expired(self, retention_days: u32, message: Signal<String>) {
        let cutoff = cutoff_ts(retention_days);
        let mut items = self.items.get_untracked();
        let mut write = false;
        items.retain(|record| {
            let expired = !record.transient && record.created_at > 0 && record.created_at < cutoff;
            if expired {
                delete_history_wav(&record.audio_file);
                write = true;
            }
            !expired
        });
        if write {
            self.commit(items, true, message);
        }
    }
    pub fn prune_learned(self, learning_retention_days: u32, message: Signal<String>) {
        let cutoff = cutoff_ts(learning_retention_days);
        let mut rules = self.learned.get_untracked();
        let before = rules.len();
        rules.retain(|r| r.created_at <= 0 || r.created_at >= cutoff);
        if rules.len() != before && self.save_learned(&rules, self.writable, message) {
            self.learned.set(rules);
        }
    }
    pub(crate) fn apply_observed_edit(
        self,
        record_id: Uuid,
        final_text: String,
        allow_learning: bool,
        message: Signal<String>,
    ) {
        let mut items = self.items.get_untracked();
        let Some(idx) = items.iter().position(|e| e.id == record_id) else {
            return;
        };
        items[idx].edit_with_learning(final_text, allow_learning);
        let save = !items[idx].transient;
        let candidate_pairs = items[idx].pairs.clone();
        let created_at = items[idx].created_at;
        let repeated = allow_learning
            && !candidate_pairs.is_empty()
            && items.iter().enumerate().any(|(i, other)| {
                i != idx
                    && candidate_pairs
                        .iter()
                        .all(|pair| other.pairs.contains(pair))
            });
        if repeated {
            items[idx].learning = Learning::Active;
        }
        if !self.commit(items, save, message) {
            return;
        }
        if repeated {
            self.upsert_learned_rule(record_id, candidate_pairs, true, created_at, save, message);
        }
    }
    fn upsert_learned_rule(
        self,
        record_id: Uuid,
        pairs: Vec<(String, String)>,
        active: bool,
        created_at: i64,
        write: bool,
        message: Signal<String>,
    ) -> bool {
        if pairs.is_empty() {
            return true;
        }
        let mut rules = self.learned.get_untracked();
        if let Some(existing) = rules
            .iter_mut()
            .find(|r| r.record_id == Some(record_id) || r.id == record_id)
        {
            existing.pairs = pairs;
            existing.active = active;
        } else {
            rules.insert(
                0,
                LearnedRule {
                    id: record_id,
                    record_id: Some(record_id),
                    pairs,
                    active,
                    created_at,
                },
            );
        }
        if self.save_learned(&rules, write, message) {
            self.learned.set(rules);
            true
        } else {
            false
        }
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
        let cutoff = cutoff_ts(retention_days);
        self.learned.with_untracked(|learned| {
            self.items.with_untracked(|items| {
                let mut seen = std::collections::HashSet::new();
                let mut seen_records = std::collections::HashSet::new();
                let mut out = Vec::new();
                for r in learned
                    .iter()
                    .filter(|r| r.active && (r.created_at <= 0 || r.created_at >= cutoff))
                {
                    if let Some(rid) = r.record_id {
                        seen_records.insert(rid);
                    }
                    for pair in &r.pairs {
                        if seen.insert(pair.0.clone()) {
                            out.push(pair.clone());
                        }
                    }
                }
                for e in items.iter().filter(|e| {
                    !seen_records.contains(&e.id)
                        && e.learning == Learning::Active
                        && (e.created_at <= 0 || e.created_at >= cutoff)
                }) {
                    for pair in &e.pairs {
                        if seen.insert(pair.0.clone()) {
                            out.push(pair.clone());
                        }
                    }
                }
                out
            })
        })
    }
    pub fn clear_usage_stats(self, message: Signal<String>) -> bool {
        if !self.writable {
            message.set("使用统计不可写，未清空统计".into());
            return false;
        }
        let zero = UsageTotals::default();
        if let Err(e) = serde_json::to_string(&zero)
            .map_err(|e| e.to_string())
            .and_then(|json| Storage::set_item(USAGE_KEY, json).map_err(|e| e.to_string()))
        {
            message.set(format!("清空使用统计失败：{e}"));
            return false;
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
        if !self.save_learned(&[], self.writable, message) {
            return false;
        }
        let mut items = self.items.get_untracked();
        let mut write = false;
        for entry in &mut items {
            if entry.learning != Learning::None || !entry.pairs.is_empty() {
                entry.learning = Learning::None;
                entry.pairs.clear();
                write |= !entry.transient;
            }
        }
        if !self.commit(items, write, message) {
            return false;
        }
        self.learned.set(Vec::new());
        self.profile.draft.set(String::new());
        true
    }
    fn update(self, id: Uuid, message: Signal<String>, f: impl FnOnce(&mut Record)) -> bool {
        let mut items = self.items.get_untracked();
        if let Some(entry) = items.iter_mut().find(|e| e.id == id) {
            f(entry);
            let save = !entry.transient;
            return self.commit(items, save, message);
        }
        false
    }
    fn remove_one(self, id: Uuid, message: Signal<String>) -> bool {
        stop_history_playback();
        let mut items = self.items.get_untracked();
        let mut write = false;
        let mut audio_to_remove = String::new();
        items.retain(|entry| {
            let hit = id == entry.id;
            if hit {
                write |= !entry.transient;
                audio_to_remove.clone_from(&entry.audio_file);
            }
            !hit
        });
        let mut rules = self.learned.get_untracked();
        let before_rules = rules.len();
        rules.retain(|r| r.record_id != Some(id) && r.id != id);
        if rules.len() != before_rules && !self.save_learned(&rules, write, message) {
            return false;
        }
        if !self.commit(items, write, message) {
            return false;
        }
        if rules.len() != before_rules {
            self.learned.set(rules);
        }
        delete_history_wav(&audio_to_remove);
        true
    }
    pub fn clear_all_history(self, message: Signal<String>) -> bool {
        stop_history_playback();
        let items = self.items.get_untracked();
        let write = items.iter().any(|e| !e.transient) || self.writable;
        if !self.save_learned(&[], write, message) {
            return false;
        }
        if !self.commit(Vec::new(), write, message) {
            return false;
        }
        self.learned.set(Vec::new());
        self.profile.draft.set(String::new());
        clear_all_history_wavs();
        true
    }
    pub fn reset_all(self) {
        stop_history_playback();
        Storage::remove_item(KEY);
        Storage::remove_item(USAGE_KEY);
        Storage::remove_item(LEARNING_KEY);
        clear_all_history_wavs();
        self.profile.draft.set(String::new());
        self.learned.set(Vec::new());
        self.totals.set(UsageTotals::default());
        self.items.set(Vec::new());
    }
}

fn deletion(s: Studio, id: Uuid) -> View {
    let confirming = signal(false);
    view()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(dynamic(move || {
            if confirming.get() {
                view()
                    .flex_row()
                    .gap(px(4.))
                    .flex_wrap()
                    .child(line(
                        "将删除本条记录及对应规则，无法撤销。",
                        12.,
                        RED,
                    ))
                    .child(button("取消", false, move || confirming.set(false)))
                    .child(
                        action("确认删除", move || {
                            confirming.set(false);
                            let _ = s.history.remove_one(id, s.message);
                        })
                        .child(line("确认删除", 12., RED)),
                    )
            } else {
                tool(
                    "删除",
                    "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7",
                    move || confirming.set(true),
                )
            }
        }))
}

pub const SETTINGS_DIALOG: (Page, usize) = (Page::Settings, 14);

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
        .child(dynamic(move || {
            if confirming.get() {
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(line(warning_text, 12., RED))
                    .child(secondary("取消", move || confirming.set(false)))
                    .child(
                        action(confirm_label, move || {
                            confirming.set(false);
                            on_confirm();
                        })
                        .h(px(28.))
                        .px(px(12.))
                        .rounded(px(6.))
                        .bg(rgb(RED))
                        .child(line(confirm_label, 12.5, 0xffffff)),
                    )
            } else {
                action(button_label, move || confirming.set(true))
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgba((RED << 8) | 0x45))
                    .bg(rgba((RED << 8) | 0x14))
                    .hover(|v| v.bg(rgba((RED << 8) | 0x24)))
                    .child(line(button_label, 12.5, RED).font_weight(FontWeight::MEDIUM))
            }
        }))
}

pub fn settings(s: Studio, pro: bool) -> View {
    let t = theme();
    let excluded_draft = signal(
        s.prefs
            .with_untracked(|p| p.history_prefs.excluded_apps.join("\n")),
    );
    let cloud_confirm = signal(false);
    let writable = s.history.writable || s.preview;
    let enabled = move || s.prefs.with(|p| p.history && p.save_history);
    let commit_excluded = move || {
        let apps: Vec<String> = excluded_draft
            .get_untracked()
            .lines()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect();
        s.prefs.update(|p| {
            p.history_prefs.excluded_apps = apps;
            p.history_prefs.normalize();
        });
    };

    view()
        .child(group("本地历史"))
        .when(pro, |v| {
            v.child(
                line(
                    "历史记录只保存在本机，不会记录密码输入框中的内容；可按需开启录音保存以在历史页回放诊断。",
                    12.,
                    t.subtle,
                )
                .pb(px(6.)),
            )
        })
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
                .disabled(move || !writable),
            )
            .tooltip(line(
                "关闭后新任务不再写入，已有记录不会自动删除。",
                12.,
                t.fg,
            )),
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
                .disabled(move || !writable || !enabled()),
            )
            .tooltip(line(
                "开启后同时保存单次语音输入的 WAV 录音文件（实时模式最长 5 分钟），可在历史页直接回放以诊断收音；删除记录或到期时自动清理。",
                12.,
                t.fg,
            )),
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
                .disabled(move || !writable || !enabled()),
            )
            .tooltip(line(
                "同时保存每次智能处理发给模型的完整内容（含屏幕识别出的文字）和模型原始输出，用于以后训练本地模型。屏幕文字较多时，每条记录会明显变大。",
                12.,
                t.fg,
            )),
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
            .tooltip(line("范围 1～3650 天，过期记录会自动清理。", 12., t.fg)),
        )
        .child(
            view()
                .py(px(10.))
                .gap(px(8.))
                .border_b_1()
                .border_color(rgb(t.line))
                .child(
                    line("排除应用", 13., t.fg)
                        .tooltip(line("每行一个进程名或应用名，不区分大小写。", 12., t.fg)),
                )
                .child(
                    editor(
                        "历史排除应用",
                        "例如：1Password.exe",
                        76.,
                        move || excluded_draft.get(),
                        move |v| excluded_draft.set(v.to_owned()),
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
                .disabled(move || !writable || !enabled()),
            )
            .tooltip(line(
                "仅限本次语音输入对应输入框，最长观察 120 秒；不会常驻采集键盘或其他文本。",
                12.,
                t.fg,
            )),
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
                    !writable || !enabled() || !s.prefs.with(|p| p.history_prefs.observe_edits)
                }),
            )
            .tooltip(line(
                "同一处纠正重复两次或经你确认后，才会用于以后的自动纠错。",
                12.,
                t.fg,
            )),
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
                    !writable
                        || !enabled()
                        || !s.prefs.with(|p| p.history_prefs.correction_learning)
                }),
            )
            .tooltip(line(
                "开启后，会向云端模型提供最多三条已去除敏感信息的纠错片段，帮助它理解你的习惯。默认关闭。",
                12.,
                t.fg,
            )),
        )
        .child(when(
            move || cloud_confirm.get(),
            move || {
                view()
                    .py(px(8.))
                    .px(px(12.))
                    .my(px(4.))
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(rgb(t.surface))
                    .child(line(
                        "开启后，云端智能处理会接收最多三条与当前文本直接相关、已脱敏的局部纠错，以及一条已确认的表达偏好。是否继续？",
                        12.,
                        t.muted,
                    ))
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.))
                            .child(secondary("取消", move || cloud_confirm.set(false)))
                            .child(button("开启", true, move || {
                                s.prefs.update(|p| p.history_prefs.cloud_learning = true);
                                cloud_confirm.set(false);
                            })),
                    )
            },
        ))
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
            .tooltip(line(
                "已学会的纠错习惯单独保存，可保留 1～3650 天。",
                12.,
                t.fg,
            )),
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
                                s.cancel_draft_observer();
                                if s.history.clear_all_history(s.message) {
                                    if s.can_save {
                                        s.prefs.update(|p| p.expression.clear());
                                    }
                                    s.message.set("历史已清空".into());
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
            .tooltip(line(
                "统计只包含次数、字数和时长；清空历史不会清除这些统计。",
                12.,
                t.fg,
            )),
        )
        .child(
            row(
                "学习记忆",
                danger_confirm_action(
                    "清空学习记忆",
                    "将清空全部个性化学习记忆，历史正文会保留。此操作不可撤销。",
                    "清空记忆",
                    move || {
                        if !s.can_save && !s.preview {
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
            .tooltip(line("清除纠错规则和表达偏好，但保留历史正文。", 12., t.fg)),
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
fn learning(s: Studio) -> View {
    let t = theme();
    view().gap(px(8.)).child(dynamic(move || {
        let retention_days = s.prefs.with(|p| p.history_prefs.learning_retention_days);
        let cutoff = cutoff_ts(retention_days);
        let (summary, rules) = s.history.items.with(|items| {
            s.history.learned.with(|learned| {
                let pending = items
                    .iter()
                    .filter(|e| e.learning == Learning::Pending)
                    .count();
                let evidence =
                    expression::Evidence::collect_from(items, learned, retention_days);
                let (samples, entries) = (evidence.samples, evidence.entries);
                let mut seen = std::collections::HashSet::new();
                let mut seen_ids = std::collections::HashSet::new();
                let mut rules = Vec::new();
                let mut active_count = 0usize;
                for r in learned
                    .iter()
                    .filter(|r| r.created_at <= 0 || r.created_at >= cutoff)
                {
                    if let Some(rid) = r.record_id {
                        seen_ids.insert(rid);
                    }
                    seen_ids.insert(r.id);
                    let mut contributes = false;
                    let label = r
                        .pairs
                        .iter()
                        .map(|(before, after)| {
                            if r.active {
                                if seen.insert(before.clone()) {
                                    contributes = true;
                                    format!("{before} → {after}")
                                } else {
                                    format!("{before} → {after}（以较新记录为准）")
                                }
                            } else {
                                format!("{before} → {after}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("、");
                    if r.active && contributes {
                        active_count += r.pairs.len();
                    }
                    rules.push((r.id, r.active, label));
                }
                for e in items.iter().filter(|e| {
                    !seen_ids.contains(&e.id)
                        && matches!(e.learning, Learning::Active | Learning::Disabled)
                        && (e.created_at <= 0 || e.created_at >= cutoff)
                }) {
                    let is_active = e.learning == Learning::Active;
                    let label = e
                        .pairs
                        .iter()
                        .map(|(before, after)| {
                            if is_active {
                                if seen.insert(before.clone()) {
                                    active_count += 1;
                                    format!("{before} → {after}")
                                } else {
                                    format!("{before} → {after}（以较新记录为准）")
                                }
                            } else {
                                format!("{before} → {after}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("、");
                    rules.push((e.id, is_active, label));
                }
                (
                    format!("{active_count} 条生效规则   ·   {pending} 条待处理   ·   {samples} 条有效证据 / {entries} 次语音输入"),
                    rules,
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
                    .tooltip(line(
                        "在历史里修正听写文字，确认后用于本机听写。删除记录会一并移除对应规则。",
                        12.,
                        t.fg,
                    )),
            )
            .child(expression::panel(s))
            .children(rules.into_iter().map(move |(id, active, pairs)| {
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(raw_line(pairs, 13., t.fg).min_w(px(0.)).flex_1())
                    .child(button(
                        if active { "停用" } else { "启用" },
                        false,
                        move || {
                            let next_active = !active;
                            let mut rules = s.history.learned.get_untracked();
                            let mut updated = false;
                            if let Some(r) = rules
                                .iter_mut()
                                .find(|r| r.id == id || r.record_id == Some(id))
                            {
                                r.active = next_active;
                                updated = true;
                            }
                            if updated {
                                if s.history.save_learned(&rules, s.history.writable, s.message) {
                                    s.history.learned.set(rules);
                                } else {
                                    return;
                                }
                            }
                            let _ = s.history.update(id, s.message, |entry| {
                                entry.learning = if next_active {
                                    Learning::Active
                                } else {
                                    Learning::Disabled
                                };
                            });
                        },
                    ))
                    .child(button("移除规则", false, move || {
                        let mut rules = s.history.learned.get_untracked();
                        let before = rules.len();
                        rules.retain(|r| r.id != id && r.record_id != Some(id));
                        if rules.len() != before {
                            if s.history.save_learned(&rules, s.history.writable, s.message) {
                                s.history.learned.set(rules);
                            } else {
                                return;
                            }
                        }
                        let _ = s.history.update(id, s.message, |e| {
                            e.learning = Learning::Pending;
                        });
                    }))
            }))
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
    let current = record.text.clone();
    let timestamp = Local
        .timestamp_opt(record.created_at, 0)
        .single()
        .map(|v| v.format("%Y/%m/%d %H:%M").to_string())
        .unwrap_or_default();
    let kind = record.kind;
    let question = kind == crate::engine::Task::Ask.usage();
    let status = record.status;
    let original = record.original;
    let source = record.source;
    let audio_file = record.audio_file;
    let smart_input = record.smart_input;
    let smart_output = record.smart_output;
    let pairs_for_confirm = record.pairs.clone();
    let created_at = record.created_at;
    let transient = record.transient;
    let pending = record.learning == Learning::Pending;
    let description = pair_text(&record.pairs);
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
                .child(raw_line(
                    format!(
                        "{}   ·   {}",
                        crate::i18n::t(&kind),
                        crate::i18n::t(&status)
                    ),
                    12.,
                    t.subtle,
                ))
                .child(line(timestamp, 12., t.subtle)),
        )
        .child(dynamic(move || {
            if editing.get() == Some(id) {
                let old = current.clone();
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
                                    let mut remove_rule = false;
                                    if s.history.update(id, s.message, |e| {
                                        e.edit_with_learning(
                                            value.get_untracked(),
                                            allow_learning,
                                        );
                                        remove_rule = e.learning != Learning::Active;
                                    }) {
                                        if remove_rule {
                                            let mut rules = s.history.learned.get_untracked();
                                            let before = rules.len();
                                            rules.retain(|r| {
                                                r.id != id && r.record_id != Some(id)
                                            });
                                            if rules.len() != before
                                                && s.history.save_learned(
                                                    &rules,
                                                    !transient,
                                                    s.message,
                                                )
                                            {
                                                s.history.learned.set(rules);
                                            }
                                        }
                                        editing.set(None)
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
            let copy = current.clone();
            let send = current.clone();
            let edit = current.clone();
            let mut body = view().gap(px(6.)).child(line(
                if current.is_empty() {
                    "未获得识别文字".into()
                } else {
                    current.clone()
                },
                13.,
                t.fg,
            ));
            if !original.is_empty() {
                body = body.child(disclosure(s, "系统输出", original.clone()));
            }
            if !source.is_empty() && source != current && source != original {
                body = body.child(disclosure(
                    s,
                    if question { "提问" } else { "识别原文" },
                    source.clone(),
                ));
            }
            if !smart_input.is_empty() {
                body = body.child(disclosure(s, "智能处理输入", smart_input.clone()));
            }
            if !smart_output.is_empty() && smart_output != current {
                body = body.child(disclosure(s, "模型原始输出", smart_output.clone()));
            }
            if pending {
                let confirm_pairs = pairs_for_confirm.clone();
                body = body.child(line(description.clone(), 13., t.subtle)).child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            button("确认学习", true, move || {
                                if s.history.upsert_learned_rule(
                                    id,
                                    confirm_pairs.clone(),
                                    true,
                                    created_at,
                                    !transient,
                                    s.message,
                                ) {
                                    s.history
                                        .update(id, s.message, |e| e.learning = Learning::Active);
                                }
                            })
                            .tooltip(line(
                                "在以后的本机听写中应用上面的替换。",
                                12.,
                                t.fg,
                            )),
                        )
                        .child(button("仅保留记录", false, move || {
                            s.history
                                .update(id, s.message, |e| e.learning = Learning::None);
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
                    .when(!current.is_empty(), |v| {
                        v.child(copy_button(move || copy.clone(), s.message))
                            .child(
                                tool("编辑", crate::panels::EDIT, move || {
                                    value.set(edit.clone());
                                    editing.set(Some(id))
                                })
                                .disabled(move || editing.get().is_some()),
                            )
                            .child(button("交给助手", false, move || {
                                s.assistant_input(send.clone());
                            }))
                    })
                    .when(!audio_file.is_empty(), |v| {
                        let wav = audio_file.clone();
                        let playing = s.history.playing_audio;
                        v.child(dynamic(move || {
                            let is_playing = playing.get() == Some(id);
                            let wav_name = wav.clone();
                            button(
                                if is_playing { "停止回放" } else { "播放录音" },
                                false,
                                move || {
                                    if is_playing {
                                        stop_history_playback();
                                        playing.set(None);
                                    } else {
                                        play_history_wav(&wav_name, playing, id, s.message);
                                    }
                                },
                            )
                        }))
                    })
                    .child(deletion(s, id)),
            )
        }))
}

pub fn page(s: Studio) -> View {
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
            text(move || {
                s.history
                    .totals
                    .with(|totals| crate::i18n::t(&totals.format_line()).into_owned())
            })
            .font_family(FONT)
            .text_size(px(12.))
            .text_color(rgb(t.subtle))
            .tooltip(line(
                "只统计次数、字数和时长，不保存正文或音频。节省时间按每分钟输入 40 个汉字或 40 个英文单词估算。",
                12.,
                t.fg,
            )),
        )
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
}
