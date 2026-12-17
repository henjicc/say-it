use super::word_filter;
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Instant;

const MAX_TRANSCRIPT_ENTRIES: usize = 10_000;
const MIN_ENTRY_DURATION_MS: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubtitleTranscriptEntry {
    pub id: u64,
    pub begin_ms: u64,
    pub end_ms: u64,
    pub original: String,
    pub translation: String,
}

struct StoredEntry {
    entry: SubtitleTranscriptEntry,
    translation_seqs: Vec<u64>,
    seq_texts: BTreeMap<u64, String>,
}

impl StoredEntry {
    fn rebuild_translation(&mut self) {
        self.entry.translation = self
            .translation_seqs
            .iter()
            .filter_map(|seq| self.seq_texts.get(seq))
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
}

/// 实时字幕当前/最近一次会话的完整字幕记录，用于导出 SRT / VTT / TXT。
#[derive(Default)]
pub(super) struct SubtitleTranscript {
    started_at: Option<Instant>,
    active_started_at: Option<Instant>,
    next_id: u64,
    entries: Vec<StoredEntry>,
}

impl SubtitleTranscript {
    pub(super) fn start(&mut self, now: Instant) {
        self.started_at = Some(now);
        self.active_started_at = None;
        self.next_id = 0;
        self.entries.clear();
    }

    pub(super) fn on_partial(&mut self, text: &str, now: Instant) {
        if !text.trim().is_empty() && self.active_started_at.is_none() {
            self.active_started_at = Some(now);
        }
    }

    pub(super) fn commit(
        &mut self,
        text: &str,
        translation_seqs: Vec<u64>,
        current_translations: &BTreeMap<u64, String>,
        now: Instant,
    ) {
        let active_start = self.active_started_at.take();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let session_start = *self.started_at.get_or_insert(now);
        let raw_end = now.saturating_duration_since(session_start).as_millis() as u64;
        let raw_begin = active_start
            .map(|at| at.saturating_duration_since(session_start).as_millis() as u64)
            .unwrap_or_else(|| raw_end.saturating_sub(MIN_ENTRY_DURATION_MS));
        let begin_ms = raw_begin.min(raw_end);
        let end_ms = raw_end.max(begin_ms + MIN_ENTRY_DURATION_MS);

        self.next_id += 1;
        let mut seq_texts = BTreeMap::new();
        for &seq in &translation_seqs {
            if let Some(value) = current_translations.get(&seq) {
                if !value.trim().is_empty() {
                    seq_texts.insert(seq, value.clone());
                }
            }
        }
        let mut stored = StoredEntry {
            entry: SubtitleTranscriptEntry {
                id: self.next_id,
                begin_ms,
                end_ms,
                original: trimmed.to_string(),
                translation: String::new(),
            },
            translation_seqs,
            seq_texts,
        };
        stored.rebuild_translation();
        if self.entries.len() >= MAX_TRANSCRIPT_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(stored);
    }

    pub(super) fn update_translation(&mut self, seq: u64, text: &str) {
        if let Some(stored) = self
            .entries
            .iter_mut()
            .rev()
            .find(|item| item.translation_seqs.contains(&seq))
        {
            stored.seq_texts.insert(seq, text.to_string());
            stored.rebuild_translation();
        }
    }

    pub(super) fn clear(&mut self) {
        self.active_started_at = None;
        self.entries.clear();
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn snapshot_filtered(
        &self,
        filter: &word_filter::CompiledWordFilter,
    ) -> Vec<SubtitleTranscriptEntry> {
        self.entries
            .iter()
            .map(|item| {
                let mut entry = item.entry.clone();
                entry.original = filter.filter_original(&entry.original, false);
                entry.translation = filter.filter_translation(&entry.translation, false);
                entry
            })
            .filter(|entry| !entry.original.trim().is_empty() || !entry.translation.trim().is_empty())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn records_timings_and_backfills_late_translations() {
        let mut transcript = SubtitleTranscript::default();
        let t0 = Instant::now();
        transcript.start(t0);

        transcript.on_partial("你好", t0 + Duration::from_millis(500));
        transcript.on_partial("你好世界", t0 + Duration::from_millis(1200));
        let mut initial = BTreeMap::new();
        initial.insert(1, "Hello".to_string());
        transcript.commit("你好世界", vec![1, 2], &initial, t0 + Duration::from_millis(1800));

        assert_eq!(transcript.len(), 1);
        assert_eq!(transcript.entries[0].entry.begin_ms, 500);
        assert_eq!(transcript.entries[0].entry.end_ms, 1800);
        assert_eq!(transcript.entries[0].entry.translation, "Hello");

        // 晚到的分段译文回填到对应记录中，保持分句顺序。
        transcript.update_translation(2, "world");
        assert_eq!(transcript.entries[0].entry.translation, "Hello world");

        // 最小时长兜底保证导出 SRT/VTT 不会出现 0ms 条目。
        transcript.on_partial("短句", t0 + Duration::from_millis(2000));
        transcript.commit("短句", vec![], &BTreeMap::new(), t0 + Duration::from_millis(2050));
        assert_eq!(transcript.entries[1].entry.begin_ms, 2000);
        assert_eq!(transcript.entries[1].entry.end_ms, 2300);

        transcript.clear();
        assert_eq!(transcript.len(), 0);
    }
}
