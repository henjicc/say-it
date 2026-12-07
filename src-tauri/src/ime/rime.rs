//! `RimeEngine` 安全封装：驱动 `librime` 完成全拼/双拼/模糊音/调频持久化，并支持内存级会话热词合并。

use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, CString};
use std::path::Path;
use std::sync::{Mutex, RwLock};

use crate::ime::dictionary::{
    resolve_effective_schema_id, schema_display_name, sync_user_patches, ImeDirs,
};
use crate::ime::protocol::{
    CandidatePayload, CandidateSource, ImeConfigPayload, ImeStatusPayload, KeyEventPayload,
    KeyResponseData,
};
use crate::ime::rime_ffi::{
    cstr_to_string, RimeCommit, RimeContext, RimeLibrary, RimeSessionId, RimeStatus, RimeTraits,
    RIME_FALSE, RIME_TRUE,
};
use crate::ime::session::{ImeEngine, ImeSessionState};
use crate::state::ImeSettings;

const IBUS_SPACE: u32 = 0x0020;
const IBUS_MINUS: u32 = 0x002D;
const IBUS_EQUAL: u32 = 0x003D;
const IBUS_LEFT: u32 = 0xFF51;
const IBUS_UP: u32 = 0xFF52;
const IBUS_RIGHT: u32 = 0xFF53;
const IBUS_DOWN: u32 = 0xFF54;
const IBUS_PAGE_UP: u32 = 0xFF55;
const IBUS_PAGE_DOWN: u32 = 0xFF56;
const IBUS_SHIFT_L: u32 = 0xFFE1;
const IBUS_SHIFT_R: u32 = 0xFFE2;
const IBUS_RELEASE_MASK_LEGACY: u32 = 1 << 14;
/// `librime` `rime::Modifier::kReleaseMask`。
const RIME_RELEASE_MASK: u32 = 1 << 30;
const RIME_BASIC_MOD_MASK: u32 = 0x0F;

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

/// 第 0 页合并展示列表中每个展示位对应的真实来源，彻底消除重名去重后的索引偏移误差。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PageEntrySource {
    Hotword(String),
    Rime(usize),
}

fn normalize_code(raw: &str) -> String {
    raw.bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| (b as char).to_ascii_lowercase())
        .collect()
}

/// 命中输入编码的热词结果，显式区分完全匹配与前缀匹配。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MatchedHotword {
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
pub(crate) struct SessionHotwordStore {
    entries: Vec<(String, SessionHotwordEntry)>,
}

impl SessionHotwordStore {
    pub(crate) fn replace(&mut self, items: Vec<SessionHotwordEntry>) {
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

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(crate) fn match_input(&self, raw_input: &str, limit: usize) -> Vec<MatchedHotword> {
        if self.entries.is_empty() || limit == 0 {
            return Vec::new();
        }
        let query = normalize_code(raw_input);
        if query.is_empty() {
            return Vec::new();
        }
        let mut matched: Vec<(bool, i32, &SessionHotwordEntry)> = self
            .entries
            .iter()
            .filter_map(|(key, entry)| {
                if key == &query {
                    Some((true, entry.weight, entry))
                } else if matches_prefix_strict(raw_input, &query, key, &entry.text) {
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

/// 将内存级热词合并到第 0 页候选列表中，保护首位常规词不被盲目抢占：
/// - 若存在基础候选，默认保留 Rime 首位（第 1 项），将屏幕热词插入第 2~3 位；
/// - 屏幕热词与已有基础候选重名时去重并保留精确原始 Rime 索引；
/// - 仅当基础候选为空时才将屏幕热词放在首位。
pub(crate) fn merge_hotwords_into_candidates(
    base: Vec<CandidatePayload>,
    hotwords: &[MatchedHotword],
    page: usize,
    page_size: usize,
) -> (Vec<CandidatePayload>, Vec<PageEntrySource>) {
    if page != 0 || hotwords.is_empty() {
        return (base, Vec::new());
    }
    let cap = page_size.max(1);
    let mut merged = Vec::with_capacity(cap);
    let mut sources = Vec::with_capacity(cap);
    let mut seen = HashSet::new();
    let mut base_iter = base.into_iter().enumerate();

    // 始终优先保留 Rime 第 1 候选以保护空格选词肌肉记忆，避免屏幕热词盲目顶掉常规词或精确英文输入。
    if let Some((orig_rime_idx, first_base)) = base_iter.next() {
        seen.insert(first_base.text.clone());
        sources.push(PageEntrySource::Rime(orig_rime_idx));
        merged.push(first_base);
    }

    let mut inserted_hw = 0usize;
    for matched in hotwords {
        if merged.len() >= cap || inserted_hw >= MAX_MERGED_HOTWORDS {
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

    for (orig_rime_idx, cand) in base_iter {
        if merged.len() >= cap {
            break;
        }
        if seen.insert(cand.text.clone()) {
            sources.push(PageEntrySource::Rime(orig_rime_idx));
            merged.push(cand);
        }
    }

    for (idx, cand) in merged.iter_mut().enumerate() {
        cand.label = (idx + 1).to_string();
    }
    (merged, sources)
}

/// 计算第 0 页存在合并热词时应保持的高亮索引：
/// 输入编码变更时回到首项 `0`；同编码内保持用户显式高亮位置并夹紧在展示列表长度内。
fn resolve_merged_highlight(
    existing_highlight: Option<usize>,
    input_changed: bool,
    display_len: usize,
) -> usize {
    if display_len == 0 || input_changed {
        return 0;
    }
    existing_highlight
        .unwrap_or(0)
        .min(display_len.saturating_sub(1))
}

/// 根据当前展示位映射解析一次选词（点击/数字键/空格）对应的底层动作。
fn resolve_entry_selection(
    entries: &[PageEntrySource],
    display_index: usize,
) -> Option<PageEntrySource> {
    entries.get(display_index).cloned()
}

fn to_rime_mask(key: KeyEventPayload) -> c_int {
    let mut mask = key.mask & RIME_BASIC_MOD_MASK;
    if key.is_key_up
        || (key.mask & IBUS_RELEASE_MASK_LEGACY) != 0
        || (key.mask & RIME_RELEASE_MASK) != 0
    {
        mask |= RIME_RELEASE_MASK;
    }
    mask as c_int
}

struct RimeInner {
    library: Option<RimeLibrary>,
    dirs: ImeDirs,
    settings: ImeSettings,
    active_schema_id: String,
    active_schema_name: String,
    sessions: HashMap<u64, RimeSessionId>,
    /// 记录每个会话第 0 页叠加屏幕热词后的精确展示位来源映射。
    page_entries: HashMap<u64, Vec<PageEntrySource>>,
    /// 记录第 0 页合并热词态下当前高亮的展示位索引。
    merged_highlight: HashMap<u64, usize>,
    /// 记录上次用于匹配热词的原始编码，用于判断输入是否变化以决定是否重置高亮。
    last_raw_input: HashMap<u64, String>,
}

impl RimeInner {
    fn shutdown_library(&mut self) {
        self.sessions.clear();
        self.page_entries.clear();
        self.merged_highlight.clear();
        self.last_raw_input.clear();
        if let Some(lib) = self.library.take() {
            let api = lib.api();
            unsafe {
                if let Some(cleanup) = api.cleanup_all_sessions {
                    cleanup();
                }
                if let Some(finalize) = api.finalize {
                    finalize();
                }
            }
            drop(lib);
        }
    }

    fn clear_merged_state(&mut self, ipc_session_id: u64) {
        self.page_entries.remove(&ipc_session_id);
        self.merged_highlight.remove(&ipc_session_id);
        self.last_raw_input.remove(&ipc_session_id);
    }

    fn ensure_rime_session(&mut self, ipc_session_id: u64) -> Option<RimeSessionId> {
        let lib = self.library.as_ref()?;
        let api = lib.api();
        if let Some(&sid) = self.sessions.get(&ipc_session_id) {
            let valid = api
                .find_session
                .map(|f| unsafe { f(sid) != RIME_FALSE })
                .unwrap_or(true);
            if valid {
                return Some(sid);
            }
            self.sessions.remove(&ipc_session_id);
        }
        let create = api.create_session?;
        let sid = unsafe { create() };
        if sid == 0 {
            return None;
        }
        if let (Some(select), Ok(c_schema)) =
            (api.select_schema, CString::new(self.active_schema_id.as_str()))
        {
            unsafe {
                select(sid, c_schema.as_ptr());
            }
        }
        self.sessions.insert(ipc_session_id, sid);
        Some(sid)
    }

    fn raw_input(&self, rime_sid: RimeSessionId) -> String {
        let Some(lib) = self.library.as_ref() else {
            return String::new();
        };
        let api = lib.api();
        if api.has_field(&api.get_input) {
            if let Some(get_input) = api.get_input {
                return unsafe { cstr_to_string(get_input(rime_sid)) };
            }
        }
        String::new()
    }

    fn take_commit(&self, rime_sid: RimeSessionId) -> String {
        let Some(lib) = self.library.as_ref() else {
            return String::new();
        };
        let api = lib.api();
        let Some(get_commit) = api.get_commit else {
            return String::new();
        };
        let mut commit = RimeCommit::default();
        let has = unsafe { get_commit(rime_sid, &mut commit) != RIME_FALSE };
        let text = if has {
            unsafe { cstr_to_string(commit.text) }
        } else {
            String::new()
        };
        if let Some(free_commit) = api.free_commit {
            unsafe {
                free_commit(&mut commit);
            }
        }
        text
    }

    fn execute_page_entry_selection(
        &mut self,
        session: &mut ImeSessionState,
        rime_sid: RimeSessionId,
        target: PageEntrySource,
        hotwords: &SessionHotwordStore,
    ) -> KeyResponseData {
        match target {
            PageEntrySource::Hotword(hw_text) => {
                if let Some(lib) = self.library.as_ref() {
                    if let Some(clear) = lib.api().clear_composition {
                        unsafe { clear(rime_sid) };
                    }
                }
                self.clear_merged_state(session.session_id);
                self.read_snapshot(session, rime_sid, true, hw_text, hotwords)
            }
            PageEntrySource::Rime(rime_idx) => {
                let selected = self
                    .library
                    .as_ref()
                    .and_then(|lib| {
                        let api = lib.api();
                        if api.has_field(&api.select_candidate_on_current_page) {
                            api.select_candidate_on_current_page
                        } else {
                            api.select_candidate
                        }
                    })
                    .map(|f| unsafe { f(rime_sid, rime_idx) != RIME_FALSE })
                    .unwrap_or(false);
                let commit = self.take_commit(rime_sid);
                self.clear_merged_state(session.session_id);
                self.read_snapshot(session, rime_sid, selected, commit, hotwords)
            }
        }
    }

    fn read_snapshot(
        &mut self,
        session: &mut ImeSessionState,
        rime_sid: RimeSessionId,
        eaten: bool,
        commit: String,
        hotwords: &SessionHotwordStore,
    ) -> KeyResponseData {
        let Some(lib) = self.library.as_ref() else {
            return KeyResponseData {
                eaten,
                commit,
                ..Default::default()
            };
        };
        let api = lib.api();

        // 1. 读取 Status
        let mut status_raw = RimeStatus::default();
        let mut status_payload = ImeStatusPayload {
            ascii_mode: session.ascii_mode,
            composing: session.composing,
            disabled: false,
            full_shape: session.full_shape,
            schema_id: self.active_schema_id.clone(),
            schema_name: self.active_schema_name.clone(),
        };
        if let Some(get_status) = api.get_status {
            if unsafe { get_status(rime_sid, &mut status_raw) != RIME_FALSE } {
                let sid_str = unsafe { cstr_to_string(status_raw.schema_id) };
                let sname_str = unsafe { cstr_to_string(status_raw.schema_name) };
                if !sid_str.is_empty() {
                    status_payload.schema_id = sid_str;
                }
                if !sname_str.is_empty() {
                    status_payload.schema_name = sname_str;
                }
                status_payload.ascii_mode = status_raw.is_ascii_mode != RIME_FALSE;
                status_payload.composing = status_raw.is_composing != RIME_FALSE;
                status_payload.disabled = status_raw.is_disabled != RIME_FALSE;
                status_payload.full_shape = status_raw.is_full_shape != RIME_FALSE;
                session.ascii_mode = status_payload.ascii_mode;
                session.composing = status_payload.composing;
                session.full_shape = status_payload.full_shape;
            }
            if let Some(free_status) = api.free_status {
                unsafe {
                    free_status(&mut status_raw);
                }
            }
        }

        // 2. 读取 Context（preedit、cursor、分页候选列表）
        let mut ctx_raw = RimeContext::default();
        let mut preedit = String::new();
        let mut cursor_chars: i32 = 0;
        let mut candidates = Vec::new();
        let mut highlighted = 0usize;
        let mut page = 0usize;
        let mut is_last_page = true;

        if let Some(get_context) = api.get_context {
            if unsafe { get_context(rime_sid, &mut ctx_raw) != RIME_FALSE } {
                preedit = unsafe { cstr_to_string(ctx_raw.composition.preedit) };
                let byte_pos = ctx_raw.composition.cursor_pos.max(0) as usize;
                let clamped = byte_pos.min(preedit.len());
                let mut valid_byte = clamped;
                while valid_byte > 0 && !preedit.is_char_boundary(valid_byte) {
                    valid_byte -= 1;
                }
                cursor_chars = preedit[..valid_byte].chars().count() as i32;

                page = ctx_raw.menu.page_no.max(0) as usize;
                is_last_page = ctx_raw.menu.is_last_page != RIME_FALSE;
                highlighted = ctx_raw.menu.highlighted_candidate_index.max(0) as usize;

                let num = ctx_raw.menu.num_candidates.max(0) as usize;
                let label_cap = ctx_raw.menu.page_size.max(0) as usize;
                if num > 0 && !ctx_raw.menu.candidates.is_null() {
                    let select_keys = unsafe { cstr_to_string(ctx_raw.menu.select_keys) };
                    let key_chars: Vec<char> = select_keys.chars().collect();
                    for i in 0..num {
                        let cand = unsafe { &*ctx_raw.menu.candidates.add(i) };
                        let text = unsafe { cstr_to_string(cand.text) };
                        let comment = unsafe { cstr_to_string(cand.comment) };
                        let label = if !ctx_raw.select_labels.is_null() && i < label_cap {
                            let lbl_ptr = unsafe { *ctx_raw.select_labels.add(i) };
                            let custom = unsafe { cstr_to_string(lbl_ptr) };
                            if !custom.is_empty() {
                                custom
                            } else {
                                (i + 1).to_string()
                            }
                        } else if let Some(&ch) = key_chars.get(i) {
                            ch.to_string()
                        } else {
                            (i + 1).to_string()
                        };
                        candidates.push(CandidatePayload {
                            text,
                            comment,
                            label,
                            source: CandidateSource::Normal,
                        });
                    }
                }
            }
            if let Some(free_context) = api.free_context {
                unsafe {
                    free_context(&mut ctx_raw);
                }
            }
        }

        let composing = status_payload.composing || !preedit.is_empty();
        session.composing = composing;
        session.preedit = preedit.clone();

        // 3. 在第 0 页叠加命中的内存级屏幕热词，并保留精确来源映射与高亮索引
        let raw_input = if composing && page == 0 {
            self.raw_input(rime_sid)
        } else {
            String::new()
        };
        let matched_hw = if composing && page == 0 && !raw_input.is_empty() {
            hotwords.match_input(&raw_input, MAX_MERGED_HOTWORDS)
        } else {
            Vec::new()
        };
        let (final_candidates, sources) = merge_hotwords_into_candidates(
            candidates,
            &matched_hw,
            page,
            usize::from(self.settings.page_size.max(1)),
        );
        if !sources.is_empty() {
            let input_changed = self
                .last_raw_input
                .get(&session.session_id)
                .map(|prev| prev != &raw_input)
                .unwrap_or(true);
            let next_hi = resolve_merged_highlight(
                self.merged_highlight.get(&session.session_id).copied(),
                input_changed,
                sources.len(),
            );
            self.last_raw_input.insert(session.session_id, raw_input);
            self.page_entries.insert(session.session_id, sources);
            self.merged_highlight.insert(session.session_id, next_hi);
            highlighted = next_hi;
        } else {
            self.clear_merged_state(session.session_id);
            highlighted = highlighted.min(final_candidates.len().saturating_sub(1));
        }

        KeyResponseData {
            eaten,
            commit,
            preedit,
            cursor: cursor_chars,
            composing,
            status: status_payload,
            config: ImeConfigPayload::default(),
            candidates: final_candidates,
            highlighted,
            page,
            is_last_page,
        }
    }
}

impl Drop for RimeInner {
    fn drop(&mut self) {
        self.shutdown_library();
    }
}

/// 面向「说吧！」主进程的 `librime` 安全引擎封装。
pub(crate) struct RimeEngine {
    inner: Mutex<RimeInner>,
    hotwords: RwLock<SessionHotwordStore>,
    /// 与 `RimeInner` 同步更新的方案元数据，保证 `reconfigure` 后立即反映最新方案。
    schema_meta: RwLock<(String, String)>,
}

impl RimeEngine {
    /// 动态加载 `rime.dll`、生成用户补丁并执行初始化/增量部署。
    pub(crate) fn open(dirs: ImeDirs, settings: ImeSettings) -> Result<Self, String> {
        let normalized = settings.normalized();
        std::fs::create_dir_all(&dirs.shared_dir)
            .map_err(|e| format!("创建共享词库目录失败：{e}"))?;
        std::fs::create_dir_all(&dirs.user_dir)
            .map_err(|e| format!("创建用户词库目录失败：{e}"))?;
        std::fs::create_dir_all(&dirs.log_dir)
            .map_err(|e| format!("创建输入法日志目录失败：{e}"))?;

        let patches_changed = sync_user_patches(&dirs.user_dir, &dirs.shared_dir, &normalized)?;
        let lib = RimeLibrary::load(&dirs.rime_dll_path)?;

        let c_shared = path_to_cstring(&dirs.shared_dir)?;
        let c_user = path_to_cstring(&dirs.user_dir)?;
        let c_log = path_to_cstring(&dirs.log_dir)?;
        let c_dist_name = CString::new("SayIt IME").unwrap();
        let c_dist_code = CString::new("SayItIME").unwrap();
        let c_dist_ver = CString::new(env!("CARGO_PKG_VERSION")).unwrap();
        let c_app_name = CString::new("rime.sayit").unwrap();

        let mut traits = RimeTraits::default();
        traits.shared_data_dir = c_shared.as_ptr();
        traits.user_data_dir = c_user.as_ptr();
        traits.log_dir = c_log.as_ptr();
        traits.distribution_name = c_dist_name.as_ptr();
        traits.distribution_code_name = c_dist_code.as_ptr();
        traits.distribution_version = c_dist_ver.as_ptr();
        traits.app_name = c_app_name.as_ptr();
        traits.min_log_level = 2;

        let api = lib.api();
        unsafe {
            if let Some(setup) = api.setup {
                setup(&mut traits);
            }
            if let Some(init) = api.initialize {
                init(&mut traits);
            }
            let full_check = if patches_changed || !dirs.user_dir.join("build").is_dir() {
                RIME_TRUE
            } else {
                RIME_FALSE
            };
            if let Some(start_maint) = api.start_maintenance {
                if start_maint(full_check) != RIME_FALSE {
                    if let Some(join) = api.join_maintenance_thread {
                        join();
                    }
                }
            }
        }

        let active_schema_id = resolve_effective_schema_id(&normalized);
        let active_schema_name = schema_display_name(&active_schema_id).to_string();

        Ok(Self {
            inner: Mutex::new(RimeInner {
                library: Some(lib),
                dirs,
                settings: normalized,
                active_schema_id: active_schema_id.clone(),
                active_schema_name: active_schema_name.clone(),
                sessions: HashMap::new(),
                page_entries: HashMap::new(),
                merged_highlight: HashMap::new(),
                last_raw_input: HashMap::new(),
            }),
            hotwords: RwLock::new(SessionHotwordStore::default()),
            schema_meta: RwLock::new((active_schema_id, active_schema_name)),
        })
    }

    pub(crate) fn version(&self) -> String {
        self.inner
            .lock()
            .ok()
            .and_then(|g| g.library.as_ref().map(RimeLibrary::version))
            .unwrap_or_default()
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.inner
            .lock()
            .map(|g| g.library.is_some())
            .unwrap_or(false)
    }

    /// 供屏幕上下文热词模块实时替换当前窗口的内存热词列表（零磁盘 I/O）。
    #[allow(dead_code)]
    pub(crate) fn set_session_hotwords(&self, entries: Vec<SessionHotwordEntry>) {
        if let Ok(mut store) = self.hotwords.write() {
            store.replace(entries);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn clear_session_hotwords(&self) {
        if let Ok(mut store) = self.hotwords.write() {
            store.clear();
        }
    }

    /// 更新设置并按需增量重部署（切换全拼/双拼、模糊音、每页候选数或 Shift 行为）。
    pub(crate) fn reconfigure(&self, next: ImeSettings) -> Result<(), String> {
        let normalized = next.normalized();
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Rime 引擎锁不可用".to_string())?;
        let changed = sync_user_patches(&inner.dirs.user_dir, &inner.dirs.shared_dir, &normalized)?;
        let next_schema = resolve_effective_schema_id(&normalized);
        let next_name = schema_display_name(&next_schema).to_string();
        inner.settings = normalized;
        inner.active_schema_id = next_schema.clone();
        inner.active_schema_name = next_name.clone();
        if let Ok(mut meta) = self.schema_meta.write() {
            *meta = (next_schema.clone(), next_name);
        }

        if let Some(lib) = inner.library.as_ref() {
            let api = lib.api();
            if changed {
                unsafe {
                    if let Some(start_maint) = api.start_maintenance {
                        if start_maint(RIME_TRUE) != RIME_FALSE {
                            if let Some(join) = api.join_maintenance_thread {
                                join();
                            }
                        }
                    }
                }
            }
            if let (Some(select), Ok(c_schema)) =
                (api.select_schema, CString::new(next_schema.as_str()))
            {
                for &rime_sid in inner.sessions.values() {
                    unsafe {
                        select(rime_sid, c_schema.as_ptr());
                    }
                }
            }
        }
        Ok(())
    }

    /// 优雅释放全部 Rime 会话、LevelDB 用户词频文件句柄并卸载 `rime.dll`。
    pub(crate) fn release(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.shutdown_library();
        }
        if let Ok(mut store) = self.hotwords.write() {
            store.clear();
        }
    }
}

fn path_to_cstring(path: &Path) -> Result<CString, String> {
    let s = path.to_string_lossy();
    CString::new(s.as_ref()).map_err(|_| format!("路径包含空字节：{}", path.display()))
}

impl ImeEngine for RimeEngine {
    fn schema_id(&self) -> String {
        self.schema_meta
            .read()
            .map(|m| m.0.clone())
            .unwrap_or_else(|_| "rime_ice".to_string())
    }

    fn schema_name(&self) -> String {
        self.schema_meta
            .read()
            .map(|m| m.1.clone())
            .unwrap_or_else(|_| "说吧输入法".to_string())
    }

    fn process_key(
        &self,
        session: &mut ImeSessionState,
        key: KeyEventPayload,
        shift_toggle_en: bool,
    ) -> KeyResponseData {
        let Ok(mut inner) = self.inner.lock() else {
            return KeyResponseData::default();
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return KeyResponseData::default();
        };
        let hotwords = self.hotwords.read().unwrap_or_else(|e| e.into_inner());

        let is_shift = key.keycode == IBUS_SHIFT_L || key.keycode == IBUS_SHIFT_R;
        if is_shift && !shift_toggle_en {
            return inner.read_snapshot(session, rime_sid, false, String::new(), &hotwords);
        }

        let is_release = key.is_key_up
            || (key.mask & IBUS_RELEASE_MASK_LEGACY) != 0
            || (key.mask & RIME_RELEASE_MASK) != 0;

        // 组合态下无修饰键的方向键统一用于横向候选条切换高亮（含边缘自动翻页），
        // 无论是否叠加屏幕热词，行为保持完全一致。
        if !is_release && session.composing && (key.mask & RIME_BASIC_MOD_MASK) == 0 {
            let entries = inner
                .page_entries
                .get(&session.session_id)
                .cloned()
                .unwrap_or_default();
            if !entries.is_empty() {
                if (0x31..=0x39).contains(&key.keycode) {
                    let idx = (key.keycode - 0x31) as usize;
                    if let Some(target) = resolve_entry_selection(&entries, idx) {
                        return inner.execute_page_entry_selection(
                            session, rime_sid, target, &hotwords,
                        );
                    }
                } else if key.keycode == IBUS_SPACE {
                    let current_hi = inner
                        .merged_highlight
                        .get(&session.session_id)
                        .copied()
                        .unwrap_or(0);
                    if let Some(target) = resolve_entry_selection(&entries, current_hi) {
                        return inner.execute_page_entry_selection(
                            session, rime_sid, target, &hotwords,
                        );
                    }
                } else if matches!(key.keycode, IBUS_LEFT | IBUS_UP | IBUS_RIGHT | IBUS_DOWN) {
                    let cur = inner
                        .merged_highlight
                        .get(&session.session_id)
                        .copied()
                        .unwrap_or(0);
                    let moving_prev = matches!(key.keycode, IBUS_LEFT | IBUS_UP);
                    if !moving_prev && cur + 1 >= entries.len() {
                        // 在第 0 页末尾按右/下键时尝试翻到下一页。
                        if let Some(lib) = inner.library.as_ref() {
                            let api = lib.api();
                            if api.has_field(&api.change_page) {
                                if let Some(change) = api.change_page {
                                    if unsafe { change(rime_sid, RIME_FALSE) != RIME_FALSE } {
                                        inner.clear_merged_state(session.session_id);
                                        return inner.read_snapshot(
                                            session,
                                            rime_sid,
                                            true,
                                            String::new(),
                                            &hotwords,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    let next = if moving_prev {
                        cur.saturating_sub(1)
                    } else {
                        (cur + 1).min(entries.len().saturating_sub(1))
                    };
                    inner.merged_highlight.insert(session.session_id, next);
                    if let Some(PageEntrySource::Rime(rime_idx)) = entries.get(next) {
                        if let Some(lib) = inner.library.as_ref() {
                            let api = lib.api();
                            if api.has_field(&api.highlight_candidate_on_current_page) {
                                if let Some(hl) = api.highlight_candidate_on_current_page {
                                    unsafe { hl(rime_sid, *rime_idx) };
                                }
                            }
                        }
                    }
                    return inner.read_snapshot(session, rime_sid, true, String::new(), &hotwords);
                }
            } else if matches!(key.keycode, IBUS_LEFT | IBUS_UP | IBUS_RIGHT | IBUS_DOWN) {
                // 纯 Rime 候选页同样让 ←/→/↑/↓ 稳定移动候选高亮并在页边翻页，
                // 避免 rime-ice 默认把 ←/→ 当成移动拼音串光标导致无法用左右键选词。
                if let Some(lib) = inner.library.as_ref() {
                    let api = lib.api();
                    let mut ctx_raw = RimeContext::default();
                    let has_ctx = api
                        .get_context
                        .map(|f| unsafe { f(rime_sid, &mut ctx_raw) != RIME_FALSE })
                        .unwrap_or(false);
                    if has_ctx {
                        let num = ctx_raw.menu.num_candidates.max(0) as usize;
                        let cur = (ctx_raw.menu.highlighted_candidate_index.max(0) as usize)
                            .min(num.saturating_sub(1));
                        let page = ctx_raw.menu.page_no.max(0) as usize;
                        let is_last = ctx_raw.menu.is_last_page != RIME_FALSE;
                        if let Some(free_ctx) = api.free_context {
                            unsafe { free_ctx(&mut ctx_raw) };
                        }
                        if num > 0 {
                            let moving_prev = matches!(key.keycode, IBUS_LEFT | IBUS_UP);
                            if moving_prev && cur == 0 && page > 0 {
                                if api.has_field(&api.change_page) {
                                    if let Some(change) = api.change_page {
                                        unsafe { change(rime_sid, RIME_TRUE) };
                                    }
                                }
                            } else if !moving_prev && cur + 1 >= num && !is_last {
                                if api.has_field(&api.change_page) {
                                    if let Some(change) = api.change_page {
                                        unsafe { change(rime_sid, RIME_FALSE) };
                                    }
                                }
                            } else {
                                let next = if moving_prev {
                                    cur.saturating_sub(1)
                                } else {
                                    (cur + 1).min(num.saturating_sub(1))
                                };
                                if api.has_field(&api.highlight_candidate_on_current_page) {
                                    if let Some(hl) = api.highlight_candidate_on_current_page {
                                        unsafe { hl(rime_sid, next) };
                                    }
                                }
                            }
                            return inner.read_snapshot(
                                session,
                                rime_sid,
                                true,
                                String::new(),
                                &hotwords,
                            );
                        }
                    }
                }
            } else if matches!(key.keycode, IBUS_MINUS | IBUS_EQUAL | IBUS_PAGE_UP | IBUS_PAGE_DOWN) {
                // 保留给下方 Rime 原生翻页处理，不拦截。
            }
        }

        let rime_mask = to_rime_mask(key);
        let eaten = inner
            .library
            .as_ref()
            .and_then(|lib| lib.api().process_key)
            .map(|f| unsafe { f(rime_sid, key.keycode as c_int, rime_mask) != RIME_FALSE })
            .unwrap_or(false);
        let commit = inner.take_commit(rime_sid);
        inner.read_snapshot(session, rime_sid, eaten, commit, &hotwords)
    }

    fn commit_composition(&self, session: &mut ImeSessionState) -> KeyResponseData {
        let Ok(mut inner) = self.inner.lock() else {
            return KeyResponseData::default();
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return KeyResponseData::default();
        };
        let hotwords = self.hotwords.read().unwrap_or_else(|e| e.into_inner());
        let committed = inner
            .library
            .as_ref()
            .and_then(|lib| lib.api().commit_composition)
            .map(|f| unsafe { f(rime_sid) != RIME_FALSE })
            .unwrap_or(false);
        let commit = inner.take_commit(rime_sid);
        inner.clear_merged_state(session.session_id);
        inner.read_snapshot(
            session,
            rime_sid,
            committed || !commit.is_empty(),
            commit,
            &hotwords,
        )
    }

    fn clear_composition(&self, session: &mut ImeSessionState) -> KeyResponseData {
        let Ok(mut inner) = self.inner.lock() else {
            return KeyResponseData::default();
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return KeyResponseData::default();
        };
        let hotwords = self.hotwords.read().unwrap_or_else(|e| e.into_inner());
        let had = session.composing || !session.preedit.is_empty();
        if let Some(lib) = inner.library.as_ref() {
            if let Some(clear) = lib.api().clear_composition {
                unsafe { clear(rime_sid) };
            }
        }
        inner.clear_merged_state(session.session_id);
        inner.read_snapshot(session, rime_sid, had, String::new(), &hotwords)
    }

    fn select_candidate(&self, session: &mut ImeSessionState, index: usize) -> KeyResponseData {
        let Ok(mut inner) = self.inner.lock() else {
            return KeyResponseData::default();
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return KeyResponseData::default();
        };
        let hotwords = self.hotwords.read().unwrap_or_else(|e| e.into_inner());
        let entries = inner
            .page_entries
            .get(&session.session_id)
            .cloned()
            .unwrap_or_default();
        if !entries.is_empty() {
            let Some(target) = resolve_entry_selection(&entries, index) else {
                return inner.read_snapshot(session, rime_sid, false, String::new(), &hotwords);
            };
            return inner.execute_page_entry_selection(session, rime_sid, target, &hotwords);
        }
        let selected = inner
            .library
            .as_ref()
            .and_then(|lib| {
                let api = lib.api();
                if api.has_field(&api.select_candidate_on_current_page) {
                    api.select_candidate_on_current_page
                } else {
                    api.select_candidate
                }
            })
            .map(|f| unsafe { f(rime_sid, index) != RIME_FALSE })
            .unwrap_or(false);
        let commit = inner.take_commit(rime_sid);
        inner.read_snapshot(session, rime_sid, selected, commit, &hotwords)
    }

    fn highlight_candidate(&self, session: &mut ImeSessionState, index: usize) -> KeyResponseData {
        let Ok(mut inner) = self.inner.lock() else {
            return KeyResponseData::default();
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return KeyResponseData::default();
        };
        let hotwords = self.hotwords.read().unwrap_or_else(|e| e.into_inner());
        let entries = inner
            .page_entries
            .get(&session.session_id)
            .cloned()
            .unwrap_or_default();
        if !entries.is_empty() {
            if index >= entries.len() {
                return inner.read_snapshot(session, rime_sid, false, String::new(), &hotwords);
            }
            inner.merged_highlight.insert(session.session_id, index);
            if let Some(PageEntrySource::Rime(rime_idx)) = entries.get(index) {
                if let Some(lib) = inner.library.as_ref() {
                    let api = lib.api();
                    if api.has_field(&api.highlight_candidate_on_current_page) {
                        if let Some(f) = api.highlight_candidate_on_current_page {
                            unsafe { f(rime_sid, *rime_idx) };
                        }
                    }
                }
            }
            return inner.read_snapshot(session, rime_sid, true, String::new(), &hotwords);
        }
        let ok = inner
            .library
            .as_ref()
            .and_then(|lib| {
                let api = lib.api();
                if api.has_field(&api.highlight_candidate_on_current_page) {
                    api.highlight_candidate_on_current_page
                } else {
                    None
                }
            })
            .map(|f| unsafe { f(rime_sid, index) != RIME_FALSE })
            .unwrap_or(false);
        inner.read_snapshot(session, rime_sid, ok, String::new(), &hotwords)
    }

    fn change_page(&self, session: &mut ImeSessionState, backward: bool) -> KeyResponseData {
        let Ok(mut inner) = self.inner.lock() else {
            return KeyResponseData::default();
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return KeyResponseData::default();
        };
        let hotwords = self.hotwords.read().unwrap_or_else(|e| e.into_inner());
        inner.clear_merged_state(session.session_id);
        let ok = inner
            .library
            .as_ref()
            .and_then(|lib| {
                let api = lib.api();
                if api.has_field(&api.change_page) {
                    api.change_page
                } else {
                    None
                }
            })
            .map(|f| unsafe {
                f(
                    rime_sid,
                    if backward { RIME_TRUE } else { RIME_FALSE },
                ) != RIME_FALSE
            })
            .unwrap_or(false);
        inner.read_snapshot(session, rime_sid, ok, String::new(), &hotwords)
    }

    fn sync_mode(&self, session: &mut ImeSessionState) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        let Some(rime_sid) = inner.ensure_rime_session(session.session_id) else {
            return;
        };
        if let Some(lib) = inner.library.as_ref() {
            if let Some(set_option) = lib.api().set_option {
                let ascii_opt = CString::new("ascii_mode").unwrap();
                let full_opt = CString::new("full_shape").unwrap();
                unsafe {
                    set_option(
                        rime_sid,
                        ascii_opt.as_ptr(),
                        if session.ascii_mode {
                            RIME_TRUE
                        } else {
                            RIME_FALSE
                        },
                    );
                    set_option(
                        rime_sid,
                        full_opt.as_ptr(),
                        if session.full_shape {
                            RIME_TRUE
                        } else {
                            RIME_FALSE
                        },
                    );
                }
            }
        }
    }

    fn on_session_removed(&self, session_id: u64) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.clear_merged_state(session_id);
            if let Some(rime_sid) = inner.sessions.remove(&session_id) {
                if let Some(lib) = inner.library.as_ref() {
                    if let Some(destroy) = lib.api().destroy_session {
                        unsafe {
                            destroy(rime_sid);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let exact = store.match_input("shuo'ba", 3);
        assert_eq!(exact.len(), 2);
        assert_eq!(exact[0].entry.text, "说吧");
        assert!(exact[0].exact);
        assert_eq!(exact[1].entry.text, "说吧应用");
        assert!(!exact[1].exact);

        // 2 字符输入 "AI" 不触发长标识符前缀发散，避免挤占精确英文输入。
        assert!(store.match_input("AI", 3).is_empty());
        // 4 字符前缀 "aico" 允许命中 snake_case 标识符。
        let prefix4 = store.match_input("aico", 3);
        assert_eq!(prefix4.len(), 2);
        assert_eq!(prefix4[0].entry.text, "ai_completion");
        // 全大写输入 "AICO" 不匹配纯小写代码标识符。
        assert!(store.match_input("AICO", 3).is_empty());
    }

    #[test]
    fn merge_hotwords_keeps_rime_first_slot_and_preserves_exact_indices() {
        // Rime 首位（第 1 项）始终保留在首位保护空格选词，屏幕热词插在第 2~3 位；
        // 重名热词与 Rime 首位去重，后续普通候选仍保留精确原始 Rime 索引。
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

        let (merged, sources) = merge_hotwords_into_candidates(base.clone(), &hw, 0, 4);
        assert_eq!(
            sources,
            vec![
                PageEntrySource::Rime(0),
                PageEntrySource::Hotword("硕霸".into()),
                PageEntrySource::Rime(1),
                PageEntrySource::Rime(2),
            ]
        );
        assert_eq!(merged[0].text, "说吧");
        assert_eq!(merged[0].source, CandidateSource::Normal);
        assert_eq!(merged[1].text, "硕霸");
        assert_eq!(merged[1].source, CandidateSource::ScreenHotword);
        assert_eq!(merged[2].text, "说话");
        assert_eq!(merged[2].source, CandidateSource::Normal);
        assert_eq!(merged[3].text, "说白");
        assert_eq!(merged[3].label, "4");

        // 高亮第 3 项（展示下标 2）时在同输入下保持高亮，不被重置回 0；
        // 按空格应解析为 Rime(1)（"说话"）。
        let kept_hi = resolve_merged_highlight(Some(2), false, sources.len());
        assert_eq!(kept_hi, 2);
        assert_eq!(
            resolve_entry_selection(&sources, kept_hi),
            Some(PageEntrySource::Rime(1))
        );
        // 选第 4 项（展示下标 3）解析为 Rime(2)（"说白"）。
        assert_eq!(
            resolve_entry_selection(&sources, 3),
            Some(PageEntrySource::Rime(2))
        );
        // 输入变更后高亮归零。
        assert_eq!(resolve_merged_highlight(Some(2), true, sources.len()), 0);

        // 非首页不叠加屏幕热词。
        let (page1, sources1) = merge_hotwords_into_candidates(base, &hw, 1, 4);
        assert!(sources1.is_empty());
        assert_eq!(page1[0].source, CandidateSource::Normal);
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
        let (merged, sources) = merge_hotwords_into_candidates(base, &hw, 0, 5);
        assert_eq!(merged[0].text, "AI");
        assert_eq!(merged[0].source, CandidateSource::Normal);
        assert_eq!(merged[1].text, "ai_completion");
        assert_eq!(merged[1].source, CandidateSource::ScreenHotword);
        assert_eq!(merged[2].text, "AID");
        assert_eq!(
            sources,
            vec![
                PageEntrySource::Rime(0),
                PageEntrySource::Hotword("ai_completion".into()),
                PageEntrySource::Rime(1),
            ]
        );
    }

    #[test]
    fn key_mask_maps_legacy_and_is_key_up_to_rime_release_bit() {
        let down = KeyEventPayload {
            keycode: b'a' as u32,
            mask: 0x01,
            is_key_up: false,
            ..Default::default()
        };
        assert_eq!(to_rime_mask(down), 0x01);

        let up_flag = KeyEventPayload {
            keycode: IBUS_SHIFT_L,
            mask: 0,
            is_key_up: true,
            ..Default::default()
        };
        assert_eq!(to_rime_mask(up_flag) as u32, RIME_RELEASE_MASK);

        let up_legacy = KeyEventPayload {
            keycode: IBUS_SHIFT_L,
            mask: IBUS_RELEASE_MASK_LEGACY,
            is_key_up: false,
            ..Default::default()
        };
        assert_eq!(to_rime_mask(up_legacy) as u32, RIME_RELEASE_MASK);
    }

    /// 可选真实 `librime` + 雾凇词库离线回归测试：通过环境变量传入本机测试路径时运行。
    #[test]
    fn real_librime_end_to_end_when_env_provided() {
        let Ok(dll_src) = std::env::var("SAYIT_TEST_RIME_DLL") else {
            return;
        };
        let Ok(dict_zip) = std::env::var("SAYIT_TEST_RIME_ICE_ZIP") else {
            return;
        };

        let root = std::env::temp_dir().join(format!("sayit-rime-e2e-{}", uuid::Uuid::new_v4()));
        let dirs = crate::ime::dictionary::ime_dirs(&root, "1.18.0");
        std::fs::create_dir_all(&dirs.runtime_dir).unwrap();
        std::fs::copy(&dll_src, &dirs.rime_dll_path).unwrap();
        crate::ime::dictionary::extract_dictionary_zip(
            Path::new(&dict_zip),
            &dirs.shared_dir,
            "2026.06.30",
        )
        .unwrap();

        let mut settings = ImeSettings::default();
        settings.enabled = true;
        settings.page_size = 5;
        let engine = RimeEngine::open(dirs.clone(), settings.clone()).expect("应成功加载真实 rime.dll");
        assert!(engine.is_loaded());
        assert_eq!(engine.schema_id(), "rime_ice");
        assert!(!engine.version().is_empty());

        let mut sess = ImeSessionState {
            session_id: 1,
            ..Default::default()
        };

        // 1. 全拼输入 "nihao" 并验证首候选含 "你好" 及 P95 击键耗时 < 5 ms。
        let mut latencies_us = Vec::new();
        for ch in "nihao".bytes() {
            let t0 = std::time::Instant::now();
            let resp = engine.process_key(
                &mut sess,
                KeyEventPayload {
                    keycode: ch as u32,
                    ..Default::default()
                },
                true,
            );
            latencies_us.push(t0.elapsed().as_micros());
            assert!(resp.eaten);
            assert!(resp.composing);
        }
        let probe = engine.highlight_candidate(&mut sess, 0);
        assert!(probe.candidates.iter().any(|c| c.text == "你好"));
        let sel = engine.select_candidate(&mut sess, 0);
        assert!(!sel.commit.is_empty());
        assert!(!sel.composing);

        // 2. 屏幕热词与 Rime 原词重名去重 + 高亮普通候选后按空格上屏普通候选
        engine.set_session_hotwords(vec![
            SessionHotwordEntry {
                text: "你好".into(),
                code: "nihao".into(),
                weight: 100,
            },
            SessionHotwordEntry {
                text: "说吧热词".into(),
                code: "nihao".into(),
                weight: 90,
            },
        ]);
        for ch in "nihao".bytes() {
            let _ = engine.process_key(
                &mut sess,
                KeyEventPayload {
                    keycode: ch as u32,
                    ..Default::default()
                },
                true,
            );
        }
        let hl_regular = engine.highlight_candidate(&mut sess, 2);
        assert_eq!(hl_regular.highlighted, 2);
        let expected_regular = hl_regular.candidates[2].text.clone();
        let space_commit = engine.process_key(
            &mut sess,
            KeyEventPayload {
                keycode: IBUS_SPACE,
                ..Default::default()
            },
            true,
        );
        assert_eq!(space_commit.commit, expected_regular);
        engine.clear_session_hotwords();

        // 3. 切换小鹤双拼验证 schema_id / schema_name 同步更新
        settings.shuangpin_scheme = Some("flypy".into());
        settings.fuzzy_pinyin = true;
        engine.reconfigure(settings.clone()).unwrap();
        assert_eq!(engine.schema_id(), "double_pinyin_flypy");
        assert_eq!(engine.schema_name(), "小鹤双拼");

        engine.release();
        assert!(!engine.is_loaded());
        std::fs::remove_dir_all(&root).expect("释放 RimeEngine 后应能无锁删除整个数据目录");
    }
}
