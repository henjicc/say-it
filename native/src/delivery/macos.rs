//! macOS 外部窗口听写与助手文本交付：复用 `crate::macos_native`（AXUIElement / CGEvent /
//! CoreGraphics / Vision），与 Windows `delivery` 及主分支行为保持 1:1 对齐。
use super::{
    InputHitEditability, LiveTargetProbe, NO_SELECTION, Origin, Previous, Target,
    TargetInjectionCheck, VerifiedInputTarget, delivered_text, sha256_text,
    should_trigger_rapid_click_input, validate_injection_target, verify_live_target,
};
use crate::engine::{Event, Job, Stage, Task};
use crate::macos_native::{self, MacFinalDraftEventKind};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub fn local_window() -> bool {
    crate::delivery::own_window_foreground()
        || (macos_native::frontmost_window().is_err()
            && macos_native::input_state()
                .is_some_and(|st| macos_native::point_over_own_window(st.x, st.y)))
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
        if let Ok(info) = macos_native::frontmost_window() {
            if info.process_id == 0 {
                return None;
            }
            return Some(Self {
                process: info.process_id,
                window: info.window_id as usize,
                focus: 0,
            });
        }
        if local_window() {
            return Some(Self {
                process: std::process::id(),
                window: 0,
                focus: 0,
            });
        }
        None
    }

    pub(crate) fn app_name(self) -> Option<String> {
        target_window_info(self).and_then(|info| resolve_app_label(&info))
    }

    pub(crate) fn app_candidates(self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(info) = target_window_info(self) {
            for cand in [info.app_name, info.process_name]
                .into_iter()
                .chain(info.bundle_id)
            {
                let trimmed = cand.trim();
                if !trimmed.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(trimmed)) {
                    out.push(trimmed.to_owned());
                }
            }
        }
        out
    }

    pub(crate) fn is_alive(self) -> bool {
        self.process != 0 && target_window_info(self).is_some()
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
        let ibeam = cursor_is_ibeam
            || (verdict == InputHitEditability::Unknown && macos_native::cursor_is_ibeam());
        should_trigger_rapid_click_input(verdict, ibeam)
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
        if !macos_native::wait_modifiers_released(350) {
            return Err("组合键尚未松开".into());
        }
        if job.cancel.load(Ordering::Acquire) {
            return Err("已取消处理".into());
        }
        self.ensure_foreground(false).map_err(String::from)?;
        let check = probe_target_mac(self).map_err(String::from)?;
        validate_injection_target(check).map_err(String::from)?;
        self.ensure_foreground(false).map_err(String::from)?;
        crate::indicator::hide_before_inject();
        let value = paste_value_macos(text).map_err(String::from)?;
        if super::should_use_paste_for_delivery(job.settings.paste, &value) {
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
    let reason = if !crate::onboarding::mac_perm::accessibility_granted() {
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

pub(super) fn ax_focus_fingerprint(
    ax: &macos_native::MacAccessibilityContext,
    window_bounds: Option<&macos_native::MacAccessibilityBounds>,
) -> Vec<i32> {
    let role = ax.focused_role.as_deref().map(str::trim).unwrap_or("");
    let subrole = ax.focused_subrole.as_deref().map(str::trim).unwrap_or("");
    let title = ax.focused_title.as_deref().map(str::trim).unwrap_or("");
    let identifier = ax
        .focused_identifier
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    let dom_id = ax
        .focused_dom_identifier
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    let rel_bounds = ax.focused_bounds.as_ref().and_then(|b| {
        if !b.x.is_finite()
            || !b.y.is_finite()
            || !b.width.is_finite()
            || !b.height.is_finite()
            || b.width <= 0.0
            || b.height <= 0.0
        {
            return None;
        }
        let quant = |v: f64| (v / 8.0).round() as i64;
        if let Some(win) = window_bounds.filter(|w| w.x.is_finite() && w.y.is_finite()) {
            Some(format!(
                "{},{},{},{}",
                quant(b.x - win.x),
                quant(b.y - win.y),
                quant(b.width),
                quant(b.height)
            ))
        } else {
            Some(format!("{},{}", quant(b.width), quant(b.height)))
        }
    });
    if role.is_empty()
        && subrole.is_empty()
        && title.is_empty()
        && identifier.is_empty()
        && dom_id.is_empty()
        && rel_bounds.is_none()
    {
        return Vec::new();
    }
    let payload = format!(
        "r={role}\0sr={subrole}\0t={title}\0id={identifier}\0dom={dom_id}\0b={}",
        rel_bounds.as_deref().unwrap_or("")
    );
    let digest = sha256_text(&payload);
    digest
        .chunks_exact(4)
        .map(|chunk| i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

pub(super) fn ax_selection_digest(ax: &macos_native::MacAccessibilityContext) -> Option<[u8; 32]> {
    if let Some(sel) = ax.selected_text.as_deref() {
        return Some(sha256_text(sel));
    }
    if ax.selection_length == Some(0) {
        return Some(sha256_text(""));
    }
    None
}

fn resolve_window_title(
    ax: Option<&macos_native::MacAccessibilityContext>,
    win_info: Option<&macos_native::MacWindowInfo>,
) -> Option<String> {
    ax.and_then(|a| a.window_title.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            win_info
                .and_then(|i| i.window_title.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
}

fn capture_verified_for_target(target: Target) -> Option<VerifiedInputTarget> {
    let now = Target::foreground()?;
    if !same_target_window(now, target) {
        return None;
    }
    let wid = if target.window != 0 {
        target.window
    } else {
        now.window
    };
    let normalized_target = Target {
        window: wid,
        ..target
    };
    let check = probe_target_mac(normalized_target).ok()?;
    validate_injection_target(check).ok()?;
    let win_info = target_window_info(normalized_target);
    if win_info
        .as_ref()
        .is_some_and(crate::context::is_mac_window_sensitive)
    {
        return None;
    }
    let app_name = win_info
        .as_ref()
        .and_then(resolve_app_label)
        .or_else(|| normalized_target.app_name())?;
    if crate::context::sensitive(&app_name) {
        return None;
    }
    let ax = macos_native::accessibility_context_with_focus_metadata(
        normalized_target.process,
        6000,
        false,
    )
    .ok();
    if ax.as_ref().is_some_and(|a| a.secure) {
        return None;
    }
    let win_bounds = (wid != 0)
        .then(|| macos_native::window_bounds(wid as u32))
        .flatten();
    let window_title = resolve_window_title(ax.as_ref(), win_info.as_ref());
    let field_runtime_id = ax
        .as_ref()
        .map(|a| ax_focus_fingerprint(a, win_bounds.as_ref()))
        .unwrap_or_default();
    let selection_digest = ax.as_ref().and_then(ax_selection_digest);
    let caret_offset = ax
        .as_ref()
        .and_then(|a| a.selection_location)
        .and_then(|loc| i32::try_from(loc).ok());
    Some(VerifiedInputTarget {
        target: normalized_target,
        field_runtime_id,
        app_name,
        window_title,
        selection_digest,
        caret_offset,
    })
}

pub fn capture_verified_input_target() -> Option<VerifiedInputTarget> {
    let target = Target::foreground()?;
    capture_verified_for_target(target)
}

fn probe_live_target_mac(expected: &VerifiedInputTarget) -> LiveTargetProbe {
    let win_info = if expected.target.window != 0 {
        (expected.target.process != 0)
            .then(|| {
                macos_native::window_info(
                    expected.target.window as u32,
                    expected.target.process,
                )
                .ok()
            })
            .flatten()
    } else {
        target_window_info(expected.target)
    };
    let window_alive = win_info.is_some();
    let foreground_target = Target::foreground();
    let live_win_info = foreground_target
        .and_then(target_window_info)
        .or(win_info);
    let sensitive_app = live_win_info
        .as_ref()
        .is_some_and(crate::context::is_mac_window_sensitive);
    let app_name = if sensitive_app {
        String::new()
    } else {
        live_win_info
            .as_ref()
            .and_then(resolve_app_label)
            .unwrap_or_default()
    };
    let mut probe = LiveTargetProbe {
        window_alive,
        minimized: false,
        foreground_target,
        app_name,
        window_title: resolve_window_title(None, live_win_info.as_ref()),
        editable: false,
        is_password: false,
        is_readonly: false,
        has_focus: false,
        is_enabled: false,
        field_runtime_id: None,
        selection_digest: None,
        caret_offset: None,
    };
    let Some(live) = foreground_target else {
        return probe;
    };
    if !window_alive || !same_target_window(live, expected.target) || sensitive_app {
        return probe;
    }
    let ax = macos_native::accessibility_context_with_focus_metadata(
        expected.target.process,
        6000,
        false,
    )
    .ok();
    probe.window_title = resolve_window_title(ax.as_ref(), live_win_info.as_ref());
    if let Ok(check) = probe_target_mac(expected.target) {
        let is_secure = check.is_sensitive || ax.as_ref().is_some_and(|a| a.secure);
        probe.is_password = is_secure;
        probe.is_readonly = check.editable == Some(false);
        probe.editable = !is_secure && check.editable != Some(false);
        probe.has_focus = true;
        probe.is_enabled = check.editable != Some(false);
    }
    if let Some(ref ax) = ax {
        if ax.secure {
            probe.is_password = true;
            probe.editable = false;
        } else {
            let wid = if live.window != 0 {
                live.window
            } else {
                expected.target.window
            };
            let win_bounds = (wid != 0)
                .then(|| macos_native::window_bounds(wid as u32))
                .flatten();
            let fp = ax_focus_fingerprint(ax, win_bounds.as_ref());
            probe.field_runtime_id = (!fp.is_empty()).then_some(fp);
            probe.selection_digest = ax_selection_digest(ax);
            probe.caret_offset = ax
                .selection_location
                .and_then(|loc| i32::try_from(loc).ok());
        }
    }
    probe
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
        let probe = probe_live_target_mac(&expected);
        if verify_live_target(&expected, &probe, false, false).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    still_valid()?;
    let modifiers_down = !macos_native::wait_modifiers_released(350);
    still_valid()?;
    let probe = probe_live_target_mac(&expected);
    verify_live_target(&expected, &probe, false, modifiers_down)?;
    macos_native::paste_text(&value)
}

pub fn submit_enter(target: Target) -> Result<(), String> {
    // 若用户在快捷回车窗口内已切到其他外部窗口则拒发；仅当仍为原目标或本进程悬浮球时执行发送。
    let fg = macos_native::frontmost_window().ok();
    let transiently_own =
        fg.is_none() || fg.as_ref().is_some_and(|w| w.process_id == std::process::id());
    if let Some(ref w) = fg
        && !transiently_own
        && w.process_id != target.process
    {
        return Err("已切换到其他窗口，取消发送回车".into());
    }
    target.ensure_foreground(true).map_err(String::from)?;
    if !macos_native::wait_modifiers_released(350) {
        return Err("组合键尚未松开，取消发送回车".into());
    }
    target.ensure_foreground(false).map_err(String::from)?;
    let check = probe_target_mac(target).map_err(String::from)?;
    if check.is_sensitive {
        return Err("当前为密码框，取消发送回车".into());
    }
    target.ensure_foreground(false).map_err(String::from)?;
    macos_native::press_return(target.process)
}

pub(crate) fn reinject_text(
    text: &str,
    paste_mode: bool,
    expected_app: &str,
) -> Result<(), String> {
    let delivered = delivered_text(text);
    if delivered.trim().is_empty() {
        return Err("这条记录没有可重试注入的结果".into());
    }
    std::thread::sleep(Duration::from_millis(250));
    if !macos_native::wait_modifiers_released(350) {
        return Err("组合键尚未松开，请松开后重试输入".into());
    }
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
    target.ensure_foreground(false).map_err(String::from)?;
    let check = probe_target_mac(target).map_err(String::from)?;
    validate_injection_target(check).map_err(String::from)?;
    target.ensure_foreground(false).map_err(String::from)?;
    let value = paste_value_macos(delivered).map_err(String::from)?;
    if super::should_use_paste_for_delivery(paste_mode, &value) {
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
    std::thread::sleep(Duration::from_millis(120));
    let can_inject = target.is_some_and(|t| {
        t.ensure_foreground(true).is_ok()
            && macos_native::wait_modifiers_released(350)
            && t.ensure_foreground(false).is_ok()
            && probe_target_mac(t)
                .ok()
                .is_some_and(|chk| validate_injection_target(chk).is_ok())
            && t.ensure_foreground(false).is_ok()
    });
    if can_inject && let Ok(value) = paste_value_macos(delivered) {
        let ok = if super::should_use_paste_for_delivery(paste_mode, &value) {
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
            // 等待目标应用异步消费 Cmd+V 落盘后再读取初始 AX 快照（与 Windows 120ms 对齐）。
            std::thread::sleep(Duration::from_millis(120));
            if epoch.load(Ordering::Acquire) != expected_epoch {
                return;
            }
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
            let mut candidate: Option<(Instant, Duration, String, &'static str, &'static str)> = None;
            let mut confirmed: Option<(String, &'static str, &'static str)> = None;

            while Instant::now() < deadline && epoch.load(Ordering::Acquire) == expected_epoch {
                match rx.try_recv() {
                    Ok(ev) => match ev.kind {
                        MacFinalDraftEventKind::ValueChanged => match ev.value {
                            Some(val) if val.trim().is_empty() => {
                                if let Some((at, win, cand, src, conf)) = candidate.as_ref()
                                    && at.elapsed() <= *win
                                {
                                    confirmed = Some((cand.clone(), *src, *conf));
                                }
                                break;
                            }
                            Some(val) => {
                                last_nonempty = val;
                                if let Some((at, win, cand, _, _)) = candidate.as_mut()
                                    && at.elapsed() <= *win
                                {
                                    *cand = last_nonempty.clone();
                                }
                            }
                            None => {
                                if let Some((at, win, cand, src, _)) = candidate.as_ref()
                                    && at.elapsed() <= *win
                                {
                                    confirmed = Some((cand.clone(), *src, "medium"));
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
                                "keyboard",
                                "high",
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
                                "click",
                                "medium",
                            ));
                        }
                        MacFinalDraftEventKind::FocusChanged => {
                            if let Some((at, win, cand, src, _)) = candidate.as_ref()
                                && at.elapsed() <= *win
                            {
                                confirmed = Some((cand.clone(), *src, "medium"));
                            }
                            break;
                        }
                    },
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                        if !Target::foreground().is_some_and(|now| same_target_window(now, target)) {
                            if let Some((at, win, cand, src, _)) = candidate.as_ref()
                                && at.elapsed() <= *win
                            {
                                confirmed = Some((cand.clone(), *src, "medium"));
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
            let Some((full, source, confidence)) = confirmed else {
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
                    source: source.to_owned(),
                    confidence: confidence.to_owned(),
                });
            }
        });
}

const WINDOW_CAPTURE_OCR_TIMEOUT: Duration = Duration::from_secs(12);
const WINDOW_COLLECT_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const PLUGIN_OCR_TIMEOUT: Duration = Duration::from_secs(12);

struct WindowRead {
    result: std::sync::mpsc::Receiver<Result<crate::context::WindowOcrStage, &'static str>>,
    ready_cache: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    plugin_ocr: Option<crate::engine::cloud::PluginOcrSpec>,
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
        let capture_deadline = Instant::now() + WINDOW_CAPTURE_OCR_TIMEOUT;
        let active = std::sync::Arc::new(());
        let session = std::sync::Arc::downgrade(&active);
        let plugin_ocr = job
            .settings
            .selected_plugin_ocr_cancellable(job.credentials.as_deref(), &job.cancel)?;
        let defer_plugin = plugin_ocr.is_some();
        let cancel = job.cancel.clone();
        std::thread::Builder::new()
            .name("sayit-window-text".into())
            .spawn(move || {
                let pending = || {
                    session.strong_count() != 0
                        && !cancel.load(Ordering::Acquire)
                        && Instant::now() < capture_deadline
                };
                let valid = || {
                    pending()
                        && Target::foreground().is_some_and(|now| same_target_window(now, target))
                        && !macos_native::focused_input_is_secure(target.process).unwrap_or(true)
                };
                let read = match BUSY.try_lock() {
                    Ok(_guard) => crate::context::capture_or_recognize_window_cancellable(
                        target.window as isize,
                        &app_name,
                        defer_plugin,
                        &cancel,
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
            _active: active,
        })
    }

    fn finish_stage(
        &self,
        job: &Job,
        stage: Result<crate::context::WindowOcrStage, &'static str>,
    ) -> Result<Option<String>, String> {
        match stage {
            Ok(crate::context::WindowOcrStage::Ready(text)) => Ok(text),
            Ok(crate::context::WindowOcrStage::DeferredPlugin { native, image }) => {
                if job.stop.skip.load(Ordering::Acquire) {
                    return Ok(native.format_non_empty(&[]));
                }
                let Some(spec) = self.plugin_ocr.as_ref() else {
                    return Ok(native.format_non_empty(&[]));
                };
                let plugin_deadline = Instant::now() + PLUGIN_OCR_TIMEOUT;
                let plugin_cancel = crate::cancellation::CancellationFlag::new(
                    job.cancel.load(Ordering::Acquire),
                );
                let done = std::sync::atomic::AtomicBool::new(false);
                let timed_out = std::sync::atomic::AtomicBool::new(false);
                let result = std::thread::scope(|scope| {
                    let done_ref = &done;
                    let cancel_ref = &plugin_cancel;
                    let timed_out_ref = &timed_out;
                    let job_cancel = &job.cancel;
                    let job_skip = &job.stop.skip;
                    scope.spawn(move || {
                        while !done_ref.load(Ordering::Acquire) {
                            if job_cancel.load(Ordering::Acquire)
                                || job_skip.load(Ordering::Acquire)
                            {
                                cancel_ref.store(true, Ordering::Release);
                                return;
                            }
                            if Instant::now() >= plugin_deadline {
                                timed_out_ref.store(true, Ordering::Release);
                                cancel_ref.store(true, Ordering::Release);
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(20));
                        }
                    });
                    struct DoneGuard<'a>(&'a std::sync::atomic::AtomicBool);
                    impl Drop for DoneGuard<'_> {
                        fn drop(&mut self) {
                            self.0.store(true, Ordering::Release);
                        }
                    }
                    let _done_guard = DoneGuard(&done);
                    crate::context::finalize_plugin_window_ocr(
                        spec,
                        &native,
                        &image,
                        &plugin_cancel,
                        |notice| {
                            let _ = job.tx.send(Event::Notice(notice));
                        },
                    )
                });
                match result {
                    Ok(None) if timed_out.load(Ordering::Acquire) => {
                        Err("屏幕文字插件识别超时，已跳过看屏识词".into())
                    }
                    other => other.map_err(String::from),
                }
            }
            Err(err) => Err(err.into()),
        }
    }

    fn collect(&self, job: &Job) -> Result<Option<String>, String> {
        if job.cancel.load(Ordering::Acquire) || job.stop.skip.load(Ordering::Acquire) {
            return Ok(None);
        }
        // 长句听写期间后台截屏与 Vision OCR 往往早已完成，优先无等待取回结果，绝不因录音时长丢弃。
        match self.result.try_recv() {
            Ok(stage) => return self.finish_stage(job, stage),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                return Err("窗口文字识别未及时完成，已跳过看屏识词".into());
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        let wait_deadline = Instant::now() + WINDOW_COLLECT_WAIT_TIMEOUT;
        while !job.cancel.load(Ordering::Acquire) && !job.stop.skip.load(Ordering::Acquire) {
            let remaining = wait_deadline.saturating_duration_since(Instant::now());
            match self
                .result
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
                Ok(stage) => return self.finish_stage(job, stage),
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
    if !(task == Task::Ask && target == Target::empty())
        && !Target::foreground().is_some_and(|now| same_target_window(now, target))
    {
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
        // 零延迟立即开麦，后台线程并行抓取选区与敏感态；主流程提前退出时通过 Drop 守卫取消并回收线程。
        let bg_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let job_cancel = job.cancel.clone();
        let worker_stop = bg_stop.clone();
        struct BgSelectionGuard {
            stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
            handle: Option<std::thread::JoinHandle<(bool, String)>>,
        }
        impl BgSelectionGuard {
            fn join(mut self) -> (bool, String) {
                self.handle
                    .take()
                    .and_then(|h| h.join().ok())
                    .unwrap_or((false, String::new()))
            }
        }
        impl Drop for BgSelectionGuard {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::Release);
                if let Some(h) = self.handle.take() {
                    let _ = h.join();
                }
            }
        }
        let bg_guard = BgSelectionGuard {
            stop: bg_stop.clone(),
            handle: std::thread::Builder::new()
                .name("sayit-ask-selection".into())
                .spawn(move || -> (bool, String) {
                    if worker_stop.load(Ordering::Acquire)
                        || job_cancel.load(Ordering::Acquire)
                        || target == Target::empty()
                    {
                        return (false, String::new());
                    }
                    if target_is_sensitive_app(target)
                        || probe_target_mac(target).map_or(true, |c| c.is_sensitive)
                    {
                        return (true, String::new());
                    }
                    if let Ok(ax) =
                        macos_native::accessibility_context(target.process, 12_000, false)
                    {
                        if ax.secure {
                            return (true, String::new());
                        }
                        if let Some(sel) = ax.selected_text {
                            if !sel.trim().is_empty() {
                                return (false, sel);
                            }
                            return (false, String::new());
                        }
                        if ax.selection_length == Some(0) {
                            return (false, String::new());
                        }
                    }
                    if target
                        .app_candidates()
                        .iter()
                        .any(|c| crate::scene_apps::resolve_app_scene(c, None) == "终端")
                    {
                        return (false, String::new());
                    }
                    if !worker_stop.load(Ordering::Acquire)
                        && !job_cancel.load(Ordering::Acquire)
                        && Target::foreground().is_some_and(|now| same_target_window(now, target))
                        && macos_native::wait_modifiers_released(150)
                        && !worker_stop.load(Ordering::Acquire)
                        && !job_cancel.load(Ordering::Acquire)
                        && Target::foreground().is_some_and(|now| same_target_window(now, target))
                        && let Ok(copied) = macos_native::copy_selection_text(target.process)
                        && !copied.trim().is_empty()
                    {
                        return (false, copied);
                    }
                    (false, String::new())
                })
                .ok(),
        };
        let voice = job.run_voice()?;
        let (is_sensitive, selected_text) = bg_guard.join();
        if is_sensitive {
            let _ = job.tx.send(Event::SensitiveSession);
        }
        let spoken = match voice {
            crate::engine::intent::Output::IdleStopped(text) => {
                return Ok(Event::IdleStopped { text });
            }
            other => other.text()?,
        };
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
        let target_cands = target.app_candidates();
        let target_cand_refs: Vec<&str> = target_cands.iter().map(String::as_str).collect();
        let ask_svc = job.settings.service(Task::Ask);
        let want_vision =
            !is_sensitive && ask_svc.is_some_and(|svc| job.settings.screen_vision_authorized(svc));
        let precaptured = screen.as_ref().and_then(|st| {
            let allow =
                want_vision && !job.settings.screen_target_blocked(st, &target_cand_refs);
            allow
                .then(|| crate::context::capture_screen_data_url(st).ok().flatten())
                .flatten()
        });
        let screen_text = if !is_sensitive && !want_vision {
            ask_svc.and_then(|svc| {
                screen.as_ref().and_then(|st| {
                    crate::context::capture_ask_screen_text(
                        &job.settings,
                        svc,
                        st,
                        &target_cand_refs,
                    )
                })
            })
        } else {
            None
        };
        let insert = (target != Target::empty())
            .then(|| capture_verified_for_target(target))
            .flatten();
        let _ = job.tx.send(Event::AskTargets {
            screen,
            insert,
            precaptured,
            screen_text,
        });
        return Ok(Event::Assistant(crate::engine::intent::AssistantOutput::Ask(
            question,
        )));
    }

    if task == Task::Translate {
        let check = probe_target_mac(target).map_err(String::from)?;
        validate_injection_target(check).map_err(String::from)?;
        let spoken = match job.run_voice()? {
            crate::engine::intent::Output::IdleStopped(text) => {
                return Ok(Event::IdleStopped { text });
            }
            other => other.text()?,
        };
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
        let delivered = delivered_text(&result);
        if deliver_or_fallback(&job, target, delivered, false)? && track {
            let _ = job.tx.send(Event::Delivered(Previous::macos(target, delivered)));
        }
        return Ok(Event::Complete(Ok(result)));
    }

    // Task::Edit
    let probe = probe_target_mac(target);
    if probe.is_ok_and(|c| c.is_sensitive) || target_is_sensitive_app(target) {
        return Err("当前输入框为受保护区域，已取消选区编辑".into());
    }
    let is_sensitive = probe.is_err();
    let check_editable = probe.is_ok_and(|c| !c.is_sensitive && c.editable != Some(false));
    let initial_insert = check_editable
        .then(|| capture_verified_for_target(target))
        .flatten();
    let initial_selected = read_selection(target, is_sensitive);
    let reselect_prev = (initial_selected.trim().is_empty() && check_editable)
        .then(|| {
            previous.as_ref().filter(|p| {
                same_target_window(p.target, target) && {
                    let steps = p
                        .text
                        .replace("\r\n", "\n")
                        .replace('\r', "\n")
                        .chars()
                        .count();
                    steps > 0 && steps <= 1000
                }
            })
        })
        .flatten();
    if initial_selected.trim().is_empty() && reselect_prev.is_none() {
        return Err(NO_SELECTION.into());
    }
    let spoken = match job.run_voice()? {
        crate::engine::intent::Output::IdleStopped(text) => {
            return Ok(Event::IdleStopped { text });
        }
        other => other.text()?,
    };
    if spoken.trim().is_empty() {
        return Err("没有识别到语音".into());
    }
    if cancelled() {
        return Err("已取消处理".into());
    }
    let selected = if !initial_selected.trim().is_empty() {
        initial_selected
    } else if let Some(prev) = reselect_prev {
        // 说完松开修饰键后再回选上次输入，避免与修饰键组合或按住说话热键冲突。
        if !Target::foreground().is_some_and(|now| same_target_window(now, target)) {
            return Err("上次输入后光标已移动，请先选中需要修改的文本".into());
        }
        let recheck = probe_target_mac(target);
        if recheck
            .as_ref()
            .is_ok_and(|c| c.is_sensitive || c.editable == Some(false))
            || target_is_sensitive_app(target)
        {
            return Err("上次输入后光标已移动，请先选中需要修改的文本".into());
        }
        let recheck_sensitive = recheck.is_err();
        let expected = prev.text.replace("\r\n", "\n").replace('\r', "\n");
        let steps = expected.chars().count();
        if steps == 0 || steps > 1000 || macos_native::move_caret(steps, true).is_err() {
            return Err("上次输入后光标已移动，请先选中需要修改的文本".into());
        }
        std::thread::sleep(Duration::from_millis(60 + (steps as u64 / 4).min(200)));
        let readback = read_selection(target, recheck_sensitive)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        if readback == expected {
            readback
        } else {
            if Target::foreground().is_some_and(|now| same_target_window(now, target))
                && !readback.is_empty()
            {
                let _ = macos_native::move_caret(0, false);
            }
            return Err("上次输入后光标已移动，请先选中需要修改的文本".into());
        }
    } else {
        return Err(NO_SELECTION.into());
    };
    let _ = job.tx.send(Event::RawRecognized(selected.clone()));
    let (text, command) = Task::Edit.input(selected, spoken);
    if !check_editable {
        let screen = crate::context::screen_target_from_hwnd(
            target.window as isize,
            quartz_cursor_pos(),
        );
        let _ = job.tx.send(Event::AskTargets {
            screen,
            insert: None,
            precaptured: None,
            screen_text: None,
        });
        return Ok(Event::Assistant(
            crate::engine::intent::AssistantOutput::EditStream {
                selection: text,
                command,
            },
        ));
    }
    job.command = command.clone();
    let result = job.transform(Task::Edit, &text)?;
    let delivered = delivered_text(&result);
    if delivered.trim().is_empty() {
        return Err("模型没有返回文字".into());
    }
    if Target::foreground().is_some_and(|now| same_target_window(now, target)) {
        job.tx
            .send(Event::Processing(Stage::Output))
            .map_err(|e| e.to_string())?;
        if deliver_or_fallback(&job, target, delivered, false)? && track {
            let _ = job.tx.send(Event::Delivered(Previous::macos(target, delivered)));
        }
        return Ok(Event::Complete(Ok(result)));
    }
    let insert = initial_insert;
    let screen = crate::context::screen_target_from_hwnd(
        target.window as isize,
        quartz_cursor_pos(),
    );
    let _ = job.tx.send(Event::AskTargets {
        screen,
        insert,
        precaptured: None,
        screen_text: None,
    });
    Ok(Event::Assistant(
        crate::engine::intent::AssistantOutput::EditResult {
            selection: text,
            command,
            text: result,
        },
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
    let matched_profile = if let Some(pid) = profile_id.as_deref() {
        match job
            .settings
            .select_dictation_profile_any(Some(pid), &app_candidates)
            .cloned()
        {
            Some(found) => Some(found),
            // 失效或已停用方案的专属快捷键直接静默忽略，不回落全局默认听写。
            None => return Err("已取消处理".into()),
        }
    } else {
        job.settings
            .select_dictation_profile_any(None, &app_candidates)
            .cloned()
    };
    if let Some(profile) = &matched_profile {
        job.settings.apply_dictation_profile(profile);
    }
    let _ = job.tx.send(Event::EffectivePasteMode(job.settings.paste));
    job.settings
        .check_source(job.page, &job.source)
        .map_err(String::from)?;
    let orb_driven = matches!(origin, Origin::Orb | Origin::Shake | Origin::Rapid)
        || (origin == Origin::Shortcut && job.settings.orb.enabled);
    job.settings.auto_intent &= !orb_driven && job.settings.intent_scope.active();
    if !app_candidates.is_empty() {
        if job.settings.polish {
            for cand in &app_candidates {
                job.settings.apply_scene(cand);
                if job.settings.dictation_scene.is_some_and(|s| s != "通用") {
                    break;
                }
            }
        }
        let force_intent = matched_profile.as_ref().and_then(|p| p.auto_intent) == Some(true);
        let force_context = matched_profile.as_ref().and_then(|p| p.screen_context) == Some(true);
        let ignored_intent = app_candidates
            .iter()
            .any(|cand| job.settings.intent_scope.ignores(cand));
        let blocked_context = app_candidates
            .iter()
            .any(|cand| job.settings.context_blocked(cand));
        let any_sensitive = app_candidates
            .iter()
            .any(|cand| crate::context::sensitive(cand));
        if (!force_intent && ignored_intent) || (!force_context && blocked_context) || any_sensitive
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
    let selection_truncated = initial_ax
        .as_ref()
        .is_some_and(|ax| ax.selection_truncated);
    let selected_text = initial_ax
        .as_ref()
        .and_then(|ax| ax.selected_text.as_deref())
        .filter(|s| job.settings.auto_intent && !s.trim().is_empty())
        .map(str::to_owned);
    let initial_edit_insert = selected_text
        .as_ref()
        .and_then(|_| capture_verified_for_target(target));
    let valid_window = || {
        Target::foreground().is_some_and(|now| same_target_window(now, target))
            && !job.cancel.load(Ordering::Acquire)
    };
    let selection_unchanged = || -> bool {
        let Some(ref expected_sel) = selected_text else {
            return true;
        };
        if !valid_window() {
            return false;
        }
        macos_native::accessibility_context(target.process, 6000, false)
            .ok()
            .filter(|ax| !ax.secure)
            .and_then(|ax| ax.selected_text)
            .is_some_and(|now| now == *expected_sel)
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
    let dynamic_started = std::cell::Cell::new(false);
    let session_t0 = Instant::now();
    let permits_dynamic = !own_window
        && !no_target_window
        && !target_is_sensitive
        && !app_candidates.is_empty()
        && app_candidates
            .iter()
            .all(|cand| !job.settings.context_blocked(cand))
        && app_candidates
            .iter()
            .any(|cand| job.settings.permits_window_ocr(cand));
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
                    let mut last_scroll_hash: u64 = 0;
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
                        let poll_slow = tick_count % 6 == 0;
                        if gesture.is_none() && !poll_slow {
                            continue;
                        }
                        let Some(fg) = Target::foreground() else {
                            continue;
                        };
                        if fg.is_own_process() || fg.process == 0 {
                            continue;
                        }
                        let Some(win_info) = target_window_info(fg) else {
                            continue;
                        };
                        let Some(app_name) = resolve_app_label(&win_info) else {
                            continue;
                        };
                        let blocked = [&win_info.app_name, &win_info.process_name]
                            .into_iter()
                            .map(String::as_str)
                            .chain(win_info.bundle_id.as_deref())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .any(|cand| {
                                if base_target.window != 0 && fg.same_window(base_target) {
                                    crate::context::sensitive(cand)
                                        || filter_prefs.context_blocked(cand)
                                } else {
                                    filter_prefs.context_blocked_strict(cand)
                                }
                            });
                        if blocked || target_is_sensitive_app(fg) {
                            continue;
                        }
                        let probe_macos_pointer = |x: f64, y: f64| -> Option<(String, bool)> {
                            if macos_native::focused_input_is_secure(fg.process).unwrap_or(true) {
                                return None;
                            }
                            let el = macos_native::pointer_element(x, y, fg.process).ok()?;
                            if el.secure || el.source == "focusedInput" {
                                return None;
                            }
                            let resolved = match el.source.as_str() {
                                "text" => el.line.as_deref().and_then(|line| {
                                    let utf16_offset = el.offset.unwrap_or(0);
                                    let mut units = 0usize;
                                    let mut char_idx = 0usize;
                                    for (ci, ch) in line.chars().enumerate() {
                                        char_idx = ci;
                                        let next = units + ch.len_utf16();
                                        if utf16_offset < next {
                                            break;
                                        }
                                        units = next;
                                    }
                                    crate::context::dynamic::phrase_around(line, char_idx)
                                }),
                                "control" => el.text.as_deref().map(str::trim).and_then(|t| {
                                    let ratio = el
                                        .rect
                                        .as_ref()
                                        .filter(|r| r.width > 1.0)
                                        .map(|r| ((x - r.x) / r.width).clamp(0.0, 1.0) as f32)
                                        .unwrap_or(0.5);
                                    crate::context::dynamic::phrase_at(t, ratio)
                                }),
                                _ => el.line.or(el.text),
                            };
                            let text_val = resolved
                                .unwrap_or_default()
                                .trim()
                                .chars()
                                .take(200)
                                .collect::<String>();
                            if !text_val.is_empty() {
                                Some((text_val, true))
                            } else {
                                crate::context::pointer_crop_ocr_macos(fg.window as u32, x, y)
                                    .map(|o| (o.chars().take(200).collect(), false))
                            }
                        };
                        if let Some((_, kind)) = gesture
                            && let Some(st) = input
                        {
                            let intentional = kind == PointerGesture::Circle;
                            if let Some((pointed, exact)) = probe_macos_pointer(st.x, st.y) {
                                let clean_pt = pointed.trim().chars().take(200).collect::<String>();
                                if !clean_pt.is_empty() {
                                    if let Ok(mut rl) = ref_log.lock()
                                        && rl.len() < 16
                                    {
                                        rl.push(DynamicEntry {
                                            at_ms,
                                            kind: DynamicKind::Pointer {
                                                text: clean_pt.clone(),
                                                exact,
                                                intentional,
                                            },
                                        });
                                    }
                                    if intentional || clean_pt != last_pointer {
                                        last_pointer = clean_pt.clone();
                                        let label = if intentional {
                                            format!("绕圈指向：{clean_pt}")
                                        } else {
                                            format!("鼠标指向：{clean_pt}")
                                        };
                                        if let Ok(mut guard) = log.lock()
                                            && guard.len() < 16
                                        {
                                            guard.push((at_ms, "pointer", label, clean_pt));
                                        }
                                    }
                                }
                            }
                        }
                        if !poll_slow {
                            continue;
                        }
                        let ax_res = macos_native::accessibility_context(fg.process, 600, false).ok();
                        let ax_secure = ax_res.as_ref().map_or(true, |ax| ax.secure);
                        if fg.window != last_win {
                            last_win = fg.window;
                            last_scroll_hash = 0;
                            if !ax_secure {
                                let entry = format!("切换到窗口：{app_name}");
                                if let Ok(mut guard) = log.lock()
                                    && guard.len() < 16
                                {
                                    guard.push((at_ms, "window", entry, app_name.clone()));
                                }
                                if let Some(switched_ocr) =
                                    crate::context::quick_window_ocr_macos(fg.window as u32)
                                {
                                    let excerpt: String = switched_ocr.chars().take(400).collect();
                                    if let Ok(mut guard) = log.lock()
                                        && guard.len() < 16
                                    {
                                        guard.push((
                                            at_ms,
                                            "window_ocr",
                                            format!("切换窗口内容：{excerpt}"),
                                            excerpt,
                                        ));
                                    }
                                }
                            }
                        } else if tick_count % 18 == 0
                            && !ax_secure
                            && log.lock().is_ok_and(|g| g.len() < 16)
                        {
                            // 低频检测同窗口视觉滚动/内容切换，变化时补充最新可见区域 OCR（对齐 Windows）。
                            if let Some(h) =
                                crate::context::window_thumbnail_hash_macos(fg.window as u32)
                            {
                                let prev = std::mem::replace(&mut last_scroll_hash, h);
                                if prev != 0
                                    && prev != h
                                    && !stop_flag.load(Ordering::Acquire)
                                    && !cancel_flag.load(Ordering::Acquire)
                                    && let Some(scrolled_ocr) =
                                        crate::context::quick_window_ocr_macos(fg.window as u32)
                                {
                                    let excerpt: String = scrolled_ocr.chars().take(400).collect();
                                    if let Ok(mut guard) = log.lock()
                                        && guard.len() < 16
                                        && !guard.iter().any(|(_, _, _, raw)| raw == &excerpt)
                                    {
                                        guard.push((
                                            at_ms,
                                            "scroll",
                                            format!("页面滚动后可见内容：{excerpt}"),
                                            excerpt,
                                        ));
                                    }
                                }
                            }
                        }
                        if let Some(ax) = ax_res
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
        let redacted = crate::context::window_text_any(
            &job.settings,
            &app_candidates,
            |_| Some(raw.clone()),
        );
        (!redacted.trim().is_empty()).then_some(redacted)
    };
    let note_transcript = |_audio_ms: u64, text: &str| {
        if permits_dynamic && !text.trim().is_empty() {
            let wall_ms = session_t0.elapsed().as_millis() as u64;
            if let Ok(mut tl) = spoken_timeline.lock()
                && tl.len() < 256
            {
                let chars = text.chars().count();
                if tl.last().is_none_or(|(_, prev)| chars >= *prev) {
                    tl.push((wall_ms, chars));
                }
            }
        }
    };
    let captured_context = std::cell::RefCell::new(String::new());
    let context = |normal: bool| {
        dynamic_stop.store(true, Ordering::Release);
        let mut screen = if !own_window
            && !no_target_window
            && (normal || (selected_text.is_some() && job.settings.dictation_service().is_some()))
        {
            crate::context::window_text_any(
                &job.settings,
                &app_candidates,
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
                let redacted = crate::context::window_text_any(
                    &job.settings,
                    &app_candidates,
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
        *captured_context.borrow_mut() = screen.clone();
        let selection_changed = selected_text.is_some() && !selection_unchanged();
        Ok(crate::engine::intent::Focus {
            screen,
            selection: selected_text.clone().unwrap_or_default(),
            editable,
            selection_truncated,
            selection_changed,
        })
    };
    let process_name_str = win_info
        .as_ref()
        .map(|i| i.process_name.as_str())
        .filter(|s| !s.trim().is_empty())
        .or(app.as_deref())
        .unwrap_or("");
    let mut trace_record = trace
        .as_ref()
        .filter(|t| t.audio)
        .map(|_| crate::engine::trace::Recording::default());
    let mut raw_spoken = String::new();
    let annotate_if_needed = |raw_for_ref: &str, candidate: String, force_ask: bool| -> String {
        let allow_scene = force_ask
            || matches!(job.settings.dictation_scene, Some("AI 对话" | "终端"));
        if !allow_scene || raw_for_ref.trim().is_empty() {
            return candidate;
        }
        let entries: Vec<crate::context::dynamic::DynamicEntry> = ref_entries
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|mut entry| {
                if !job.settings.allow_unredacted {
                    match &mut entry.kind {
                        crate::context::dynamic::DynamicKind::Pointer { text, .. }
                        | crate::context::dynamic::DynamicKind::Selection { text } => {
                            *text =
                                crate::context::sanitize_ask_screen_text(&job.settings, text)?;
                        }
                        crate::context::dynamic::DynamicKind::Window { lines, .. } => {
                            for line in lines.iter_mut() {
                                *line =
                                    crate::context::sanitize_ask_screen_text(&job.settings, line)
                                        .unwrap_or_default();
                            }
                        }
                    }
                }
                Some(entry)
            })
            .collect();
        let spoken = spoken_timeline
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if entries.is_empty() || spoken.is_empty() {
            return candidate;
        }
        crate::context::references::annotate_references(raw_for_ref, &candidate, &entries, &spoken)
    };
    let trace_meta = std::cell::RefCell::new(crate::engine::trace::DictationTraceMeta::default());
    let output = match job.external(
        trace_record.as_mut(),
        Some(&mut raw_spoken),
        crate::engine::DictationContext {
            prepare: &prepare,
            collect: &context,
            try_ready_screen: Some(&try_ready_screen),
            note_transcript: Some(&note_transcript),
            annotate: Some(&annotate_if_needed),
            trace_meta: Some(&trace_meta),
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
                    *trace_meta.borrow(),
                    &app_candidates,
                    process_name_str,
                    &captured_context.borrow(),
                    target_is_sensitive,
                    Err(err.clone()),
                );
            }
            return Err(err);
        }
    };
    dynamic_stop.store(true, Ordering::Release);
    drop(pending);
    let (text, snippet_matched) = match output {
        crate::engine::intent::Output::Text(text) => {
            let is_edit_or_translate = matches!(
                trace_meta.borrow().intent,
                Some("edit" | "translate")
            );
            if is_edit_or_translate && selected_text.is_some() && !selection_unchanged() {
                let screen = crate::context::screen_target_from_hwnd(
                    target.window as isize,
                    quartz_cursor_pos(),
                );
                let _ = job.tx.send(Event::AskTargets {
                    screen,
                    insert: initial_edit_insert,
                    precaptured: None,
                    screen_text: None,
                });
                crate::engine::play_end_cue(&job.settings);
                return Ok(Event::Assistant(
                    crate::engine::intent::AssistantOutput::EditResult {
                        selection: selected_text.clone().unwrap_or_default(),
                        command: raw_spoken.clone(),
                        text,
                    },
                ));
            }
            (text, false)
        }
        crate::engine::intent::Output::Snippet(text) => (text, true),
        crate::engine::intent::Output::IdleStopped(text) => {
            return Ok(Event::IdleStopped { text });
        }
        crate::engine::intent::Output::Assistant(mut result) => {
            if job.cancel.load(Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            if let crate::engine::intent::AssistantOutput::Ask(ref mut q) = result {
                *q = annotate_if_needed(&raw_spoken, std::mem::take(q), true);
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
                let ask_svc = job.settings.service(Task::Ask);
                let want_vision = !target_is_sensitive
                    && ask_svc.is_some_and(|svc| job.settings.screen_vision_authorized(svc));
                let precaptured = screen.as_ref().and_then(|st| {
                    let allow =
                        want_vision && !job.settings.screen_target_blocked(st, &app_candidates);
                    allow
                        .then(|| crate::context::capture_screen_data_url(st).ok().flatten())
                        .flatten()
                });
                let screen_text = if !target_is_sensitive && !want_vision {
                    ask_svc.and_then(|svc| {
                        if !job.settings.permits_ask_screen_text(svc) {
                            return None;
                        }
                        screen.as_ref().and_then(|st| {
                            if job.settings.screen_target_blocked(st, &app_candidates) {
                                return None;
                            }
                            let existing = captured_context.borrow();
                            crate::context::sanitize_ask_screen_text(&job.settings, &existing)
                                .or_else(|| {
                                    crate::context::capture_ask_screen_text(
                                        &job.settings,
                                        svc,
                                        st,
                                        &app_candidates,
                                    )
                                })
                        })
                    })
                } else {
                    None
                };
                let insert = capture_verified_for_target(target);
                let _ = job.tx.send(Event::AskTargets {
                    screen,
                    insert,
                    precaptured,
                    screen_text,
                });
            }
            crate::engine::play_end_cue(&job.settings);
            return Ok(Event::Assistant(result));
        }
    };
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let delivered = delivered_text(&text);
    if delivered.trim().is_empty() {
        crate::engine::play_end_cue(&job.settings);
        if let Some(trace) = trace {
            let _ = job.finish_dictation_trace(
                trace,
                trace_record,
                raw_spoken,
                snippet_matched,
                *trace_meta.borrow(),
                &app_candidates,
                process_name_str,
                &captured_context.borrow(),
                target_is_sensitive,
                Ok(String::new()),
            );
        }
        return Ok(Event::Complete(Ok(String::new())));
    }
    job.tx
        .send(Event::Processing(Stage::Output))
        .map_err(|e| e.to_string())?;
    crate::engine::play_end_cue(&job.settings);
    let observe_snapshot = (!own_window
        && !no_target_window
        && !snippet_matched
        && !auto_enter
        && !target_is_sensitive
        && job.settings.history
        && job.settings.history_prefs.observe_edits
        && !app_candidates
            .iter()
            .any(|a| job.settings.history_prefs.is_app_excluded(a)))
    .then(|| {
        // 注入前实时重抓当前焦点 AX 快照构造基线，避免录音期间光标移动或选区变化导致基线错位。
        let live_ax = macos_native::accessibility_context(target.process, 6000, false)
            .ok()
            .filter(|ax| !ax.secure && !ax.truncated)?;
        let before = live_ax.focused_text.unwrap_or_default();
        let sel = live_ax.selected_text.as_deref().unwrap_or("");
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
    let allow_reactivate = orb_driven;
    let deliver_result: Result<bool, String> = if no_target_window {
        fallback_to_clipboard(job, delivered, "当前没有可输入的目标窗口")
    } else {
        deliver_or_fallback(job, target, &text, allow_reactivate)
    };
    if let Some(trace) = trace {
        let trace_outcome = match &deliver_result {
            Ok(_) => Ok(text.clone()),
            Err(err) => Err(err.clone()),
        };
        let _ = job.finish_dictation_trace(
            trace,
            trace_record,
            raw_spoken,
            snippet_matched,
            *trace_meta.borrow(),
            &app_candidates,
            process_name_str,
            &captured_context.borrow(),
            target_is_sensitive,
            trace_outcome,
        );
    }
    let injected = deliver_result?;
    if injected {
        if auto_enter && !delivered.trim().is_empty() {
            std::thread::sleep(Duration::from_millis(100));
            let submit = !target_is_sensitive
                && macos_native::wait_modifiers_released(350)
                && valid_window()
                && probe_target_mac(target).is_ok_and(|check| !check.is_sensitive)
                && valid_window();
            if !submit || macos_native::press_return(target.process).is_err() {
                if track {
                    let _ = job.tx.send(Event::Delivered(Previous::macos(target, delivered)));
                }
                let _ = job.tx.send(Event::AutoEnterFailed);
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
