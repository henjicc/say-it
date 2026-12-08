//! 本地 AI 候选语义打分重排调度器（L2 异步层）：
//! - 纯 CPU `librime` 永远 < 5ms 先出候选，本模块仅在后台防抖触发 `sayit-llm` `score`；
//! - 严格异步延迟预算（400ms 超时即丢弃，绝不阻塞按键）、击键版本号防过期、显著置信度阈值防候选跳动；
//! - 严禁冷加载大模型：仅在 GPU/Apple Silicon 模型已驻留且无语音抢占时运行。

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use crate::ime::protocol::{CandidatePayload, CandidateSource, KeyResponseData};
use crate::ime::screen_context::{format_llm_screen_prefix, CachedScreenContext};
use crate::ime::session::{CandidateOverrideTarget, ImeSessionState};
use crate::state::ImeSettings;

/// 参与 logprob 打分的最大候选数（Top-K）。
pub(crate) const MAX_RERANK_CANDIDATES: usize = 5;
/// 候选打分硬超时预算：后台异步执行不阻塞按键，超时直接丢弃回退纯 Rime。
pub(crate) const RERANK_TIMEOUT: Duration = Duration::from_millis(400);
/// 长句 N-best 展开打分总预算（后台异步执行，任意新击键立即取消）。
const LONG_SENTENCE_TOTAL_BUDGET: Duration = Duration::from_millis(550);
/// 允许追加第 2 轮长句局部修正的已耗时上限（修复一句中两处独立同音错词）。
const LONG_SENTENCE_ROUND2_GATE: Duration = Duration::from_millis(320);
/// 长句 N-best 提升到首位所需的最小总 logprob 优势（克制防跳动）。
const LONG_SENTENCE_MIN_GAIN: f32 = 2.5;
const LONG_SENTENCE_MIN_CHARS: usize = 4;
const LONG_SENTENCE_MAX_CHARS: usize = 24;
const LONG_SENTENCE_ROUND1_LIMIT: usize = 12;
const LONG_SENTENCE_ROUND2_LIMIT: usize = 8;
/// 无屏幕上下文时的默认前缀快照键，确保系统提示 KV 状态同样被引擎缓存复用。
pub(crate) const DEFAULT_RERANK_PREFIX_KEY: &str = "__ime_default_sys__";
/// 无屏幕上下文时的默认系统提示前缀。
pub(crate) const DEFAULT_RERANK_HEAD: &str =
    "<|im_start|>system\n你是中文输入法上下文语言模型，参考上下文精准预测用户输入。<|im_end|>\n<|im_start|>user\n";
/// 显著置信度阈值（完整候选串总 logprob 差值下限）：防止势均力敌时候选反复跳动误选。
pub(crate) const MIN_TOTAL_SCORE_MARGIN: f32 = 2.0;
/// 每字平均 logprob 最小增益：确保长短句场景下提升均具备清晰语义优势。
pub(crate) const MIN_PER_CHAR_SCORE_MARGIN: f32 = 0.65;
/// Rime 原始排位先验惩罚（每落后 1 位所需额外总 logprob 优势），尊重基础词频与用户习惯。
const RANK_PRIOR_PENALTY_PER_SLOT: f32 = 0.5;
/// 触发自动重排的最小拼音字母数（约 2 音节以上）。
const MIN_PINYIN_LETTERS: usize = 4;
/// 视为长句歧义的拼音字母数阈值（达到后使用更短防抖）。
const LONG_SENTENCE_LETTERS: usize = 8;
const SHORT_DEBOUNCE: Duration = Duration::from_millis(90);
const NORMAL_DEBOUNCE: Duration = Duration::from_millis(140);

/// AI 重排应用后的结果包：包含刷新原生候选条所需的快照及与展示位一一对应的底层选词目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RerankResult {
    pub(crate) response: KeyResponseData,
    /// 展示位 `i` 对应的底层动作：
    /// - 常规短/中词重排保留 `EngineIndex(orig_idx)` 以兼容局部选词与 Rime 词频学习；
    /// - 长句 N-best 展开胜出整句使用 `CommitSynthesized(text)` 精准上屏。
    pub(crate) targets: Vec<CandidateOverrideTarget>,
}

/// 高频稳定二字虚词/代词：长句展开时跳过，避免把有限候选配额浪费在无歧义高频词上。
const EXPAND_STOPWORDS_2: &[&str] = &[
    "这个", "那个", "可以", "而且", "现在", "我们", "你们", "他们", "没有", "不是",
    "就是", "已经", "一个", "什么", "怎么", "因为", "所以", "但是", "如果", "虽然",
    "通过", "可能", "应该", "需要", "问题", "很多", "今天", "明天", "昨天", "晚上",
    "下午", "上午", "时候", "一样", "一直", "一起", "比较", "非常", "有点", "一些",
];

fn is_function_char(ch: char) -> bool {
    matches!(
        ch,
        '的' | '了' | '吗' | '呢' | '吧' | '啊' | '哦' | '呀' | '嘛' | '着' | '过' | '在'
            | '是' | '有' | '不' | '我' | '你' | '他' | '她' | '它' | '这' | '那' | '和'
            | '与' | '或' | '把' | '被' | '让' | '给' | '对' | '从' | '到' | '以'
    )
}

/// 将 Rime 组合拼音切分为与汉字等长的精确全拼单音节数组；
/// 遇到已部分选词的混合串、英文或音节数不匹配时返回 `None`，彻底防止错位替换。
pub(crate) fn split_exact_pinyin_syllables(preedit: &str, expected_chars: usize) -> Option<Vec<String>> {
    if !(LONG_SENTENCE_MIN_CHARS..=LONG_SENTENCE_MAX_CHARS).contains(&expected_chars) {
        return None;
    }
    let syls: Vec<String> = preedit
        .split(|c: char| c.is_ascii_whitespace() || c == '\'')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    if syls.len() != expected_chars {
        return None;
    }
    if !syls
        .iter()
        .all(|s| s.bytes().all(|b| b.is_ascii_lowercase()))
    {
        return None;
    }
    Some(syls)
}

/// 内存级反向拼音词典：从 `rime-ice` 的 `8105`/`base`/`ext` 词库构建一次，
/// 用于在 `< 0.1 ms` 内零幻觉展开长句的精确同音 N-best 整句候选，交由 0.6B 模型 `score()` 消歧。
#[derive(Default)]
pub(crate) struct ReverseLexicon {
    /// 精确空格分隔拼音（如 `"wan yi"`、`"bian hao"`、`"tian"`）→ 按词频降序排列的同音词列表。
    by_pinyin: HashMap<String, Vec<(u32, String)>>,
    /// 词条最大词频权重（供 DP 词切分识别真实词边界，不产生跨词垃圾候选）。
    word_weight: HashMap<String, u32>,
}

impl ReverseLexicon {
    fn ingest_dict_file(
        path: &Path,
        max_len: usize,
        min_weight: u32,
        add_reverse: bool,
        rev: &mut HashMap<String, Vec<(u32, String)>>,
        word_weight: &mut HashMap<String, u32>,
    ) {
        let Ok(file) = File::open(path) else {
            return;
        };
        let reader = BufReader::new(file);
        let mut in_body = false;
        for line in reader.lines().map_while(Result::ok) {
            if !in_body {
                if line.starts_with("...") {
                    in_body = true;
                }
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split('\t');
            let Some(word) = parts.next() else {
                continue;
            };
            let Some(py_raw) = parts.next() else {
                continue;
            };
            let char_len = word.chars().count();
            if char_len == 0 || char_len > max_len || !word.chars().all(is_cjk_char) {
                continue;
            }
            let wt = parts
                .next()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(100);
            if wt < min_weight {
                continue;
            }
            word_weight
                .entry(word.to_string())
                .and_modify(|cur| {
                    if wt > *cur {
                        *cur = wt;
                    }
                })
                .or_insert(wt);
            if add_reverse {
                let py = py_raw.trim();
                if !py.is_empty() {
                    rev.entry(py.to_string())
                        .or_default()
                        .push((wt, word.to_string()));
                }
            }
        }
    }

    pub(crate) fn load_from_shared_dir(shared_dir: &Path) -> Option<Self> {
        let cn_dicts = shared_dir.join("cn_dicts");
        if !cn_dicts.is_dir() {
            return None;
        }
        let mut rev: HashMap<String, Vec<(u32, String)>> = HashMap::new();
        let mut word_weight: HashMap<String, u32> = HashMap::new();
        Self::ingest_dict_file(
            &cn_dicts.join("8105.dict.yaml"),
            1,
            500,
            true,
            &mut rev,
            &mut word_weight,
        );
        Self::ingest_dict_file(
            &cn_dicts.join("base.dict.yaml"),
            3,
            200,
            true,
            &mut rev,
            &mut word_weight,
        );
        // `ext.dict.yaml` 仅补充词边界权重（如“网易”“微调”），避免把冷门专词塞入同音展开表。
        Self::ingest_dict_file(
            &cn_dicts.join("ext.dict.yaml"),
            3,
            500,
            false,
            &mut rev,
            &mut word_weight,
        );
        if rev.is_empty() {
            return None;
        }

        let mut by_pinyin = HashMap::with_capacity(rev.len());
        for (py, mut items) in rev {
            items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let cap = if py.contains(' ') { 4 } else { 6 };
            let mut seen = HashSet::with_capacity(cap);
            let mut top = Vec::with_capacity(cap);
            for (wt, w) in items {
                if seen.insert(w.clone()) {
                    top.push((wt, w));
                    if top.len() >= cap {
                        break;
                    }
                }
            }
            by_pinyin.insert(py, top);
        }

        Some(Self {
            by_pinyin,
            word_weight,
        })
    }

    #[cfg(test)]
    pub(crate) fn from_entries(entries: &[(&str, &str, u32)]) -> Self {
        let mut rev: HashMap<String, Vec<(u32, String)>> = HashMap::new();
        let mut word_weight: HashMap<String, u32> = HashMap::new();
        for &(word, py, wt) in entries {
            word_weight
                .entry(word.to_string())
                .and_modify(|cur| {
                    if wt > *cur {
                        *cur = wt;
                    }
                })
                .or_insert(wt);
            if !py.is_empty() {
                rev.entry(py.to_string())
                    .or_default()
                    .push((wt, word.to_string()));
            }
        }
        let mut by_pinyin = HashMap::with_capacity(rev.len());
        for (py, mut items) in rev {
            items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            by_pinyin.insert(py, items);
        }
        Self {
            by_pinyin,
            word_weight,
        }
    }

    fn dp_segment(&self, chars: &[char]) -> Vec<(usize, usize)> {
        let n = chars.len();
        let mut dp = vec![(f64::NEG_INFINITY, 0usize); n + 1];
        dp[0] = (0.0, 0);
        for i in 0..n {
            if !dp[i].0.is_finite() {
                continue;
            }
            for len in 1..=3 {
                if i + len > n {
                    break;
                }
                let word: String = chars[i..i + len].iter().collect();
                let wt = self.word_weight.get(&word).copied().unwrap_or(0);
                let score = if len == 1 {
                    (wt.max(10) as f64).ln() - 9.0
                } else {
                    if wt < 500 {
                        continue;
                    }
                    (wt as f64).ln() + if len == 2 { 2.5 } else { 4.5 }
                };
                let cand = dp[i].0 + score;
                if cand > dp[i + len].0 {
                    dp[i + len] = (cand, i);
                }
            }
        }
        let mut segs = Vec::new();
        let mut cur = n;
        while cur > 0 {
            let prev = dp[cur].1;
            segs.push((prev, cur));
            cur = prev;
        }
        segs.reverse();
        segs
    }

    /// 基于词边界 DP 切分生成与当前拼音 100% 精确同音的长句 N-best 候选列表（第 0 项恒为 `base`）。
    pub(crate) fn expand_long_sentence(
        &self,
        preedit: &str,
        base: &str,
        max_total: usize,
    ) -> Vec<String> {
        let chars: Vec<char> = base.trim().chars().collect();
        let n = chars.len();
        if max_total < 2 || !chars.iter().all(|&c| is_cjk_char(c)) {
            return vec![base.to_string()];
        }
        let Some(syls) = split_exact_pinyin_syllables(preedit, n) else {
            return vec![base.to_string()];
        };

        let segs = self.dp_segment(&chars);
        let mut buckets: Vec<(i32, Vec<String>)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        seen.insert(base.to_string());
        let mut repeated = vec![false; n];

        let replace_span = |start: usize, end: usize, repl: &str| -> String {
            let mut s = String::with_capacity(base.len() + repl.len());
            for &ch in &chars[..start] {
                s.push(ch);
            }
            s.push_str(repl);
            for &ch in &chars[end..] {
                s.push(ch);
            }
            s
        };

        // 1. 叠字同音展开（如“臭臭”→“丑丑”/“瞅瞅”）
        for i in 0..n.saturating_sub(1) {
            if chars[i] == chars[i + 1] && syls[i] == syls[i + 1] {
                repeated[i] = true;
                repeated[i + 1] = true;
                if let Some(entries) = self.by_pinyin.get(&syls[i]) {
                    let mut alts = Vec::new();
                    for (wt, ch_str) in entries.iter().take(6) {
                        if *wt >= 20_000 && ch_str.chars().next() != Some(chars[i]) {
                            let doubled = format!("{ch_str}{ch_str}");
                            let cand = replace_span(i, i + 2, &doubled);
                            if seen.insert(cand.clone()) {
                                alts.push(cand);
                            }
                        }
                    }
                    if !alts.is_empty() {
                        buckets.push((102, alts));
                    }
                }
            }
        }

        // 2. 按 DP 词边界展开三字/二字/孤立单字及相邻跨界错切修复
        for &(s, e) in &segs {
            let len = e - s;
            let cur: String = chars[s..e].iter().collect();
            if len == 3 {
                let py3 = format!("{} {} {}", syls[s], syls[s + 1], syls[s + 2]);
                if let Some(entries) = self.by_pinyin.get(&py3) {
                    let mut alts = Vec::new();
                    for (wt, w) in entries.iter().take(3) {
                        if *wt >= 5_000 && w != &cur {
                            let cand = replace_span(s, e, w);
                            if seen.insert(cand.clone()) {
                                alts.push(cand);
                            }
                        }
                    }
                    if !alts.is_empty() {
                        let prio = 105 + if e == n { 10 } else { 0 };
                        buckets.push((prio, alts));
                    }
                }
            } else if len == 2 {
                if EXPAND_STOPWORDS_2.contains(&cur.as_str()) || (repeated[s] && repeated[s + 1]) {
                    continue;
                }
                let py2 = format!("{} {}", syls[s], syls[s + 1]);
                let cur_wt = self.word_weight.get(&cur).copied().unwrap_or(0);
                if let Some(entries) = self.by_pinyin.get(&py2) {
                    let mut alts = Vec::new();
                    let mut max_alt_wt = 0u32;
                    for (wt, w) in entries.iter().take(4) {
                        if w == &cur || *wt < 1_500 {
                            continue;
                        }
                        if cur_wt >= 80_000 && *wt < 5_000 {
                            continue;
                        }
                        let cand = replace_span(s, e, w);
                        if seen.insert(cand.clone()) {
                            alts.push(cand);
                            if *wt > max_alt_wt {
                                max_alt_wt = *wt;
                            }
                        }
                    }
                    if !alts.is_empty() {
                        let prio = if e == n || cur_wt < 20_000 || max_alt_wt >= 20_000 {
                            98
                        } else {
                            75
                        };
                        buckets.push((prio, alts));
                    }
                }
            } else if len == 1 {
                if repeated[s] || is_function_char(chars[s]) {
                    continue;
                }
                // 孤立实词单字同音替换（如“还没天求和公式”→“还没填求和公式”）
                if let Some(entries) = self.by_pinyin.get(&syls[s]) {
                    let mut alts = Vec::new();
                    for (wt, ch_str) in entries.iter().take(6) {
                        if *wt >= 20_000 && ch_str != &cur {
                            let cand = replace_span(s, e, ch_str);
                            if seen.insert(cand.clone()) {
                                alts.push(cand);
                            }
                        }
                    }
                    if !alts.is_empty() {
                        buckets.push((100, alts));
                    }
                }
                // 仅在紧邻孤立单字处尝试二字跨界重构（如“开泰|就”→“开|太久”），不破坏强词内部边界
                for a in [s.checked_sub(1), Some(s)].into_iter().flatten() {
                    if a + 2 > n || repeated[a] || repeated[a + 1] {
                        continue;
                    }
                    if is_function_char(chars[a]) && is_function_char(chars[a + 1]) {
                        continue;
                    }
                    let py2 = format!("{} {}", syls[a], syls[a + 1]);
                    let cur2: String = chars[a..a + 2].iter().collect();
                    if let Some(entries) = self.by_pinyin.get(&py2) {
                        let mut alts = Vec::new();
                        for (wt, w) in entries.iter().take(2) {
                            if *wt >= 3_000 && w != &cur2 {
                                let cand = replace_span(a, a + 2, w);
                                if seen.insert(cand.clone()) {
                                    alts.push(cand);
                                }
                            }
                        }
                        if !alts.is_empty() {
                            buckets.push((104, alts));
                        }
                    }
                }
            }
        }

        buckets.sort_by(|a, b| b.0.cmp(&a.0));
        let mut out = Vec::with_capacity(max_total);
        out.push(base.to_string());

        let high: Vec<&Vec<String>> = buckets
            .iter()
            .filter(|(p, _)| *p >= 95)
            .map(|(_, alts)| alts)
            .collect();
        let low: Vec<&Vec<String>> = buckets
            .iter()
            .filter(|(p, _)| *p < 95)
            .map(|(_, alts)| alts)
            .collect();

        for group in [high, low] {
            let max_depth = group.iter().map(|v| v.len()).max().unwrap_or(0);
            for d in 0..max_depth {
                for alts in &group {
                    if let Some(cand) = alts.get(d) {
                        out.push(cand.clone());
                        if out.len() >= max_total {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }
}

/// 判断当前 Rime 响应是否满足长句 N-best 展开条件（纯 Rime 仅给出 1 个整句候选，无同跨度竞品）。
pub(crate) fn can_expand_long_sentence(base: &KeyResponseData) -> bool {
    let Some(first) = base.candidates.first() else {
        return false;
    };
    let text = first.text.trim();
    let char_len = text.chars().count();
    if !(LONG_SENTENCE_MIN_CHARS..=LONG_SENTENCE_MAX_CHARS).contains(&char_len) {
        return false;
    }
    if !text.chars().all(is_cjk_char) {
        return false;
    }
    split_exact_pinyin_syllables(&base.preedit, char_len).is_some()
}

/// 将长句 N-best 胜出整句注入候选列表首位，保留原有 Rime 候选及精确引擎索引以便随时回选。
pub(crate) fn build_synthesized_rerank_result(
    base: &KeyResponseData,
    winning_text: String,
) -> RerankResult {
    let mut candidates = Vec::with_capacity(base.candidates.len() + 1);
    let mut targets = Vec::with_capacity(base.candidates.len() + 1);
    candidates.push(CandidatePayload {
        text: winning_text.clone(),
        comment: "语义".to_string(),
        label: "1".to_string(),
        source: CandidateSource::AiReranked,
    });
    targets.push(CandidateOverrideTarget::CommitSynthesized(
        winning_text.clone(),
    ));
    for (orig_idx, cand) in base.candidates.iter().enumerate() {
        if cand.text != winning_text {
            candidates.push(cand.clone());
            targets.push(CandidateOverrideTarget::EngineIndex(orig_idx));
        }
    }
    for (idx, cand) in candidates.iter_mut().enumerate() {
        cand.label = (idx + 1).to_string();
    }
    let mut updated = base.clone();
    updated.candidates = candidates;
    updated.highlighted = 0;
    RerankResult {
        response: updated,
        targets,
    }
}

fn pinyin_letter_count(preedit: &str) -> usize {
    preedit
        .bytes()
        .filter(|b| b.is_ascii_alphabetic())
        .count()
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2A6DF
    )
}

fn is_emoji_or_pictograph(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x2600..=0x27BF
            | 0xFE00..=0xFE0F
            | 0x1F000..=0x1FAFF
            | 0x200D
    )
}

/// 仅允许真实中英文词句参与语义重排，绝不把 emoji 或纯符号提升到首位。
pub(crate) fn is_rerankable_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut has_word_char = false;
    for ch in trimmed.chars() {
        if is_emoji_or_pictograph(ch) {
            return false;
        }
        if is_cjk_char(ch) || ch.is_ascii_alphanumeric() {
            has_word_char = true;
        }
    }
    has_word_char
}

/// 筛选真正可与首位候选竞争的同跨度语义候选项索引（第 0 项始终为基准）：
/// 过滤 emoji/纯符号以及字数短于首位的局部切分词（例如不拿 2 字词替换 8 字整句）。
pub(crate) fn eligible_rerank_indices(base: &KeyResponseData) -> Vec<usize> {
    let k = base.candidates.len().min(MAX_RERANK_CANDIDATES);
    if k < 2 || !is_rerankable_text(&base.candidates[0].text) {
        return Vec::new();
    }
    let base_chars = base.candidates[0].text.trim().chars().count();
    let mut indices = Vec::with_capacity(k);
    indices.push(0);
    for (idx, cand) in base.candidates.iter().enumerate().take(k).skip(1) {
        if !is_rerankable_text(&cand.text) {
            continue;
        }
        let cand_chars = cand.text.trim().chars().count();
        if cand_chars < base_chars {
            continue;
        }
        indices.push(idx);
    }
    if indices.len() < 2 {
        Vec::new()
    } else {
        indices
    }
}

pub(crate) fn should_trigger_rerank(
    settings: &ImeSettings,
    session: &ImeSessionState,
    response: &KeyResponseData,
) -> bool {
    if !settings.enabled || !settings.ai_rerank_enabled {
        return false;
    }
    if session.is_protected() || session.ascii_mode {
        return false;
    }
    if !response.composing || response.page != 0 || response.candidates.is_empty() {
        return false;
    }
    // 用户已经主动移动候选高亮离开首位时，绝不再触发重排把高亮闪回首位。
    if response.highlighted != 0 {
        return false;
    }
    // 首位已命中屏幕热词时礼让屏幕专词，避免被通用语言模型压下去。
    if response.candidates[0].source == CandidateSource::ScreenHotword {
        return false;
    }
    if pinyin_letter_count(&response.preedit) < MIN_PINYIN_LETTERS {
        return false;
    }
    eligible_rerank_indices(response).len() >= 2 || can_expand_long_sentence(response)
}

pub(crate) fn rerank_debounce_delay(preedit: &str) -> Duration {
    if pinyin_letter_count(preedit) >= LONG_SENTENCE_LETTERS {
        SHORT_DEBOUNCE
    } else {
        NORMAL_DEBOUNCE
    }
}

/// 构造复用屏幕上下文前缀快照的打分前缀，返回 `(prefix_key, screen_prefix, full_prefix)`。
/// `full_prefix` 前段与 `screen_prefix` 逐字节一致，使 `score` 仅缓存纯屏幕前缀而不覆写为带前文的整段 prompt。
pub(crate) fn build_rerank_prefix(
    screen: Option<&CachedScreenContext>,
    recent_committed: &str,
) -> (Option<String>, Option<String>, String) {
    let (prefix_key, screen_prefix, head) = match screen {
        Some(ctx) if !ctx.summary.is_empty() => {
            let sp = format_llm_screen_prefix(&ctx.summary);
            (Some(ctx.context_key.clone()), Some(sp.clone()), sp)
        }
        _ => (
            Some(DEFAULT_RERANK_PREFIX_KEY.to_string()),
            Some(DEFAULT_RERANK_HEAD.to_string()),
            DEFAULT_RERANK_HEAD.to_string(),
        ),
    };
    let prev = recent_committed.trim().replace("<|", "< |");
    let full_prefix = if prev.is_empty() {
        // 无前文时补齐润色模型的 `<dictate>` 起始标记，避免首 token 期望协议标签导致中文候选分数整体塌陷。
        format!(
            "{head}请续写用户正在输入的词语。<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n<dictate>"
        )
    } else {
        format!(
            "{head}已输入前文：{prev}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n{prev}"
        )
    };
    (prefix_key, screen_prefix, full_prefix)
}

/// 根据 `score` 返回的完整串 total logprob 与对应候选索引列表决定是否执行克制重排。
/// 仅当某非首位合法候选在总分与字均分上均显著超越原首位（并计入 Rime 排位先验）时才提升至首位。
pub(crate) fn apply_rerank_scores_for_indices(
    base: &KeyResponseData,
    scored_indices: &[usize],
    scores: &[f32],
) -> Option<RerankResult> {
    if scored_indices.len() < 2
        || scored_indices[0] != 0
        || scores.len() < scored_indices.len()
    {
        return None;
    }
    let baseline = scores[0];
    if !baseline.is_finite() {
        return None;
    }
    let base_chars = base.candidates.first()?.text.trim().chars().count().max(1) as f32;
    let baseline_per_char = baseline / base_chars;

    let mut best_orig_idx = 0usize;
    let mut best_advantage = 0.0f32;

    for (&orig_idx, &score) in scored_indices.iter().zip(scores.iter()).skip(1) {
        if !score.is_finite() {
            continue;
        }
        let Some(cand) = base.candidates.get(orig_idx) else {
            continue;
        };
        if !is_rerankable_text(&cand.text) {
            continue;
        }
        let cand_chars = cand.text.trim().chars().count();
        if (cand_chars as f32) < base_chars {
            continue;
        }
        let per_char_gain = (score / cand_chars.max(1) as f32) - baseline_per_char;
        let total_gain = if cand_chars == base_chars as usize {
            score - baseline
        } else {
            per_char_gain * base_chars
        };
        let required_total =
            MIN_TOTAL_SCORE_MARGIN + (orig_idx as f32) * RANK_PRIOR_PENALTY_PER_SLOT;
        if total_gain >= required_total
            && per_char_gain >= MIN_PER_CHAR_SCORE_MARGIN
            && total_gain > best_advantage
        {
            best_advantage = total_gain;
            best_orig_idx = orig_idx;
        }
    }

    if best_orig_idx == 0 {
        return None;
    }

    let mut reordered: Vec<CandidatePayload> = Vec::with_capacity(base.candidates.len());
    let mut targets: Vec<CandidateOverrideTarget> = Vec::with_capacity(base.candidates.len());
    let mut promoted = base.candidates[best_orig_idx].clone();
    promoted.source = CandidateSource::AiReranked;
    if promoted.comment.is_empty() {
        promoted.comment = "语义".to_string();
    }
    reordered.push(promoted);
    targets.push(CandidateOverrideTarget::EngineIndex(best_orig_idx));

    for (idx, cand) in base.candidates.iter().enumerate() {
        if idx != best_orig_idx {
            reordered.push(cand.clone());
            targets.push(CandidateOverrideTarget::EngineIndex(idx));
        }
    }
    for (idx, cand) in reordered.iter_mut().enumerate() {
        cand.label = (idx + 1).to_string();
    }

    let mut updated = base.clone();
    updated.candidates = reordered;
    updated.highlighted = 0;

    Some(RerankResult {
        response: updated,
        targets,
    })
}

/// 便捷重载：当 `scores` 对应前 `k` 个连续候选时直接调用 `apply_rerank_scores_for_indices`。
#[cfg(test)]
pub(crate) fn apply_rerank_scores(
    base: &KeyResponseData,
    scores: &[f32],
) -> Option<RerankResult> {
    let k = base.candidates.len().min(MAX_RERANK_CANDIDATES).min(scores.len());
    let indices: Vec<usize> = (0..k).collect();
    apply_rerank_scores_for_indices(base, &indices, &scores[..k])
}

/// 每个会话的重排版本号与在途任务句柄管理：任意新击键、翻页、选词、失焦或进入密码框
/// 立即递增版本号并 `abort()` 在途异步任务，触发 `Withdraw::drop` 向 `sayit-llm` 发送 `cancel`。
#[derive(Default)]
pub(crate) struct ImeAiReranker {
    generations: Mutex<HashMap<u64, u64>>,
    inflight: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    lexicon: RwLock<Option<Arc<ReverseLexicon>>>,
}

impl ImeAiReranker {
    /// 后台加载 `rime-ice` 反向拼音词典，供长句 N-best 零幻觉展开使用（绝不阻塞主线程）。
    pub(crate) fn reload_lexicon(self: &Arc<Self>, shared_dir: &Path) {
        let dir = shared_dir.to_path_buf();
        let reranker = Arc::clone(self);
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let loaded = ReverseLexicon::load_from_shared_dir(&dir).map(Arc::new);
            let keys = loaded.as_ref().map(|l| l.by_pinyin.len()).unwrap_or(0);
            if let Ok(mut guard) = reranker.lexicon.write() {
                *guard = loaded;
            }
            crate::application::diagnostics::event(
                "info",
                "ime.ai.lexiconLoaded",
                serde_json::json!({
                    "keys": keys,
                    "elapsedMs": started.elapsed().as_millis() as u64,
                }),
            );
        });
    }

    fn current_lexicon(&self) -> Option<Arc<ReverseLexicon>> {
        self.lexicon.read().ok().and_then(|g| g.clone())
    }
    fn abort_inflight(&self, session_id: u64) {
        if let Ok(mut map) = self.inflight.lock() {
            if let Some(handle) = map.remove(&session_id) {
                handle.abort();
            }
        }
    }

    pub(crate) fn bump_generation(&self, session_id: u64) -> u64 {
        self.abort_inflight(session_id);
        let Ok(mut map) = self.generations.lock() else {
            return 0;
        };
        let next = map.get(&session_id).copied().unwrap_or(0).wrapping_add(1);
        map.insert(session_id, next);
        next
    }

    pub(crate) fn is_current(&self, session_id: u64, gen: u64) -> bool {
        self.generations
            .lock()
            .ok()
            .and_then(|map| map.get(&session_id).copied())
            == Some(gen)
    }

    pub(crate) fn clear_session(&self, session_id: u64) {
        self.abort_inflight(session_id);
        if let Ok(mut map) = self.generations.lock() {
            map.remove(&session_id);
        }
    }

    /// 异步调度一次候选重排，绝不阻塞按键 IPC 线程；结果通过回调安全回填。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn schedule<F>(
        self: &Arc<Self>,
        session_id: u64,
        key_revision: u64,
        base_response: KeyResponseData,
        screen: Option<CachedScreenContext>,
        recent_committed: String,
        on_ready: F,
    ) where
        F: FnOnce(u64, u64, RerankResult) + Send + 'static,
    {
        let gen = self.bump_generation(session_id);
        if !crate::providers::local_llm::is_ime_gpu_ready() {
            return;
        }
        let delay = rerank_debounce_delay(&base_response.preedit);
        let reranker = Arc::clone(self);

        let handle = tauri::async_runtime::spawn(async move {
            tokio::time::sleep(delay).await;
            if !reranker.is_current(session_id, gen) {
                return;
            }
            if !crate::providers::local_llm::is_ime_gpu_ready() {
                return;
            }
            let scored_indices = eligible_rerank_indices(&base_response);
            let started = std::time::Instant::now();
            let (prefix_key, screen_prefix, prefix) =
                build_rerank_prefix(screen.as_ref(), &recent_committed);

            if scored_indices.len() >= 2 {
                let candidates: Vec<String> = scored_indices
                    .iter()
                    .map(|&idx| base_response.candidates[idx].text.clone())
                    .collect();
                let scores = match crate::providers::local_llm::score_ime_candidates(
                    prefix_key,
                    screen_prefix,
                    prefix,
                    candidates,
                    RERANK_TIMEOUT,
                )
                .await
                {
                    Ok(Some(scores)) => scores,
                    Ok(None) => {
                        crate::application::diagnostics::event(
                            "debug",
                            "ime.ai.rerankSkipped",
                            serde_json::json!({ "elapsedMs": started.elapsed().as_millis() as u64 }),
                        );
                        return;
                    }
                    Err(_) => {
                        crate::application::diagnostics::event(
                            "warn",
                            "ime.ai.rerankFailed",
                            serde_json::json!({ "elapsedMs": started.elapsed().as_millis() as u64 }),
                        );
                        return;
                    }
                };
                if !reranker.is_current(session_id, gen) {
                    return;
                }
                let elapsed_ms = started.elapsed().as_millis() as u64;
                if let Some(result) =
                    apply_rerank_scores_for_indices(&base_response, &scored_indices, &scores)
                {
                    let promoted_from = match result.targets.first() {
                        Some(CandidateOverrideTarget::EngineIndex(idx)) => *idx,
                        _ => 0,
                    };
                    crate::application::diagnostics::event(
                        "info",
                        "ime.ai.rerankApplied",
                        serde_json::json!({
                            "mode": "native",
                            "promotedFrom": promoted_from,
                            "candidateCount": scores.len(),
                            "elapsedMs": elapsed_ms,
                        }),
                    );
                    on_ready(session_id, key_revision, result);
                } else {
                    crate::application::diagnostics::event(
                        "debug",
                        "ime.ai.rerankKeptBase",
                        serde_json::json!({
                            "mode": "native",
                            "candidateCount": scores.len(),
                            "elapsedMs": elapsed_ms,
                        }),
                    );
                }
                return;
            }

            // 长句整句展开路径：纯 Rime 仅给出 1 个整句候选时，通过内存反向词典展开精确同音 N-best，
            // 交由专用 0.6B 模型打分消歧（零幻觉，最多 2 轮以支持修复一句中的两处独立错词）。
            if !can_expand_long_sentence(&base_response) {
                return;
            }
            let Some(lexicon) = reranker.current_lexicon() else {
                return;
            };
            let base_text = base_response.candidates[0].text.trim().to_string();
            let mut current = base_text.clone();
            let mut total_gain = 0.0f32;
            let mut rounds = 0u8;
            let mut total_candidates = 0usize;

            for round in 0..2 {
                if !reranker.is_current(session_id, gen) {
                    return;
                }
                let limit = if round == 0 {
                    LONG_SENTENCE_ROUND1_LIMIT
                } else {
                    LONG_SENTENCE_ROUND2_LIMIT
                };
                let candidates = lexicon.expand_long_sentence(&base_response.preedit, &current, limit);
                if candidates.len() < 2 {
                    break;
                }
                let Some(remaining) = LONG_SENTENCE_TOTAL_BUDGET.checked_sub(started.elapsed())
                else {
                    break;
                };
                if remaining < Duration::from_millis(80) {
                    break;
                }
                total_candidates += candidates.len();
                let scores = match crate::providers::local_llm::score_ime_candidates(
                    prefix_key.clone(),
                    screen_prefix.clone(),
                    prefix.clone(),
                    candidates.clone(),
                    remaining,
                )
                .await
                {
                    Ok(Some(scores)) if scores.len() == candidates.len() => scores,
                    _ => break,
                };
                if !reranker.is_current(session_id, gen) {
                    return;
                }
                let baseline = scores[0];
                if !baseline.is_finite() {
                    break;
                }
                let mut best_idx = 0usize;
                let mut best_gain = 0.0f32;
                for (idx, &sc) in scores.iter().enumerate().skip(1) {
                    if !sc.is_finite() {
                        continue;
                    }
                    let gain = sc - baseline;
                    if gain >= LONG_SENTENCE_MIN_GAIN && gain > best_gain {
                        best_gain = gain;
                        best_idx = idx;
                    }
                }
                rounds += 1;
                if best_idx == 0 {
                    break;
                }
                current = candidates[best_idx].clone();
                total_gain += best_gain;
                if started.elapsed() >= LONG_SENTENCE_ROUND2_GATE {
                    break;
                }
            }

            if !reranker.is_current(session_id, gen) {
                return;
            }
            let elapsed_ms = started.elapsed().as_millis() as u64;
            if current != base_text {
                let result = build_synthesized_rerank_result(&base_response, current);
                crate::application::diagnostics::event(
                    "info",
                    "ime.ai.rerankApplied",
                    serde_json::json!({
                        "mode": "long_sentence_nbest",
                        "rounds": rounds,
                        "candidateCount": total_candidates,
                        "gain": (total_gain * 100.0).round() / 100.0,
                        "elapsedMs": elapsed_ms,
                    }),
                );
                on_ready(session_id, key_revision, result);
            } else if rounds > 0 {
                crate::application::diagnostics::event(
                    "debug",
                    "ime.ai.rerankKeptBase",
                    serde_json::json!({
                        "mode": "long_sentence_nbest",
                        "rounds": rounds,
                        "candidateCount": total_candidates,
                        "elapsedMs": elapsed_ms,
                    }),
                );
            }
        });
        if let Ok(mut map) = self.inflight.lock() {
            if self.is_current(session_id, gen) {
                map.insert(session_id, handle.inner().abort_handle());
            } else {
                handle.abort();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ime::protocol::ImeStatusPayload;

    fn sample_response(preedit: &str, texts: &[&str], first_source: CandidateSource) -> KeyResponseData {
        KeyResponseData {
            eaten: true,
            commit: String::new(),
            preedit: preedit.into(),
            cursor: preedit.len() as i32,
            composing: true,
            status: ImeStatusPayload::default(),
            config: Default::default(),
            candidates: texts
                .iter()
                .enumerate()
                .map(|(i, t)| CandidatePayload {
                    text: (*t).into(),
                    comment: String::new(),
                    label: (i + 1).to_string(),
                    source: if i == 0 {
                        first_source
                    } else {
                        CandidateSource::Normal
                    },
                })
                .collect(),
            highlighted: 0,
            page: 0,
            is_last_page: true,
        }
    }

    #[test]
    fn rerank_promotes_candidate_only_when_score_margin_is_significant() {
        let base = sample_response("shengyin", &["生因", "声音", "省银"], CandidateSource::Normal);

        // 总分差值不足阈值（1.0 < 2.5）：克制不跳动。
        assert!(apply_rerank_scores(&base, &[-6.0, -5.0, -9.5]).is_none());

        // 总分差值与字均增益均超过阈值（+4.0 >= 2.5，字均 +2.0 >= 0.65）：提升“声音”到首位。
        let reranked = apply_rerank_scores(&base, &[-8.0, -4.0, -9.5]).expect("应触发重排");
        assert_eq!(reranked.response.candidates[0].text, "声音");
        assert_eq!(reranked.response.candidates[0].source, CandidateSource::AiReranked);
        assert_eq!(reranked.response.candidates[0].label, "1");
        assert_eq!(reranked.response.candidates[1].text, "生因");
        assert_eq!(reranked.response.candidates[1].label, "2");
        assert_eq!(
            reranked.targets,
            vec![
                CandidateOverrideTarget::EngineIndex(1),
                CandidateOverrideTarget::EngineIndex(0),
                CandidateOverrideTarget::EngineIndex(2),
            ]
        );
    }

    #[test]
    fn long_sentence_nbest_expands_homophones_orphans_and_cross_boundary_cleanly() {
        let lex = ReverseLexicon::from_entries(&[
            ("那", "na", 500_000),
            ("你", "ni", 500_000),
            ("说", "shuo", 500_000),
            ("这", "zhe", 500_000),
            ("个", "ge", 500_000),
            ("微调", "wei tiao", 10_000),
            ("编号", "bian hao", 500_000),
            ("变好", "bian hao", 12_870),
            ("臭", "chou", 80_000),
            ("丑", "chou", 60_000),
            ("网易", "", 25_000),
            ("万一", "wan yi", 148_685),
            ("玩意", "wan yi", 30_755),
            ("可以", "ke yi", 800_000),
            ("去掉", "qu diao", 90_000),
            ("吗", "ma", 500_000),
            ("的", "de", 900_000),
            ("还没", "hai mei", 100_000),
            ("天", "tian", 6_000_000),
            ("填", "tian", 47_816),
            ("求和", "qiu he", 20_000),
            ("公式", "gong shi", 60_000),
            ("开泰", "kai tai", 3_000),
            ("太久", "tai jiu", 52_345),
            ("就", "jiu", 900_000),
            ("赤脚", "chi jiao", 18_130),
            ("迟交", "chi jiao", 2_905),
        ]);

        // 1. 句尾同音词展开：微调编号 -> 微调变好
        let c1 = lex.expand_long_sentence(
            "zhe ge wei tiao bian hao",
            "这个微调编号",
            12,
        );
        assert_eq!(c1[0], "这个微调编号");
        assert!(c1.contains(&"这个微调变好".to_string()));

        // 2. 叠字 + 专词同音展开：这个臭臭的网易可以去掉吗 -> 含 丑丑 与 玩意
        let c2 = lex.expand_long_sentence(
            "zhe ge chou chou de wan yi ke yi qu diao ma",
            "这个臭臭的网易可以去掉吗",
            12,
        );
        assert!(c2.contains(&"这个丑丑的网易可以去掉吗".to_string()));
        assert!(c2.contains(&"这个臭臭的玩意可以去掉吗".to_string()));

        // 3. 孤立单字同音替换：还没天求和公式 -> 还没填求和公式
        let c3 = lex.expand_long_sentence(
            "hai mei tian qiu he gong shi",
            "还没天求和公式",
            12,
        );
        assert!(c3.contains(&"还没填求和公式".to_string()));

        // 4. 跨界错切修复 + 同音二字词：开泰就赤脚 -> 含 开太久赤脚 与 开泰就迟交
        let c4 = lex.expand_long_sentence("kai tai jiu chi jiao", "开泰就赤脚", 12);
        assert!(c4.contains(&"开太久赤脚".to_string()));
        assert!(c4.contains(&"开泰就迟交".to_string()));

        // 5. 合成整句结果包应把胜出整句放在首位并保留原候选的 EngineIndex
        let base = sample_response("zhe ge wei tiao bian hao", &["这个微调编号", "这个"], CandidateSource::Normal);
        assert!(can_expand_long_sentence(&base));
        let res = build_synthesized_rerank_result(&base, "这个微调变好".to_string());
        assert_eq!(res.response.candidates[0].text, "这个微调变好");
        assert_eq!(res.response.candidates[0].comment, "语义");
        assert_eq!(res.response.candidates[0].source, CandidateSource::AiReranked);
        assert_eq!(
            res.targets,
            vec![
                CandidateOverrideTarget::CommitSynthesized("这个微调变好".to_string()),
                CandidateOverrideTarget::EngineIndex(0),
                CandidateOverrideTarget::EngineIndex(1),
            ]
        );
    }

    #[test]
    fn rerank_prefix_caches_default_system_head_without_screen_context() {
        let (key, screen_prefix, prefix) = build_rerank_prefix(None, "");
        assert_eq!(key.as_deref(), Some(DEFAULT_RERANK_PREFIX_KEY));
        assert_eq!(screen_prefix.as_deref(), Some(DEFAULT_RERANK_HEAD));
        assert!(prefix.starts_with(DEFAULT_RERANK_HEAD));
    }

    #[test]
    fn rerank_blocks_emojis_and_shorter_partial_candidates() {
        // 整句 8 字候选绝不被 2 字局部词或 emoji 顶掉。
        let full_sentence = sample_response(
            "ganjuexiaoguobushihenhao",
            &["感觉效果不是很好", "感觉", "肝厥", "柑橘", "🍊"],
            CandidateSource::Normal,
        );
        assert!(eligible_rerank_indices(&full_sentence).is_empty());
        assert!(apply_rerank_scores(&full_sentence, &[-20.0, -4.0, -6.0, -5.0, -2.0]).is_none());

        // 同长度 2 字候选中剔除 emoji，仅在真实汉字词间比较。
        let two_char = sample_response(
            "ganjue",
            &["感觉", "肝厥", "柑橘", "🍊", "甘菊"],
            CandidateSource::Normal,
        );
        assert_eq!(eligible_rerank_indices(&two_char), vec![0, 1, 2, 4]);
        // 即使给 emoji 人为高分也绝不提升。
        assert!(apply_rerank_scores(&two_char, &[-8.0, -20.0, -14.0, -1.0, -19.0]).is_none());
    }

    #[test]
    fn trigger_gate_respects_password_field_settings_and_screen_hotword_priority() {
        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.ai_rerank_enabled = true;

        let mut sess = ImeSessionState::default();
        let normal = sample_response("ceshiyuju", &["测试语句", "侧室语句"], CandidateSource::Normal);
        assert!(should_trigger_rerank(&settings, &sess, &normal));
        assert_eq!(rerank_debounce_delay(&normal.preedit), SHORT_DEBOUNCE);

        // 密码框绝不触发重排
        sess.is_password = true;
        assert!(!should_trigger_rerank(&settings, &sess, &normal));
        sess.is_password = false;

        // 用户移动候选高亮后不再触发重排，避免把高亮闪回首位
        let mut moved = normal.clone();
        moved.highlighted = 1;
        assert!(!should_trigger_rerank(&settings, &sess, &moved));

        // 首位已是屏幕热词时不覆盖
        let hw_first = sample_response("shuoba", &["说吧", "说话"], CandidateSource::ScreenHotword);
        assert!(!should_trigger_rerank(&settings, &sess, &hw_first));

        // 拼音太短不触发
        let short = sample_response("ni", &["你", "拟"], CandidateSource::Normal);
        assert!(!should_trigger_rerank(&settings, &sess, &short));
    }

    #[test]
    fn rerank_prefix_aligns_with_warm_prefix_cache() {
        let ctx = CachedScreenContext {
            window_key: (1, 2),
            context_key: "deadbeef".into(),
            app_name: "Code".into(),
            window_title: None,
            summary: "讨论本地大模型推理".into(),
            is_code_editor: true,
            updated_at: std::time::Instant::now(),
        };
        let (key, screen_prefix, prefix) = build_rerank_prefix(Some(&ctx), "我们正在优化");
        assert_eq!(key.as_deref(), Some("deadbeef"));
        assert_eq!(screen_prefix.as_deref(), Some(format_llm_screen_prefix(&ctx.summary).as_str()));
        assert!(prefix.starts_with(&format_llm_screen_prefix(&ctx.summary)));
        assert!(prefix.ends_with("我们正在优化"));
    }

    #[tokio::test]
    async fn bump_generation_aborts_inflight_rerank_task_immediately() {
        let reranker = ImeAiReranker::default();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        struct DropSignal(Option<tokio::sync::oneshot::Sender<()>>);
        impl Drop for DropSignal {
            fn drop(&mut self) {
                if let Some(tx) = self.0.take() {
                    let _ = tx.send(());
                }
            }
        }
        let handle = tokio::spawn(async move {
            let _sig = DropSignal(Some(done_tx));
            let _ = started_tx.send(());
            std::future::pending::<()>().await;
        });
        reranker
            .inflight
            .lock()
            .unwrap()
            .insert(7, handle.abort_handle());
        started_rx.await.unwrap();
        reranker.bump_generation(7);
        tokio::time::timeout(Duration::from_secs(1), done_rx)
            .await
            .expect("bump_generation 应立即 abort 在途任务并触发资源释放")
            .unwrap();
    }
}
