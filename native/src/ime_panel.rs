use super::*;
use application::ImeSettings;
use engine::cloud::{
    self,
    wire::{ImeControl, ImeWireSettings, ImeWireSnippet},
};
use picker::{Picker, dropdown};
use std::sync::{Arc, Mutex};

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

pub(crate) use crate::engine::cloud::wire::NSH_IME_ISOLATION_BLOCK_REASON as IME_ISOLATION_BLOCK_REASON;

pub(crate) fn ime_isolation_block_reason() -> Option<&'static str> {
    Some(IME_ISOLATION_BLOCK_REASON)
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
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    const CLSID: &str = "{7C4A91E2-8D35-4F0B-9A6E-2E5B1C8D4A10}";
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let clsid_key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
    let tip_key = format!(r"SOFTWARE\Microsoft\CTF\TIP\{CLSID}");
    hklm.open_subkey_with_flags(&clsid_key, KEY_READ).is_ok()
        && hklm.open_subkey_with_flags(&tip_key, KEY_READ).is_ok()
}

fn build_wire_settings(ime: &ImeSettings) -> ImeWireSettings {
    ImeWireSettings {
        enabled: ime.enabled,
        shuangpin_schema: ime.shuangpin_scheme.clone(),
        page_size: ime.page_size,
        fuzzy_pinyin: ime.fuzzy_pinyin,
        shift_toggle_en: ime.shift_toggle_en,
        learning_enabled: ime.learning_enabled,
        autocorrect_enabled: ime.autocorrect_enabled,
        screen_hotwords_enabled: ime.screen_hotwords_enabled,
        ranking_mode: ime.ranking_mode.clone(),
        ai_correction_enabled: ime.ai_correction_enabled,
    }
}

fn build_wire_snippets(p: &application::Preferences) -> Vec<ImeWireSnippet> {
    if !p.snippets_enabled {
        return Vec::new();
    }
    p.snippets
        .iter()
        .filter(|item| item.enabled && !item.content.trim().is_empty())
        .map(|item| ImeWireSnippet {
            trigger: item.trigger.clone(),
            aliases: item.aliases.clone(),
            shortcut_code: item.shortcut_code.clone(),
            content: item.content.clone(),
        })
        .collect()
}

fn current_look(p: &application::Preferences) -> (bool, u32, u32) {
    let is_dark = dark();
    let bg = p
        .colors
        .background
        .unwrap_or(if is_dark { 0x111114 } else { 0xffffff });
    (is_dark, p.colors.accent, bg)
}

#[derive(Clone, Copy)]
pub struct ImeRuntime {
    daemon: Stored<Arc<Mutex<Option<cloud::ImeDaemon>>>>,
    daemon_gen: Stored<u64>,
    pub phase: Signal<String>,
    pub progress: Signal<Option<(String, u64, u64)>>,
    pub error: Signal<String>,
    pub registered: Signal<bool>,
    pub host_prod_registered: Signal<bool>,
    pub busy: Signal<bool>,
    pub neural_tier: Signal<Option<String>>,
    pub neural_error: Signal<String>,
}

impl ImeRuntime {
    pub fn new(preview: bool) -> Self {
        let blocked = ime_isolation_block_reason().is_some();
        Self {
            daemon: stored(Arc::new(Mutex::new(None))),
            daemon_gen: stored(0),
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
            neural_tier: signal((!blocked && preview).then(|| "6x256".into())),
            neural_error: signal(String::new()),
        }
    }

    pub fn stop_nonblocking(self) {
        self.daemon_gen.with(|g| *g = g.wrapping_add(1));
        let slot = self.daemon.get();
        if let Ok(mut guard) = slot.try_lock()
            && let Some(daemon) = guard.take()
        {
            daemon.stop_in_background();
        } else {
            let _ = std::thread::Builder::new()
                .name("ime-stop-bg".into())
                .spawn(move || {
                    if let Ok(mut guard) = slot.lock()
                        && let Some(daemon) = guard.take()
                    {
                        daemon.request_stop();
                        drop(daemon);
                    }
                });
        }
        self.phase.try_set(idle_phase());
        self.progress.try_set(None);
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
    }

    pub fn is_running(self) -> bool {
        self.daemon
            .get()
            .lock()
            .ok()
            .is_some_and(|guard| guard.is_some())
    }

    pub async fn stop_and_wait(self) {
        self.daemon_gen.with(|g| *g = g.wrapping_add(1));
        let slot = self.daemon.get();
        let _ = nsh_core::element::blocking(move || {
            if let Ok(mut guard) = slot.lock()
                && let Some(daemon) = guard.take()
            {
                daemon.request_stop();
                drop(daemon);
            }
        })
        .await;
        self.phase.try_set(idle_phase());
        self.progress.try_set(None);
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
    }

    fn send_control(self, ctrl: ImeControl) {
        let slot = self.daemon.get();
        spawn(async move {
            let dead = nsh_core::element::blocking(move || {
                if let Ok(mut guard) = slot.lock()
                    && let Some(daemon) = guard.as_ref()
                {
                    if !daemon.is_alive() {
                        guard.take();
                        return true;
                    }
                    let _ = daemon.send_control(&ctrl);
                }
                false
            })
            .await
            .unwrap_or(false);
            if dead && !self.busy.get_untracked() && self.phase.get_untracked() == "ready" {
                self.phase.try_set("error".into());
                self.error
                    .try_set("输入法后台服务已退出，请点击「重新部署」恢复".into());
                self.neural_tier.try_set(None);
            }
        });
    }

    fn sync_latest_controls(self, s: Studio) {
        let snap = s.prefs.get_untracked();
        let (is_dark, accent, bg) = current_look(&snap);
        self.send_control(ImeControl::UpdateSettings(build_wire_settings(&snap.ime)));
        self.send_control(ImeControl::UpdateSnippets(build_wire_snippets(&snap)));
        self.send_control(ImeControl::SetLook {
            dark: is_dark,
            accent,
            bg,
        });
    }

    fn attach_event_listener(
        self,
        s: Studio,
        epoch: u64,
        mut ev_rx: tokio::sync::mpsc::UnboundedReceiver<cloud::ImeDaemonEvent>,
    ) {
        spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                if self.daemon_gen.get() != epoch {
                    break;
                }
                match ev {
                    cloud::ImeDaemonEvent::NeuralStatus { tier, error } => {
                        self.neural_tier.try_set(tier);
                        self.neural_error.try_set(error.unwrap_or_default());
                    }
                    cloud::ImeDaemonEvent::Exited => {
                        if self.daemon_gen.get() == epoch
                            && !self.busy.get_untracked()
                            && self.phase.get_untracked() == "ready"
                        {
                            self.neural_tier.try_set(None);
                            if s.prefs.with_untracked(|p| p.ime.enabled) {
                                self.phase.try_set("error".into());
                                self.error.try_set(
                                    "输入法后台服务已意外退出，请点击「重新部署」恢复".into(),
                                );
                            } else {
                                self.phase.try_set("idle".into());
                            }
                        }
                        break;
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
        let epoch = self.daemon_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        self.busy.try_set(true);
        self.error.try_set(String::new());
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
        self.phase.try_set("starting".into());
        self.progress.try_set(None);
        let prefs_snap = s.prefs.get_untracked();
        let wire_settings = build_wire_settings(&prefs_snap.ime);
        let wire_snippets = build_wire_snippets(&prefs_snap);
        let (is_dark, accent, bg) = current_look(&prefs_snap);
        let slot = self.daemon.get();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel();
        self.attach_event_listener(s, epoch, ev_rx);
        spawn(async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let slot_run = slot.clone();
            let work = nsh_core::element::blocking(move || {
                if let Ok(mut guard) = slot_run.lock()
                    && let Some(prev) = guard.take()
                {
                    prev.request_stop();
                    drop(prev);
                }
                let daemon = cloud::ImeDaemon::start(
                    data_root,
                    wire_settings,
                    wire_snippets,
                    is_dark,
                    accent,
                    bg,
                    |phase, filename, downloaded, total| {
                        let _ = tx.send((phase, filename, downloaded, total));
                    },
                    move |ev| {
                        let _ = ev_tx.send(ev);
                    },
                )?;
                if let Ok(mut guard) = slot_run.lock() {
                    *guard = Some(daemon);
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
            match res {
                Ok(()) => {
                    self.registered.try_set(true);
                    self.phase.try_set("ready".into());
                    self.error.try_set(String::new());
                    // 补发启动期间用户可能修改过的配置、短语与主题。
                    self.sync_latest_controls(s);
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
        let epoch = self.daemon_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        self.busy.try_set(true);
        self.error.try_set(String::new());
        self.neural_tier.try_set(None);
        self.neural_error.try_set(String::new());
        self.phase.try_set("downloading".into());
        self.progress.try_set(None);
        let prefs_snap = s.prefs.get_untracked();
        let mut wire_settings = build_wire_settings(&prefs_snap.ime);
        wire_settings.enabled = true;
        let wire_snippets = build_wire_snippets(&prefs_snap);
        let (is_dark, accent, bg) = current_look(&prefs_snap);
        let slot = self.daemon.get();
        let (ev_tx, ev_rx) = tokio::sync::mpsc::unbounded_channel();
        self.attach_event_listener(s, epoch, ev_rx);
        spawn(async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let slot_run = slot.clone();
            let work = nsh_core::element::blocking(move || {
                // 先执行下载与提权注册，失败时不破坏原有运行态；确认成功后替换服务进程。
                let registered = cloud::ime_register(
                    data_root.clone(),
                    |phase, filename, downloaded, total| {
                        let _ = tx.send((phase, filename, downloaded, total));
                    },
                )?;
                if !registered {
                    return Err("系统输入法注册未完成，请重试".into());
                }
                let _ = tx.send(("starting".into(), String::new(), 0, 0));
                if let Ok(mut guard) = slot_run.lock()
                    && let Some(prev) = guard.take()
                {
                    prev.request_stop();
                    drop(prev);
                }
                let daemon = cloud::ImeDaemon::start(
                    data_root,
                    wire_settings,
                    wire_snippets,
                    is_dark,
                    accent,
                    bg,
                    |phase, filename, downloaded, total| {
                        let _ = tx.send((phase, filename, downloaded, total));
                    },
                    move |ev| {
                        let _ = ev_tx.send(ev);
                    },
                )?;
                if let Ok(mut guard) = slot_run.lock() {
                    *guard = Some(daemon);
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
            match res {
                Ok(()) => {
                    self.registered.try_set(true);
                    self.phase.try_set("ready".into());
                    self.error.try_set(String::new());
                    s.prefs.update(|p| p.ime.enabled = true);
                    self.sync_latest_controls(s);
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
                    let daemon_still_alive = slot
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|d| d.is_alive()))
                        .unwrap_or(false);
                    if is_redeploy {
                        // 重新部署失败（例如取消 UAC）不误关原本已启用的偏好。
                        self.phase.try_set(if daemon_still_alive {
                            "ready".into()
                        } else {
                            "error".into()
                        });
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
        let slot = self.daemon.get();
        spawn(async move {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let slot_run = slot.clone();
            let work = nsh_core::element::blocking(move || {
                // 先提权卸载，用户取消 UAC 或卸载失败时不提前杀死正在工作的输入法服务。
                let still_registered = cloud::ime_unregister(|phase, filename, downloaded, total| {
                    let _ = tx.send((phase, filename, downloaded, total));
                })?;
                if !still_registered
                    && let Ok(mut guard) = slot_run.lock()
                    && let Some(prev) = guard.take()
                {
                    prev.request_stop();
                    drop(prev);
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
            let daemon_alive = slot
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|d| d.is_alive()))
                .unwrap_or(false);
            match res {
                Ok(false) => {
                    self.daemon_gen.with(|g| *g = g.wrapping_add(1));
                    self.registered.try_set(false);
                    self.phase.try_set("idle".into());
                    self.error.try_set(String::new());
                    self.neural_tier.try_set(None);
                    self.neural_error.try_set(String::new());
                    s.prefs.update(|p| p.ime.enabled = false);
                    s.message.try_set("已停用并移除说吧输入法".into());
                }
                Ok(true) => {
                    self.registered.try_set(true);
                    self.phase.try_set(if daemon_alive {
                        "ready".into()
                    } else {
                        "error".into()
                    });
                    self.error.try_set("系统输入法条目尚未移除，请重试".into());
                }
                Err(err) => {
                    self.registered.try_set(probe_host_tsf_registered());
                    self.phase.try_set(if daemon_alive {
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
    let prod_reg = probe_host_tsf_registered();
    s.ime.host_prod_registered.set(prod_reg);
    if let Some(reason) = ime_isolation_block_reason()
        && matches!(
            plan_ime_action(ImeLifecycleAction::StartupAutoRestore, reason),
            ImeActionPlan::Blocked(_)
        )
    {
        // 绝不在启动时自动恢复或抢占正式版 Named Pipe，亦不把正式版注册项误报为测试版已注册。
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
            s.ime
                .send_control(ImeControl::UpdateSettings(build_wire_settings(&next)));
        }
    });

    let snippets_sig = computed(move || s.prefs.with(|p| (p.snippets_enabled, p.snippets.clone())));
    effect(move || {
        let _ = snippets_sig.get();
        if s.ime.phase.get_untracked() == "ready" {
            let items = s.prefs.with_untracked(build_wire_snippets);
            s.ime.send_control(ImeControl::UpdateSnippets(items));
        }
    });

    let look_sig = computed(move || (dark(), s.prefs.with(|p| p.colors)));
    effect(move || {
        let _ = look_sig.get();
        if s.ime.phase.get_untracked() == "ready" {
            let (is_dark, accent, bg) = s.prefs.with_untracked(current_look);
            s.ime.send_control(ImeControl::SetLook {
                dark: is_dark,
                accent,
                bg,
            });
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
        .bg(rgb(t.surface))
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
            None => crate::i18n::t("说吧 AI 自动重排需要已加载的本地 GPU 模型。").into_owned(),
        };
        parts.push(semantic_msg);
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn panel(s: Studio) -> View {
    let t = theme();

    let isolated_blocked = ime_isolation_block_reason().is_some();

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
                    .tooltip(line(
                        if isolated_blocked {
                            IME_ISOLATION_BLOCK_REASON
                        } else {
                            "默认关闭的可选功能。开启后将下载拼音词库并请求一次 Windows 管理员授权，无需重启即可在语言栏切换；关闭后自动移除语言栏条目。"
                        },
                        12.,
                        t.fg,
                    )),
                )
                .when(isolated_blocked, |v| {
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
                                line(IME_ISOLATION_BLOCK_REASON, 12., warn_fg)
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
                                                .bg(rgb(t.strong))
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
                                line(err.clone(), 12., RED)
                                    .line_height(nsh_core::LineHeight::Multiple(1.5))
                                    .pt(px(2.)),
                            )
                        })
                        .when(err.is_empty() && enabled && phase == "ready", |v| {
                            v.child(
                                line(
                                    "水杉引擎已就绪（活跃会话 0），按 Win + 空格切换到「说吧输入法」",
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
                                .child(dropdown(s, Picker::ImeScheme).tooltip(line(
                                    "支持全拼与主流双拼布局，切换后实时生效。",
                                    12.,
                                    t.fg,
                                )))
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
                                    .tooltip(line(
                                        "水杉在本机学习组词习惯。同一拼音下重复选中一个词后，它会逐步靠前。关闭后保留已有记录。",
                                        12.,
                                        t.fg,
                                    )),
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
                                    .tooltip(line(
                                        "输入时为相邻键误触、字母颠倒、多打或漏打提供纠错候选。",
                                        12.,
                                        t.fg,
                                    )),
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
                                    .tooltip(line(
                                        "开启后对前后鼻音（ang/an、eng/en、ing/in、ian/iang、uan/uang）进行容错匹配；不混同平翘舌与 l/n，避免高频误词。",
                                        12.,
                                        t.fg,
                                    )),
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
                                    .tooltip(line(
                                        "轻按 Shift 键在中文与英文直通模式间快速切换。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(dropdown(s, Picker::ImePageSize).tooltip(line(
                                    "单页候选条展示的词条个数（3 至 9 个）。",
                                    12.,
                                    t.fg,
                                ))),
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
                                    .tooltip(line(
                                        "窗口切换时提取当前屏幕中的专有名词、人名与代码标识符，零延迟展示在候选栏第 2~3 位；密码框与隐私黑名单应用内自动静默。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    view()
                                        .child(dropdown(s, Picker::ImeRanking).tooltip(line(
                                            "基础排序使用水杉词库和选词习惯。水杉神经重排结合上文逐键排序。说吧 AI 在停顿时结合上文和屏幕内容重排。混合增强先用水杉，仅在有上下文的长句停顿时追加 AI 判断。",
                                            12.,
                                            t.fg,
                                        )))
                                        .child(dynamic(move || {
                                            let ready = s.preview
                                                || s.ime.phase.get() == "ready";
                                            let tier = s.ime.neural_tier.get();
                                            let nerr = s.ime.neural_error.get();
                                            let note = s.prefs.with(|p| {
                                                let dedicated =
                                                    (s.available().local(p.selection.local_polish)
                                                        == crate::engine::Model::Current)
                                                        .then(|| p.selection.local_polish.label());
                                                ranking_status_note(
                                                    &p.ime,
                                                    ready,
                                                    tier.as_deref(),
                                                    &nerr,
                                                    dedicated,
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
                                    .tooltip(line(
                                        "处于拼音组合状态时按 Ctrl + Enter，针对漏字母、错序或同音专词生成整句纠错建议；非输入拼音时不拦截软件原有快捷键。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    toggle(
                                        "AI 智能补全",
                                        move || s.prefs.with(|p| p.ime.ai_completion_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.ai_completion_enabled =
                                                    !p.ime.ai_completion_enabled
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "输入停顿时结合上下文预测后续短语补全。",
                                        12.,
                                        t.fg,
                                    )),
                                )
                                .child(
                                    toggle(
                                        "本地语法模型增强",
                                        move || s.prefs.with(|p| p.ime.grammar_model_enabled),
                                        move || {
                                            s.prefs.update(|p| {
                                                p.ime.grammar_model_enabled =
                                                    !p.ime.grammar_model_enabled
                                            })
                                        },
                                    )
                                    .tooltip(line(
                                        "使用本地轻量语法模型辅助候选长句排序。",
                                        12.,
                                        t.fg,
                                    )),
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
                                    .tooltip(line(
                                        "重新校验系统输入法注册与词库文件；系统更新或词库异常时可使用。",
                                        12.,
                                        t.fg,
                                    )),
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
                        spawn(async move {
                            if !nsh_core::element::open_url(MSIME_REPO).await {
                                s.message.set("无法打开水杉输入法项目页".into());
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
    fn ime_lifecycle_blocks_system_registration_and_pipe_while_unisolated() {
        let reason = ime_isolation_block_reason().expect("当前未隔离 DLL 必须处于隔离禁用状态");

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
        // 停止或重置运行时后，隔离状态下阶段必须保持 blocked 而不回退为 idle。
        assert_eq!(idle_phase(), "blocked");
    }
}
