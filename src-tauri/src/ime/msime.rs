//! 水杉解码和学习由 Session 持有。TSF 的每个输入上下文有独立组字和选词状态。
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, RwLock};

use super::dictionary::{resolve_effective_schema_id, schema_display_name, ImeDirs};
#[cfg(windows)]
use super::neural;
use super::protocol::{
    CandidatePayload, CandidateSource, ImeStatusPayload, KeyEventPayload, KeyResponseData,
};
use super::session::*;
use crate::state::{ImeRankingMode, ImeSettings};
use msime_engine::{
    fuzzy_rule, prepare_runtime_paths, request_autocorrect_mask, Command, DictionaryAccess,
    KeyResult, SchemeSet, SchemeType, Session, SessionOptions, ShuangpinProfileKind,
};

const IBUS_LOCK_MASK: u32 = 1 << 1;

/// 每页最多叠加的内存级屏幕热词数量，避免挤占常规拼音候选位。
const MAX_MERGED_HOTWORDS: usize = 2;

/// 内存级会话热词条目（供屏幕上下文热词注入，击键时零磁盘开销）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionHotwordEntry {
    pub(crate) text: String,
    /// 对应拼音或编码（支持带空格/大写，内部自动规整为纯小写 ASCII）。
    pub(crate) code: String,
    pub(crate) weight: i32,
}

/// 合并展示列表中每个展示位对应的真实来源，彻底消除重名去重后的索引偏移误差。
#[derive(Clone, Debug, PartialEq, Eq)]
enum PageEntrySource {
    Hotword(String),
    Engine(usize),
}

fn normalize_code(raw: &str) -> String {
    raw.bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| (b as char).to_ascii_lowercase())
        .collect()
}

/// 命中输入编码的热词结果，显式区分完全匹配与前缀匹配。
#[derive(Clone, Debug, PartialEq, Eq)]
struct MatchedHotword {
    pub(crate) entry: SessionHotwordEntry,
    pub(crate) exact: bool,
}

fn is_ascii_only(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii())
}

fn matches_prefix_strict(raw_input: &str, query: &str, key: &str, entry_text: &str) -> bool {
    // 2 字符极短输入（如 "AI"、"vs"、"ni"）不做前缀发散，避免把长标识符挤进候选栏。
    if query.len() < 3 || !key.starts_with(query) {
        return false;
    }
    // 3 字符输入要求至少覆盖目标编码一半，4 字符及以上允许更长专词补全。
    if query.len() < 4 && query.len() * 2 < key.len() {
        return false;
    }
    // 用户显式输入全大写缩写（如 "GPU"、"TSF"）时，不匹配纯小写蛇形代码标识符（如 "gpu_layers"）。
    let raw_letters: Vec<u8> = raw_input
        .bytes()
        .filter(|b| b.is_ascii_alphabetic())
        .collect();
    if !raw_letters.is_empty() && raw_letters.iter().all(|b| b.is_ascii_uppercase()) {
        let entry_has_upper = entry_text.bytes().any(|b| b.is_ascii_uppercase());
        if is_ascii_only(entry_text) && !entry_has_upper {
            return false;
        }
    }
    true
}

/// 内存级热词索引，按规整后拼音键查询精确与前缀匹配。
#[derive(Default)]
struct SessionHotwordStore {
    entries: Vec<(String, SessionHotwordEntry)>,
}

impl SessionHotwordStore {
    fn replace(&mut self, items: Vec<SessionHotwordEntry>) {
        self.entries = items
            .into_iter()
            .filter_map(|entry| {
                let text = entry.text.trim().to_string();
                let key = normalize_code(&entry.code);
                if text.is_empty() || key.is_empty() {
                    return None;
                }
                Some((
                    key,
                    SessionHotwordEntry {
                        text,
                        code: entry.code,
                        weight: entry.weight,
                    },
                ))
            })
            .collect();
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn match_input(
        &self,
        raw_input: &str,
        shuangpin_reading: &str,
        limit: usize,
    ) -> Vec<MatchedHotword> {
        if self.entries.is_empty() || limit == 0 {
            return Vec::new();
        }
        let query = normalize_code(raw_input);
        if query.is_empty() {
            return Vec::new();
        }
        // 中文热词按全拼入库，英文标识符和短码仍按原始按键匹配。
        let reading = normalize_code(shuangpin_reading);
        let mut matched: Vec<(bool, i32, &SessionHotwordEntry)> = self
            .entries
            .iter()
            .filter_map(|(key, entry)| {
                let by_reading = !reading.is_empty() && !entry.text.is_ascii();
                if key == &query || (by_reading && key == &reading) {
                    Some((true, entry.weight, entry))
                } else if matches_prefix_strict(raw_input, &query, key, &entry.text)
                    || (by_reading && matches_prefix_strict(raw_input, &reading, key, &entry.text))
                {
                    Some((false, entry.weight, entry))
                } else {
                    None
                }
            })
            .collect();
        matched.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.text.len().cmp(&b.2.text.len()))
        });
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (exact, _, entry) in matched {
            if seen.insert(entry.text.as_str()) {
                out.push(MatchedHotword {
                    entry: entry.clone(),
                    exact,
                });
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

/// 先合并热词再分页，保护首选，保留被挤到下一页的候选和原始选词索引。
fn merge_hotwords_into_candidates(
    base: Vec<CandidatePayload>,
    indices: Vec<usize>,
    hotwords: &[MatchedHotword],
    page_size: usize,
) -> (Vec<CandidatePayload>, Vec<PageEntrySource>) {
    if hotwords.is_empty() {
        return (
            base,
            indices.into_iter().map(PageEntrySource::Engine).collect(),
        );
    }
    let cap = base.len() + hotwords.len();
    let mut merged = Vec::with_capacity(cap);
    let mut sources = Vec::with_capacity(cap);
    let mut seen = HashSet::new();
    let mut base_iter = indices.into_iter().zip(base);

    // 即使有屏幕热词也保留水杉首选，避免改变空格选词。
    if let Some((engine_index, first_base)) = base_iter.next() {
        seen.insert(first_base.text.clone());
        sources.push(PageEntrySource::Engine(engine_index));
        merged.push(first_base);
    }

    let mut inserted_hw = 0usize;
    for matched in hotwords {
        if merged.len() >= page_size || inserted_hw >= MAX_MERGED_HOTWORDS {
            break;
        }
        let hw = &matched.entry;
        if seen.insert(hw.text.clone()) {
            sources.push(PageEntrySource::Hotword(hw.text.clone()));
            merged.push(CandidatePayload {
                text: hw.text.clone(),
                comment: "屏幕".to_string(),
                label: String::new(),
                source: CandidateSource::ScreenHotword,
            });
            inserted_hw += 1;
        }
    }

    for (engine_index, cand) in base_iter {
        if seen.insert(cand.text.clone()) {
            sources.push(PageEntrySource::Engine(engine_index));
            merged.push(cand);
        }
    }

    (merged, sources)
}

fn options_for(
    dirs: &ImeDirs,
    paths: msime_engine::RuntimePaths,
    settings: &ImeSettings,
) -> SessionOptions {
    let mut options = SessionOptions::new(paths);
    options.scheme = SchemeType::Shuangpin;
    options.shuangpin_profile = match resolve_effective_schema_id(settings).as_str() {
        "double_pinyin" => ShuangpinProfileKind::Ziranma,
        "double_pinyin_mspy" => ShuangpinProfileKind::Microsoft,
        "double_pinyin_abc" => ShuangpinProfileKind::SmartAbc,
        "double_pinyin_sogou" => ShuangpinProfileKind::Sogou,
        "double_pinyin_ziguang" => ShuangpinProfileKind::Ziguang,
        "double_pinyin_jiajia" => ShuangpinProfileKind::Jiajia,
        "double_pinyin_flypy" => ShuangpinProfileKind::Xiaohe,
        _ => {
            options.scheme = SchemeType::Quanpin;
            ShuangpinProfileKind::Xiaohe
        }
    };
    options.enabled_schemes = SchemeSet::of(&[options.scheme]);
    options.shuangpin_preedit_separated = true;
    options.first_page_rows = settings.page_size.into();
    options.learning = settings.learning_enabled;
    options.personal_context = settings.learning_enabled;
    if settings.learning_enabled {
        // 同一候选重复选中后再缩短与首位的距离，避免一次误选改变排序。
        options.frequency.mode = msime_engine::FrequencyAdjustmentMode::Halve;
        options.frequency.trigger_count = 2;
    }
    options.autocorrect_types = request_autocorrect_mask(
        settings.autocorrect_enabled,
        settings.autocorrect_enabled,
    );
    if settings.fuzzy_pinyin {
        options.fuzzy_pinyin.rules = fuzzy_rule::AN_ANG
            | fuzzy_rule::EN_ENG
            | fuzzy_rule::IN_ING
            | fuzzy_rule::IAN_IANG
            | fuzzy_rule::UAN_UANG;
    }
    if settings.grammar_model_enabled && dirs.grammar.is_file() {
        options.sentence_association.collocation_model = dirs.grammar.clone();
        options.sentence_association.collocation_rerank = true;
    }
    options
}

struct Composer {
    engine: Session,
    #[cfg(windows)]
    ranking: Option<neural::Ranking>,
    shift: Option<u32>,
    preedit: String,
    spelling_symbols: String,
    semicolon_final: bool,
    rows: Vec<CandidatePayload>,
    sources: Vec<PageEntrySource>,
    // 在完整展示列表中移动，页内索引只在 TSF 边界换算。
    focus: usize,
    size: usize,
}

impl Composer {
    fn new(options: &SessionOptions) -> Result<Self, String> {
        let engine =
            Session::new(options.clone()).map_err(|e| format!("打开水杉拼音会话失败：{e}"))?;
        Ok(Self {
            engine,
            #[cfg(windows)]
            ranking: None,
            shift: None,
            preedit: String::new(),
            spelling_symbols: String::new(),
            semicolon_final: false,
            rows: Vec::new(),
            sources: Vec::new(),
            focus: 0,
            size: options.first_page_rows,
        })
    }

    fn refresh(&mut self, store: &SessionHotwordStore) {
        let snapshot = self.engine.display_snapshot();
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut indices: Vec<_> = (0..snapshot.candidates.len()).collect();
        #[cfg(windows)]
        if let Some(ranking) = &mut self.ranking {
            ranking.order(&snapshot, &mut indices);
        }
        self.preedit = snapshot.preedit;
        self.spelling_symbols = snapshot.spelling_symbols;
        self.semicolon_final = snapshot.scheme == SchemeType::Shuangpin
            && snapshot
                .editing_text
                .rsplit('\'')
                .next()
                .is_some_and(|part| part.len() % 2 == 1);
        self.focus = 0;
        // 部分选词后已有锁定的汉字，不能让外部整词替换掉这段文字。
        let hotwords = if self.preedit.is_ascii() {
            let reading = if snapshot.scheme == SchemeType::Shuangpin {
                snapshot.normalized_segmentation.as_str()
            } else {
                ""
            };
            store.match_input(&snapshot.editing_text, reading, MAX_MERGED_HOTWORDS)
        } else {
            Vec::new()
        };
        let base = indices
            .iter()
            .map(|&i| CandidatePayload {
                text: snapshot.candidates[i].word.to_string(),
                comment: String::new(),
                label: String::new(),
                source: CandidateSource::Normal,
            })
            .collect();
        (self.rows, self.sources) =
            merge_hotwords_into_candidates(base, indices, &hotwords, self.size);
    }

    fn page_start(&self) -> usize {
        self.focus / self.size * self.size
    }

    fn page(&mut self, backward: bool) -> KeyResult {
        let start = self.page_start();
        if backward {
            self.focus = start.saturating_sub(self.size);
        } else if start + self.size < self.rows.len() {
            self.focus = start + self.size;
        }
        KeyResult::handled()
    }

    fn index(&self, slot: usize) -> Option<usize> {
        (slot < self.size && self.page_start() + slot < self.rows.len())
            .then(|| self.page_start() + slot)
    }

    fn select(&mut self, index: usize, finish: bool) -> KeyResult {
        match self.sources.get(index) {
            Some(PageEntrySource::Hotword(text)) => {
                self.engine.command(Command::Cancel);
                KeyResult::committed(text.clone())
            }
            Some(PageEntrySource::Engine(i)) if finish => self.engine.finish(*i),
            Some(PageEntrySource::Engine(i)) => self.engine.select(*i),
            None if finish => self.engine.finish(0),
            None => KeyResult::unhandled(),
        }
    }

    fn key(
        &mut self,
        state: &mut ImeSessionState,
        key: KeyEventPayload,
        toggle: bool,
    ) -> KeyResult {
        let code = key.keycode;
        let release = key.is_key_up || key.mask & (IBUS_RELEASE_MASK | RIME_RELEASE_MASK) != 0;
        let shortcut = key.mask & (IBUS_CONTROL_MASK | IBUS_ALT_MASK | IBUS_SUPER_MASK) != 0;
        if matches!(code, IBUS_SHIFT_L | IBUS_SHIFT_R) {
            if !release {
                self.shift = (toggle && !shortcut).then_some(code);
            } else if self.shift.take() == Some(code) && toggle && !shortcut {
                state.ascii_mode = !state.ascii_mode;
                if !self.preedit.is_empty() {
                    return self.engine.command(Command::CommitRaw);
                }
            }
            return KeyResult::unhandled();
        }
        if release {
            return KeyResult::unhandled();
        }
        self.shift = None;
        if shortcut || state.ascii_mode || key.mask & IBUS_LOCK_MASK != 0 {
            return KeyResult::unhandled();
        }
        let composing = !self.preedit.is_empty();
        if composing {
            match code {
                IBUS_SPACE => return self.select(self.focus, false),
                0x31..=0x39 => {
                    return match self.index((code - 0x31) as usize) {
                        Some(i) => self.select(i, false),
                        None => KeyResult::handled(),
                    }
                }
                IBUS_LEFT | IBUS_UP => {
                    self.focus = self.focus.saturating_sub(1);
                    return KeyResult::handled();
                }
                IBUS_RIGHT | IBUS_DOWN => {
                    self.focus = (self.focus + 1).min(self.rows.len().saturating_sub(1));
                    return KeyResult::handled();
                }
                IBUS_MINUS | IBUS_PAGE_UP => return self.page(true),
                IBUS_EQUAL | IBUS_PAGE_DOWN => return self.page(false),
                IBUS_ESCAPE => return self.engine.command(Command::Cancel),
                IBUS_BACKSPACE => return self.engine.command(Command::Backspace),
                IBUS_RETURN | IBUS_KP_ENTER => return self.engine.command(Command::CommitRaw),
                0xffff => return self.engine.command(Command::DeleteForward),
                _ => {}
            }
        }
        let Ok(ch) = u8::try_from(code) else {
            return KeyResult::unhandled();
        };
        if ch.is_ascii_lowercase()
            || (composing
                && (ch.is_ascii_uppercase()
                    || ch == b'\''
                    || self.spelling_symbols.contains(char::from(ch))))
        {
            return self.engine.character(ch, false);
        }
        // 微软等双拼方案使用分号键作韵母，完整音节后的分号仍是标点。
        if ch == b';' && self.semicolon_final {
            let syllable = self.engine.character(ch, false);
            if syllable.handled {
                return syllable;
            }
        }
        if ch.is_ascii_punctuation() {
            // 水杉的标点入口默认提交第 0 项。重排或移动高亮后先按真实索引完成组字。
            if composing
                && !matches!(
                    self.sources.get(self.focus),
                    Some(PageEntrySource::Engine(0)) | None
                )
            {
                let mut selected = self.select(self.focus, true);
                let mark = self.engine.punctuation(ch);
                let text = selected.commit.get_or_insert_with(String::new);
                if let Some(symbol) = mark.commit {
                    text.push_str(&symbol);
                } else if !mark.handled {
                    text.push(char::from(ch));
                }
                selected.handled = true;
                selected.diagnostic = selected.diagnostic.or(mark.diagnostic);
                return selected;
            }
            let mark = self.engine.punctuation(ch);
            if mark.handled {
                return mark;
            }
        }
        if state.full_shape && !composing && (32..=126).contains(&code) {
            let wide = if code == 32 {
                '　'
            } else {
                char::from_u32(code + 0xfee0).unwrap()
            };
            return KeyResult::committed(wide.to_string());
        }
        KeyResult::unhandled()
    }
}

struct EngineState {
    dirs: ImeDirs,
    options: SessionOptions,
    mode: ImeRankingMode,
    #[cfg(windows)]
    model: Option<Result<neural::Model, String>>,
    schema: String,
    // 首次打开 SQLite 和创建会话在启用时完成，避免首次击键超时。
    warm: Option<Composer>,
    sessions: HashMap<u64, Composer>,
    _lease: DictionaryAccess,
}

impl EngineState {
    fn set_options(&mut self, options: SessionOptions) -> Result<(), String> {
        if self.options == options {
            return Ok(());
        }
        let warm = Composer::new(&options)?;
        self.warm = Some(warm);
        // 仅切换整句池时，保留正在组字的候选和选词索引直至上屏或取消。
        self.options.sentence_alternatives = options.sentence_alternatives;
        if self.options == options {
            self.sessions.retain(|_, c| !c.preedit.is_empty());
        } else {
            self.sessions.clear();
            if !options.sentence_association.collocation_rerank {
                msime_engine::octagram::GramDb::evict_shared(&self.dirs.grammar);
            }
            self.options = options;
        }
        Ok(())
    }
}

pub(crate) struct MsimeEngine {
    inner: Mutex<Option<EngineState>>,
    hotwords: RwLock<SessionHotwordStore>,
    context_blocked: Box<dyn Fn(&str) -> bool + Send + Sync>,
}

impl MsimeEngine {
    pub(crate) fn open(
        dirs: ImeDirs,
        settings: ImeSettings,
        context_blocked: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let paths = prepare_runtime_paths(
            &dirs.resources,
            &dirs.user_dir,
            &dirs.cache,
            &dirs.generation,
        )
        .map_err(|e| format!("准备水杉词库失败：{e}"))?;
        let lease = DictionaryAccess::try_session(&paths.user_data, &paths.dictionaries)
            .map_err(|e| format!("打开水杉词库失败：{e}"))?
            .ok_or("水杉词库正在维护，请稍后再试")?;
        let options = options_for(&dirs, paths, &settings);
        let warm = Some(Composer::new(&options)?);
        Ok(Self {
            inner: Mutex::new(Some(EngineState {
                dirs,
                options,
                mode: settings.ranking_mode,
                #[cfg(windows)]
                model: None,
                schema: resolve_effective_schema_id(&settings),
                warm,
                sessions: HashMap::new(),
                _lease: lease,
            })),
            hotwords: RwLock::default(),
            context_blocked: Box::new(context_blocked),
        })
    }

    #[cfg(windows)]
    pub(crate) fn set_model(&self, model: Result<neural::Model, String>) {
        if let Some(inner) = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            if !inner.mode.uses_msime() {
                return;
            }
            inner.model = Some(model.and_then(|model| {
                let mut options = inner.options.clone();
                options.sentence_alternatives = true;
                inner.set_options(options)?;
                Ok(model)
            }));
        }
    }

    #[cfg(windows)]
    pub(crate) fn model_status(&self) -> Option<Result<&'static str, String>> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let inner = guard.as_ref()?;
        if !inner.mode.uses_msime() {
            return None;
        }
        Some(
            inner
                .model
                .as_ref()?
                .as_ref()
                .map(|m| m.tier)
                .map_err(Clone::clone),
        )
    }

    pub(crate) fn release(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut old) = guard.take() {
            old.sessions.clear();
            old.warm = None;
            // shutdown 只负责排队的写入。迁移前还要释放所有线程缓存的 SQLite 连接。
            msime_engine::shutdown();
            msime_engine::close_cached_databases();
            msime_engine::octagram::GramDb::evict_shared(&old.dirs.grammar);
        }
    }

    pub(crate) fn set_session_hotwords(&self, entries: Vec<SessionHotwordEntry>) {
        self.hotwords
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .replace(entries);
    }

    pub(crate) fn clear_session_hotwords(&self) {
        self.hotwords
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub(crate) fn reconfigure(&self, next: ImeSettings) -> Result<(), String> {
        let mut guard = self.inner.lock().map_err(|_| "水杉引擎锁不可用")?;
        let inner = guard.as_mut().ok_or("水杉引擎已关闭")?;
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut options = options_for(&inner.dirs, inner.options.paths.clone(), &next);
        #[cfg(windows)]
        {
            options.sentence_alternatives =
                next.ranking_mode.uses_msime() && matches!(inner.model, Some(Ok(_)));
        }
        inner.set_options(options)?;
        #[cfg(windows)]
        if !next.ranking_mode.uses_msime() {
            inner.model = None;
        }
        inner.mode = next.ranking_mode;
        inner.schema = resolve_effective_schema_id(&next);
        Ok(())
    }

    fn apply(
        &self,
        state: &mut ImeSessionState,
        operation: impl FnOnce(&mut Composer, &mut ImeSessionState) -> KeyResult,
    ) -> KeyResponseData {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(inner) = guard.as_mut() else {
            return KeyResponseData::default();
        };
        let composer = match inner.sessions.entry(state.session_id) {
            std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                #[cfg_attr(not(windows), allow(unused_mut))]
                let mut next = match inner.warm.take() {
                    Some(c) => c,
                    None => match Composer::new(&inner.options) {
                        Ok(c) => c,
                        Err(error) => {
                            crate::application::diagnostics::event(
                                "error",
                                "ime.msime.sessionFailed",
                                serde_json::json!({"error":error}),
                            );
                            return KeyResponseData::default();
                        }
                    },
                };
                #[cfg(windows)]
                if inner.options.sentence_alternatives {
                    if let Some(Ok(model)) = &inner.model {
                        next.ranking = Some(model.attach(&mut next.engine));
                    }
                }
                v.insert(next)
            }
        };
        let revision = composer.engine.candidate_revision();
        let result = operation(composer, state);
        if let Some(detail) = result.diagnostic {
            crate::application::diagnostics::event(
                "warn",
                "ime.msime.diagnostic",
                serde_json::json!({"detail":detail}),
            );
        }
        if revision != composer.engine.candidate_revision() {
            composer.refresh(&self.hotwords.read().unwrap_or_else(|e| e.into_inner()));
        }
        state.preedit = composer.preedit.clone();
        state.composing = !state.preedit.is_empty();
        let start = composer.page_start();
        let end = (start + composer.size).min(composer.rows.len());
        let mut candidates = composer.rows[start..end].to_vec();
        for (i, row) in candidates.iter_mut().enumerate() {
            row.label = (i + 1).to_string();
        }
        let response = KeyResponseData {
            eaten: result.handled,
            commit: result.commit.unwrap_or_default(),
            preedit: state.preedit.clone(),
            cursor: state.preedit.encode_utf16().count() as i32,
            composing: state.composing,
            status: ImeStatusPayload {
                ascii_mode: state.ascii_mode,
                composing: state.composing,
                disabled: false,
                full_shape: state.full_shape,
                schema_id: inner.schema.clone(),
                schema_name: schema_display_name(&inner.schema).to_owned(),
            },
            candidates,
            highlighted: composer.focus - start,
            page: start / composer.size,
            is_last_page: end == composer.rows.len(),
            ..Default::default()
        };
        #[cfg(windows)]
        if !state.composing && composer.ranking.is_some() != inner.options.sentence_alternatives {
            inner.sessions.remove(&state.session_id);
        }
        response
    }
}

impl ImeEngine for MsimeEngine {
    fn schema_id(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|s| s.schema.clone())
            .unwrap_or_default()
    }
    fn schema_name(&self) -> String {
        schema_display_name(&self.schema_id()).to_owned()
    }
    fn process_key(
        &self,
        state: &mut ImeSessionState,
        key: KeyEventPayload,
        shift_toggle_en: bool,
        context: &str,
    ) -> KeyResponseData {
        #[cfg_attr(not(windows), allow(unused_variables))]
        let context = if !context.is_empty() && (self.context_blocked)(&state.app_name) {
            ""
        } else {
            context
        };
        self.apply(state, |c, s| {
            #[cfg(windows)]
            if !key.is_key_up && key.mask & (IBUS_RELEASE_MASK | RIME_RELEASE_MASK) == 0 {
                if let Some(ranking) = &mut c.ranking {
                    ranking.set_context(&mut c.engine, context);
                }
            }
            c.key(s, key, shift_toggle_en)
        })
    }
    fn commit_composition(&self, state: &mut ImeSessionState) -> KeyResponseData {
        self.apply(state, |c, _| c.select(c.focus, true))
    }
    fn clear_composition(&self, state: &mut ImeSessionState) -> KeyResponseData {
        self.apply(state, |c, _| {
            c.shift = None;
            c.engine.command(Command::Cancel)
        })
    }
    fn select_candidate(&self, state: &mut ImeSessionState, index: usize) -> KeyResponseData {
        self.apply(state, |c, _| match c.index(index) {
            Some(i) => c.select(i, false),
            None => KeyResult::unhandled(),
        })
    }
    fn highlight_candidate(&self, state: &mut ImeSessionState, index: usize) -> KeyResponseData {
        self.apply(state, |c, _| match c.index(index) {
            Some(i) => {
                c.focus = i;
                KeyResult::handled()
            }
            None => KeyResult::unhandled(),
        })
    }
    fn change_page(&self, state: &mut ImeSessionState, backward: bool) -> KeyResponseData {
        self.apply(state, |c, _| c.page(backward))
    }
    fn sync_mode(&self, state: &mut ImeSessionState) {
        if state.ascii_mode {
            self.clear_composition(state);
        }
    }
    fn on_session_removed(&self, id: u64) {
        if let Some(inner) = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            inner.sessions.remove(&id);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// 用真实的只读资源和临时学习库验证完整的按键、选词和资源释放路径。
    #[test]
    fn msime_real_keyboard_when_data_provided() {
        let Some(resources) = std::env::var_os("SAYIT_TEST_MSIME_DATA") else {
            return;
        };
        let root = std::env::temp_dir().join(format!("sayit-msime-{}", uuid::Uuid::new_v4()));
        let mut dirs = super::super::dictionary::default_ime_dirs(&root).unwrap();
        dirs.resources = resources.into();
        let readings =
            super::super::hotword_extractor::PinyinTable::load_from_resources(&dirs.resources)
                .unwrap();
        assert_eq!(readings.encode_term("龘").as_deref(), Some("da"));
        let mut settings = ImeSettings {
            ranking_mode: ImeRankingMode::Basic,
            page_size: 7,
            fuzzy_pinyin: true,
            ..Default::default()
        };
        let engine = MsimeEngine::open(dirs, settings.clone(), |_| false).unwrap();
        let mut state = ImeSessionState {
            session_id: 1,
            ..Default::default()
        };
        let send = |s: &mut ImeSessionState, keycode: u32| {
            engine.process_key(
                s,
                KeyEventPayload {
                    keycode,
                    ..Default::default()
                },
                true,
                "",
            )
        };
        let type_text = |s: &mut ImeSessionState, text: &str| {
            let mut last = KeyResponseData::default();
            for key in text.bytes() {
                last = send(s, key.into());
                assert!(last.eaten && last.composing, "{text} {key}");
            }
            last
        };
        // 用临时词库验证真实排名变化，排除 AI 和屏幕热词影响。
        let original = type_text(&mut state, "shi");
        let chosen = &original.candidates[6].text;
        assert_eq!(send(&mut state, b'7' as u32).commit, *chosen);
        let once = type_text(&mut state, "shi");
        assert_eq!(once.candidates[6].text, *chosen);
        assert_eq!(send(&mut state, b'7' as u32).commit, *chosen);
        let learned = type_text(&mut state, "shi");
        assert!(learned.candidates[..6].iter().any(|item| item.text == *chosen));
        send(&mut state, IBUS_ESCAPE);

        let reply = type_text(&mut state, "nihao");
        assert_eq!(reply.candidates[0].text, "你好");
        assert_eq!(send(&mut state, IBUS_SPACE).commit, "你好");
        assert!(!state.composing);
        assert_eq!(send(&mut state, b',' as u32).commit, "，");

        let phrase = type_text(&mut state, "nihaoma");
        let slot = phrase
            .candidates
            .iter()
            .position(|row| row.text == "你好")
            .expect("应有可分段选择的前缀");
        let rest = engine.select_candidate(&mut state, slot);
        assert!(rest.composing && rest.preedit.contains("ma"));
        let last = send(&mut state, IBUS_SPACE);
        assert_eq!(format!("{}{}", rest.commit, last.commit), "你好吗");
        type_text(&mut state, "shi");
        let moved = send(&mut state, IBUS_RIGHT);
        assert_eq!(
            send(&mut state, b',' as u32).commit,
            format!("{}，", moved.candidates[1].text)
        );
        type_text(&mut state, "shi");
        let page = send(&mut state, IBUS_PAGE_DOWN);
        assert_eq!(page.page, 1);
        assert_eq!(
            send(&mut state, b'2' as u32).commit,
            page.candidates[1].text
        );
        engine.set_session_hotwords(vec![SessionHotwordEntry {
            text: "虚构专词".into(),
            code: "nih".into(),
            weight: 10,
        }]);
        let reply = type_text(&mut state, "nih");
        assert_eq!(reply.candidates[1].source, CandidateSource::ScreenHotword);
        send(&mut state, IBUS_RIGHT);
        assert_eq!(send(&mut state, IBUS_SPACE).commit, "虚构专词");

        type_text(&mut state, "abc");
        send(&mut state, IBUS_BACKSPACE);
        assert_eq!(send(&mut state, IBUS_RETURN).commit, "ab");
        send(&mut state, IBUS_SHIFT_L);
        let shift = engine.process_key(
            &mut state,
            KeyEventPayload {
                keycode: IBUS_SHIFT_L,
                mask: IBUS_RELEASE_MASK,
                ..Default::default()
            },
            true,
            "",
        );
        assert!(shift.status.ascii_mode);
        assert!(!send(&mut state, b'n' as u32).eaten);
        state.ascii_mode = false;
        settings.shuangpin_scheme = Some("flypy".into());
        engine.reconfigure(settings).unwrap();
        engine.set_session_hotwords(vec![SessionHotwordEntry {
            text: "拟好示例".into(),
            code: "ni hao shi li".into(),
            weight: 10,
        }]);
        let reply = type_text(&mut state, "nihc");
        assert_eq!(reply.candidates[1].text, "拟好示例");
        assert_eq!(send(&mut state, IBUS_SPACE).commit, "你好");
        #[cfg(windows)]
        if let Some(dir) = std::env::var_os("SAYIT_TEST_MSIME_RERANK") {
            engine.clear_session_hotwords();
            let mut options = ImeSettings::default();
            options.learning_enabled = false;
            engine.reconfigure(options.clone()).unwrap();
            for tier in ["8x448", "6x256"] {
                let model = neural::Model::load(std::path::Path::new(&dir), tier, 1000.0).unwrap();
                engine.set_model(Ok(model));
                engine.on_session_removed(state.session_id);
                assert_eq!(engine.model_status().unwrap().unwrap(), tier);
                for key in [IBUS_SPACE, b'1' as u32, b',' as u32] {
                    let mut response = KeyResponseData::default();
                    for ch in b"niheba" {
                        response = engine.process_key(
                            &mut state,
                            KeyEventPayload {
                                keycode: (*ch).into(),
                                ..Default::default()
                            },
                            true,
                            "妈",
                        );
                    }
                    // 两档模型都应结合“妈”将“你和爸”从整句池提升到首位。
                    assert_eq!(response.candidates[0].text, "你和爸", "{tier}");
                    let expected = if key == b',' as u32 {
                        "你和爸，"
                    } else {
                        "你和爸"
                    };
                    assert_eq!(send(&mut state, key).commit, expected, "{tier}");
                }
            }
            let pending = type_text(&mut state, "womendefangan");
            assert_eq!(pending.candidates[0].text, "我们的方案");
            options.ranking_mode = ImeRankingMode::Sayit;
            engine.reconfigure(options).unwrap();
            assert!(engine.model_status().is_none());
            assert_eq!(
                send(&mut state, IBUS_SPACE).commit,
                pending.candidates[0].text
            );
            assert_eq!(type_text(&mut state, "niheba").candidates[0].text, "你和吧");
        }
        engine.release();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn session_hotword_store_matches_exact_and_prefix_sorted_by_priority() {
        let mut store = SessionHotwordStore::default();
        store.replace(vec![
            SessionHotwordEntry {
                text: "说吧应用".into(),
                code: "shuo ba ying yong".into(),
                weight: 10,
            },
            SessionHotwordEntry {
                text: "说吧".into(),
                code: "shuo ba".into(),
                weight: 5,
            },
            SessionHotwordEntry {
                text: "ai_completion".into(),
                code: "aicompletion".into(),
                weight: 90,
            },
            SessionHotwordEntry {
                text: "ai_correction".into(),
                code: "aicorrection".into(),
                weight: 80,
            },
            SessionHotwordEntry {
                text: "测试词".into(),
                code: "ceshici".into(),
                weight: 20,
            },
        ]);

        let exact = store.match_input("shuo'ba", "", 3);
        assert_eq!(exact.len(), 2);
        assert_eq!(exact[0].entry.text, "说吧");
        assert!(exact[0].exact);
        assert_eq!(exact[1].entry.text, "说吧应用");
        assert!(!exact[1].exact);

        // 2 字符输入 "AI" 不触发长标识符前缀发散，避免挤占精确英文输入。
        assert!(store.match_input("AI", "", 3).is_empty());
        // 4 字符前缀 "aico" 允许命中 snake_case 标识符。
        let prefix4 = store.match_input("aico", "", 3);
        assert_eq!(prefix4.len(), 2);
        assert_eq!(prefix4[0].entry.text, "ai_completion");
        // 全大写输入 "AICO" 不匹配纯小写代码标识符。
        assert!(store.match_input("AICO", "", 3).is_empty());
    }

    #[test]
    fn merge_hotwords_keeps_engine_first_slot_and_preserves_exact_indices() {
        // Engine 首位（第 1 项）始终保留在首位保护空格选词，屏幕热词插在第 2~3 位；
        // 重名热词与 Engine 首位去重，后续普通候选仍保留精确原始 Engine 索引。
        let base = vec![
            CandidatePayload {
                text: "说吧".into(),
                comment: String::new(),
                label: "1".into(),
                source: CandidateSource::Normal,
            },
            CandidatePayload {
                text: "说话".into(),
                comment: String::new(),
                label: "2".into(),
                source: CandidateSource::Normal,
            },
            CandidatePayload {
                text: "说白".into(),
                comment: String::new(),
                label: "3".into(),
                source: CandidateSource::Normal,
            },
            CandidatePayload {
                text: "说罢".into(),
                comment: String::new(),
                label: "4".into(),
                source: CandidateSource::Normal,
            },
        ];
        let hw = vec![
            MatchedHotword {
                entry: SessionHotwordEntry {
                    text: "说吧".into(),
                    code: "shuoba".into(),
                    weight: 100,
                },
                exact: true,
            },
            MatchedHotword {
                entry: SessionHotwordEntry {
                    text: "硕霸".into(),
                    code: "shuoba".into(),
                    weight: 50,
                },
                exact: true,
            },
        ];

        let indices = (0..base.len()).collect();
        let (merged, sources) = merge_hotwords_into_candidates(base, indices, &hw, 4);
        assert_eq!(
            sources,
            vec![
                PageEntrySource::Engine(0),
                PageEntrySource::Hotword("硕霸".into()),
                PageEntrySource::Engine(1),
                PageEntrySource::Engine(2),
                PageEntrySource::Engine(3),
            ]
        );
        assert_eq!(merged[0].text, "说吧");
        assert_eq!(merged[0].source, CandidateSource::Normal);
        assert_eq!(merged[1].text, "硕霸");
        assert_eq!(merged[1].source, CandidateSource::ScreenHotword);
        assert_eq!(merged[2].text, "说话");
        assert_eq!(merged[2].source, CandidateSource::Normal);
        assert_eq!(merged[3].text, "说白");
    }

    #[test]
    fn merge_hotwords_never_hijacks_exact_english_or_common_first_candidate() {
        let base = vec![
            CandidatePayload {
                text: "AI".into(),
                comment: String::new(),
                label: "1".into(),
                source: CandidateSource::Normal,
            },
            CandidatePayload {
                text: "AID".into(),
                comment: String::new(),
                label: "2".into(),
                source: CandidateSource::Normal,
            },
        ];
        let hw = vec![MatchedHotword {
            entry: SessionHotwordEntry {
                text: "ai_completion".into(),
                code: "aicompletion".into(),
                weight: 100,
            },
            exact: false,
        }];
        let indices = (0..base.len()).collect();
        let (merged, sources) = merge_hotwords_into_candidates(base, indices, &hw, 5);
        assert_eq!(merged[0].text, "AI");
        assert_eq!(merged[0].source, CandidateSource::Normal);
        assert_eq!(merged[1].text, "ai_completion");
        assert_eq!(merged[1].source, CandidateSource::ScreenHotword);
        assert_eq!(merged[2].text, "AID");
        assert_eq!(
            sources,
            vec![
                PageEntrySource::Engine(0),
                PageEntrySource::Hotword("ai_completion".into()),
                PageEntrySource::Engine(1),
            ]
        );
    }
}
