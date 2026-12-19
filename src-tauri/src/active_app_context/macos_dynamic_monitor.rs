//! 动态上下文的 macOS 采集（对齐 Windows `dynamic_monitor.rs`）。
//! 听写期间通过轻量 Quartz 状态轮询观察用户的操作：
//! - 前台窗口切换（`NSWorkspace` / 窗口 ID 变化）
//! - 拖选 / 双击 / Shift 选区变化（被动 `AXUIElement` 读选区）
//! - 鼠标停顿 / 绕圈指向（优先 `AXUIElementCopyElementAtPosition` 读行/控件，读不到时按需局部 Vision OCR）
//! 听写结束或取消时立即停止观察并清理后台读取。
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::dynamic::{
    phrase_around, phrase_at, pointed_block, DynamicEntry, DynamicKind, PointerGesture,
    PointerTracker, POINTER_REGION,
};
use super::macos::MacActiveAppContextProvider;
use super::model::{
    ActivationTarget, ActiveAppContextExtractionMethod, CaptureOptions, CaptureStatus,
};
use super::ActiveAppContextProvider;
use crate::macos_native::{self, MacAccessibilityBounds, MacPointerElement};
use crate::providers::capabilities::OcrProvider;

const TICK: Duration = Duration::from_millis(33);
/// 每隔几个采样周期检查一次前台窗口（约 100ms）。
const FOREGROUND_EVERY: u32 = 3;
/// 切到新窗口后等渲染稳定再读。
const SWITCH_SETTLE: Duration = Duration::from_millis(400);
/// 松开鼠标或 Shift 后等选区稳定再读。
const SELECTION_SETTLE: Duration = Duration::from_millis(150);
/// 拖动超过这么多点才算拖选。
const DRAG_MIN: i32 = 8;
/// 一次听写最多补读几次窗口切换、几次鼠标指向与几次选区。
const MAX_SNAPSHOTS: usize = 5;
const MAX_POINTERS: usize = 8;
const MAX_SELECTIONS: usize = 8;
const POINTER_OCR_TIMEOUT: Duration = Duration::from_millis(1500);
/// 听写结束时最多再等这么久，让正在读的那一次赶上。
const FINISH_WAIT: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointSource {
    Text,
    Control,
    Ocr,
}

pub(crate) struct DynamicMonitor {
    shared: Arc<Shared>,
}

impl Drop for DynamicMonitor {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.closed.store(true, Ordering::Release);
    }
}

struct Shared {
    started: Instant,
    /// 不再观察用户操作。
    stop: AtomicBool,
    /// 不再收新结果，正在读的也中止。
    closed: Arc<AtomicBool>,
    entries: Mutex<Vec<DynamicEntry>>,
    /// 识别文字的进度：（毫秒数，已识别的字数）。
    spoken: Mutex<Vec<(u64, usize)>>,
    busy: AtomicUsize,
    blocked_apps: Vec<String>,
    snapshots: AtomicUsize,
    pointers: AtomicUsize,
    selections: AtomicUsize,
    snapshot_slot: Arc<AtomicBool>,
    selection_slot: Arc<AtomicBool>,
    pointer_slot: Arc<AtomicBool>,
}

impl Shared {
    fn watching(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire)
    }

    fn record(&self, at_ms: u64, kind: DynamicKind) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut entries) = self.entries.lock() {
            entries.push(DynamicEntry { at_ms, kind });
        }
    }

    /// 和上一条同类记录内容相同时不再记。
    fn record_new(&self, at_ms: u64, kind: DynamicKind) {
        let repeated = self.entries.lock().is_ok_and(|entries| {
            entries
                .iter()
                .rev()
                .find(|entry| std::mem::discriminant(&entry.kind) == std::mem::discriminant(&kind))
                .is_some_and(|entry| entry.kind == kind)
        });
        if !repeated {
            self.record(at_ms, kind);
        }
    }

    fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// 在后台线程里跑一件读取任务；`slot` 为真表示同类任务正在跑，这次跳过。
    fn spawn(
        self: &Arc<Self>,
        slot: &Arc<AtomicBool>,
        job: impl FnOnce(&Shared) + Send + 'static,
    ) -> bool {
        if slot.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.busy.fetch_add(1, Ordering::AcqRel);
        let release = {
            let (shared, slot) = (Arc::clone(self), Arc::clone(slot));
            move || {
                shared.busy.fetch_sub(1, Ordering::AcqRel);
                slot.store(false, Ordering::Release);
            }
        };
        let shared = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("dynamic-context-read".into())
            .spawn({
                let release = release.clone();
                move || {
                    job(&shared);
                    release();
                }
            });
        if spawned.is_err() {
            release();
            return false;
        }
        true
    }

    fn spawn_limited(
        self: &Arc<Self>,
        slot: &Arc<AtomicBool>,
        count: &AtomicUsize,
        limit: usize,
        job: impl FnOnce(&Shared) + Send + 'static,
    ) -> bool {
        if count.load(Ordering::Acquire) >= limit {
            return false;
        }
        let started = self.spawn(slot, job);
        if started {
            count.fetch_add(1, Ordering::AcqRel);
        }
        started
    }

    fn snapshot(self: &Arc<Self>, target: ActivationTarget, switched: bool) -> bool {
        self.spawn_limited(
            &self.snapshot_slot,
            &self.snapshots,
            MAX_SNAPSHOTS,
            move |shared| read_window(shared, target, switched),
        )
    }
}

impl DynamicMonitor {
    pub(crate) fn start(target: ActivationTarget, blocked_apps: Vec<String>) -> Self {
        let shared = Arc::new(Shared {
            started: Instant::now(),
            stop: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
            entries: Mutex::new(Vec::new()),
            spoken: Mutex::new(Vec::new()),
            busy: AtomicUsize::new(0),
            blocked_apps,
            snapshots: AtomicUsize::new(0),
            pointers: AtomicUsize::new(0),
            selections: AtomicUsize::new(0),
            snapshot_slot: Arc::new(AtomicBool::new(false)),
            selection_slot: Arc::new(AtomicBool::new(false)),
            pointer_slot: Arc::new(AtomicBool::new(false)),
        });
        let worker_shared = Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("dynamic-context-input".into())
            .spawn(move || watch_input(worker_shared, target));
        Self { shared }
    }

    /// 不再观察用户操作；已经在读的照常读完。
    pub(crate) fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
    }

    /// 置位后不再收新结果，正在读的也中止：用户取消听写时用。
    pub(crate) fn closed(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shared.closed)
    }

    /// 停止观察后的字数不再记：那是收尾时的重新识别，时间不是说话的时间。
    pub(crate) fn note_transcript(&self, chars: usize) {
        if !self.shared.watching() {
            return;
        }
        let at_ms = self.shared.elapsed_ms();
        if let Ok(mut spoken) = self.shared.spoken.lock() {
            if spoken.last().is_none_or(|(_, last)| *last != chars) {
                spoken.push((at_ms, chars));
            }
        }
    }

    /// 到目前为止记下的操作。
    pub(crate) fn entries(&self) -> Vec<DynamicEntry> {
        self.shared
            .entries
            .lock()
            .map(|entries| entries.clone())
            .unwrap_or_default()
    }

    /// 停止观察，给正在读的那一次一点时间赶上，再返回全部记录和识别进度。
    pub(crate) async fn finish(self) -> (Vec<DynamicEntry>, Vec<(u64, usize)>) {
        self.shared.stop.store(true, Ordering::Release);
        let deadline = Instant::now() + FINISH_WAIT;
        while self.shared.busy.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.shared.closed.store(true, Ordering::Release);
        let spoken = self
            .shared
            .spoken
            .lock()
            .map(|spoken| spoken.clone())
            .unwrap_or_default();
        (self.entries(), spoken)
    }
}

fn watch_input(shared: Arc<Shared>, initial: ActivationTarget) {
    let mut current = initial;
    let initial_pos = macos_native::input_state()
        .map(|state| (state.x.round() as i32, state.y.round() as i32))
        .unwrap_or_default();
    let mut tracker = PointerTracker::new(initial_pos);
    let mut switch_due: Option<Instant> = None;
    let mut left_down: Option<(i32, i32)> = None;
    let mut last_click = Instant::now() - Duration::from_secs(10);
    let mut shift_down = false;
    let mut selection_due: Option<Instant> = None;
    let mut tick = 0u32;

    while shared.watching() {
        std::thread::sleep(TICK);
        if !shared.watching() {
            break;
        }
        tick = tick.wrapping_add(1);
        let now = Instant::now();
        let at_ms = shared.elapsed_ms();

        if let Some(state) = macos_native::input_state() {
            let point = (state.x.round() as i32, state.y.round() as i32);
            let double_click = Duration::from_millis(state.double_click_ms.clamp(150.0, 2000.0) as u64);

            if let Some((pointed, gesture)) = tracker.push(at_ms, point.0, point.1) {
                shared.spawn_limited(
                    &shared.pointer_slot,
                    &shared.pointers,
                    MAX_POINTERS,
                    move |shared| read_pointer(shared, at_ms, pointed, gesture),
                );
            }

            match (left_down, state.left_down) {
                (None, true) => left_down = Some(point),
                (Some(start), false) => {
                    left_down = None;
                    let dragged =
                        (point.0 - start.0).abs().max((point.1 - start.1).abs()) > DRAG_MIN;
                    if dragged || now - last_click < double_click {
                        selection_due = Some(now + SELECTION_SETTLE);
                    }
                    last_click = now;
                }
                _ => {}
            }

            if shift_down && !state.shift_down {
                selection_due = Some(now + SELECTION_SETTLE);
            }
            shift_down = state.shift_down;
        }

        if selection_due.is_some_and(|due| now >= due) {
            selection_due = None;
            if let Some(target) = super::macos::activation_target() {
                if !super::macos::is_blocked_target(target, &shared.blocked_apps) {
                    shared.spawn_limited(
                        &shared.selection_slot,
                        &shared.selections,
                        MAX_SELECTIONS,
                        move |shared| read_selection(shared, target),
                    );
                }
            }
        }

        if tick % FOREGROUND_EVERY == 0 {
            if let Some(target) = super::macos::activation_target() {
                if target.window_handle != current.window_handle
                    || target.process_id != current.process_id
                {
                    current = target;
                    switch_due = Some(now + SWITCH_SETTLE);
                }
            }
        }

        if switch_due.is_some_and(|due| now >= due) {
            if super::macos::is_blocked_target(current, &shared.blocked_apps) {
                switch_due = None;
            } else if shared.snapshot(current, true) {
                switch_due = None;
            }
        }
    }
}

fn read_window(shared: &Shared, target: ActivationTarget, switched: bool) {
    let at_ms = shared.elapsed_ms();
    let options = CaptureOptions::for_context(OcrProvider::default_local());
    let ocr_options = options.as_ocr(OcrProvider::default_local());
    let context =
        MacActiveAppContextProvider.capture(target, &shared.blocked_apps, options, &shared.closed);
    // 先读 AX 原生文字，不足阈值时再按需调用本地 Vision OCR 补全；无录屏权限时保留原生结果。
    let context = match context.needs_ocr_supplement() && !shared.closed.load(Ordering::Acquire) {
        true => {
            let ocr = MacActiveAppContextProvider.capture(
                target,
                &shared.blocked_apps,
                ocr_options,
                &shared.closed,
            );
            context.with_ocr(&ocr)
        }
        false => context,
    };
    if context.status != CaptureStatus::Captured {
        return;
    }
    shared.record(
        at_ms,
        DynamicKind::Window {
            switched,
            app_name: context.app_name.clone(),
            window_title: context.window_title.clone(),
            lines: context.text_lines(),
        },
    );
}

fn read_selection(shared: &Shared, target: ActivationTarget) {
    let at_ms = shared.elapsed_ms();
    let mut options = CaptureOptions::for_method(
        ActiveAppContextExtractionMethod::NativeText,
        OcrProvider::default_local(),
    );
    options.selection_only = true;
    let context =
        MacActiveAppContextProvider.capture(target, &shared.blocked_apps, options, &shared.closed);
    if let Some(text) = context
        .selected_text
        .filter(|text| context.status == CaptureStatus::Captured && !text.trim().is_empty())
    {
        shared.record_new(at_ms, DynamicKind::Selection { text });
    }
}

fn read_pointer(shared: &Shared, at_ms: u64, point: (i32, i32), gesture: PointerGesture) {
    if let Some((text, source)) = pointed_text(point, &shared.blocked_apps, &shared.closed) {
        let redacted = super::redact::redact_sensitive_text(&text);
        let action = match gesture {
            PointerGesture::Dwell => "停留",
            PointerGesture::Circle => "绕圈",
        };
        crate::development_debug_log(
            "dynamic-context",
            format_args!("macOS 鼠标指向（{source:?}/{action}）：{redacted}"),
        );
        shared.record_new(
            at_ms,
            DynamicKind::Pointer {
                text,
                exact: source != PointSource::Ocr,
                intentional: gesture == PointerGesture::Circle,
            },
        );
    }
}

fn should_skip_pointer_element(element: &MacPointerElement) -> bool {
    element.secure || element.source == "focusedInput"
}

fn pointed_text(
    (x, y): (i32, i32),
    blocked_apps: &[String],
    closed: &Arc<AtomicBool>,
) -> Option<(String, PointSource)> {
    let window = macos_native::window_at_point(x as f64, y as f64).ok()?;
    if super::model::is_blocked_app_identity_with_bundle(
        &window.process_name,
        &window.app_name,
        window.bundle_id.as_deref(),
        blocked_apps,
    ) {
        return None;
    }
    if macos_native::focused_input_is_secure(window.process_id).unwrap_or(true)
        || closed.load(Ordering::Acquire)
    {
        return None;
    }

    let mut leaf_rect: Option<MacAccessibilityBounds> = None;
    if let Ok(element) = macos_native::pointer_element(x as f64, y as f64, window.process_id) {
        if should_skip_pointer_element(&element) {
            return None;
        }
        leaf_rect = element.rect.clone();
        if let Some(found) = resolve_pointer_element(&element, x as f64) {
            return Some(found);
        }
    }

    if closed.load(Ordering::Acquire) {
        return None;
    }
    // 只有已授予屏幕录制权限时才走局部 Vision OCR，避免静默失败或触发系统弹窗。
    let permissions = macos_native::context_ocr_permissions(false);
    if !permissions.screen_recording {
        return None;
    }
    ocr_pointed_text(window.window_id, (x as f64, y as f64), leaf_rect.as_ref(), closed)
        .map(|text| (text, PointSource::Ocr))
}

fn resolve_pointer_element(
    element: &MacPointerElement,
    cursor_x: f64,
) -> Option<(String, PointSource)> {
    match element.source.as_str() {
        "text" => {
            let line = element.line.as_deref()?;
            let utf16_offset = element.offset.unwrap_or(0);
            let char_index = utf16_offset_to_char_index(line, utf16_offset);
            phrase_around(line, char_index).map(|phrase| (phrase, PointSource::Text))
        }
        "control" => {
            let text = element.text.as_deref()?.trim();
            let ratio = element
                .rect
                .as_ref()
                .filter(|rect| rect.width > 1.0)
                .map(|rect| ((cursor_x - rect.x) / rect.width).clamp(0.0, 1.0) as f32)
                .unwrap_or(0.5);
            phrase_at(text, ratio).map(|phrase| (phrase, PointSource::Control))
        }
        _ => None,
    }
}

fn utf16_offset_to_char_index(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0usize;
    let mut last_index = 0usize;
    for (char_index, ch) in text.chars().enumerate() {
        last_index = char_index;
        let next_units = units + ch.len_utf16();
        if utf16_offset < next_units {
            return char_index;
        }
        units = next_units;
    }
    last_index
}

fn compute_pointer_crop_rect(
    (x, y): (f64, f64),
    within: Option<&MacAccessibilityBounds>,
) -> (f64, f64, f64, f64) {
    let half_w = POINTER_REGION.0 as f64 / 2.0;
    let half_h = POINTER_REGION.1 as f64 / 2.0;
    let mut left = x - half_w;
    let mut top = y - half_h;
    let mut right = x + half_w;
    let mut bottom = y + half_h;
    // 元素太小（只罩住一两个字）时不裁切，免得局部截图认不出字。
    if let Some(rect) = within.filter(|rect| rect.width >= 40.0 && rect.height >= 16.0) {
        let clamped_left = left.max(rect.x);
        let clamped_top = top.max(rect.y);
        let clamped_right = right.min(rect.x + rect.width);
        let clamped_bottom = bottom.min(rect.y + rect.height);
        if clamped_right - clamped_left >= 20.0 && clamped_bottom - clamped_top >= 12.0 {
            left = clamped_left;
            top = clamped_top;
            right = clamped_right;
            bottom = clamped_bottom;
        }
    }
    (left, top, (right - left).max(2.0), (bottom - top).max(2.0))
}

fn ocr_pointed_text(
    window_id: u32,
    (x, y): (f64, f64),
    within: Option<&MacAccessibilityBounds>,
    closed: &Arc<AtomicBool>,
) -> Option<String> {
    if window_id == 0 || closed.load(Ordering::Acquire) {
        return None;
    }
    let (left, top, width, height) = compute_pointer_crop_rect((x, y), within);
    let capture =
        macos_native::capture_window_region(window_id, left, top, width, height).ok()?;
    if closed.load(Ordering::Acquire) || capture.rect.width < 2.0 || capture.rect.height < 2.0 {
        return None;
    }
    let blocks =
        super::macos::recognize_region_ocr(&capture.png, Instant::now() + POINTER_OCR_TIMEOUT)
            .ok()?;
    if closed.load(Ordering::Acquire) {
        return None;
    }
    let at = (
        ((x - capture.rect.x) / capture.rect.width) as f32,
        ((y - capture.rect.y) / capture.rect.height) as f32,
    );
    let size = (capture.rect.width as f32, capture.rect.height as f32);
    pointed_block(&blocks, at, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offset_maps_surrogate_pairs_to_char_indices() {
        let line = "🔥配置项，导出设置";
        // '🔥' 占 2 个 UTF-16 单元，'配' 位于 UTF-16 偏移 2、字符索引 1。
        assert_eq!(utf16_offset_to_char_index(line, 0), 0);
        assert_eq!(utf16_offset_to_char_index(line, 1), 0);
        assert_eq!(utf16_offset_to_char_index(line, 2), 1);
        assert_eq!(utf16_offset_to_char_index(line, 6), 5);
    }

    #[test]
    fn pointer_element_extracts_exact_phrase_for_text_and_control() {
        let line = "核实:segment-map 免费，segment-edit 每张";
        let utf16_offset: usize = line
            .chars()
            .take_while(|c| *c != '每')
            .map(char::len_utf16)
            .sum();
        let text_el = MacPointerElement {
            secure: false,
            source: "text".into(),
            line: Some(line.into()),
            offset: Some(utf16_offset),
            text: None,
            rect: None,
        };
        let (phrase, source) = resolve_pointer_element(&text_el, 100.0).unwrap();
        assert_eq!(source, PointSource::Text);
        assert_eq!(phrase, "segment-edit 每张");

        let ctrl_el = MacPointerElement {
            secure: false,
            source: "control".into(),
            line: None,
            offset: None,
            text: Some("导出设置".into()),
            rect: Some(MacAccessibilityBounds {
                x: 80.0,
                y: 20.0,
                width: 100.0,
                height: 28.0,
            }),
        };
        let (phrase, source) = resolve_pointer_element(&ctrl_el, 120.0).unwrap();
        assert_eq!(source, PointSource::Control);
        assert_eq!(phrase, "导出设置");

        let focused_input = MacPointerElement {
            secure: false,
            source: "focusedInput".into(),
            line: None,
            offset: None,
            text: None,
            rect: None,
        };
        assert!(should_skip_pointer_element(&focused_input));
        assert!(!should_skip_pointer_element(&ctrl_el));
    }

    #[test]
    fn pointer_crop_rect_clamps_to_meaningful_element_bounds() {
        let element = MacAccessibilityBounds {
            x: 100.0,
            y: 200.0,
            width: 300.0,
            height: 40.0,
        };
        let (left, top, width, height) = compute_pointer_crop_rect((250.0, 220.0), Some(&element));
        assert_eq!((left, top, width, height), (100.0, 200.0, 300.0, 40.0));

        // 元素太窄太矮时回退整条区域。
        let tiny = MacAccessibilityBounds {
            x: 245.0,
            y: 215.0,
            width: 10.0,
            height: 10.0,
        };
        let (_, _, width, height) = compute_pointer_crop_rect((250.0, 220.0), Some(&tiny));
        assert_eq!((width, height), (POINTER_REGION.0 as f64, POINTER_REGION.1 as f64));
    }
}
