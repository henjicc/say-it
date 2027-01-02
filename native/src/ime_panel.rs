use super::*;
use application::ImeSettings;
use picker::{Picker, dropdown};
use sayit_sdk_host::ime_host::{
    CandidateUiUpdate, DedicatedModelUpdate, HotwordEntry, ImeCommitBridge, ImeHostCallbacks,
    ImeProgress, ImeSnippet, NativeImeHost, NativeScreenContextProvider, NeuralStatusUpdate,
};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

pub const TAB: usize = 7;
pub const ICON: &str = crate::widgets::KEYBOARD;
const MSIME_REPO: &str = "https://github.com/metasequoiaime/msime";

pub(crate) struct PinyinScheme {
    pub(crate) value: &'static str,
    pub(crate) label: &'static str,
    pub(crate) shuangpin: Option<&'static str>,
}

pub(crate) const PINYIN_SCHEMES: [PinyinScheme; 8] = [
    PinyinScheme {
        value: "full",
        label: "全拼",
        shuangpin: None,
    },
    PinyinScheme {
        value: "double_pinyin_flypy",
        label: "小鹤双拼",
        shuangpin: Some("double_pinyin_flypy"),
    },
    PinyinScheme {
        value: "double_pinyin",
        label: "自然码双拼",
        shuangpin: Some("double_pinyin"),
    },
    PinyinScheme {
        value: "double_pinyin_mspy",
        label: "微软双拼",
        shuangpin: Some("double_pinyin_mspy"),
    },
    PinyinScheme {
        value: "double_pinyin_sogou",
        label: "搜狗双拼",
        shuangpin: Some("double_pinyin_sogou"),
    },
    PinyinScheme {
        value: "double_pinyin_abc",
        label: "智能 ABC 双拼",
        shuangpin: Some("double_pinyin_abc"),
    },
    PinyinScheme {
        value: "double_pinyin_ziguang",
        label: "紫光双拼",
        shuangpin: Some("double_pinyin_ziguang"),
    },
    PinyinScheme {
        value: "double_pinyin_jiajia",
        label: "拼音加加双拼",
        shuangpin: Some("double_pinyin_jiajia"),
    },
];

pub(crate) const RANKING_MODES: [(&str, &str); 4] = [
    ("basic", "基础排序"),
    ("msime", "水杉神经重排"),
    ("sayit", "说吧 AI 语义重排"),
    ("hybrid", "混合增强"),
];

pub(crate) const PAGE_SIZES: [u8; 7] = [3, 4, 5, 6, 7, 8, 9];

pub(crate) fn scheme_label(ime: &ImeSettings) -> &'static str {
    let key = ime.scheme_key();
    PINYIN_SCHEMES
        .iter()
        .find(|o| o.value == key)
        .map_or("全拼", |o| o.label)
}

pub(crate) fn ranking_label(ime: &ImeSettings) -> &'static str {
    RANKING_MODES
        .iter()
        .find(|(v, _)| *v == ime.ranking_mode)
        .map_or("水杉神经重排", |(_, l)| *l)
}

pub(crate) const IME_ISOLATION_BLOCK_REASON: &str = "当前 Windows TSF 输入法组件（sayit-tsf v0.1.9）硬编码了正式版 CLSID、ProgramData\\SayItIME 与通信管道，尚不具备独立测试版隔离身份。为避免覆盖或卸载正式版输入法及抢占管道，原生测试版已禁用系统注册与后台输入法服务，仅保留本地偏好配置。";
pub(crate) const IME_DATA_DIR_ISOLATION_BLOCK_REASON: &str = "独立数据目录模式下已禁用 Windows TSF 输入法系统注册与后台输入法服务，以避免覆盖正式版输入法或抢占通信管道，仅保留本地偏好配置。";

pub(crate) fn ime_isolation_block_reason_for(
    product_id: &str,
    isolated_data_dir: bool,
) -> Option<&'static str> {
    if product_id == sayit_sdk_host::host::PRODUCT_ID_NSH_BETA {
        Some(IME_ISOLATION_BLOCK_REASON)
    } else if isolated_data_dir {
        Some(IME_DATA_DIR_ISOLATION_BLOCK_REASON)
    } else {
        None
    }
}

pub(crate) fn ime_isolation_block_reason() -> Option<&'static str> {
    ime_isolation_block_reason_for(crate::ID, crate::identity::is_isolated_data_dir())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImeLifecycleAction {
    StartupAutoRestore,
    Enable,
    Disable,
    Redeploy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ImeActionPlan {
    LocalDisableOnly,
    Blocked(String),
}

/// 统一决定全部 IME 生命周期路径在隔离期内的行为：禁止触发 UAC、注册表修改或管道抢占，停用仅清理本地偏好。
pub(crate) fn plan_ime_action(
    action: ImeLifecycleAction,
    block_reason: &str,
) -> ImeActionPlan {
    match action {
        ImeLifecycleAction::Disable => ImeActionPlan::LocalDisableOnly,
        ImeLifecycleAction::StartupAutoRestore
        | ImeLifecycleAction::Enable
        | ImeLifecycleAction::Redeploy => ImeActionPlan::Blocked(block_reason.to_owned()),
    }
}

fn idle_phase() -> String {
    if ime_isolation_block_reason().is_some() {
        "blocked".into()
    } else {
        "idle".into()
    }
}

pub(crate) fn probe_host_tsf_registered() -> bool {
    sayit_sdk_host::ime_host::is_tsf_registered()
}

static IME_HOST: OnceLock<Arc<NativeImeHost>> = OnceLock::new();
/// 串行化后台线程中的 `start`/`stop` 生命周期操作，防止异步停止与正在启动的词库加载交错。
static HOST_LIFECYCLE_LOCK: Mutex<()> = Mutex::new(());

fn ime_host() -> &'static Arc<NativeImeHost> {
    IME_HOST.get_or_init(|| Arc::new(NativeImeHost::new()))
}

/// 供 `delivery.rs` 查询当前活跃的进程内 TSF 语音直提交桥接；输入法服务未运行时返回 `None`。
pub(crate) fn active_commit_bridge() -> Option<Arc<dyn ImeCommitBridge>> {
    let host = IME_HOST.get()?;
    host.is_running().then(|| host.commit_bridge())
}

#[derive(Clone, Default)]
struct ImeHostContextSnapshot {
    blocked_apps: Vec<String>,
    global_hotwords: Vec<HotwordEntry>,
    learning_rules: Vec<sayit_sdk_host::LearningRule>,
}

struct HostScreenContextProvider {
    snapshot: Arc<RwLock<ImeHostContextSnapshot>>,
}

impl NativeScreenContextProvider for HostScreenContextProvider {
    fn blocked_apps(&self) -> Vec<String> {
        self.snapshot
            .read()
            .map(|g| g.blocked_apps.clone())
            .unwrap_or_default()
    }

    fn personal_lexicon(&self) -> (Vec<HotwordEntry>, Vec<sayit_sdk_host::LearningRule>) {
        self.snapshot
            .read()
            .map(|g| (g.global_hotwords.clone(), g.learning_rules.clone()))
            .unwrap_or_default()
    }

    fn capture_native_text(
        &self,
        target: sayit_sdk_host::ActivationTarget,
        blocked: &[String],
        cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> sayit_sdk_host::CapturedActiveAppContext {
        crate::context::capture_ime_context(target, blocked, false, cancel)
    }

    fn capture_window_ocr(
        &self,
        target: sayit_sdk_host::ActivationTarget,
        blocked: &[String],
        cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> sayit_sdk_host::CapturedActiveAppContext {
        crate::context::capture_ime_context(target, blocked, true, cancel)
    }
}

enum HostUiEvent {
    Neural(NeuralStatusUpdate),
    DedicatedModel(DedicatedModelUpdate),
}

fn build_host_settings(ime: &ImeSettings) -> sayit_sdk_host::ImeSettings {
    let ranking_mode = match ime.ranking_mode.trim().to_ascii_lowercase().as_str() {
        "basic" => sayit_sdk_host::ImeRankingMode::Basic,
        "sayit" => sayit_sdk_host::ImeRankingMode::Sayit,
        "hybrid" => sayit_sdk_host::ImeRankingMode::Hybrid,
        _ => sayit_sdk_host::ImeRankingMode::Msime,
    };
    sayit_sdk_host::ImeSettings {
        enabled: ime.enabled,
        schema_id: ime.schema_id.clone(),
        shuangpin_scheme: ime.shuangpin_scheme.clone(),
        learning_enabled: ime.learning_enabled,
        autocorrect_enabled: ime.autocorrect_enabled,
        fuzzy_pinyin: ime.fuzzy_pinyin,
        shift_toggle_en: ime.shift_toggle_en,
        page_size: ime.page_size,
        screen_hotwords_enabled: ime.screen_hotwords_enabled,
        ranking_mode,
        ai_completion_enabled: ime.ai_completion_enabled,
        ai_correction_enabled: ime.ai_correction_enabled,
        grammar_model_enabled: ime.grammar_model_enabled,
    }
    .normalized()
}

fn build_host_snippets(p: &application::Preferences) -> Vec<ImeSnippet> {
    if !p.snippets_enabled {
        return Vec::new();
    }
    p.snippets
        .iter()
        .filter(|item| item.enabled && !item.content.trim().is_empty())
        .map(|item| ImeSnippet {
            trigger: item.trigger.clone(),
            aliases: item.aliases.clone(),
            shortcut_code: item.shortcut_code.clone(),
            content: item.content.clone(),
        })
        .collect()
}

fn convert_learned_rules(
    learned: &[crate::history::LearnedRule],
    retention_days: u32,
    now_ts: i64,
) -> Vec<sayit_sdk_host::LearningRule> {
    let cutoff = now_ts - i64::from(retention_days.clamp(1, 3650)) * 86_400;
    let mut out = Vec::new();
    for rule in learned {
        if !rule.active || rule.candidate {
            continue;
        }
        let ts = rule.effective_ts();
        if ts > 0 && ts < cutoff {
            continue;
        }
        let scope = if rule.scope.trim().is_empty() {
            "app".to_owned()
        } else {
            rule.scope.clone()
        };
        let origin = if rule.origin.trim().is_empty() {
            "observed".to_owned()
        } else {
            rule.origin.clone()
        };
        let hotword_suggested = rule.hotword_suggestion().is_some();
        for (idx, (before, after)) in rule.pairs.iter().enumerate() {
            let before_trim = before.trim();
            let after_trim = after.trim();
            if before_trim.is_empty() || after_trim.is_empty() {
                continue;
            }
            let id = if idx == 0 {
                rule.id.to_string()
            } else {
                format!("{}:{idx}", rule.id)
            };
            out.push(sayit_sdk_host::LearningRule {
                id,
                pair_key: format!("{before_trim}=>{after_trim}"),
                before_text: before_trim.to_owned(),
                after_text: after_trim.to_owned(),
                app_name: rule.app_name.clone(),
                scope: scope.clone(),
                origin: origin.clone(),
                status: "active".into(),
                evidence_count: rule.evidence_count,
                confirmed_count: rule.confirmed_count,
                negative_count: rule.negative_count,
                last_used_at: rule.last_used_at,
                hotword_suggested,
            });
        }
    }
    out
}

fn build_learning_rules(s: Studio, retention_days: u32) -> Vec<sayit_sdk_host::LearningRule> {
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    s.history
        .learned
        .with_untracked(|learned| convert_learned_rules(learned, retention_days, now_ts))
}

fn build_host_callbacks(
    context_snapshot: Arc<RwLock<ImeHostContextSnapshot>>,
    ev_tx: tokio::sync::mpsc::UnboundedSender<HostUiEvent>,
) -> ImeHostCallbacks {
    let neural_tx = ev_tx.clone();
    let dedicated_tx = ev_tx;
    ImeHostCallbacks {
        screen_context: Some(Arc::new(HostScreenContextProvider {
            snapshot: context_snapshot,
        })),
        on_candidate_update: Some(Arc::new(|update| match update {
            CandidateUiUpdate::Sync {
                response,
                caret,
                ai_hint,
            } => crate::ime_candidate::sync_candidate_bar(&response, caret, ai_hint),
            CandidateUiUpdate::MoveCaret(caret) => {
                crate::ime_candidate::move_candidate_bar_caret(caret);
            }
            CandidateUiUpdate::Hide => crate::ime_candidate::hide_candidate_bar(),
        })),
        on_pinyin_loaded: Some(Arc::new(|table| {
            crate::snippets::refresh_pinyin_table_from_ime(table);
        })),
        on_neural_status: Some(Arc::new(move |status| {
            let _ = neural_tx.send(HostUiEvent::Neural(status));
        })),
        on_dedicated_model_status: Some(Arc::new(move |status| {
            let _ = dedicated_tx.send(HostUiEvent::DedicatedModel(status));
        })),
    }
}

fn current_overlay_look(p: &application::Preferences) -> sayit_overlay_core::look::Look {
    crate::answer::look(dark(), p.theme == 0, p.colors, &p.orb)
}

#[derive(Clone, Copy)]
pub struct ImeRuntime {
    host_gen: Stored<u64>,
    context_snapshot: Stored<Arc<RwLock<ImeHostContextSnapshot>>>,
    pub phase: Signal<String>,
    pub progress: Signal<Option<(String, u64, u64)>>,
    pub error: Signal<String>,
    pub registered: Signal<bool>,
    pub host_prod_registered: Signal<bool>,
    pub busy: Signal<bool>,
    pub active_sessions: Signal<usize>,
    pub neural_tier: Signal<Option<String>>,
    pub neural_error: Signal<String>,
    pub dedicated_model: Signal<Option<String>>,
    pub dedicated_model_error: Signal<String>,
    owner: nsh_core::element::Owner,
}

impl ImeRuntime {
    fn spawn_root<T: 'static>(self, future: impl std::future::Future<Output = T> + 'static) {
        let _ = self.owner.run(|| spawn(future));
    }

    pub fn new(preview: bool) -> Self {
        let blocked = ime_isolation_block_reason().is_some();
        Self {
            host_gen: stored(0),
            context_snapshot: stored(Arc::new(RwLock::new(ImeHostContextSnapshot::default()))),
            phase: signal(if blocked {
                "blocked".into()
            } else if preview {
                "ready".into()
            } else {
                "idle".into()
            }),
            progress: signal(None),
            error: signal(String::new()),
            registered: signal(!blocked && preview),
            host_prod_registered: signal(false),
            busy: signal(false),
            active_sessions: signal(0),
            neural_tier: signal((!blocked && preview).then(|| "6x256".into())),
            neural_error: signal(String::new()),
            dedicated_model: signal(None),
            dedicated_model_error: signal(String::new()),
            owner: nsh_core::element::Owner::current(),
        }
    }

    fn update_context_snapshot(
        self,
        s: Studio,
        blocked_apps: Vec<String>,
        global_hotwords: Vec<HotwordEntry>,
        retention_days: u32,
    ) {
        let learning_rules = build_learning_rules(s, retention_days);
        let slot = self.context_snapshot.get();
        if let Ok(mut guard) = slot.write() {
            *guard = ImeHostContextSnapshot {
                blocked_apps,
                global_hotwords,
                learning_rules,
            };
        }
    }

    fn refresh_context_snapshot(self, s: Studio) {
        let (blocked_apps, global_hotwords, retention_days) = s.prefs.with_untracked(|p| {
            let hotwords = p
                .hotwords
                .iter()
                .map(|h| HotwordEntry {
                    text: h.text.clone(),
                    weight: h.weight,
                })
                .collect();
            (
                p.context_blocked_apps.clone(),
                hotwords,
                p.history_prefs.learning_retention_days,
            )
        });
        self.update_context_snapshot(s, blocked_apps, global_hotwords, retention_days);
    }

    fn reset_runtime_signals(self) {
        self.phase.try_set(idle_phase());
        self.progress.try_set(None);
        self.active_sessions.try_set(0);
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
        self.dedicated_model.try_set(None);
        self.dedicated_model_error.try_set(String::new());
    }

    pub fn stop_nonblocking(self) {
        self.host_gen.with(|g| *g = g.wrapping_add(1));
        crate::ime_candidate::set_action_handler(None);
        crate::ime_candidate::hide_candidate_bar();
        if let Some(host) = IME_HOST.get().cloned() {
            let _ = std::thread::Builder::new()
                .name("ime-stop-bg".into())
                .spawn(move || {
                    let _guard = HOST_LIFECYCLE_LOCK
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    host.stop();
                });
        }
        self.reset_runtime_signals();
    }

    pub fn is_running(self) -> bool {
        IME_HOST.get().is_some_and(|host| host.is_running())
    }

    pub async fn stop_and_wait(self) {
        self.host_gen.with(|g| *g = g.wrapping_add(1));
        crate::ime_candidate::set_action_handler(None);
        crate::ime_candidate::hide_candidate_bar();
        if let Some(host) = IME_HOST.get().cloned() {
            let _ = nsh_core::element::blocking(move || {
                let _guard = HOST_LIFECYCLE_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                host.stop();
            })
            .await;
        }
        self.reset_runtime_signals();
    }

    fn apply_settings(self, next: ImeSettings) {
        let host_settings = build_host_settings(&next);
        self.spawn_root(async move {
            let res = nsh_core::element::blocking(move || {
                let host = ime_host();
                if !host.is_running() {
                    return Ok(false);
                }
                host.update_settings(host_settings)?;
                Ok::<bool, String>(true)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            match res {
                Ok(true) => {}
                Ok(false) => {
                    if !self.busy.get_untracked() && self.phase.get_untracked() == "ready" {
                        self.phase.try_set("error".into());
                        self.error
                            .try_set("输入法后台服务已退出，请点击「重新部署」恢复".into());
                        self.active_sessions.try_set(0);
                        self.neural_tier.try_set(None);
                        self.dedicated_model.try_set(None);
                    }
                }
                Err(err) => {
                    self.error.try_set(err);
                }
            }
        });
    }

    fn apply_snippets(self, items: Vec<ImeSnippet>) {
        self.spawn_root(async move {
            let _ = nsh_core::element::blocking(move || {
                if let Some(host) = IME_HOST.get()
                    && host.is_running()
                {
                    host.update_snippets(items);
                }
            })
            .await;
        });
    }

    fn sync_latest_controls(
        self,
        s: Studio,
        started_settings: &sayit_sdk_host::ImeSettings,
        started_snippets: &[ImeSnippet],
    ) {
        self.refresh_context_snapshot(s);
        let snap = s.prefs.get_untracked();
        crate::ime_candidate::sync_look(current_overlay_look(&snap));
        let latest_settings = build_host_settings(&snap.ime);
        if latest_settings != *started_settings {
            self.apply_settings(snap.ime.clone());
        }
        let latest_snippets = build_host_snippets(&snap);
        if latest_snippets != started_snippets {
            self.apply_snippets(latest_snippets);
        }
    }

    fn attach_host_event_listener(
        self,
        s: Studio,
        epoch: u64,
        mut ev_rx: tokio::sync::mpsc::UnboundedReceiver<HostUiEvent>,
    ) {
        self.spawn_root(async move {
            loop {
                if self.host_gen.get() != epoch {
                    break;
                }
                tokio::select! {
                    ev = ev_rx.recv() => {
                        if self.host_gen.get() != epoch {
                            break;
                        }
                        let Some(ev) = ev else {
                            break;
                        };
                        match ev {
                            HostUiEvent::Neural(status) => {
                                self.neural_tier.try_set(status.tier);
                                self.neural_error.try_set(status.error.unwrap_or_default());
                            }
                            HostUiEvent::DedicatedModel(status) => {
                                if status.on_gpu && status.model_name.is_some() {
                                    self.dedicated_model.try_set(status.model_name);
                                    self.dedicated_model_error.try_set(String::new());
                                } else {
                                    self.dedicated_model.try_set(None);
                                    self.dedicated_model_error
                                        .try_set(status.error.unwrap_or_default());
                                }
                            }
                        }
                    }
                    _ = timer(Duration::from_secs(2)) => {
                        if self.host_gen.get() != epoch {
                            break;
                        }
                        if self.busy.get_untracked() || self.phase.get_untracked() != "ready" {
                            continue;
                        }
                        let Some(host) = IME_HOST.get() else {
                            break;
                        };
                        if !host.is_running() {
                            self.active_sessions.try_set(0);
                            self.neural_tier.try_set(None);
                            self.dedicated_model.try_set(None);
                            if s.prefs.with_untracked(|p| p.ime.enabled) {
                                self.phase.try_set("error".into());
                                self.error.try_set(
                                    "输入法后台服务已意外退出，请点击「重新部署」恢复".into(),
                                );
                            } else {
                                self.phase.try_set("idle".into());
                            }
                            break;
                        }
                        let count = host.active_sessions();
                        if self.active_sessions.get_untracked() != count {
                            self.active_sessions.try_set(count);
                        }
                    }
                }
            }
        });
    }

    pub(crate) fn start_daemon(self, s: Studio, on_ready_msg: Option<&'static str>) {
        if let Some(reason) = ime_isolation_block_reason()
            && let ImeActionPlan::Blocked(msg) =
                plan_ime_action(ImeLifecycleAction::StartupAutoRestore, reason)
        {
            self.phase.try_set("blocked".into());
            self.registered.try_set(false);
            self.error.try_set(msg);
            return;
        }
        if s.preview || self.busy.get_untracked() || crate::settings_ext::is_data_root_op_active() {
            return;
        }
        let Some(data_root) = crate::settings_ext::effective_data_dir() else {
            self.error.try_set("无法定位输入法数据目录".into());
            self.phase.try_set("error".into());
            return;
        };
        let epoch = self.host_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        self.busy.try_set(true);
        self.error.try_set(String::new());
        self.active_sessions.try_set(0);
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
        self.dedicated_model.try_set(None);
        self.dedicated_model_error.try_set(String::new());
        self.phase.try_set("starting".into());
        self.progress.try_set(None);

        self.refresh_context_snapshot(s);
        let prefs_snap = s.prefs.get_untracked();
        crate::ime_candidate::sync_look(current_overlay_look(&prefs_snap));
        let host_settings = build_host_settings(&prefs_snap.ime);
        let host_snippets = build_host_snippets(&prefs_snap);
        let started_settings = host_settings.clone();
        let started_snippets = host_snippets.clone();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let callbacks = build_host_callbacks(self.context_snapshot.get(), ev_tx);
        self.attach_host_event_listener(s, epoch, ev_rx);

        self.spawn_root(async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let work = nsh_core::element::blocking(move || {
                let _guard = HOST_LIFECYCLE_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let host = Arc::clone(ime_host());
                let action_host = Arc::clone(&host);
                crate::ime_candidate::set_action_handler(Some(Arc::new(move |action| {
                    action_host.handle_candidate_bar_action(action);
                })));
                let res = host.start(
                    crate::ID,
                    data_root,
                    host_settings,
                    host_snippets,
                    callbacks,
                    |p: ImeProgress| {
                        let _ = tx.send((p.phase, p.filename, p.downloaded_bytes, p.total_bytes));
                    },
                );
                if let Err(err) = res {
                    if !host.is_running() {
                        crate::ime_candidate::set_action_handler(None);
                        crate::ime_candidate::hide_candidate_bar();
                    }
                    return Err(err);
                }
                Ok::<(), String>(())
            });
            tokio::pin!(work);
            let res = loop {
                tokio::select! {
                    Some((phase, filename, downloaded, total)) = rx.recv() => {
                        self.phase.try_set(phase);
                        self.progress.try_set(Some((filename, downloaded, total)));
                    }
                    done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
                }
            };
            self.progress.try_set(None);
            self.busy.try_set(false);
            if self.host_gen.get() != epoch {
                return;
            }
            match res {
                Ok(()) => {
                    let host = ime_host();
                    self.registered.try_set(true);
                    self.phase.try_set("ready".into());
                    self.error.try_set(String::new());
                    self.active_sessions.try_set(host.active_sessions());
                    let neural = host.neural_status();
                    if self.neural_tier.get_untracked().is_none() && neural.tier.is_some() {
                        self.neural_tier.try_set(neural.tier);
                    }
                    if self.dedicated_model.get_untracked().is_none()
                        && let Some(model) = host.dedicated_model()
                    {
                        self.dedicated_model.try_set(Some(model));
                    }
                    // 补发启动期间用户可能修改过的配置、短语、词库快照与主题。
                    self.sync_latest_controls(s, &started_settings, &started_snippets);
                    if let Some(msg) = on_ready_msg {
                        s.message.try_set(msg.into());
                    }
                }
                Err(err) => {
                    self.phase.try_set("error".into());
                    self.error.try_set(err);
                    self.registered.try_set(probe_host_tsf_registered());
                }
            }
        });
    }

    fn deploy_and_start(self, s: Studio, is_redeploy: bool) {
        let action = if is_redeploy {
            ImeLifecycleAction::Redeploy
        } else {
            ImeLifecycleAction::Enable
        };
        if let Some(reason) = ime_isolation_block_reason()
            && let ImeActionPlan::Blocked(msg) = plan_ime_action(action, reason)
        {
            self.phase.try_set("blocked".into());
            self.registered.try_set(false);
            self.error.try_set(msg.clone());
            s.message.try_set(msg);
            return;
        }
        if s.preview {
            s.prefs.update(|p| p.ime.enabled = true);
            return;
        }
        if self.busy.get_untracked() || crate::settings_ext::is_data_root_op_active() {
            return;
        }
        let Some(data_root) = crate::settings_ext::effective_data_dir() else {
            self.error.try_set("无法定位输入法数据目录".into());
            self.phase.try_set("error".into());
            return;
        };
        let epoch = self.host_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        self.busy.try_set(true);
        self.error.try_set(String::new());
        self.active_sessions.try_set(0);
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
        self.dedicated_model.try_set(None);
        self.dedicated_model_error.try_set(String::new());
        self.phase.try_set("downloading".into());
        self.progress.try_set(None);

        self.refresh_context_snapshot(s);
        let prefs_snap = s.prefs.get_untracked();
        crate::ime_candidate::sync_look(current_overlay_look(&prefs_snap));
        let mut host_settings = build_host_settings(&prefs_snap.ime);
        host_settings.enabled = true;
        let host_snippets = build_host_snippets(&prefs_snap);
        let started_settings = host_settings.clone();
        let started_snippets = host_snippets.clone();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let callbacks = build_host_callbacks(self.context_snapshot.get(), ev_tx);
        self.attach_host_event_listener(s, epoch, ev_rx);

        self.spawn_root(async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let work = nsh_core::element::blocking(move || {
                // 先执行下载与提权注册，失败时不破坏原有运行态；确认成功后替换进程内输入法宿主。
                let registered = sayit_sdk_host::ime_host::register_tsf(
                    crate::ID,
                    &data_root,
                    |p: ImeProgress| {
                        let _ = tx.send((p.phase, p.filename, p.downloaded_bytes, p.total_bytes));
                    },
                )?;
                if !registered {
                    return Err("系统输入法注册未完成，请重试".into());
                }
                let _ = tx.send(("starting".into(), String::new(), 0, 0));
                let _guard = HOST_LIFECYCLE_LOCK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let host = Arc::clone(ime_host());
                let action_host = Arc::clone(&host);
                crate::ime_candidate::set_action_handler(Some(Arc::new(move |action| {
                    action_host.handle_candidate_bar_action(action);
                })));
                let res = host.start(
                    crate::ID,
                    data_root,
                    host_settings,
                    host_snippets,
                    callbacks,
                    |p: ImeProgress| {
                        let _ = tx.send((p.phase, p.filename, p.downloaded_bytes, p.total_bytes));
                    },
                );
                if let Err(err) = res {
                    if !host.is_running() {
                        crate::ime_candidate::set_action_handler(None);
                        crate::ime_candidate::hide_candidate_bar();
                    }
                    return Err(err);
                }
                Ok::<(), String>(())
            });
            tokio::pin!(work);
            let res = loop {
                tokio::select! {
                    Some((phase, filename, downloaded, total)) = rx.recv() => {
                        self.phase.try_set(phase);
                        self.progress.try_set(Some((filename, downloaded, total)));
                    }
                    done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
                }
            };
            self.progress.try_set(None);
            self.busy.try_set(false);
            if self.host_gen.get() != epoch {
                return;
            }
            match res {
                Ok(()) => {
                    let host = ime_host();
                    self.registered.try_set(true);
                    self.phase.try_set("ready".into());
                    self.error.try_set(String::new());
                    self.active_sessions.try_set(host.active_sessions());
                    let neural = host.neural_status();
                    if self.neural_tier.get_untracked().is_none() && neural.tier.is_some() {
                        self.neural_tier.try_set(neural.tier);
                    }
                    if self.dedicated_model.get_untracked().is_none()
                        && let Some(model) = host.dedicated_model()
                    {
                        self.dedicated_model.try_set(Some(model));
                    }
                    s.prefs.update(|p| p.ime.enabled = true);
                    self.sync_latest_controls(s, &started_settings, &started_snippets);
                    s.message.try_set(
                        if is_redeploy {
                            "说吧输入法已重新部署并就绪"
                        } else {
                            "说吧输入法已启用，按 Win + 空格切换使用"
                        }
                        .into(),
                    );
                }
                Err(err) => {
                    let still_reg = probe_host_tsf_registered();
                    self.registered.try_set(still_reg);
                    let host_alive = self.is_running();
                    if is_redeploy {
                        // 重新部署失败（例如取消 UAC）不误关原本已启用的偏好。
                        self.phase.try_set(if host_alive {
                            "ready".into()
                        } else {
                            "error".into()
                        });
                        if host_alive {
                            self.active_sessions.try_set(ime_host().active_sessions());
                        }
                        self.error.try_set(err);
                    } else {
                        self.phase.try_set("error".into());
                        self.error.try_set(err);
                        s.prefs.update(|p| p.ime.enabled = false);
                    }
                }
            }
        });
    }

    fn enable(self, s: Studio) {
        self.deploy_and_start(s, false);
    }

    fn disable(self, s: Studio) {
        if let Some(reason) = ime_isolation_block_reason()
            && matches!(
                plan_ime_action(ImeLifecycleAction::Disable, reason),
                ImeActionPlan::LocalDisableOnly
            )
        {
            // 隔离保护期内仅关闭测试版自身偏好，绝不触发系统卸载，防止误卸正式版输入法。
            self.stop_nonblocking();
            self.registered.try_set(false);
            self.error.try_set(String::new());
            s.prefs.update(|p| p.ime.enabled = false);
            s.message
                .try_set("已关闭测试版输入法偏好（未触动正式版系统输入法）".into());
            return;
        }
        if s.preview {
            s.prefs.update(|p| p.ime.enabled = false);
            return;
        }
        if self.busy.get_untracked() || crate::settings_ext::is_data_root_op_active() {
            return;
        }
        self.busy.try_set(true);
        self.error.try_set(String::new());
        self.phase.try_set("unregistering".into());
        self.progress.try_set(None);
        self.spawn_root(async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let work = nsh_core::element::blocking(move || {
                // 先提权卸载，用户取消 UAC 或卸载失败时不提前杀死正在工作的输入法服务。
                let still_registered =
                    sayit_sdk_host::ime_host::unregister_tsf(crate::ID, |p: ImeProgress| {
                        let _ = tx.send((p.phase, p.filename, p.downloaded_bytes, p.total_bytes));
                    })?;
                if !still_registered {
                    crate::ime_candidate::set_action_handler(None);
                    crate::ime_candidate::hide_candidate_bar();
                    let _guard = HOST_LIFECYCLE_LOCK
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if let Some(host) = IME_HOST.get() {
                        host.stop();
                    }
                }
                Ok::<bool, String>(still_registered)
            });
            tokio::pin!(work);
            let res = loop {
                tokio::select! {
                    Some((phase, filename, downloaded, total)) = rx.recv() => {
                        self.phase.try_set(phase);
                        self.progress.try_set(Some((filename, downloaded, total)));
                    }
                    done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
                }
            };
            self.progress.try_set(None);
            self.busy.try_set(false);
            let host_alive = self.is_running();
            match res {
                Ok(false) => {
                    self.host_gen.with(|g| *g = g.wrapping_add(1));
                    self.registered.try_set(false);
                    self.error.try_set(String::new());
                    self.reset_runtime_signals();
                    s.prefs.update(|p| p.ime.enabled = false);
                    s.message.try_set("已停用并移除说吧输入法".into());
                }
                Ok(true) => {
                    self.registered.try_set(true);
                    self.phase.try_set(if host_alive {
                        "ready".into()
                    } else {
                        "error".into()
                    });
                    self.error.try_set("系统输入法条目尚未移除，请重试".into());
                }
                Err(err) => {
                    self.registered.try_set(probe_host_tsf_registered());
                    self.phase.try_set(if host_alive {
                        "ready".into()
                    } else {
                        "error".into()
                    });
                    self.error.try_set(err);
                }
            }
        });
    }

    fn redeploy(self, s: Studio) {
        self.deploy_and_start(s, true);
    }
}

pub fn watch(s: Studio) {
    if s.preview {
        return;
    }
    s.ime.refresh_context_snapshot(s);
    let prod_reg = if crate::identity::is_isolated_data_dir() {
        false
    } else {
        probe_host_tsf_registered()
    };
    s.ime.host_prod_registered.set(prod_reg);
    if let Some(reason) = ime_isolation_block_reason()
        && matches!(
            plan_ime_action(ImeLifecycleAction::StartupAutoRestore, reason),
            ImeActionPlan::Blocked(_)
        )
    {
        // 绝不在启动时自动恢复或抢占正式版 Named Pipe，亦不把正式版注册项误报为测试版/隔离版已注册。
        s.ime.registered.set(false);
        s.ime.phase.set("blocked".into());
    } else {
        s.ime.registered.set(prod_reg);
        if s.prefs.with_untracked(|p| p.ime.enabled) && prod_reg {
            s.ime.start_daemon(s, None);
        }
    }

    let ime_settings = computed(move || s.prefs.with(|p| p.ime.clone()));
    effect(move || {
        let next = ime_settings.get();
        if !next.enabled {
            if !s.ime.busy.get_untracked() && s.ime.phase.get_untracked() == "ready" {
                s.ime.stop_nonblocking();
            }
            return;
        }
        if s.ime.phase.get_untracked() == "ready" {
            s.ime.apply_settings(next);
        }
    });

    let snippets_sig = computed(move || s.prefs.with(|p| (p.snippets_enabled, p.snippets.clone())));
    effect(move || {
        let _ = snippets_sig.get();
        if s.ime.phase.get_untracked() == "ready" {
            let items = s.prefs.with_untracked(build_host_snippets);
            s.ime.apply_snippets(items);
        }
    });

    let context_prefs_sig = computed(move || {
        s.prefs.with(|p| {
            (
                p.context_blocked_apps.clone(),
                p.hotwords.clone(),
                p.history_prefs.learning_retention_days,
            )
        })
    });
    effect(move || {
        let (blocked_apps, hotwords, retention_days) = context_prefs_sig.get();
        s.history.items.with(|_| {});
        s.history.learned.with(|_| {});
        let global_hotwords = hotwords
            .into_iter()
            .map(|h| HotwordEntry {
                text: h.text,
                weight: h.weight,
            })
            .collect();
        s.ime
            .update_context_snapshot(s, blocked_apps, global_hotwords, retention_days);
    });

    let look_sig = computed(move || {
        (
            dark(),
            s.prefs.with(|p| (p.theme == 0, p.colors, p.orb.clone(), p.ui_locale.clone())),
        )
    });
    effect(move || {
        let _ = look_sig.get();
        if s.ime.phase.get_untracked() == "ready" {
            let look = s.prefs.with_untracked(current_overlay_look);
            crate::ime_candidate::sync_look(look);
        }
    });

    cleanup(move || s.ime.stop_nonblocking());
}

pub(crate) fn beta_pill() -> View {
    let t = theme();
    view()
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(t.surface_bg())
        .px(px(6.))
        .py(px(1.))
        .child(line("Beta", 10.5, t.muted).font_weight(FontWeight::MEDIUM))
}

fn status_pill(phase: &str, enabled: bool) -> View {
    let t = theme();
    let (label, bg_color, border_color, fg_color) = match phase {
        "blocked" => {
            let tint = blend(t.bg, t.warn, 14);
            ("已隔离禁用", tint, tint, t.warn)
        }
        "downloading" => {
            let tint = blend(t.bg, t.warn, 14);
            ("下载中…", tint, tint, t.warn)
        }
        "registering" => {
            let tint = blend(t.bg, t.warn, 14);
            ("注册中…", tint, tint, t.warn)
        }
        "unregistering" => {
            let tint = blend(t.bg, t.warn, 14);
            ("移除中…", tint, tint, t.warn)
        }
        "starting" => {
            let tint = blend(t.bg, t.warn, 14);
            ("启动中…", tint, tint, t.warn)
        }
        "ready" if enabled => {
            let tint = blend(t.bg, t.success, 14);
            let fg = if dark() { t.success } else { 0x047857 };
            ("已就绪", tint, tint, fg)
        }
        "error" => {
            let tint = blend(t.bg, t.err, 14);
            ("异常", tint, tint, t.err)
        }
        _ if enabled => {
            let tint = blend(t.bg, t.warn, 14);
            ("待部署", tint, tint, t.warn)
        }
        _ => ("未启用", t.surface, t.line, t.muted),
    };
    view()
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(border_color))
        .bg(rgb(bg_color))
        .px(px(8.))
        .py(px(2.))
        .child(line(label, 11.5, fg_color).font_weight(FontWeight::MEDIUM))
}

fn ranking_status_note(
    ime: &ImeSettings,
    ready: bool,
    neural_tier: Option<&str>,
    neural_error: &str,
    dedicated_model: Option<&str>,
    dedicated_error: &str,
) -> Option<String> {
    let neural = matches!(ime.ranking_mode.as_str(), "msime" | "hybrid");
    let semantic = matches!(ime.ranking_mode.as_str(), "sayit" | "hybrid");
    let mut parts = Vec::new();
    if neural {
        if let Some(tier) = neural_tier {
            parts.push(
                crate::i18n::t(&format!("水杉第二代 ONNX（{tier}）已就绪，使用本机 CPU。"))
                    .into_owned(),
            );
        } else if !neural_error.is_empty() {
            parts.push(
                crate::i18n::t(&format!("水杉神经重排模型未就绪：{neural_error}")).into_owned(),
            );
        } else if ready {
            parts.push(
                crate::i18n::t("水杉第二代 ONNX 模型正在后台准备与校准，使用本机 CPU。")
                    .into_owned(),
            );
        } else {
            parts.push(
                crate::i18n::t("水杉神经重排模型将在输入法启动后由本机 CPU 加载。").into_owned(),
            );
        }
    }
    if semantic {
        let semantic_msg = match dedicated_model {
            Some(model_name) => crate::i18n::t(&format!(
                "说吧 AI 自动重排当前使用专用模型：{model_name}。"
            ))
            .into_owned(),
            None if !dedicated_error.is_empty() => crate::i18n::t(&format!(
                "说吧 AI 专用模型未就绪：{dedicated_error}"
            ))
            .into_owned(),
            None => crate::i18n::t("说吧 AI 自动重排需要已加载的本地 GPU 模型。").into_owned(),
        };
        parts.push(semantic_msg);
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn panel(s: Studio) -> View {
    let t = theme();

    let block_reason = ime_isolation_block_reason();
    let isolated_blocked = block_reason.is_some();

    view()
        .gap(px(20.))
        .child(
            view()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pt(px(4.))
                        .pb(px(6.))
                        .child(group("说吧输入法（可选 · Beta）").pt(px(0.)).pb(px(0.)))
                        .child(dynamic(move || {
                            let phase = s.ime.phase.get();
                            let enabled = s.prefs.with(|p| p.ime.enabled);
                            status_pill(&phase, enabled)
                        })),
                )
                .child(
                    row(
                        "启用说吧输入法",
                        switch(
                            "启用说吧输入法",
                            move || !isolated_blocked && s.prefs.with(|p| p.ime.enabled),
                            move || {
                                if isolated_blocked || s.ime.busy.get_untracked() {
                                    return;
                                }
                                let enabled = s.prefs.with_untracked(|p| p.ime.enabled);
                                if enabled {
                                    s.ime.disable(s);
                                } else {
                                    s.ime.enable(s);
                                }
                            },
                        )
                        .disabled(move || isolated_blocked || s.ime.busy.get()),
                    )
                    .tooltip(tip(if let Some(reason) = block_reason {
                        reason
                    } else {
                        "默认关闭的可选功能。开启后将下载拼音词库并请求一次 Windows 管理员授权，无需重启即可在语言栏切换；关闭后自动移除语言栏条目。"
                    })),
                )
                .when(isolated_blocked, |v| {
                    let reason = block_reason.unwrap_or(IME_ISOLATION_BLOCK_REASON);
                    v.child(dynamic(move || {
                        let prod = s.ime.host_prod_registered.get();
                        let legacy_enabled = s.prefs.with(|p| p.ime.enabled);
                        let warn_fg = t.warn;
                        view()
                            .mt(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgba((t.warn << 8) | 0x44))
                            .bg(rgba((t.warn << 8) | 0x16))
                            .px(px(10.))
                            .py(px(8.))
                            .gap(px(6.))
                            .when(prod, |box_v| {
                                box_v.child(
                                    line("已检测到本机注册有正式版说吧输入法。", 12., warn_fg)
                                        .font_weight(FontWeight::MEDIUM),
                                )
                            })
                            .child(
                                line(reason, 12., warn_fg)
                                    .line_height(nsh_core::LineHeight::Multiple(1.5)),
                            )
                            .when(legacy_enabled, |box_v| {
                                box_v.child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .pt(px(2.))
                                        .child(
                                            line(
                                                "检测到测试版旧配置中保留了已启用标记（当前已安全拦截未运行）。",
                                                11.5,
                                                warn_fg,
                                            )
                                            .flex_1(),
                                        )
                                        .child(secondary("清除旧启用标记", move || {
                                            s.ime.disable(s);
                                        })),
                                )
                            })
                    }))
                })
                .child(dynamic(move || {
                    let enabled = s.prefs.with(|p| p.ime.enabled);
                    let phase = s.ime.phase.get();
                    let progress = s.ime.progress.get();
                    let err = s.ime.error.get();
                    let reg = s.ime.registered.get();
                    let active_sessions = s.ime.active_sessions.get();
                    view()
                        .gap(px(6.))
                        .when_some(
                            (phase == "downloading").then_some(progress).flatten(),
                            |v, (filename, downloaded, total)| {
                                let ratio = if total > 0 {
                                    (downloaded as f32 / total as f32).clamp(0.04, 1.0)
                                } else {
                                    0.12
                                };
                                let pct = if total > 0 {
                                    format!("{}%", (downloaded * 100 / total).min(100))
                                } else {
                                    "准备中…".into()
                                };
                                let label = if filename.is_empty() {
                                    format!("正在下载输入法资源（{pct}）")
                                } else {
                                    format!("正在下载 {filename}（{pct}）")
                                };
                                v.child(
                                    view()
                                        .gap(px(4.))
                                        .pt(px(2.))
                                        .child(line(label, 12., t.muted))
                                        .child(
                                            view()
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(t.strong_bg())
                                                .child(
                                                    view()
                                                        .h_full()
                                                        .w(relative(ratio))
                                                        .rounded_full()
                                                        .bg(rgb(t.accent)),
                                                ),
                                        ),
                                )
                            },
                        )
                        .when(phase == "registering", |v| {
                            v.child(line(
                                "正在请求 Windows 管理员授权并注册系统输入法…",
                                12.,
                                t.subtle,
                            ))
                        })
                        .when(phase == "unregistering", |v| {
                            v.child(line(
                                "正在请求 Windows 管理员授权并移除系统输入法…",
                                12.,
                                t.subtle,
                            ))
                        })
                        .when(phase == "starting", |v| {
                            v.child(line("正在启动水杉拼音引擎与候选服务…", 12., t.subtle))
                        })
                        .when(!err.is_empty(), |v| {
                            v.child(
                                line(err.clone(), 12., t.err)
                                    .line_height(nsh_core::LineHeight::Multiple(1.5))
                                    .pt(px(2.)),
                            )
                        })
                        .when(err.is_empty() && enabled && phase == "ready", |v| {
                            v.child(
                                line(
                                    format!(
                                        "水杉引擎已就绪（活跃会话 {active_sessions}），按 Win + 空格切换到「说吧输入法」"
                                    ),
                                    12.,
                                    t.subtle,
                                )
                                .line_height(nsh_core::LineHeight::Multiple(1.5))
                                .pt(px(2.)),
                            )
                        })
                        .when(
                            err.is_empty() && enabled && !reg && phase == "idle",
                            |v| {
                                v.child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.))
                                        .pt(px(2.))
                                        .child(
                                            line(
                                                "系统输入法尚未注册，请点击「重新注册」完成系统注册。",
                                                12.,
                                                t.warn,
                                            )
                                            .flex_1()
                                            .line_height(nsh_core::LineHeight::Multiple(1.5)),
                                        )
                                        .child(
                                            secondary("重新注册", move || s.ime.redeploy(s))
                                                .disabled(move || {
                                                    s.ime.busy.get() || isolated_blocked
                                                }),
                                        ),
                                )
                            },
                        )
                })),
        )
        .child(when(
            move || !isolated_blocked && s.prefs.with(|p| p.ime.enabled),
            move || {
                slide(
                    view()
                        .gap(px(20.))
                        .child(
                            view()
                                .child(group("输入方案").pt(px(0.)))
                                .child(dropdown(s, Picker::ImeScheme).tooltip(tip("支持全拼与主流双拼布局，切换后实时生效。")))
                                .child(
                                    toggle(
                                        "选词学习",
                                        move || s.prefs.with(|p| p.ime.learning_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.learning_enabled = !p.ime.learning_enabled
                                            })
                                        },
                                    )
                                    .tooltip(tip("水杉在本机学习组词习惯。同一拼音下重复选中一个词后，它会逐步靠前。关闭后保留已有记录。")),
                                )
                                .child(
                                    toggle(
                                        "拼音自动纠错",
                                        move || s.prefs.with(|p| p.ime.autocorrect_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.autocorrect_enabled =
                                                    !p.ime.autocorrect_enabled
                                            })
                                        },
                                    )
                                    .tooltip(tip("输入时为相邻键误触、字母颠倒、多打或漏打提供纠错候选。")),
                                )
                                .child(
                                    toggle(
                                        "模糊音",
                                        move || s.prefs.with(|p| p.ime.fuzzy_pinyin),
                                        move || {
                                            s.prefs
                                                .update(|p| p.ime.fuzzy_pinyin = !p.ime.fuzzy_pinyin)
                                        },
                                    )
                                    .tooltip(tip("开启后对前后鼻音（ang/an、eng/en、ing/in、ian/iang、uan/uang）进行容错匹配；不混同平翘舌与 l/n，避免高频误词。")),
                                )
                                .child(
                                    toggle(
                                        "Shift 切换中英文",
                                        move || s.prefs.with(|p| p.ime.shift_toggle_en),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.shift_toggle_en = !p.ime.shift_toggle_en
                                            })
                                        },
                                    )
                                    .tooltip(tip("轻按 Shift 键在中文与英文直通模式间快速切换。")),
                                )
                                .child(dropdown(s, Picker::ImePageSize).tooltip(tip("单页候选条展示的词条个数（3 至 9 个）。"))),
                        )
                        .child(
                            view()
                                .child(group("屏幕与 AI 增强").pt(px(0.)))
                                .child(
                                    toggle(
                                        "屏幕动态热词",
                                        move || s.prefs.with(|p| p.ime.screen_hotwords_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.screen_hotwords_enabled =
                                                    !p.ime.screen_hotwords_enabled
                                            })
                                        },
                                    )
                                    .tooltip(tip("窗口切换时提取当前屏幕中的专有名词、人名与代码标识符，零延迟展示在候选栏第 2~3 位；密码框与隐私黑名单应用内自动静默。")),
                                )
                                .child(
                                    view()
                                        .child(dropdown(s, Picker::ImeRanking).tooltip(tip("基础排序使用水杉词库和选词习惯。水杉神经重排结合上文逐键排序。说吧 AI 在停顿时结合上文和屏幕内容重排。混合增强先用水杉，仅在有上下文的长句停顿时追加 AI 判断。")))
                                        .child(dynamic(move || {
                                            let ready = s.preview
                                                || s.ime.phase.get() == "ready";
                                            let tier = s.ime.neural_tier.get();
                                            let nerr = s.ime.neural_error.get();
                                            let dedicated_live = s.ime.dedicated_model.get();
                                            let dedicated_err = s.ime.dedicated_model_error.get();
                                            let note = s.prefs.with(|p| {
                                                ranking_status_note(
                                                    &p.ime,
                                                    ready,
                                                    tier.as_deref(),
                                                    &nerr,
                                                    dedicated_live.as_deref(),
                                                    &dedicated_err,
                                                )
                                            });
                                            match note {
                                                Some(msg) => line(msg, 12., t.subtle)
                                                    .line_height(nsh_core::LineHeight::Multiple(1.5))
                                                    .pb(px(4.))
                                                    .into_element(),
                                                None => view().into_element(),
                                            }
                                        })),
                                )
                                .child(
                                    toggle(
                                        "错拼整句纠错（Ctrl + Enter）",
                                        move || s.prefs.with(|p| p.ime.ai_correction_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.ai_correction_enabled =
                                                    !p.ime.ai_correction_enabled
                                            })
                                        },
                                    )
                                    .tooltip(tip("处于拼音组合状态时按 Ctrl + Enter，针对漏字母、错序或同音专词生成整句纠错建议；非输入拼音时不拦截软件原有快捷键。")),
                                ),
                        )
                        .child(
                            view()
                                .child(group("状态与维护").pt(px(0.)))
                                .child(
                                    row(
                                        "重新部署与修复注册",
                                        action("重新部署", move || {
                                            s.ime.redeploy(s);
                                        })
                                        .gap(px(5.))
                                        .px(px(8.))
                                        .disabled(move || {
                                            s.ime.busy.get() || isolated_blocked
                                        })
                                        .child(glyph(
                                            "M21 12a9 9 0 1 1-2.64-6.36M21 3v6h-6",
                                            t.muted,
                                            13.,
                                        ))
                                        .child(line("重新部署", 12.5, t.fg)),
                                    )
                                    .tooltip(tip("重新校验系统输入法注册与词库文件；系统更新或词库异常时可使用。")),
                                )
                                .child(
                                    line("Beta 阶段提示：部分强内核反作弊游戏可能拦截第三方未签名输入法模块，游玩时切换回系统默认输入法即可；若说吧主程序退出，输入法会自动静默直通英文。", 12., t.subtle)
                                        .line_height(nsh_core::LineHeight::Multiple(1.5))
                                        .pt(px(2.)),
                                ),
                        ),
                    -6.,
                    true,
                    180.,
                )
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .pt(px(4.))
                .child(line("拼音引擎基于开源项目", 12., t.muted))
                .child(
                    action("水杉输入法", move || {
                        s.spawn_app(async move {
                            if !nsh_core::element::open_url(MSIME_REPO).await {
                                let _ = s.message.try_set("无法打开水杉输入法项目页".into());
                            }
                        });
                    })
                    .px(px(2.))
                    .h(px(20.))
                    .child(line("水杉输入法", 12., t.accent)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_isolation_block_reason_tracks_product_id_dynamically() {
        assert_eq!(
            ime_isolation_block_reason_for(sayit_sdk_host::host::PRODUCT_ID_NSH_BETA, false),
            Some(IME_ISOLATION_BLOCK_REASON)
        );
        assert_eq!(
            ime_isolation_block_reason_for(sayit_sdk_host::host::PRODUCT_ID_PRODUCTION, true),
            Some(IME_DATA_DIR_ISOLATION_BLOCK_REASON)
        );
        assert_eq!(
            ime_isolation_block_reason_for(sayit_sdk_host::host::PRODUCT_ID_PRODUCTION, false),
            None
        );
        assert_eq!(
            ime_isolation_block_reason().is_some(),
            crate::ID == sayit_sdk_host::host::PRODUCT_ID_NSH_BETA
                || crate::identity::is_isolated_data_dir()
        );
    }

    #[test]
    fn ime_lifecycle_blocks_system_registration_and_pipe_while_unisolated() {
        let reason = ime_isolation_block_reason_for(sayit_sdk_host::host::PRODUCT_ID_NSH_BETA, false)
            .expect("测试版产品 ID 必须处于隔离禁用状态");
        let isolated_reason =
            ime_isolation_block_reason_for(sayit_sdk_host::host::PRODUCT_ID_PRODUCTION, true)
                .expect("独立数据目录模式必须处于隔离禁用状态");
        assert!(matches!(
            plan_ime_action(ImeLifecycleAction::StartupAutoRestore, isolated_reason),
            ImeActionPlan::Blocked(_)
        ));
        assert!(matches!(
            plan_ime_action(ImeLifecycleAction::Enable, isolated_reason),
            ImeActionPlan::Blocked(_)
        ));

        // 启动自动恢复、启用、重新部署全部受阻，绝不覆盖/抢占正式版。
        assert!(matches!(
            plan_ime_action(ImeLifecycleAction::StartupAutoRestore, reason),
            ImeActionPlan::Blocked(_)
        ));
        assert!(matches!(
            plan_ime_action(ImeLifecycleAction::Enable, reason),
            ImeActionPlan::Blocked(_)
        ));
        assert!(matches!(
            plan_ime_action(ImeLifecycleAction::Redeploy, reason),
            ImeActionPlan::Blocked(_)
        ));

        // 停用仅操作测试版自身配置，绝不执行系统卸载。
        assert_eq!(
            plan_ime_action(ImeLifecycleAction::Disable, reason),
            ImeActionPlan::LocalDisableOnly
        );
        assert_eq!(
            idle_phase(),
            if ime_isolation_block_reason().is_some() {
                "blocked"
            } else {
                "idle"
            }
        );
    }

    #[test]
    fn build_host_settings_maps_ranking_modes_and_normalizes_bounds() {
        let mut ime = ImeSettings::default();
        ime.enabled = true;
        ime.page_size = 99;
        ime.ranking_mode = "hybrid".into();
        let host = build_host_settings(&ime);
        assert!(host.enabled);
        assert_eq!(host.page_size, 9);
        assert_eq!(host.ranking_mode, sayit_sdk_host::ImeRankingMode::Hybrid);

        ime.ranking_mode = "sayit".into();
        assert_eq!(
            build_host_settings(&ime).ranking_mode,
            sayit_sdk_host::ImeRankingMode::Sayit
        );
        ime.ranking_mode = "basic".into();
        assert_eq!(
            build_host_settings(&ime).ranking_mode,
            sayit_sdk_host::ImeRankingMode::Basic
        );
        ime.ranking_mode = "unknown".into();
        assert_eq!(
            build_host_settings(&ime).ranking_mode,
            sayit_sdk_host::ImeRankingMode::Msime
        );
    }

    #[test]
    fn convert_learned_rules_preserves_app_scope_confirmed_count_and_filters_inactive_or_expired() {
        let now = 1_700_000_000i64;
        let app_rule = crate::history::LearnedRule {
            id: uuid::Uuid::new_v4(),
            record_id: None,
            pairs: vec![("风控".into(), "风孔".into())],
            app_name: "Code.exe".into(),
            scope: "app".into(),
            scope_locked_app: true,
            origin: "manual".into(),
            active: true,
            candidate: false,
            evidence_count: 4,
            confirmed_count: 3,
            negative_count: 1,
            created_at: now - 3_600,
            updated_at: None,
            last_used_at: Some(now - 60),
            seen_apps: vec!["Code.exe".into()],
        };
        let candidate_rule = crate::history::LearnedRule {
            pairs: vec![("a".into(), "b".into())],
            candidate: true,
            created_at: now - 10,
            ..Default::default()
        };
        let inactive_rule = crate::history::LearnedRule {
            pairs: vec![("c".into(), "d".into())],
            active: false,
            created_at: now - 10,
            ..Default::default()
        };
        let expired_rule = crate::history::LearnedRule {
            pairs: vec![("e".into(), "f".into())],
            created_at: now - 10 * 86_400,
            ..Default::default()
        };

        let converted =
            convert_learned_rules(&[app_rule, candidate_rule, inactive_rule, expired_rule], 7, now);
        assert_eq!(converted.len(), 1);
        let item = &converted[0];
        assert_eq!(item.scope, "app");
        assert_eq!(item.app_name, "Code.exe");
        assert_eq!(item.confirmed_count, 3);
        assert_eq!(item.evidence_count, 4);
        assert_eq!(item.negative_count, 1);
        assert_eq!(item.last_used_at, Some(now - 60));
        assert!(item.hotword_suggested);

        // 专用模型未就绪时必须直接展示 dedicated_error，不能拿通用润色模型顶替
        let mut ime = ImeSettings::default();
        ime.ranking_mode = "sayit".into();
        let note = ranking_status_note(&ime, true, None, "", None, "缺少 0.6B 专用权重").unwrap();
        assert!(note.contains("缺少 0.6B 专用权重"));
    }
}
