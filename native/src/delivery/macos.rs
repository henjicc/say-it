//! macOS 外部窗口听写与助手文本交付：复用 `crate::macos_native`（AXUIElement / CGEvent /
//! CoreGraphics / Vision），与 Windows `delivery` 及主分支行为保持 1:1 对齐。
use super::{
    InputHitEditability, NO_SELECTION, Origin, Previous, Target, TargetInjectionCheck,
    VerifiedInputTarget, delivered_text, should_trigger_rapid_click_input,
    validate_injection_target,
};
use crate::engine::{Event, Job, Stage, Task};
use crate::macos_native::{self, MacFinalDraftEventKind};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub fn local_window() -> bool {
    macos_native::frontmost_window().is_ok_and(|w| w.process_id == std::process::id())
}

fn resolve_app_label(info: &macos_native::MacWindowInfo) -> Option<String> {
    let primary = info.app_name.trim();
    if !primary.is_empty() {
        return Some(primary.to_owned());
    }
    let fallback = info.process_name.trim();
    (!fallback.is_empty()).then(|| fallback.to_owned())
}

fn target_window_info(target: Target) -> Option<macos_native::MacWindowInfo> {
    if target.process == 0 {
        return None;
    }
    macos_native::window_info(target.window as u32, target.process)
        .ok()
        .or_else(|| {
            macos_native::frontmost_window()
                .ok()
                .filter(|info| info.process_id == target.process)
        })
}

fn target_is_sensitive_app(target: Target) -> bool {
    target_window_info(target)
        .is_some_and(|info| crate::context::is_mac_window_sensitive(&info))
}

fn same_target_window(now: Target, expected: Target) -> bool {
    now.process == expected.process
        && (expected.window == 0 || now.window == expected.window)
}

fn quartz_cursor_pos() -> Option<(i32, i32)> {
    macos_native::input_state().map(|st| (st.x.round() as i32, st.y.round() as i32))
}

fn paste_value_macos(text: &str) -> Result<String, &'static str> {
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err("文字包含控制字符，请检查后手动复制");
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn write_clipboard_text(text: &str) -> Result<(), String> {
    macos_native::wait_clipboard_restored();
    let mut child = Command::new("/usr/bin/pbcopy")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 pbcopy 失败：{e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("写入剪贴板失败：{e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("等待 pbcopy 结束失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("写入 macOS 剪贴板失败".into())
    }
}

fn probe_target_mac(target: Target) -> Result<TargetInjectionCheck, &'static str> {
    let is_sensitive = macos_native::focused_input_is_secure(target.process)
        .map_err(|_| "无法检查焦点控件是否受保护")?;
    if is_sensitive {
        return Ok(TargetInjectionCheck {
            is_sensitive: true,
            editable: Some(false),
        });
    }
    let editable = macos_native::focused_input_is_editable(target.process).unwrap_or(None);
    Ok(TargetInjectionCheck {
        is_sensitive: false,
        editable,
    })
}

pub(crate) fn probe_target_editability(target: Target) -> Option<bool> {
    let check = probe_target_mac(target).ok()?;
    if check.is_sensitive {
        return Some(false);
    }
    check.editable
}

impl Target {
    pub fn foreground() -> Option<Self> {
        let info = macos_native::frontmost_window().ok()?;
        if info.process_id == 0 {
            return None;
        }
        Some(Self {
            process: info.process_id,
            window: info.window_id as usize,
            focus: 0,
        })
    }

    pub(crate) fn app_name(self) -> Option<String> {
        target_window_info(self).and_then(|info| resolve_app_label(&info))
    }

    pub fn accepts_rapid_click_input(self, position: (i32, i32), cursor_is_ibeam: bool) -> bool {
        let verdict = match macos_native::rapid_click_input_verdict(self.process, position)
            .ok()
            .flatten()
        {
            Some(true) => InputHitEditability::Editable,
            Some(false) => InputHitEditability::NotEditable,
            None => InputHitEditability::Unknown,
        };
        should_trigger_rapid_click_input(verdict, cursor_is_ibeam)
    }

    fn ensure_foreground(self, allow_reactivate: bool) -> Result<(), &'static str> {
        if self.process == 0 {
            return Err("没有可输入的目标窗口");
        }
        let is_same = || {
            Self::foreground().is_some_and(|now| {
                now.process == self.process && (self.window == 0 || now.window == self.window)
            })
        };
        if !is_same() {
            if !allow_reactivate || macos_native::activate_application(self.process).is_err() {
                return Err("输入焦点已改变");
            }
            let deadline = Instant::now() + Duration::from_millis(240);
            while Instant::now() < deadline {
                if is_same() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            if !is_same() {
                return Err("输入焦点已改变");
            }
        }
        Ok(())
    }

    fn insert_active(self, job: &Job, text: &str, allow_reactivate: bool) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("没有可输入的文字".into());
        }
        if job.cancel.load(Ordering::Acquire) {
            return Err("已取消处理".into());
        }
        self.ensure_foreground(allow_reactivate)
            .map_err(String::from)?;
        let check = probe_target_mac(self).map_err(String::from)?;
        validate_injection_target(check).map_err(String::from)?;
        self.ensure_foreground(false).map_err(String::from)?;
        crate::indicator::hide_before_inject();
        let value = paste_value_macos(text).map_err(String::from)?;
        if job.settings.paste {
            macos_native::paste_text(&value)?;
        } else {
            macos_native::type_text(&value)?;
        }
        job.tx
            .send(Event::Delivered(None))
            .map_err(|e| e.to_string())
    }
}

fn fallback_to_clipboard(job: &Job, delivered: &str, inject_error: &str) -> Result<bool, String> {
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let reason = if !macos_native::accessibility_granted() {
        "缺少辅助功能权限，已复制请粘贴"
    } else {
        inject_error
    };
    match write_clipboard_text(delivered) {
        Ok(()) => {
            job.tx
                .send(Event::ClipboardFallback(reason.to_owned()))
                .map_err(|e| e.to_string())?;
            Ok(false)
        }
        Err(clip_err) => Err(format!("{inject_error}（写入剪贴板失败：{clip_err}）")),
    }
}

fn deliver_or_fallback(
    job: &Job,
    target: Target,
    text: &str,
    allow_reactivate: bool,
) -> Result<bool, String> {
    let delivered = delivered_text(text);
    if delivered.trim().is_empty() {
        return Err("没有识别到语音".into());
    }
    match target.insert_active(job, delivered, allow_reactivate) {
        Ok(()) => Ok(true),
        Err(err) => fallback_to_clipboard(job, delivered, &err),
    }
}

fn capture_verified_for_target(target: Target) -> Option<VerifiedInputTarget> {
    let now = Target::foreground()?;
    if !same_target_window(now, target) {
        return None;
    }
    let check = probe_target_mac(target).ok()?;
    validate_injection_target(check).ok()?;
    if target_is_sensitive_app(target) {
        return None;
    }
    let app_name = target.app_name()?;
    if crate::context::sensitive(&app_name) {
        return None;
    }
    Some(VerifiedInputTarget {
        target,
        field_runtime_id: Vec::new(),
        app_name,
        selection_digest: None,
        caret_offset: None,
    })
}

pub fn capture_verified_input_target() -> Option<VerifiedInputTarget> {
    let target = Target::foreground()?;
    capture_verified_for_target(target)
}

pub fn reactivate_and_insert_verified(
    expected: VerifiedInputTarget,
    text: String,
    still_valid: impl Fn() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("没有可插入的回答".into());
    }
    let value = paste_value_macos(delivered_text(&text)).map_err(String::from)?;
    still_valid()?;
    if crate::context::sensitive(&expected.app_name) {
        return Err("原输入窗口身份属于受保护应用，已取消自动插入，请手动复制".into());
    }
    macos_native::activate_application(expected.target.process)
        .map_err(|_| "无法切回原输入窗口，回答已保留，请手动复制".to_owned())?;
    let deadline = Instant::now() + Duration::from_millis(240);
    while Instant::now() < deadline {
        still_valid()?;
        if Target::foreground().is_some_and(|now| same_target_window(now, expected.target)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    still_valid()?;
    let Some(live) = Target::foreground() else {
        return Err("输入焦点已改变，已取消自动插入，回答已保留，可手动复制".into());
    };
    if !same_target_window(live, expected.target) {
        return Err("输入焦点已改变，已取消自动插入，回答已保留，可手动复制".into());
    }
    let live_app = live.app_name().unwrap_or_default();
    if target_is_sensitive_app(live)
        || crate::context::sensitive(&live_app)
        || (!live_app.is_empty() && !live_app.eq_ignore_ascii_case(&expected.app_name))
    {
        return Err("原输入窗口身份已变化或属于受保护应用，已取消自动插入，请手动复制".into());
    }
    let check = probe_target_mac(expected.target).map_err(String::from)?;
    if check.is_sensitive || check.editable == Some(false) {
        return Err("当前输入控件不可写、为密码框或已失焦，已取消自动插入，请手动复制".into());
    }
    macos_native::paste_text(&value)
}

pub fn submit_enter(target: Target) -> Result<(), String> {
    // 非激活悬浮球点击发回车时，若前台短暂落在本应用则激活原目标后直接回车，跳过重复 AX 探测（对齐 floating_orb.rs:2864-2880）。
    let transiently_own = macos_native::frontmost_window()
        .is_ok_and(|w| w.process_id == std::process::id());
    target.ensure_foreground(true).map_err(String::from)?;
    if !transiently_own {
        let check = probe_target_mac(target).map_err(String::from)?;
        validate_injection_target(check).map_err(String::from)?;
    }
    macos_native::press_return(target.process)
}

pub(crate) fn reinject_text(
    text: &str,
    paste_mode: bool,
    expected_app: &str,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("这条记录没有可重试注入的结果".into());
    }
    std::thread::sleep(Duration::from_millis(180));
    let info = macos_native::frontmost_window().map_err(|_| "没有可输入的目标窗口".to_owned())?;
    if info.process_id == 0 || info.process_id == std::process::id() {
        return Err("请先聚焦到目标输入框再重试输入".into());
    }
    let app_name = resolve_app_label(&info).unwrap_or_default();
    if crate::context::is_mac_window_sensitive(&info) || crate::context::sensitive(&app_name) {
        return Err("目标窗口属于受保护应用，请手动复制粘贴".into());
    }
    if !expected_app.trim().is_empty()
        && !super::app_name_matches(&info.app_name, expected_app)
        && !super::app_name_matches(&info.process_name, expected_app)
    {
        return Err("当前激活窗口与记录来源应用不一致，已取消重新输入".into());
    }
    let target = Target {
        process: info.process_id,
        window: info.window_id as usize,
        focus: 0,
    };
    let check = probe_target_mac(target).map_err(String::from)?;
    validate_injection_target(check).map_err(String::from)?;
    let value = paste_value_macos(text).map_err(String::from)?;
    if paste_mode {
        macos_native::paste_text(&value)
    } else {
        macos_native::type_text(&value)
    }
}

pub(crate) fn inject_raw_fallback(
    target: Option<Target>,
    text: &str,
    paste_mode: bool,
) -> Result<bool, String> {
    let delivered = delivered_text(text);
    if delivered.trim().is_empty() {
        return Err("没有可用的识别原文".into());
    }
    let can_inject = target.is_some_and(|t| {
        !t.is_own_process()
            && Target::foreground().is_some_and(|now| same_target_window(now, t))
            && probe_target_mac(t)
                .ok()
                .is_some_and(|chk| validate_injection_target(chk).is_ok())
    });
    if can_inject && let Ok(value) = paste_value_macos(delivered) {
        let ok = if paste_mode {
            macos_native::paste_text(&value).is_ok()
        } else {
            macos_native::type_text(&value).is_ok()
        };
        if ok {
            return Ok(true);
        }
    }
    write_clipboard_text(delivered)?;
    Ok(false)
}

fn slice_utf16_around_caret(
    text: &str,
    caret_utf16: usize,
    injected: &str,
) -> Option<(String, String)> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let inj_units: Vec<u16> = injected.encode_utf16().collect();
    let caret = caret_utf16.min(units.len());
    if caret >= inj_units.len() {
        let start = caret - inj_units.len();
        if units.get(start..caret) == Some(&inj_units[..]) {
            let p = String::from_utf16(&units[..start]).ok()?;
            let sfx = String::from_utf16(&units[caret..]).ok()?;
            return Some((p, sfx));
        }
    }
    let mut matches = text.match_indices(injected);
    if let (Some((idx, _)), None) = (matches.next(), matches.next()) {
        return Some((text[..idx].to_owned(), text[idx + injected.len()..].to_owned()));
    }
    None
}

pub(crate) fn spawn_draft_observer(
    epoch: std::sync::Arc<std::sync::atomic::AtomicU64>,
    expected_epoch: u64,
    record_id: uuid::Uuid,
    target: Target,
    _field_runtime_id: Vec<i32>,
    prefix: String,
    suffix: String,
    injected: String,
    tx: tokio::sync::mpsc::UnboundedSender<Event>,
) {
    super::register_draft_observer(epoch.clone(), record_id);
    let _ = std::thread::Builder::new()
        .name("sayit-draft-observe".into())
        .spawn(move || {
            let Ok((observer, initial, mut rx)) =
                macos_native::start_final_draft_observer(target.process, 6000)
            else {
                return;
            };
            if initial.truncated {
                return;
            }
            // 以注入后的真实快照按 UTF-16 偏移定位注入片段前后缀；定位不到时宁可放弃，绝不整框误归因。
            let Some((baseline, eff_prefix, eff_suffix)) = (if !initial.value.is_empty() {
                slice_utf16_around_caret(&initial.value, initial.selection_location, &injected)
                    .map(|(p, sfx)| (initial.value.clone(), p, sfx))
            } else {
                Some((format!("{prefix}{injected}{suffix}"), prefix, suffix))
            }) else {
                return;
            };
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut last_nonempty = baseline.clone();
            let mut candidate: Option<(Instant, Duration, String)> = None;
            let mut confirmed: Option<String> = None;

            while Instant::now() < deadline && epoch.load(Ordering::Acquire) == expected_epoch {
                match rx.try_recv() {
                    Ok(ev) => match ev.kind {
                        MacFinalDraftEventKind::ValueChanged => match ev.value {
                            Some(val) if val.trim().is_empty() => {
                                if let Some((at, win, cand)) = candidate.as_ref()
                                    && at.elapsed() <= *win
                                {
                                    confirmed = Some(cand.clone());
                                }
                                break;
                            }
                            Some(val) => {
                                last_nonempty = val;
                                if let Some((at, win, cand)) = candidate.as_mut()
                                    && at.elapsed() <= *win
                                {
                                    *cand = last_nonempty.clone();
                                }
                            }
                            None => {
                                if let Some((at, win, cand)) = candidate.as_ref()
                                    && at.elapsed() <= *win
                                {
                                    confirmed = Some(cand.clone());
                                }
                                break;
                            }
                        },
                        MacFinalDraftEventKind::ReturnPressed => {
                            if let Some(val) = ev.value.filter(|v| !v.trim().is_empty()) {
                                last_nonempty = val;
                            } else if let Ok(snap) = observer.snapshot()
                                && !snap.truncated
                                && !snap.value.trim().is_empty()
                            {
                                last_nonempty = snap.value;
                            }
                            candidate = Some((
                                Instant::now(),
                                Duration::from_secs(2),
                                last_nonempty.clone(),
                            ));
                        }
                        MacFinalDraftEventKind::Clicked => {
                            if let Some(val) = ev.value.filter(|v| !v.trim().is_empty()) {
                                last_nonempty = val;
                            } else if let Ok(snap) = observer.snapshot()
                                && !snap.truncated
                                && !snap.value.trim().is_empty()
                            {
                                last_nonempty = snap.value;
                            }
                            candidate = Some((
                                Instant::now(),
                                Duration::from_secs(3),
                                last_nonempty.clone(),
                            ));
                        }
                        MacFinalDraftEventKind::FocusChanged => {
                            if let Some((at, win, cand)) = candidate.as_ref()
                                && at.elapsed() <= *win
                            {
                                confirmed = Some(cand.clone());
                            }
                            break;
                        }
                    },
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                        if !Target::foreground().is_some_and(|now| same_target_window(now, target)) {
                            if let Some((at, win, cand)) = candidate.as_ref()
                                && at.elapsed() <= *win
                            {
                                confirmed = Some(cand.clone());
                            }
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
            drop(observer);
            if epoch.load(Ordering::Acquire) != expected_epoch {
                return;
            }
            let Some(full) = confirmed else {
                return;
            };
            if full == baseline {
                return;
            }
            let Some(trimmed) = full.strip_prefix(eff_prefix.as_str()) else {
                return;
            };
            let Some(inner) = trimmed.strip_suffix(eff_suffix.as_str()) else {
                return;
            };
            let segment = inner.trim();
            if !segment.is_empty() && segment != injected.trim() {
                let _ = tx.send(Event::ObservedDraftEdit {
                    record_id,
                    final_text: segment.to_owned(),
                });
            }
        });
}

struct WindowRead {
    result: std::sync::mpsc::Receiver<Result<crate::context::WindowOcrStage, &'static str>>,
    ready_cache: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    plugin_ocr: Option<crate::engine::cloud::PluginOcrSpec>,
    deadline: Instant,
    _active: std::sync::Arc<()>,
}

impl WindowRead {
    fn try_ready(&self) -> Option<String> {
        self.ready_cache.lock().ok().and_then(|g| g.clone())
    }

    fn start(job: &Job, target: Target, app_name: String) -> Result<Self, String> {
        static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let (tx, result) = std::sync::mpsc::channel();
        let ready_cache = std::sync::Arc::new(std::sync::Mutex::new(None));
        let cache_tx = ready_cache.clone();
        let deadline = Instant::now() + Duration::from_secs(5);
        let active = std::sync::Arc::new(());
        let session = std::sync::Arc::downgrade(&active);
        let plugin_ocr = job
            .settings
            .selected_plugin_ocr(job.credentials.as_deref())?;
        let defer_plugin = plugin_ocr.is_some();
        let cancel = job.cancel.clone();
        std::thread::Builder::new()
            .name("sayit-window-text".into())
            .spawn(move || {
                let pending = || {
                    session.strong_count() != 0
                        && !cancel.load(Ordering::Acquire)
                        && Instant::now() < deadline
                };
                let valid = || {
                    pending()
                        && Target::foreground().is_some_and(|now| same_target_window(now, target))
                        && !macos_native::focused_input_is_secure(target.process).unwrap_or(true)
                };
                let read = match BUSY.try_lock() {
                    Ok(_guard) => crate::context::capture_or_recognize_window(
                        target.window as isize,
                        &app_name,
                        defer_plugin,
                        valid,
                    ),
                    Err(_) => Err("文字识别仍忙，已跳过本次看屏识词"),
                };
                if pending() {
                    if let Ok(crate::context::WindowOcrStage::Ready(Some(ref text))) = read
                        && let Ok(mut guard) = cache_tx.lock()
                    {
                        *guard = Some(text.clone());
                    }
                    let _ = tx.send(read);
                }
            })
            .map_err(|_| "无法启动看屏识词".to_owned())?;
        Ok(Self {
            result,
            ready_cache,
            plugin_ocr,
            deadline,
            _active: active,
        })
    }

    fn collect(&self, job: &Job) -> Result<Option<String>, String> {
        while !job.cancel.load(Ordering::Acquire) && !job.stop.skip.load(Ordering::Acquire) {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            match self
                .result
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
                Ok(Ok(crate::context::WindowOcrStage::Ready(text))) => return Ok(text),
                Ok(Ok(crate::context::WindowOcrStage::DeferredPlugin(image))) => {
                    if job.stop.skip.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let Some(spec) = self.plugin_ocr.as_ref() else {
                        return Ok(None);
                    };
                    return crate::context::finalize_plugin_window_ocr(
                        spec,
                        &image,
                        &job.cancel,
                        |notice| {
                            let _ = job.tx.send(Event::Notice(notice));
                        },
                    )
                    .map_err(String::from);
                }
                Ok(Err(err)) => return Err(err.into()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !remaining.is_zero() => continue,
                Err(_) => return Err("窗口文字识别未及时完成，已跳过看屏识词".into()),
            }
        }
        Ok(None)
    }
}

pub fn assistant(
    mut job: Job,
    target: Target,
    tab: usize,
    previous: Option<Previous>,
    track: bool,
) -> Result<Event, String> {
    let task = Task::assistant(tab).ok_or("未知助手操作")?;
    if !Target::foreground().is_some_and(|now| same_target_window(now, target)) {
        return Err("输入焦点已改变".into());
    }
    let cancelled = || job.cancel.load(Ordering::Acquire);
    let read_selection = |target: Target, is_sensitive: bool| -> String {
        if is_sensitive || target_is_sensitive_app(target) {
            return String::new();
        }
        if let Ok(ax) = macos_native::accessibility_context(target.process, 12_000, false) {
            if ax.secure {
                return String::new();
            }
            if let Some(sel) = ax.selected_text
                && !sel.trim().is_empty()
            {
                return sel;
            }
        }
        macos_native::copy_selection_text(target.process)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_default()
    };

    if task == Task::Ask {
        let is_sensitive = probe_target_mac(target).map_or(true, |c| c.is_sensitive);
        let selected_text = read_selection(target, is_sensitive);
        let spoken = job.run()?;
        if spoken.trim().is_empty() {
            return Err("没有识别到语音".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        let (question, _) = Task::Ask.input(selected_text, spoken);
        let screen = crate::context::screen_target_from_hwnd(
            target.window as isize,
            quartz_cursor_pos(),
        );
        let insert = capture_verified_for_target(target);
        let _ = job.tx.send(Event::AskTargets { screen, insert });
        return Ok(Event::Assistant(crate::engine::intent::AssistantOutput::Ask(
            question,
        )));
    }

    if task == Task::Translate {
        let check = probe_target_mac(target).map_err(String::from)?;
        validate_injection_target(check).map_err(String::from)?;
        let spoken = job.run()?;
        if spoken.trim().is_empty() {
            return Err("没有识别到语音".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        let (text, command) = Task::Translate.input(String::new(), spoken);
        job.command = command;
        let result = job.transform(Task::Translate, &text)?;
        if result.trim().is_empty() {
            return Err("模型没有返回文字".into());
        }
        job.tx
            .send(Event::Processing(Stage::Output))
            .map_err(|e| e.to_string())?;
        let _ = deliver_or_fallback(&job, target, &result, false)?;
        return Ok(Event::Complete(Ok(result)));
    }

    // Task::Edit
    let probe = probe_target_mac(target);
    if probe.is_ok_and(|c| c.is_sensitive) || target_is_sensitive_app(target) {
        return Err("当前输入框为受保护区域，已取消选区编辑".into());
    }
    let is_sensitive = probe.is_err();
    let check_editable = probe.is_ok_and(|c| !c.is_sensitive && c.editable == Some(true));
    let mut selected = read_selection(target, is_sensitive);
    if selected.trim().is_empty() {
        // 无选区时自动尝试回选本窗口上一次输入的文字（对齐主分支 assistant.rs::select_last_delivery）。
        if let Some(prev) = previous.filter(|p| same_target_window(p.target, target))
            && check_editable
        {
            let expected = prev.text.replace("\r\n", "\n").replace('\r', "\n");
            let steps = expected.chars().count();
            if steps > 0 && steps <= 1000 && macos_native::move_caret(steps, true).is_ok() {
                std::thread::sleep(Duration::from_millis(60 + steps as u64 / 4));
                let readback = read_selection(target, is_sensitive)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                if readback == expected {
                    selected = readback;
                } else {
                    if !readback.is_empty() {
                        let _ = macos_native::move_caret(0, false);
                    }
                    return Err("上次输入后光标已移动，请先选中需要修改的文本".into());
                }
            }
        }
        if selected.trim().is_empty() {
            return Err(NO_SELECTION.into());
        }
    }
    let spoken = job.run()?;
    if spoken.trim().is_empty() {
        return Err("没有识别到语音".into());
    }
    if cancelled() {
        return Err("已取消处理".into());
    }
    let (text, command) = Task::Edit.input(selected, spoken);
    job.command = command;
    let result = job.transform(Task::Edit, &text)?;
    let delivered = delivered_text(&result);
    if delivered.trim().is_empty() {
        return Err("模型没有返回文字".into());
    }
    if check_editable && Target::foreground().is_some_and(|now| same_target_window(now, target)) {
        job.tx
            .send(Event::Processing(Stage::Output))
            .map_err(|e| e.to_string())?;
        if deliver_or_fallback(&job, target, delivered, false)? {
            if track {
                let _ = job.tx.send(Event::Delivered(Previous::macos(target, delivered)));
            }
            return Ok(Event::Complete(Ok(result)));
        }
    }
    Ok(Event::Assistant(
        crate::engine::intent::AssistantOutput::Definition(result),
    ))
}

pub fn run(
    mut job: Job,
    target: Target,
    origin: Origin,
    auto_enter: bool,
    track: bool,
    profile_id: Option<String>,
    trace: Option<crate::engine::trace::Trace>,
) -> Result<Event, String> {
    let no_target_window = target.process == 0;
    let own_window = !no_target_window && target.is_own_process();
    let same_target = !no_target_window
        && Target::foreground().is_some_and(|now| same_target_window(now, target));
    let initial_check = same_target.then(|| probe_target_mac(target).ok()).flatten();
    let target_is_sensitive = initial_check.is_some_and(|c| c.is_sensitive)
        || (!own_window && target_is_sensitive_app(target));
    if target_is_sensitive {
        job.settings.history = false;
        job.settings.save_history = false;
        let _ = job.tx.send(Event::SensitiveSession);
    }
    let win_info = (!own_window).then(|| target_window_info(target)).flatten();
    let app = win_info
        .as_ref()
        .and_then(resolve_app_label)
        .or_else(|| (!own_window).then(|| target.app_name()).flatten());
    let mut app_candidates: Vec<&str> = Vec::new();
    if let Some(info) = win_info.as_ref() {
        if !info.app_name.trim().is_empty() {
            app_candidates.push(info.app_name.trim());
        }
        if !info.process_name.trim().is_empty() {
            app_candidates.push(info.process_name.trim());
        }
        if let Some(bid) = info.bundle_id.as_deref()
            && !bid.trim().is_empty()
        {
            app_candidates.push(bid.trim());
        }
    } else if let Some(a) = app.as_deref() {
        app_candidates.push(a);
    }
    let matched_profile = job
        .settings
        .select_dictation_profile_any(profile_id.as_deref(), &app_candidates)
        .cloned();
    if let Some(profile) = &matched_profile {
        job.settings.apply_dictation_profile(profile);
    }
    job.settings
        .check_source(job.page, &job.source)
        .map_err(String::from)?;
    job.settings.auto_intent &= !matches!(origin, Origin::Orb | Origin::Shake | Origin::Rapid)
        && job.settings.intent_scope.active();
    if let Some(name) = &app {
        if job.settings.polish {
            job.settings.apply_scene(name);
        }
        let force_intent = matched_profile.as_ref().and_then(|p| p.auto_intent) == Some(true);
        if (!force_intent
            && (job.settings.intent_scope.ignores(name) || job.settings.context_blocked(name)))
            || crate::context::sensitive(name)
        {
            job.settings.auto_intent = false;
        }
    } else {
        job.settings.auto_intent = false;
    }
    let job = &job;
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let initial_ax = (!own_window && !no_target_window && !target_is_sensitive)
        .then(|| macos_native::accessibility_context(target.process, 6000, false).ok())
        .flatten()
        .filter(|ax| !ax.secure);
    let selected_text = initial_ax
        .as_ref()
        .and_then(|ax| ax.selected_text.as_deref())
        .filter(|s| job.settings.auto_intent && !s.trim().is_empty())
        .map(str::to_owned);
    let valid_window = || {
        Target::foreground().is_some_and(|now| same_target_window(now, target))
            && !job.cancel.load(Ordering::Acquire)
    };
    let pending = std::cell::OnceCell::new();
    struct StopFlagGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for StopFlagGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let dynamic_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _dynamic_stop_guard = StopFlagGuard(dynamic_stop.clone());
    let dynamic_entries: std::sync::Arc<std::sync::Mutex<Vec<(u64, &'static str, String, String)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ref_entries: std::sync::Arc<std::sync::Mutex<Vec<crate::context::dynamic::DynamicEntry>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let spoken_timeline: std::sync::Arc<std::sync::Mutex<Vec<(u64, usize)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ref_request_ms = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let dynamic_started = std::cell::Cell::new(false);
    let session_t0 = Instant::now();
    let permits_dynamic = !own_window
        && !no_target_window
        && !target_is_sensitive
        && app
            .as_deref()
            .is_some_and(|name| job.settings.permits_window_ocr(name));
    let prepare = || {
        if !permits_dynamic {
            return;
        }
        let Some(name) = app.as_deref() else { return };
        if !dynamic_started.replace(true) {
            let stop_flag = dynamic_stop.clone();
            let cancel_flag = job.cancel.clone();
            let log = dynamic_entries.clone();
            let ref_log = ref_entries.clone();
            let ref_req = ref_request_ms.clone();
            let base_target = target;
            let t0 = session_t0;
            let filter_prefs = job.settings.clone();
            let _ = std::thread::Builder::new()
                .name("sayit-dynamic-ctx".into())
                .spawn(move || {
                    use crate::context::dynamic::{
                        DynamicEntry, DynamicKind, PointerGesture, PointerTracker,
                    };
                    let mut tracker = PointerTracker::new(quartz_cursor_pos().unwrap_or((0, 0)));
                    let mut last_win = base_target.window;
                    let mut last_pointer = String::new();
                    let mut last_sel = String::new();
                    let mut tick_count: u32 = 0;
                    while !stop_flag.load(Ordering::Acquire)
                        && !cancel_flag.load(Ordering::Acquire)
                    {
                        std::thread::sleep(Duration::from_millis(33));
                        if stop_flag.load(Ordering::Acquire) || cancel_flag.load(Ordering::Acquire)
                        {
                            break;
                        }
                        let at_ms = t0.elapsed().as_millis() as u64;
                        tick_count = tick_count.wrapping_add(1);
                        let input = macos_native::input_state();
                        let gesture = input.and_then(|st| {
                            tracker.push(at_ms, st.x.round() as i32, st.y.round() as i32)
                        });
                        let pending_ref = ref_req.swap(0, Ordering::AcqRel);
                        let poll_slow = tick_count % 6 == 0;
                        if gesture.is_none() && pending_ref == 0 && !poll_slow {
                            continue;
                        }
                        let Some(fg) = Target::foreground() else {
                            continue;
                        };
                        if fg.is_own_process() || fg.process == 0 {
                            continue;
                        }
                        let Some(app_name) = fg.app_name() else {
                            continue;
                        };
                        if target_is_sensitive_app(fg) || filter_prefs.context_blocked(&app_name) {
                            continue;
                        }
                        let mut pointer_captured = false;
                        if let Some((_, kind)) = gesture
                            && let Some(st) = input
                            && let Ok(el) = macos_native::pointer_element(st.x, st.y, fg.process)
                            && !el.secure
                        {
                            let intentional = kind == PointerGesture::Circle;
                            let pointed = el
                                .line
                                .or(el.text)
                                .unwrap_or_default()
                                .trim()
                                .chars()
                                .take(200)
                                .collect::<String>();
                            if !pointed.is_empty() {
                                pointer_captured = true;
                                if let Ok(mut rl) = ref_log.lock()
                                    && rl.len() < 16
                                {
                                    rl.push(DynamicEntry {
                                        at_ms,
                                        kind: DynamicKind::Pointer {
                                            text: pointed.clone(),
                                            exact: true,
                                            intentional,
                                        },
                                    });
                                }
                                if intentional || pointed != last_pointer {
                                    last_pointer = pointed.clone();
                                    let label = if intentional {
                                        format!("绕圈指向：{pointed}")
                                    } else {
                                        format!("鼠标指向：{pointed}")
                                    };
                                    if let Ok(mut guard) = log.lock()
                                        && guard.len() < 16
                                    {
                                        guard.push((at_ms, "pointer", label, pointed));
                                    }
                                }
                            }
                        }
                        if pending_ref > 0 && !pointer_captured
                            && let Some(st) = input
                            && let Ok(el) = macos_native::pointer_element(st.x, st.y, fg.process)
                            && !el.secure
                        {
                            let pointed = el
                                .line
                                .or(el.text)
                                .unwrap_or_default()
                                .trim()
                                .chars()
                                .take(200)
                                .collect::<String>();
                            if !pointed.is_empty() {
                                let ref_at = pending_ref.saturating_sub(1);
                                if let Ok(mut guard) = log.lock()
                                    && guard.len() < 16
                                    && !guard.iter().any(|(_, _, _, raw)| raw == &pointed)
                                {
                                    guard.push((
                                        ref_at,
                                        "pointer",
                                        format!("提及指代时鼠标指向：{pointed}"),
                                        pointed.clone(),
                                    ));
                                }
                                last_pointer = pointed;
                            }
                        }
                        if !poll_slow {
                            continue;
                        }
                        if fg.window != last_win {
                            last_win = fg.window;
                            let entry = format!("切换到窗口：{app_name}");
                            if let Ok(mut guard) = log.lock()
                                && guard.len() < 16
                            {
                                guard.push((at_ms, "window", entry, app_name.clone()));
                            }
                        }
                        if let Ok(ax) = macos_native::accessibility_context(fg.process, 600, false)
                            && !ax.secure
                            && let Some(sel) = ax.selected_text
                        {
                            let s = sel.trim().chars().take(200).collect::<String>();
                            if !s.is_empty() && s != last_sel {
                                last_sel = s.clone();
                                if let Ok(mut rl) = ref_log.lock()
                                    && rl.len() < 16
                                {
                                    rl.push(DynamicEntry {
                                        at_ms,
                                        kind: DynamicKind::Selection { text: s.clone() },
                                    });
                                }
                                if let Ok(mut guard) = log.lock()
                                    && guard.len() < 16
                                {
                                    guard.push((
                                        at_ms,
                                        "selection",
                                        format!("选中文字：{s}"),
                                        s,
                                    ));
                                }
                            }
                        }
                    }
                });
        }
        if valid_window() && target.window != 0 {
            pending.get_or_init(|| WindowRead::start(job, target, name.to_owned()));
        }
    };
    let try_ready_screen = || -> Option<String> {
        let raw = pending
            .get()
            .and_then(|r| r.as_ref().ok())
            .and_then(WindowRead::try_ready)?;
        let redacted = crate::context::window_text(
            &job.settings,
            app.as_deref().unwrap_or_default(),
            |_| Some(raw.clone()),
        );
        (!redacted.trim().is_empty()).then_some(redacted)
    };
    let note_transcript = |at_ms: u64, text: &str| {
        if permits_dynamic && !text.trim().is_empty() {
            if let Ok(mut tl) = spoken_timeline.lock()
                && tl.len() < 256
            {
                tl.push((at_ms, text.chars().count()));
            }
            if text.contains("这个")
                || text.contains("这里")
                || text.contains("这段")
                || text.contains("上面")
            {
                ref_request_ms.store(at_ms.saturating_add(1), Ordering::Release);
            }
        }
    };
    let context = |normal: bool| {
        dynamic_stop.store(true, Ordering::Release);
        let mut screen = if !own_window
            && !no_target_window
            && (normal || (selected_text.is_some() && job.settings.dictation_service().is_some()))
        {
            crate::context::window_text(
                &job.settings,
                app.as_deref().unwrap_or_default(),
                |budget| {
                    if !valid_window() {
                        return None;
                    }
                    if let Some(read) = pending.get() {
                        match read
                            .as_ref()
                            .map_err(Clone::clone)
                            .and_then(|task| task.collect(job))
                        {
                            Ok(Some(text)) => return valid_window().then_some(text),
                            Ok(None) => {}
                            Err(e) => {
                                let _ = job.tx.send(Event::Notice(e));
                            }
                        }
                    }
                    let ax =
                        macos_native::accessibility_context(target.process, budget, true).ok()?;
                    if ax.secure {
                        return None;
                    }
                    let joined = ax.visible_text.join("\n");
                    let fallback = if !joined.trim().is_empty() {
                        joined
                    } else {
                        ax.caret_context.or(ax.focused_text).unwrap_or_default()
                    };
                    (!fallback.trim().is_empty() && valid_window()).then_some(fallback)
                },
            )
        } else {
            String::new()
        };
        if !own_window
            && !no_target_window
            && normal
            && let Ok(entries) = dynamic_entries.lock()
            && !entries.is_empty()
        {
            let mut dyn_buf = String::from(
                "说话时的操作（秒数从开始说话算起；说“这个”“这里”时多半指同一时刻选中或鼠标指着的内容）：\n",
            );
            let mut total_chars = 0usize;
            for (at_ms, _, text, raw) in entries.iter() {
                if !raw.is_empty() && screen.contains(raw.as_str()) {
                    continue;
                }
                let line = format!("[{:.1}秒] {}\n", *at_ms as f64 / 1000.0, text);
                let len = line.chars().count();
                if total_chars + len > 1500 {
                    break;
                }
                dyn_buf.push_str(&line);
                total_chars += len;
            }
            if total_chars > 0 {
                let redacted = crate::context::window_text(
                    &job.settings,
                    app.as_deref().unwrap_or_default(),
                    |_| Some(dyn_buf.clone()),
                );
                if !redacted.trim().is_empty() {
                    if !screen.is_empty() {
                        screen.push_str("\n\n");
                    }
                    screen.push_str(redacted.trim());
                }
            }
        }
        let mut editable = initial_check
            .map(|chk| !chk.is_sensitive && chk.editable != Some(false))
            .unwrap_or(true);
        if !editable && selected_text.is_none() && valid_window() {
            if let Ok(recheck) = probe_target_mac(target)
                && !recheck.is_sensitive
                && recheck.editable != Some(false)
            {
                editable = true;
            }
        }
        Ok(crate::engine::intent::Focus {
            screen,
            selection: selected_text.clone().unwrap_or_default(),
            editable,
        })
    };
    let mut trace_record = trace
        .as_ref()
        .filter(|t| t.audio)
        .map(|_| crate::engine::trace::Recording::default());
    let mut raw_spoken = String::new();
    let output = match job.external(
        trace_record.as_mut(),
        Some(&mut raw_spoken),
        crate::engine::DictationContext {
            prepare: &prepare,
            collect: &context,
            try_ready_screen: Some(&try_ready_screen),
            note_transcript: Some(&note_transcript),
        },
    ) {
        Ok(out) => out,
        Err(err) => {
            dynamic_stop.store(true, Ordering::Release);
            drop(pending);
            if let Some(trace) = trace {
                let _ = job.finish_dictation_trace(
                    trace,
                    trace_record,
                    raw_spoken,
                    false,
                    app.as_deref(),
                    target_is_sensitive,
                    Err(err.clone()),
                );
            }
            return Err(err);
        }
    };
    dynamic_stop.store(true, Ordering::Release);
    drop(pending);
    let annotate_if_needed = |candidate: String, force_ask: bool| -> String {
        let allow_scene = force_ask
            || matches!(job.settings.dictation_scene, Some("ai_chat" | "terminal"));
        if !allow_scene || raw_spoken.trim().is_empty() {
            return candidate;
        }
        let entries = ref_entries
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let spoken = spoken_timeline
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if entries.is_empty() || spoken.is_empty() {
            return candidate;
        }
        crate::context::references::annotate_references(&raw_spoken, &candidate, &entries, &spoken)
    };
    let (text, snippet_matched) = match output {
        crate::engine::intent::Output::Text(text) => (annotate_if_needed(text, false), false),
        crate::engine::intent::Output::Snippet(text) => (text, true),
        crate::engine::intent::Output::IdleStopped(text) => {
            return Ok(Event::IdleStopped { text });
        }
        crate::engine::intent::Output::Assistant(mut result) => {
            if job.cancel.load(Ordering::Acquire) || !valid_window() {
                return Err("输入焦点或选区已改变，已取消助手操作".into());
            }
            if let crate::engine::intent::AssistantOutput::Ask(ref mut q) = result {
                *q = annotate_if_needed(std::mem::take(q), true);
            }
            if matches!(
                result,
                crate::engine::intent::AssistantOutput::Review { tab: 2, .. }
                    | crate::engine::intent::AssistantOutput::Ask(_)
            ) {
                let screen = crate::context::screen_target_from_hwnd(
                    target.window as isize,
                    quartz_cursor_pos(),
                );
                let insert = capture_verified_for_target(target);
                let _ = job.tx.send(Event::AskTargets { screen, insert });
            }
            return Ok(Event::Assistant(result));
        }
    };
    if let Some(trace) = trace {
        let _ = job.finish_dictation_trace(
            trace,
            trace_record,
            raw_spoken,
            snippet_matched,
            app.as_deref(),
            target_is_sensitive,
            Ok(text.clone()),
        );
    }
    job.tx
        .send(Event::Processing(Stage::Output))
        .map_err(|e| e.to_string())?;
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let delivered = delivered_text(&text);
    let observe_snapshot = (!own_window
        && !snippet_matched
        && !auto_enter
        && !target_is_sensitive
        && job.settings.history
        && job.settings.history_prefs.observe_edits
        && !app
            .as_deref()
            .is_some_and(|a| job.settings.history_prefs.is_app_excluded(a)))
    .then(|| {
        let ax = initial_ax.as_ref()?;
        let before = ax.focused_text.clone().unwrap_or_default();
        let sel = ax.selected_text.as_deref().unwrap_or("");
        let (prefix, suffix) = if sel.is_empty() {
            if before.is_empty() {
                (String::new(), String::new())
            } else {
                (before, String::new())
            }
        } else if let Some((p, sfx)) = before.split_once(sel) {
            (p.to_owned(), sfx.to_owned())
        } else {
            (String::new(), String::new())
        };
        Some((Vec::<i32>::new(), prefix, suffix))
    })
    .flatten();
    let allow_reactivate = matches!(origin, Origin::Orb | Origin::Shake | Origin::Rapid);
    let injected = if no_target_window {
        if delivered.trim().is_empty() {
            return Err("没有识别到语音".into());
        }
        fallback_to_clipboard(job, delivered, "当前没有可输入的目标窗口")?
    } else {
        deliver_or_fallback(job, target, &text, allow_reactivate)?
    };
    if injected {
        if auto_enter && !delivered.trim().is_empty() {
            std::thread::sleep(Duration::from_millis(100));
            let submit = !target_is_sensitive && valid_window();
            if !submit || macos_native::press_return(target.process).is_err() {
                job.tx
                    .send(Event::Notice("未自动回车，请检查输入框后手动发送。".into()))
                    .map_err(|e| e.to_string())?;
            }
        } else {
            if track && !delivered.trim().is_empty() {
                let _ = job.tx.send(Event::Delivered(Previous::macos(target, delivered)));
            }
            if let Some((field_runtime_id, prefix, suffix)) = observe_snapshot
                && !delivered.trim().is_empty()
            {
                let _ = job.tx.send(Event::ObserveDraft {
                    target,
                    field_runtime_id,
                    prefix,
                    suffix,
                    injected: delivered.to_owned(),
                });
            }
        }
    }
    Ok(Event::Complete(Ok(text)))
}
