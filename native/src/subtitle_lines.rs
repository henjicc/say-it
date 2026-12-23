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
