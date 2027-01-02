use super::{
    Cue,
    text_align::{self, AlignWord},
};

// 对齐器按输入词的下标返回未匹配范围。句级时间和多字词也必须拆到同一粒度，
// 否则只要有一个字落在文稿之外，整句就会被重复插入。
pub(super) fn words(cue: &Cue) -> Vec<AlignWord> {
    let tokens = text_align::tokenize_with_spans(&cue.text);
    let total = tokens
        .iter()
        .map(|(v, _, _)| v.chars().count())
        .sum::<usize>() as u64;
    let time = |offset| cue.start + cue.end.saturating_sub(cue.start) * offset / total;
    let mut pos = 0_u64;
    tokens
        .iter()
        .enumerate()
        .map(|(i, (v, begin, _))| {
            let begin_time = time(pos);
            pos += v.chars().count() as u64;
            let end = tokens.get(i + 1).map_or(cue.text.len(), |token| token.1);
            let start = if i == 0 { 0 } else { *begin };
            AlignWord {
                begin_time,
                end_time: time(pos),
                text: cue.text[start..end].to_owned(),
            }
        })
        .collect()
}

fn width(s: &str) -> f64 {
    s.chars()
        .map(|c| match c {
            '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' => 1.,
            _ if c.is_whitespace() => 0.3,
            _ if c.is_ascii_alphanumeric() => 0.55,
            _ => 0.5,
        })
        .sum()
}

fn strong(s: &str) -> bool {
    s.trim_end()
        .ends_with(['。', '！', '？', '!', '?', ';', '；'])
}

fn penalty(left: &AlignWord, right: &AlignWord) -> f64 {
    let s = left.text.trim_end();
    let t = right.text.trim_start();
    let linguistic = if strong(s) {
        -95.
    } else if s.ends_with(['，', ',', '、', '：', ':']) {
        -78.
    } else if s.ends_with(['啊', '呢', '吧', '嘛', '呀', '啦', '哦', '哟', '哈', '呗']) {
        -46.
    } else if t.starts_with(['的', '地', '得', '着', '了', '过']) {
        90.
    } else if s.ends_with([
        '的', '地', '得', '着', '在', '把', '向', '与', '和', '让', '从', '被',
    ]) {
        85.
    } else {
        0.
    };
    let gap = right.begin_time.saturating_sub(left.end_time);
    linguistic
        + match gap {
            280.. => -58. - ((gap - 280) as f64 / 15.).min(34.),
            120.. => -28. - (gap - 120) as f64 / 8.,
            40.. => -8.,
            _ => 0.,
        }
}

// 与字幕编辑器共用的可见宽度、停顿和行长均衡代价。拉丁词内部不切分。
fn wrap(words: &[AlignWord], limit: f64, mut emit: impl FnMut(Cue, &[AlignWord])) {
    let mut full = String::new();
    let mut starts = Vec::new();
    let mut widths = vec![0.];
    for word in words {
        let space = full.ends_with(|c: char| c.is_ascii_alphabetic())
            && word.text.starts_with(|c: char| c.is_ascii_alphabetic());
        if space {
            full.push(' ')
        }
        starts.push(full.len());
        full.push_str(&word.text);
        widths.push(widths.last().unwrap() + width(&word.text) + if space { 0.3 } else { 0. });
    }
    starts.push(full.len());
    let count = words.len();
    let total = widths[count];
    let mut next = vec![count; count];
    if total > limit {
        let ideal = if total <= limit * 1.85 {
            total / 2.
        } else {
            (limit * 0.82).min(total / (total / limit).ceil())
        };
        let mut costs = vec![f64::INFINITY; count + 1];
        costs[count] = 0.;
        for i in (0..count).rev() {
            for j in i + 1..=count {
                let w = widths[j] - widths[i];
                if w > limit && j > i + 1 {
                    break;
                }
                let mut cost = 45. + 44. * ((w - ideal) / limit).powi(2) + costs[j];
                if j < count {
                    cost += penalty(&words[j - 1], &words[j])
                }
                if !strong(&words[j - 1].text) {
                    if w < 4. {
                        cost += 58.
                    } else if w < 6. && j == count && count > 6 {
                        cost += 24.
                    }
                }
                if cost < costs[i] {
                    costs[i] = cost;
                    next[i] = j
                }
            }
        }
    }
    let mut i = 0;
    while i < count {
        let j = next[i];
        emit(
            Cue {
                text: full[starts[i]..starts[j]].trim().into(),
                start: words[i].begin_time,
                end: words[j - 1].end_time,
                speaker: None,
            },
            &words[i..j],
        );
        i = j;
    }
}

pub(super) fn split(words: &[AlignWord], limit: f64, out: &mut Vec<Cue>) {
    wrap(words, limit, |cue, _| out.push(cue))
}

// 用句子正文保留标点和间距。只有识别词与正文逐项对应时才回填真实时间。
pub(crate) fn layout(cue: Cue, timing: Vec<Cue>, limit: i32) -> Vec<(Cue, Vec<Cue>)> {
    if width(&cue.text) <= limit as f64 {
        return vec![(cue, timing)];
    }
    let mut parts = words(&cue);
    let times = timing.iter().flat_map(words).collect::<Vec<_>>();
    let canon = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    if parts.is_empty() {
        return vec![(cue, vec![])];
    }
    let matched = parts.len() == times.len()
        && parts
            .iter()
            .zip(&times)
            .all(|(a, b)| canon(&a.text) == canon(&b.text));
    if matched {
        for (part, time) in parts.iter_mut().zip(times) {
            part.begin_time = time.begin_time;
            part.end_time = time.end_time;
        }
    }
    let mut lines = vec![];
    let mut end = cue.start;
    wrap(&parts, limit as f64, |mut line, items| {
        line.start = line.start.max(end);
        if line.end <= line.start {
            line.end = line.start + text_align::MIN_LINE_DURATION_MS
        }
        line.speaker = cue.speaker.clone();
        end = line.end;
        let tokens = if !matched {
            Vec::new()
        } else {
            items
                .iter()
                .map(|item| Cue {
                    start: item.begin_time,
                    end: item.end_time,
                    text: item.text.clone(),
                    speaker: None,
                })
                .collect()
        };
        lines.push((line, tokens));
    });
    lines
}

// 先在整句上完成替换与屏蔽，避免跨断行位置的规则漏匹配。
pub(crate) fn format(
    mut cue: Cue,
    mut timing: Vec<Cue>,
    filter: &super::local_rules_schema::SubtitleFilterConfig,
    fmt: Option<&super::Typography>,
    limit: i32,
) -> Result<Vec<(Cue, Vec<Cue>)>, String> {
    let mut text = super::caption_text(&cue.text, filter, true, false)?;
    if let Some(fmt) = fmt {
        let formatted = fmt.format(&text);
        if formatted != text {
            text = super::caption_text(&formatted, filter, true, false)?;
        }
    }
    if cue.text != text {
        if !cue
            .text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .eq(text.chars().filter(|c| c.is_alphanumeric()))
        {
            timing.clear()
        }
        cue.text = text;
    }
    if let Some(fmt) = fmt {
        let mut lines = layout(cue, timing, limit);
        if lines.len() > 1 {
            for (line, _) in &mut lines {
                line.text = fmt.trim(&line.text).to_owned()
            }
        }
        Ok(lines)
    } else {
        Ok(vec![(cue, timing)])
    }
}

/// 从归一化波形峰值列中检出内部静音/换气停顿区间（毫秒），对齐 `ui/src/components/transcription/subtitle-editor/waveform.ts`。
pub(crate) fn detect_audio_pause_ranges(
    peaks: &[f32],
    duration_ms: u64,
    min_pause_ms: u64,
) -> Vec<(u64, u64)> {
    let count = peaks.len();
    if count < 4 || duration_ms == 0 {
        return Vec::new();
    }
    let sample_step = (count / 2000).max(1);
    let mut samples: Vec<f32> = peaks
        .iter()
        .step_by(sample_step)
        .map(|v| v.abs().clamp(0.0, 1.0))
        .collect();
    samples.sort_by(|a, b| a.total_cmp(b));
    let p15 = samples
        .get(((samples.len() as f64) * 0.15) as usize)
        .copied()
        .unwrap_or(0.0);
    let threshold = (p15 * 2.2 + 0.015).clamp(0.025, 0.12);
    let mut first_speech = 0usize;
    while first_speech < count && peaks[first_speech].abs() <= threshold {
        first_speech += 1;
    }
    let mut last_speech = count - 1;
    while last_speech > first_speech && peaks[last_speech].abs() <= threshold {
        last_speech -= 1;
    }
    if first_speech >= last_speech {
        return Vec::new();
    }
    let ms_per_bucket = duration_ms as f64 / count as f64;
    let mut pauses = Vec::new();
    let mut silence_start: Option<usize> = None;
    for i in first_speech..=last_speech {
        if peaks[i].abs() <= threshold {
            if silence_start.is_none() {
                silence_start = Some(i);
            }
        } else if let Some(s) = silence_start.take() {
            let begin_ms = (s as f64 * ms_per_bucket).round() as u64;
            let end_ms = (i as f64 * ms_per_bucket).round() as u64;
            if end_ms.saturating_sub(begin_ms) >= min_pause_ms {
                pauses.push((begin_ms, end_ms));
            }
        }
    }
    pauses
}

pub(crate) fn annotated(
    track: &[Cue],
    timing: &[Vec<Cue>],
    edited: &str,
    peaks: &[f32],
    duration_ms: u64,
    offset_ms: i64,
) -> Result<String, String> {
    let lines = super::edited_track(track, edited)?;
    if !timing.iter().any(|v| !v.is_empty()) {
        return Err("当前转写结果缺少逐字时间戳，无法执行字幕 AI 优化".into());
    }
    let audio_pauses = detect_audio_pause_ranges(peaks, duration_ms, 220);
    let mut output = Vec::new();
    for (i, line) in lines.into_iter().enumerate() {
        // 时间信息只决定断句，始终以编辑器内可见的文字为准。
        let mut text = line.text;
        if let Some(words) = timing.get(i).filter(|_| text == track[i].text) {
            let mut pos = 0;
            for pair in words.windows(2) {
                let word = pair[0].text.trim();
                let Some(start) = text[pos..].find(word) else {
                    break;
                };
                pos += start + word.len();
                let word_gap = pair[1].start.saturating_sub(pair[0].end) >= 220;
                // 音频波形为 0 基原始时间轴，比对前扣除整体偏移量。
                let raw_end = pair[0].end.saturating_add_signed(-offset_ms);
                let raw_next = pair[1].start.saturating_add_signed(-offset_ms);
                let boundary_lo = raw_end.saturating_sub(60);
                let boundary_hi = raw_next.saturating_add(60);
                let waveform_pause = audio_pauses
                    .iter()
                    .any(|&(pb, pe)| pb <= boundary_hi && pe >= boundary_lo);
                if (word_gap || waveform_pause) && !strong(&text[..pos]) {
                    let marker = " [停顿] ";
                    text.insert_str(pos, marker);
                    pos += marker.len();
                }
            }
        }
        output.push(text);
    }
    Ok(output.join("\n"))
}

fn adaptive_voice_threshold(peaks: &[f32]) -> f32 {
    if peaks.is_empty() {
        return 0.04;
    }
    let mut sorted: Vec<f32> = peaks.iter().map(|v| v.abs()).collect();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p15 = sorted
        .get((sorted.len() * 15 / 100).min(sorted.len() - 1))
        .copied()
        .unwrap_or(0.0);
    (p15 * 2.2 + 0.015).clamp(0.025, 0.12)
}

/// 基于高精度波形包络将每条字幕的起止时间贴合到真实起音与尾音衰减边界，消除早出、晚退和跨静音拖尾。
pub(crate) fn snap_cues_to_waveform(
    cues: &mut [Cue],
    peaks: &[f32],
    duration_ms: u64,
    offset_ms: i64,
) -> usize {
    if cues.is_empty() || peaks.len() < 4 || duration_ms == 0 {
        return 0;
    }
    let threshold = adaptive_voice_threshold(peaks);
    let ms_per_bucket = duration_ms as f64 / peaks.len() as f64;
    if ms_per_bucket <= 0.0 {
        return 0;
    }
    let to_idx = |ms: u64| -> usize {
        ((ms as f64 / ms_per_bucket).round() as isize)
            .clamp(0, peaks.len() as isize - 1) as usize
    };
    let to_ms = |idx: usize| -> u64 { ((idx as f64) * ms_per_bucket).round() as u64 };
    let voiced = |idx: usize| peaks[idx].abs() > threshold;

    const MIN_CUE_MS: u64 = 250;
    const START_LEAD_MS: u64 = 40;
    const END_TAIL_MS: u64 = 60;
    const SNAP_MIN_DELTA_MS: u64 = 25;

    let total = cues.len();
    let mut refined = 0usize;
    for i in 0..total {
        let old_start = cues[i].start;
        let old_end = cues[i].end;
        if old_end <= old_start.saturating_add(MIN_CUE_MS) {
            continue;
        }
        let prev_end = if i == 0 { 0 } else { cues[i - 1].end };
        let next_start = if i + 1 < total {
            cues[i + 1].start
        } else {
            duration_ms.max(old_end)
        };

        let mut new_start = old_start;
        let mut new_end = old_end;

        // 1. 起点贴合：落在静音里则前移到起音点，落在语流里则回溯到紧邻静音后的起音点。
        let raw_start = old_start.saturating_add_signed(-offset_ms);
        let s_idx = to_idx(raw_start);
        let max_fwd_start = ((old_end - old_start).saturating_sub(MIN_CUE_MS)).min(220);
        if !voiced(s_idx) {
            let hi = to_idx(raw_start.saturating_add(max_fwd_start));
            if let Some(onset) = (s_idx..=hi).find(|&k| voiced(k)) {
                let candidate = to_ms(onset)
                    .saturating_sub(START_LEAD_MS)
                    .saturating_add_signed(offset_ms);
                new_start = candidate.clamp(prev_end, old_end.saturating_sub(MIN_CUE_MS));
            }
        } else {
            let lo = to_idx(raw_start.saturating_sub(200));
            if let Some(last_silent) = (lo..s_idx).rev().find(|&k| !voiced(k)) {
                let onset = (last_silent + 1).min(peaks.len() - 1);
                let candidate = to_ms(onset)
                    .saturating_sub(START_LEAD_MS)
                    .saturating_add_signed(offset_ms);
                new_start = candidate.clamp(prev_end, old_end.saturating_sub(MIN_CUE_MS));
            }
        }

        // 2. 终点贴合：落在静音里则回收尾音拖尾，仍在发声则延展到紧邻静音前沿。
        let raw_end = old_end.saturating_add_signed(-offset_ms);
        let e_idx = to_idx(raw_end);
        let max_bwd_end = ((old_end.saturating_sub(new_start)).saturating_sub(MIN_CUE_MS)).min(240);
        if !voiced(e_idx) {
            let lo = to_idx(raw_end.saturating_sub(max_bwd_end));
            if let Some(last_voiced) = (lo..=e_idx).rev().find(|&k| voiced(k)) {
                let candidate = to_ms(last_voiced)
                    .saturating_add(END_TAIL_MS)
                    .saturating_add_signed(offset_ms);
                new_end = candidate.clamp(new_start.saturating_add(MIN_CUE_MS), next_start);
            }
        } else {
            let hi = to_idx(raw_end.saturating_add(180));
            if let Some(first_silent) = ((e_idx + 1)..=hi).find(|&k| !voiced(k)) {
                let candidate = to_ms(first_silent)
                    .saturating_add(END_TAIL_MS)
                    .saturating_add_signed(offset_ms);
                new_end = candidate.clamp(new_start.saturating_add(MIN_CUE_MS), next_start);
            }
        }

        if new_start.abs_diff(old_start) >= SNAP_MIN_DELTA_MS
            || new_end.abs_diff(old_end) >= SNAP_MIN_DELTA_MS
        {
            cues[i].start = new_start;
            cues[i].end = new_end;
            refined += 1;
        }
    }
    refined
}

/// 字幕阅读节奏规范：补足一闪而过的极短字幕停留时间（最低 800ms），并弥合极小闪烁间隙（< 120ms）。
pub(crate) fn normalize_cue_pacing(cues: &mut [Cue], duration_ms: u64) -> usize {
    const MIN_DISPLAY_MS: u64 = 800;
    const MICRO_GAP_MS: u64 = 120;
    let total = cues.len();
    let mut adjusted = 0usize;
    for i in 0..total {
        let limit = if i + 1 < total {
            cues[i + 1].start
        } else {
            duration_ms.max(cues[i].end)
        };
        let old_end = cues[i].end;
        let cur_dur = old_end.saturating_sub(cues[i].start);
        if cur_dur < MIN_DISPLAY_MS && limit > old_end {
            cues[i].end = cues[i].start.saturating_add(MIN_DISPLAY_MS).min(limit);
        }
        if i + 1 < total {
            let gap = cues[i + 1].start.saturating_sub(cues[i].end);
            if gap > 0 && gap < MICRO_GAP_MS {
                cues[i].end = cues[i + 1].start;
            }
        }
        if cues[i].end != old_end {
            adjusted += 1;
        }
    }
    adjusted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_cues_to_waveform_trims_leading_and_trailing_silence() {
        // 20ms 一桶，共 100 桶（2000ms），实际人声在 400ms..1200ms（桶 20..60）
        let mut peaks = vec![0.005f32; 100];
        for p in &mut peaks[20..60] {
            *p = 0.65;
        }
        let mut cues = vec![Cue {
            start: 260,
            end: 1380,
            text: "测试字幕".into(),
            speaker: None,
        }];
        let refined = snap_cues_to_waveform(&mut cues, &peaks, 2000, 0);
        assert_eq!(refined, 1);
        assert!((340..=420).contains(&cues[0].start), "start={}", cues[0].start);
        assert!((1200..=1280).contains(&cues[0].end), "end={}", cues[0].end);
    }

    #[test]
    fn normalize_cue_pacing_extends_flash_cues_and_closes_micro_gaps() {
        let mut cues = vec![
            Cue {
                start: 0,
                end: 400,
                text: "太短".into(),
                speaker: None,
            },
            Cue {
                start: 900,
                end: 1800,
                text: "第二句".into(),
                speaker: None,
            },
        ];
        let adjusted = normalize_cue_pacing(&mut cues, 3000);
        assert_eq!(adjusted, 1);
        // 400ms -> 延展至 800ms，距离下一句 100ms < 120ms 再弥合到 900ms
        assert_eq!(cues[0].end, 900);
    }
}
