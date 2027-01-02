use crate::application::{Cue, Export, Layout, Page, Preferences, Recognition};
use crate::engine::{Event as Update, Job, Source, Task};
use nsh_core::prelude::*;
use std::sync::{Arc, atomic::Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Activity {
    Preparing,
    Mic,
    Saving,
    File,
    Processing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Alignment {
    Manual,
    File,
    Model,
}

#[derive(Clone)]
struct StagedFileAsr {
    cues: Vec<Cue>,
    words: Vec<Vec<Cue>>,
    raw_file_finals: Vec<(Cue, Vec<Cue>)>,
    peaks: Vec<f32>,
    duration: u64,
    file: Option<std::path::PathBuf>,
    has_alignment_timestamps: bool,
    asr_key: String,
    plain_text: String,
}

fn builtin_file_limit_model(prefs: &Preferences) -> Option<String> {
    prefs
        .online_asr(Recognition::File)
        .ok()
        .flatten()
        .filter(|c| c.extension.is_none())
        .map(|c| c.model)
}

fn file_asr_cache_key(prefs: &Preferences) -> String {
    match prefs.online_asr(Recognition::File) {
        Ok(Some(c)) => format!("online:{}:{}", c.id, c.model),
        Ok(None) => {
            if let Some(extra_id) = prefs.selection.extra_local_asr.get(&Recognition::File) {
                format!("extra:{extra_id}")
            } else {
                format!("local:{}", prefs.speech_model(Recognition::File).key())
            }
        }
        Err(_) => format!(
            "invalid:{:?}:{}",
            prefs.execution,
            prefs
                .selection
                .online_asr
                .get(&Recognition::File)
                .map(String::as_str)
                .unwrap_or("")
        ),
    }
}

pub(crate) fn page_interaction_locked(
    page: Page,
    busy: Option<(Page, Activity)>,
    file_busy: Option<Page>,
) -> bool {
    match page {
        Page::Models => busy.is_some(),
        Page::Transcript => file_busy == Some(Page::Transcript),
        Page::Captions => {
            busy.is_some_and(|(p, _)| p == Page::Captions) || file_busy == Some(Page::Captions)
        }
        _ => busy.is_some(),
    }
}

#[derive(Clone, PartialEq)]
pub struct CueEdit {
    pub index: usize,
    pub insert: bool,
    pub start: String,
    pub end: String,
    pub text: String,
}

#[derive(Clone, PartialEq)]
struct Draft {
    edit: Option<CueEdit>,
    text: String,
    original: String,
    track: Vec<Cue>,
    recording: Recording,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub struct OptimizeDiff {
    pub changed_cues: usize,
    pub timeline_refined: usize,
    pub pacing_adjusted: usize,
    pub translated: bool,
    /// 优化前各条字幕的 `(start, end, text)`，按时间重叠而非数组下标对应原文。
    pub orig_cues: Vec<(u64, u64, String)>,
}

impl OptimizeDiff {
    pub fn original_for(&self, start: u64, end: u64) -> Option<String> {
        let cur_dur = end.saturating_sub(start).max(1);
        let mut matched: Vec<&str> = Vec::new();
        let mut best_fallback: Option<(u64, &str)> = None;
        for (os, oe, text) in &self.orig_cues {
            let overlap = end.min(*oe).saturating_sub(start.max(*os));
            if overlap == 0 {
                continue;
            }
            let orig_dur = oe.saturating_sub(*os).max(1);
            if overlap * 4 >= orig_dur || overlap * 4 >= cur_dur {
                matched.push(text.as_str());
            } else if best_fallback.is_none_or(|(best, _)| overlap > best) {
                best_fallback = Some((overlap, text.as_str()));
            }
        }
        if !matched.is_empty() {
            Some(matched.join(" "))
        } else {
            best_fallback.map(|(_, text)| text.to_owned())
        }
    }
}

#[derive(Clone, PartialEq, Default)]
pub struct Recording {
    words: Vec<Vec<Cue>>,
    // 两个结果各保留一份可编辑的时间轴与对齐元信息，换稿和撤销时与录音一并切换。
    pub alignment: Option<(
        usize,
        Vec<Cue>,
        Vec<crate::application::AlignMeta>,
        Vec<crate::application::AlignMeta>,
        i64,
    )>,
    pub subtitle_file: Option<std::path::PathBuf>,
    pub offset_ms: i64,
    pub file: Option<std::path::PathBuf>,
    pub peaks: Vec<f32>,
    pub duration: u64,
    pub stars: std::collections::BTreeSet<u64>,
    pub speaker_names: std::collections::BTreeMap<String, String>,
    pub summary: String,
    /// 文件转写/字幕生成的原始未排版句段与词级时间戳，供即时重排和重复 AI 优化复用。
    pub raw_file_finals: Vec<(Cue, Vec<Cue>)>,
    /// 字幕导出附加后缀（如 `_aligned` / `_optimized`）。
    pub export_suffix: Option<&'static str>,
    /// 用户执行过文稿对齐或手动修改字幕后置位，防止后续 AI 优化或重排用原始 `raw_file_finals` 覆盖用户文稿。
    pub custom_script: bool,
    /// 记录产出本稿件时所用识别模型是否提供词级时间戳，供转写导出菜单按文档自身能力决定是否显示 SRT/VTT/LRC。
    pub has_alignment_timestamps: bool,
    /// 最近一次 AI 字幕优化的改动摘要与原文快照，供工作台展开前后对比。
    pub optimize_diff: Option<OptimizeDiff>,
    /// 最近一次双语翻译的上下行排版方向，供再次翻译时准确提取原文。
    pub bilingual_layout: Option<crate::engine::BilingualLayout>,
}

// 撤销只保存变化区间，长录音的波形和未修改字幕不随每次按键复制；整轨 AI 优化压入快照条目以支持连续 Ctrl+Z。
struct Revision {
    range: std::ops::Range<usize>,
    cues: Vec<Cue>,
    words: Vec<Vec<Cue>>,
    align_meta: Vec<crate::application::AlignMeta>,
    offset: i64,
}
enum HistoryEntry {
    Delta(Revision),
    Snapshot(Draft),
}
#[derive(Default)]
struct Revisions {
    undo: std::collections::VecDeque<HistoryEntry>,
    redo: Vec<HistoryEntry>,
}
#[derive(Clone, Copy)]
pub struct Document {
    pub edit: Signal<Option<CueEdit>>,
    pub text: Signal<String>,
    pub original: Signal<String>,
    pub(crate) track: Signal<Vec<Cue>>,
    pub(crate) revision: Signal<u64>,
    pub recording: Signal<Recording>,
    previous: Signal<Option<Draft>>,
    changes: Stored<Revisions>,
}

impl Document {
    pub fn insert_below(self, index: usize, message: Signal<String>) {
        if !self.commit_cue(crate::application::Change::Save, message) {
            return;
        }
        let draft = self.track.with_untracked(|track| {
            let start = track.get(index)?.end;
            let end = track
                .get(index + 1)
                .map_or(start + 2000, |next| next.start.min(start + 2000))
                .min(359_999_999);
            (end > start).then(|| CueEdit {
                index,
                insert: true,
                start: start.to_string(),
                end: end.to_string(),
                text: String::new(),
            })
        });
        if let Some(draft) = draft {
            self.edit.set(Some(draft))
        } else {
            message.set("下方没有空隙，请先缩短这条字幕。".into())
        }
    }

    fn new() -> Self {
        Self {
            edit: signal(None),
            text: signal(String::new()),
            original: signal(String::new()),
            track: signal(Vec::new()),
            revision: signal(0),
            recording: signal(Recording::default()),
            previous: signal(None),
            changes: stored(Revisions::default()),
        }
    }

    // 只在任务真正产出第一段时接管编辑器。字幕时间轴必须跟着稿件一起切换。
    fn snapshot(self) -> Draft {
        Draft {
            edit: self.edit.get_untracked(),
            text: self.text.get_untracked(),
            original: self.original.get_untracked(),
            track: self.track.get_untracked(),
            recording: self.recording.get_untracked(),
        }
    }

    pub fn commit_cue(self, change: crate::application::Change, message: Signal<String>) -> bool {
        let Some(edit) = self.edit.get_untracked() else {
            return true;
        };
        let result = crate::application::edited_track(
            &self.track.get_untracked(),
            &self.text.get_untracked(),
        )
        .and_then(|mut cues| {
            if edit.index >= cues.len() {
                return Err("当前字幕已更改，请重新选择".into());
            }
            // 插入行只在提交时进入轨道，取消与校验失败不会留下空白字幕或撤销记录。
            let index = edit.index + usize::from(edit.insert);
            if edit.insert {
                cues.insert(
                    index,
                    Cue {
                        start: 0,
                        end: 0,
                        text: String::new(),
                        speaker: None,
                    },
                );
            }
            if edit.insert && change == crate::application::Change::Save {
                crate::application::insert_cue(cues, index, &edit.start, &edit.end, &edit.text)
            } else {
                crate::application::change_cue(cues, index, &edit.start, &edit.end, &edit.text, change)
            }
        });
        match result {
            Ok(cues) => {
                self.edit.set(None);
                self.revise(cues);
                true
            }
            Err(e) => {
                message.set(e);
                false
            }
        }
    }
    pub fn track(self) -> Vec<Cue> {
        self.track.get()
    }
    pub fn revise(self, track: Vec<Cue>) {
        self.revise_at(track, 0)
    }
    fn revise_at(self, track: Vec<Cue>, delta: i64) {
        let before = self.track.get_untracked();
        let start = before
            .iter()
            .zip(&track)
            .take_while(|(a, b)| a == b)
            .count();
        if start == before.len() && start == track.len() {
            return;
        }
        let same = before[start..]
            .iter()
            .rev()
            .zip(track[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let range = start..before.len() - same;
        let cues = track[start..track.len() - same].to_vec();
        let (words, offset) = self.recording.with_untracked(|r| {
            let mut words = Vec::new();
            if !r.words.is_empty() {
                for c in &cues {
                    let mut tokens = before
                        .binary_search_by_key(&c.start.saturating_add_signed(-delta), |v| v.start)
                        .ok()
                        .filter(|&i| {
                            before[i].text == c.text
                                && before[i].end.saturating_add_signed(delta) == c.end
                        })
                        .and_then(|i| r.words.get(i).cloned())
                        .unwrap_or_default();
                    for token in &mut tokens {
                        token.start = token.start.saturating_add_signed(delta);
                        token.end = token.end.saturating_add_signed(delta);
                    }
                    words.push(tokens)
                }
            }
            (words, r.offset_ms + delta)
        });
        let align_meta = self.recording.with_untracked(|r| {
            if let Some((_, _, cur_meta, _, _)) = &r.alignment
                && !cur_meta.is_empty()
            {
                let mut next_meta = Vec::with_capacity(cues.len());
                for (i, cue) in cues.iter().enumerate() {
                    let old_idx = range.start + i;
                    let preserved = before
                        .get(old_idx)
                        .zip(cur_meta.get(old_idx))
                        .filter(|(prev, _)| prev.text == cue.text)
                        .map(|(_, m)| *m)
                        .unwrap_or(crate::application::AlignMeta {
                            match_ratio: 1.0,
                            interpolated: false,
                            asr_replaced: false,
                        });
                    next_meta.push(preserved);
                }
                next_meta
            } else {
                Vec::new()
            }
        });
        let undo = self.apply_revision(Revision {
            range,
            cues,
            words,
            align_meta,
            offset,
        });
        self.changes.with(|h| {
            h.redo.clear();
            h.undo.push_back(HistoryEntry::Delta(undo));
            if h.undo.len() > 100 {
                h.undo.pop_front();
            }
        });
    }
    fn apply_entry(self, entry: HistoryEntry) -> HistoryEntry {
        match entry {
            HistoryEntry::Delta(change) => HistoryEntry::Delta(self.apply_revision(change)),
            HistoryEntry::Snapshot(draft) => {
                let current = self.snapshot();
                self.edit.set(draft.edit);
                self.text.set(draft.text);
                self.original.set(draft.original);
                self.track.set(draft.track);
                self.revision.update(|n| *n = n.wrapping_add(1));
                self.recording.set(draft.recording);
                HistoryEntry::Snapshot(current)
            }
        }
    }
    fn commit_track_snapshot(
        self,
        track: Vec<Cue>,
        update_recording: impl FnOnce(&mut Recording),
    ) {
        let before = self.snapshot();
        let text = Self::track_text(&track);
        self.edit.set(None);
        self.track.set(track);
        self.original.set(text.clone());
        self.text.set(text);
        self.revision.update(|n| *n = n.wrapping_add(1));
        self.recording.update(update_recording);
        self.changes.with(|h| {
            h.redo.clear();
            h.undo.push_back(HistoryEntry::Snapshot(before));
            if h.undo.len() > 100 {
                h.undo.pop_front();
            }
        });
    }
    pub fn has_manual_edits(self) -> bool {
        self.track.with_untracked(|_| {
            self.changes.with(|h| {
                h.undo
                    .iter()
                    .rev()
                    .take_while(|e| matches!(e, HistoryEntry::Delta(_)))
                    .next()
                    .is_some()
            })
        })
    }
    fn apply_revision(self, change: Revision) -> Revision {
        let Revision {
            range,
            cues,
            words,
            align_meta,
            offset,
        } = change;
        let mut inverse = Revision {
            range: range.start..range.start + cues.len(),
            cues: vec![],
            words: vec![],
            align_meta: vec![],
            offset: 0,
        };
        self.track
            .update(|v| inverse.cues = v.splice(range.clone(), cues).collect());
        self.revision.update(|n| *n = n.wrapping_add(1));
        self.recording.update(|r| {
            if !r.words.is_empty() || !words.is_empty() {
                let safe_end = range.end.min(r.words.len());
                let safe_start = range.start.min(safe_end);
                inverse.words = r.words.splice(safe_start..safe_end, words).collect()
            }
            if let Some((_, _, cur_meta, _, _)) = &mut r.alignment
                && (!cur_meta.is_empty() || !align_meta.is_empty())
            {
                let safe_end = range.end.min(cur_meta.len());
                let safe_start = range.start.min(safe_end);
                inverse.align_meta = cur_meta.splice(safe_start..safe_end, align_meta).collect();
            }
            inverse.offset = std::mem::replace(&mut r.offset_ms, offset);
        });
        let text = self.track.with_untracked(|v| Self::track_text(v));
        self.text.set(text.clone());
        self.original.set(text);
        inverse
    }
    pub fn can_revert(self, redo: bool) -> bool {
        self.revision.with(|_| {
            self.track.with(|_| {
                self.changes.with(|h| {
                    if redo {
                        !h.redo.is_empty()
                    } else {
                        !h.undo.is_empty()
                    }
                })
            })
        })
    }
    pub fn revert(self, redo: bool) {
        let next = self.changes.with(|h| {
            if redo {
                h.redo.pop()
            } else {
                h.undo.pop_back()
            }
        });
        if let Some(entry) = next {
            let inverse = self.apply_entry(entry);
            self.changes.with(|h| {
                if redo {
                    h.undo.push_back(inverse)
                } else {
                    h.redo.push(inverse)
                }
            });
        }
    }
    fn edit_track(self, track: Vec<Cue>) {
        let recording = self.recording.get_untracked();
        self.replace_track(track);
        self.recording.set(recording);
    }
    pub fn replace_track(self, track: Vec<Cue>) {
        self.replace(Self::track_text(&track));
        self.track.set(track);
    }
    fn track_text(track: &[Cue]) -> String {
        track
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn replace(self, text: String) {
        self.changes.replace(Revisions::default());
        let old = self.snapshot();
        if !old.text.is_empty() || !old.original.is_empty() {
            self.previous.set(Some(old))
        }
        self.edit.set(None);
        self.recording.set(Recording::default());
        self.track.set(Vec::new());
        self.revision.update(|n| *n = n.wrapping_add(1));
        self.original.set(text.clone());
        self.text.set(text);
    }
    pub fn select_alignment(self, index: usize, message: Signal<String>) {
        if !self.commit_cue(crate::application::Change::Save, message) {
            return;
        }
        let Some((current, next, cur_meta, next_meta, offset)) =
            self.recording.with_untracked(|r| r.alignment.clone())
        else {
            return;
        };
        if current == index {
            return;
        }
        match crate::application::edited_track(
            &self.track.get_untracked(),
            &self.text.get_untracked(),
        ) {
            Ok(old) => {
                self.changes.replace(Revisions::default());
                let text = Self::track_text(&next);
                self.original.set(text.clone());
                self.text.set(text);
                self.track.set(next);
                self.revision.update(|n| *n = n.wrapping_add(1));
                self.recording.update(|r| {
                    r.alignment = Some((index, old, next_meta, cur_meta, r.offset_ms));
                    r.offset_ms = offset;
                })
            }
            Err(e) => message.set(e),
        }
    }
    pub fn has_previous(self) -> bool {
        self.previous.with(Option::is_some)
    }
    pub fn swap(self) {
        if let Some(draft) = self.previous.get_untracked() {
            self.changes.replace(Revisions::default());
            self.previous.set(Some(self.snapshot()));
            self.edit.set(draft.edit);
            self.text.set(draft.text);
            self.original.set(draft.original);
            self.track.set(draft.track);
            self.revision.update(|n| *n = n.wrapping_add(1));
            self.recording.set(draft.recording);
        }
    }
}

// NSH 销毁工作区时可能先释放信号。任务终止句柄由其所有者直接释放。
#[derive(Default)]
struct ActiveTask {
    stop: Arc<crate::engine::Stop>,
    cancel: Arc<crate::cancellation::CancellationFlag>,
    preempted: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for ActiveTask {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.stop.request();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Err,
}

#[derive(Clone, Copy)]
pub struct Studio {
    pub page: Signal<Page>,
    pub layout: Signal<Layout>,
    pub width: Signal<f32>,
    pub prefs: Signal<Preferences>,
    pub tab: Signal<usize>,
    last_tab: Stored<std::collections::HashMap<(Page, bool), usize>>,
    pub draft: Document,
    pub captions: Document,
    pub align_captions: Document,
    pub imported: Document,
    pub live: Document,
    pub transcript: Document,
    pub command: Signal<String>,
    pending_input: Stored<bool>,
    pending_command: Stored<bool>,
    pub(crate) voice: Stored<Option<usize>>,
    pub script: Signal<String>,
    align_file: Stored<Option<(String, bool)>>,
    optimization: Stored<Option<Draft>>,
    pub optimize_plan: Signal<crate::engine::SubtitleOptimizePlan>,
    pub optimize_show_diff: Signal<bool>,
    pub assistant: Document,
    pub answer: Stored<crate::answer::Session>,
    restart_answer: Stored<bool>,
    pending_ask_targets: Stored<
        Option<(
            Option<crate::context::ScreenCaptureTarget>,
            Option<crate::delivery::VerifiedInputTarget>,
            Option<String>,
            Option<String>,
            String,
            Vec<String>,
            bool,
        )>,
    >,
    pub(crate) interpreting: crate::interpret::Session,
    pub(crate) responses: [Document; 6],
    pub(crate) job_tab: Stored<usize>,
    pub trials: [crate::template_panel::Trial; 3],
    pub trial: Signal<Option<usize>>,
    pub pending_screen_notice: Signal<Option<crate::context_panel::PendingScreenNotice>>,
    pub system_alert_open: Signal<bool>,
    pub shortcut_conflict: Signal<Option<String>>,
    /// 显式 Toast 样式，按当前消息文本匹配，避免旧状态串扰直接写入 `s.message` 的普通提示。
    pub toast_tone: Signal<Option<(String, ToastTone)>>,
    /// 递增 Toast 序号，保证重复触发相同文本的提示时也能重置 3 秒自动消失计时。
    pub message_seq: Signal<u64>,
    /// 通用 Toast 动作回调 `(关联消息文本, 按钮文案, 回调)`，替代硬编码的撤销状态。
    pub toast_action: Stored<Option<(String, String, Arc<dyn Fn() + Send + Sync>)>>,
    pub init_error: Stored<Option<String>>,
    pub upgrade_notice: Signal<bool>,
    pub pending_ocr_switch: Signal<Option<(String, String, String)>>,
    pub renaming_speaker: Signal<Option<String>>,
    pub active_custom_provider: Signal<Option<String>>,
    pub pending_remove_provider: Signal<Option<String>>,
    pub llm_picker_provider: Signal<Option<String>>,
    pub acp_probing: Signal<std::collections::BTreeSet<String>>,
    pub content_diag_until: Signal<Option<std::time::Instant>>,
    pub diag_include_content: Signal<bool>,
    pub diag_log: Signal<Vec<String>>,
    pub update_check: Signal<crate::settings_ext::UpdateSnapshot>,
    pub update_gen: Stored<u64>,
    pub update_cancel:
        Stored<Arc<std::sync::Mutex<Option<Arc<crate::cancellation::CancellationFlag>>>>>,
    #[cfg(windows)]
    pub ime: crate::ime_panel::ImeRuntime,
    pub resetting: Signal<bool>,
    pub migrating_data_root: Signal<bool>,
    pub active_profile_id: Stored<Option<String>>,
    pub editing_profile: Signal<Option<String>>,
    pub pending_delete_profile: Signal<Option<(String, String)>>,
    source_file: Stored<Option<std::path::PathBuf>>,
    waveform: Stored<Vec<f32>>,
    pub developer: Signal<bool>,
    pub tools: crate::developer::Tools,
    pub mic_status: Signal<Option<Result<(), String>>>,
    pub recheck: Signal<u32>,
    pub residency: Signal<Vec<(crate::packs::Pack, crate::engine::residency::Status)>>,
    pub extra_residency: Signal<Vec<(String, crate::engine::residency::Status)>>,
    pub search_hit: Signal<Option<crate::search::Hit>>,
    dev_smart_gen: Stored<u64>,
    pub checking: Signal<bool>,
    pub preview: bool,
    pub foreground: Signal<bool>,
    pub input: Stored<crate::engine::mic::Input>,
    pub can_save: Signal<bool>,
    pub live_caption: Signal<String>,
    pub translated: Signal<String>,
    pub translation_error: Signal<bool>,
    live_translate: Stored<Arc<std::sync::Mutex<crate::engine::LiveTranslateState>>>,
    live_translate_notify: Stored<Arc<tokio::sync::Notify>>,
    pub summary_busy: Signal<bool>,
    pub summary_cancel:
        Stored<Arc<std::sync::Mutex<Option<Arc<crate::cancellation::CancellationFlag>>>>>,
    preview_before_mic: Stored<bool>,
    recent: Stored<CaptionBuffer>,
    pub partial: Signal<String>,
    pub stage: Signal<crate::engine::Stage>,
    pub comparison: crate::comparison::Results,
    pub lab: crate::lab::Lab,
    pub lexicon: crate::lexicon_panel::LexiconState,
    pub mcp_ui_rev: Signal<u64>,
    pub mcp_sync_rev: Signal<u64>,
    pub data_root_rev: Signal<u64>,
    mcp_epoch: Stored<Arc<std::sync::atomic::AtomicU64>>,
    mcp_paused: Stored<Arc<std::sync::atomic::AtomicBool>>,
    mcp_proposal_epoch: Stored<Arc<std::sync::atomic::AtomicU64>>,
    mcp_filter_bridge: Stored<crate::mcp::SubtitleFilterBridge>,
    mcp_sync_tx: Stored<Option<tokio::sync::mpsc::UnboundedSender<McpSyncJob>>>,
    pub status: Signal<String>,
    pub message: Signal<String>,
    pub meeting_warning: Signal<String>,
    pub meeting_error: Signal<String>,
    pub meeting_saved_path: Signal<Option<std::path::PathBuf>>,
    pub meeting_state: Signal<Option<Activity>>,
    pub meeting_status: Signal<String>,
    pub meeting_elapsed: Signal<u64>,
    meeting_task: Stored<ActiveTask>,
    pub file_busy: Signal<Option<Page>>,
    pub file_job_tab: Stored<usize>,
    pub file_status: Signal<String>,
    pub file_elapsed: Signal<u64>,
    file_task: Stored<ActiveTask>,
    file_cues: Stored<Vec<Cue>>,
    file_words: Stored<Vec<Vec<Cue>>>,
    file_raw_finals: Stored<Vec<(Cue, Vec<Cue>)>>,
    file_waveform: Stored<Vec<f32>>,
    file_source: Stored<Option<std::path::PathBuf>>,
    file_align: Stored<Option<(String, bool)>>,
    staged_align_asr: Stored<Option<StagedFileAsr>>,
    file_started: Stored<Option<std::time::Instant>>,
    file_gen: Stored<u64>,
    pub busy: Signal<Option<(Page, Activity)>>,
    pub elapsed: Signal<u64>,
    pub peaks: Signal<[f32; 32]>,
    pub meters: Signal<[Option<[f32; 4]>; 2]>,
    pub cues: Stored<Vec<Cue>>,
    pub history: crate::history::History,
    save_record: Stored<bool>,
    pending_dictation_audio: Stored<Vec<i16>>,
    pending_smart_trace: Stored<Option<(String, String)>>,
    pending_applied_rules: Stored<Vec<(uuid::Uuid, String, String)>>,
    pending_draft_observe:
        Stored<Option<(crate::delivery::Target, Vec<i32>, String, String, String)>>,
    draft_observe_epoch: Stored<Arc<std::sync::atomic::AtomicU64>>,
    draft_event_tx: Stored<tokio::sync::mpsc::UnboundedSender<Update>>,
    pub history_kind: Signal<usize>,
    pub history_status: Signal<usize>,
    task_name: Stored<&'static str>,
    pub broadcast: crate::broadcast::Output,
    pub floating: Signal<bool>,
    pub orb_menu: Signal<bool>,
    align_media: Signal<Option<std::path::PathBuf>>,
    transcript_media: Signal<Option<std::path::PathBuf>>,
    pub modal: Signal<Option<(Page, usize)>>,
    pub trying: Signal<bool>,
    pub more: Signal<bool>,
    pub composing: Signal<bool>,

    pub plugins: crate::plugins::Manager,
    pub downloads: crate::packs::Manager,
    pub installed: Signal<crate::engine::Models>,
    pub exiting: Stored<bool>,
    restarting: Stored<bool>,
    shutdown_pending: Stored<bool>,
    pub(crate) exit_dispatched: Stored<bool>,
    pub output: Signal<Option<(crate::delivery::Target, crate::delivery::Origin)>>,
    previous: Stored<Option<crate::delivery::Previous>>,
    external_clipboard_fallback: Stored<bool>,
    external_clipboard_reason: Stored<Option<String>>,
    external_auto_enter_failed: Stored<bool>,
    external_notice: Stored<Option<String>>,
    external_ask_followup: Stored<bool>,
    session_sensitive: Stored<bool>,
    session_raw_text: Stored<String>,
    session_live_text: Stored<String>,
    session_live_saved_text: Stored<String>,
    session_live_saved_at: Stored<Option<std::time::Instant>>,
    session_audio_recovery_temp: Stored<bool>,
    session_staged_wav: Stored<Option<String>>,
    session_history_id: Stored<Option<uuid::Uuid>>,
    session_preserve_selection: Stored<bool>,
    session_effective_paste: Stored<Option<bool>>,
    pub ctx_debug_open: Signal<bool>,
    pub shortcut_reg_errors: Signal<std::collections::BTreeMap<String, String>>,
    pub gesture_error: Signal<Option<(bool, String)>>,
    pub recording_key: Signal<Option<usize>>,

    tx: Stored<tokio::sync::mpsc::UnboundedSender<Update>>,
    task: Stored<ActiveTask>,
    owner: nsh_core::element::Owner,
}

const CAPTION_BUFFER_MAX_LINES: usize = 12;
const CAPTION_BUFFER_MAX_CHARS: usize = 1800;
const CAPTION_TRANSCRIPT_MAX_ENTRIES: usize = 10_000;
const REPLACE_CONTINUE_GAP_MS: u64 = 2500;
const REPLACE_MAX_CHARS: usize = 1800;
const LIVE_HISTORY_THROTTLE_MS: u64 = 1000;

fn optimize_completion_summary(before: &[Cue], after: &[Cue]) -> (usize, String) {
    let mut counts: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::with_capacity(before.len());
    for cue in before {
        *counts.entry(cue.text.as_str()).or_insert(0) += 1;
    }
    let mut unchanged = 0usize;
    for cue in after {
        if let Some(n) = counts.get_mut(cue.text.as_str())
            && *n > 0
        {
            *n -= 1;
            unchanged += 1;
        }
    }
    let modified = after.len().saturating_sub(unchanged);
    let changed = if modified > 0 {
        modified
    } else {
        before.len().abs_diff(after.len())
    };
    let undo = if cfg!(target_os = "macos") {
        "⌘Z"
    } else {
        "Ctrl+Z"
    };
    let note = if changed == 0 && before.len() == after.len() {
        "AI 优化已完成：当前字幕无需调整".to_owned()
    } else if before.len() != after.len() {
        format!(
            "AI 优化已完成：调整了 {changed} 处（{} → {} 条），可按 {undo} 撤销",
            before.len(),
            after.len()
        )
    } else {
        format!("AI 优化已完成：优化了 {changed} 条字幕，可按 {undo} 撤销")
    };
    (changed, note)
}

fn should_reuse_raw_finals_for_optimize(recording: &Recording, user_edited: bool) -> bool {
    !user_edited
        && !recording.custom_script
        && recording.export_suffix != Some("_aligned")
        && recording
            .raw_file_finals
            .iter()
            .any(|(_, w)| !w.is_empty())
        && (recording.export_suffix == Some("_optimized")
            || !recording.words.iter().any(|v| !v.is_empty()))
}

fn combine_live_dictation_text(cues: &[Cue], partial: &str) -> String {
    let confirmed = cues
        .iter()
        .map(|c| c.text.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let tail = partial.trim();
    if confirmed.is_empty() {
        tail.to_owned()
    } else if tail.is_empty() {
        confirmed
    } else {
        format!("{confirmed} {tail}")
    }
}

fn should_flush_live_partial(
    last_saved: Option<std::time::Instant>,
    now: std::time::Instant,
    prev_saved_text: &str,
    next_text: &str,
) -> bool {
    let trimmed = next_text.trim();
    if trimmed.is_empty() || trimmed == prev_saved_text.trim() {
        return false;
    }
    match last_saved {
        None => true,
        Some(prev) => now.saturating_duration_since(prev).as_millis()
            >= u128::from(LIVE_HISTORY_THROTTLE_MS),
    }
}

fn resolve_preserved_dictation_text(raw: &str, live: &str) -> String {
    if !raw.trim().is_empty() {
        raw.trim().to_owned()
    } else {
        live.trim().to_owned()
    }
}

fn meeting_auto_transcribe_skip_reason(
    file_busy: bool,
    online_asr: Result<bool, String>,
    has_local_asr: bool,
) -> Option<String> {
    if file_busy {
        return Some("已有转写或文稿对齐在进行，未自动识别".into());
    }
    match online_asr {
        Ok(true) => None,
        Ok(false) if has_local_asr => None,
        Ok(false) => Some("未配置可用的录音识别模型，未自动识别".into()),
        Err(err) if !err.trim().is_empty() => Some(format!("未自动识别：{err}")),
        Err(_) => Some("未配置可用的录音识别模型，未自动识别".into()),
    }
}

fn truncate_tail_chars(text: &mut String, max_chars: usize) {
    let count = text.chars().count();
    if count > max_chars {
        let drop_n = count - max_chars;
        if let Some((byte_idx, _)) = text.char_indices().nth(drop_n) {
            text.drain(..byte_idx);
        }
    }
}

#[derive(Default)]
struct CaptionBuffer {
    // 同一识别会话的分段起点严格递增，译文按该起点与原文配对。
    completed: Vec<(u64, String)>,
    // 单句替换模式下 2.5s 内续接句合并到同一视觉行时，记录该行涵盖的全部句起点以便拼接译文。
    group_members: std::collections::BTreeMap<u64, Vec<u64>>,
    translations: Vec<(u64, String)>,
    in_flight_translations: std::collections::BTreeSet<u64>,
    current_utterance_id: u64,
    partial_clauses: std::collections::BTreeMap<u64, (String, bool)>,
    utterance_to_at: std::collections::HashMap<u64, u64>,
    final_clauses: std::collections::BTreeMap<u64, std::collections::BTreeMap<u64, String>>,
    final_tails: std::collections::BTreeMap<u64, String>,
    /// 完整实时字幕记录（上限 10,000 条），用于脱敏+双语导出，支持迟到译文回填。
    transcript: Vec<(u64, u64, String, String)>,
    last_final_end_ms: Option<u64>,
    last_final_wall: Option<std::time::Instant>,
    current_utterance_start_wall: Option<std::time::Instant>,
    partial: String,
}

impl CaptionBuffer {
    fn push(lines: &mut Vec<(u64, String)>, at: u64, text: String) {
        if let Some((_, existing)) = lines.iter_mut().rev().find(|(ts, _)| *ts == at) {
            *existing = text;
            return;
        }
        // 按起点时间有序插入，防止并发 LLM 翻译乱序返回导致字幕上下颠倒。
        let pos = lines.partition_point(|(ts, _)| *ts <= at);
        lines.insert(pos, (at, text));
        while lines.len() > CAPTION_BUFFER_MAX_LINES {
            lines.remove(0);
        }
        while lines.len() > 1
            && lines.iter().map(|(_, s)| s.chars().count()).sum::<usize>() > CAPTION_BUFFER_MAX_CHARS
        {
            lines.remove(0);
        }
    }
    fn rebuild_composite_translation(&mut self, at: u64, in_flight: bool) {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(clauses) = self.final_clauses.get(&at) {
            for v in clauses.values() {
                if !v.trim().is_empty() {
                    parts.push(v.trim());
                }
            }
        }
        if let Some(tail) = self.final_tails.get(&at)
            && !tail.trim().is_empty()
        {
            parts.push(tail.trim());
        }
        let combined = parts.join(" ");
        if combined.is_empty() {
            return;
        }
        if in_flight {
            self.in_flight_translations.insert(at);
        } else {
            self.in_flight_translations.remove(&at);
        }
        Self::push(&mut self.translations, at, combined.clone());
        if !in_flight
            && let Some(entry) = self
                .transcript
                .iter_mut()
                .rev()
                .find(|(ts, _, _, _)| *ts == at)
        {
            entry.3 = combined;
        }
    }
    fn set_partial_at_wall(&mut self, text: String, now: std::time::Instant) {
        if text.trim().is_empty() {
            self.current_utterance_start_wall = None;
        } else if self.current_utterance_start_wall.is_none() {
            self.current_utterance_start_wall = Some(now);
        }
        self.partial = text;
    }
    fn set_partial(&mut self, text: String) {
        self.set_partial_at_wall(text, std::time::Instant::now());
    }
    fn is_continuing_wall(&self, now: std::time::Instant) -> bool {
        let start_wall = self.current_utterance_start_wall.unwrap_or(now);
        self.last_final_wall.is_some_and(|prev| {
            start_wall.saturating_duration_since(prev)
                <= std::time::Duration::from_millis(REPLACE_CONTINUE_GAP_MS)
        })
    }
    fn reset_partial_utterance(&mut self, next_utt: u64) {
        self.partial_clauses.clear();
        self.current_utterance_id = next_utt;
    }
    fn push_final(&mut self, at: u64, end: u64, text: String, replace_mode: bool) {
        self.push_final_at_wall(at, end, text, replace_mode, std::time::Instant::now());
    }
    fn push_final_at_wall(
        &mut self,
        at: u64,
        end: u64,
        text: String,
        replace_mode: bool,
        now: std::time::Instant,
    ) {
        let finished_utt = self.current_utterance_id;
        self.current_utterance_id = self.current_utterance_id.wrapping_add(1);
        let carried = std::mem::take(&mut self.partial_clauses);
        self.utterance_to_at.insert(finished_utt, at);
        if self.utterance_to_at.len() > CAPTION_BUFFER_MAX_LINES {
            if let Some(&oldest_utt) = self.utterance_to_at.keys().min() {
                if let Some(old_at) = self.utterance_to_at.remove(&oldest_utt) {
                    self.final_clauses.remove(&old_at);
                    self.final_tails.remove(&old_at);
                }
            }
        }
        if !carried.is_empty() {
            let map = self.final_clauses.entry(at).or_default();
            for (seq, (val, _)) in carried {
                map.insert(seq, val);
            }
            self.rebuild_composite_translation(at, true);
        }
        let continuing = replace_mode && self.is_continuing_wall(now);
        self.current_utterance_start_wall = None;
        self.last_final_wall = Some(now);
        self.last_final_end_ms = Some(end.max(at));
        if continuing
            && let Some((head_at, last_text)) = self.completed.last_mut()
        {
            let head_at = *head_at;
            if !last_text.is_empty() && !text.is_empty() {
                last_text.push(' ');
            }
            last_text.push_str(&text);
            truncate_tail_chars(last_text, REPLACE_MAX_CHARS);
            let members = self
                .group_members
                .entry(head_at)
                .or_insert_with(|| vec![head_at]);
            if !members.contains(&at) {
                members.push(at);
            }
        } else {
            Self::push(&mut self.completed, at, text.clone());
            self.group_members
                .retain(|k, _| self.completed.iter().any(|(ts, _)| ts == k));
        }
        if self.transcript.len() >= CAPTION_TRANSCRIPT_MAX_ENTRIES {
            self.transcript.remove(0);
        }
        self.transcript
            .push((at, end.max(at.saturating_add(1)), text, String::new()));
    }
    fn push_translation(
        &mut self,
        at: u64,
        text: String,
        kind: crate::engine::CaptionTranslationKind,
        in_flight: bool,
    ) {
        use crate::engine::CaptionTranslationKind;
        match kind {
            CaptionTranslationKind::Clause(utt, seq) => {
                if utt == self.current_utterance_id {
                    self.partial_clauses.insert(seq, (text, in_flight));
                } else if let Some(&final_at) = self.utterance_to_at.get(&utt) {
                    self.final_clauses
                        .entry(final_at)
                        .or_default()
                        .insert(seq, text);
                    self.rebuild_composite_translation(final_at, in_flight);
                }
                // 早于已丢弃/过旧话语纪元的子句译文直接忽略，绝不污染后续字幕。
            }
            CaptionTranslationKind::FinalTail(utt) => {
                self.utterance_to_at.insert(utt, at);
                self.final_tails.insert(at, text);
                self.rebuild_composite_translation(at, in_flight);
            }
            CaptionTranslationKind::FinalFull => {
                self.final_clauses.remove(&at);
                self.final_tails.remove(&at);
                if in_flight {
                    self.in_flight_translations.insert(at);
                } else {
                    self.in_flight_translations.remove(&at);
                }
                Self::push(&mut self.translations, at, text.clone());
                if !in_flight
                    && let Some(entry) = self
                        .transcript
                        .iter_mut()
                        .rev()
                        .find(|(ts, _, _, _)| *ts == at)
                {
                    entry.3 = text;
                }
            }
        }
    }
    fn clear_translations(&mut self) {
        self.translations.clear();
        self.in_flight_translations.clear();
        self.partial_clauses.clear();
        self.final_clauses.clear();
        self.final_tails.clear();
    }
    fn flush_pending_partial(&mut self) {
        let pending = std::mem::take(&mut self.partial);
        let trimmed = pending.trim();
        if !trimmed.is_empty() {
            let at = self.last_final_end_ms.unwrap_or(0).saturating_add(1);
            if self.transcript.len() >= CAPTION_TRANSCRIPT_MAX_ENTRIES {
                self.transcript.remove(0);
            }
            self.transcript.push((
                at,
                at.saturating_add(1500),
                trimmed.to_owned(),
                String::new(),
            ));
        }
    }
    fn export_cues(
        &self,
        style: &crate::application::CaptionStyle,
        filter: &crate::application::local_rules_schema::SubtitleFilterConfig,
    ) -> Vec<crate::application::Cue> {
        let mut out = Vec::with_capacity(self.transcript.len() + 1);
        for (start, end, raw_src, raw_tr) in &self.transcript {
            let src = crate::application::caption_text(raw_src, filter, true, false)
                .unwrap_or_else(|_| raw_src.clone());
            let tr = if raw_tr.is_empty() {
                String::new()
            } else {
                crate::application::caption_text(raw_tr, filter, false, false)
                    .unwrap_or_else(|_| raw_tr.clone())
            };
            let text = if !style.translate || tr.trim().is_empty() {
                src
            } else if style.translation_only {
                tr
            } else if style.source_first {
                format!("{src}\n{tr}")
            } else {
                format!("{tr}\n{src}")
            };
            if !text.trim().is_empty() {
                out.push(crate::application::Cue {
                    start: *start,
                    end: (*end).max(start.saturating_add(300)),
                    text,
                    speaker: None,
                });
            }
        }
        let pending = self.partial.trim();
        if !pending.is_empty() {
            let src = crate::application::caption_text(pending, filter, true, false)
                .unwrap_or_else(|_| pending.to_owned());
            if !src.trim().is_empty() {
                let start = self.last_final_end_ms.unwrap_or(0).saturating_add(1);
                out.push(crate::application::Cue {
                    start,
                    end: start.saturating_add(1500),
                    text: src,
                    speaker: None,
                });
            }
        }
        out
    }
    fn visible(
        &self,
        lines: usize,
        replace_mode: bool,
        translation_only: bool,
        filter: &crate::application::local_rules_schema::SubtitleFilterConfig,
    ) -> (String, String) {
        self.visible_at_wall(
            lines,
            replace_mode,
            translation_only,
            filter,
            std::time::Instant::now(),
        )
    }
    fn visible_at_wall(
        &self,
        lines: usize,
        replace_mode: bool,
        translation_only: bool,
        filter: &crate::application::local_rules_schema::SubtitleFilterConfig,
        now: std::time::Instant,
    ) -> (String, String) {
        let partial = if self.partial.is_empty() {
            String::new()
        } else {
            crate::application::caption_text(&self.partial, filter, true, true)
                .unwrap_or_else(|_| self.partial.clone())
        };
        let pending = !partial.is_empty();
        let continuing_partial =
            replace_mode && pending && !self.completed.is_empty() && self.is_continuing_wall(now);
        let keep_completed = if continuing_partial {
            lines
        } else {
            lines.saturating_sub(usize::from(pending))
        };
        let first = self.completed.len().saturating_sub(keep_completed);
        let visible = &self.completed[first..];
        let mut orig_lines: Vec<String> = visible
            .iter()
            .map(|(_, v)| {
                crate::application::caption_text(v, filter, true, false)
                    .unwrap_or_else(|_| v.clone())
            })
            .collect();
        if pending {
            if continuing_partial && let Some(last) = orig_lines.last_mut() {
                if !last.is_empty() {
                    last.push(' ');
                }
                last.push_str(&partial);
                truncate_tail_chars(last, REPLACE_MAX_CHARS);
            } else {
                orig_lines.push(partial);
            }
        }
        let original = orig_lines.join("\n");
        let mut tr_lines: Vec<String> = if translation_only {
            let mut grouped: Vec<(u64, Vec<String>)> = Vec::new();
            for (at, v) in &self.translations {
                let is_partial = self.in_flight_translations.contains(at);
                let text = crate::application::caption_text(v, filter, false, is_partial)
                    .unwrap_or_else(|_| v.clone());
                if text.trim().is_empty() {
                    continue;
                }
                let group_key = self
                    .group_members
                    .iter()
                    .find_map(|(&head, members)| members.contains(at).then_some(head))
                    .unwrap_or(*at);
                if let Some((_, parts)) = grouped.iter_mut().find(|(k, _)| *k == group_key) {
                    parts.push(text);
                } else {
                    grouped.push((group_key, vec![text]));
                }
            }
            let start = grouped.len().saturating_sub(lines);
            grouped[start..]
                .iter()
                .map(|(_, parts)| parts.join(" "))
                .collect()
        } else {
            visible
                .iter()
                .filter_map(|(head_at, _)| {
                    let parts: Vec<String> = if let Some(members) = self.group_members.get(head_at) {
                        self.translations
                            .iter()
                            .filter(|(at, _)| members.contains(at))
                            .map(|(at, v)| {
                                let is_partial = self.in_flight_translations.contains(at);
                                crate::application::caption_text(v, filter, false, is_partial)
                                    .unwrap_or_else(|_| v.clone())
                            })
                            .filter(|s| !s.trim().is_empty())
                            .collect()
                    } else {
                        self.translations
                            .iter()
                            .filter(|(at, _)| at == head_at)
                            .map(|(at, v)| {
                                let is_partial = self.in_flight_translations.contains(at);
                                crate::application::caption_text(v, filter, false, is_partial)
                                    .unwrap_or_else(|_| v.clone())
                            })
                            .filter(|s| !s.trim().is_empty())
                            .collect()
                    };
                    (!parts.is_empty()).then(|| parts.join(" "))
                })
                .collect()
        };
        if !self.partial_clauses.is_empty() {
            let any_in_flight = self.partial_clauses.values().any(|(_, f)| *f);
            let joined = self
                .partial_clauses
                .values()
                .map(|(s, _)| s.as_str())
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !joined.is_empty() {
                let filtered = crate::application::caption_text(&joined, filter, false, any_in_flight)
                    .unwrap_or(joined);
                if !filtered.is_empty() {
                    let join_inline = replace_mode && self.is_continuing_wall(now);
                    if join_inline && let Some(last) = tr_lines.last_mut() {
                        if !last.is_empty() {
                            last.push(' ');
                        }
                        last.push_str(&filtered);
                        truncate_tail_chars(last, REPLACE_MAX_CHARS);
                    } else if replace_mode {
                        tr_lines.clear();
                        tr_lines.push(filtered);
                    } else {
                        let limit = lines.max(1);
                        while tr_lines.len() >= limit {
                            tr_lines.remove(0);
                        }
                        tr_lines.push(filtered);
                    }
                }
            }
        }
        let translated = tr_lines.join("\n");
        (original, translated)
    }
}

// 两种模式的分区编号只在各自目录内有效，例如简易设置与专业设置各自独立记忆。
fn visit(
    memory: &mut std::collections::HashMap<(Page, bool), usize>,
    from: (Page, bool),
    current: usize,
    to: (Page, bool),
) -> usize {
    // 两种模式的模型目录使用相同的来源 ID，模型对比仅在专业模式可见。
    let key = |(page, pro)| (page, pro && page != Page::Models);
    memory.insert(key(from), current);
    if from.0 == to.0 && to.0 == Page::Assistant {
        return current;
    }
    memory
        .get(&key(to))
        .copied()
        .filter(|&tab| {
            (to != (Page::Models, false) || tab != 3)
                && (to != (Page::Settings, false)
                    || crate::panels::SimpleSettingsTab::is_valid_settings_tab(tab))
        })
        .unwrap_or_else(|| usize::from(to == (Page::Captions, true)))
}
enum McpSyncJob {
    History(std::path::PathBuf, Vec<crate::history::Record>, bool, bool),
    Persona(std::path::PathBuf, crate::mcp::PersonaSnapshotData),
    SubtitleFilter(
        std::path::PathBuf,
        u64,
        crate::application::local_rules_schema::SubtitleFilterConfig,
    ),
    Barrier(tokio::sync::oneshot::Sender<()>),
}

impl Studio {
    /// 暂停 MCP 后台同步与轮询，并等待当前队列里已入队的磁盘写任务全部落盘后再继续迁移或重置。
    pub async fn pause_and_drain_mcp(self) {
        self.mcp_paused.with(|p| p.store(true, Ordering::Release));
        self.mcp_epoch.with(|e| e.fetch_add(1, Ordering::AcqRel));
        self.mcp_proposal_epoch
            .with(|e| e.fetch_add(1, Ordering::AcqRel));
        let tx = self.mcp_sync_tx.with(|slot| slot.clone());
        if let Some(tx) = tx {
            let (done_tx, done_rx) = tokio::sync::oneshot::channel();
            if tx.send(McpSyncJob::Barrier(done_tx)).is_ok() {
                let _ = done_rx.await;
            }
        }
    }

    pub fn resume_mcp(self, reset_bridge: bool) {
        if reset_bridge {
            self.mcp_filter_bridge.with(|b| b.reset());
        }
        self.mcp_epoch.with(|e| e.fetch_add(1, Ordering::AcqRel));
        self.mcp_proposal_epoch
            .with(|e| e.fetch_add(1, Ordering::AcqRel));
        self.mcp_paused.with(|p| p.store(false, Ordering::Release));
        if let Some(v) = self.mcp_ui_rev.try_get() {
            let _ = self.mcp_ui_rev.try_set(v.wrapping_add(1));
        }
        if let Some(v) = self.mcp_sync_rev.try_get() {
            let _ = self.mcp_sync_rev.try_set(v.wrapping_add(1));
        }
    }

    pub fn bump_proposal_epoch(self) {
        self.mcp_proposal_epoch
            .with(|e| e.fetch_add(1, Ordering::AcqRel));
        if let Some(v) = self.mcp_ui_rev.try_get() {
            let _ = self.mcp_ui_rev.try_set(v.wrapping_add(1));
        }
    }

    pub(crate) fn clear_pending_ask_targets(self) {
        self.pending_ask_targets.replace(None);
    }

    pub(crate) fn take_pending_ask_targets(
        self,
    ) -> Option<(
        Option<crate::context::ScreenCaptureTarget>,
        Option<crate::delivery::VerifiedInputTarget>,
        Option<String>,
        Option<String>,
        String,
        Vec<String>,
        bool,
    )> {
        self.pending_ask_targets.with(Option::take)
    }
    pub(crate) fn cancel_summary(self) {
        self.summary_cancel.with(|slot| {
            if let Ok(mut guard) = slot.lock()
                && let Some(flag) = guard.take()
            {
                flag.store(true, Ordering::Release);
            }
        });
        self.summary_busy.set(false);
    }

    pub fn cloud_only(self) -> bool {
        self.prefs
            .with(|p| p.execution == crate::application::ExecutionMode::Cloud)
    }
    pub(crate) fn rollback_active_untracked(self) -> bool {
        self.update_check
            .with_untracked(|u| u.rollback.downloading || u.rollback.launching)
    }

    pub(crate) fn maintenance_busy_untracked(self) -> Option<&'static str> {
        if self.rollback_active_untracked() {
            Some("正在回退到旧版，请等待完成或取消后再试")
        } else if self.resetting.get_untracked()
            || self.migrating_data_root.get_untracked()
            || crate::settings_ext::is_data_root_op_active()
        {
            Some("正在迁移或重置数据目录，请等待完成后再试")
        } else {
            None
        }
    }

    pub fn mode_locked(self) -> bool {
        self.busy.get().is_some()
            || self.file_busy.get().is_some()
            || self.history.generating_profile()
            || self
                .update_check
                .with(|u| u.rollback.downloading || u.rollback.launching)
    }
    /// 运行模式切换锁：允许在实时字幕与同声传译运行期间切换模式（切纯本地时自动停止在线会话），对齐主分支 `execution_mode.rs`。
    pub fn mode_switch_locked(self) -> bool {
        if self.history.generating_profile()
            || self.file_busy.get().is_some()
            || self
                .update_check
                .with(|u| u.rollback.downloading || u.rollback.launching)
        {
            return true;
        }
        match self.busy.get() {
            None => false,
            Some((Page::Captions, Activity::Mic)) => false,
            Some((Page::Assistant, Activity::Mic)) if self.interpreting.active.get() => false,
            _ => true,
        }
    }
    pub fn switch_execution(self, mode: crate::application::ExecutionMode) {
        if untracked(|| self.mode_switch_locked()) {
            self.message.set("请先结束当前任务".into());
            return;
        }
        let prev = self.prefs.with_untracked(|p| p.execution);
        let prev_online_captions = self.busy.get_untracked() == Some((Page::Captions, Activity::Mic))
            && self.prefs.with_untracked(|p| {
                p.online_asr(Recognition::Captions)
                    .ok()
                    .flatten()
                    .is_some_and(|c| c.provider != "apple-speech")
            });
        let prev_interpreting = self.interpreting.active.get_untracked();
        let models = untracked(|| self.available());
        self.message.set(String::new());
        self.update_models(|p| p.switch_execution(mode, models));
        if mode == crate::application::ExecutionMode::Local {
            if prev_interpreting {
                self.cancel_active();
            } else if prev_online_captions {
                self.stop();
            }
        }
        if (prev == crate::application::ExecutionMode::Local)
            != (mode == crate::application::ExecutionMode::Local)
        {
            crate::lexicon_panel::invalidate_binding(self, false);
        }
        if self.message.with_untracked(String::is_empty) {
            match mode {
                crate::application::ExecutionMode::Local => {
                    let extra_packs = crate::packs::installed_extra_packs();
                    let (has_extra_asr, has_extra_polish, apple_ok) =
                        self.prefs.with_untracked(|p| {
                            let has_asr = extra_packs.iter().any(|e| {
                                e.kind() == crate::packs::ExtraPackKind::Asr
                                    && e.mode(p) != crate::application::LocalModelMode::Off
                            });
                            let has_pol = extra_packs.iter().any(|e| {
                                e.kind() == crate::packs::ExtraPackKind::Polish
                                    && e.mode(p) != crate::application::LocalModelMode::Off
                            });
                            (has_asr, has_pol, p.apple_speech_enabled())
                        });
                    let mut missing = Vec::new();
                    if !models.speech.contains(&true) && !apple_ok && !has_extra_asr {
                        missing.push("本地语音识别");
                    }
                    if !models.text_engine
                        || (models
                            .polish
                            .iter()
                            .all(|m| *m == crate::engine::Model::Missing)
                            && !has_extra_polish)
                    {
                        missing.push("本地润色模型");
                    }
                    if !missing.is_empty() {
                        self.message.set(format!(
                            "已切换至纯本地（缺少{}，可在「本地模型」安装）",
                            missing.join("、")
                        ));
                    } else {
                        self.message
                            .set("已切换至纯本地模式（数据不上传云端）".into());
                    }
                }
                crate::application::ExecutionMode::Cloud => {
                    let (has_asr, has_llm) = self.prefs.with_untracked(|p| {
                        let asr = !p
                            .offered_cloud_asr_models(Recognition::Dictation)
                            .is_empty()
                            || !p.custom_asr_choices(Recognition::Dictation).is_empty()
                            || p.plugin_choices(Some(Recognition::Dictation))
                                .next()
                                .is_some();
                        (asr, !p.services.is_empty())
                    });
                    let mut missing = Vec::new();
                    if !has_asr {
                        missing.push("云端识别模型");
                    }
                    if !has_llm {
                        missing.push("默认大模型");
                    }
                    if !missing.is_empty() {
                        self.message.set(format!(
                            "已切换至纯云端（尚未配置{}密钥）",
                            missing.join("、")
                        ));
                    } else {
                        self.message.set("已切换至纯云端模式".into());
                    }
                }
                crate::application::ExecutionMode::Custom => {
                    self.message
                        .set("已切回自定义模式，原模型搭配已还原".into());
                }
            }
        }
    }
    pub(crate) fn update_models(self, change: impl FnOnce(&mut Preferences)) {
        let was_enabled = self.prefs.with_untracked(|p| p.polish);
        let mut captions = false;
        self.prefs.update(|p| captions = p.change_models(change));
        let dictation = was_enabled && !self.prefs.with_untracked(|p| p.polish);
        let message = match (dictation, captions) {
            (true, true) => "模型已更换，请分别重新开启智能润色和双语翻译。",
            (true, false) => "听写模型已更换。要发送听写文字，请在语音输入中重新开启智能润色。",
            (false, true) => "翻译服务已更换。要逐句发送字幕，请在实时字幕中重新开启双语翻译。",
            _ => return,
        };
        self.message.set(message.into());
    }
    pub fn assistant_ready(self, task: Task) -> bool {
        if self.prefs.with(|p| p.uses_service(task)) {
            return self.prefs.with(|p| p.online_label(task).is_some());
        }
        match task {
            Task::Ask => false,
            Task::Polish => self.local_status(Some(task)) != crate::engine::Model::Missing,
            _ => self.local_status(Some(task)) == crate::engine::Model::Current,
        }
    }
    pub fn has_local_asr(self, usage: Recognition) -> bool {
        let _extra_rev = self.downloads.extra_installed.with(|m| m.len());
        self.prefs.with(|p| {
            if let Some(extra_id) = p
                .selection
                .extra_local_asr
                .get(&usage)
                .map(String::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                return crate::packs::find_installed_extra_pack(extra_id).is_some_and(|extra| {
                    extra.kind() == crate::packs::ExtraPackKind::Asr
                        && extra.mode(p) != crate::application::LocalModelMode::Off
                });
            }
            self.available().has(p.speech_model(usage))
        })
    }
    pub fn external_ready(self, index: usize) -> bool {
        self.prefs
            .with(|p| match p.online_asr(Recognition::Dictation) {
                Ok(Some(_)) => true,
                Ok(None) => self.has_local_asr(Recognition::Dictation),
                Err(_) => false,
            })
            && Task::assistant(index).is_some_and(|task| self.assistant_ready(task))
    }
    pub fn available(self) -> crate::engine::Models {
        self.prefs.with(|p| self.installed.get().enabled(p))
    }
    pub fn local_status(self, task: Option<Task>) -> crate::engine::Model {
        if self.cloud_only() {
            return crate::engine::Model::Missing;
        }
        let _extra_rev = self.downloads.extra_installed.with(|m| m.len());
        if let Some(status) = self.prefs.with(|p| {
            let extra_id = p.extra_local_polish_for(task)?;
            let Some(extra) = crate::packs::find_installed_extra_pack(extra_id) else {
                return Some(crate::engine::Model::Missing);
            };
            if extra.kind() != crate::packs::ExtraPackKind::Polish
                || extra.mode(p) == crate::application::LocalModelMode::Off
                || !self.available().text_engine
            {
                return Some(crate::engine::Model::Missing);
            }
            Some(if extra.is_legacy_polish() {
                crate::engine::Model::Legacy
            } else {
                crate::engine::Model::Current
            })
        }) {
            return status;
        }
        self.available()
            .local(self.prefs.with(|p| p.local_model(task)))
    }
    pub fn new(persist: bool) -> Self {
        let message = signal(String::new());
        let (prefs, can_save, init_error) = crate::settings::preferences(persist, message);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let installed = signal(crate::engine::Models {
            speech: [false; crate::application::SpeechModel::ALL.len()],
            punctuation: false,
            polish: [crate::engine::Model::Missing; 3],
            text_engine: false,
        });
        let downloads = crate::packs::Manager::new(persist, installed, prefs);
        let show_upgrade_notice = persist
            && can_save.get_untracked()
            && !prefs.with_untracked(|p| p.needs_setup)
            && crate::formal_migration::has_pending_upgrade_notice();
        let s = Self {
            width: signal(1060.),
            layout: signal(Layout::default().resolve(
                1060.,
                prefs.with_untracked(|p| p.pro),
                is_desktop(),
            )),
            page: signal(Page::Dictation),
            prefs,
            tab: signal(0),
            last_tab: stored(Default::default()),
            draft: Document::new(),
            captions: Document::new(),
            align_captions: Document::new(),
            imported: Document::new(),
            live: Document::new(),
            transcript: Document::new(),
            script: signal(String::new()),
            align_file: stored(None),
            optimization: stored(None),
            optimize_plan: signal(crate::engine::SubtitleOptimizePlan::default()),
            optimize_show_diff: signal(false),
            voice: stored(None),
            command: signal(String::new()),
            pending_input: stored(false),
            pending_command: stored(false),
            assistant: Document::new(),
            answer: stored(Default::default()),
            restart_answer: stored(false),
            pending_ask_targets: stored(None),
            interpreting: crate::interpret::Session::new(),
            responses: std::array::from_fn(|_| Document::new()),
            job_tab: stored(0),
            trials: std::array::from_fn(crate::template_panel::Trial::new),
            trial: signal(None),
            pending_screen_notice: signal(None),
            system_alert_open: signal(false),
            shortcut_conflict: signal(None),
            toast_tone: signal(None),
            message_seq: signal(0),
            toast_action: stored(None),
            init_error: stored(init_error),
            upgrade_notice: signal(show_upgrade_notice),
            pending_ocr_switch: signal(None),
            renaming_speaker: signal(None),
            active_custom_provider: signal(None),
            pending_remove_provider: signal(None),
            llm_picker_provider: signal(None),
            acp_probing: signal(std::collections::BTreeSet::new()),
            content_diag_until: signal(None),
            diag_include_content: signal(false),
            diag_log: signal(Vec::new()),
            update_check: signal(crate::settings_ext::UpdateSnapshot::default()),
            update_gen: stored(0),
            update_cancel: stored(Arc::new(std::sync::Mutex::new(None))),
            #[cfg(windows)]
            ime: crate::ime_panel::ImeRuntime::new(!persist),
            resetting: signal(false),
            migrating_data_root: signal(false),
            active_profile_id: stored(None),
            editing_profile: signal(None),
            pending_delete_profile: signal(None),
            source_file: stored(None),
            waveform: stored(Vec::new()),
            developer: signal(
                prefs.with_untracked(|p| p.developer_mode)
                    || (persist && cfg!(debug_assertions)),
            ),
            tools: crate::developer::Tools::new(
                persist,
                prefs.with_untracked(|p| p.developer_mode)
                    || (persist && cfg!(debug_assertions)),
            ),
            mic_status: signal(None),
            recheck: signal(0),
            residency: signal(Vec::new()),
            extra_residency: signal(Vec::new()),
            search_hit: signal(None),
            dev_smart_gen: stored(0),
            checking: signal(false),
            preview: !persist,
            foreground: signal(false),
            input: stored(if persist {
                crate::engine::mic::Input::new().unwrap_or_else(|e| {
                    message.set(e);
                    Default::default()
                })
            } else {
                Default::default()
            }),
            can_save,
            live_caption: signal(String::new()),
            translated: signal(String::new()),
            translation_error: signal(false),
            live_translate: stored(Arc::new(std::sync::Mutex::new(
                prefs.with_untracked(|p| crate::engine::LiveTranslateState {
                    enabled: p.style.translate,
                    source: p.caption_languages.source.clone(),
                    target: p.caption_languages.target.clone(),
                    visible_lines: p.style.lines.max(1) as usize,
                    revision: 0,
                    prefs: Arc::new(p.clone()),
                }),
            ))),
            live_translate_notify: stored(Arc::new(tokio::sync::Notify::new())),
            summary_busy: signal(false),
            summary_cancel: stored(Arc::new(std::sync::Mutex::new(None))),
            preview_before_mic: stored(false),
            recent: stored(CaptionBuffer::default()),
            partial: signal(String::new()),
            stage: signal(crate::engine::Stage::Process),
            comparison: crate::comparison::Results::new(),
            lab: crate::lab::Lab::new(),
            lexicon: crate::lexicon_panel::LexiconState::new(!persist),
            mcp_ui_rev: signal(0),
            mcp_sync_rev: signal(0),
            data_root_rev: signal(0),
            mcp_epoch: stored(Arc::new(std::sync::atomic::AtomicU64::new(0))),
            mcp_paused: stored(Arc::new(std::sync::atomic::AtomicBool::new(false))),
            mcp_proposal_epoch: stored(Arc::new(std::sync::atomic::AtomicU64::new(0))),
            mcp_filter_bridge: stored(crate::mcp::SubtitleFilterBridge::new()),
            mcp_sync_tx: stored(None),
            status: signal(String::new()),
            message,
            meeting_warning: signal(String::new()),
            meeting_error: signal(String::new()),
            meeting_saved_path: signal(None),
            meeting_state: signal(None),
            meeting_status: signal(String::new()),
            meeting_elapsed: signal(0),
            meeting_task: stored(ActiveTask::default()),
            file_busy: signal(None),
            file_job_tab: stored(0),
            file_status: signal(String::new()),
            file_elapsed: signal(0),
            file_task: stored(ActiveTask::default()),
            file_cues: stored(Vec::new()),
            file_words: stored(Vec::new()),
            file_raw_finals: stored(Vec::new()),
            file_waveform: stored(Vec::new()),
            file_source: stored(None),
            file_align: stored(None),
            staged_align_asr: stored(None),
            file_started: stored(None),
            file_gen: stored(0),
            busy: signal(None),
            elapsed: signal(0),
            peaks: signal([0.; 32]),
            meters: signal([Some([0.; 4]); 2]),
            cues: stored(Vec::new()),
            history: crate::history::History::new(persist, prefs, message),
            save_record: stored(false),
            pending_dictation_audio: stored(Vec::new()),
            pending_smart_trace: stored(None),
            pending_applied_rules: stored(Vec::new()),
            pending_draft_observe: stored(None),
            draft_observe_epoch: stored(Arc::new(std::sync::atomic::AtomicU64::new(0))),
            draft_event_tx: stored(tx.clone()),
            history_kind: signal(0),
            history_status: signal(0),
            task_name: stored(""),
            broadcast: crate::broadcast::Output::new(
                prefs.with_untracked(|p| p.broadcast.clone()),
                !persist,
            ),
            floating: signal(false),
            orb_menu: signal(false),
            align_media: signal(None),
            transcript_media: signal(None),
            modal: signal(
                prefs
                    .with_untracked(|p| p.needs_setup)
                    .then_some(crate::onboarding::DIALOG),
            ),
            trying: signal(false),
            more: signal(false),
            composing: signal(false),

            exiting: stored(false),
            restarting: stored(false),
            shutdown_pending: stored(false),
            exit_dispatched: stored(false),
            output: signal(None),
            previous: stored(None),
            external_clipboard_fallback: stored(false),
            external_clipboard_reason: stored(None),
            external_auto_enter_failed: stored(false),
            external_notice: stored(None),
            external_ask_followup: stored(false),
            session_sensitive: stored(false),
            session_raw_text: stored(String::new()),
            session_live_text: stored(String::new()),
            session_live_saved_text: stored(String::new()),
            session_live_saved_at: stored(None),
            session_audio_recovery_temp: stored(false),
            session_staged_wav: stored(None),
            session_history_id: stored(None),
            session_preserve_selection: stored(false),
            session_effective_paste: stored(None),
            ctx_debug_open: signal(false),
            shortcut_reg_errors: signal(std::collections::BTreeMap::new()),
            gesture_error: signal(None),
            recording_key: signal(None),
            installed,
            downloads,
            plugins: crate::plugins::Manager::new(),
            tx: stored(tx),
            task: stored(ActiveTask::default()),
            owner: nsh_core::element::Owner::current(),
        };
        s.lab.watch(s);
        s.downloads.watch(s);
        s.plugins.watch(s);
        s.tools.watch(s);
        let translate_key = computed(move || {
            s.prefs.with(|p| {
                (
                    p.style.translate,
                    p.caption_languages.clone(),
                    p.style.lines.max(1) as usize,
                    p.execution,
                    p.selection.clone(),
                    p.services.clone(),
                    p.extensions.clone(),
                )
            })
        });
        effect(move || {
            let (enabled, langs, visible_lines, _, _, _, _) = translate_key.get();
            let prefs = Arc::new(s.prefs.get_untracked());
            let live_translate = s.live_translate.with(|l| l.clone());
            let mut clear_stale = false;
            if let Ok(mut guard) = live_translate.lock() {
                clear_stale = !enabled
                    || guard.enabled != enabled
                    || guard.source != langs.source
                    || guard.target != langs.target;
                let next_rev = guard.revision.wrapping_add(1);
                *guard = crate::engine::LiveTranslateState {
                    enabled,
                    source: langs.source,
                    target: langs.target,
                    visible_lines,
                    revision: next_rev,
                    prefs,
                };
            }
            if clear_stale {
                s.recent.with(|buf| buf.clear_translations());
                s.translation_error.set(false);
                if s.busy.get_untracked() == Some((Page::Captions, Activity::Mic)) {
                    s.show_caption(|_| {});
                } else if !s.interpreting.sync.get_untracked() {
                    s.translated.set(String::new());
                }
            }
            s.live_translate_notify.with(|n| n.notify_one());
        });
        effect(move || {
            let verbose = s.prefs.with(|p| p.diagnostics_verbose);
            crate::settings_ext::set_diagnostics_verbose(verbose);
        });
        let file_asr_key = computed(move || s.prefs.with(file_asr_cache_key));
        let last_file_asr_key = stored(file_asr_key.get_untracked());
        effect(move || {
            let next = file_asr_key.get();
            if last_file_asr_key.with(|prev| *prev != next) {
                last_file_asr_key.replace(next);
                s.staged_align_asr.replace(None);
            }
        });
        effect(move || {
            let width = s.width.get();
            let preferred = s.prefs.with(|p| p.pro);
            let before = s.layout.get_untracked();
            let next = before.resolve(width, preferred, is_desktop());
            if before != next {
                let page = s.page.get_untracked();
                if (before == Layout::Pro) != (next == Layout::Pro) {
                    let selected = s.tab.get_untracked();
                    let target = s.last_tab.with(|m| {
                        visit(
                            m,
                            (page, before == Layout::Pro),
                            selected,
                            (page, next == Layout::Pro),
                        )
                    });
                    if page != Page::Captions || s.finish_caption() {
                        s.tab.set(target);
                    } else {
                        return;
                    }
                    let keep_preview = page == Page::Captions
                        && if next == Layout::Pro {
                            matches!(target, 1 | 3 | 4 | 5 | 6)
                        } else {
                            target == 1
                        };
                    if !keep_preview {
                        s.stop_caption_preview_if_idle();
                    }
                    if next == Layout::Pro {
                        s.trying.set(false);
                    }
                }
                if page == Page::Assistant && before == Layout::Pro {
                    s.more.set(true)
                }
                s.layout.set(next);
                if page == Page::Developer && next != Layout::Pro {
                    s.go(Page::Dictation);
                }
            }
        });
        effect(move || {
            set_color_scheme(match s.prefs.with(|p| p.theme) {
                1 => Appearance::Light,
                2 => Appearance::Dark,
                _ => Appearance::System,
            })
        });
        spawn(async move {
            while let Some(update) = rx.recv().await {
                s.receive(update)
            }
        });
        effect(move || {
            crate::delivery::set_own_window_foreground(s.foreground.get());
        });
        effect(move || {
            if !s.downloads.any_active() {
                s.finish_exit()
            }
        });
        if persist {
            effect(move || {
                let enabled = s.developer.get();
                crate::developer::set_api_enabled(enabled);
                if enabled {
                    let _ = s.prefs.with(|_| {});
                    let _ = s.installed.get();
                    crate::developer::sync_dev_api_context(s);
                    let _ = crate::developer::ensure_dev_api_started();
                }
            });
        }
        if persist {
            let models = computed(move || s.prefs.with(|p| p.models.clone()));
            effect(move || {
                let _ = s.data_root_rev.get();
                let p = Preferences {
                    models: models.get(),
                    ..Default::default()
                };
                s.installed.set(crate::engine::Models::detect(&p));
            });
        }
        effect(move || {
            if !crate::delivery::Origin::Assistant(1).enabled(s) {
                s.previous.replace(None);
            }
            if s.output.get().is_some_and(|(_, origin)| !origin.enabled(s)) {
                s.task
                    .with(|task| task.cancel.store(true, Ordering::Release));
                s.stop();
            }
        });
        let subtitle_filter = computed(move || s.prefs.with(|p| p.subtitle_filter.clone()));
        let subtitle_render_key = computed(move || {
            s.prefs.with(|p| {
                (
                    p.subtitle_filter.clone(),
                    p.style.scroll,
                    p.style.lines,
                    p.style.translate,
                    p.style.translation_only,
                )
            })
        });
        effect(move || {
            let _ = subtitle_render_key.get();
            if s.busy.get_untracked() == Some((Page::Captions, Activity::Mic)) {
                s.show_caption(|_| {});
            } else if s.interpreting.sync.get() {
                s.interpreting.reapply_caption(s);
            }
        });
        let mcp_watch_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if persist {
            let filter_bridge = s.mcp_filter_bridge.with(|b| b.clone());
            if let Some(dir) = crate::mcp::data_dir() {
                if s.can_save.get_untracked() && !crate::settings::is_storage_corrupt_readonly() {
                    let _ = crate::mcp::ensure_beta_root_marker(&dir);
                    let current_filter = s.prefs.with_untracked(|p| p.subtitle_filter.clone());
                    let disk_filter = filter_bridge.bootstrap(&dir, &current_filter);
                    if disk_filter != current_filter {
                        s.prefs.update(|p| p.subtitle_filter = disk_filter);
                    }
                } else if let Ok(Some((disk_filter, _))) =
                    crate::mcp::load_subtitle_filter_file(&dir)
                {
                    let current_filter = s.prefs.with_untracked(|p| p.subtitle_filter.clone());
                    if disk_filter != current_filter {
                        s.prefs.update(|p| p.subtitle_filter = disk_filter);
                    }
                }
            }
            let (mcp_tx, mut mcp_rx) = tokio::sync::mpsc::unbounded_channel::<McpSyncJob>();
            s.mcp_sync_tx.replace(Some(mcp_tx.clone()));
            let writer_bridge = filter_bridge.clone();
            spawn(async move {
                while let Some(job) = mcp_rx.recv().await {
                    match job {
                        McpSyncJob::Barrier(done) => {
                            let _ = done.send(());
                        }
                        McpSyncJob::History(dir, records, enabled, save) => {
                            let res = nsh_core::element::blocking(move || {
                                crate::mcp::sync_history_snapshot(&dir, &records, enabled, save)
                            })
                            .await;
                            if let Ok(Err(err)) = res {
                                crate::dlog!("[mcp] {err}");
                            }
                        }
                        McpSyncJob::Persona(dir, data) => {
                            let res = nsh_core::element::blocking(move || {
                                crate::mcp::sync_persona_snapshot(&dir, &data)
                            })
                            .await;
                            if let Ok(Err(err)) = res {
                                crate::dlog!("[mcp] {err}");
                            }
                        }
                        McpSyncJob::SubtitleFilter(dir, seq, cfg) => {
                            let bridge = writer_bridge.clone();
                            let res = nsh_core::element::blocking(move || {
                                let saved = crate::mcp::save_subtitle_filter_file(&dir, &cfg);
                                bridge.finish_ui_write(&dir, seq, saved)
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            if let Err(err) = res {
                                crate::dlog!("[mcp] 保存字幕过滤配置失败：{err}");
                                s.message.try_set(format!("保存字幕过滤配置失败：{err}"));
                            }
                        }
                    }
                }
            });
            let tx_filter = mcp_tx.clone();
            let ui_bridge = filter_bridge.clone();
            let paused_filter = s.mcp_paused.with(|p| p.clone());
            effect(move || {
                let cfg = subtitle_filter.get();
                let _ = s.mcp_sync_rev.get();
                if s.resetting.get_untracked()
                    || paused_filter.load(Ordering::Acquire)
                    || !s.can_save.get_untracked()
                    || crate::settings::is_storage_corrupt_readonly()
                {
                    return;
                }
                if let Some(dir) = crate::mcp::data_dir()
                    && let Some(seq) = ui_bridge.begin_ui_write(&dir, &cfg)
                    && tx_filter
                        .send(McpSyncJob::SubtitleFilter(dir.clone(), seq, cfg))
                        .is_err()
                {
                    let _ = ui_bridge.finish_ui_write(&dir, seq, Err("MCP 同步通道已关闭".into()));
                }
            });
            let tx_history = mcp_tx.clone();
            let paused_history = s.mcp_paused.with(|p| p.clone());
            let persisted_history = computed(move || {
                (
                    s.history.track_for_mcp(),
                    s.prefs.with(|p| (p.history, p.save_history)),
                )
            });
            effect(move || {
                let (records, (history_enabled, save_history)) = persisted_history.get();
                let _ = s.mcp_sync_rev.get();
                if s.resetting.get_untracked()
                    || paused_history.load(Ordering::Acquire)
                    || !s.can_save.get_untracked()
                    || crate::settings::is_storage_corrupt_readonly()
                {
                    return;
                }
                if let Some(dir) = crate::mcp::data_dir() {
                    let _ = tx_history.send(McpSyncJob::History(
                        dir,
                        records,
                        history_enabled,
                        save_history,
                    ));
                }
            });
            let tx_persona = mcp_tx;
            let paused_persona = s.mcp_paused.with(|p| p.clone());
            let persona_snap = computed(move || {
                s.prefs
                    .with(|p| crate::mcp::extract_persona_snapshot(p))
            });
            effect(move || {
                let data = persona_snap.get();
                let _ = s.mcp_sync_rev.get();
                if s.resetting.get_untracked()
                    || paused_persona.load(Ordering::Acquire)
                    || !s.can_save.get_untracked()
                    || crate::settings::is_storage_corrupt_readonly()
                {
                    return;
                }
                if let Some(dir) = crate::mcp::data_dir() {
                    let _ = tx_persona.send(McpSyncJob::Persona(dir, data));
                }
            });
            let watch_stop = mcp_watch_stop.clone();
            let watch_bridge = filter_bridge;
            let watch_paused = s.mcp_paused.with(|p| p.clone());
            let watch_epoch = s.mcp_epoch.with(|e| e.clone());
            let watch_prop_epoch = s.mcp_proposal_epoch.with(|e| e.clone());
            spawn(async move {
                let mut last_dir: Option<std::path::PathBuf> = None;
                let mut last_proposal_stamp: Option<crate::mcp::FileStamp> = None;
                loop {
                    timer(std::time::Duration::from_secs(1)).await;
                    if watch_stop.load(Ordering::Acquire) {
                        break;
                    }
                    if watch_paused.load(Ordering::Acquire)
                        || s.resetting.try_get().unwrap_or(true)
                    {
                        continue;
                    }
                    let epoch_before = watch_epoch.load(Ordering::Acquire);
                    let prop_epoch_before = watch_prop_epoch.load(Ordering::Acquire);
                    let bridge = watch_bridge.clone();
                    let prev_dir = last_dir.clone();
                    let prev_prop = last_proposal_stamp;
                    let Ok((dir_now, filter_update, prop_stamp_now, proposal_update)) =
                        nsh_core::element::blocking(move || {
                            let Some(dir) = crate::settings_ext::cached_effective_data_dir() else {
                                return (None, None, None, None);
                            };
                            let filter_update = bridge.poll_external_change(&dir);
                            let prop_stamp =
                                crate::mcp::read_file_stamp(&dir.join(crate::mcp::PROPOSAL_FILE));
                            let prop_changed =
                                prev_dir.as_deref() != Some(dir.as_path()) || prop_stamp != prev_prop;
                            let proposal_update =
                                prop_changed.then(|| crate::mcp::read_proposal(&dir));
                            (Some(dir), filter_update, prop_stamp, proposal_update)
                        })
                        .await
                    else {
                        break;
                    };
                    if watch_stop.load(Ordering::Acquire) {
                        break;
                    }
                    // 期间发生重置、目录迁移暂停或代数变更时，直接丢弃过期轮询结果，绝不复活旧数据。
                    if watch_paused.load(Ordering::Acquire)
                        || watch_epoch.load(Ordering::Acquire) != epoch_before
                        || s.resetting.try_get().unwrap_or(true)
                    {
                        last_dir = None;
                        last_proposal_stamp = None;
                        continue;
                    }
                    last_dir = dir_now.clone();
                    if let (Some(dir), Some((seen_seq, next_filter, stamp))) =
                        (dir_now.as_deref(), filter_update)
                        && watch_bridge.commit_external_load(dir, seen_seq, &next_filter, stamp)
                    {
                        let Some(mut p) = s.prefs.try_get() else {
                            break;
                        };
                        if p.subtitle_filter != next_filter {
                            p.subtitle_filter = next_filter;
                            if !s.prefs.try_set(p) {
                                break;
                            }
                        }
                    }
                    // 忽略/应用提案期间若代数已前进，放弃过期提案快照，避免闪现幽灵提案横幅。
                    if watch_prop_epoch.load(Ordering::Acquire) == prop_epoch_before {
                        last_proposal_stamp = prop_stamp_now;
                        if let Some(next_proposal) = proposal_update {
                            let changed = s
                                .lexicon
                                .proposal
                                .try_get()
                                .is_some_and(|cur| cur != next_proposal);
                            if !s.lexicon.proposal.try_set(next_proposal) {
                                break;
                            }
                            if changed && let Some(v) = s.mcp_ui_rev.try_get() {
                                let _ = s.mcp_ui_rev.try_set(v.wrapping_add(1));
                            }
                        }
                    } else {
                        last_proposal_stamp = None;
                    }
                }
            });
        }
        let update = s.update_cancel.get();
        cleanup(move || {
            mcp_watch_stop.store(true, Ordering::Release);
            crate::settings_ext::cancel_download_in(&update);
        });
        s
    }

    pub fn clear_modal_state(self) {
        self.pending_screen_notice.set(None);
        self.shortcut_conflict.set(None);
        self.renaming_speaker.set(None);
        self.pending_remove_provider.set(None);
        self.llm_picker_provider.set(None);
        self.pending_delete_profile.set(None);
        self.editing_profile.set(None);
        self.plugins.clear_pending();
    }

    pub fn relaunch(self) {
        if self.preview {
            return;
        }
        self.restarting.replace(true);
        self.quit();
    }

    pub fn go(self, page: Page) {
        self.try_go(page);
    }
    pub fn show_toast(self, text: impl Into<String>, tone: ToastTone) {
        let msg = text.into();
        self.toast_action.replace(None);
        self.toast_tone.set(Some((msg.clone(), tone)));
        self.message.set(msg);
        self.message_seq.update(|n| *n = n.wrapping_add(1));
    }
    pub fn show_error(self, text: impl Into<String>) {
        self.show_toast(text, ToastTone::Err);
    }
    pub fn show_toast_with_action(
        self,
        text: impl Into<String>,
        tone: ToastTone,
        label: impl Into<String>,
        action: impl Fn() + Send + Sync + 'static,
    ) {
        let msg = text.into();
        self.toast_action
            .replace(Some((msg.clone(), label.into(), Arc::new(action))));
        self.toast_tone.set(Some((msg.clone(), tone)));
        self.message.set(msg);
        self.message_seq.update(|n| *n = n.wrapping_add(1));
    }
    fn show_smart_polish_fallback_toast(
        self,
        message: String,
        raw_text: String,
        open_history: bool,
    ) {
        if open_history {
            self.show_toast_with_action(message, ToastTone::Err, "查看历史", move || {
                self.go(Page::History);
            });
        } else {
            self.show_toast_with_action(message, ToastTone::Err, "复制原文", move || {
                let copy_text = raw_text.clone();
                self.spawn_app(async move {
                    match set_clipboard_text(copy_text).await {
                        ClipboardWrite::Failed => self.show_error("无法复制到系统剪贴板"),
                        ClipboardWrite::Written | ClipboardWrite::Requested => {
                            self.show_toast("原文已复制到剪贴板", ToastTone::Info);
                        }
                    }
                });
            });
        }
    }

    pub fn try_go(self, page: Page) -> bool {
        if self.maintenance_busy_untracked().is_some()
            || self.prefs.with_untracked(|p| p.needs_setup)
        {
            return false;
        }
        if self.page.get_untracked() == Page::Captions && !self.finish_caption() {
            return false;
        }
        self.modal.set(None);
        self.clear_modal_state();
        self.more.set(false);
        if self.page.get_untracked() != page {
            let pro = self.layout.get_untracked() == Layout::Pro;
            let tab = self.last_tab.with(|m| {
                visit(
                    m,
                    (self.page.get_untracked(), pro),
                    self.tab.get_untracked(),
                    (page, pro),
                )
            });
            self.tab.set(tab);
            self.trying.set(false);
        }
        if page != Page::Captions {
            self.preview_before_mic.replace(false);
            if self.busy.get_untracked() != Some((Page::Captions, Activity::Mic))
                && !self.interpreting.sync.get_untracked()
            {
                self.floating.set(false)
            }
        }
        self.page.set(page);
        true
    }

    pub(crate) fn stop_caption_preview_if_idle(self) {
        if !matches!(
            self.busy.get_untracked(),
            Some((Page::Captions, Activity::Preparing | Activity::Mic))
        ) && !self.interpreting.sync.get_untracked()
        {
            let _ = self.floating.try_set(false);
        }
    }

    pub fn background_input(self) -> bool {
        if self.prefs.with(|p| p.needs_setup) {
            return false;
        }
        if self.prefs.with(|p| p.mouse_gesture.active())
            || self
                .prefs
                .with(|p| p.assistant_keys.clone())
                .iter()
                .enumerate()
                .any(|(i, key)| {
                    !key.trim().is_empty() && crate::delivery::Origin::Assistant(i).enabled(self)
                })
        {
            return true;
        }
        self.prefs.with(|p| {
            crate::shortcuts::has_any_dictation_key(&p.shortcuts, &p.profiles)
                || !p.caption_key.trim().is_empty()
                || p.orb.enabled
        })
    }

    pub fn microphone(self) -> (String, crate::application::MicHold) {
        use crate::application::MicHold;
        let (name, hold) = self.prefs.with(|p| (p.mic.clone(), p.mic_hold));
        if hold == MicHold::Always || self.foreground.get() || self.background_input() {
            (name, hold)
        } else {
            (name, MicHold::Off)
        }
    }

    pub fn caption_document(self, tab: usize) -> Document {
        match tab {
            2 => self.imported,
            7 => self.align_captions,
            0 => self.captions,
            _ => self.live,
        }
    }
    pub fn document(self, page: Page) -> Document {
        match page {
            Page::Captions => self.caption_document(self.tab.get()),
            Page::Transcript => self.transcript,
            Page::Assistant => self
                .responses
                .get(self.tab.get())
                .copied()
                .unwrap_or(self.responses[0]),
            _ => self.draft,
        }
    }

    pub fn edit_command(self, text: String) {
        self.pending_command.replace(!text.trim().is_empty());
        self.command.set(text);
    }
    pub fn edited_assistant(self) {
        let has_text = self.assistant.text.with_untracked(|v| !v.trim().is_empty());
        self.pending_input.replace(has_text);
        if !has_text {
            self.pending_ask_targets.replace(None);
        }
    }
    fn assistant_draft(self, text: String) {
        self.pending_ask_targets.replace(None);
        self.assistant.replace(text);
        self.edited_assistant();
    }
    pub fn assistant_input(self, text: String) -> bool {
        if !self.try_go(Page::Assistant) {
            return false;
        }
        if self.assistant.text.with_untracked(|v| v != &text) {
            self.assistant_draft(text)
        }
        self.tab.set(0);
        self.composing.set(true);
        self.more.set(true);
        true
    }

    pub fn voice_input(self, tab: usize) {
        match self.busy.get_untracked() {
            Some((Page::Assistant, Activity::Mic)) if !self.interpreting.active.get_untracked() => {
                self.stop()
            }
            Some(_) => self.message.set("请先结束当前任务".into()),
            None => {
                if !self.try_go(Page::Assistant) {
                    return;
                }
                self.tab.set(tab);
                self.more.set(true);
                self.composing.set(true);
                self.voice.replace(Some(tab));
                self.start(Page::Assistant, Source::Live)
            }
        }
    }
    pub fn meetings_dir(self) -> Option<std::path::PathBuf> {
        let dir = crate::settings_ext::effective_data_dir().map(|root| root.join("meetings"));
        if dir.is_none() {
            self.message.set(
                if crate::identity::IS_BETA {
                    "找不到测试版数据目录"
                } else {
                    "找不到数据目录"
                }
                .into(),
            )
        }
        dir
    }

    pub(crate) fn is_dev_smart_test_untracked(self) -> bool {
        self.busy.get_untracked() == Some((Page::Developer, Activity::Processing))
            && self.tools.active.get_untracked().is_none()
    }

    pub(crate) fn audio_busy(self) -> bool {
        self.busy.get().is_some()
            || self.meeting_state.get().is_some()
            || self.lab.recording.get()
    }

    pub(crate) fn audio_busy_untracked(self) -> bool {
        self.busy.get_untracked().is_some()
            || self.meeting_state.get_untracked().is_some()
            || self.lab.recording.get_untracked()
    }

    pub fn start(self, page: Page, source: Source) {
        self.begin(page, source, None, None);
    }
    pub fn start_trial_dictation(self) {
        self.begin(
            Page::Dictation,
            Source::Live,
            None,
            self.tools.trace(self, Page::Dictation),
        );
    }
    pub fn test_assistant(self, tab: usize) {
        let trial = self.trials[tab];
        let (text, command) = trial.input(tab);
        self.begin(
            Page::Assistant,
            Source::Text(Task::assistant(tab).expect("助手操作"), text),
            Some((tab, command)),
            None,
        )
    }
    fn begin(
        self,
        page: Page,
        source: Source,
        trial: Option<(usize, String)>,
        trace: Option<crate::engine::trace::Trace>,
    ) {
        if self.preview {
            return;
        }
        if page == Page::Captions && !self.finish_caption() {
            return;
        }
        if let Some(busy_msg) = self.maintenance_busy_untracked() {
            self.active_profile_id.replace(None);
            self.voice.replace(None);
            {
                let was_external = self.output.get_untracked().is_some()
                    || self.external_ask_followup.replace(false);
                self.output.set(None);
                if self.answer.with(|c| c.active_voice()) {
                    self.answer
                        .with(|c| c.complete(self, &Err(busy_msg.into()), false));
                    return;
                }
                if was_external && !self.preview {
                    let prefs = self.prefs.get_untracked();
                    crate::indicator::show_notice(&prefs, busy_msg);
                    return;
                }
            }
            self.message.set(busy_msg.into());
            return;
        }
        // 会议录音仅占用独立音频租约（meeting_state），不锁死全局 s.busy，录音期间文本助手等非音频任务照常可用（对齐主分支 AudioOwner::Meeting）。
        let is_meeting = page == Page::Transcript && matches!(source, Source::Live);
        if is_meeting {
            if self.meeting_state.get_untracked().is_some()
                || self.lab.recording.get_untracked()
                || self.busy.get_untracked().is_some_and(|(_, act)| {
                    matches!(act, Activity::Mic | Activity::Preparing)
                })
            {
                self.message.set("请先结束当前录音任务".into());
                return;
            }
            let job_settings = self.prefs.get_untracked();
            self.meeting_error.set(String::new());
            self.meeting_warning.set(String::new());
            self.meeting_saved_path.set(None);
            self.meters.set([Some([0.; 4]); 2]);
            let Some(dir) = self.meetings_dir() else {
                self.meeting_error.set("无法定位会议录音保存目录".into());
                return;
            };
            if !self.preview {
                crate::developer::native_preview::stop_all(self);
            }
            let speaker = self.answer.with(|c| c.before_capture());
            self.meeting_state.set(Some(Activity::Preparing));
            self.meeting_status.set("准备中".into());
            self.meeting_elapsed.set(0);
            let stop = Arc::new(crate::engine::Stop::default());
            let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
            self.meeting_task.replace(ActiveTask {
                stop: stop.clone(),
                cancel: cancel.clone(),
                preempted: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            let job = crate::engine::Job {
                page,
                source,
                settings: job_settings,
                ask: crate::engine::AskRuntime::default(),
                corrections: Vec::new(),
                command: String::new(),
                dev_screen: String::new(),
                credentials: crate::services::directory(),
                cue_dir: crate::cues::directory(),
                mic: self.input.get(),
                stop,
                cancel,
                tx: self.tx.get(),
            };
            let result = std::thread::Builder::new()
                .name("sayit-meeting".into())
                .spawn(move || {
                    let tx = job.tx.clone();
                    drop(speaker.lock().unwrap_or_else(|e| e.into_inner()));
                    let event = match job.record_meeting(&dir) {
                        Ok((path, warning)) => Update::Recorded(path, warning),
                        Err(e) => Update::MeetingFailed(e),
                    };
                    let _ = tx.send(event);
                });
            if let Err(e) = result {
                self.receive(Update::MeetingFailed(e.to_string()));
            }
            return;
        }
        // 后台音视频文件转写（录音转写/字幕生成与对齐）使用独立任务槽，不占用音频租约，期间听写、助手与实时字幕可并行使用。
        let is_bg_file =
            matches!(source, Source::File(..)) && matches!(page, Page::Transcript | Page::Captions);
        if is_bg_file {
            if self.file_busy.get_untracked().is_some()
                || (page == Page::Captions
                    && matches!(
                        self.busy.get_untracked(),
                        Some((Page::Captions, Activity::Mic | Activity::Processing))
                    ))
            {
                self.message.set("请先结束当前任务".into());
                return;
            }
            let job_settings = self.prefs.get_untracked();
            if let Err(reason) = job_settings.check_source(page, &source) {
                self.message.set(reason.into());
                return;
            }
            let cur_tab = self.tab.get_untracked();
            let is_pro_align_job = page == Page::Captions
                && self.layout.get_untracked() == Layout::Pro
                && cur_tab == 7;
            let align_req = (page == Page::Captions
                && (cur_tab == 7 || self.layout.get_untracked() != Layout::Pro)
                && self.script.with_untracked(|v| !v.trim().is_empty()))
            .then(|| (self.script.get_untracked(), is_pro_align_job));
            if let Source::File(path, _) = &source {
                let asr_key = file_asr_cache_key(&job_settings);
                if self.try_reuse_staged_align_asr(page, cur_tab, path, align_req.clone(), &asr_key)
                {
                    return;
                }
            }
            self.file_job_tab.replace(cur_tab);
            self.file_align.replace(align_req);
            self.file_source.replace(if let Source::File(path, _) = &source {
                Some(path.clone())
            } else {
                None
            });
            self.file_cues.with(Vec::clear);
            self.file_words.with(Vec::clear);
            self.file_raw_finals.with(Vec::clear);
            self.file_waveform.replace(Vec::new());
            self.file_elapsed.set(0);
            self.file_status.set("正在转写".into());
            self.file_started.replace(Some(std::time::Instant::now()));
            self.file_busy.set(Some(page));
            if let Source::File(path, usage) = &source {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let size_kb = std::fs::metadata(path).map(|m| m.len() / 1024).unwrap_or(0);
                let model_label = job_settings.asr_label(*usage);
                crate::settings_ext::record_diag(
                    self,
                    "task",
                    &format!(
                        "start page={} activity=File ext={ext} size_kb={size_kb} model={model_label}",
                        page.name()
                    ),
                    None,
                );
            }
            let stop = Arc::new(crate::engine::Stop::default());
            let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
            self.file_task.replace(ActiveTask {
                stop: stop.clone(),
                cancel: cancel.clone(),
                preempted: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            let file_gen = self.file_gen.with(|g| {
                *g = g.wrapping_add(1);
                *g
            });
            let (file_tx, mut file_rx) = tokio::sync::mpsc::unbounded_channel::<Update>();
            let main_tx = self.tx.get();
            self.spawn_app(async move {
                while let Some(ev) = file_rx.recv().await {
                    let _ = main_tx.send(Update::FileEvent(file_gen, page, Box::new(ev)));
                }
            });
            let job = crate::engine::Job {
                page,
                source,
                settings: job_settings,
                ask: crate::engine::AskRuntime::default(),
                corrections: Vec::new(),
                command: String::new(),
                dev_screen: String::new(),
                credentials: crate::services::directory(),
                cue_dir: crate::cues::directory(),
                mic: self.input.get(),
                stop,
                cancel,
                tx: file_tx,
            };
            let result = std::thread::Builder::new()
                .name("sayit-file".into())
                .spawn(move || {
                    let tx = job.tx.clone();
                    let event = job.run_event();
                    let _ = tx.send(event);
                });
            if let Err(e) = result {
                self.receive(Update::FileEvent(
                    file_gen,
                    page,
                    Box::new(Update::Complete(Err(e.to_string()))),
                ));
            }
            return;
        }
        if page == Page::Captions && self.file_busy.get_untracked() == Some(Page::Captions) {
            self.message.set("请先结束当前任务".into());
            return;
        }
        if matches!(source, Source::Live | Source::Interpret(_))
            && (self.meeting_state.get_untracked().is_some() || self.lab.recording.get_untracked())
        {
            let msg = if self.meeting_state.get_untracked().is_some() {
                "正在录制会议，请先停止录制"
            } else {
                "麦克风正被「音频调校」占用，结束后再试"
            };
            self.voice.replace(None);
            self.active_profile_id.replace(None);
            if page == Page::Assistant && self.answer.with(|c| c.pending_voice()) {
                self.answer.with(|c| c.cancel_voice_capsule(self));
            }
            let was_external = self.output.get_untracked().is_some();
            self.output.set(None);
            if was_external && !self.preview {
                let prefs = self.prefs.get_untracked();
                crate::indicator::show_notice(&prefs, msg);
                return;
            }
            self.message.set(msg.into());
            return;
        }
        if let Some((busy_page, _)) = self.busy.get_untracked() {
            // 听写优先：语音输入开始时无条件抢占取消进行中的 UI 智能处理测试（对齐主分支 dev_trace::begin_dictation）。
            if page == Page::Dictation
                && matches!(source, Source::Live)
                && busy_page == Page::Developer
                && self.tools.active.get_untracked().is_none()
            {
                self.dev_smart_gen.with(|g| *g = g.wrapping_add(1));
                self.task.with(|t| {
                    t.preempted.store(true, Ordering::Release);
                    t.cancel.store(true, Ordering::Release);
                    t.stop.request();
                });
                self.busy.set(None);
                self.status.set(String::new());
                self.tools.complete(
                    self,
                    Err("测试期间开始了语音输入，本次测试已中止".into()),
                    true,
                );
            } else {
                if page == Page::Assistant && self.answer.with(|c| c.pending_voice()) {
                    self.answer.with(|c| c.cancel_voice_capsule(self));
                }
                self.message.set("请先结束当前任务".into());
                return;
            }
        }
        let is_external = self.output.get_untracked().is_some();
        let shortcut_profile_id = if page == Page::Dictation {
            self.active_profile_id.replace(None)
        } else {
            None
        };
        let mut job_settings = self.prefs.get_untracked();
        if page == Page::Dictation
            && !is_external
            && let Some(pid) = shortcut_profile_id.as_deref()
            && let Some(profile) = job_settings.select_dictation_profile(Some(pid), None).cloned()
        {
            job_settings.apply_dictation_profile(&profile);
        }
        let defer_external_check = is_external
            && page == Page::Dictation
            && matches!(source, Source::Live)
            && (shortcut_profile_id.is_some()
                || job_settings
                    .profiles
                    .iter()
                    .any(|p| p.enabled && p.has_matchers()));
        let external_ask = self.external_ask_followup.replace(false);
        if !defer_external_check
            && let Err(reason) = job_settings.check_source(page, &source)
        {
            self.voice.replace(None);
            {
                let was_external = self.output.get_untracked().is_some() || external_ask;
                self.output.set(None);
                if external_ask {
                    self.pending_ask_targets.replace(None);
                }
                if self.answer.with(|c| c.active_voice()) {
                    self.answer
                        .with(|c| c.complete(self, &Err(reason.into()), false));
                    return;
                }
                if was_external && !self.preview {
                    crate::indicator::show_notice(&job_settings, reason);
                    return;
                }
            }
            self.message.set(reason.into());
            return;
        }
        if page == Page::Captions
            && matches!(source, Source::Live)
            && let Err(reason) = job_settings.check_live_caption_translation()
        {
            self.message.set(reason);
            return;
        }
        let is_pro_align_job = page == Page::Captions
            && matches!(source, Source::File(..))
            && self.layout.get_untracked() == Layout::Pro
            && self.tab.get_untracked() == 7;
        self.align_file.replace(
            (page == Page::Captions
                && matches!(source, Source::File(..))
                && (self.tab.get_untracked() == 7 || self.layout.get_untracked() != Layout::Pro)
                && self.script.with_untracked(|v| !v.trim().is_empty()))
            .then(|| (self.script.get_untracked(), is_pro_align_job)),
        );
        if !self.preview {
            crate::developer::native_preview::stop_all(self);
        }
        let activity = match &source {
            Source::Text(_, s) if s.trim().is_empty() => {
                self.message.set("请先输入文本".into());
                return;
            }
            Source::Text(..) | Source::Replay(_) | Source::Benchmark(_) => Activity::Processing,
            Source::Live | Source::Interpret(_) => Activity::Mic,
            Source::File(..) => Activity::File,
        };
        let speaker = matches!(source, Source::Live | Source::Interpret(_))
            .then(|| self.answer.with(|c| c.before_capture()));
        if matches!(source, Source::Interpret(_)) {
            // 启动同传即清空上一轮历史与临时记录，并先进入「正在启动…」态。
            self.interpreting.clear();
            self.interpreting.active.set(true);
            self.interpreting.starting.set(true);
            self.interpreting.recording.replace(false);
            self.interpreting
                .sync
                .set(self.prefs.with_untracked(|p| p.interpret.subtitles));
            self.floating.set(self.interpreting.sync.get_untracked());
            self.live_caption.set(String::new());
            self.translated.set(String::new());
            self.job_tab.replace(3);
        } else if page == Page::Assistant {
            if let Some((tab, _)) = &trial {
                self.trials[*tab].result.set(String::new());
                self.trial.set(Some(*tab))
            }
            let tab = match &source {
                Source::Text(Task::Translate, _) => 0,
                Source::Text(Task::Edit, _) => 1,
                Source::Text(Task::Ask, _) => 2,
                _ => {
                    let current = if self.page.get_untracked() == Page::Assistant {
                        self.tab.get_untracked().min(self.responses.len() - 1)
                    } else {
                        0
                    };
                    match self.output.get_untracked() {
                        Some((_, crate::delivery::Origin::Assistant(i))) => i,
                        Some((_, crate::delivery::Origin::DockAsk)) => 2,
                        _ => current,
                    }
                }
            };
            let follow_up = self.answer.with(|chat| chat.active_voice());
            self.job_tab.replace(if follow_up { 2 } else { tab });
            if trial.is_none() && !follow_up && matches!(source, Source::Text(..)) {
                if let Source::Text(Task::Ask, question) = &source {
                    if let Err(err) = self
                        .answer
                        .with(|chat| chat.manual(self, question, external_ask))
                    {
                        if external_ask {
                            if !self.preview {
                                crate::indicator::show_notice(&job_settings, &err);
                            }
                        } else {
                            self.message.set(err);
                        }
                        return;
                    }
                    if !external_ask {
                        self.pending_input.replace(false);
                    }
                    crate::answer::spawn_ask_for_active(self, job_settings, question.clone());
                    return;
                } else {
                    self.pending_ask_targets.replace(None);
                }
                if !external_ask {
                    self.pending_input.replace(false);
                    if tab == 1 {
                        self.pending_command.replace(false);
                    }
                }
            }
        }
        if page == Page::Captions && activity != Activity::Mic {
            self.job_tab.replace(self.tab.get_untracked());
        }
        self.optimization.replace(
            matches!(source, Source::Text(Task::Optimize, _)).then(|| self.captions.snapshot()),
        );
        self.source_file
            .replace(if let Source::File(path, _) = &source {
                Some(path.clone())
            } else {
                None
            });
        let external_start = self.output.get_untracked().is_some() || external_ask;
        self.waveform.replace(Vec::new());
        self.cues.with(Vec::clear);
        if page == Page::Captions && activity == Activity::Mic {
            self.recent.replace(CaptionBuffer::default());
            self.live.replace(String::new());
        }
        self.pending_dictation_audio.replace(Vec::new());
        self.pending_smart_trace.replace(None);
        self.pending_draft_observe.replace(None);
        self.external_clipboard_fallback.replace(false);
        self.external_auto_enter_failed.replace(false);
        self.external_notice.replace(None);
        self.session_preserve_selection.replace(false);
        self.session_effective_paste.replace(None);
        if page == Page::Dictation {
            self.cancel_draft_observer();
        }
        self.save_record.replace(
            matches!(page, Page::Dictation | Page::Assistant)
                && self.prefs.with_untracked(|p| p.history && p.save_history),
        );
        self.task_name.replace(match &source {
            Source::Text(task, _) if page != Page::Captions || *task == Task::Optimize => {
                task.usage()
            }
            Source::Live if page == Page::Assistant => {
                Task::assistant(self.job_tab.get()).map_or(page.name(), Task::usage)
            }
            _ => page.name(),
        });
        if page == Page::Dictation && !external_start {
            self.trying.set(true)
        }
        if page == Page::Captions && activity == Activity::Mic {
            self.live_caption.set(String::new());
            self.translation_error.set(false);
            self.translated.set(String::new());
            self.floating.set(true);
        }
        if self.developer.get_untracked() {
            self.tools.begin(page, matches!(source, Source::Live));
        }
        self.busy.set(Some((page, activity)));
        crate::settings_ext::record_diag(
            self,
            "task",
            &format!("start page={} activity={activity:?}", page.name()),
            None,
        );
        if !external_start {
            self.message.set(String::new());
        }
        self.partial.set(String::new());
        self.status.set("准备中".into());
        self.elapsed.set(0);
        self.peaks.set([0.; 32]);
        let mut stop_inner = crate::engine::Stop::default();
        stop_inner.live_translate = self.live_translate.with(|l| l.clone());
        stop_inner.live_translate_notify = self.live_translate_notify.with(|n| n.clone());
        let stop = Arc::new(stop_inner);
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
        let preempted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.task.replace(ActiveTask {
            stop: stop.clone(),
            cancel: cancel.clone(),
            preempted: preempted.clone(),
        });
        let ask_runtime = if page == Page::Assistant
            && matches!(source, Source::Text(Task::Ask, _))
            && self.answer.with(|c| c.active())
        {
            self.answer.with(|c| c.build_ask_runtime(&job_settings))
        } else {
            crate::engine::AskRuntime::default()
        };
        let target_app_hint = self
            .output
            .get_untracked()
            .and_then(|(t, _)| t.app_name())
            .unwrap_or_default();
        let active_rules = if matches!(page, Page::Dictation | Page::Assistant)
            && self
                .prefs
                .with_untracked(|p| p.history && p.history_prefs.correction_learning)
        {
            self.history.active_rules_for_app(
                &target_app_hint,
                self.prefs
                    .with_untracked(|p| p.history_prefs.learning_retention_days),
            )
        } else {
            Vec::new()
        };
        self.pending_applied_rules.replace(active_rules.clone());
        let is_live_dictation = page == Page::Dictation && matches!(source, Source::Live);
        let job_tx = if page == Page::Developer && self.tools.active.get_untracked().is_none() {
            let dev_gen = self.dev_smart_gen.with(|g| {
                *g = g.wrapping_add(1);
                *g
            });
            let (dev_tx, mut dev_rx) = tokio::sync::mpsc::unbounded_channel::<Update>();
            let main_tx = self.tx.get();
            let preempted_c = preempted.clone();
            self.spawn_app(async move {
                while let Some(ev) = dev_rx.recv().await {
                    if preempted_c.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = main_tx.send(Update::DevSmartEvent(dev_gen, Box::new(ev)));
                }
            });
            dev_tx
        } else {
            self.tx.get()
        };
        let job = Job {
            corrections: active_rules
                .into_iter()
                .map(|(_, before, after)| (before, after))
                .collect(),
            page,
            command: trial.map_or_else(|| self.command.get_untracked(), |v| v.1),
            dev_screen: if page == Page::Developer
                && matches!(source, Source::Text(..) | Source::Replay(_))
            {
                self.tools.dev_context()
            } else {
                String::new()
            },
            credentials: crate::services::directory(),
            cue_dir: crate::cues::directory(),
            mic: self.input.get(),
            cancel,
            settings: {
                if page == Page::Assistant
                    && matches!(source, Source::Text(Task::Ask, _))
                    && self.answer.with(|c| c.active())
                {
                    job_settings.assistant.web_search_enabled =
                        self.answer.with(|c| c.web_enabled());
                }
                job_settings
            },
            ask: ask_runtime,
            source,
            stop,
            tx: job_tx,
        };
        self.session_sensitive.replace(false);
        self.session_raw_text.replace(String::new());
        self.session_live_text.replace(String::new());
        self.session_live_saved_text.replace(String::new());
        self.session_live_saved_at.replace(None);
        self.session_audio_recovery_temp.replace(false);
        self.session_staged_wav.replace(None);
        self.session_history_id.replace(None);
        self.external_clipboard_reason.replace(None);
        let trace = trace.or_else(|| {
            is_live_dictation
                .then(|| self.tools.trace(self, Page::Dictation))
                .flatten()
        });
        let output = self.output.get_untracked();
        let orb_driven = !self.preview
            && output.is_some_and(|(_, origin)| crate::orb::should_drive_orb(self, origin));
        if let Some((target, origin)) = output
            && !self.preview
        {
            if orb_driven {
                crate::orb::begin_session(self, Some(target));
            } else if matches!(
                origin,
                crate::delivery::Origin::Assistant(2) | crate::delivery::Origin::DockAsk
            ) {
                self.answer.with(|c| {
                    c.show_capsule(
                        self,
                        sayit_overlay_core::answer::CapsulePhase::Listening,
                        "",
                    )
                });
            } else {
                crate::indicator::begin(&job);
            }
        }
        let remember = untracked(|| crate::delivery::Origin::Assistant(1).enabled(self));
        let previous =
            if remember && matches!(output, Some((_, crate::delivery::Origin::Assistant(1)))) {
                self.previous.get()
            } else {
                None
            };
        let enter = orb_driven && self.prefs.with_untracked(|p| p.orb.auto_enter);
        let result = std::thread::Builder::new()
            .name("sayit-local".into())
            .spawn(move || {
                struct CompleteOnAbort {
                    tx: tokio::sync::mpsc::UnboundedSender<Update>,
                    sent: bool,
                }
                impl Drop for CompleteOnAbort {
                    fn drop(&mut self) {
                        if !self.sent {
                            let _ = self
                                .tx
                                .send(Update::Complete(Err("后台听写任务异常中止".into())));
                        }
                    }
                }
                let tx = job.tx.clone();
                let mut guard = CompleteOnAbort {
                    tx: tx.clone(),
                    sent: false,
                };
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    // 等朗读进程释放音频输出后再启动采集，避免录入朗读尾音。只在工作线程等待。
                    if let Some(speaker) = speaker {
                        drop(speaker.lock().unwrap_or_else(|e| e.into_inner()));
                    }
                    match output {
                        Some((target, crate::delivery::Origin::Assistant(tab))) => {
                            crate::delivery::assistant(job, target, tab, previous, remember)
                                .unwrap_or_else(|error| Update::Complete(Err(error)))
                        }
                        Some((target, crate::delivery::Origin::DockAsk)) => {
                            crate::delivery::assistant(job, target, 2, previous, remember)
                                .unwrap_or_else(|error| Update::Complete(Err(error)))
                        }
                        Some((target, origin)) => crate::delivery::run(
                            job,
                            target,
                            origin,
                            enter,
                            remember,
                            shortcut_profile_id,
                            trace,
                        )
                        .unwrap_or_else(|e| Update::Complete(Err(e))),
                        None => match trace {
                            Some(trace) => job.trial_dictation_event(trace),
                            None => job.run_event(),
                        },
                    }
                }));
                let event = match outcome {
                    Ok(ev) => ev,
                    Err(payload) => {
                        let detail = payload
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                            .unwrap_or("unknown panic");
                        crate::dlog!("[sayit-local] panic intercepted: {detail}");
                        Update::Complete(Err("后台听写任务异常中止".into()))
                    }
                };
                guard.sent = true;
                let _ = tx.send(event);
            });
        if let Err(e) = result {
            self.receive(Update::Complete(Err(e.to_string())))
        }
    }

    /// 独立后台执行开发者页面「模型测速 / 本地模型对比」，不占用全局 `s.busy`，
    /// 测速期间语音听写仍可正常触发并标记 `overlapped` 而不强行中断测速（对齐主分支 `dev_bench`）。
    pub fn start_benchmark(self, request: crate::engine::bench::Request) {
        if self.preview {
            return;
        }
        let job_settings = self.prefs.get_untracked();
        if let Err(reason) = job_settings.check_source(Page::Developer, &Source::Benchmark(crate::engine::bench::Request {
            services: request.services.clone(),
            text: request.text.clone(),
            rounds: request.rounds,
            thinking: request.thinking,
            scene: request.scene,
            local: request.local,
            trained: request.trained,
        })) {
            crate::developer::release_ui_dev_op();
            self.tools.active.set(None);
            self.message.set(reason.into());
            return;
        }
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
        let bench_gen = self.tools.next_bench_gen();
        self.tools.set_bench_cancel(Some(cancel.clone()));
        let main_tx = self.tx.get();
        let (bench_tx, mut bench_rx) = tokio::sync::mpsc::unbounded_channel::<Update>();
        let forward_tx = main_tx.clone();
        let tools_check = self.tools;
        self.spawn_app(async move {
            while let Some(ev) = bench_rx.recv().await {
                if !tools_check.is_current_bench(bench_gen) {
                    break;
                }
                if matches!(ev, Update::Measured(..) | Update::LocalPreloaded(_)) {
                    let _ = forward_tx.send(ev);
                }
            }
        });
        let job = Job {
            corrections: Vec::new(),
            page: Page::Developer,
            command: String::new(),
            dev_screen: String::new(),
            credentials: crate::services::directory(),
            cue_dir: crate::cues::directory(),
            mic: self.input.get(),
            cancel: cancel.clone(),
            settings: job_settings,
            ask: crate::engine::AskRuntime::default(),
            source: Source::Benchmark(request),
            stop: Arc::new(crate::engine::Stop::default()),
            tx: bench_tx,
        };
        let spawned = std::thread::Builder::new()
            .name("sayit-dev-bench".into())
            .spawn(move || {
                let res = job.run();
                let was_cancelled = cancel.load(Ordering::Acquire);
                let _ = main_tx.send(Update::BenchComplete(bench_gen, res, was_cancelled));
            });
        if let Err(e) = spawned {
            self.receive(Update::BenchComplete(bench_gen, Err(e.to_string()), false));
        }
    }

    pub fn quit(self) {
        // 回退安装包校验与启动阶段不可中途打断；启动成功后由回退流程自行触发退出。
        if !self.exiting.get()
            && self.update_check.with_untracked(|u| u.rollback.launching)
        {
            return;
        }
        let already_exiting = self.exiting.replace(true);
        crate::system_mute::restore_system_mute_if_active();
        if already_exiting {
            self.finish_exit();
            return;
        }
        self.tools.cancel_bench();
        if self.meeting_state.get_untracked().is_some() {
            self.meeting_task.with(|task| {
                task.cancel.store(true, Ordering::Release);
                task.stop.request();
            });
        }
        if self.file_busy.get_untracked().is_some() {
            self.stop_file();
        }
        if self.busy.get_untracked().is_some() {
            self.flush_interrupted_dictation_on_exit();
            self.task
                .with(|task| task.cancel.store(true, Ordering::Release));
            self.stop();
        }
        crate::engine::residency::shutdown();
        self.pending_ask_targets.replace(None);
        self.cancel_summary();
        self.answer.with(|c| {
            c.cancel_all_asks();
            c.cancel_pending_insert();
            c.stop_speech();
        });
        self.plugins.cancel_refresh();
        self.plugins.close_login_window_nonblocking(None);
        crate::settings_ext::cancel_update_download(self);
        if self.downloads.any_active_untracked() {
            self.downloads.cancel_all();
        }
        if self.preview {
            self.finish_exit();
            return;
        }
        self.shutdown_pending.replace(true);
        self.spawn_app(async move {
            let graceful = async move {
                let acp = nsh_core::element::blocking(
                    crate::engine::cloud::acp_shutdown_daemon_blocking,
                );
                let local_llm = nsh_core::element::blocking(|| {
                    crate::engine::release_local_llm(None);
                });
                #[cfg(windows)]
                {
                    let ime = self.ime.stop_and_wait();
                    let _ = tokio::join!(acp, local_llm, ime);
                }
                #[cfg(not(windows))]
                {
                    let _ = tokio::join!(acp, local_llm);
                }
            };
            tokio::select! {
                _ = graceful => {}
                _ = nsh_core::prelude::timer(std::time::Duration::from_millis(1800)) => {
                    crate::dlog!("[quit] bounded ACP/local-LLM/IME shutdown wait timed out");
                }
            }
            self.shutdown_pending.replace(false);
            self.finish_exit();
        });
        self.spawn_app(async move {
            nsh_core::prelude::timer(std::time::Duration::from_secs(4)).await;
            if self.exiting.get()
                && !self.exit_dispatched.get()
                && !self.update_check.with_untracked(|u| u.rollback.launching)
            {
                crate::dlog!("[quit] graceful exit timed out after 4s, forcing exit");
                self.dispatch_exit(true);
            }
        });
    }
    pub(crate) fn finish_exit(self) {
        if self.exiting.get()
            && !self.exit_dispatched.get()
            && !self.shutdown_pending.get()
            && !self.broadcast.busy.get_untracked()
            && !self.plugins.busy.get_untracked()
            && !self.plugins.refreshing()
            && !self
                .update_check
                .with_untracked(|u| u.downloading || u.rollback.downloading || u.rollback.launching)
            && !self.resetting.get_untracked()
            && !self.migrating_data_root.get_untracked()
            && self.busy.get_untracked().is_none()
            && self.file_busy.get_untracked().is_none()
            && self.meeting_state.get_untracked().is_none()
            && self.history.retranscribing.get_untracked().is_none()
            && !self.downloads.any_active_untracked()
        {
            self.dispatch_exit(false);
        }
    }
    fn dispatch_exit(self, forced: bool) {
        if self.exit_dispatched.replace(true) {
            return;
        }
        crate::system_mute::restore_system_mute_if_active();
        #[cfg(windows)]
        crate::texture::shutdown();
        crate::engine::bench::shutdown_ft_local_server();
        crate::history_db::release_cached_connection();
        nsh_core::element::desktop::set_tray(None);
        #[cfg(target_os = "macos")]
        crate::release_macos_instance_lock();
        let restarting = self.restarting.get();
        let used_clean_relaunch = if restarting {
            let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
            if should_use_clean_relaunch(cfg!(target_os = "macos"), forced, &raw_args) {
                let clean_args = clean_relaunch_args(&raw_args);
                match spawn_clean_relaunch(&clean_args) {
                    Ok(()) => {
                        nsh_core::element::desktop::quit();
                        true
                    }
                    Err(err) => {
                        crate::dlog!(
                            "[quit] clean relaunch failed, falling back to desktop::restart: {err}"
                        );
                        nsh_core::element::desktop::restart();
                        false
                    }
                }
            } else {
                nsh_core::element::desktop::restart();
                false
            }
        } else {
            nsh_core::element::desktop::quit();
            false
        };
        if forced {
            let wait_ms = if restarting && !used_clean_relaunch {
                2500
            } else {
                500
            };
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms));
                emergency_exit_cleanup();
                std::process::exit(0);
            });
        }
    }

    // 旧请求的完成消息是流的分界，收到后才能复用当前任务通道。
    pub fn interrupt_answer(self) -> Result<(), String> {
        if self.busy.get_untracked() != Some((Page::Assistant, Activity::Processing))
            || self.exiting.get()
            || self.cancelled() && !self.restart_answer.get()
        {
            return Err("本次回答已停止，请重新发送。".into());
        }
        self.restart_answer.replace(true);
        self.task
            .with(|task| task.cancel.store(true, Ordering::Release));
        self.partial.set(String::new());
        Ok(())
    }
    fn cancelled(self) -> bool {
        self.task.with(|task| task.cancel.load(Ordering::Acquire))
    }

    pub fn cancel_active(self) {
        self.task
            .with(|task| task.cancel.store(true, Ordering::Release));
        crate::indicator::hide_before_inject();
        self.stop();
    }

    pub fn stop_meeting(self) {
        if self.meeting_state.get_untracked().is_none() {
            return;
        }
        self.meeting_task.with(|task| task.stop.request());
        if self.meeting_state.get_untracked() == Some(Activity::Mic) {
            self.meeting_state.set(Some(Activity::Saving));
            self.meeting_status.set("正在保存录音…".into());
        } else {
            self.meeting_status.set("正在结束".into());
        }
    }

    pub fn stop_file(self) {
        if self.file_busy.get_untracked().is_none() {
            return;
        }
        self.file_task.with(|task| {
            task.cancel.store(true, Ordering::Release);
            task.stop.request();
        });
        self.file_status.set("正在结束".into());
    }

    pub fn stop(self) {
        if self.busy.get_untracked().is_none() && self.meeting_state.get_untracked().is_some() {
            self.stop_meeting();
            return;
        }
        self.restart_answer.replace(false);
        if self
            .busy
            .get_untracked()
            .is_some_and(|v| matches!(v.1, Activity::Processing | Activity::File))
        {
            self.task
                .with(|task| task.cancel.store(true, Ordering::Release));
        }
        if self.busy.get_untracked() == Some((Page::Models, Activity::Mic)) {
            self.busy.set(Some((Page::Models, Activity::Processing)));
        }
        self.tools.stop();
        self.task.with(|task| task.stop.request());
        self.status.set("正在结束".into());
    }

    fn show_caption(self, update: impl FnOnce(&mut CaptionBuffer)) {
        let (source, translation) = self.recent.with(|buffer| {
            update(buffer);
            self.prefs.with_untracked(|p| {
                let replace_mode = p.style.scroll == 0;
                let (src, tr) = buffer.visible(
                    if replace_mode {
                        1
                    } else {
                        p.style.lines.max(1) as usize
                    },
                    replace_mode,
                    p.style.translation_only,
                    &p.subtitle_filter,
                );
                (src, if p.style.translate { tr } else { String::new() })
            })
        });
        self.live_caption.set(source);
        self.translated.set(translation)
    }
    pub(crate) fn cancel_draft_observer(self) {
        self.draft_observe_epoch
            .with(|e| e.fetch_add(1, Ordering::AcqRel));
    }
    pub(crate) fn clear_previous_delivery(self) {
        self.previous.replace(None);
    }

    fn receive(self, event: Update) {
        if let Update::ObservedDraftEdit {
            record_id,
            final_text,
            source,
            confidence,
        } = event
        {
            let allow_learning = self.prefs.with_untracked(|p| {
                p.history && p.history_prefs.observe_edits && p.history_prefs.correction_learning
            });
            if self
                .prefs
                .with_untracked(|p| p.history && p.history_prefs.observe_edits)
            {
                self.history.apply_observed_edit(
                    record_id,
                    final_text,
                    source,
                    confidence,
                    allow_learning,
                    self.message,
                );
            }
            return;
        }
        // 会议录音使用独立租约事件通道，不依赖全局 self.busy。
        match event {
            Update::MeetingRecording => {
                self.meeting_state.set(Some(Activity::Mic));
                self.meeting_status.set("正在录制会议".into());
                return;
            }
            Update::MeetingSaving => {
                self.meeting_state.set(Some(Activity::Saving));
                self.meeting_status.set("正在保存录音…".into());
                return;
            }
            Update::MeetingNotice(message) => {
                self.meeting_warning.set(message.clone());
                self.message.set(message);
                return;
            }
            Update::MeetingLevel(levels, ms) => {
                if !self.preview {
                    crate::recorder_overlay::update_levels(levels);
                }
                self.meeting_elapsed.set(ms);
                self.meters.update(|meters| {
                    for (bars, level) in meters.iter_mut().zip(levels) {
                        *bars = level.map(|rms| {
                            let mut bars = bars.unwrap_or_default();
                            bars.rotate_left(1);
                            bars[3] = (rms.sqrt() * 1.8).min(1.);
                            bars
                        });
                    }
                });
                return;
            }
            Update::MeetingFailed(err) => {
                let prev = self.meeting_state.get_untracked();
                self.meeting_state.set(None);
                self.meeting_status.set(String::new());
                if self.exiting.get() {
                    self.finish_exit();
                    return;
                }
                let cancelled = self
                    .meeting_task
                    .with(|t| t.cancel.load(Ordering::Acquire))
                    || err.starts_with("已取消");
                if !cancelled {
                    crate::settings_ext::record_diag(
                        self,
                        "meeting",
                        &format!("end status=失败 err={err}"),
                        None,
                    );
                    self.meeting_error.set(err.clone());
                    if matches!(prev, Some(Activity::Mic | Activity::Saving))
                        && crate::recorder_overlay::take_stopped_from_overlay()
                    {
                        let prefs = self.prefs.get_untracked();
                        crate::indicator::show_notice(&prefs, &err);
                    }
                    self.message.set(err);
                } else {
                    crate::settings_ext::record_diag(
                        self,
                        "meeting",
                        "end status=已取消",
                        None,
                    );
                }
                return;
            }
            Update::Recorded(path, warning) => {
                crate::settings_ext::record_diag(
                    self,
                    "meeting",
                    &format!(
                        "complete duration_ms={} has_warning={}",
                        self.meeting_elapsed.get_untracked(),
                        !warning.is_empty()
                    ),
                    None,
                );
                self.meeting_state.set(None);
                self.meeting_status.set(String::new());
                if self.exiting.get() {
                    self.finish_exit();
                    return;
                }
                self.meeting_saved_path.set(Some(path.clone()));
                self.meeting_error.set(String::new());
                let from_overlay = crate::recorder_overlay::take_stopped_from_overlay();
                let skip_reason = meeting_auto_transcribe_skip_reason(
                    self.file_busy.get_untracked().is_some(),
                    self.prefs.with_untracked(|p| {
                        p.online_asr(Recognition::File)
                            .map(|v| v.is_some())
                            .map_err(str::to_owned)
                    }),
                    self.has_local_asr(Recognition::File),
                );
                let combined_warning = match (&warning, &skip_reason) {
                    (w, Some(reason)) if !w.is_empty() => format!("{w}；{reason}"),
                    (_, Some(reason)) => reason.clone(),
                    (w, None) => w.clone(),
                };
                self.meeting_warning.set(combined_warning.clone());
                let filename = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let saved_notice = if let Some(reason) = &skip_reason {
                    if !warning.is_empty() {
                        format!("录音已保存（{filename}），{warning}；{reason}")
                    } else {
                        format!("录音已保存（{filename}）；{reason}")
                    }
                } else if !warning.is_empty() {
                    format!("录音已保存（{filename}），{warning}")
                } else {
                    format!("录音已保存：{filename}")
                };
                if from_overlay {
                    let prefs = self.prefs.get_untracked();
                    crate::indicator::show_notice(&prefs, &saved_notice);
                }
                // 仅在无警告且将自动转写时切到转写页，有单轨失败或未自动识别提示时留在会议页方便用户查看。
                if combined_warning.is_empty()
                    && self.page.get_untracked() == Page::Transcript
                    && self.layout.get_untracked() == Layout::Pro
                    && self.tab.get_untracked() == 1
                {
                    self.tab.set(0);
                }
                if skip_reason.is_none() {
                    self.transcript_media.set(Some(path.clone()));
                    self.start(Page::Transcript, Source::File(path, Recognition::File));
                    if !warning.is_empty() {
                        self.message.set(warning);
                    }
                } else {
                    self.message.set(saved_notice);
                }
                return;
            }
            Update::LocalPreloaded(ms) => {
                self.tools.set_local_preload_ms(ms);
                return;
            }
            Update::Measured(row, round, sample) => {
                self.tools.measure(row, round, sample);
                return;
            }
            Update::BenchComplete(epoch, result, cancelled) => {
                if self.tools.is_current_bench(epoch) {
                    self.tools.complete_bench(self, result, cancelled);
                }
                return;
            }
            Update::DevSmartEvent(epoch, inner) => {
                if epoch != self.dev_smart_gen.get() {
                    return;
                }
                let Some((page, activity)) = self.busy.get_untracked() else {
                    return;
                };
                if page == Page::Developer {
                    self.receive_busy_event(page, activity, *inner);
                }
                return;
            }
            Update::FileEvent(epoch, page, inner) => {
                if epoch != self.file_gen.get() || self.file_busy.get_untracked() != Some(page) {
                    return;
                }
                self.receive_file_event(page, *inner);
                return;
            }
            other => {
                let Some((page, activity)) = self.busy.get_untracked() else {
                    return;
                };
                self.receive_busy_event(page, activity, other);
                return;
            }
        }
    }

    fn receive_busy_event(self, page: Page, activity: Activity, event: Update) {
        // 取消时识别末句、模型结果可能已排入 UI 队列。保留终止通知用于释放会话。
        let event = if self.cancelled() {
            match event {
                Update::Complete(_) if activity == Activity::File => {
                    Update::Complete(Err(if page == Page::Models {
                        "已取消对比"
                    } else {
                        "已取消转写"
                    }
                    .into()))
                }
                Update::Complete(Ok(text)) => {
                    if !text.trim().is_empty() && self.session_live_text.with(|s| s.trim().is_empty()) {
                        self.session_live_text.replace(text);
                    }
                    Update::Complete(Err("已取消处理".into()))
                }
                Update::IdleStopped { text } => {
                    if !text.trim().is_empty() && self.session_live_text.with(|s| s.trim().is_empty()) {
                        self.session_live_text.replace(text);
                    }
                    Update::Complete(Err("已取消处理".into()))
                }
                Update::Partial(_)
                | Update::Sentence(..)
                | Update::DictationAudioCheckpoint(_)
                | Update::Processing(_)
                | Update::LocalPreloaded(_)
                | Update::Measured(..)
                | Update::BenchComplete(..)
                | Update::DevSmartEvent(..)
                | Update::FileEvent(..)
                | Update::TracePhase(_)
                | Update::NextReplay
                | Update::ReplayMetrics(_) => return,
                _ if activity == Activity::File => return,
                other => other,
            }
        } else {
            event
        };
        let external_job = self.output.get_untracked().is_some();
        let external = !self.preview && external_job;
        let is_ask_capsule = matches!(
            self.output.get_untracked(),
            Some((_, crate::delivery::Origin::Assistant(2) | crate::delivery::Origin::DockAsk))
        ) || self.answer.with(|c| c.is_capsule());
        if external {
            let orb_active = crate::orb::is_session_active();
            match &event {
                Update::Complete(Ok(text)) => {
                    let fallback = self.external_clipboard_fallback.replace(false);
                    let fallback_reason = self.external_clipboard_reason.replace(None);
                    let auto_enter_failed = self.external_auto_enter_failed.replace(false);
                    let notice = self.external_notice.replace(None);
                    let custom_fallback_msg = fallback_reason
                        .as_deref()
                        .filter(|r| r.contains("辅助功能权限"));
                    if orb_active {
                        let auto_enter = self.prefs.with_untracked(|p| p.orb.auto_enter);
                        crate::orb::finish_session(
                            self,
                            &Ok(text.clone()),
                            false,
                            fallback,
                            auto_enter,
                            auto_enter_failed,
                        );
                        if let Some(msg) = notice.as_deref()
                            && !fallback
                            && !auto_enter_failed
                        {
                            let prefs = self.prefs.get_untracked();
                            crate::indicator::show_notice(&prefs, msg);
                        }
                    } else if is_ask_capsule {
                        if let Some(msg) = notice.as_deref() {
                            let prefs = self.prefs.get_untracked();
                            crate::indicator::show_notice(&prefs, msg);
                        }
                    } else if fallback {
                        if let Some(msg) = custom_fallback_msg {
                            crate::indicator::finish(Some(msg));
                        } else {
                            crate::indicator::finish_fallback();
                        }
                    } else {
                        crate::indicator::finish(notice.as_deref());
                    }
                }
                Update::Complete(Err(err)) => {
                    self.external_clipboard_fallback.replace(false);
                    self.external_clipboard_reason.replace(None);
                    self.external_auto_enter_failed.replace(false);
                    self.external_notice.replace(None);
                    let cancelled = self.cancelled() || err.starts_with("已取消");
                    let preserve_selection = self.session_preserve_selection.replace(false);
                    let effective_paste = self
                        .session_effective_paste
                        .replace(None)
                        .unwrap_or_else(|| self.prefs.with_untracked(|p| p.paste));
                    if orb_active && !cancelled && err == "没有识别到语音" {
                        // 空识别对齐主分支 dictation.rs:4509-4510：悬浮球切 Success 态 2000ms，不另弹通知窗。
                        crate::orb::finish_session(
                            self,
                            &Ok(String::new()),
                            false,
                            false,
                            false,
                            false,
                        );
                    } else {
                        let raw_available = page == Page::Dictation
                            && !cancelled
                            && !preserve_selection
                            && err != "没有识别到语音"
                            && !self.session_raw_text.with(|r| r.trim().is_empty());
                        if raw_available {
                            // 对齐主分支 dictation.rs::fail_with_raw_fallback：
                            // 智能处理失败且有原文时自动激活原窗口注入（遵从方案注入方式覆写），注入失败自动复制剪贴板。
                            let raw_text = self.session_raw_text.with(|r| r.clone());
                            let err_detail = err.clone();
                            let target = self.output.get_untracked().map(|(t, _)| t);
                            let prefs = self.prefs.get_untracked();
                            let history_enabled = prefs.history && prefs.save_history;
                            let is_orb = orb_active;
                            let orb_epoch = if is_orb {
                                crate::orb::current_session_epoch()
                            } else {
                                0
                            };
                            let ind_epoch = if !is_ask_capsule {
                                if !is_orb {
                                    crate::indicator::finish(None);
                                }
                                crate::indicator::current_epoch()
                            } else {
                                0
                            };
                            self.spawn_app(async move {
                                let text_for_inject = raw_text.clone();
                                let outcome = nsh_core::element::blocking(move || {
                                    crate::delivery::inject_raw_fallback(
                                        target,
                                        &text_for_inject,
                                        effective_paste,
                                    )
                                })
                                .await
                                .map_err(|e| e.to_string())
                                .and_then(|r| r);
                                if matches!(outcome, Ok(true) | Ok(false)) {
                                    crate::engine::play_end_cue(&prefs);
                                }
                                let (orb_phase, notice, toast_msg) = match outcome {
                                    Ok(true) => (
                                        sayit_overlay_core::orb::OrbPhase::Success,
                                        "智能处理失败，已注入原文",
                                        format!("智能处理失败，已注入原文：{err_detail}"),
                                    ),
                                    Ok(false) => (
                                        sayit_overlay_core::orb::OrbPhase::Fallback,
                                        "智能处理失败，原文已复制到剪贴板",
                                        format!("智能处理失败，原文已复制到剪贴板：{err_detail}"),
                                    ),
                                    Err(_) => (
                                        sayit_overlay_core::orb::OrbPhase::Error,
                                        if history_enabled {
                                            "智能处理失败，原文已保存在历史记录"
                                        } else {
                                            "智能处理失败，可点击复制原文"
                                        },
                                        if history_enabled {
                                            format!(
                                                "智能处理失败，原文已保存在历史记录：{err_detail}"
                                            )
                                        } else {
                                            format!("智能处理失败，未能注入原文：{err_detail}")
                                        },
                                    ),
                                };
                                if is_orb {
                                    crate::orb::finish_raw_fallback(
                                        self,
                                        orb_epoch,
                                        orb_phase,
                                        3500,
                                        (orb_phase == sayit_overlay_core::orb::OrbPhase::Error)
                                            .then(|| toast_msg.clone()),
                                    );
                                    crate::indicator::show_notice_if_epoch(
                                        &prefs, ind_epoch, notice,
                                    );
                                } else if !is_ask_capsule {
                                    crate::indicator::show_notice_if_epoch(
                                        &prefs, ind_epoch, notice,
                                    );
                                }
                                if !self.exiting.get() {
                                    self.show_smart_polish_fallback_toast(
                                        toast_msg,
                                        raw_text,
                                        history_enabled,
                                    );
                                }
                            });
                        } else if orb_active {
                            crate::orb::finish_session(
                                self,
                                &Err(err.clone()),
                                cancelled,
                                false,
                                false,
                                false,
                            );
                            if !cancelled {
                                let prefs = self.prefs.get_untracked();
                                crate::indicator::show_notice(&prefs, err);
                            }
                        } else if is_ask_capsule {
                            // 外部提问快捷键语音胶囊未调用 indicator::begin，此处直接通过通知胶囊提示错误，
                            // 既不误唤醒听写胶囊，也不吞掉识别失败原因。
                            if !cancelled {
                                let prefs = self.prefs.get_untracked();
                                crate::indicator::show_notice(&prefs, err);
                            }
                        } else {
                            let show =
                                !cancelled && !(page == Page::Dictation && err == "没有识别到语音");
                            crate::indicator::finish(show.then_some(err.as_str()));
                        }
                    }
                }
                Update::Assistant(_) => {
                    self.external_clipboard_fallback.replace(false);
                    self.external_clipboard_reason.replace(None);
                    self.external_notice.replace(None);
                    if orb_active {
                        crate::orb::finish_assistant_handoff(self);
                    } else if !is_ask_capsule {
                        crate::indicator::finish(None);
                    }
                }
                Update::IdleStopped { .. } => {}
                _ => {
                    if orb_active {
                        crate::orb::update_session(&event);
                    } else if !is_ask_capsule {
                        crate::indicator::update(page, &event);
                    }
                }
            }
        }
        let doc = if page == Page::Assistant {
            self.responses[self.job_tab.get()]
        } else if page == Page::Captions {
            if activity == Activity::Mic {
                self.live
            } else if self.job_tab.get() == 7 {
                self.align_captions
            } else {
                self.captions
            }
        } else {
            self.document(page)
        };
        match event {
            Update::SensitiveSession => {
                self.clear_session_staging(true);
                self.session_sensitive.replace(true);
            }
            Update::AutoEnterFailed => {
                self.external_auto_enter_failed.replace(true);
            }
            Update::RawRecognized(raw) => {
                self.session_raw_text.replace(raw.clone());
                if !raw.trim().is_empty() {
                    self.persist_staged_history("已识别", raw, None);
                }
            }
            Update::DictationProcessed(processed) => {
                if !processed.trim().is_empty() {
                    let trace = self.pending_smart_trace.with(|slot| slot.clone());
                    self.persist_staged_history("已处理", processed, trace);
                }
            }
            Update::RawFileFinals(finals) => {
                doc.recording.update(|r| {
                    r.raw_file_finals = finals;
                    r.export_suffix = None;
                    r.custom_script = false;
                });
            }
            Update::PreserveSelection => {
                self.session_preserve_selection.replace(true);
            }
            Update::EffectivePasteMode(paste) => {
                self.session_effective_paste.replace(Some(paste));
            }
            Update::Delivered(previous) => {
                if untracked(|| crate::delivery::Origin::Assistant(1).enabled(self)) {
                    self.previous.replace(previous);
                }
            }
            Update::ClipboardFallback(reason) => {
                crate::settings_ext::record_diag(
                    self,
                    "delivery",
                    &format!("clipboard_fallback reason={reason}"),
                    None,
                );
                self.external_clipboard_fallback.replace(true);
                self.external_clipboard_reason.replace(Some(reason));
            }
            Update::IdleStopped { text } => {
                let (target_app, target_app_candidates, was_assistant_ask) = {
                    let out = self.output.get_untracked();
                    let app = out
                        .and_then(|(target, _)| target.app_name())
                        .unwrap_or_default();
                    let cands = out
                        .map(|(target, _)| target.app_candidates())
                        .unwrap_or_default();
                    let is_ask = out.is_some_and(|(_, origin)| {
                        matches!(
                            origin,
                            crate::delivery::Origin::Assistant(2) | crate::delivery::Origin::DockAsk
                        )
                    });
                    self.output.set(None);
                    self.external_clipboard_fallback.replace(false);
                    self.external_notice.replace(None);
                    (app, cands, is_ask)
                };
                if self.session_sensitive.get()
                    || crate::context::has_sensitive_content(&text)
                    || target_app_candidates.iter().any(|cand| {
                        crate::context::sensitive(cand)
                            || self
                                .prefs
                                .with_untracked(|p| p.history_prefs.is_app_excluded(cand))
                    })
                {
                    self.tools.mark_sensitive();
                }
                self.tools.finish("已结束");
                self.live_caption.set(String::new());
                self.busy.set(None);
                self.status.set(String::new());
                self.partial.set(String::new());
                if page == Page::Dictation {
                    crate::gestures::resume_detection();
                }
                if was_assistant_ask || self.answer.with(|c| c.pending_voice()) {
                    self.answer.with(|c| c.cancel_voice_capsule(self));
                }
                if self.exiting.get() {
                    self.cues.with(Vec::clear);
                    self.finish_exit();
                    return;
                }
                let trimmed = text.trim().to_owned();
                let saved = if !trimmed.is_empty() {
                    self.remember_with_app(
                        "已识别",
                        trimmed.clone(),
                        target_app,
                        target_app_candidates,
                        external_job,
                        None,
                    )
                    .is_some()
                } else {
                    self.clear_session_staging(true);
                    false
                };
                self.cues.with(Vec::clear);
                let notice = if trimmed.is_empty() {
                    "两分钟没有识别到内容，已自动结束"
                } else if saved {
                    "两分钟没有识别到新内容，已自动结束，内容已存到历史记录"
                } else {
                    "两分钟没有识别到新内容，已自动结束"
                };
                crate::settings_ext::record_diag(
                    self,
                    "dictation",
                    &format!(
                        "idle_auto_stop chars={} saved={saved}",
                        trimmed.chars().count()
                    ),
                    None,
                );
                if external_job {
                    crate::gestures::resume_detection();
                    if external {
                        if crate::orb::is_session_active() {
                            crate::orb::finish_idle_stopped(self);
                            let prefs = self.prefs.get_untracked();
                            crate::indicator::show_notice(&prefs, notice);
                        } else {
                            crate::indicator::finish(Some(notice));
                        }
                    }
                    return;
                }
                self.message.set(notice.into());
                return;
            }
            Update::AskTargets {
                screen,
                insert,
                precaptured,
                screen_text,
            } => {
                if !self.exiting.get() && !self.cancelled() {
                    let mut candidates: Vec<String> = self
                        .output
                        .get_untracked()
                        .map(|(t, _)| t.app_candidates())
                        .unwrap_or_default();
                    for extra in [
                        insert.as_ref().map(|t| t.app_name.as_str()),
                        screen.as_ref().map(|t| t.app_name.as_str()),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let trimmed = extra.trim();
                        if !trimmed.is_empty() && !candidates.iter().any(|c| c == trimmed) {
                            candidates.push(trimmed.to_owned());
                        }
                    }
                    let app_name = insert
                        .as_ref()
                        .map(|t| t.app_name.clone())
                        .filter(|a| !a.trim().is_empty())
                        .or_else(|| screen.as_ref().map(|t| t.app_name.clone()))
                        .filter(|a| !a.trim().is_empty())
                        .or_else(|| candidates.first().cloned())
                        .unwrap_or_default();
                    let sensitive = self.session_sensitive.get()
                        || crate::context::sensitive(&app_name)
                        || candidates.iter().any(|c| crate::context::sensitive(c));
                    self.pending_ask_targets.replace(Some((
                        screen,
                        insert,
                        precaptured,
                        screen_text,
                        app_name,
                        candidates,
                        sensitive,
                    )));
                }
            }
            Update::Assistant(reply) => {
                use crate::engine::intent::AssistantOutput;
                self.cues.with(Vec::clear);
                let source_candidates = self
                    .output
                    .get_untracked()
                    .map(|(t, _)| t.app_candidates())
                    .unwrap_or_default();
                let source_app = self
                    .output
                    .get_untracked()
                    .and_then(|(t, _)| t.app_name())
                    .unwrap_or_default();
                let source_sensitive = self.session_sensitive.get()
                    || crate::context::sensitive(&source_app)
                    || source_candidates.iter().any(|c| {
                        crate::context::sensitive(c)
                            || self
                                .prefs
                                .with_untracked(|p| p.history_prefs.is_app_excluded(c))
                    });
                if source_sensitive {
                    self.tools.mark_sensitive();
                }
                self.tools.finish(match reply {
                    AssistantOutput::Definition(_)
                    | AssistantOutput::Ask(_)
                    | AssistantOutput::EditStream { .. }
                    | AssistantOutput::EditResult { .. } => "成功",
                    AssistantOutput::Review { .. } => "待确认",
                });
                self.busy.set(None);
                self.output.set(None);
                self.partial.set(String::new());
                self.status.set(String::new());
                if self.exiting.get() {
                    self.pending_ask_targets.replace(None);
                    self.flush_interrupted_dictation_on_exit();
                    self.finish_exit();
                    return;
                }
                if self.cancelled() {
                    self.pending_ask_targets.replace(None);
                    let live = self.session_live_text.replace(String::new());
                    let raw = self.session_raw_text.get();
                    let preserved = resolve_preserved_dictation_text(&raw, &live);
                    let has_audio = self.pending_dictation_audio.with(|b| !b.is_empty());
                    if !preserved.is_empty() || has_audio || self.session_history_id.get().is_some() {
                        let _ = self.remember_with_app(
                            "已取消",
                            preserved,
                            source_app,
                            source_candidates,
                            external_job,
                            None,
                        );
                    } else {
                        self.clear_session_staging(true);
                    }
                    return;
                }
                let staged_history_id = self.session_history_id.replace(None);
                let staged_wav = self.session_staged_wav.replace(None);
                match reply {
                    AssistantOutput::Ask(question) => {
                        self.discard_staged_history_and_wav(staged_history_id, staged_wav);
                        if self.pending_ask_targets.with(|t| t.is_none())
                            && (!source_app.is_empty()
                                || !source_candidates.is_empty()
                                || source_sensitive)
                        {
                            self.pending_ask_targets.replace(Some((
                                None,
                                None,
                                None,
                                None,
                                source_app,
                                source_candidates,
                                source_sensitive,
                            )));
                        }
                        self.external_ask_followup.replace(external_job);
                        self.start(Page::Assistant, Source::Text(Task::Ask, question));
                        return;
                    }
                    AssistantOutput::EditStream { selection, command } => {
                        self.answer.with(|chat| chat.hide_capsule_if_active());
                        if self.pending_ask_targets.with(|t| t.is_none())
                            && (!source_app.is_empty()
                                || !source_candidates.is_empty()
                                || source_sensitive)
                        {
                            self.pending_ask_targets.replace(Some((
                                None,
                                None,
                                None,
                                None,
                                source_app,
                                source_candidates,
                                source_sensitive,
                            )));
                        }
                        match self.answer.with(|chat| {
                            chat.open_readonly_edit(self, selection, command, staged_history_id)
                        }) {
                            Ok(prompt) => {
                                crate::answer::spawn_ask_for_active(
                                    self,
                                    self.prefs.get_untracked(),
                                    prompt,
                                );
                            }
                            Err(err) => {
                                self.discard_staged_history_and_wav(staged_history_id, staged_wav);
                                if external_job && !self.preview {
                                    let prefs = self.prefs.get_untracked();
                                    crate::indicator::show_notice(&prefs, &err);
                                } else {
                                    self.message.set(err);
                                }
                            }
                        }
                        return;
                    }
                    AssistantOutput::EditResult {
                        selection,
                        command,
                        text,
                    } => {
                        self.answer.with(|chat| chat.hide_capsule_if_active());
                        if self.pending_ask_targets.with(|t| t.is_none())
                            && (!source_app.is_empty()
                                || !source_candidates.is_empty()
                                || source_sensitive)
                        {
                            self.pending_ask_targets.replace(Some((
                                None,
                                None,
                                None,
                                None,
                                source_app,
                                source_candidates,
                                source_sensitive,
                            )));
                        }
                        self.responses[1].replace(text.clone());
                        if let Err(err) = self.answer.with(|chat| {
                            chat.open_edit_result(self, selection, command, text, staged_history_id)
                        }) {
                            self.discard_staged_history_and_wav(staged_history_id, staged_wav);
                            if external_job && !self.preview {
                                let prefs = self.prefs.get_untracked();
                                crate::indicator::show_notice(&prefs, &err);
                            } else {
                                self.message.set(err);
                            }
                        }
                        return;
                    }
                    AssistantOutput::Definition(answer) => {
                        self.discard_staged_history_and_wav(staged_history_id, staged_wav);
                        self.answer.with(|chat| chat.hide_capsule_if_active());
                        self.pending_ask_targets.replace(None);
                        self.responses[2].replace(answer.clone());
                        if self.answer.with(|chat| chat.definition(self, answer)) {
                            return;
                        }
                        if self.try_go(Page::Assistant) {
                            self.tab.set(2);
                            self.more.set(true);
                        }
                    }
                    AssistantOutput::Review { tab, text, command } => {
                        self.discard_staged_history_and_wav(staged_history_id, staged_wav);
                        self.answer.with(|chat| chat.hide_capsule_if_active());
                        if self.pending_input.get() || (tab == 1 && self.pending_command.get()) {
                            self.pending_ask_targets.replace(None);
                            self.message
                                .set("助手中已有未提交的内容，已保留原草稿并取消本次操作。".into());
                            crate::studio_window(self);
                            return;
                        }
                        let ask_targets = (tab == 2)
                            .then(|| self.pending_ask_targets.with(Option::take))
                            .flatten();
                        self.assistant_draft(text);
                        if let Some(targets) = ask_targets {
                            self.pending_ask_targets.replace(Some(targets));
                        }
                        self.composing.set(true);
                        if tab == 1 {
                            self.edit_command(command);
                        }
                        if self.try_go(Page::Assistant) {
                            self.tab.set(tab);
                            self.more.set(true);
                            self.message
                                .set("请检查草稿，文本尚未提交给助手模型。".into());
                        } else {
                            self.message.update(|msg| {
                                msg.push_str("；助手草稿已保留，文本尚未提交给助手模型。")
                            });
                        }
                    }
                }
                crate::studio_window(self);
            }
            Update::Interpret(turn, closed) => {
                if self.interpreting.recording.get() {
                    self.interpreting.receive(self, turn, closed)
                }
            }
            Update::Interpreted(record) => {
                if self.interpreting.recording.get() {
                    self.interpreting.finish(record)
                }
            }
            Update::Recording => {
                if self.interpreting.active.get_untracked() {
                    self.interpreting.starting.set(false);
                    self.interpreting.recording.replace(true);
                }
                self.busy.set(Some((page, Activity::Mic)));
                self.tools.recording();
                self.status.set(
                    if self.interpreting.active.get_untracked() {
                        "同声传译进行中"
                    } else if page == Page::Transcript {
                        "正在录制会议"
                    } else {
                        "正在录音"
                    }
                    .into(),
                );
            }
            Update::Saving
            | Update::MeetingRecording
            | Update::MeetingSaving
            | Update::MeetingNotice(_)
            | Update::MeetingFailed(_)
            | Update::MeetingLevel(..)
            | Update::Recorded(..) => {}
            Update::Notice(message) => {
                if external_job {
                    self.external_notice.replace(Some(message));
                    return;
                }
                if page == Page::Transcript
                    && matches!(activity, Activity::Preparing | Activity::Mic | Activity::Saving)
                {
                    self.meeting_warning.set(message.clone());
                }
                self.message.set(message);
            }
            Update::DictationAudio(pcm) => {
                self.pending_dictation_audio.replace(pcm);
            }
            Update::DictationAudioCheckpoint(pcm) => {
                if page == Page::Dictation && !pcm.is_empty() {
                    self.persist_audio_checkpoint(&pcm);
                }
            }
            Update::SmartTrace { input, raw_output } => {
                self.pending_smart_trace.replace(Some((input, raw_output)));
            }
            Update::ObserveDraft {
                target,
                field_runtime_id,
                prefix,
                suffix,
                injected,
            } => {
                self.pending_draft_observe
                    .replace(Some((target, field_runtime_id, prefix, suffix, injected)));
            }
            Update::ObservedDraftEdit { .. } => {}
            Update::CompareDuration(ms) => self.comparison.duration.set(ms),
            Update::Compared(model, event) => {
                if self.cancelled() && matches!(event, crate::engine::Compared::Error(_)) {
                    return;
                }
                self.comparison.receive(model, event);
            }
            Update::LocalPreloaded(ms) => self.tools.set_local_preload_ms(ms),
            Update::Measured(row, round, sample) => self.tools.measure(row, round, sample),
            Update::BenchComplete(epoch, result, cancelled) => {
                if self.tools.is_current_bench(epoch) {
                    self.tools.complete_bench(self, result, cancelled);
                }
            }
            Update::DevSmartEvent(..) | Update::FileEvent(..) => {}
            Update::ResetCaptionUtterance(next_utt) => {
                if page == Page::Captions && activity == Activity::Mic {
                    self.show_caption(|buffer| buffer.reset_partial_utterance(next_utt));
                }
            }
            Update::FileWaveform(peaks, duration) => {
                self.waveform.replace(peaks);
                self.elapsed.set(duration);
            }
            Update::TracePhase(label) => {
                self.tools.phase(label);
            }
            Update::ReplayMetrics(metrics) => {
                if self.developer.get_untracked() {
                    self.tools.record_replay_metrics(metrics);
                }
            }
            Update::NextReplay => {
                if self.developer.get_untracked() {
                    self.tools.finish("成功");
                    self.tools.begin(Page::Developer, false);
                }
            }
            Update::Status(label) => {
                if page == Page::Models && activity == Activity::Mic && label == "正在收尾…" {
                    self.busy.set(Some((Page::Models, Activity::Processing)));
                }
                self.status.set(label.into());
            }
            Update::Processing(stage) => {
                self.tools.stage(stage);
                self.stage.set(stage);
                self.busy.set(Some((page, Activity::Processing)));
                self.status.set(stage.status().into())
            }
            Update::Level(peak, time) => {
                if page == Page::Assistant && !self.interpreting.active.get_untracked() {
                    self.answer.with(|c| c.level(peak));
                }
                if activity == Activity::File && page != Page::Models {
                    self.waveform.with(|v| v.push(peak));
                }
                self.elapsed.set(time);
                self.peaks.update(|a| {
                    a.rotate_left(1);
                    a[31] = peak;
                });
            }
            Update::TranslationPartial(at, text, kind) => {
                if self.prefs.with_untracked(|p| p.style.translate) {
                    self.translation_error.set(false);
                    self.show_caption(|buffer| buffer.push_translation(at, text, kind, true));
                }
            }
            Update::Translation(at, text, kind) => {
                if self.prefs.with_untracked(|p| p.style.translate) {
                    self.translation_error.set(false);
                    self.show_caption(|buffer| buffer.push_translation(at, text, kind, false));
                }
            }
            Update::TranslationError(error) => {
                self.recent.with(|b| b.in_flight_translations.clear());
                self.translation_error.set(true);
                self.message.set(error);
            }
            Update::AnswerDelta { delta, notes } => {
                if !self.cancelled() {
                    self.answer.with(|c| c.append(Some(self), &delta, &notes));
                    self.partial.update(|s| s.push_str(&delta));
                }
            }
            Update::AnswerStep { id, title, active } => {
                if !self.cancelled() {
                    self.answer.with(|c| c.step(Some(self), id, title, active));
                }
            }
            Update::AnswerPermission {
                request_id,
                title,
                detail,
            } => {
                if !self.cancelled() {
                    self.answer
                        .with(|c| c.permission(self, request_id, title, detail));
                }
            }
            Update::AnswerAcpSession {
                session_id,
                cwd,
                permission_mode,
                allow_web,
            } => {
                if !self.cancelled() {
                    self.answer.with(|c| {
                        c.set_acp_session(crate::engine::AcpResumeInfo {
                            session_id,
                            cwd,
                            permission_mode,
                            allow_web,
                        })
                    });
                }
            }
            Update::Partial(text) => {
                if external
                    && !crate::orb::is_session_active()
                    && !self.answer.with(|c| c.is_capsule())
                {
                    let confirmed = if matches!(page, Page::Dictation | Page::Assistant) {
                        self.cues.with(|items| {
                            items
                                .iter()
                                .map(|c| c.text.as_str())
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                    } else {
                        String::new()
                    };
                    crate::indicator::text(&confirmed, &text);
                }
                if page == Page::Assistant {
                    let preview = self.cues.with(|items| {
                        if items.is_empty() {
                            text.clone()
                        } else {
                            let mut s = items
                                .iter()
                                .map(|c| c.text.as_str())
                                .collect::<Vec<_>>()
                                .join(" ");
                            if !text.is_empty() {
                                s.push(' ');
                                s.push_str(&text);
                            }
                            s
                        }
                    });
                    self.answer.with(|c| c.partial(&preview));
                }
                if page == Page::Captions && activity == Activity::Mic {
                    self.show_caption(|buffer| buffer.set_partial(text.clone()));
                }
                // 外部听写进行中不向主窗试说区泄漏实时部分文本（对齐主分支 inline_demo 隔离）。
                if !(external_job && page == Page::Dictation) {
                    self.partial.set(text.clone());
                }
                if page == Page::Dictation {
                    let combined = self
                        .cues
                        .with(|items| combine_live_dictation_text(items, &text));
                    if !combined.is_empty() {
                        self.session_live_text.replace(combined.clone());
                        let now = std::time::Instant::now();
                        let should_flush = self.session_live_saved_text.with(|prev| {
                            should_flush_live_partial(
                                self.session_live_saved_at.get(),
                                now,
                                prev,
                                &combined,
                            )
                        });
                        if should_flush {
                            self.persist_staged_history("已识别", combined.clone(), None);
                            self.session_live_saved_text.replace(combined);
                            self.session_live_saved_at.replace(Some(now));
                        }
                    }
                }
            }
            Update::Sentence(cue, _) if page == Page::Assistant => {
                self.cues.with(|v| v.push(cue));
                let confirmed = self.cues.with(|items| {
                    items
                        .iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                if external
                    && !crate::orb::is_session_active()
                    && !self.answer.with(|c| c.is_capsule())
                {
                    crate::indicator::text(&confirmed, "");
                }
                self.answer.with(|c| c.partial(&confirmed));
                self.partial.set(confirmed)
            }
            Update::Sentence(cue, words) => {
                self.partial.set(String::new());
                if !external_job {
                    if self.cues.with(|v| v.is_empty()) {
                        doc.replace(String::new());
                        let file_has_word_timing = page == Page::Transcript
                            && (!words.is_empty()
                                || self
                                    .prefs
                                    .with_untracked(|p| p.file_asr_supports_word_timing()));
                        doc.recording.update(|r| {
                            r.file = self.source_file.get();
                            r.has_alignment_timestamps = file_has_word_timing;
                        });
                    }
                    if page == Page::Captions && activity == Activity::Mic {
                        let replace_mode = self.prefs.with_untracked(|p| p.style.scroll == 0);
                        self.show_caption(|buffer| {
                            buffer.partial.clear();
                            buffer.push_final(cue.start, cue.end, cue.text.clone(), replace_mode);
                        });
                    }
                    doc.text.update(|text| {
                        if !text.is_empty() {
                            text.push(if page == Page::Dictation { ' ' } else { '\n' })
                        }
                        text.push_str(&cue.text);
                    });
                    if page == Page::Captions && activity == Activity::File {
                        doc.recording.update(|r| r.words.push(words));
                    }
                }
                self.cues.with(|v| v.push(cue));
                if page == Page::Dictation {
                    let confirmed = self
                        .cues
                        .with(|items| combine_live_dictation_text(items, ""));
                    if !confirmed.is_empty() {
                        self.session_live_text.replace(confirmed.clone());
                        self.persist_staged_history("已识别", confirmed.clone(), None);
                        self.session_live_saved_text.replace(confirmed);
                        self.session_live_saved_at
                            .replace(Some(std::time::Instant::now()));
                    }
                }
                if external && !crate::orb::is_session_active() {
                    let confirmed = self.cues.with(|items| {
                        items
                            .iter()
                            .map(|c| c.text.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    });
                    crate::indicator::text(&confirmed, "");
                }
            }
            Update::Complete(_) if self.exiting.get() => {
                self.flush_interrupted_dictation_on_exit();
                self.busy.set(None);
                self.finish_exit()
            }
            Update::Complete(result) if self.interpreting.active.get_untracked() => {
                self.interpreting.active.set(false);
                self.interpreting.starting.set(false);
                self.interpreting.recording.replace(false);
                self.interpreting.sync.set(false);
                self.tools
                    .finish(if result.is_ok() { "成功" } else { "失败" });
                self.floating.set(false);
                self.live_caption.set(String::new());
                self.translated.set(String::new());
                self.busy.set(None);
                self.status.set(String::new());
                if let Err(e) = result {
                    self.interpreting.last_error.set(e.clone());
                    self.message.set(e)
                }
            }
            Update::Complete(result) if page == Page::Models => {
                self.busy.set(None);
                self.status.set(String::new());
                if let Err(e) = result {
                    let cancelled = self.cancelled();
                    for model in self.prefs.get_untracked().comparison.models() {
                        self.comparison.fail_if_running(&model, &e, cancelled);
                    }
                    if !cancelled {
                        self.comparison.global_error.set(e.clone());
                        self.message.set(e)
                    }
                }
            }
            Update::Complete(result) => {
                let align = self
                    .align_file
                    .replace(None)
                    .filter(|_| result.is_ok() && self.cues.with(|v| !v.is_empty()));
                let cancelled = self.cancelled();
                let target_app_candidates: Vec<String> = self
                    .output
                    .get_untracked()
                    .map(|(target, _)| target.app_candidates())
                    .unwrap_or_default();
                let raw_cues_text = self.cues.with(|v| {
                    v.iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                let is_sensitive_run = self.session_sensitive.get()
                    || crate::context::has_sensitive_content(&raw_cues_text)
                    || result
                        .as_ref()
                        .is_ok_and(|txt| crate::context::has_sensitive_content(txt))
                    || target_app_candidates.iter().any(|cand| {
                        crate::context::sensitive(cand)
                            || self
                                .prefs
                                .with_untracked(|p| p.history_prefs.is_app_excluded(cand))
                    });
                if is_sensitive_run {
                    self.session_sensitive.replace(true);
                    if self.tools.tracking() {
                        self.tools.mark_sensitive();
                    }
                }
                if page == Page::Dictation && result.is_ok() && !cancelled && self.tools.tracking()
                {
                    if is_sensitive_run {
                        let scrubbed = "[敏感输入，未记录]".to_owned();
                        if let Some((target, _)) = self.output.get_untracked()
                            && let Some(app) = target.app_name()
                        {
                            self.tools.latest_app.set(app);
                        }
                        self.tools.record_llm_meta(
                            String::new(),
                            String::new(),
                            String::new(),
                            String::new(),
                            scrubbed.clone(),
                            scrubbed,
                        );
                    } else {
                        self.tools.latest.set(raw_cues_text.clone());
                        let app_name = self
                            .output
                            .get_untracked()
                            .and_then(|(target, _)| target.app_name())
                            .unwrap_or_default();
                        if !app_name.is_empty() {
                            self.tools.latest_app.set(app_name.clone());
                        }
                        let (model_lbl, provider_lbl, reasoning_lbl, sys_prompt) =
                            self.prefs.with_untracked(|p| match p.dictation_service() {
                                Some(svc) => (
                                    svc.model.clone(),
                                    svc.provider_id.clone().unwrap_or_else(|| {
                                        crate::services::service_adapter(svc).to_owned()
                                    }),
                                    svc.thinking.clone().unwrap_or_default(),
                                    crate::services::polish_prompt(p),
                                ),
                                None => (
                                    if let Some(extra_id) = p
                                        .selection
                                        .extra_local_polish_for(crate::services::DICTATION_POLISH)
                                        && let Some(extra) =
                                            crate::packs::find_installed_extra_pack(extra_id)
                                        && extra.kind() == crate::packs::ExtraPackKind::Polish
                                        && extra.mode(p) != crate::application::LocalModelMode::Off
                                    {
                                        extra.display_name()
                                    } else {
                                        p.selection.local_polish.label().to_owned()
                                    },
                                    "本地模型".to_owned(),
                                    String::new(),
                                    String::new(),
                                ),
                            });
                        let (trace_in, raw_out) = self
                            .pending_smart_trace
                            .with(|slot| slot.clone())
                            .unwrap_or_else(|| {
                                (
                                    raw_cues_text.clone(),
                                    result.as_ref().cloned().unwrap_or_default(),
                                )
                            });
                        let (actual_sys, actual_user) = if let Some((sys_part, usr_part)) =
                            trace_in
                                .strip_prefix("[System]\n")
                                .and_then(|rest| rest.split_once("\n\n[User]\n"))
                        {
                            (sys_part.to_owned(), usr_part.to_owned())
                        } else {
                            (sys_prompt, trace_in)
                        };
                        let screen_ctx = actual_user
                            .find("<screen_context>")
                            .and_then(|s_idx| {
                                let after = s_idx + "<screen_context>".len();
                                actual_user[after..]
                                    .find("</screen_context>")
                                    .map(|e_idx| actual_user[after..after + e_idx].trim().to_owned())
                            })
                            .unwrap_or_default();
                        self.tools.record_dictation_context(
                            raw_cues_text,
                            app_name,
                            screen_ctx,
                        );
                        self.tools.record_llm_meta(
                            model_lbl,
                            provider_lbl,
                            reasoning_lbl,
                            actual_sys,
                            actual_user,
                            raw_out,
                        );
                    }
                }
                if page == Page::Developer {
                    self.busy.set(None);
                    self.status.set(String::new());
                    self.tools.complete(self, result, cancelled);
                    return;
                }
                self.tools.finish(if cancelled {
                    "已取消"
                } else if result.is_ok() {
                    "成功"
                } else {
                    "失败"
                });
                if page == Page::Captions && activity == Activity::Mic {
                    self.recent.with(|buffer| buffer.flush_pending_partial());
                    self.floating.set(false);
                    self.live_caption.set(String::new());
                    self.translated.set(String::new());
                    self.translation_error.set(false);
                }
                self.busy.set(None);
                self.status.set(String::new());
                self.partial.set(String::new());
                if page == Page::Dictation {
                    crate::gestures::resume_detection();
                }
                let target_app = {
                    let external_output = self.output.get_untracked();
                    let app = external_output
                        .as_ref()
                        .and_then(|(target, _)| target.app_name())
                        .unwrap_or_default();
                    self.output.set(None);
                    app
                };
                if page == Page::Assistant {
                    if self.restart_answer.replace(false) && !self.exiting.get() {
                        let replacement = self.answer.with(|c| c.resume(self));
                        match replacement {
                            Ok(source) => self.start(Page::Assistant, source),
                            Err(e) => {
                                self.answer
                                    .with(|c| c.complete(self, &Err(e.clone()), false));
                                self.message.set(e);
                            }
                        }
                        return;
                    }
                    if self.trial.get_untracked().is_none()
                        && self.voice.get().is_none()
                        && self.answer.with(|c| c.owns_studio_busy())
                        && self.answer.with(|c| c.complete(self, &result, cancelled))
                    {
                        return;
                    }
                    self.answer.with(|c| c.hide_capsule_if_active());
                }
                if let Some(tab) = self.trial.get_untracked() {
                    self.trial.set(None);
                    match result {
                        Ok(text) => self.trials[tab].result.set(text),
                        Err(e) => self.message.set(format!("试运行失败：{e}")),
                    }
                    return;
                }
                if let Some(tab) = self.voice.replace(None) {
                    match result {
                        Ok(text) if tab == 1 => self.edit_command(text),
                        Ok(text) => self.assistant_draft(text),
                        Err(e) => self.message.set(e),
                    }
                    return;
                }
                if page == Page::Assistant && activity == Activity::Processing && result.is_err() {
                    self.edited_assistant();
                    if self.job_tab.get() == 1 {
                        self.pending_command
                            .replace(self.command.with_untracked(|c| !c.trim().is_empty()));
                    }
                }
                if let Some(before) = self.optimization.replace(None) {
                    let result = if cancelled {
                        Err("已取消字幕优化".into())
                    } else if before != doc.snapshot() {
                        Err("字幕已更改，请重新优化".into())
                    } else {
                        result
                    };
                    match result {
                        Ok(script) => self.run_alignment(script, Alignment::Model, false, None),
                        Err(e) => {
                            let _ = self.remember_with_app(
                                if cancelled { "已取消" } else { "失败" },
                                String::new(),
                                target_app,
                                target_app_candidates,
                                external_job,
                                (!cancelled).then(|| e.clone()),
                            );
                            self.message.set(e)
                        }
                    }
                    return;
                }
                match result {
                    Ok(text) => {
                        let diag_content = (!is_sensitive_run && !self.session_sensitive.get())
                            .then_some(text.as_str());
                        crate::settings_ext::record_diag(
                            self,
                            "task",
                            &format!(
                                "complete page={} chars={}",
                                page.name(),
                                text.chars().count()
                            ),
                            diag_content,
                        );
                        if !external_job {
                            if page == Page::Transcript && activity == Activity::Processing {
                                doc.recording.update(|r| r.summary = text.clone());
                            } else if page == Page::Assistant {
                                doc.replace(text.clone())
                            } else {
                                if page == Page::Captions && activity == Activity::Processing {
                                    doc.previous.set(Some(doc.snapshot()));
                                } else if page != Page::Dictation || !text.trim().is_empty() {
                                    doc.original.set(if page == Page::Dictation {
                                        doc.text.get_untracked()
                                    } else {
                                        text.clone()
                                    });
                                }
                                if page == Page::Dictation {
                                    let prefs = self.prefs.get_untracked();
                                    crate::engine::play_end_cue(&prefs);
                                    if !text.trim().is_empty() {
                                        doc.text.set(text.clone());
                                    }
                                } else {
                                    doc.text.set(text.clone());
                                }
                            }
                        }
                        if page == Page::Dictation && text.trim().is_empty() {
                            self.clear_session_staging(true);
                        } else if align.is_none() {
                            let _ = self.remember_with_app(
                                "已完成",
                                text,
                                target_app,
                                target_app_candidates,
                                external_job,
                                None,
                            );
                        } else {
                            self.clear_session_staging(false);
                        }
                    }
                    Err(e) => {
                        let status_kind =
                            if self.cancelled() || e.starts_with("已取消")
                            {
                                "已取消"
                            } else {
                                "失败"
                            };
                        crate::settings_ext::record_diag(
                            self,
                            "task",
                            &format!("end page={} status={status_kind} err={e}", page.name()),
                            None,
                        );
                        let preserve_sel = self.session_preserve_selection.replace(false);
                        self.session_effective_paste.replace(None);
                        let raw_snapshot = self.session_raw_text.get();
                        let live_snapshot = self.session_live_text.get();
                        let preserved_text = if page == Page::Dictation {
                            resolve_preserved_dictation_text(&raw_snapshot, &live_snapshot)
                        } else {
                            String::new()
                        };
                        let has_audio = self.pending_dictation_audio.with(|b| !b.is_empty());
                        let skip_history = page == Page::Dictation
                            && (e == "没有识别到语音"
                                || (status_kind == "已取消"
                                    && preserved_text.trim().is_empty()
                                    && !has_audio
                                    && self.session_history_id.get().is_none()));
                        if skip_history {
                            self.clear_session_staging(true);
                        } else {
                            let _ = self.remember_with_app(
                                status_kind,
                                preserved_text.clone(),
                                target_app,
                                target_app_candidates,
                                external_job,
                                (status_kind == "失败").then(|| e.clone()),
                            );
                        }
                        if !external_job {
                            if page == Page::Dictation
                                && status_kind == "失败"
                                && !preserve_sel
                                && !preserved_text.trim().is_empty()
                            {
                                doc.text.set(preserved_text.clone());
                                if !raw_snapshot.trim().is_empty() {
                                    self.show_smart_polish_fallback_toast(
                                        format!("智能处理失败，已保留原文：{e}"),
                                        preserved_text,
                                        false,
                                    );
                                } else {
                                    self.message.set(e);
                                }
                            } else {
                                if page == Page::Captions
                                    && activity == Activity::Mic
                                    && status_kind == "失败"
                                    && !self.foreground.get_untracked()
                                    && !self.preview
                                {
                                    let prefs = self.prefs.get_untracked();
                                    crate::indicator::show_notice(&prefs, &e);
                                }
                                self.message.set(e)
                            }
                        }
                    }
                }
                if activity != Activity::Processing
                    && matches!(page, Page::Transcript | Page::Captions)
                    && self.cues.with(|v| !v.is_empty())
                {
                    let cues = self.cues.replace(Vec::new());
                    doc.recording.update(|r| {
                        r.duration = self
                            .elapsed
                            .get_untracked()
                            .max(cues.last().map_or(0, |c| c.end));
                        r.peaks = self.waveform.replace(Vec::new());
                    });
                    doc.track.set(cues);
                    doc.revision.update(|n| *n = n.wrapping_add(1));
                    if let Some((script, use_align_doc)) = align {
                        self.run_alignment(script, Alignment::File, use_align_doc, None);
                    }
                } else {
                    self.cues.with(|v| v.clear());
                }
            }
        }
    }

    fn receive_file_event(self, page: Page, event: Update) {
        let cancelled = self.file_task.with(|t| t.cancel.load(Ordering::Acquire));
        let event = if cancelled {
            match event {
                Update::Complete(_) => Update::Complete(Err("已取消转写".into())),
                _ => return,
            }
        } else {
            event
        };
        let doc = if page == Page::Captions {
            self.caption_document(self.file_job_tab.get())
        } else {
            self.transcript
        };
        let staged_align = self.file_align.with(|v| v.is_some());
        match event {
            Update::Notice(msg) => self.message.set(msg),
            Update::RawFileFinals(finals) => {
                if staged_align {
                    self.file_raw_finals.replace(finals);
                } else {
                    doc.recording.update(|r| {
                        r.raw_file_finals = finals;
                        r.export_suffix = None;
                        r.custom_script = false;
                    });
                }
            }
            Update::Status(label) => self.file_status.set(label.into()),
            Update::Processing(stage) => self.file_status.set(stage.status().into()),
            Update::FileWaveform(peaks, duration) => {
                self.file_waveform.replace(peaks);
                self.file_elapsed.set(duration);
            }
            Update::Level(peak, time) => {
                self.file_waveform.with(|v| v.push(peak));
                self.file_elapsed.set(time);
            }
            Update::Sentence(cue, words) => {
                if staged_align {
                    self.file_words.with(|v| v.push(words));
                    self.file_cues.with(|v| v.push(cue));
                } else {
                    if self.file_cues.with(|v| v.is_empty()) {
                        doc.replace(String::new());
                        let file_has_word_timing = !words.is_empty()
                            || self
                                .prefs
                                .with_untracked(|p| p.file_asr_supports_word_timing());
                        doc.recording.update(|r| {
                            r.file = self.file_source.get();
                            r.has_alignment_timestamps = file_has_word_timing;
                        });
                    }
                    doc.text.update(|text| {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(&cue.text);
                    });
                    if page == Page::Captions {
                        doc.recording.update(|r| r.words.push(words));
                    }
                    self.file_cues.with(|v| v.push(cue));
                }
            }
            Update::Complete(result) => {
                let align = self.file_align.replace(None);
                if self.exiting.get() {
                    self.file_busy.set(None);
                    self.file_status.set(String::new());
                    self.file_cues.with(Vec::clear);
                    self.file_words.with(Vec::clear);
                    self.file_raw_finals.with(Vec::clear);
                    self.file_waveform.with(Vec::clear);
                    self.finish_exit();
                    return;
                }
                let ok = result.is_ok();
                let elapsed_ms = self
                    .file_started
                    .replace(None)
                    .map_or(0, |started| started.elapsed().as_millis());
                let cue_count = self.file_cues.with(|v| v.len());
                let mut completed_text = String::new();
                match result {
                    Ok(text) => {
                        crate::settings_ext::record_diag(
                            self,
                            "task",
                            &format!(
                                "complete page={} activity=File cues={cue_count} chars={} elapsed_ms={elapsed_ms}",
                                page.name(),
                                text.chars().count()
                            ),
                            None,
                        );
                        if staged_align {
                            completed_text = text;
                        } else if !text.is_empty() && self.file_cues.with(|v| v.is_empty()) {
                            doc.replace(text);
                            doc.recording.update(|r| {
                                r.file = self.file_source.get();
                                r.has_alignment_timestamps = false;
                            });
                        }
                    }
                    Err(e) => {
                        let status_kind = if cancelled { "已取消" } else { "失败" };
                        crate::settings_ext::record_diag(
                            self,
                            "task",
                            &format!(
                                "end page={} activity=File status={status_kind} elapsed_ms={elapsed_ms} err={e}",
                                page.name()
                            ),
                            None,
                        );
                        if !cancelled {
                            self.message.set(e);
                        }
                    }
                }
                if staged_align {
                    let cues = self.file_cues.replace(Vec::new());
                    let words = self.file_words.replace(Vec::new());
                    let raw_file_finals = self.file_raw_finals.replace(Vec::new());
                    let peaks = self.file_waveform.replace(Vec::new());
                    if ok && let Some((script, use_align_doc)) = align {
                        let asr_key = self.prefs.with_untracked(file_asr_cache_key);
                        if cues.is_empty() {
                            self.file_busy.set(None);
                            self.file_status.set(String::new());
                            if !completed_text.trim().is_empty() {
                                self.staged_align_asr.replace(Some(StagedFileAsr {
                                    cues: Vec::new(),
                                    words: Vec::new(),
                                    raw_file_finals: Vec::new(),
                                    peaks,
                                    duration: self.file_elapsed.get_untracked(),
                                    file: self.file_source.get(),
                                    has_alignment_timestamps: false,
                                    asr_key,
                                    plain_text: completed_text,
                                }));
                                self.message.set(
                                    "当前识别模型仅返回了纯文本，缺少时间戳无法完成文稿对齐；识别结果已保留，请切换支持时间戳的模型后重试"
                                        .into(),
                                );
                            } else {
                                self.message
                                    .set("未识别到可用于对齐的语音内容".into());
                            }
                        } else {
                            let duration = self
                                .file_elapsed
                                .get_untracked()
                                .max(cues.last().map_or(0, |c| c.end));
                            let has_alignment_timestamps = words.iter().any(|w| !w.is_empty())
                                || raw_file_finals.iter().any(|(_, w)| !w.is_empty())
                                || self
                                    .prefs
                                    .with_untracked(|p| p.file_asr_supports_word_timing());
                            let staged = StagedFileAsr {
                                cues,
                                words,
                                raw_file_finals,
                                peaks,
                                duration,
                                file: self.file_source.get(),
                                has_alignment_timestamps,
                                asr_key,
                                plain_text: completed_text,
                            };
                            self.staged_align_asr.replace(Some(staged.clone()));
                            self.run_alignment(script, Alignment::File, use_align_doc, Some(staged));
                        }
                    } else {
                        self.file_busy.set(None);
                        self.file_status.set(String::new());
                    }
                } else {
                    self.file_words.with(Vec::clear);
                    self.file_raw_finals.with(Vec::clear);
                    if self.file_cues.with(|v| !v.is_empty()) {
                        let cues = self.file_cues.replace(Vec::new());
                        doc.recording.update(|r| {
                            r.duration = self
                                .file_elapsed
                                .get_untracked()
                                .max(cues.last().map_or(0, |c| c.end));
                            r.peaks = self.file_waveform.replace(Vec::new());
                        });
                        doc.track.set(cues);
                        doc.revision.update(|n| *n = n.wrapping_add(1));
                        let is_shared_file_doc = page == Page::Transcript
                            || (page == Page::Captions && self.file_job_tab.get() == 0);
                        if ok && is_shared_file_doc {
                            self.sync_shared_file_document(page);
                        }
                    } else {
                        self.file_waveform.with(Vec::clear);
                    }
                    self.file_busy.set(None);
                    self.file_status.set(String::new());
                }
            }
            _ => {}
        }
    }

    fn remember(self, status: &'static str, text: String) {
        let _ = self.remember_with_app(status, text, String::new(), Vec::new(), false, None);
    }

    pub fn retry_history_injection(self, text: String, expected_app: String) {
        if self.preview || text.trim().is_empty() {
            return;
        }
        // 对齐主分支 history.rs:1642：历史记录重新输入固定走粘贴方式。
        let paste_mode = true;
        let win = nsh_core::element::desktop::current_window();
        win.hide();
        self.spawn_app(async move {
            let result = nsh_core::element::blocking(move || {
                crate::delivery::reinject_text(&text, paste_mode, &expected_app)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            match result {
                Ok(()) => {
                    let _ = self.message.try_set("已重新输入".into());
                }
                Err(err) => {
                    win.show();
                    let _ = self.message.try_set(err);
                }
            }
        });
    }

    fn persist_staged_history(
        self,
        status: &'static str,
        text: String,
        smart_trace: Option<(String, String)>,
    ) {
        if self.session_sensitive.get() || text.trim().is_empty() {
            return;
        }
        let kind = self.task_name.get();
        let dictation = kind == Page::Dictation.name();
        let selection_edit = kind == crate::engine::Task::Edit.usage();
        if !dictation && !selection_edit {
            return;
        }
        let (app_name, app_candidates) = self
            .output
            .get_untracked()
            .map(|(target, _)| (target.app_name().unwrap_or_default(), target.app_candidates()))
            .unwrap_or_default();
        if (!app_name.trim().is_empty() && crate::context::sensitive(&app_name))
            || app_candidates.iter().any(|c| crate::context::sensitive(c))
            || crate::context::has_sensitive_content(&text)
        {
            self.clear_session_staging(true);
            self.session_sensitive.replace(true);
            return;
        }
        let (allowed, persisted, save_audio, save_smart) = self.prefs.with_untracked(|p| {
            let excluded = p.history_prefs.is_app_excluded(&app_name)
                || app_candidates
                    .iter()
                    .any(|cand| p.history_prefs.is_app_excluded(cand));
            (
                p.history && p.save_history && !excluded,
                self.save_record.get() && p.save_history,
                p.history_prefs.save_audio,
                p.history_prefs.save_smart_input,
            )
        });
        if !allowed || (persisted && !self.history.is_writable_untracked()) {
            return;
        }
        let existing = self
            .session_history_id
            .get()
            .and_then(|id| self.history.find_record(id));
        let prev_wav = existing
            .as_ref()
            .map(|r| r.audio_file.clone())
            .filter(|s| !s.is_empty());
        let mut record = existing.unwrap_or_else(|| {
            let mut r = crate::history::Record::new(kind, status, text.clone());
            r.app_name = app_name.clone();
            r
        });
        record.status = status.into();
        if record.app_name.is_empty() {
            record.app_name = app_name;
        }
        if status == "已识别" {
            record.text = text;
            if dictation {
                record.spoken_ms = self.elapsed.get_untracked();
            }
        } else if status == "已处理" {
            let raw_src = self.session_raw_text.get();
            if !raw_src.is_empty() && raw_src != text {
                record.source = raw_src;
            }
            record.text = text;
            record.smart_processing_applied = true;
            if save_smart
                && let Some((input, raw_out)) = smart_trace
            {
                record.smart_input = input;
                record.smart_output = raw_out;
            }
        }
        let mut wrote_new_wav: Option<String> = None;
        if dictation && persisted && save_audio {
            let wav = self.pending_dictation_audio.with(|pcm| {
                (!pcm.is_empty())
                    .then(|| crate::history::save_history_wav(record.id, pcm))
                    .flatten()
            });
            if let Some(wav) = wav {
                record.audio_file = wav.clone();
                wrote_new_wav = Some(wav);
            }
        }
        let (saved_id, saved_ok) =
            self.history
                .upsert_record_with_status(record, persisted, self.message);
        if saved_ok {
            self.session_history_id.replace(Some(saved_id));
            if let Some(wav) = wrote_new_wav {
                self.pending_dictation_audio.with(Vec::clear);
                self.session_staged_wav.replace(Some(wav));
                self.session_audio_recovery_temp.replace(false);
            }
        } else if let Some(wav) = wrote_new_wav
            && prev_wav.as_deref() != Some(wav.as_str())
        {
            crate::history::delete_history_wav(&wav);
        }
    }

    pub fn retranscribe_history_record(self, id: uuid::Uuid, wav_name: String) {
        if self.preview
            || self.busy.get_untracked().is_some()
            || self.file_busy.get_untracked().is_some()
            || self.maintenance_busy_untracked().is_some()
            || self.history.retranscribing.get_untracked().is_some()
        {
            return;
        }
        let Some(path) = crate::history::history_wav_path(&wav_name) else {
            self.message.set("未找到该条记录的录音文件".into());
            return;
        };
        let settings = self.prefs.get_untracked();
        let credentials = crate::services::directory();
        let cue_dir = crate::cues::directory();
        let mic = self.input.get();
        self.history.retranscribing.set(Some(id));
        self.spawn_app(async move {
            let result = nsh_core::element::blocking(move || {
                Job::transcribe_saved_wav(settings, path, credentials, cue_dir, mic)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            let _ = self.history.retranscribing.try_set(None);
            self.finish_exit();
            match result {
                Ok(text) => {
                    if self.history.update(id, self.message, |r| {
                        r.text = text;
                        r.status = "已完成".into();
                        r.error.clear();
                    }) {
                        let _ = self.message.try_set("重新识别完成".into());
                    }
                }
                Err(err) => {
                    let _ = self.message.try_set(format!("重新识别失败：{err}"));
                }
            }
        });
    }

    fn persist_audio_checkpoint(self, pcm: &[i16]) {
        if self.session_sensitive.get() || pcm.is_empty() {
            return;
        }
        let kind = self.task_name.get();
        if kind != Page::Dictation.name() {
            return;
        }
        let (app_name, app_candidates) = self
            .output
            .get_untracked()
            .map(|(target, _)| (target.app_name().unwrap_or_default(), target.app_candidates()))
            .unwrap_or_default();
        if (!app_name.trim().is_empty() && crate::context::sensitive(&app_name))
            || app_candidates.iter().any(|c| crate::context::sensitive(c))
        {
            self.clear_session_staging(true);
            self.session_sensitive.replace(true);
            return;
        }
        let (allowed, persisted, save_audio) = self.prefs.with_untracked(|p| {
            let excluded = p.history_prefs.is_app_excluded(&app_name)
                || app_candidates
                    .iter()
                    .any(|cand| p.history_prefs.is_app_excluded(cand));
            (
                p.history && p.save_history && !excluded,
                self.save_record.get() && p.save_history,
                p.history_prefs.save_audio,
            )
        });
        if !allowed || !persisted || !self.history.is_writable_untracked() {
            return;
        }
        // 流式模型已落盘文字且用户未开启录音归档时，不再写临时音频。
        if !save_audio && !self.session_live_text.with(|s| s.trim().is_empty()) {
            return;
        }
        let existing = self
            .session_history_id
            .get()
            .and_then(|id| self.history.find_record(id));
        let prev_wav = existing
            .as_ref()
            .map(|r| r.audio_file.clone())
            .filter(|s| !s.is_empty());
        let mut record = existing.unwrap_or_else(|| {
            let mut r = crate::history::Record::new(kind, "已识别", String::new());
            r.app_name = app_name.clone();
            r
        });
        if record.app_name.is_empty() {
            record.app_name = app_name;
        }
        record.spoken_ms = self.elapsed.get_untracked();
        let wrote_new_wav = crate::history::save_history_wav(record.id, pcm);
        if let Some(ref wav) = wrote_new_wav {
            record.audio_file = wav.clone();
        }
        let (saved_id, saved_ok) =
            self.history
                .upsert_record_with_status(record, persisted, self.message);
        if saved_ok {
            self.session_history_id.replace(Some(saved_id));
            if let Some(wav) = wrote_new_wav {
                self.session_staged_wav.replace(Some(wav));
                if !save_audio {
                    self.session_audio_recovery_temp.replace(true);
                }
            }
        } else if let Some(wav) = wrote_new_wav
            && prev_wav.as_deref() != Some(wav.as_str())
        {
            crate::history::delete_history_wav(&wav);
        }
    }

    fn flush_interrupted_dictation_on_exit(self) {
        if self.session_sensitive.get() {
            self.clear_session_staging(true);
            return;
        }
        let is_dictation = self.task_name.get() == Page::Dictation.name();
        if !is_dictation {
            return;
        }
        let raw = self.session_raw_text.get();
        let live = self.session_live_text.get();
        let preserved = resolve_preserved_dictation_text(&raw, &live);
        let has_audio = self.pending_dictation_audio.with(|b| !b.is_empty());
        if preserved.is_empty() && !has_audio && self.session_history_id.get().is_none() {
            return;
        }
        let (target_app, target_candidates) = self
            .output
            .get_untracked()
            .map(|(target, _)| (target.app_name().unwrap_or_default(), target.app_candidates()))
            .unwrap_or_default();
        let external_job = self.output.get_untracked().is_some();
        let _ = self.remember_with_app(
            "失败",
            preserved,
            target_app,
            target_candidates,
            external_job,
            Some("上次任务因应用退出中断".into()),
        );
    }

    /// 统一清理会话暂存历史记录与已落盘 WAV，不依赖内存中能否查到记录，避免敏感录音或孤儿录音滞留磁盘。
    fn discard_staged_history_and_wav(
        self,
        staged_id: Option<uuid::Uuid>,
        staged_wav: Option<String>,
    ) {
        if let Some(id) = staged_id {
            let _ = self.history.remove_one(id, self.message);
        }
        if let Some(wav) = staged_wav {
            crate::history::delete_history_wav(&wav);
        } else if let Some(id) = staged_id {
            crate::history::delete_history_wav(&format!("{id}.wav"));
        }
    }

    fn clear_session_staging(self, remove_staged: bool) {
        self.session_sensitive.replace(false);
        let staged_id = self.session_history_id.replace(None);
        let staged_wav = self.session_staged_wav.replace(None);
        self.session_raw_text.replace(String::new());
        self.session_live_text.replace(String::new());
        self.session_live_saved_text.replace(String::new());
        self.session_live_saved_at.replace(None);
        self.session_audio_recovery_temp.replace(false);
        self.pending_dictation_audio.replace(Vec::new());
        self.pending_smart_trace.replace(None);
        self.pending_applied_rules.replace(Vec::new());
        self.pending_draft_observe.replace(None);
        if remove_staged {
            self.discard_staged_history_and_wav(staged_id, staged_wav);
        }
    }

    fn remember_with_app(
        self,
        status: &'static str,
        text: String,
        app_name: String,
        app_candidates: Vec<String>,
        external_job: bool,
        error: Option<String>,
    ) -> Option<uuid::Uuid> {
        let sensitive_session = self.session_sensitive.replace(false);
        let staged_id = self.session_history_id.replace(None);
        let staged_wav = self.session_staged_wav.replace(None);
        let captured_raw = self.session_raw_text.replace(String::new());
        let _captured_live = self.session_live_text.replace(String::new());
        self.session_live_saved_text.replace(String::new());
        self.session_live_saved_at.replace(None);
        let was_temp_recovery_audio = self.session_audio_recovery_temp.replace(false);
        let kind = self.task_name.get();
        let dictation = kind == Page::Dictation.name();
        let selection_edit = kind == crate::engine::Task::Edit.usage();
        let audio_pcm = self.pending_dictation_audio.replace(Vec::new());
        let smart_trace = self.pending_smart_trace.replace(None);
        let candidate_rules = self.pending_applied_rules.replace(Vec::new());
        let draft_obs = self.pending_draft_observe.replace(None);
        if sensitive_session {
            self.discard_staged_history_and_wav(staged_id, staged_wav);
            return None;
        }
        let session_raw = if dictation {
            let from_cues = self.cues.with(|items| {
                items
                    .iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            if !from_cues.is_empty() {
                from_cues
            } else if !external_job {
                self.draft.original.get_untracked()
            } else {
                String::new()
            }
        } else if selection_edit {
            captured_raw
        } else {
            String::new()
        };
        // 按最终处理输出文本和录音音频时长累计使用统计：与主分支对齐，仅在听写成功时累计。
        if dictation && status == "已完成" {
            let counted = if !text.trim().is_empty() {
                &text
            } else {
                &session_raw
            };
            self.history.record_usage(
                counted,
                self.elapsed.get_untracked(),
                self.can_save.get_untracked(),
            );
        }
        // 识别出本次确实命中的学习规则，刷新其 last_used_at 并绑定到记录以支持负反馈自动停用。
        let applied_rule_ids: Vec<uuid::Uuid> = if dictation && status == "已完成" {
            let mut ids = Vec::new();
            for (rid, before, after) in &candidate_rules {
                if !before.is_empty()
                    && !after.is_empty()
                    && session_raw.contains(before.as_str())
                    && text.contains(after.as_str())
                    && !ids.contains(rid)
                {
                    ids.push(*rid);
                }
            }
            if !ids.is_empty() {
                self.history.mark_rules_used(&ids, self.message);
            }
            ids
        } else {
            Vec::new()
        };
        let allowed = self.prefs.with_untracked(|p| {
            let excluded = p.history_prefs.is_app_excluded(&app_name)
                || app_candidates
                    .iter()
                    .any(|cand| p.history_prefs.is_app_excluded(cand));
            p.history && p.save_history && !excluded
        });
        if !allowed {
            self.discard_staged_history_and_wav(staged_id, staged_wav);
            return None;
        }
        let (
            persisted,
            retention_days,
            save_audio,
            save_smart,
            observe_edits,
            correction_learning,
            smart_applied,
        ) = self.prefs.with_untracked(|p| {
            (
                self.save_record.get() && p.save_history,
                p.history_prefs.retention_days,
                p.history_prefs.save_audio,
                p.history_prefs.save_smart_input,
                p.history_prefs.observe_edits,
                p.history_prefs.correction_learning,
                dictation
                    && p.polish
                    && (smart_trace.is_some()
                        || (!session_raw.is_empty() && session_raw != text)),
            )
        });
        let existing_prev = staged_id.and_then(|id| self.history.find_record(id));
        let existing_db_wav = existing_prev
            .as_ref()
            .map(|r| r.audio_file.clone())
            .filter(|s| !s.is_empty());
        let mut record = crate::history::Record::new(kind, status, text.clone());
        if let Some(existing_id) = staged_id {
            record.id = existing_id;
            if let Some(prev) = existing_prev {
                record.created_at = prev.created_at;
                record.audio_file = prev.audio_file;
                if record.text.trim().is_empty() && !prev.text.trim().is_empty() {
                    record.text = prev.text;
                }
                if record.source.is_empty() {
                    record.source = prev.source;
                }
                if record.smart_input.is_empty() {
                    record.smart_input = prev.smart_input;
                }
                if record.smart_output.is_empty() {
                    record.smart_output = prev.smart_output;
                }
            }
        }
        record.app_name = app_name.clone();
        if let Some(err) = error {
            record.error = err;
        }
        record.smart_processing_applied = smart_applied;
        record.applied_rule_ids = applied_rule_ids;
        let needs_recovery_audio =
            dictation && matches!(status, "失败" | "已取消") && record.text.trim().is_empty();
        let preserve_dictation_media = dictation
            && (matches!(status, "已完成" | "已识别")
                || (matches!(status, "失败" | "已取消")
                    && (!record.text.trim().is_empty()
                        || !audio_pcm.is_empty()
                        || !record.audio_file.is_empty())));
        let mut newly_written_wav: Option<String> = None;
        let mut temp_recovery_audio_to_delete: Option<String> = None;
        if preserve_dictation_media {
            record.spoken_ms = self.elapsed.get_untracked();
            if !session_raw.is_empty() && session_raw != record.text {
                record.source = session_raw.clone();
            }
            // 普通归档仅在库可写时落盘；唯一一份恢复录音即使写库失败也要落盘保底，避免口述内容永久丢失。
            let can_write_db = !persisted || self.history.is_writable_untracked();
            if persisted
                && ((save_audio && can_write_db) || needs_recovery_audio)
                && !audio_pcm.is_empty()
            {
                if let Some(wav) = crate::history::save_history_wav(record.id, &audio_pcm) {
                    record.audio_file = wav.clone();
                    newly_written_wav = Some(wav);
                }
            } else if !save_audio
                && !needs_recovery_audio
                && was_temp_recovery_audio
                && !record.audio_file.is_empty()
            {
                temp_recovery_audio_to_delete = Some(std::mem::take(&mut record.audio_file));
            }
            if status == "已完成"
                && save_smart
                && let Some((input, raw_out)) = smart_trace
            {
                record.smart_input = input;
                record.smart_output = raw_out;
            }
        } else if selection_edit && !session_raw.is_empty() && session_raw != record.text {
            record.source = session_raw.clone();
        }
        let edit_learn_source = (selection_edit
            && status == "已完成"
            && correction_learning
            && !session_raw.trim().is_empty()
            && session_raw != text)
            .then(|| session_raw.clone());
        let (record_id, saved_ok) = if staged_id.is_some() {
            self.history
                .upsert_record_with_status(record, persisted, self.message)
        } else {
            self.history.insert_with_retention_with_status(
                record,
                persisted,
                retention_days,
                self.message,
            )
        };
        if saved_ok {
            if let Some(wav) = temp_recovery_audio_to_delete {
                crate::history::delete_history_wav(&wav);
            }
        } else if needs_recovery_audio {
            if let Some(wav) = newly_written_wav.or(existing_db_wav).or(staged_wav) {
                self.message
                    .set(format!("历史保存失败，本次录音已保留：history-audio/{wav}"));
            }
        } else {
            if let Some(wav) = newly_written_wav
                && existing_db_wav.as_deref() != Some(wav.as_str())
            {
                crate::history::delete_history_wav(&wav);
            }
            if existing_db_wav.is_none()
                && let Some(wav) = staged_wav
            {
                crate::history::delete_history_wav(&wav);
            }
        }
        if !saved_ok {
            return None;
        }
        if let Some(before_edit) = edit_learn_source {
            self.history.record_selection_edit_learning(
                record_id,
                before_edit,
                text,
                app_name,
                persisted,
                self.message,
            );
        }
        if dictation && status == "已完成" && observe_edits {
            if let Some((target, field_runtime_id, prefix, suffix, injected)) = draft_obs {
                let epoch_arc = self.draft_observe_epoch.get();
                let next_epoch = epoch_arc.fetch_add(1, Ordering::AcqRel) + 1;
                let tx = self.draft_event_tx.get();
                crate::delivery::spawn_draft_observer(
                    epoch_arc,
                    next_epoch,
                    record_id,
                    target,
                    field_runtime_id,
                    prefix,
                    suffix,
                    injected,
                    tx,
                );
            }
        }
        Some(record_id)
    }

    pub fn transform(self, task: Task, source: Signal<String>) {
        self.transform_text(task, source.get_untracked())
    }

    pub fn transform_text(self, task: Task, text: String) {
        if let Some(msg) = self.maintenance_busy_untracked() {
            self.message.set(msg.into());
            return;
        }
        if self.busy.get_untracked().is_some()
            || self.file_busy.get_untracked() == Some(Page::Captions)
        {
            self.message.set("请先结束当前任务".into());
            return;
        }
        if text.trim().is_empty() {
            self.message.set("请先输入文本".into());
            return;
        }
        let tab = match task {
            Task::Translate => 0,
            Task::Edit => 1,
            Task::Ask => 2,
            Task::Polish => 4,
            Task::Summary => 5,
            Task::Optimize => return self.optimize(),
        };
        if !self.assistant_input(text.clone()) {
            return;
        }
        self.tab.set(tab);
        if !self.prefs.with_untracked(|p| p.uses_service(task)) {
            self.start(Page::Assistant, Source::Text(task, text));
        }
    }

    pub fn media(self, page: Page) -> Signal<Option<std::path::PathBuf>> {
        if page == Page::Models {
            self.comparison.file
        } else if page == Page::Captions
            && self.layout.get() == Layout::Pro
            && self.tab.get() == 7
        {
            self.align_media
        } else {
            self.transcript_media
        }
    }

    /// 将文件转写与音视频生成字幕的原始识别结果互相同步，切换两页时直接复用，避免重复计费。
    fn sync_shared_file_document(self, source_page: Page) {
        let (source_doc, target_page, target_doc) = match source_page {
            Page::Transcript => (self.transcript, Page::Captions, self.captions),
            Page::Captions => (self.captions, Page::Transcript, self.transcript),
            _ => return,
        };
        let rec = source_doc.recording.get_untracked();
        if rec.raw_file_finals.is_empty() {
            return;
        }
        let prefs = self.prefs.get_untracked();
        let Ok(rendered) =
            crate::application::format_file_cues(&rec.raw_file_finals, target_page, &prefs)
        else {
            return;
        };
        let mut cues = Vec::with_capacity(rendered.len());
        let mut words = Vec::with_capacity(rendered.len());
        for (c, w) in rendered {
            cues.push(c);
            words.push(w);
        }
        target_doc.replace_track(cues);
        target_doc.recording.set(Recording {
            words: if target_page == Page::Captions {
                words
            } else {
                Vec::new()
            },
            file: rec.file,
            peaks: rec.peaks,
            duration: rec.duration,
            raw_file_finals: rec.raw_file_finals,
            has_alignment_timestamps: rec.has_alignment_timestamps,
            ..Recording::default()
        });
    }

    /// 切换字幕排版参数或本地规则开关时，基于已保留的原始文件识别结果即时重排。
    pub fn reflow_file_documents(self) {
        let prefs = self.prefs.get_untracked();
        for (page, doc) in [
            (Page::Captions, self.captions),
            (Page::Transcript, self.transcript),
        ] {
            if self.page_locked_untracked(page) {
                continue;
            }
            let (raw, suffix, custom) = doc.recording.with_untracked(|r| {
                (r.raw_file_finals.clone(), r.export_suffix, r.custom_script)
            });
            let user_edited = doc.can_revert(false)
                || doc
                    .text
                    .with_untracked(|v| doc.original.with_untracked(|orig| orig != v));
            if raw.is_empty()
                || (page == Page::Captions && (suffix.is_some() || custom || user_edited))
            {
                continue;
            }
            match crate::application::format_file_cues(&raw, page, &prefs) {
                Ok(rendered) => {
                    let mut cues = Vec::with_capacity(rendered.len());
                    let mut words = Vec::with_capacity(rendered.len());
                    for (c, w) in rendered {
                        cues.push(c);
                        words.push(w);
                    }
                    doc.edit_track(cues);
                    if page == Page::Captions {
                        doc.recording.update(|r| r.words = words);
                    }
                }
                Err(e) => self.message.set(e),
            }
        }
    }

    pub fn finish_caption(self) -> bool {
        for doc in [self.imported, self.captions, self.align_captions] {
            if !doc.commit_cue(crate::application::Change::Save, self.message) {
                return false;
            }
            if doc.track.with_untracked(|v| !v.is_empty())
                && doc
                    .text
                    .with_untracked(|v| doc.original.with_untracked(|orig| orig != v))
            {
                match crate::application::edited_track(
                    &doc.track.get_untracked(),
                    &doc.text.get_untracked(),
                ) {
                    Ok(track) => doc.revise(track),
                    Err(e) => {
                        self.message.set(e);
                        return false;
                    }
                }
            }
        }
        true
    }
    pub fn offset(self, ms: i64) {
        if !self.finish_caption() {
            return;
        }
        let doc = self.imported;
        match crate::application::edited_track(&doc.track(), &doc.text.get_untracked()) {
            Ok(mut cues) => {
                let delta = crate::application::shift_track(&mut cues, ms);
                if delta == 0 {
                    self.message.set("已到达时间轴边界".into());
                    return;
                }
                doc.revise_at(cues, delta)
            }
            Err(e) => self.message.set(e),
        }
    }
    pub fn translate_track(self) {
        if !self.finish_caption() {
            return;
        }
        let source = self.captions.text.get_untracked();
        if source.lines().any(|v| v.trim().is_empty()) {
            self.message.set("请先移除空行".into());
            return;
        }
        self.start(Page::Captions, Source::Text(Task::Translate, source))
    }
    pub fn is_optimizing(self) -> bool {
        self.busy.get() == Some((Page::Captions, Activity::Processing))
            && self.optimization.with(|opt| opt.is_some())
    }

    pub fn cancel_optimization(self) {
        if self.busy.get_untracked() == Some((Page::Captions, Activity::Processing))
            && self.optimization.with(|opt| opt.is_some())
        {
            self.task
                .with(|task| task.cancel.store(true, Ordering::Release));
            self.stop();
        }
    }

    pub(crate) fn page_locked(self, page: Page) -> bool {
        page_interaction_locked(page, self.busy.get(), self.file_busy.get())
    }

    pub(crate) fn page_locked_untracked(self, page: Page) -> bool {
        page_interaction_locked(
            page,
            self.busy.get_untracked(),
            self.file_busy.get_untracked(),
        )
    }

    pub(crate) fn page_locked_try(self, page: Page) -> Option<bool> {
        Some(page_interaction_locked(
            page,
            self.busy.try_get()?,
            self.file_busy.try_get()?,
        ))
    }

    fn try_reuse_staged_align_asr(
        self,
        page: Page,
        cur_tab: usize,
        path: &std::path::Path,
        align_req: Option<(String, bool)>,
        asr_key: &str,
    ) -> bool {
        let Some((script, use_align_doc)) = align_req.filter(|_| page == Page::Captions) else {
            return false;
        };
        let cached = self.staged_align_asr.with(|slot| {
            slot.as_ref()
                .filter(|c| c.file.as_deref() == Some(path) && c.asr_key == asr_key)
                .cloned()
        });
        let Some(staged) = cached else {
            self.staged_align_asr.replace(None);
            return false;
        };
        if staged.cues.is_empty() {
            let msg = if staged.plain_text.trim().is_empty() {
                "未识别到可用于对齐的语音内容"
            } else {
                "当前识别模型仅返回了纯文本，缺少时间戳无法完成文稿对齐；识别结果已保留，请切换支持时间戳的模型后重试"
            };
            self.message.set(msg.into());
            return true;
        }
        self.file_job_tab.replace(cur_tab);
        self.file_source.replace(Some(path.to_path_buf()));
        self.run_alignment(script, Alignment::File, use_align_doc, Some(staged));
        true
    }

    pub fn media_file_issue(self, page: Page) -> Option<String> {
        let path = self.media(page).get()?;
        let model_id = if page == Page::Models {
            None
        } else {
            self.prefs.with(builtin_file_limit_model)
        };
        crate::engine::cloud::file_recognition_issue(&path, model_id.as_deref())
    }

    pub fn timed_subtitles(self) -> bool {
        self.captions.recording.with(|r| {
            r.words.iter().any(|v| !v.is_empty())
                || r.raw_file_finals.iter().any(|(_, w)| !w.is_empty())
        })
    }
    pub fn optimize(self) {
        let plan = self.optimize_plan.get_untracked();
        self.optimize_with_plan(plan);
    }

    pub fn optimize_with_plan(self, plan: crate::engine::SubtitleOptimizePlan) {
        if self.busy.get_untracked().is_some() || !self.finish_caption() {
            return;
        }
        let is_cloud = self.prefs.with_untracked(|p| p.uses_service(Task::Optimize));
        let plan = plan.for_model(is_cloud);
        if plan.selected_count() == 0 {
            self.message.set("请至少选择一项 AI 优化内容".into());
            return;
        }
        let doc = self.captions;
        let track = doc.track.get_untracked();
        if track.is_empty() {
            self.message.set("当前没有可优化的字幕".into());
            return;
        }
        if plan.needs_llm() && !self.assistant_ready(Task::Optimize) {
            self.message
                .set("请先在 AI 优化面板中选择可用的优化模型".into());
            return;
        }
        let edited_text = doc.text.get_untracked();
        let user_edited = doc.has_manual_edits()
            || doc.original.with_untracked(|orig| orig != &edited_text);
        let before = doc.snapshot();
        let (
            words,
            raw_file_finals,
            peaks,
            duration_ms,
            offset_ms,
            use_raw_timing,
            bilingual_layout,
        ) = doc.recording.with_untracked(|r| {
            (
                r.words.clone(),
                r.raw_file_finals.clone(),
                r.peaks.clone(),
                r.duration,
                r.offset_ms,
                should_reuse_raw_finals_for_optimize(r, user_edited),
                r.bilingual_layout,
            )
        });
        let (prefs, width, typography) = self.prefs.with_untracked(|p| {
            (
                p.clone(),
                p.line_width(),
                (!p.disable_caption_format).then(|| p.typography()),
            )
        });
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
        self.optimization.replace(Some(before.clone()));
        self.task.replace(ActiveTask {
            cancel: cancel.clone(),
            stop: Arc::default(),
            preempted: Arc::default(),
        });
        self.status.set("正在准备 AI 优化…".into());
        self.busy.set(Some((Page::Captions, Activity::Processing)));

        let started = std::time::Instant::now();
        let budget = crate::engine::resolve_optimize_budget(&prefs);
        crate::settings_ext::record_diag(
            self,
            "optimize",
            &format!(
                "start cues={} thinking={:?} ctx={} max_out={} chunk_chars={} translate_batch={} proofread={} timeline={} vision={} translate={} fillers={} pacing={} punct={}",
                track.len(),
                plan.thinking,
                budget.context_window,
                budget.max_output_tokens,
                budget.single_limit_chars,
                budget.translate_batch,
                plan.proofread,
                plan.timeline,
                plan.vision_check,
                plan.translate,
                plan.fillers,
                plan.pacing,
                plan.punctuation
            ),
            None,
        );

        let credentials = crate::services::directory();
        let (status_tx, mut status_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let input = crate::engine::SubtitleOptimizeInput {
            plan: plan.clone(),
            track,
            words,
            raw_file_finals,
            edited_text,
            user_edited,
            use_raw_timing,
            bilingual_layout,
            peaks,
            duration_ms,
            offset_ms,
            width,
            typography,
        };
        let cancel_worker = cancel.clone();
        self.spawn_app(async move {
            let status_task = spawn(async move {
                while let Some(msg) = status_rx.recv().await {
                    self.status.try_set(msg);
                }
            });
            let result = nsh_core::element::blocking(move || {
                crate::engine::run_subtitle_optimize_pipeline(
                    &prefs,
                    credentials,
                    input,
                    &cancel_worker,
                    move |msg| {
                        let _ = status_tx.send(msg.to_owned());
                    },
                )
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            drop(status_task);

            self.optimization.replace(None);
            self.busy.set(None);
            self.status.set(String::new());
            if self.exiting.get() {
                self.finish_exit();
                return;
            }
            let cancelled = cancel.load(Ordering::Acquire);
            let result = if cancelled {
                Err("已取消字幕优化".into())
            } else if before != doc.snapshot() {
                Err("字幕已更改，请重新优化".into())
            } else {
                result
            };
            match result {
                Ok(outcome) => {
                    let (changed_text, _) =
                        optimize_completion_summary(&before.track, &outcome.cues);
                    let orig_cues: Vec<(u64, u64, String)> = before
                        .track
                        .iter()
                        .map(|c| (c.start, c.end, c.text.replace('\u{2028}', " / ")))
                        .collect();
                    let changed_total = changed_text
                        .max(outcome.timeline_refined)
                        .max(outcome.pacing_adjusted);
                    crate::settings_ext::record_diag(
                        self,
                        "optimize",
                        &format!(
                            "complete cues={} text_changed={} timeline_refined={} pacing={} translated={} vision={} warning={} elapsed_ms={}",
                            outcome.cues.len(),
                            changed_text,
                            outcome.timeline_refined,
                            outcome.pacing_adjusted,
                            outcome.translated,
                            outcome.vision_used,
                            outcome.warning.as_deref().unwrap_or("none"),
                            started.elapsed().as_millis()
                        ),
                        None,
                    );
                    let after_len = outcome.cues.len();
                    let before_len = before.track.len();
                    let rebuilt_words = outcome.words;
                    let warning = outcome.warning;
                    doc.commit_track_snapshot(outcome.cues, |r| {
                        if let Some(next_words) = rebuilt_words {
                            r.words = next_words;
                        }
                        r.export_suffix = Some("_optimized");
                        if user_edited || outcome.translated {
                            r.custom_script = true;
                        }
                        if outcome.translated {
                            r.bilingual_layout = (plan.bilingual
                                != crate::engine::BilingualLayout::TranslationOnly)
                                .then_some(plan.bilingual);
                        } else if outcome.used_model_alignment {
                            r.bilingual_layout = None;
                        }
                        r.optimize_diff = Some(OptimizeDiff {
                            changed_cues: changed_text,
                            timeline_refined: outcome.timeline_refined,
                            pacing_adjusted: outcome.pacing_adjusted,
                            translated: outcome.translated,
                            orig_cues,
                        });
                    });
                    self.optimize_show_diff.set(false);
                    self.remember("已完成", doc.text.get_untracked());

                    let undo = if cfg!(target_os = "macos") {
                        "⌘Z"
                    } else {
                        "Ctrl+Z"
                    };
                    let mut parts = Vec::new();
                    if changed_text > 0 {
                        if before_len != after_len {
                            parts.push(format!("调整文案 {changed_text} 处（{before_len} → {after_len} 条）"));
                        } else {
                            parts.push(format!("优化文案 {changed_text} 条"));
                        }
                    }
                    if outcome.timeline_refined > 0 {
                        parts.push(format!("波形贴合 {} 条时间轴", outcome.timeline_refined));
                    }
                    if outcome.pacing_adjusted > 0 {
                        parts.push(format!("规范 {} 条节奏", outcome.pacing_adjusted));
                    }
                    if outcome.translated {
                        parts.push(format!(
                            "已译为{}",
                            crate::engine::optimize_target_lang_label(&plan.target_lang)
                        ));
                    }
                    let note = if let Some(warn) = warning {
                        if parts.is_empty() {
                            warn
                        } else {
                            format!("已完成{}；{warn}", parts.join("、"))
                        }
                    } else if parts.is_empty() && changed_total == 0 {
                        "AI 优化已完成：当前字幕无需调整".to_owned()
                    } else {
                        format!("AI 优化已完成：{}，可按 {undo} 撤销", parts.join("、"))
                    };
                    self.message.set(note);
                }
                Err(e) => {
                    let status_kind = if cancelled { "已取消" } else { "失败" };
                    crate::settings_ext::record_diag(
                        self,
                        "optimize",
                        &format!(
                            "end status={status_kind} elapsed_ms={} err={e}",
                            started.elapsed().as_millis()
                        ),
                        None,
                    );
                    self.remember(status_kind, String::new());
                    self.message.set(e);
                }
            }
        });
    }
    pub fn align(self) {
        if self.busy.get_untracked().is_none()
            && self.file_busy.get_untracked() != Some(Page::Captions)
            && self.finish_caption()
        {
            let use_align_doc =
                self.layout.get_untracked() == Layout::Pro && self.tab.get_untracked() == 7;
            self.run_alignment(
                self.script.get_untracked(),
                Alignment::Manual,
                use_align_doc,
                None,
            )
        }
    }
    fn run_alignment(
        self,
        script: String,
        origin: Alignment,
        use_align_doc: bool,
        staged: Option<StagedFileAsr>,
    ) {
        let doc = if use_align_doc && origin != Alignment::Model {
            self.align_captions
        } else {
            self.captions
        };
        let from_import =
            staged.is_none() && origin == Alignment::Manual && doc.track.with_untracked(Vec::is_empty);
        let input = if from_import { self.imported } else { doc };
        let user_edited = input.has_manual_edits();
        let before = input.snapshot();
        let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
        let in_file_lane = origin == Alignment::File;
        if in_file_lane {
            self.file_task.replace(ActiveTask {
                cancel: cancel.clone(),
                stop: Arc::default(),
                preempted: Arc::default(),
            });
            self.file_status.set("正在对齐文稿…".into());
            self.file_busy.set(Some(Page::Captions));
        } else {
            self.task.replace(ActiveTask {
                cancel: cancel.clone(),
                stop: Arc::default(),
                preempted: Arc::default(),
            });
            self.status.set("正在对齐文稿…".into());
            self.busy.set(Some((Page::Captions, Activity::Processing)));
        }
        let align_started = std::time::Instant::now();
        crate::settings_ext::record_diag(
            self,
            "alignment",
            &format!("start origin={origin:?} script_chars={}", script.chars().count()),
            None,
        );
        let has_staged = staged.is_some();
        self.spawn_app(async move {
            let source = before.clone();
            let staged_meta = staged.as_ref().map(|s| {
                (
                    s.file.clone(),
                    s.peaks.clone(),
                    s.duration,
                    s.raw_file_finals.clone(),
                    s.has_alignment_timestamps,
                )
            });
            let (width, typography) = self.prefs.with_untracked(|p| {
                (
                    p.line_width(),
                    (!p.disable_caption_format).then(|| p.typography()),
                )
            });
            let result = nsh_core::element::blocking(move || {
                let (source_track, source_words, source_text) = if let Some(staged) = staged {
                    if !staged.raw_file_finals.is_empty() {
                        let raw_track: Vec<Cue> = staged
                            .raw_file_finals
                            .iter()
                            .map(|(c, _)| c.clone())
                            .collect();
                        let raw_words: Vec<Vec<Cue>> = staged
                            .raw_file_finals
                            .iter()
                            .map(|(_, w)| w.clone())
                            .collect();
                        let raw_text = Document::track_text(&raw_track);
                        (raw_track, raw_words, raw_text)
                    } else {
                        let text = Document::track_text(&staged.cues);
                        (staged.cues, staged.words, text)
                    }
                } else {
                    // 文件刚识别完或尚未手动编辑/对齐时，优先直接复用未排版、未套规则的原始识别结果。
                    let use_raw_timing = match origin {
                        Alignment::File => !source.recording.raw_file_finals.is_empty(),
                        Alignment::Manual => {
                            !user_edited
                                && !source.recording.custom_script
                                && source.recording.export_suffix != Some("_aligned")
                                && !source.recording.raw_file_finals.is_empty()
                        }
                        Alignment::Model => {
                            should_reuse_raw_finals_for_optimize(&source.recording, user_edited)
                        }
                    };
                    if use_raw_timing {
                        let raw_track: Vec<Cue> = source
                            .recording
                            .raw_file_finals
                            .iter()
                            .map(|(c, _)| c.clone())
                            .collect();
                        let raw_words: Vec<Vec<Cue>> = source
                            .recording
                            .raw_file_finals
                            .iter()
                            .map(|(_, w)| w.clone())
                            .collect();
                        let raw_text = Document::track_text(&raw_track);
                        (raw_track, raw_words, raw_text)
                    } else {
                        (source.track, source.recording.words, source.text)
                    }
                };
                let aligned = crate::application::align_with_typography(
                    &source_track,
                    &source_words,
                    &source_text,
                    &script,
                    width,
                    typography.as_ref(),
                )?;
                let rebuilt_words = if source_words.iter().any(|v| !v.is_empty()) {
                    let rebuilt = crate::application::subtitle_lines::rebuild_cue_words(
                        &source_words,
                        &aligned[0].0,
                    );
                    if rebuilt.iter().any(|v| !v.is_empty()) {
                        rebuilt
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                Ok((aligned, rebuilt_words))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if in_file_lane {
                self.file_busy.set(None);
                self.file_status.set(String::new());
            } else {
                self.busy.set(None);
                self.status.set(String::new());
            }
            if self.exiting.get() {
                self.finish_exit();
                return;
            }
            let cancelled = cancel.load(Ordering::Acquire);
            let result = if cancelled {
                Err("已取消文稿对齐".into())
            } else if !has_staged && before != input.snapshot() {
                Err("字幕已更改，请重新对齐".into())
            } else {
                result
            };
            match result {
                Ok(([(exact, exact_meta), (corrected, corrected_meta)], rebuilt_words)) => {
                    if has_staged {
                        self.staged_align_asr.replace(None);
                    }
                    let (changed_cues, opt_note) = if origin == Alignment::Model {
                        let (changed, note) = optimize_completion_summary(&before.track, &exact);
                        (changed, Some(note))
                    } else {
                        (0, None)
                    };
                    crate::settings_ext::record_diag(
                        self,
                        "alignment",
                        &format!(
                            "complete origin={origin:?} cues={} changed={changed_cues} elapsed_ms={}",
                            exact.len(),
                            align_started.elapsed().as_millis()
                        ),
                        None,
                    );
                    let final_len = exact.len();
                    doc.commit_track_snapshot(exact, |r| {
                        if let Some((file, peaks, duration, raw_file_finals, has_ts)) = staged_meta
                        {
                            *r = Recording {
                                file,
                                peaks,
                                duration,
                                raw_file_finals,
                                has_alignment_timestamps: has_ts,
                                ..Recording::default()
                            };
                        } else if from_import {
                            *r = before.recording;
                            r.subtitle_file = None;
                        }
                        r.words = rebuilt_words;
                        r.export_suffix = Some(if origin == Alignment::Model {
                            "_optimized"
                        } else {
                            "_aligned"
                        });
                        if origin != Alignment::Model || user_edited {
                            r.custom_script = true;
                        }
                        r.alignment = (origin != Alignment::Model && !corrected.is_empty())
                            .then_some((0, corrected, exact_meta, corrected_meta, r.offset_ms));
                    });
                    if origin != Alignment::Manual {
                        self.remember("已完成", doc.text.get_untracked())
                    }
                    if let Some(note) = opt_note {
                        self.message.set(note);
                    } else if origin == Alignment::Manual {
                        self.message.set(format!("文稿对齐已完成（共 {final_len} 条字幕）"));
                    }
                }
                Err(e) => {
                    let status_kind = if cancelled { "已取消" } else { "失败" };
                    crate::settings_ext::record_diag(
                        self,
                        "alignment",
                        &format!(
                            "end origin={origin:?} status={status_kind} elapsed_ms={} err={e}",
                            align_started.elapsed().as_millis()
                        ),
                        None,
                    );
                    if origin != Alignment::Manual {
                        self.remember(status_kind, String::new());
                    }
                    let notice = if has_staged {
                        if cancelled {
                            "已取消文稿对齐，识别结果已保留，可直接重新对齐".into()
                        } else {
                            format!("{e}；识别结果已保留，可直接重新对齐")
                        }
                    } else {
                        e
                    };
                    self.message.set(notice)
                }
            }
        });
    }
    pub fn adjust_captions(self, action:crate::rules::Adjustment) {
        if self.page_locked_untracked(Page::Captions) {
            self.message.set("请先结束当前任务".into());
            return;
        }
        if !self.finish_caption(){return}
        let doc=self.caption_document(self.tab.get_untracked());
        let mut cues=doc.track();
        match self.prefs.with_untracked(|p|crate::rules::adjust(&mut cues,p,action)){
            Ok(note)=>{
                doc.revise(cues);
                self.message.set(note);
            }
            Err(e)=>self.message.set(e),
        }
    }
    /// 在工作台根作用域下启动异步任务，避免动态按钮重建或弹窗关闭销毁局部 `Owner` 时误取消后台任务。
    pub(crate) fn spawn_app<T: 'static>(
        self,
        future: impl std::future::Future<Output = T> + 'static,
    ) {
        let _ = self.owner.run(|| spawn(future));
    }

    pub fn link_media(self) {
        if !self.finish_caption() {
            return;
        }
        let doc = self.imported;
        let before = doc.snapshot();
        self.spawn_app(async move {
            let dialog = nsh_core::file_dialog::OpenDialog::files().filter(
                nsh_core::file_dialog::FileFilter::new(
                    "音视频文件",
                    crate::engine::cloud::SUPPORTED_MEDIA_EXTENSIONS,
                ),
            );
            let file = match pick_paths(dialog).await {
                Ok(Some(files)) => files.into_iter().next(),
                Ok(None) => None,
                Err(e) => {
                    self.message.set(e);
                    return;
                }
            };
            let Some(file) = file else { return };
            if !crate::engine::cloud::is_supported_media_extension(&file) {
                self.message
                    .set("不支持的文件格式，请选择常见音频或视频文件".into());
                return;
            }
            if std::fs::metadata(&file)
                .is_ok_and(|m| m.len() > crate::engine::cloud::MAX_MEDIA_FILE_BYTES)
            {
                self.message.set("音频文件体积不能超过 2 GB".into());
                return;
            }
            let result = nsh_core::element::blocking(move || {
                crate::engine::waveform(&file).map(|(peaks, duration)| (file, peaks, duration))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if self.page_locked_untracked(Page::Captions) || doc.snapshot() != before {
                self.message.set("字幕正在处理或已更改，请重新关联".into());
                return;
            }
            match result {
                Ok((file, peaks, duration)) => doc.recording.update(|r| {
                    r.file = Some(file);
                    r.peaks = peaks;
                    r.duration = duration;
                }),
                Err(e) => self.message.set(format!("关联音视频失败：{e}")),
            }
        });
    }
    pub fn import_captions(self) {
        use nsh_core::file_dialog::{FileFilter, OpenDialog};
        self.spawn_app(async move {
            let dialog = OpenDialog::files().filter(FileFilter::new("字幕文件", ["srt", "vtt"]));
            let files = match pick_paths(dialog).await {
                Ok(Some(files)) => files,
                Ok(None) => return,
                Err(e) => {
                    self.message.set(e);
                    return;
                }
            };
            let Some(file) = files.into_iter().next() else {
                return;
            };
            self.open_captions(file)
        });
    }
    pub fn open_captions(self, file: std::path::PathBuf) {
        if !self.finish_caption() {
            return;
        }
        if let Some(msg) = self.maintenance_busy_untracked() {
            self.message.set(msg.into());
            return;
        }
        if self.page_locked_untracked(Page::Captions) {
            self.message.set("请先结束当前任务".into());
            return;
        }
        if !file
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("srt") || s.eq_ignore_ascii_case("vtt"))
        {
            self.message.set("请导入 SRT 或 VTT 字幕文件".into());
            return;
        }
        let before = self.imported.snapshot();
        self.spawn_app(async move {
            let path = file.clone();
            let result = nsh_core::element::blocking(move || {
                std::fs::read_to_string(path)
                    .map_err(|e| format!("读取字幕失败：{e}"))
                    .and_then(|text| crate::application::parse_subtitles(&text))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v);
            if self.page_locked_untracked(Page::Captions) || self.imported.snapshot() != before {
                self.message.set("字幕正在处理或已更改，请重新导入".into());
                return;
            }
            match result {
                Ok(cues) => {
                    let paired = before.track.is_empty() && before.recording.file.is_some();
                    self.imported.replace_track(cues);
                    if paired {
                        self.imported.recording.set(before.recording);
                    }
                    self.imported
                        .recording
                        .update(|r| r.subtitle_file = Some(file));
                }
                Err(e) => self.message.set(e),
            }
        });
    }

    pub fn select_media(self, page: Page, path: std::path::PathBuf) {
        if let Some(msg) = self.maintenance_busy_untracked() {
            self.message.set(msg.into());
            return;
        }
        if page != Page::Models && self.page_locked_untracked(page) {
            self.message.set("请先结束当前任务".into());
            return;
        }
        if !crate::engine::cloud::is_supported_media_extension(&path) {
            self.message
                .set("不支持的文件格式，请选择常见音频或视频文件".into());
            return;
        }
        if std::fs::metadata(&path)
            .is_ok_and(|m| m.len() > crate::engine::cloud::MAX_MEDIA_FILE_BYTES)
        {
            self.message.set("音频文件体积不能超过 2 GB".into());
            return;
        }
        if page == Page::Models {
            if self.page_locked_untracked(Page::Models) {
                return;
            }
            self.comparison.clear();
        } else {
            let model_id = self.prefs.with_untracked(builtin_file_limit_model);
            if let Some(issue) =
                crate::engine::cloud::file_recognition_issue(&path, model_id.as_deref())
            {
                self.message.set(issue);
            }
            if page == Page::Captions
                && self
                    .staged_align_asr
                    .with(|slot| slot.as_ref().is_some_and(|c| c.file.as_deref() != Some(path.as_path())))
            {
                self.staged_align_asr.replace(None);
            }
        }
        self.media(page).set(Some(path))
    }

    pub fn file(self, page: Page) {
        if page != Page::Models && self.page_locked_untracked(page) {
            self.message.set("请先结束当前任务".into());
            return;
        }
        self.spawn_app(async move {
            let dialog = nsh_core::file_dialog::OpenDialog::files().filter(
                nsh_core::file_dialog::FileFilter::new(
                    "音视频文件",
                    crate::engine::cloud::SUPPORTED_MEDIA_EXTENSIONS,
                ),
            );
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        self.select_media(page, path)
                    }
                }
                Ok(None) => {}
                Err(e) => self.message.set(e),
            }
        });
    }

    pub fn save_captions(self) {
        if !self.finish_caption() {
            return;
        }
        if self.busy.get_untracked().is_some_and(|v| v.0 == Page::Captions)
            || self.file_busy.get_untracked() == Some(Page::Captions)
        {
            self.message.set("请在任务结束后保存".into());
            return;
        }
        let Some(path) = self
            .imported
            .recording
            .with_untracked(|r| r.subtitle_file.clone())
        else {
            return;
        };
        let format = if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("vtt"))
        {
            Export::Vtt
        } else {
            Export::Srt
        };
        let doc = self.imported;
        let text = doc.text.get_untracked();
        let speaker_names = doc.recording.with_untracked(|r| r.speaker_names.clone());
        let data = match doc.track.with_untracked(|cues| {
            crate::application::export_text_with_speakers(cues, &text, format, &speaker_names)
        }) {
            Ok(v) if !v.is_empty() => v,
            Ok(_) => {
                self.message.set("没有可保存的字幕内容".into());
                return;
            }
            Err(e) => {
                self.message.set(e);
                return;
            }
        };
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.spawn_app(async move {
            match nsh_core::element::blocking(move || std::fs::write(path, data)).await {
                Ok(Ok(())) => self.message.set(format!("已保存到 {name}")),
                Ok(Err(e)) => self.message.set(format!("保存失败：{e}")),
                Err(e) => self.message.set(format!("保存失败：{e}")),
            }
        });
    }
    pub fn has_live_captions(self) -> bool {
        self.live.text.with(|v| !v.is_empty())
            || self.live_caption.with(|v| !v.trim().is_empty())
            || self
                .recent
                .with(|b| !b.transcript.is_empty() || !b.partial.trim().is_empty())
    }
    pub fn clear_live_captions(self) {
        self.recent.with(|b| *b = CaptionBuffer::default());
        self.live.replace(String::new());
        self.live_caption.set(String::new());
        self.translated.set(String::new());
    }
    pub fn export_live_captions(self, format: Export) {
        let cues = self.recent.with(|buffer| {
            self.prefs
                .with_untracked(|p| buffer.export_cues(&p.style, &p.subtitle_filter))
        });
        if cues.is_empty() {
            self.message.set("当前没有可导出的实时字幕记录".into());
            return;
        }
        let edited = cues
            .iter()
            .map(|c| c.text.replace('\n', "\u{2028}"))
            .collect::<Vec<_>>()
            .join("\n");
        let data = match format {
            Export::Text => cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
            _ => match crate::application::export_text(&cues, &edited, format) {
                Ok(v) => v,
                Err(e) => {
                    self.message.set(e);
                    return;
                }
            },
        };
        let ext = match format {
            Export::Srt => "srt",
            Export::Vtt => "vtt",
            Export::Text => "txt",
            Export::Lrc => "lrc",
        };
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let prefix = crate::i18n::t("实时字幕");
        self.save_text(format!("{prefix}-{stamp}.{ext}"), data);
    }
    pub fn export(self, page: Page, format: Export) {
        let tab = self.tab.get_untracked();
        let is_pro_align =
            page == Page::Captions && self.layout.get_untracked() == Layout::Pro && tab == 7;
        let stem = match page {
            Page::Captions => {
                let imported_stem = (tab == 2)
                    .then(|| {
                        self.imported.recording.with_untracked(|r| {
                            r.subtitle_file.clone().or_else(|| r.file.clone())
                        })
                    })
                    .flatten()
                    .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()));
                imported_stem.or_else(|| {
                    let doc = if is_pro_align {
                        self.align_captions
                    } else {
                        self.captions
                    };
                    let doc_file = doc.recording.with_untracked(|r| r.file.clone());
                    let fallback = if is_pro_align {
                        self.align_media.get_untracked()
                    } else {
                        self.transcript_media.get_untracked()
                    };
                    doc_file
                        .or(fallback)
                        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                })
            }
            Page::Transcript => self
                .transcript
                .recording
                .with_untracked(|r| r.file.clone())
                .or_else(|| self.transcript_media.get_untracked())
                .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())),
            _ => None,
        }
        .filter(|s| !s.trim().is_empty());
        let (default_stem, ext) = match format {
            Export::Srt => ("字幕", "srt"),
            Export::Vtt => ("字幕", "vtt"),
            Export::Text => ("转写", "txt"),
            Export::Lrc => ("歌词", "lrc"),
        };
        let suffix = if page == Page::Captions && tab != 2 {
            let doc = if is_pro_align {
                self.align_captions
            } else {
                self.captions
            };
            doc.recording
                .with_untracked(|r| r.export_suffix)
                .unwrap_or("")
        } else {
            ""
        };
        let name = format!(
            "{}{suffix}.{ext}",
            stem.as_deref().unwrap_or(default_stem)
        );
        self.export_file(page, format, name);
    }
    fn export_file(self, page: Page, format: Export, name: String) {
        if page == Page::Captions && !self.finish_caption() {
            return;
        }
        if self.busy.get_untracked().is_some_and(|v| v.0 == page)
            || self.file_busy.get_untracked() == Some(page)
        {
            self.message.set("请在任务结束后导出".into());
            return;
        }
        let doc = self.document(page);
        let text = doc.text.get_untracked();
        let speaker_names = doc.recording.with_untracked(|r| r.speaker_names.clone());
        let track = doc.track;
        let data = {
            match track.with_untracked(|cues| {
                crate::application::export_text_with_speakers(cues, &text, format, &speaker_names)
            }) {
                Ok(v) => v,
                Err(e) => {
                    self.message.set(e);
                    return;
                }
            }
        };
        if data.is_empty() {
            self.message.set("请先转写音频".into());
            return;
        }
        self.save_text(name, data);
    }
    pub fn save_text(self, name: String, data: String) {
        self.spawn_app(async move {
            let mut dialog = nsh_core::file_dialog::SaveDialog::new().file_name(name.clone());
            if let Some((label, ext)) = save_dialog_filter_spec(&name) {
                dialog = dialog.filter(nsh_core::file_dialog::FileFilter::new(label, [ext]));
            }
            match pick_save_path(dialog).await {
                Ok(Some(path)) => {
                    match nsh_core::element::blocking(move || std::fs::write(path, data)).await {
                        Ok(Ok(())) => self.message.set("已导出".into()),
                        Ok(Err(e)) => self.message.set(format!("导出失败：{e}")),
                        Err(e) => self.message.set(format!("导出失败：{e}")),
                    }
                }
                Ok(None) => {}
                Err(e) => self.message.set(e),
            }
        });
    }
}

fn save_dialog_filter_spec(name: &str) -> Option<(&'static str, &'static str)> {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|s| s.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Some(("SRT 字幕", "srt")),
        "vtt" => Some(("WebVTT 字幕", "vtt")),
        "lrc" => Some(("LRC 歌词", "lrc")),
        "md" => Some(("Markdown 文档", "md")),
        "txt" => Some(("纯文本", "txt")),
        "json" => Some(("JSON 文件", "json")),
        _ => None,
    }
}

fn strip_data_dir_eq_arg(arg: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let bytes = arg.as_encoded_bytes();
    let prefix = b"--data-dir=";
    if bytes.len() > prefix.len() && &bytes[..prefix.len()] == prefix {
        // SAFETY: `prefix` 为纯 ASCII 且位于 `arg` 起始有效边界。
        let rest =
            unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(&bytes[prefix.len()..]) };
        let non_empty = rest
            .to_str()
            .map_or(!rest.is_empty(), |s| !s.trim().is_empty());
        non_empty.then(|| rest.to_os_string())
    } else {
        None
    }
}

fn is_sayit_package_arg(arg: &std::ffi::OsStr) -> bool {
    std::path::Path::new(arg)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("sayit"))
}

fn should_use_clean_relaunch(
    is_macos: bool,
    forced: bool,
    raw_args: &[std::ffi::OsString],
) -> bool {
    is_macos || forced || needs_clean_relaunch_args(raw_args)
}

fn emergency_exit_cleanup() {
    #[cfg(target_os = "macos")]
    crate::release_macos_instance_lock();
    crate::system_mute::restore_system_mute_if_active();
    #[cfg(windows)]
    crate::texture::shutdown();
    crate::history_db::release_cached_connection();
    crate::engine::cloud::acp_shutdown_daemon();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("sayit-emergency-llm-release".into())
        .spawn(move || {
            crate::engine::release_local_llm(None);
            let _ = done_tx.send(());
        });
    let _ = done_rx.recv_timeout(std::time::Duration::from_millis(400));
}

fn needs_clean_relaunch_args(args: &[std::ffi::OsString]) -> bool {
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--data-dir" {
            if iter
                .peek()
                .is_some_and(|next| !next.to_str().is_some_and(|s| s.starts_with("--")))
            {
                iter.next();
            }
            continue;
        }
        if strip_data_dir_eq_arg(arg).is_some() {
            continue;
        }
        if arg == "--autostarted" || arg == "--tray" || is_sayit_package_arg(arg) {
            return true;
        }
    }
    false
}

fn clean_relaunch_args(args: &[std::ffi::OsString]) -> Vec<std::ffi::OsString> {
    let mut data_dir: Option<std::ffi::OsString> = None;
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--data-dir" {
            if iter
                .peek()
                .is_some_and(|next| !next.to_str().is_some_and(|s| s.starts_with("--")))
            {
                let val = iter.next().unwrap();
                let non_empty = val
                    .to_str()
                    .map_or(!val.is_empty(), |s| !s.trim().is_empty());
                if non_empty {
                    data_dir = Some(val.clone());
                }
            }
        } else if let Some(val) = strip_data_dir_eq_arg(arg) {
            data_dir = Some(val);
        }
    }
    match data_dir {
        Some(dir) => vec![std::ffi::OsString::from("--data-dir"), dir],
        None => Vec::new(),
    }
}

#[cfg(any(target_os = "macos", test))]
fn macos_app_bundle(exe: &std::path::Path) -> Option<&std::path::Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app")
        .then_some(bundle)
}

#[cfg(any(target_os = "macos", test))]
fn macos_relaunch_program(
    exe: &std::path::Path,
    args: &[std::ffi::OsString],
) -> Vec<std::ffi::OsString> {
    if let Some(bundle) = macos_app_bundle(exe) {
        let mut program: Vec<std::ffi::OsString> = vec![
            std::ffi::OsString::from("/usr/bin/open"),
            std::ffi::OsString::from("-n"),
            bundle.as_os_str().to_os_string(),
        ];
        if !args.is_empty() {
            program.push(std::ffi::OsString::from("--args"));
            program.extend(args.iter().cloned());
        }
        return program;
    }
    std::iter::once(exe.as_os_str().to_os_string())
        .chain(args.iter().cloned())
        .collect()
}

fn spawn_clean_relaunch(args: &[std::ffi::OsString]) -> std::io::Result<()> {
    let exe = nsh_core::restart::program_path()?;
    let pid = std::process::id();
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new(&exe);
        c.args(args)
            .env(nsh_core::restart::WAIT_FOR_ENV, pid.to_string());
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let tries = nsh_core::restart::WAIT_LIMIT.as_millis() / 100;
        let script = format!(
            "i=0; while kill -0 \"$0\" 2>/dev/null && [ $i -lt {tries} ]; do sleep 0.1; i=$((i+1)); done; exec \"$@\""
        );
        let mut c = std::process::Command::new("/bin/sh");
        c.arg("-c")
            .arg(script)
            .arg(pid.to_string())
            .args(macos_relaunch_program(&exe, args));
        c.process_group(0);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    // NSH 在组件边界捕获 panic，必须在组件外核验断言确实执行到最后。
    #[test]
    fn background_standby_requires_an_explicit_global_entry_or_always_on() {
        use crate::application::MicHold;
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn StandbyProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.prefs.update(|p| {
                p.mic_hold = MicHold::Minute;
                p.shortcuts.0[0].key.clear();
            });
            assert_eq!(s.microphone().1, MicHold::Off);
            s.foreground.set(true);
            assert_eq!(s.microphone().1, MicHold::Minute);
            s.foreground.set(false);
            s.prefs.update(|p| p.shortcuts.0[0].key = "mod+shift+d".into());
            assert_eq!(s.microphone().1, MicHold::Minute);
            s.prefs.update(|p| p.shortcuts.0[0].key.clear());
            s.prefs
                .update(|p| p.assistant_keys[0] = "ctrl+shift+u".into());
            assert_eq!(s.microphone().1, MicHold::Off);
            s.prefs.update(|p| p.mic_hold = MicHold::Always);
            assert_eq!(s.microphone().1, MicHold::Always);
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<StandbyProbe>(|| ()));
        core.commit().expect("离屏待命策略");
        assert!(FINISHED.load(Ordering::Acquire), "离屏断言未执行完毕");
    }

    #[test]
    fn queued_processing_result_after_cancel_preserves_the_original_draft() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn DraftProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.prefs.update(|p| p.history = false);
            s.draft.replace("保留试说".into());
            s.busy.set(Some((Page::Dictation, Activity::Processing)));
            s.go(Page::Settings);
            s.stop();
            s.receive(Update::Complete(Ok("迟到的改写".into())));
            assert_eq!(s.draft.text.get_untracked(), "保留试说");
            assert!(s.busy.get_untracked().is_none());
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<DraftProbe>(|| ()));
        core.commit().expect("离屏取消");
        assert!(FINISHED.load(Ordering::Acquire), "离屏断言未执行完毕");
    }

    #[test]
    fn interpretation_keeps_its_own_result_across_page_changes() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn InterpretProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.responses[2].replace("示例答复".into());
            s.interpreting.active.set(true);
            s.interpreting.sync.set(true);
            s.floating.set(true);
            s.busy.set(Some((Page::Assistant, Activity::Mic)));
            s.job_tab.replace(3);
            let prior = crate::engine::interpreting::Turn::example("上次测试", "Example");
            s.interpreting.receive(s, prior, true);
            s.receive(Update::Interpreted(Arc::new(Default::default())));
            assert!(s.interpreting.copy().contains("上次测试"));
            s.voice_input(2);
            assert!(!s.task.with(|task| task.stop.requested()));
            s.receive(Update::Recording);
            assert!(crate::demo::caption_style(s).translate);
            s.go(Page::Settings);
            let turn = crate::engine::interpreting::Turn::example("测试", "Test");
            s.receive(Update::Interpret(turn, true));
            assert!(s.floating.get_untracked());
            assert_eq!(s.translated.get_untracked(), "Test");
            s.receive(Update::Complete(Ok(String::new())));
            assert!(!s.interpreting.active.get_untracked());
            assert!(s.busy.get_untracked().is_none());
            assert!(s.translated.get_untracked().is_empty());
            assert_eq!(s.responses[2].text.get_untracked(), "示例答复");
            assert!(s.responses[3].text.get_untracked().is_empty());
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<InterpretProbe>(|| ()));
        core.commit().expect("离屏同传");
        assert!(FINISHED.load(Ordering::Acquire), "离屏断言未执行完毕");
    }

    #[test]
    fn answer_replacement_rechecks_model_and_respects_explicit_stop() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn InterruptProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.prefs.update(|p| {
                p.execution = crate::application::ExecutionMode::Custom;
                p.services.push(crate::application::Service {
                    id: "example".into(),
                    endpoint: "https://example.org".into(),
                    model: "example".into(),
                    ..Default::default()
                });
                p.selection
                    .routes
                    .insert(Task::Ask.usage().into(), "example".into());
            });
            s.busy.set(Some((Page::Assistant, Activity::Processing)));
            s.answer.with(|c| c.manual(s, "测试问题", false).unwrap());
            s.interrupt_answer().unwrap();
            assert!(s.answer.with(|c| c.resume(s)).is_ok());
            s.prefs.update(|p| p.services[0].model = "another".into());
            // 切换问答模型后已有会话可自动沿用新模型继续，仅当无可用问答模型时才拦截。
            assert!(s.answer.with(|c| c.resume(s)).is_ok());
            s.prefs.update(|p| p.services.clear());
            assert!(s.answer.with(|c| c.resume(s)).is_err());
            s.stop();
            assert!(s.interrupt_answer().is_err());
            s.receive(Update::Complete(Ok("过期答复".into())));
            assert!(s.busy.get_untracked().is_none());
            assert!(s.responses[2].text.get_untracked().is_empty());
            assert!(!s.answer.with(|c| c.active()));
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<InterruptProbe>(|| ()));
        core.commit().expect("离屏助手");
        assert!(FINISHED.load(Ordering::Acquire), "离屏断言未执行完毕");
    }

    #[cfg(windows)]
    #[test]
    fn intent_draft_keeps_unsent_text_and_discards_the_capture_cues() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn DraftProbe() -> impl IntoElement {
            use crate::engine::intent::AssistantOutput;
            let s = Studio::new(false);
            let review = |text: &str| {
                s.busy.set(Some((Page::Dictation, Activity::Mic)));
                s.receive(Update::Sentence(
                    Cue {
                        start: 0,
                        end: 400,
                        text: "简化".into(),
                        speaker: None,
                    },
                    vec![],
                ));
                s.receive(Update::Assistant(AssistantOutput::Review {
                    tab: 1,
                    text: text.into(),
                    command: "简化".into(),
                }));
                assert!(s.cues.with(|v| v.is_empty()));
            };
            review("草稿");
            review("不应替换");
            assert_eq!(s.assistant.text.get_untracked(), "草稿");
            s.assistant.text.set(String::new());
            s.edited_assistant();
            s.edit_command(String::new());
            review("新选区");
            assert_eq!(s.assistant.text.get_untracked(), "新选区");
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<DraftProbe>(|| ()));
        core.commit().expect("渲染测试结果");
        assert!(FINISHED.load(Ordering::Acquire), "离屏断言未执行完毕");
    }

    #[test]
    fn mode_switch_keeps_the_active_assistant_result() {
        let mut memory = Default::default();
        assert_eq!(
            visit(
                &mut memory,
                (Page::Assistant, false),
                5,
                (Page::Assistant, true)
            ),
            5
        );
    }
    #[test]
    fn model_directory_keeps_sources_but_hides_comparison_in_simple_mode() {
        let mut memory = Default::default();
        let simple = (Page::Models, false);
        let pro = (Page::Models, true);
        assert_eq!(visit(&mut memory, simple, crate::plugins::TAB, pro), crate::plugins::TAB);
        assert_eq!(visit(&mut memory, pro, crate::provider::FIRST, simple), crate::provider::FIRST);
        assert_eq!(visit(&mut memory, pro, 3, simple), 0);
    }
    #[test]
    fn switching_modes_restores_each_directory_instead_of_reusing_an_index() {
        let mut memory = Default::default();
        let simple = (Page::Settings, false);
        let pro = (Page::Settings, true);
        assert_eq!(visit(&mut memory, simple, crate::panels::SIMPLE_SETTINGS_ABOUT, pro), 0);
        assert_eq!(
            visit(&mut memory, pro, 4, simple),
            crate::panels::SIMPLE_SETTINGS_ABOUT
        );
        assert_eq!(visit(&mut memory, simple, crate::panels::SIMPLE_SETTINGS_SOUND, pro), 4);
        assert_eq!(
            visit(&mut memory, pro, 0, simple),
            crate::panels::SIMPLE_SETTINGS_SOUND
        );
        // 简易模式下无对应页面的编号（如模型页占位的 2）不复用，回落到通用(0)。
        memory.insert(simple, crate::panels::SIMPLE_SETTINGS_MODELS);
        assert_eq!(visit(&mut memory, pro, 1, simple), 0);
    }
    #[test]
    fn delayed_translation_only_pairs_with_visible_originals() {
        let mut b = CaptionBuffer::default();
        let off = crate::application::local_rules_schema::SubtitleFilterConfig::default();
        CaptionBuffer::push(&mut b.completed, 0, "第一句".into());
        b.partial = "第二".into();
        CaptionBuffer::push(&mut b.translations, 0, "First".into());
        assert_eq!(b.visible(1, false, false, &off), ("第二".into(), String::new()));
        assert_eq!(b.visible(1, false, true, &off).1, "First");
        assert_eq!(b.visible(2, false, false, &off), ("第一句\n第二".into(), "First".into()));
        b.partial.clear();
        CaptionBuffer::push(&mut b.completed, 900, "第二句".into());
        assert!(b.visible(1, false, false, &off).1.is_empty());
        CaptionBuffer::push(&mut b.translations, 900, "Second".into());
        assert_eq!(b.visible(1, false, false, &off).1, "Second");

        // 并发译文乱序返回时按起点时间保序，且 partial 子句与定稿尾部合并且忽略过期话语子句。
        let mut c = CaptionBuffer::default();
        c.push_translation(
            1,
            "Clause one".into(),
            crate::engine::CaptionTranslationKind::Clause(0, 1),
            false,
        );
        c.push_final(1000, 1500, "子句一 尾部".into(), false);
        c.push_final(2000, 2500, "第二句".into(), false);
        c.push_translation(
            2000,
            "Second line".into(),
            crate::engine::CaptionTranslationKind::FinalFull,
            false,
        );
        c.push_translation(
            1000,
            "tail".into(),
            crate::engine::CaptionTranslationKind::FinalTail(0),
            false,
        );
        // 过期未登记话语纪元(99)的迟到子句必须被忽略
        c.push_translation(
            2,
            "Ghost".into(),
            crate::engine::CaptionTranslationKind::Clause(99, 2),
            false,
        );
        assert_eq!(
            c.visible(2, false, false, &off).1,
            "Clause one tail\nSecond line"
        );

        // 展示边界支持独立过滤原文/译文与流式防闪烁，且修改过滤配置可即时重算。
        let mut filter = crate::application::local_rules_schema::SubtitleFilterConfig {
            enabled: true,
            filter_original: true,
            filter_translation: false,
            mask_mode: "custom".into(),
            custom_mask: "[屏蔽]".into(),
            holdback_enabled: true,
            rules: crate::rules::parse_with("敏感词\nSecond", true, true).unwrap(),
        };
        b.completed.clear();
        b.translations.clear();
        CaptionBuffer::push(&mut b.completed, 0, "包含敏感词".into());
        CaptionBuffer::push(&mut b.translations, 0, "Second".into());
        b.partial = "敏感".into();
        assert_eq!(b.visible(2, false, false, &filter), ("包含[屏蔽]".into(), "Second".into()));
        filter.filter_translation = true;
        assert_eq!(b.visible(2, false, false, &filter), ("包含[屏蔽]".into(), "[屏蔽]".into()));
    }

    #[test]
    fn inserted_caption_stays_a_draft_and_undo_removes_only_that_row() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            let message = signal(String::new());
            let original = crate::application::parse_subtitles(
                "00:01.000 --> 00:02.000\n甲\n\n00:02.400 --> 00:03.000\n乙",
            )
            .unwrap();
            doc.replace_track(original.clone());
            doc.insert_below(0, message);
            assert!(!doc.commit_cue(crate::application::Change::Save, message));
            assert_eq!(doc.track(), original);
            doc.edit
                .update(|edit| edit.as_mut().unwrap().text = "新字幕".into());
            assert!(doc.commit_cue(crate::application::Change::Save, message));
            assert_eq!(
                doc.track()[1],
                Cue {
                    start: 2000,
                    end: 2400,
                    text: "新字幕".into(),
                    speaker: None,
                }
            );
            doc.revert(false);
            assert_eq!(doc.track(), original);
        });
        owner.dispose();
    }
    #[test]
    fn batch_actions_commit_unapplied_cue_edits_and_reject_invalid_times() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            let message = signal(String::new());
            doc.replace_track(vec![Cue {
                start: 10,
                end: 900,
                text: "原文".into(),
                speaker: None,
            }]);
            doc.edit.set(Some(CueEdit {
                insert: false,
                index: 0,
                start: "1100".into(),
                end: "900".into(),
                text: "校对稿".into(),
            }));
            assert!(!doc.commit_cue(crate::application::Change::Save, message));
            assert_eq!(doc.text.get(), "原文");
            doc.edit
                .update(|e| e.as_mut().unwrap().start = "100".into());
            assert!(doc.commit_cue(crate::application::Change::Save, message));
            assert_eq!(doc.text.get(), "校对稿");
            assert_eq!(doc.track()[0].start, 100);
            assert!(doc.edit.get().is_none());
        });
        owner.dispose();
    }
    #[test]
    fn alignment_switch_keeps_original_and_edits_on_both_tracks() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            let message = signal(String::new());
            let track = |text: &str| {
                vec![Cue {
                    start: 100,
                    end: 400,
                    text: text.into(),
                    speaker: None,
                }]
            };
            doc.replace_track(track("识别"));
            doc.edit_track(track("文稿"));
            doc.recording
                .update(|r| r.alignment = Some((0, track("修正"), vec![], vec![], 50)));
            doc.select_alignment(1, message);
            assert_eq!(doc.recording.get().offset_ms, 50);
            doc.text.set("修改".into());
            doc.select_alignment(0, message);
            assert_eq!(doc.text.get(), "文稿");
            assert_eq!(doc.recording.get().offset_ms, 0);
            doc.swap();
            assert_eq!(doc.text.get(), "识别");
            doc.swap();
            doc.select_alignment(1, message);
            assert_eq!(doc.text.get(), "修改");
            doc.edit.set(Some(CueEdit {
                insert: false,
                index: 0,
                start: "600".into(),
                end: "400".into(),
                text: "未保存".into(),
            }));
            doc.select_alignment(0, message);
            assert_eq!(doc.text.get(), "修改");
            assert!(doc.edit.get().is_some());
        });
        owner.dispose();
    }
    #[test]
    fn undoing_all_filler_cleanup_restores_the_entire_word_track(){
        let runtime=nsh_core::element::Runtime::default();
        let _guard=runtime.enter();
        let(owner,())=nsh_core::element::create_root(||{
            let doc=Document::new();
            let cue=Cue{start:0,end:800,text:"嗯".into(),speaker:None};
            doc.replace_track(vec![cue.clone()]);
            doc.recording.update(|r|r.words=vec![vec![cue.clone()]]);
            doc.revise(vec![]);
            assert!(doc.can_revert(false));
            doc.revert(false);
            assert_eq!(doc.recording.get().words,vec![vec![cue]]);
            doc.revert(true);
            assert!(doc.track().is_empty());
        });
        owner.dispose();
    }
    #[test]
    fn cue_undo_redo_restores_boundaries_words_and_offset() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            let original = crate::application::parse_subtitles(
                "00:00.000 --> 00:01.000\n甲\n\n00:01.000 --> 00:02.000\n乙",
            )
            .unwrap();
            doc.replace_track(original.clone());
            doc.recording
                .update(|r| r.words = original.iter().cloned().map(|c| vec![c]).collect());
            let mut shifted = original.clone();
            crate::application::shift_track(&mut shifted, 100);
            doc.revise_at(shifted.clone(), 100);
            doc.revise(shifted[..1].to_vec());
            doc.revert(false);
            doc.revert(false);
            assert_eq!(doc.track(), original);
            assert_eq!(doc.recording.get().offset_ms, 0);
            doc.revert(true);
            assert_eq!(doc.recording.get().words[1][0].start, 1100);
            doc.revise(shifted[1..].to_vec());
            assert!(!doc.can_revert(true));
        });
        owner.dispose();
    }
    #[test]
    fn switching_drafts_keeps_edits_and_the_matching_timeline() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            doc.replace("原句".into());
            doc.track.set(vec![Cue {
                start: 1000,
                end: 2000,
                text: "原句".into(),
                speaker: None,
            }]);
            doc.text.set("手改稿".into());
            doc.recording.update(|r| {
                r.file = Some("sample.wav".into());
                r.stars.insert(1000);
                r.summary = "纪要".into();
            });
            doc.replace("下一段".into());
            assert!(doc.track.with(|v| v.is_empty()));
            doc.swap();
            assert_eq!(doc.text.get(), "手改稿");
            assert!(doc.recording.with(|r| r.file.as_deref()
                == Some(std::path::Path::new("sample.wav"))
                && r.stars.contains(&1000)
                && r.summary == "纪要"));
            assert_eq!(doc.original.get(), "原句");
            assert_eq!(doc.track.with(|v| v[0].start), 1000);
            doc.swap();
            assert_eq!(doc.text.get(), "下一段");
            assert!(doc.recording.with(|r| *r == Recording::default()));
        });
        owner.dispose();
    }

    #[test]
    fn external_dictation_keeps_main_window_message_and_trial_draft_isolated() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn ExternalIsolationProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.draft.replace("试说区原草稿".into());
            let ext = crate::delivery::Target::for_test(9999, 0x1001);

            // 1. 外部听写流式分句、走剪贴板回退或携带运行期提示时，不得污染主窗红色横幅，也不得清空或覆盖试说区草稿。
            s.output.set(Some((ext, crate::delivery::Origin::Shortcut)));
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::Partial("正在说".into()));
            s.receive(Update::Sentence(
                Cue {
                    start: 0,
                    end: 600,
                    text: "第一句".into(),
                    speaker: None,
                },
                vec![],
            ));
            assert_eq!(s.draft.text.get_untracked(), "试说区原草稿");
            s.receive(Update::Notice("在线润色失败，已使用识别结果".into()));
            s.receive(Update::ClipboardFallback("当前焦点不在输入框内".into()));
            s.receive(Update::Complete(Ok("外部输入框结果".into())));
            assert_eq!(s.message.get_untracked(), "");
            assert_eq!(s.draft.text.get_untracked(), "试说区原草稿");

            // 5. 外部助手多句识别时累积预览而不被第二句覆盖。
            s.output
                .set(Some((ext, crate::delivery::Origin::Assistant(0))));
            s.busy.set(Some((Page::Assistant, Activity::Mic)));
            s.receive(Update::Sentence(
                Cue {
                    start: 0,
                    end: 400,
                    text: "第一句".into(),
                    speaker: None,
                },
                vec![],
            ));
            s.receive(Update::Sentence(
                Cue {
                    start: 400,
                    end: 800,
                    text: "第二句".into(),
                    speaker: None,
                },
                vec![],
            ));
            assert_eq!(s.partial.get_untracked(), "第一句 第二句");
            s.receive(Update::Complete(Ok("Translated".into())));

            // 6. 两分钟空闲自动结束不污染主窗草稿，且在外部触发时不挂主窗红条。
            s.output.set(Some((ext, crate::delivery::Origin::Shortcut)));
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::IdleStopped {
                text: "超时前说的话".into(),
            });
            assert!(s.busy.get_untracked().is_none());
            assert!(s.output.get_untracked().is_none());
            assert_eq!(s.draft.text.get_untracked(), "试说区原草稿");
            assert_eq!(s.message.get_untracked(), "");

            // 本地模式空闲自动结束提示到主窗。
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::IdleStopped {
                text: String::new(),
            });
            assert_eq!(s.message.get_untracked(), "两分钟没有识别到内容，已自动结束");
            s.message.set(String::new());

            // 7. 用户主动取消优先于并发到达的空闲停录事件：不弹出两分钟超时提示。
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.task.with(|t| t.cancel.store(true, Ordering::Release));
            s.receive(Update::IdleStopped {
                text: "取消后残留文本".into(),
            });
            assert!(s.busy.get_untracked().is_none());
            assert_eq!(s.message.get_untracked(), "已取消处理");
            s.task.with(|t| t.cancel.store(false, Ordering::Release));
            s.message.set(String::new());

            // 2. 外部听写未识别到语音时，同样只在悬浮胶囊提示，不在主窗口挂红条。
            s.output.set(Some((ext, crate::delivery::Origin::Shortcut)));
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::Complete(Err("没有识别到语音".into())));
            assert_eq!(s.message.get_untracked(), "");
            assert_eq!(s.draft.text.get_untracked(), "试说区原草稿");
            assert_eq!(
                crate::indicator::truncate_notice("没有识别到语音"),
                "未识别到内容"
            );

            // 3. 主窗口内部试说仍正常更新试说区与主窗提示。
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::Complete(Ok("窗口内试说结果".into())));
            assert_eq!(s.draft.text.get_untracked(), "窗口内试说结果");

            // 4. 主窗口停留在 tab=7（如专业模式输入法分区）时，外部助手提问仍绑定合法槽位且在未配置模型时不污染主窗红条。
            s.tab.set(7);
            s.output
                .set(Some((ext, crate::delivery::Origin::Assistant(2))));
            s.busy.set(Some((Page::Assistant, Activity::Mic)));
            s.receive(Update::Assistant(
                crate::engine::intent::AssistantOutput::Ask("这段代码做什么".into()),
            ));
            assert!(s.job_tab.get() < s.responses.len());
            assert_eq!(s.message.get_untracked(), "");

            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<ExternalIsolationProbe>(|| ()));
        core.commit().expect("离屏验证外部听写隔离");
        assert!(FINISHED.load(Ordering::Acquire));
    }

    #[test]
    fn caption_buffer_concatenates_continuation_translations_in_replace_mode() {
        let mut buf = CaptionBuffer::default();
        let filter = crate::application::local_rules_schema::SubtitleFilterConfig::default();
        buf.push_final(100, 900, "第一句".into(), true);
        buf.push_final(1400, 2100, "第二句".into(), true);
        buf.push_translation(
            100,
            "First sentence.".into(),
            crate::engine::CaptionTranslationKind::FinalFull,
            false,
        );
        buf.push_translation(
            1400,
            "Second sentence.".into(),
            crate::engine::CaptionTranslationKind::FinalFull,
            false,
        );
        let (orig, tr) = buf.visible(1, true, false, &filter);
        assert_eq!(orig, "第一句 第二句");
        assert_eq!(tr, "First sentence. Second sentence.");

        let (_, tr_only) = buf.visible(1, true, true, &filter);
        assert_eq!(tr_only, "First sentence. Second sentence.");
    }

    #[test]
    fn caption_buffer_replace_mode_uses_wall_clock_window_and_tail_cap() {
        let mut buf = CaptionBuffer::default();
        let filter = crate::application::local_rules_schema::SubtitleFilterConfig::default();
        let t0 = std::time::Instant::now();
        buf.push_final_at_wall(100, 900, "第一句".into(), true, t0);
        // 1 秒后开始新句 partial（在 2.5 秒续行窗口内）：保留前句并拼接进行中文字。
        let t1 = t0 + std::time::Duration::from_millis(1000);
        buf.set_partial_at_wall("第二句草稿".into(), t1);
        buf.push_translation(
            100,
            "First.".into(),
            crate::engine::CaptionTranslationKind::FinalFull,
            false,
        );
        buf.push_translation(
            1100,
            "Second draft".into(),
            crate::engine::CaptionTranslationKind::Clause(1, 0),
            true,
        );
        let (orig, tr) = buf.visible_at_wall(1, true, false, &filter, t1);
        assert_eq!(orig, "第一句 第二句草稿");
        assert_eq!(tr, "First. Second draft");
        let (_, tr_only) = buf.visible_at_wall(1, true, true, &filter, t1);
        assert_eq!(tr_only, "First. Second draft");

        // 超过 2.5 秒后切新句，不再拼接前句。
        let t2 = t0 + std::time::Duration::from_millis(3200);
        buf.set_partial_at_wall(String::new(), t2);
        buf.push_final_at_wall(4000, 4600, "新一段".into(), true, t2);
        let (orig_split, _) = buf.visible_at_wall(1, true, false, &filter, t2);
        assert_eq!(orig_split, "新一段");

        // 超长累计单行截尾上限为 1800 字符。
        let long_chunk = "测".repeat(1000);
        buf.push_final_at_wall(
            5000,
            5500,
            long_chunk.clone(),
            true,
            t2 + std::time::Duration::from_millis(200),
        );
        buf.push_final_at_wall(
            5600,
            6000,
            long_chunk,
            true,
            t2 + std::time::Duration::from_millis(400),
        );
        let (capped, _) = buf.visible_at_wall(
            1,
            true,
            false,
            &filter,
            t2 + std::time::Duration::from_millis(500),
        );
        assert!(capped.chars().count() <= 1800);
    }

    #[test]
    fn caption_buffer_reset_partial_utterance_keeps_subsequent_clauses_aligned() {
        let mut buf = CaptionBuffer::default();
        let filter = crate::application::local_rules_schema::SubtitleFilterConfig::default();
        // 第一句 partial 发出旧从句后前缀被流式 ASR 回改：引擎递增 utterance_id 并同步通知 CaptionBuffer。
        buf.push_translation(
            1,
            "stale clause".into(),
            crate::engine::CaptionTranslationKind::Clause(0, 1),
            false,
        );
        buf.reset_partial_utterance(1);
        buf.push_translation(
            1,
            "revised first clause,".into(),
            crate::engine::CaptionTranslationKind::Clause(1, 1),
            false,
        );
        buf.push_final(100, 900, "改写后第一句，尾句".into(), false);
        buf.push_translation(
            100,
            "tail one.".into(),
            crate::engine::CaptionTranslationKind::FinalTail(1),
            false,
        );
        // 下一句（utterance_id == 2）的多从句译文必须正常命中 current_utterance_id，不再永久错位丢失。
        buf.push_translation(
            1,
            "second sentence clause,".into(),
            crate::engine::CaptionTranslationKind::Clause(2, 1),
            false,
        );
        buf.push_final(1200, 2000, "第二句从句，第二句尾巴".into(), false);
        buf.push_translation(
            1200,
            "tail two.".into(),
            crate::engine::CaptionTranslationKind::FinalTail(2),
            false,
        );
        let (_, tr) = buf.visible(4, false, false, &filter);
        assert!(tr.contains("revised first clause, tail one."), "tr={tr}");
        assert!(!tr.contains("stale clause"), "tr={tr}");
        assert!(tr.contains("second sentence clause, tail two."), "tr={tr}");
    }

    #[test]
    fn caption_buffer_bilingual_scroll_caps_translation_lines_and_clears_stale_translations() {
        let mut buf = CaptionBuffer::default();
        let filter = crate::application::local_rules_schema::SubtitleFilterConfig::default();
        buf.push_final(100, 500, "第一句".into(), false);
        buf.push_translation(
            100,
            "Line one".into(),
            crate::engine::CaptionTranslationKind::FinalFull,
            false,
        );
        buf.push_final(600, 1000, "第二句".into(), false);
        buf.push_translation(
            600,
            "Line two".into(),
            crate::engine::CaptionTranslationKind::FinalFull,
            false,
        );
        // 正在说第三句的 partial 子句译文到达时，双语 2 行滚动模式不得溢出成 3 行。
        let next_utt = buf.current_utterance_id;
        buf.push_translation(
            1100,
            "Draft three".into(),
            crate::engine::CaptionTranslationKind::Clause(next_utt, 0),
            true,
        );
        let (_, tr) = buf.visible(2, false, false, &filter);
        let tr_lines: Vec<&str> = tr.lines().collect();
        assert_eq!(tr_lines, vec!["Line two", "Draft three"]);

        // 切换翻译开关或语言对时清空旧译文，同时保留已识别原文。
        buf.clear_translations();
        let (orig_after, tr_after) = buf.visible(2, false, false, &filter);
        assert_eq!(orig_after, "第一句\n第二句");
        assert!(tr_after.is_empty());
    }

    #[test]
    fn live_dictation_helpers_combine_throttle_and_preserve_text() {
        let cues = vec![
            Cue {
                start: 0,
                end: 1000,
                text: "第一句".into(),
                speaker: None,
            },
            Cue {
                start: 1000,
                end: 2000,
                text: "  ".into(),
                speaker: None,
            },
        ];
        assert_eq!(combine_live_dictation_text(&cues, "正在说"), "第一句 正在说");
        assert_eq!(combine_live_dictation_text(&cues, "  "), "第一句");
        assert_eq!(combine_live_dictation_text(&[], "测试片段"), "测试片段");

        let t0 = std::time::Instant::now();
        assert!(!should_flush_live_partial(None, t0, "", "   "));
        assert!(should_flush_live_partial(None, t0, "", "你好"));
        assert!(!should_flush_live_partial(
            Some(t0),
            t0 + std::time::Duration::from_millis(500),
            "你好",
            "你好世界"
        ));
        assert!(!should_flush_live_partial(
            Some(t0),
            t0 + std::time::Duration::from_millis(1200),
            "你好",
            " 你好 "
        ));
        assert!(should_flush_live_partial(
            Some(t0),
            t0 + std::time::Duration::from_millis(1000),
            "你好",
            "你好世界"
        ));

        assert_eq!(resolve_preserved_dictation_text(" 完整原文 ", "草稿"), "完整原文");
        assert_eq!(resolve_preserved_dictation_text("  ", " 实时识别内容 "), "实时识别内容");
    }

    #[test]
    fn live_dictation_stages_in_place_preserves_cancel_and_respects_sensitive() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn LiveHistoryProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.prefs.update(|p| {
                p.history = true;
                p.save_history = true;
            });

            // 1. 实时听写边说边落盘（Partial + Sentence 原地更新同一条），用户主动取消后仍保留记录。
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.task_name.replace(Page::Dictation.name());
            s.save_record.replace(false);
            s.receive_busy_event(
                Page::Dictation,
                Activity::Mic,
                Update::Partial("正在说第一句".into()),
            );
            let after_partial = s.history.items.get_untracked();
            assert_eq!(after_partial.len(), 1);
            assert_eq!(after_partial[0].status, "已识别");
            assert_eq!(after_partial[0].text, "正在说第一句");
            let staged_id = after_partial[0].id;

            s.receive_busy_event(
                Page::Dictation,
                Activity::Mic,
                Update::Sentence(
                    Cue {
                        start: 0,
                        end: 1500,
                        text: "第一句完成".into(),
                        speaker: None,
                    },
                    Vec::new(),
                ),
            );
            let after_sentence = s.history.items.get_untracked();
            assert_eq!(after_sentence.len(), 1);
            assert_eq!(after_sentence[0].id, staged_id);
            assert_eq!(after_sentence[0].text, "第一句完成");

            s.task.with(|t| t.cancel.store(true, Ordering::Release));
            s.receive_busy_event(
                Page::Dictation,
                Activity::Mic,
                Update::Complete(Err("已取消".into())),
            );
            let after_cancel = s.history.items.get_untracked();
            assert_eq!(after_cancel.len(), 1);
            assert_eq!(after_cancel[0].id, staged_id);
            assert_eq!(after_cancel[0].status, "已取消");
            assert_eq!(after_cancel[0].text, "第一句完成");
            assert!(after_cancel[0].error.is_empty());

            // 2. 敏感会话标记触发后，立即清除已暂存的实时记录，不留痕迹。
            s.task.with(|t| t.cancel.store(false, Ordering::Release));
            s.cues.with(Vec::clear);
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.task_name.replace(Page::Dictation.name());
            s.receive_busy_event(
                Page::Dictation,
                Activity::Mic,
                Update::Partial("临时内容".into()),
            );
            assert_eq!(s.history.items.get_untracked().len(), 2);
            s.receive_busy_event(
                Page::Dictation,
                Activity::Mic,
                Update::SensitiveSession,
            );
            assert_eq!(s.history.items.get_untracked().len(), 1);
            s.receive_busy_event(
                Page::Dictation,
                Activity::Mic,
                Update::Partial("敏感会话后续不应落盘".into()),
            );
            assert_eq!(s.history.items.get_untracked().len(), 1);

            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<LiveHistoryProbe>(|| ()));
        core.commit().expect("实时听写历史落盘");
        assert!(FINISHED.load(Ordering::Acquire), "实时听写历史断言未执行完毕");
    }

    #[test]
    fn meeting_auto_transcribe_skip_reason_reports_specific_causes() {
        assert_eq!(
            meeting_auto_transcribe_skip_reason(true, Ok(true), true).as_deref(),
            Some("已有转写或文稿对齐在进行，未自动识别")
        );
        assert_eq!(
            meeting_auto_transcribe_skip_reason(false, Ok(true), false),
            None
        );
        assert_eq!(
            meeting_auto_transcribe_skip_reason(false, Ok(false), true),
            None
        );
        assert_eq!(
            meeting_auto_transcribe_skip_reason(false, Ok(false), false).as_deref(),
            Some("未配置可用的录音识别模型，未自动识别")
        );
        assert_eq!(
            meeting_auto_transcribe_skip_reason(false, Err("缺少 API Key".into()), false)
                .as_deref(),
            Some("未自动识别：缺少 API Key")
        );
    }

    #[test]
    fn shared_file_media_and_recognition_results_sync_between_transcript_and_captions() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn SharedFileProbe() -> impl IntoElement {
            let s = Studio::new(false);
            let audio = std::path::PathBuf::from("meeting-sample.ogg");
            let align_audio = std::path::PathBuf::from("script-sample.wav");

            // 转写与音视频生成字幕（tab 0）共享所选媒体文件，专业模式文稿对齐（tab 7）保持独立。
            s.layout.set(Layout::Pro);
            s.tab.set(0);
            s.media(Page::Transcript).set(Some(audio.clone()));
            assert_eq!(s.media(Page::Captions).get_untracked(), Some(audio.clone()));
            s.tab.set(7);
            assert_eq!(s.media(Page::Captions).get_untracked(), None);
            s.media(Page::Captions).set(Some(align_audio.clone()));
            assert_eq!(s.media(Page::Transcript).get_untracked(), Some(audio.clone()));
            s.tab.set(0);

            // 在录音转写页完成识别后，字幕页自动同步排版结果、词级时间戳、波形与原始句段。
            let cue = Cue {
                start: 0,
                end: 1800,
                text: "大家好欢迎使用说吧".into(),
                speaker: Some("1".into()),
            };
            let words = vec![
                Cue {
                    start: 0,
                    end: 600,
                    text: "大家好".into(),
                    speaker: None,
                },
                Cue {
                    start: 600,
                    end: 1800,
                    text: "欢迎使用说吧".into(),
                    speaker: None,
                },
            ];
            s.file_source.replace(Some(audio.clone()));
            s.file_job_tab.replace(0);
            s.file_busy.set(Some(Page::Transcript));
            s.receive_file_event(Page::Transcript, Update::Sentence(cue.clone(), words.clone()));
            s.receive_file_event(Page::Transcript, Update::FileWaveform(vec![0.2, 0.8], 1800));
            s.receive_file_event(
                Page::Transcript,
                Update::RawFileFinals(vec![(cue.clone(), words.clone())]),
            );
            s.receive_file_event(
                Page::Transcript,
                Update::Complete(Ok(cue.text.clone())),
            );

            assert!(!s.captions.track.with_untracked(Vec::is_empty));
            assert_eq!(
                s.captions.recording.with_untracked(|r| r.file.clone()),
                Some(audio)
            );
            assert_eq!(
                s.captions.recording.with_untracked(|r| r.raw_file_finals.len()),
                1
            );
            assert_eq!(s.captions.recording.with_untracked(|r| r.duration), 1800);
            assert!(
                s.captions
                    .recording
                    .with_untracked(|r| r.words.iter().any(|w| !w.is_empty()))
            );

            // 验证 show_error 与智能处理失败恢复提示的持久错误态与动作绑定。
            s.show_error("悬浮球错误详情");
            assert_eq!(
                s.toast_tone.get_untracked(),
                Some(("悬浮球错误详情".into(), ToastTone::Err))
            );
            s.show_smart_polish_fallback_toast(
                "智能处理失败，已注入原文：超时".into(),
                "原始听写文本".into(),
                true,
            );
            assert_eq!(
                s.toast_tone.get_untracked(),
                Some(("智能处理失败，已注入原文：超时".into(), ToastTone::Err))
            );
            assert_eq!(
                s.toast_action
                    .with(|a| a.as_ref().map(|(m, lbl, _)| (m.clone(), lbl.clone()))),
                Some((
                    "智能处理失败，已注入原文：超时".into(),
                    "查看历史".into()
                ))
            );

            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<SharedFileProbe>(|| ()));
        core.commit().expect("跨页文件共享与错误恢复验证");
        assert!(FINISHED.load(Ordering::Acquire));
    }

    #[test]
    fn relaunch_args_strip_autostart_and_sayit_packages_while_keeping_data_dir() {
        let os = |items: &[&str]| -> Vec<std::ffi::OsString> {
            items.iter().map(std::ffi::OsString::from).collect()
        };

        assert!(!needs_clean_relaunch_args(&os(&[])));
        assert!(should_use_clean_relaunch(true, false, &os(&[])));
        assert!(!should_use_clean_relaunch(false, false, &os(&[])));
        assert!(should_use_clean_relaunch(false, true, &os(&[])));
        assert!(should_use_clean_relaunch(
            false,
            false,
            &os(&["--autostarted"])
        ));
        assert!(!needs_clean_relaunch_args(&os(&[
            "--data-dir",
            r"C:\Users\example\SayItData"
        ])));
        assert!(!needs_clean_relaunch_args(&os(&[
            r"--data-dir=C:\Users\example\SayItData"
        ])));
        assert!(needs_clean_relaunch_args(&os(&["--autostarted"])));
        assert!(needs_clean_relaunch_args(&os(&["--tray"])));
        assert!(needs_clean_relaunch_args(&os(&[
            r"C:\Users\example\plugin.SAYIT"
        ])));

        assert_eq!(
            clean_relaunch_args(&os(&[
                "--autostarted",
                "--data-dir",
                r"C:\Users\example\SayItData",
                r"C:\Users\example\demo.sayit",
            ])),
            os(&["--data-dir", r"C:\Users\example\SayItData"])
        );
        assert_eq!(
            clean_relaunch_args(&os(&[
                r"--data-dir=C:\Users\example\Isolated",
                "--tray",
            ])),
            os(&["--data-dir", r"C:\Users\example\Isolated"])
        );
        assert!(clean_relaunch_args(&os(&["--autostarted", "demo.sayit"])).is_empty());

        let bundle_exe = std::path::Path::new("/Applications/SayIt.app/Contents/MacOS/SayIt");
        assert_eq!(
            macos_relaunch_program(bundle_exe, &os(&[])),
            os(&["/usr/bin/open", "-n", "/Applications/SayIt.app"])
        );
        assert_eq!(
            macos_relaunch_program(bundle_exe, &os(&["--data-dir", "/tmp/example"])),
            os(&[
                "/usr/bin/open",
                "-n",
                "/Applications/SayIt.app",
                "--args",
                "--data-dir",
                "/tmp/example",
            ])
        );
    }

    #[test]
    fn optimize_reuses_raw_finals_only_for_untouched_reoptimize() {
        let raw_cue = Cue {
            start: 0,
            end: 2000,
            text: "原始识别错字版本".into(),
            speaker: None,
        };
        let raw_words = vec![
            Cue {
                start: 0,
                end: 500,
                text: "原始识别".into(),
                speaker: None,
            },
            Cue {
                start: 1000,
                end: 2000,
                text: "错字版本".into(),
                speaker: None,
            },
        ];

        let aligned_rec = Recording {
            raw_file_finals: vec![(raw_cue.clone(), raw_words.clone())],
            export_suffix: Some("_aligned"),
            custom_script: true,
            ..Recording::default()
        };
        assert!(!should_reuse_raw_finals_for_optimize(&aligned_rec, false));

        let manual_rec = Recording {
            words: vec![vec![]],
            raw_file_finals: vec![(raw_cue.clone(), raw_words.clone())],
            export_suffix: None,
            ..Recording::default()
        };
        assert!(!should_reuse_raw_finals_for_optimize(&manual_rec, true));

        let reopt_rec = Recording {
            raw_file_finals: vec![(raw_cue, raw_words)],
            export_suffix: Some("_optimized"),
            custom_script: false,
            ..Recording::default()
        };
        assert!(should_reuse_raw_finals_for_optimize(&reopt_rec, false));
        assert!(!should_reuse_raw_finals_for_optimize(&reopt_rec, true));

        let custom_opt_rec = Recording {
            custom_script: true,
            ..reopt_rec
        };
        assert!(!should_reuse_raw_finals_for_optimize(&custom_opt_rec, false));
    }

    #[test]
    fn spawn_app_survives_immediate_disposal_of_nested_dynamic_owner() {
        static APP_TASK_RAN: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        static BARE_TASK_RAN: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        APP_TASK_RAN.store(false, Ordering::Release);
        BARE_TASK_RAN.store(false, Ordering::Release);

        #[component]
        fn OwnerScopeProbe() -> impl IntoElement {
            let s = Studio::new(false);
            let (child_owner, _) = nsh_core::element::create_root(|| {
                s.spawn_app(async move {
                    APP_TASK_RAN.store(true, Ordering::Release);
                });
                spawn(async move {
                    BARE_TASK_RAN.store(true, Ordering::Release);
                });
            });
            // 模拟点击动态按钮后立即重建并销毁按钮所在的子 Owner。
            child_owner.dispose();
            view()
        }

        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(640.), px(480.)));
        core.mount_root(&nsh_core::element::Root::new::<OwnerScopeProbe>(|| ()));
        core.commit().expect("spawn_app 作用域测试");
        core.run_component_tasks();
        assert!(
            APP_TASK_RAN.load(Ordering::Acquire),
            "spawn_app 任务不应随动态子 Owner 销毁被取消"
        );
        assert!(
            !BARE_TASK_RAN.load(Ordering::Acquire),
            "裸 spawn 任务会在子 Owner 销毁时被取消"
        );
    }

    #[test]
    fn optimize_completion_summary_counts_merged_and_unchanged_cues() {
        let cue = |text: &str| Cue {
            start: 0,
            end: 1000,
            text: text.into(),
            speaker: None,
        };
        let before = vec![cue("Hello"), cue("world"), cue("again")];
        let same = vec![cue("Hello"), cue("world"), cue("again")];
        let (changed, note) = optimize_completion_summary(&before, &same);
        assert_eq!(changed, 0);
        assert!(note.contains("无需调整"));

        let merged = vec![cue("Hello world"), cue("again")];
        let (changed, note) = optimize_completion_summary(&before, &merged);
        assert_eq!(changed, 1);
        assert!(note.contains("3 → 2 条"));
    }

    #[test]
    fn optimize_diff_maps_originals_by_time_overlap_after_resegmentation() {
        let diff = OptimizeDiff {
            changed_cues: 2,
            orig_cues: vec![
                (0, 1200, "第一句原文".into()),
                (1200, 2400, "第二句原文".into()),
                (2600, 4000, "第三句原文".into()),
            ],
            ..OptimizeDiff::default()
        };
        // 前两条合并成一条 [0, 2400]：同时匹配两条原文
        assert_eq!(
            diff.original_for(0, 2400).as_deref(),
            Some("第一句原文 第二句原文")
        );
        // 第三条拆成两半 [2600, 3300] 和 [3300, 4000]：各自准确对应第三句原文，不按下标错位
        assert_eq!(diff.original_for(2600, 3300).as_deref(), Some("第三句原文"));
        assert_eq!(diff.original_for(3300, 4000).as_deref(), Some("第三句原文"));
        // 波形贴合边界轻微擦边 40ms 不误拉入邻居
        assert_eq!(diff.original_for(2560, 4000).as_deref(), Some("第三句原文"));
        // 完全无重叠区间返回 None
        assert_eq!(diff.original_for(5000, 6000), None);
    }

    #[test]
    fn consecutive_undo_after_optimize_and_single_edit_reverts_before_optimization() {
        let runtime = nsh_core::element::Runtime::default();
        let _guard = runtime.enter();
        let (owner, ()) = nsh_core::element::create_root(|| {
            let doc = Document::new();
            let cue = |start, end, text: &str| Cue {
                start,
                end,
                text: text.into(),
                speaker: None,
            };
            let orig = vec![cue(0, 1000, "优化前第一句"), cue(1000, 2000, "优化前第二句")];
            doc.replace_track(orig.clone());
            doc.recording.update(|r| {
                r.words = vec![
                    vec![cue(0, 1000, "优化前第一句")],
                    vec![cue(1000, 2000, "优化前第二句")],
                ];
            });

            // 1. 执行 AI 优化（快照压栈）
            let optimized = vec![cue(0, 1000, "优化后第一句"), cue(1000, 2000, "优化后第二句")];
            doc.commit_track_snapshot(optimized.clone(), |r| {
                r.export_suffix = Some("_optimized");
                r.bilingual_layout = Some(crate::engine::BilingualLayout::TranslationTop);
                r.optimize_diff = Some(OptimizeDiff {
                    changed_cues: 2,
                    ..OptimizeDiff::default()
                });
            });
            assert!(!doc.has_manual_edits());
            assert!(doc.can_revert(false));

            // 2. 优化后再手动修改一条字幕
            let edited = vec![cue(0, 1000, "手改第一句"), cue(1000, 2000, "优化后第二句")];
            doc.revise(edited.clone());
            assert!(doc.has_manual_edits());

            // 3. 第一次 Ctrl+Z：退回优化后
            doc.revert(false);
            assert_eq!(doc.track(), optimized);
            assert!(!doc.has_manual_edits());
            assert!(doc.can_revert(false));
            assert!(doc.can_revert(true));

            // 4. 第二次 Ctrl+Z：即使 redo 非空，仍能退回优化前并还原元数据
            doc.revert(false);
            assert_eq!(doc.track(), orig);
            assert_eq!(doc.recording.get().export_suffix, None);
            assert_eq!(doc.recording.get().bilingual_layout, None);
            assert!(doc.recording.get().optimize_diff.is_none());
            assert!(!doc.can_revert(false));

            // 5. 连续重做回到优化后与手改后
            doc.revert(true);
            assert_eq!(doc.track(), optimized);
            doc.revert(true);
            assert_eq!(doc.track(), edited);
        });
        owner.dispose();
    }

    #[test]
    fn comparison_failure_is_not_masked_as_cancel_and_stop_enters_processing() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn CompareProbe() -> impl IntoElement {
            let s = Studio::new(false);
            s.prefs.update(|p| {
                p.comparison.slots = vec![Some("model-a".into()), Some("model-b".into())];
            });

            // 1. 录音对比点击停止录音后立即切入 Processing，使按钮变为「停止对比」可中止收尾。
            s.busy.set(Some((Page::Models, Activity::Mic)));
            s.stop();
            assert_eq!(
                s.busy.get_untracked(),
                Some((Page::Models, Activity::Processing))
            );
            assert!(s.task.with(|t| t.stop.requested()));
            assert!(!s.cancelled());

            // 2. 运行时失败（仅 stop 被请求而 cancel 为 false）不得当成取消。
            s.receive(Update::Complete(Err("没有可用的识别模型".into())));
            assert_eq!(
                s.comparison.global_error.get_untracked(),
                "没有可用的识别模型"
            );
            assert_eq!(s.message.get_untracked(), "没有可用的识别模型");

            // 3. 主动 cancel_active 后收到的错误按取消处理，不写入全局错误。
            s.comparison.clear();
            s.message.set(String::new());
            s.task.replace(ActiveTask::default());
            s.busy.set(Some((Page::Models, Activity::Processing)));
            s.cancel_active();
            assert!(s.cancelled());
            s.receive(Update::Complete(Err("已取消对比".into())));
            assert!(s.comparison.global_error.get_untracked().is_empty());

            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<CompareProbe>(|| ()));
        core.commit().expect("模型对比状态与报错验证");
        assert!(FINISHED.load(Ordering::Acquire));
    }

    #[test]
    fn staged_alignment_keeps_doc_clean_on_error_and_file_busy_locks_media_and_reflow() {
        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        #[component]
        fn StagedAlignProbe() -> impl IntoElement {
            let s = Studio::new(false);
            let old_cue = Cue {
                start: 0,
                end: 1000,
                text: "旧字幕".into(),
                speaker: None,
            };
            s.captions.replace_track(vec![old_cue.clone()]);

            // 对齐模式下原始识别结果仅暂存，不提前污染 doc.track；识别失败后旧字幕保持不变。
            s.file_job_tab.replace(0);
            s.file_align.replace(Some(("目标文稿".into(), false)));
            s.file_busy.set(Some(Page::Captions));
            let raw_cue = Cue {
                start: 0,
                end: 1500,
                text: "未对齐识别".into(),
                speaker: None,
            };
            s.receive_file_event(
                Page::Captions,
                Update::RawFileFinals(vec![(raw_cue.clone(), Vec::new())]),
            );
            s.receive_file_event(Page::Captions, Update::Sentence(raw_cue, Vec::new()));
            assert_eq!(s.captions.track(), vec![old_cue.clone()]);

            // 后台转写期间禁止换文件与重排。
            s.select_media(Page::Captions, std::path::PathBuf::from("new.mp3"));
            assert_eq!(s.message.get_untracked(), "请先结束当前任务");
            assert_eq!(s.media(Page::Captions).get_untracked(), None);

            s.receive_file_event(Page::Captions, Update::Complete(Err("网络中断".into())));
            assert_eq!(s.captions.track(), vec![old_cue]);
            assert!(s.file_busy.get_untracked().is_none());

            // 实时字幕预览关闭仅在非直播态生效；清空旧实时字幕后不再残留导出入口。
            s.floating.set(true);
            s.stop_caption_preview_if_idle();
            assert!(!s.floating.get_untracked());

            s.live.replace("上一轮实时字幕".into());
            assert!(s.has_live_captions());
            s.live.replace(String::new());
            assert!(!s.has_live_captions());

            // 导出对话框过滤器按扩展名匹配。
            assert_eq!(
                save_dialog_filter_spec("demo.srt"),
                Some(("SRT 字幕", "srt"))
            );
            assert_eq!(
                save_dialog_filter_spec("demo.VTT"),
                Some(("WebVTT 字幕", "vtt"))
            );
            assert_eq!(
                save_dialog_filter_spec("demo.md"),
                Some(("Markdown 文档", "md"))
            );
            assert_eq!(
                save_dialog_filter_spec("demo.lrc"),
                Some(("LRC 歌词", "lrc"))
            );

            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<StagedAlignProbe>(|| ()));
        core.commit().expect("暂存对齐与导出过滤验证");
        assert!(FINISHED.load(Ordering::Acquire));
    }

    #[test]
    fn plugin_file_model_skips_builtin_file_limit_check() {
        let dir = std::env::temp_dir().join(format!("sayit-plugin-limit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let huge_mp3 = dir.join("over-10mb.mp3");
        let f = std::fs::File::create(&huge_mp3).unwrap();
        f.set_len(12 * 1024 * 1024).unwrap();
        drop(f);

        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, Ordering::Release);
        thread_local! {
            static HUGE_MP3: std::cell::RefCell<std::path::PathBuf> =
                const { std::cell::RefCell::new(std::path::PathBuf::new()) };
        }
        HUGE_MP3.with(|cell| *cell.borrow_mut() = huge_mp3.clone());
        #[component]
        fn PluginLimitProbe() -> impl IntoElement {
            let huge_mp3 = HUGE_MP3.with(|cell| cell.borrow().clone());
            let s = Studio::new(false);
            let mut prefs = crate::application::Preferences::default();
            prefs.execution = crate::application::ExecutionMode::Cloud;
            prefs.asr_keys.insert("llm-mimo".into());
            prefs
                .selection
                .online_asr
                .insert(Recognition::File, "mimo-v2.5-asr".into());
            assert_eq!(
                builtin_file_limit_model(&prefs).as_deref(),
                Some("mimo-v2.5-asr")
            );
            s.prefs.set(prefs.clone());
            s.select_media(Page::Captions, huge_mp3.clone());
            assert!(
                s.media_file_issue(Page::Captions).is_some(),
                "内置模型超限时必须提示文件限制"
            );
            assert!(
                !s.message.get_untracked().is_empty(),
                "select_media 对内置模型超限必须提示"
            );

            // 同名 model_id 放在插件扩展下时，必须跳过内置限制检查。
            let mut plugin_prefs = crate::application::Preferences::default();
            plugin_prefs.execution = crate::application::ExecutionMode::Cloud;
            plugin_prefs.extensions.push(
                serde_json::from_value(serde_json::json!({
                    "id": "com.example.asr",
                    "digest": "digest-1",
                    "name": "Example Plugin",
                    "provider": "example-plugin",
                    "credential_provider": "example-plugin",
                    "models": [{
                        "id": "mimo-v2.5-asr",
                        "label": "Plugin MiMo",
                        "category": "file",
                        "scenes": ["file"],
                        "supports_alignment_timestamps": true
                    }]
                }))
                .expect("construct plugin extension"),
            );
            let ext = &plugin_prefs.extensions[0];
            if let Some(acc) = ext.account() {
                plugin_prefs.asr_keys.insert(acc);
            }
            let plugin_choice_id = format!("plugin:{}:{}:mimo-v2.5-asr", ext.id, ext.digest);
            plugin_prefs
                .selection
                .online_asr
                .insert(Recognition::File, plugin_choice_id);
            assert_eq!(builtin_file_limit_model(&plugin_prefs), None);

            s.message.set(String::new());
            s.prefs.set(plugin_prefs);
            s.select_media(Page::Captions, huge_mp3);
            assert_eq!(s.media_file_issue(Page::Captions), None);
            assert!(
                s.message.get_untracked().is_empty(),
                "插件模型不得触发内置模型文件大小限制"
            );

            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<PluginLimitProbe>(|| ()));
        core.commit().expect("插件模型文件限制跳过验证");
        assert!(FINISHED.load(Ordering::Acquire));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staged_alignment_reuses_cached_asr_on_retry_and_reports_plain_text_error() {
        let _serial = crate::settings_ext::test_data_root_lock();
        struct RootRestore(Option<std::path::PathBuf>, std::path::PathBuf);
        impl Drop for RootRestore {
            fn drop(&mut self) {
                let _ = crate::settings_ext::swap_active_root_for_test(self.0.take());
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let dir = std::env::temp_dir().join(format!("sayit-align-cache-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let prev_root = crate::settings_ext::swap_active_root_for_test(Some(dir.clone()));
        let _guard = RootRestore(prev_root, dir.clone());
        let media_a = dir.join("sample-a.wav");
        let media_b = dir.join("sample-b.wav");
        std::fs::write(&media_a, b"fake-wav-a").unwrap();
        std::fs::write(&media_b, b"fake-wav-b").unwrap();

        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, Ordering::Release);
        thread_local! {
            static MEDIA_PAIR: std::cell::RefCell<(std::path::PathBuf, std::path::PathBuf)> =
                const { std::cell::RefCell::new((std::path::PathBuf::new(), std::path::PathBuf::new())) };
        }
        MEDIA_PAIR.with(|cell| *cell.borrow_mut() = (media_a.clone(), media_b.clone()));
        #[component]
        fn AlignCacheProbe() -> impl IntoElement {
            let (media_a, media_b) = MEDIA_PAIR.with(|cell| cell.borrow().clone());
            let s = Studio::new(true);
            s.can_save.set(false);
            s.prefs.set(crate::application::Preferences::default());
            s.layout.set(Layout::Split);
            s.tab.set(0);
            let old_cue = Cue {
                start: 0,
                end: 1000,
                text: "已有旧字幕".into(),
                speaker: None,
            };
            s.captions.replace_track(vec![old_cue.clone()]);
            s.script.set("第一句目标文稿".into());

            // 1. 识别阶段完成带时间戳结果后，缓存保留在内存中；模拟对齐失败后重新对齐不再次发起识别。
            s.file_job_tab.replace(0);
            s.file_source.replace(Some(media_a.clone()));
            s.file_align.replace(Some(("第一句目标文稿".into(), false)));
            s.file_busy.set(Some(Page::Captions));
            let raw_cue = Cue {
                start: 0,
                end: 1200,
                text: "第一句识别".into(),
                speaker: None,
            };
            s.receive_file_event(
                Page::Captions,
                Update::RawFileFinals(vec![(raw_cue.clone(), Vec::new())]),
            );
            s.receive_file_event(Page::Captions, Update::Sentence(raw_cue, Vec::new()));
            s.receive_file_event(Page::Captions, Update::Complete(Ok("第一句识别".into())));
            assert!(s.staged_align_asr.with(|v| v.is_some()));
            assert_eq!(s.captions.track(), vec![old_cue.clone()]);

            // 模拟上一轮对齐失败结束后重试：同一文件、同一模型再次 start，file_gen 不递增（未再调识别服务），直接进对齐。
            s.file_busy.set(None);
            s.file_status.set(String::new());
            let gen_before = s.file_gen.get();
            s.script.set("修改后的目标文稿".into());
            s.start(Page::Captions, Source::File(media_a.clone(), Recognition::File));
            assert_eq!(
                s.file_gen.get(),
                gen_before,
                "同文件同模型重试对齐不得再次发起识别服务"
            );
            assert_eq!(s.file_busy.get_untracked(), Some(Page::Captions));
            assert_eq!(s.file_status.get_untracked(), "正在对齐文稿…");

            // 2. 换文件后必须清空缓存。
            s.file_busy.set(None);
            s.select_media(Page::Captions, media_b);
            assert!(s.staged_align_asr.with(|v| v.is_none()));

            // 3. 对齐模式仅返回纯文本（无分句时间戳）时，不污染字幕、保留结果并给明确错误，再次重试也不重复识别。
            s.message.set(String::new());
            s.file_source.replace(Some(media_a.clone()));
            s.file_align.replace(Some(("修改后的目标文稿".into(), false)));
            s.file_busy.set(Some(Page::Captions));
            s.receive_file_event(Page::Captions, Update::Complete(Ok("纯文本识别结果".into())));
            assert!(s.file_busy.get_untracked().is_none());
            assert_eq!(s.captions.track(), vec![old_cue]);
            let err_msg = s.message.get_untracked();
            assert!(err_msg.contains("纯文本") && err_msg.contains("识别结果已保留"));
            assert!(s.staged_align_asr.with(|c| c.as_ref().is_some_and(|v| v.plain_text == "纯文本识别结果")));

            let gen_plain = s.file_gen.get();
            s.message.set(String::new());
            s.start(Page::Captions, Source::File(media_a.clone(), Recognition::File));
            assert_eq!(s.file_gen.get(), gen_plain);
            assert!(s.message.get_untracked().contains("纯文本"));

            // 4. 换识别模型后，缓存键变化且不会误复用旧缓存。
            let prev_key = s.prefs.with_untracked(file_asr_cache_key);
            s.prefs.update(|p| {
                p.selection
                    .recognition
                    .insert(Recognition::File, crate::application::SpeechModel::FunAsr);
            });
            let next_key = s.prefs.with_untracked(file_asr_cache_key);
            assert_ne!(prev_key, next_key);
            assert!(
                !s.try_reuse_staged_align_asr(
                    Page::Captions,
                    0,
                    &media_a,
                    Some(("修改后的目标文稿".into(), false)),
                    &next_key,
                ),
                "更换识别模型后不得复用旧缓存"
            );
            assert!(s.staged_align_asr.with(|v| v.is_none()));

            if let Some(root) = crate::settings_ext::cached_effective_data_dir() {
                crate::history_db::wal_checkpoint_truncate(&root);
            }
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<AlignCacheProbe>(|| ()));
        core.commit().expect("文稿对齐缓存与纯文本报错验证");
        assert!(FINISHED.load(Ordering::Acquire));
    }

    #[test]
    fn dictation_wav_and_history_lifecycle_stay_in_sync() {
        let _serial = crate::settings_ext::test_data_root_lock();
        struct RootRestore(Option<std::path::PathBuf>, std::path::PathBuf);
        impl Drop for RootRestore {
            fn drop(&mut self) {
                let _ = crate::settings_ext::swap_active_root_for_test(self.0.take());
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let temp_root =
            std::env::temp_dir().join(format!("sayit-wav-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_root).unwrap();
        let prev_root = crate::settings_ext::swap_active_root_for_test(Some(temp_root.clone()));
        let _guard = RootRestore(prev_root, temp_root.clone());

        static FINISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        FINISHED.store(false, Ordering::Release);
        thread_local! {
            static TEMP_ROOT: std::cell::RefCell<std::path::PathBuf> =
                const { std::cell::RefCell::new(std::path::PathBuf::new()) };
        }
        TEMP_ROOT.with(|cell| *cell.borrow_mut() = temp_root.clone());
        #[component]
        fn WavSyncProbe() -> impl IntoElement {
            let temp_root = TEMP_ROOT.with(|cell| cell.borrow().clone());
            let audio_dir = temp_root.join("history-audio");
            let count_wavs = || {
                std::fs::read_dir(&audio_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "wav"))
                    .count()
            };

            // 1. 只读历史库：普通听写完成（开启 save_audio）写库失败不得留下孤儿 WAV；
            //    而失败且无文字的唯一恢复录音必须保留并提示用户。
            let s_ro = Studio::new(false);
            assert!(!s_ro.history.is_writable_untracked());
            s_ro.save_record.replace(true);
            s_ro.task_name.replace(Page::Dictation.name());
            s_ro.prefs.update(|p| {
                p.history = true;
                p.save_history = true;
                p.history_prefs.save_audio = true;
            });
            s_ro.pending_dictation_audio.replace(vec![120i16; 320]);
            assert!(
                s_ro.remember_with_app("已完成", "正常文本".into(), String::new(), Vec::new(), false, None)
                    .is_none()
            );
            assert_eq!(count_wavs(), 0, "只读态普通归档不得遗留孤儿 WAV");

            s_ro.message.set(String::new());
            s_ro.pending_dictation_audio.replace(vec![180i16; 320]);
            assert!(
                s_ro.remember_with_app(
                    "失败",
                    String::new(),
                    String::new(),
                    Vec::new(),
                    false,
                    Some("识别超时".into()),
                )
                .is_none()
            );
            assert_eq!(count_wavs(), 1, "只读态失败无文字时必须保留唯一恢复录音");
            assert!(
                s_ro.message.get_untracked().contains("本次录音已保留"),
                "保留唯一恢复录音时必须明确提示用户"
            );
            let _ = std::fs::remove_dir_all(&audio_dir);

            // 2. 敏感会话：即使内存中没有历史记录，也必须删掉磁盘上的会话录音 WAV。
            let orphan_id = uuid::Uuid::new_v4();
            let orphan_wav =
                crate::history::save_history_wav(orphan_id, &[200i16; 160]).expect("orphan wav");
            assert_eq!(count_wavs(), 1);
            s_ro.session_history_id.replace(Some(orphan_id));
            s_ro.session_staged_wav.replace(Some(orphan_wav));
            s_ro.session_sensitive.replace(true);
            assert!(
                s_ro.remember_with_app("已完成", "密码123".into(), String::new(), Vec::new(), false, None)
                    .is_none()
            );
            assert_eq!(count_wavs(), 0, "敏感会话录音无论如何都必须删除");

            // 3. 可写临时历史库：中途关闭历史、排除应用、空闲自动结束均须清掉暂存记录和临时录音。
            let s = Studio::new(true);
            s.can_save.set(false);
            assert!(s.history.is_writable_untracked());
            s.save_record.replace(true);
            s.task_name.replace(Page::Dictation.name());
            s.prefs.update(|p| {
                p.history = true;
                p.save_history = true;
                p.history_prefs.save_audio = false;
                p.history_prefs.excluded_apps.clear();
            });

            // 3a. 中途关闭历史
            s.persist_audio_checkpoint(&[100i16; 320]);
            assert_eq!(count_wavs(), 1);
            assert_eq!(s.history.items.with_untracked(Vec::len), 1);
            s.prefs.update(|p| p.history = false);
            assert!(
                s.remember_with_app("已完成", "关闭历史".into(), String::new(), Vec::new(), false, None)
                    .is_none()
            );
            assert_eq!(count_wavs(), 0, "中途关闭历史必须删除临时录音");
            assert_eq!(s.history.items.with_untracked(Vec::len), 0);

            // 3b. 中途排除目标应用
            s.prefs.update(|p| {
                p.history = true;
                p.history_prefs.excluded_apps.clear();
            });
            s.persist_audio_checkpoint(&[110i16; 320]);
            assert_eq!(count_wavs(), 1);
            assert_eq!(s.history.items.with_untracked(Vec::len), 1);
            s.prefs.update(|p| {
                p.history_prefs.excluded_apps = vec!["secret.exe".into()];
            });
            assert!(
                s.remember_with_app(
                    "已完成",
                    "排除应用".into(),
                    "secret.exe".into(),
                    vec!["secret.exe".into()],
                    true,
                    None,
                )
                .is_none()
            );
            assert_eq!(count_wavs(), 0, "排除应用必须删除暂存临时录音");
            assert_eq!(s.history.items.with_untracked(Vec::len), 0);

            // 3c. 空闲自动结束（无文字）：清掉暂存记录与临时录音
            s.prefs.update(|p| p.history_prefs.excluded_apps.clear());
            s.persist_audio_checkpoint(&[130i16; 320]);
            assert_eq!(count_wavs(), 1);
            assert_eq!(s.history.items.with_untracked(Vec::len), 1);
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::IdleStopped {
                text: String::new(),
            });
            assert_eq!(count_wavs(), 0, "空闲无文字自动结束必须清掉临时录音");
            assert_eq!(s.history.items.with_untracked(Vec::len), 0);

            // 3d. 空闲自动结束（有文字且关闭录音归档）：保存文字并清理临时恢复录音
            s.persist_audio_checkpoint(&[140i16; 320]);
            assert_eq!(count_wavs(), 1);
            s.busy.set(Some((Page::Dictation, Activity::Mic)));
            s.receive(Update::IdleStopped {
                text: "空闲前识别到的文字".into(),
            });
            assert_eq!(count_wavs(), 0, "空闲有文字自动结束且关闭归档时必须删除临时恢复 WAV");
            assert_eq!(s.history.items.with_untracked(Vec::len), 1);

            crate::history_db::wal_checkpoint_truncate(&temp_root);
            FINISHED.store(true, Ordering::Release);
            view()
        }
        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(1060.), px(720.)));
        core.mount_root(&nsh_core::element::Root::new::<WavSyncProbe>(|| ()));
        core.commit().expect("录音与历史同生同灭验证");
        assert!(FINISHED.load(Ordering::Acquire));
    }

    #[test]
    fn page_interaction_locked_scopes_locks_to_conflicting_pages() {
        // 录音转写后台文件任务只锁 Transcript，不锁 Captions 字幕编辑或 Models。
        assert!(page_interaction_locked(
            Page::Transcript,
            None,
            Some(Page::Transcript)
        ));
        assert!(!page_interaction_locked(
            Page::Captions,
            None,
            Some(Page::Transcript)
        ));
        assert!(!page_interaction_locked(
            Page::Models,
            None,
            Some(Page::Transcript)
        ));

        // 实时字幕运行时锁 Captions 与 Models，但不锁 Transcript 选文件/拖入。
        let live_captions = Some((Page::Captions, Activity::Mic));
        assert!(page_interaction_locked(Page::Captions, live_captions, None));
        assert!(page_interaction_locked(Page::Models, live_captions, None));
        assert!(!page_interaction_locked(Page::Transcript, live_captions, None));

        // Captions 后台文件任务只锁 Captions，不锁 Transcript 或 Models。
        assert!(page_interaction_locked(
            Page::Captions,
            None,
            Some(Page::Captions)
        ));
        assert!(!page_interaction_locked(
            Page::Transcript,
            None,
            Some(Page::Captions)
        ));
        assert!(!page_interaction_locked(
            Page::Models,
            None,
            Some(Page::Captions)
        ));
    }
}
