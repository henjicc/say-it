//! 面向内置 AI 输入法的低功耗事件驱动屏幕上下文监听与热词注入服务。
//!
//! - 仅在输入法启用且存在活跃非受保护会话时由焦点切换触发，空闲零轮询；
//! - 窗口切换优先走轻量 UIA / 窗口标题抓取，仅在 UIA 文字极少且停留超过防抖阈值后节流触发本地 OCR；
//! - 命中密码框、只读框或黑名单应用时立即清空屏幕摘要与热词缓存，绝不截图、OCR、抽词或发起 AI 预热；
//! - 切窗热词进入短时衰减队列（最多保留最近 2 个历史窗口、超时自动清理），绝不污染持久化个人词库。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
#[cfg(not(sayit_sdk_host))]
use tauri::Manager;

#[cfg(not(sayit_sdk_host))]
use crate::active_app_context::{capture_for_ime_context, ActiveAppContextExtractionMethod};
use crate::active_app_context::{
    is_blocked_app_name, normalized_app_stem, redact_sensitive_text, ActivationTarget,
    CaptureStatus, CapturedActiveAppContext, BUILTIN_SENSITIVE_APPS,
};
use crate::application::learning::LearningRule;
use crate::ime::hotword_extractor::{
    extract_hotwords_from_text, merge_with_personal_lexicon, PinyinTable, MAX_SCREEN_HOTWORDS,
};
use crate::ime::msime::{MsimeEngine, SessionHotwordEntry};
use crate::ime::session::ImeSessionState;
use crate::providers::capabilities::HotwordEntry;
use crate::state::ImeSettings;
#[cfg(not(sayit_sdk_host))]
use crate::state::RuntimeState;

/// 屏幕上下文服务所需的宿主状态与原生抓取接口：隔离桌面端 `AppHandle`/`RuntimeState` 与独立 SDK 宿主。
pub trait ScreenContextHost: Send + Sync + 'static {
    fn ime_settings(&self) -> ImeSettings;
    fn active_msime_engine(&self) -> Option<Arc<MsimeEngine>>;
    fn focused_session_snapshot(&self) -> Option<ImeSessionState>;
    fn effective_blocked_apps(&self) -> Vec<String>;
    fn personal_lexicon(&self) -> (Vec<HotwordEntry>, Vec<LearningRule>);
    fn capture_native_text(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext;
    fn capture_window_ocr(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext;
}

#[cfg(not(sayit_sdk_host))]
struct TauriScreenContextHost(tauri::AppHandle);

#[cfg(not(sayit_sdk_host))]
impl ScreenContextHost for TauriScreenContextHost {
    fn ime_settings(&self) -> ImeSettings {
        self.0
            .state::<RuntimeState>()
            .ime
            .lock()
            .map(|g| g.clone().normalized())
            .unwrap_or_default()
    }

    fn active_msime_engine(&self) -> Option<Arc<MsimeEngine>> {
        self.0
            .state::<RuntimeState>()
            .ime_runtime
            .active_msime_engine()
    }

    fn focused_session_snapshot(&self) -> Option<ImeSessionState> {
        self.0
            .state::<RuntimeState>()
            .ime_runtime
            .sessions
            .focused_session_snapshot()
    }

    fn effective_blocked_apps(&self) -> Vec<String> {
        let state = self.0.state::<RuntimeState>();
        effective_blocked_apps(&state)
    }

    fn personal_lexicon(&self) -> (Vec<HotwordEntry>, Vec<LearningRule>) {
        let state = self.0.state::<RuntimeState>();
        let global_hotwords = crate::application::customization::prefs(&state).hotwords;
        let learning_rules = state
            .learning_rules
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        (global_hotwords, learning_rules)
    }

    fn capture_native_text(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext {
        capture_for_ime_context(
            target,
            blocked,
            ActiveAppContextExtractionMethod::NativeText,
            cancel,
        )
    }

    fn capture_window_ocr(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext {
        capture_for_ime_context(
            target,
            blocked,
            ActiveAppContextExtractionMethod::Ocr,
            cancel,
        )
    }
}

/// 缓存给 L2 AI 层复用的屏幕摘要上限（字符数）。
const MAX_SUMMARY_CHARS: usize = 1_000;
/// 切窗后保留的历史窗口数量（便于跨窗对照打字）。
const MAX_DECAY_HISTORY_WINDOWS: usize = 2;
/// 历史窗口热词自动过期时间。
const WINDOW_DECAY_TTL: Duration = Duration::from_secs(180);
/// UIA 文字极少时触发本地 OCR 补全前的停留防抖时间。
const OCR_DEBOUNCE: Duration = Duration::from_millis(800);
/// 同一或不同窗口两次本地 OCR 补全之间的最小节流间隔。
const OCR_MIN_INTERVAL: Duration = Duration::from_secs(5);

/// 代码编辑器 / 终端进程名（用于自然语言句末续写克制门控）。
const CODE_EDITOR_APPS: &[&str] = &[
    "code",
    "code-insiders",
    "cursor",
    "windsurf",
    "idea64",
    "clion64",
    "rustrover64",
    "pycharm64",
    "webstorm64",
    "goland64",
    "devenv",
    "sublime_text",
    "nvim",
    "vim",
    "windowsterminal",
    "wt",
    "cmd",
    "powershell",
    "pwsh",
    "alacritty",
    "wezterm-gui",
];

/// 缓存在内存中的当前脱敏屏幕摘要，供候选重排、续写与纠错复用。
#[derive(Clone, Debug)]
pub struct CachedScreenContext {
    pub window_key: (u64, u32),
    pub context_key: String,
    pub app_name: String,
    pub window_title: Option<String>,
    pub summary: String,
    pub is_code_editor: bool,
    pub updated_at: Instant,
}

#[derive(Clone, Debug)]
struct WindowHotwordSlice {
    window_key: (u64, u32),
    entries: Vec<SessionHotwordEntry>,
    updated_at: Instant,
}

/// 切窗短时衰减队列：保留当前窗口 + 最近 2 个降权历史窗口，超期自动清理。
#[derive(Default)]
pub(crate) struct WindowDecayQueue {
    current: Option<WindowHotwordSlice>,
    history: VecDeque<WindowHotwordSlice>,
}

impl WindowDecayQueue {
    pub(crate) fn update_window(
        &mut self,
        window_key: (u64, u32),
        entries: Vec<SessionHotwordEntry>,
        now: Instant,
    ) {
        self.prune_expired(now);
        if let Some(prev) = self.current.take() {
            if prev.window_key != window_key && !prev.entries.is_empty() {
                self.history.retain(|item| item.window_key != prev.window_key);
                self.history.push_front(prev);
                while self.history.len() > MAX_DECAY_HISTORY_WINDOWS {
                    self.history.pop_back();
                }
            }
        }
        self.history.retain(|item| item.window_key != window_key);
        self.current = Some(WindowHotwordSlice {
            window_key,
            entries,
            updated_at: now,
        });
    }

    pub(crate) fn prune_expired(&mut self, now: Instant) {
        self.history
            .retain(|slice| now.saturating_duration_since(slice.updated_at) <= WINDOW_DECAY_TTL);
    }

    pub(crate) fn clear(&mut self) {
        self.current = None;
        self.history.clear();
    }

    /// 导出合并并按窗口远近衰减权重后的屏幕热词表（当前 100%，历史 1 降权至 60%，历史 2 降权至 35%）。
    pub(crate) fn collect_decayed(&mut self, now: Instant) -> Vec<SessionHotwordEntry> {
        self.prune_expired(now);
        let mut best: HashMap<String, SessionHotwordEntry> = HashMap::new();
        let mut apply_slice = |slice: &WindowHotwordSlice, factor_num: i32, factor_den: i32| {
            for item in &slice.entries {
                let weighted = ((item.weight * factor_num) / factor_den).max(1);
                match best.get_mut(&item.text) {
                    Some(existing) if existing.weight >= weighted => {}
                    Some(existing) => existing.weight = weighted,
                    None => {
                        best.insert(
                            item.text.clone(),
                            SessionHotwordEntry {
                                text: item.text.clone(),
                                code: item.code.clone(),
                                weight: weighted,
                            },
                        );
                    }
                }
            }
        };

        if let Some(cur) = &self.current {
            apply_slice(cur, 100, 100);
        }
        for (idx, slice) in self.history.iter().enumerate() {
            let factor = if idx == 0 { 60 } else { 35 };
            apply_slice(slice, factor, 100);
        }
        best.into_values().collect()
    }
}

pub fn is_app_blocked(app_name: &str, blocked_apps: &[String]) -> bool {
    is_blocked_app_name(app_name, blocked_apps)
}

pub fn is_code_editor_app(app_name: &str) -> bool {
    let stem = normalized_app_stem(app_name);
    CODE_EDITOR_APPS.iter().any(|editor| stem == *editor)
}

fn compute_context_key(summary: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(summary.as_bytes());
    let digest = hasher.finalize();
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn truncate_summary(raw: &str, max_chars: usize) -> String {
    let redacted = redact_sensitive_text(raw);
    let trimmed = redacted.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

/// 为 L2 重排/续写/纠错构建共享屏幕上下文前缀字符串（与 `sayit-llm` 状态快照对齐）。
pub fn format_llm_screen_prefix(summary: &str) -> String {
    let cleaned = summary.replace("<|", "< |");
    format!(
        "<|im_start|>system\n你是中文输入法上下文语言模型，参考屏幕内容精准预测用户输入。<|im_end|>\n\
         <|im_start|>user\n<screen>\n{cleaned}\n</screen>\n"
    )
}

/// 低功耗屏幕上下文服务：挂在 `ImeRuntime` 中随输入法启停。
pub struct ImeScreenContextService {
    generation: AtomicU64,
    active_cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// 串行化 `clear_all` 与后台抓取提交，防止旧窗口/敏感窗口竞态写回缓存。
    commit_lock: Mutex<()>,
    cached: RwLock<Option<CachedScreenContext>>,
    decay_queue: Mutex<WindowDecayQueue>,
    pinyin: RwLock<Arc<PinyinTable>>,
    last_ocr_at: Mutex<Option<Instant>>,
}

impl Default for ImeScreenContextService {
    fn default() -> Self {
        Self {
            generation: AtomicU64::new(0),
            active_cancel: Mutex::new(None),
            commit_lock: Mutex::new(()),
            cached: RwLock::new(None),
            decay_queue: Mutex::new(WindowDecayQueue::default()),
            pinyin: RwLock::new(Arc::new(PinyinTable::default())),
            last_ocr_at: Mutex::new(None),
        }
    }
}

impl ImeScreenContextService {
    pub fn reload_pinyin_table(&self, loaded: PinyinTable) {
        crate::application::snippets::refresh_shared_pinyin(loaded.clone());
        *self.pinyin.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(loaded);
    }

    pub fn pinyin_table(&self) -> Arc<PinyinTable> {
        self.pinyin
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::new(PinyinTable::default()))
    }

    pub fn cached_context(&self) -> Option<CachedScreenContext> {
        self.cached.read().ok().and_then(|g| g.clone())
    }

    /// 取消所有在途采样任务（用于切窗、失焦、停用或进入密码框）。
    fn cancel_inflight(&self) -> u64 {
        let next_gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut guard) = self.active_cancel.lock() {
            if let Some(flag) = guard.take() {
                flag.store(true, Ordering::Release);
            }
        }
        next_gen
    }

    /// 立即清空屏幕上下文缓存、衰减队列及水杉会话热词（密码框、黑名单或关闭输入法时强制调用）。
    pub fn clear_all(&self, msime: Option<&MsimeEngine>) {
        let _commit_guard = self.commit_lock.lock();
        self.cancel_inflight();
        if let Ok(mut guard) = self.cached.write() {
            *guard = None;
        }
        if let Ok(mut queue) = self.decay_queue.lock() {
            queue.clear();
        }
        if let Some(engine) = msime {
            engine.clear_session_hotwords();
        }
    }

    /// 失焦时取消在途防抖 OCR 任务，但保留短时衰减队列（供跨窗对照打字）。
    pub fn on_focus_lost(&self) {
        self.cancel_inflight();
    }

    /// 仅刷新个人全局热词与已确认学习规则（当屏幕热词关闭或无新屏内容时仍保留个人基础热词）。
    pub fn refresh_personal_hotwords_with(
        &self,
        global_hotwords: &[HotwordEntry],
        learning_rules: &[LearningRule],
        msime: &MsimeEngine,
    ) {
        let pinyin = self.pinyin_table();
        let merged =
            merge_with_personal_lexicon(Vec::new(), global_hotwords, learning_rules, &pinyin);
        msime.set_session_hotwords(merged);
    }

    /// 仅刷新个人全局热词与已确认学习规则（桌面端便捷封装）。
    #[cfg(not(sayit_sdk_host))]
    pub(crate) fn refresh_personal_hotwords_only(
        &self,
        state: &RuntimeState,
        msime: &MsimeEngine,
    ) {
        let global_hotwords = crate::application::customization::prefs(state).hotwords;
        let learning_rules = state
            .learning_rules
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        self.refresh_personal_hotwords_with(&global_hotwords, &learning_rules, msime);
    }

    /// 处理会话焦点变化事件（桌面端封装，委托至 `on_session_focus_in_with_host`）。
    #[cfg(not(sayit_sdk_host))]
    pub(crate) fn on_session_focus_in(
        self: &Arc<Self>,
        app: &tauri::AppHandle,
        session: &ImeSessionState,
    ) {
        self.on_session_focus_in_with_host(Arc::new(TauriScreenContextHost(app.clone())), session);
    }

    /// 处理会话焦点变化事件：按需触发低功耗 UIA + 防抖节流本地 OCR 采样与零延迟热词注入。
    pub fn on_session_focus_in_with_host(
        self: &Arc<Self>,
        host: Arc<dyn ScreenContextHost>,
        session: &ImeSessionState,
    ) {
        let settings = host.ime_settings().normalized();
        let msime = host.active_msime_engine();

        // 1. 总开关未启用：完全静默。
        if !settings.enabled {
            self.clear_all(msime.as_deref());
            return;
        }

        // 2. 密码框或只读字段红线：立即清空上下文缓存与会话热词，严禁采集/推理。
        if session.is_protected() {
            self.clear_all(msime.as_deref());
            return;
        }

        // 3. 检查应用黑名单（始终合并内置密码管理器兜底名单）。
        let blocked_apps = merge_builtin_blocked_apps(host.effective_blocked_apps());
        if is_app_blocked(&session.app_name, &blocked_apps) {
            self.clear_all(msime.as_deref());
            return;
        }

        let needs_context = settings.screen_hotwords_enabled
            || settings.ranking_mode.uses_sayit()
            || settings.ai_completion_enabled
            || settings.ai_correction_enabled;
        if !needs_context {
            self.cancel_inflight();
            if let Ok(mut guard) = self.cached.write() {
                *guard = None;
            }
            if let Some(engine) = msime.as_deref() {
                let (global_hotwords, learning_rules) = host.personal_lexicon();
                self.refresh_personal_hotwords_with(&global_hotwords, &learning_rules, engine);
            }
            return;
        }

        // 无有效窗口句柄时仅刷新个人热词，不发起跨进程 UIA 探测。
        if session.hwnd == 0 || session.pid == 0 || session.pid == std::process::id() {
            if let Some(engine) = msime.as_deref() {
                let (global_hotwords, learning_rules) = host.personal_lexicon();
                self.refresh_personal_hotwords_with(&global_hotwords, &learning_rules, engine);
            }
            return;
        }

        let window_key = (session.hwnd, session.pid);
        // 同一窗口极短时间内重复 focus_in（如菜单闪烁）不重复抓取。
        if let Some(existing) = self.cached_context() {
            if existing.window_key == window_key && existing.updated_at.elapsed() < Duration::from_secs(2) {
                return;
            }
        }

        let gen = self.cancel_inflight();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.active_cancel.lock() {
            *guard = Some(Arc::clone(&cancel_flag));
        }

        let service = Arc::clone(self);
        let fallback_app_name = session.app_name.clone();
        let target = ActivationTarget {
            window_handle: session.hwnd as isize,
            process_id: session.pid,
            cursor_position: None,
        };

        crate::async_rt::spawn(async move {
            service
                .run_capture_pipeline(
                    host,
                    gen,
                    window_key,
                    target,
                    fallback_app_name,
                    blocked_apps,
                    settings,
                    cancel_flag,
                )
                .await;
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_capture_pipeline(
        self: Arc<Self>,
        host: Arc<dyn ScreenContextHost>,
        gen: u64,
        window_key: (u64, u32),
        target: ActivationTarget,
        fallback_app_name: String,
        blocked_apps: Vec<String>,
        settings: ImeSettings,
        cancel_flag: Arc<AtomicBool>,
    ) {
        // 阶段 1：极轻量 UIA / 窗口标题抓取（独立阻塞线程，不阻塞 Tokio worker 或按键 IPC）。
        let host_for_native = Arc::clone(&host);
        let blocked_for_native = blocked_apps.clone();
        let cancel_for_native = Arc::clone(&cancel_flag);
        let native_ctx = match tokio::task::spawn_blocking(move || {
            host_for_native.capture_native_text(target, &blocked_for_native, &cancel_for_native)
        })
        .await
        {
            Ok(ctx) => ctx,
            Err(_) => return,
        };

        if self.is_stale(gen, &cancel_flag) {
            return;
        }

        // 若探针层检测到敏感密码框、黑名单，或返回的真实进程名/应用名命中黑名单，立即清空并中止。
        if matches!(
            native_ctx.status,
            CaptureStatus::Blocked | CaptureStatus::Sensitive
        ) || is_app_blocked(&native_ctx.process_name, &blocked_apps)
            || is_app_blocked(&native_ctx.app_name, &blocked_apps)
        {
            let msime = host.active_msime_engine();
            self.clear_all(msime.as_deref());
            return;
        }

        self.apply_captured_context(
            host.as_ref(),
            gen,
            &cancel_flag,
            window_key,
            &fallback_app_name,
            &blocked_apps,
            &native_ctx,
            &settings,
        );

        // 阶段 2：仅当开启屏幕热词且原生 UIA 文字极少时，停留防抖 800ms + 5s 节流后补一次本地 OCR。
        if !settings.screen_hotwords_enabled || !native_ctx.needs_ocr_supplement() {
            return;
        }
        tokio::time::sleep(OCR_DEBOUNCE).await;
        if self.is_stale(gen, &cancel_flag) {
            return;
        }

        // 再次确认当前焦点仍是同一非受保护、非黑名单会话。
        {
            let Some(focused) = host.focused_session_snapshot() else {
                return;
            };
            if focused.is_protected()
                || (focused.hwnd, focused.pid) != window_key
                || is_app_blocked(&focused.app_name, &blocked_apps)
            {
                return;
            }
        }

        if !self.try_claim_ocr_slot() {
            return;
        }

        let host_for_ocr = Arc::clone(&host);
        let blocked_for_ocr = blocked_apps.clone();
        let cancel_for_ocr = Arc::clone(&cancel_flag);
        let ocr_ctx = match tokio::task::spawn_blocking(move || {
            host_for_ocr.capture_window_ocr(target, &blocked_for_ocr, &cancel_for_ocr)
        })
        .await
        {
            Ok(ctx) => ctx,
            Err(_) => return,
        };

        if self.is_stale(gen, &cancel_flag) {
            return;
        }
        if matches!(
            ocr_ctx.status,
            CaptureStatus::Blocked | CaptureStatus::Sensitive
        ) || is_app_blocked(&ocr_ctx.process_name, &blocked_apps)
            || is_app_blocked(&ocr_ctx.app_name, &blocked_apps)
        {
            let msime = host.active_msime_engine();
            self.clear_all(msime.as_deref());
            return;
        }

        let merged = native_ctx.with_ocr(&ocr_ctx);
        self.apply_captured_context(
            host.as_ref(),
            gen,
            &cancel_flag,
            window_key,
            &fallback_app_name,
            &blocked_apps,
            &merged,
            &settings,
        );
    }

    fn is_stale(&self, gen: u64, cancel_flag: &AtomicBool) -> bool {
        cancel_flag.load(Ordering::Acquire) || self.generation.load(Ordering::Acquire) != gen
    }

    fn try_claim_ocr_slot(&self) -> bool {
        let Ok(mut guard) = self.last_ocr_at.lock() else {
            return false;
        };
        let now = Instant::now();
        if let Some(prev) = *guard {
            if now.saturating_duration_since(prev) < OCR_MIN_INTERVAL {
                return false;
            }
        }
        *guard = Some(now);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_captured_context(
        &self,
        host: &dyn ScreenContextHost,
        gen: u64,
        cancel_flag: &AtomicBool,
        window_key: (u64, u32),
        fallback_app_name: &str,
        blocked_apps: &[String],
        ctx: &CapturedActiveAppContext,
        settings: &ImeSettings,
    ) {
        let app_name = if !ctx.app_name.is_empty() {
            ctx.app_name.clone()
        } else if !ctx.process_name.is_empty() {
            ctx.process_name.clone()
        } else {
            fallback_app_name.to_string()
        };

        let prefix_to_warm: Option<(String, String)> = {
            let _commit_guard = self.commit_lock.lock();
            if self.is_stale(gen, cancel_flag) {
                return;
            }
            // 提交前锁内复核：焦点仍匹配目标窗口、非密码框且未命中黑名单。
            let Some(focused) = host.focused_session_snapshot() else {
                return;
            };
            if focused.is_protected()
                || (focused.hwnd, focused.pid) != window_key
                || is_app_blocked(&focused.app_name, blocked_apps)
                || is_app_blocked(&ctx.process_name, blocked_apps)
                || is_app_blocked(&app_name, blocked_apps)
            {
                return;
            }

            let formatted = ctx.format_for_prompt();
            let summary = truncate_summary(&formatted, MAX_SUMMARY_CHARS);
            let is_code_editor =
                is_code_editor_app(&ctx.process_name) || is_code_editor_app(&app_name);

            // 1. 更新内存脱敏屏幕摘要，并按需准备 GPU 前缀预热载荷。
            let mut warm = None;
            if !summary.is_empty() {
                let context_key = compute_context_key(&summary);
                let prev_key = self.cached_context().map(|c| c.context_key);
                let snapshot = CachedScreenContext {
                    window_key,
                    context_key: context_key.clone(),
                    app_name: app_name.clone(),
                    window_title: ctx.window_title.clone(),
                    summary: summary.clone(),
                    is_code_editor,
                    updated_at: Instant::now(),
                };
                if let Ok(mut guard) = self.cached.write() {
                    *guard = Some(snapshot);
                }
                if prev_key.as_deref() != Some(context_key.as_str())
                    && (settings.ranking_mode.uses_sayit() || settings.ai_completion_enabled)
                    && crate::providers::local_llm::is_ime_gpu_ready()
                {
                    warm = Some((context_key, format_llm_screen_prefix(&summary)));
                }
            }

            // 2. 抽取屏幕专词、更新衰减队列、融合全局/学习词库并零延迟注入 MsimeEngine。
            if let Some(msime) = host.active_msime_engine() {
                let pinyin = self.pinyin_table();
                let screen_entries = if settings.screen_hotwords_enabled && !formatted.is_empty() {
                    let fresh =
                        extract_hotwords_from_text(&formatted, &pinyin, MAX_SCREEN_HOTWORDS);
                    if let Ok(mut queue) = self.decay_queue.lock() {
                        let now = Instant::now();
                        queue.update_window(window_key, fresh, now);
                        queue.collect_decayed(now)
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                let (global_hotwords, learning_rules) = host.personal_lexicon();
                let merged = merge_with_personal_lexicon(
                    screen_entries,
                    &global_hotwords,
                    &learning_rules,
                    &pinyin,
                );
                msime.set_session_hotwords(merged);
            }
            warm
        };

        // 3. 若 GPU 本地模型已在驻留态且屏幕摘要发生变化，异步低优先级预热前缀状态快照。
        if let Some((prefix_key, prefix)) = prefix_to_warm {
            crate::async_rt::spawn(async move {
                let _ = crate::providers::local_llm::warm_ime_prefix(prefix_key, prefix).await;
            });
        }
    }
}

/// 将用户黑名单与内置敏感安全软件兜底名单合并去重。
pub fn merge_builtin_blocked_apps(mut list: Vec<String>) -> Vec<String> {
    for &builtin in BUILTIN_SENSITIVE_APPS {
        if !list.iter().any(|item| normalized_app_stem(item) == builtin) {
            list.push(builtin.to_string());
        }
    }
    list
}

/// 合并用户配置的黑名单应用与内置敏感安全软件兜底名单，统一传递给底层探针与会话门控。
#[cfg(not(sayit_sdk_host))]
pub(crate) fn effective_blocked_apps(state: &RuntimeState) -> Vec<String> {
    merge_builtin_blocked_apps(read_blocked_apps(state))
}

/// 供事件调度层判断当前会话所属应用是否命中黑名单（含内置密码管理器）。
#[cfg(not(sayit_sdk_host))]
pub(crate) fn is_session_blocked(state: &RuntimeState, app_name: &str) -> bool {
    let blocked = effective_blocked_apps(state);
    is_app_blocked(app_name, &blocked)
}

#[cfg(not(sayit_sdk_host))]
fn read_blocked_apps(state: &RuntimeState) -> Vec<String> {
    state
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| {
            settings
                .dictation_prefs
                .get("activeAppContextBlockedApps")
                .and_then(serde_json::Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw(text: &str, code: &str, weight: i32) -> SessionHotwordEntry {
        SessionHotwordEntry {
            text: text.into(),
            code: code.into(),
            weight,
        }
    }

    #[test]
    fn decay_queue_retains_two_previous_windows_with_decayed_weights_and_expires_old() {
        let mut q = WindowDecayQueue::default();
        let t0 = Instant::now();
        q.update_window((1, 100), vec![hw("词一", "ciyi", 100)], t0);
        q.update_window((2, 200), vec![hw("词二", "cier", 100)], t0 + Duration::from_secs(5));
        q.update_window((3, 300), vec![hw("词三", "cisan", 100)], t0 + Duration::from_secs(10));

        let active = q.collect_decayed(t0 + Duration::from_secs(15));
        let weight_of = |name: &str| active.iter().find(|e| e.text == name).map(|e| e.weight);
        assert_eq!(weight_of("词三"), Some(100));
        assert_eq!(weight_of("词二"), Some(60));
        assert_eq!(weight_of("词一"), Some(35));

        // 第四个窗口挤出最早的窗口 1
        q.update_window((4, 400), vec![hw("词四", "cisi", 100)], t0 + Duration::from_secs(20));
        let active2 = q.collect_decayed(t0 + Duration::from_secs(25));
        assert!(active2.iter().all(|e| e.text != "词一"));
        assert!(active2.iter().any(|e| e.text == "词三"));

        // 超过 TTL 后历史窗口全部自动过期清理，仅保留当前窗口
        let expired = q.collect_decayed(t0 + Duration::from_secs(250));
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].text, "词四");
    }

    #[test]
    fn blocked_app_detection_matches_user_list_and_builtin_password_managers() {
        let user_blocked = vec!["WeChat.exe".to_string(), "MyBank".to_string()];
        assert!(is_app_blocked("wechat.exe", &user_blocked));
        assert!(is_app_blocked("C:\\Program Files\\MyBank\\MyBank.exe", &user_blocked));
        assert!(is_app_blocked("1Password.exe", &[]));
        assert!(is_app_blocked("KeePassXC.exe", &[]));
        assert!(!is_app_blocked("notepad.exe", &user_blocked));
    }

    #[test]
    fn clear_all_immediately_wipes_cached_context_and_decay_queue() {
        let service = ImeScreenContextService::default();
        if let Ok(mut guard) = service.cached.write() {
            *guard = Some(CachedScreenContext {
                window_key: (1, 2),
                context_key: "abc".into(),
                app_name: "Code".into(),
                window_title: Some("demo.rs".into()),
                summary: "屏幕内容".into(),
                is_code_editor: true,
                updated_at: Instant::now(),
            });
        }
        if let Ok(mut queue) = service.decay_queue.lock() {
            queue.update_window((1, 2), vec![hw("星尘引擎", "xingchenyinqing", 100)], Instant::now());
        }

        service.clear_all(None);
        assert!(service.cached_context().is_none());
        let remaining = service.decay_queue.lock().unwrap().collect_decayed(Instant::now());
        assert!(remaining.is_empty());
    }

    #[test]
    fn summary_truncation_redacts_secrets_and_respects_budget() {
        let raw = format!("密钥 sk-1234567890abcdefghijklmnop {}", "中".repeat(1200));
        let summary = truncate_summary(&raw, MAX_SUMMARY_CHARS);
        assert!(!summary.contains("sk-1234567890"));
        assert!(summary.contains("[已脱敏密钥]"));
        assert!(summary.chars().count() <= MAX_SUMMARY_CHARS);
    }

    #[cfg(not(sayit_sdk_host))]
    #[test]
    fn effective_blocked_apps_always_includes_builtin_sensitive_apps_and_blocks_stale_gen() {
        let state = RuntimeState::default();
        let list = effective_blocked_apps(&state);
        assert!(list.iter().any(|a| a == "1password"));
        assert!(list.iter().any(|a| a == "keepassxc"));
        assert!(is_session_blocked(&state, "Bitwarden.exe"));
        assert!(!is_session_blocked(&state, "notepad.exe"));

        // 切窗或 clear_all 后旧 generation 被判定为过期。
        let service = ImeScreenContextService::default();
        let gen1 = service.cancel_inflight();
        let flag = Arc::new(AtomicBool::new(false));
        assert!(!service.is_stale(gen1, &flag));
        service.clear_all(None);
        assert!(service.is_stale(gen1, &flag));
    }
}
