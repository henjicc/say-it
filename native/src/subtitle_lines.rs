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
pub(super) fn split(words: &[AlignWord], limit: f64, out: &mut Vec<Cue>) {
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
        out.push(Cue {
            text: full[starts[i]..starts[j]].trim().into(),
            start: words[i].begin_time,
            end: words[j - 1].end_time,
        });
        i = j;
    }
}

pub(super) fn normalize(track: &mut [Cue]) {
    track.sort_by_key(|cue| (cue.start, cue.end));
    let mut end = 0;
    for cue in track {
        cue.start = cue.start.max(end);
        if cue.end <= cue.start {
            cue.end = cue.start + text_align::MIN_LINE_DURATION_MS
        }
        end = cue.end;
    }
}
