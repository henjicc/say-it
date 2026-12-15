use base64::Engine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use super::model::{
    ActivationTarget, ActiveAppContextExtractionMethod, AppIdentity, CaptureOptions, CaptureStatus,
    CapturedActiveAppContext, ContextSource, OcrTextBlock, DEFAULT_MAX_CAPTURE_SIDE,
};
use super::normalize::{enforce_selection_budget, enforce_total_budget};
use super::ActiveAppContextProvider;
use crate::providers::capabilities::OcrProvider;

pub(crate) struct MacActiveAppContextProvider;

pub(crate) struct PreparedOcrCapture {
    context: CapturedActiveAppContext,
    png: Option<Vec<u8>>,
    ocr_provider: OcrProvider,
    max_chars: usize,
}

impl PreparedOcrCapture {
    pub(crate) fn without_image(
        context: CapturedActiveAppContext,
        ocr_provider: OcrProvider,
        max_chars: usize,
    ) -> Self {
        Self {
            context,
            png: None,
            ocr_provider,
            max_chars,
        }
    }

    pub(crate) fn has_image(&self) -> bool {
        self.png.is_some()
    }

    pub(crate) fn context_for_fallback(&self) -> CapturedActiveAppContext {
        self.context.clone()
    }

    pub(crate) fn into_context(self) -> CapturedActiveAppContext {
        self.context
    }
}

pub(crate) fn activation_target() -> Option<ActivationTarget> {
    let info = crate::macos_native::frontmost_window().ok()?;
    let cursor_position = crate::macos_native::input_state()
        .map(|state| (state.x.round() as i32, state.y.round() as i32));
    Some(ActivationTarget {
        window_handle: info.window_id as isize,
        process_id: info.process_id,
        cursor_position,
    })
}

pub(crate) fn activate_target(target: ActivationTarget) -> Result<(), String> {
    crate::macos_native::activate_application(target.process_id)
}

pub(crate) fn focused_target_editability(target: ActivationTarget) -> Result<Option<bool>, String> {
    crate::macos_native::focused_input_is_editable(target.process_id)
}

pub(crate) fn rapid_click_input_verdict(
    process_id: u32,
    position: (i32, i32),
) -> super::InputHitEditability {
    match crate::macos_native::rapid_click_input_verdict(process_id, position) {
        Ok(Some(true)) => super::InputHitEditability::Editable,
        Ok(Some(false)) => super::InputHitEditability::NotEditable,
        Ok(None) | Err(_) => super::InputHitEditability::Unknown,
    }
}

pub(crate) fn app_identity(target: ActivationTarget) -> Option<AppIdentity> {
    let info =
        crate::macos_native::window_info(target.window_handle as u32, target.process_id).ok()?;
    Some(AppIdentity {
        process_name: info.process_name,
        app_name: info.app_name,
        window_title: info.window_title,
    })
}

pub(crate) fn list_running_apps() -> Vec<AppIdentity> {
    crate::macos_native::running_apps()
        .unwrap_or_default()
        .into_iter()
        .map(|info| AppIdentity {
            process_name: info.process_name,
            app_name: info.app_name,
            window_title: info.window_title,
        })
        .collect()
}

pub(crate) fn baseline_context(
    target: ActivationTarget,
    blocked_apps: &[String],
    method: ActiveAppContextExtractionMethod,
) -> CapturedActiveAppContext {
    let info = crate::macos_native::window_info(target.window_handle as u32, target.process_id).ok();
    let (process_name, app_name, bundle_id, window_title) = match info {
        Some(info) => (
            info.process_name,
            info.app_name,
            info.bundle_id,
            info.window_title,
        ),
        None => (String::new(), String::new(), None, None),
    };
    let mut context = CapturedActiveAppContext {
        capture_method: method,
        app_name,
        process_name,
        process_id: target.process_id,
        window_title,
        ..Default::default()
    };
    if super::model::is_blocked_app_identity_with_bundle(
        &context.process_name,
        &context.app_name,
        bundle_id.as_deref(),
        blocked_apps,
    ) {
        context.status = CaptureStatus::Blocked;
    }
    context
}

pub(super) fn is_blocked_target(target: ActivationTarget, blocked_apps: &[String]) -> bool {
    baseline_context(target, blocked_apps, ActiveAppContextExtractionMethod::NativeText).status
        == CaptureStatus::Blocked
}

fn screenshot_cursor_point(target: ActivationTarget) -> Option<((f64, f64), bool)> {
    if let Some(state) = crate::macos_native::input_state() {
        let over_own_window = crate::macos_native::window_at_point(state.x, state.y)
            .ok()
            .is_some_and(|info| info.process_id == std::process::id());
        if !over_own_window {
            return Some(((state.x, state.y), true));
        }
    }
    target
        .cursor_position
        .map(|(x, y)| ((x as f64, y as f64), false))
}

/// 捕获目标窗口截图并编码为 `data:image/png;base64,...`，供支持多模态视觉的智能助手看屏使用。
/// 严格遵守黑名单与受保护输入框拦截规则；当光标位于目标窗口内时，合成高亮圆底与鼠标光标。
pub(crate) fn capture_window_screenshot_data_url(
    target: ActivationTarget,
    blocked_apps: &[String],
    max_side: u32,
) -> Result<Option<String>, String> {
    if target.window_handle == 0 {
        return Ok(None);
    }
    let context = baseline_context(target, blocked_apps, ActiveAppContextExtractionMethod::Ocr);
    if context.status == CaptureStatus::Blocked {
        return Ok(None);
    }
    if crate::macos_native::focused_input_is_secure(target.process_id)? {
        return Ok(None);
    }
    let cursor = screenshot_cursor_point(target);
    let bounds = crate::macos_native::window_bounds(target.window_handle as u32);
    let capture = crate::macos_native::capture_window(target.window_handle as u32, max_side)?;
    let mut png = capture.png;
    if let (Some((cursor_pt, is_live)), Some(bounds)) = (cursor, bounds) {
        if let Some((img_x, img_y)) = super::cursor_overlay::map_cursor_to_image(
            cursor_pt,
            bounds.x,
            bounds.y,
            bounds.width,
            bounds.height,
            capture.width,
            capture.height,
        ) {
            if let Ok(decoded) =
                image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            {
                let mut rgba = decoded.into_rgba8();
                super::cursor_overlay::draw_cursor_highlight_backdrop(&mut rgba, img_x, img_y);
                if is_live && crate::macos_native::cursor_is_ibeam() {
                    super::cursor_overlay::draw_ibeam_cursor(&mut rgba, img_x, img_y);
                } else {
                    super::cursor_overlay::draw_arrow_cursor(&mut rgba, img_x, img_y);
                }
                let mut encoded = Vec::new();
                let encoder = image::codecs::png::PngEncoder::new_with_quality(
                    &mut encoded,
                    image::codecs::png::CompressionType::Fast,
                    image::codecs::png::FilterType::Adaptive,
                );
                if image::DynamicImage::ImageRgba8(rgba)
                    .write_with_encoder(encoder)
                    .is_ok()
                {
                    png = encoded;
                }
            }
        }
    }
    Ok(Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    )))
}

impl ActiveAppContextProvider for MacActiveAppContextProvider {
    fn capture(
        &self,
        target: ActivationTarget,
        blocked_apps: &[String],
        options: CaptureOptions,
        cancelled: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext {
        let started = Instant::now();
        let mut context = baseline_context(target, blocked_apps, options.method);
        if context.status == CaptureStatus::Blocked {
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return context;
        }
        if cancelled.load(Ordering::Acquire) || Instant::now() >= options.deadline {
            context.status = CaptureStatus::TimedOut;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return context;
        }

        context.status = match options.method {
            ActiveAppContextExtractionMethod::NativeText => {
                capture_accessibility_text(&mut context, target, &options)
            }
            ActiveAppContextExtractionMethod::Ocr => {
                capture_ocr(&mut context, target, &options, cancelled)
            }
        };
        if options.selection_only {
            enforce_selection_budget(&mut context, options.max_chars);
        } else {
            enforce_total_budget(&mut context, options.max_chars);
        }
        context.elapsed_ms = started.elapsed().as_millis() as u64;
        context
    }
}

fn capture_accessibility_text(
    context: &mut CapturedActiveAppContext,
    target: ActivationTarget,
    options: &CaptureOptions,
) -> CaptureStatus {
    if let Err(error) = crate::macos_native::prepare_accessibility_permission(false) {
        context.diagnostics.push(error);
        return CaptureStatus::Failed;
    }
    let include_visible_text = !options.selection_only;
    match crate::macos_native::accessibility_context(
        target.process_id,
        options.max_chars,
        include_visible_text,
    ) {
        Ok(value) => {
            if value.secure {
                context
                    .diagnostics
                    .push("焦点位于受保护输入控件，已停止上下文读取。".into());
                return CaptureStatus::Sensitive;
            }
            context.selected_text = value.selected_text;
            context.selection_bounds = value.selection_bounds.map(|bounds| super::ContextBounds {
                x: bounds.x,
                y: bounds.y,
                width: bounds.width,
                height: bounds.height,
            });
            context.selection_editable = value.selection_editable;
            context.focused_text = value.focused_text;
            context.caret_context = value.caret_context;
            context.visible_text = value.visible_text;
            if options.selection_only {
                return if context
                    .selected_text
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty())
                {
                    context.source = Some(ContextSource::Accessibility);
                    CaptureStatus::Captured
                } else {
                    CaptureStatus::Empty
                };
            }
            if context.selected_text.is_some()
                || context.focused_text.is_some()
                || context.caret_context.is_some()
                || !context.visible_text.is_empty()
            {
                context.source = Some(ContextSource::Accessibility);
                CaptureStatus::Captured
            } else if context
                .use_metadata_fallback("当前焦点控件没有暴露可读文本，仅使用应用与窗口信息。")
            {
                CaptureStatus::Captured
            } else {
                CaptureStatus::Empty
            }
        }
        Err(error) => {
            context.diagnostics.push(error);
            if options.selection_only {
                CaptureStatus::Failed
            } else if context.use_metadata_fallback("辅助功能文本读取失败，仅使用应用与窗口信息。")
            {
                CaptureStatus::Captured
            } else {
                CaptureStatus::Failed
            }
        }
    }
}

pub(crate) fn prepare_ocr_capture(
    target: ActivationTarget,
    blocked_apps: &[String],
    options: CaptureOptions,
    cancelled: &Arc<AtomicBool>,
) -> PreparedOcrCapture {
    let started = Instant::now();
    let mut context = baseline_context(target, blocked_apps, ActiveAppContextExtractionMethod::Ocr);
    if context.status == CaptureStatus::Blocked {
        context.elapsed_ms = started.elapsed().as_millis() as u64;
        return PreparedOcrCapture::without_image(context, options.ocr_provider, options.max_chars);
    }
    if cancelled.load(Ordering::Acquire) || Instant::now() >= options.deadline {
        context.status = CaptureStatus::TimedOut;
        context.elapsed_ms = started.elapsed().as_millis() as u64;
        return PreparedOcrCapture::without_image(context, options.ocr_provider, options.max_chars);
    }
    if let Err(error) = crate::macos_native::prepare_context_ocr_permissions(false) {
        context.diagnostics.push(error);
        context.status = CaptureStatus::Failed;
        context.elapsed_ms = started.elapsed().as_millis() as u64;
        return PreparedOcrCapture::without_image(context, options.ocr_provider, options.max_chars);
    }
    match crate::macos_native::focused_input_is_secure(target.process_id) {
        Ok(true) => {
            context
                .diagnostics
                .push("焦点位于受保护输入控件，已停止上下文读取。".into());
            context.status = CaptureStatus::Sensitive;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return PreparedOcrCapture::without_image(
                context,
                options.ocr_provider,
                options.max_chars,
            );
        }
        Err(error) => {
            context.diagnostics.push(error);
            context.status = CaptureStatus::Failed;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return PreparedOcrCapture::without_image(
                context,
                options.ocr_provider,
                options.max_chars,
            );
        }
        Ok(false) => {}
    }

    let capture_started = Instant::now();
    let max_side = options
        .max_capture_side_override
        .unwrap_or(DEFAULT_MAX_CAPTURE_SIDE);
    let capture = match crate::macos_native::capture_window(target.window_handle as u32, max_side) {
        Ok(capture) => capture,
        Err(error) => {
            context.diagnostics.push(error);
            context.status = CaptureStatus::Failed;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return PreparedOcrCapture::without_image(
                context,
                options.ocr_provider,
                options.max_chars,
            );
        }
    };
    context.screenshot_width = capture.width;
    context.screenshot_height = capture.height;
    context.screenshot_elapsed_ms = capture_started.elapsed().as_millis() as u64;
    context.elapsed_ms = started.elapsed().as_millis() as u64;
    PreparedOcrCapture {
        context,
        png: Some(capture.png),
        ocr_provider: options.ocr_provider,
        max_chars: options.max_chars,
    }
}

pub(crate) fn recognize_prepared_ocr(
    mut prepared: PreparedOcrCapture,
    deadline: Instant,
    cancelled: &Arc<AtomicBool>,
) -> CapturedActiveAppContext {
    let started = Instant::now();
    let Some(png) = prepared.png.take() else {
        return prepared.context;
    };
    if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
        prepared.context.status = CaptureStatus::TimedOut;
        prepared
            .context
            .diagnostics
            .push("OCR 提交前已取消或到达截止时间。".into());
        return prepared.context;
    }
    prepared.context.status = recognize_png_into_context(
        &mut prepared.context,
        &prepared.ocr_provider,
        &png,
        deadline,
        cancelled,
    );
    enforce_total_budget(&mut prepared.context, prepared.max_chars);
    prepared.context.elapsed_ms = prepared
        .context
        .elapsed_ms
        .saturating_add(started.elapsed().as_millis() as u64);
    prepared.context
}

fn recognize_png_into_context(
    context: &mut CapturedActiveAppContext,
    ocr_provider: &OcrProvider,
    png: &[u8],
    deadline: Instant,
    cancelled: &Arc<AtomicBool>,
) -> CaptureStatus {
    let ocr_started = Instant::now();
    let provider_description = ocr_provider.description();
    let is_system = matches!(ocr_provider, OcrProvider::System);
    let blocks = match recognize_with_deadline(ocr_provider, png, deadline) {
        Ok(blocks) => blocks,
        Err(error) if !is_system => {
            context.diagnostics.push(format!(
                "{provider_description} 失败，已降级到 macOS 系统 OCR：{error}"
            ));
            match recognize_with_deadline(&OcrProvider::System, png, deadline) {
                Ok(blocks) => blocks,
                Err(fallback_error) => {
                    context
                        .diagnostics
                        .push(format!("macOS 系统 OCR 降级失败：{fallback_error}"));
                    return CaptureStatus::Failed;
                }
            }
        }
        Err(error) => {
            context.diagnostics.push(error);
            return if Instant::now() >= deadline {
                CaptureStatus::TimedOut
            } else {
                CaptureStatus::Failed
            };
        }
    };
    context.ocr_elapsed_ms = ocr_started.elapsed().as_millis() as u64;
    if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
        return CaptureStatus::TimedOut;
    }
    let blocks = super::ocr_layout::finalize_blocks(blocks);
    context.ocr_text = blocks.iter().map(|block| block.text.clone()).collect();
    context.ocr_blocks = blocks;
    if context.ocr_text.is_empty() {
        context
            .diagnostics
            .push("整窗截图成功，但 OCR 没有识别到文字。".into());
        CaptureStatus::Empty
    } else {
        context.source = Some(ContextSource::Ocr);
        CaptureStatus::Captured
    }
}

pub(super) fn recognize_region_ocr(
    png: &[u8],
    deadline: Instant,
) -> Result<Vec<OcrTextBlock>, String> {
    recognize_with_deadline(&OcrProvider::System, png, deadline)
}

fn capture_ocr(
    context: &mut CapturedActiveAppContext,
    target: ActivationTarget,
    options: &CaptureOptions,
    cancelled: &Arc<AtomicBool>,
) -> CaptureStatus {
    if let Err(error) = crate::macos_native::prepare_context_ocr_permissions(false) {
        context.diagnostics.push(error);
        return CaptureStatus::Failed;
    }
    match crate::macos_native::focused_input_is_secure(target.process_id) {
        Ok(true) => {
            context
                .diagnostics
                .push("焦点位于受保护输入控件，已停止上下文读取。".into());
            return CaptureStatus::Sensitive;
        }
        Err(error) => {
            context.diagnostics.push(error);
            return CaptureStatus::Failed;
        }
        Ok(false) => {}
    }
    let capture_started = Instant::now();
    let max_side = options
        .max_capture_side_override
        .unwrap_or(DEFAULT_MAX_CAPTURE_SIDE);
    let capture = match crate::macos_native::capture_window(target.window_handle as u32, max_side) {
        Ok(capture) => capture,
        Err(error) => {
            context.diagnostics.push(error);
            return CaptureStatus::Failed;
        }
    };
    context.screenshot_width = capture.width;
    context.screenshot_height = capture.height;
    context.screenshot_elapsed_ms = capture_started.elapsed().as_millis() as u64;
    if options.debug {
        context.screenshot_data_url = Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&capture.png)
        ));
    }
    if cancelled.load(Ordering::Acquire) || Instant::now() >= options.deadline {
        return CaptureStatus::TimedOut;
    }

    recognize_png_into_context(
        context,
        &options.ocr_provider,
        &capture.png,
        options.deadline,
        cancelled,
    )
}

fn recognize_with_deadline(
    provider: &OcrProvider,
    png: &[u8],
    deadline: Instant,
) -> Result<Vec<OcrTextBlock>, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err("OCR 任务已超时".into());
    }
    tauri::async_runtime::block_on(async {
        tokio::time::timeout(remaining, provider.recognize(png, "activeAppContext"))
            .await
            .map_err(|_| "OCR 任务已超时".to_string())?
    })
}
