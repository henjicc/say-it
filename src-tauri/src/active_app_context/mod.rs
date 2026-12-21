#[cfg(any(windows, target_os = "macos"))]
mod cursor_overlay;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod debug;
mod dynamic;
mod redact;
mod references;
#[cfg(windows)]
mod dynamic_monitor;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_dynamic_monitor;
#[cfg(target_os = "macos")]
use macos_dynamic_monitor as dynamic_monitor;
mod model;
#[cfg(windows)]
mod native_probe;
#[cfg(windows)]
pub(crate) mod pointer_probe;
#[cfg(windows)]
mod uia_point;
mod normalize;
#[cfg(windows)]
mod ocr;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod ocr_layout;
#[cfg(windows)]
mod screen_capture;
#[cfg(not(any(windows, target_os = "macos")))]
mod unsupported;
#[cfg(windows)]
mod windows;

use model::DICTATION_RESOLVE_WAIT;
#[cfg(windows)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tokio::sync::oneshot::error::TryRecvError;

const MAX_CONCURRENT_CAPTURES: usize = 4;

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) use debug::{
    request_debug_capture, reset_debug_capture, set_debug_capture_overrides, DEBUG_STATE_EVENT,
};
pub(crate) use model::{
    is_blocked_app_name, normalized_app_stem, ActivationTarget, ActiveAppContextExtractionMethod,
    ActiveAppContextSummary, AppIdentity, CaptureOptions, CaptureStatus, CapturedActiveAppContext,
    ContextBounds, TargetInjectionCheck, BUILTIN_SENSITIVE_APPS,
};
pub(crate) use redact::redact_sensitive_text;

pub(crate) fn truncate_selection_text(value: &str) -> (String, bool) {
    normalize::truncate_chars(value, model::DEFAULT_MAX_CHARS)
}

/// 判断当前前台窗口是否为截图工具的选区/蒙版窗口（Windows）。
pub(crate) fn foreground_is_screen_capture() -> bool {
    #[cfg(windows)]
    {
        windows::foreground_is_screen_capture()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 捕获目标窗口截图并编码为内联 PNG Data URL（严格遵循黑名单与受保护密码框拦截）。
pub(crate) fn capture_window_screenshot_data_url(
    target: ActivationTarget,
    blocked_apps: &[String],
    max_side: u32,
) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        windows::capture_window_screenshot_data_url(target, blocked_apps, max_side)
    }
    #[cfg(target_os = "macos")]
    {
        macos::capture_window_screenshot_data_url(target, blocked_apps, max_side)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (target, blocked_apps, max_side);
        Ok(None)
    }
}

/// 面向内置输入法的同步轻量上下文采样入口：复用现有平台探针、黑名单与密码框拦截，
/// 始终仅使用本地 OCR（绝不调用收费云端 OCR），不改变语音听写采样链路。
pub(crate) fn capture_for_ime_context(
    target: ActivationTarget,
    blocked_apps: &[String],
    method: ActiveAppContextExtractionMethod,
    cancelled: &Arc<AtomicBool>,
) -> CapturedActiveAppContext {
    let options = CaptureOptions::for_method(
        method,
        crate::providers::capabilities::OcrProvider::default_local(),
    );
    #[cfg(windows)]
    {
        windows::WindowsActiveAppContextProvider.capture(target, blocked_apps, options, cancelled)
    }
    #[cfg(target_os = "macos")]
    {
        macos::MacActiveAppContextProvider.capture(target, blocked_apps, options, cancelled)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        unsupported::UnsupportedActiveAppContextProvider.capture(
            target,
            blocked_apps,
            options,
            cancelled,
        )
    }
}

pub(crate) trait ActiveAppContextProvider: Send + Sync + 'static {
    fn capture(
        &self,
        target: ActivationTarget,
        blocked_apps: &[String],
        options: CaptureOptions,
        cancelled: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext;
}

struct CaptureRequest {
    target: ActivationTarget,
    blocked_apps: Vec<String>,
    options: CaptureOptions,
    cancelled: Arc<AtomicBool>,
    reply: oneshot::Sender<CapturedActiveAppContext>,
    supplement: Supplement,
}

/// 软件提供的文字不够时，读完之后要不要接着截图识别补上（见 `needs_ocr_supplement`）。
enum Supplement {
    No,
    /// 补完合在一起再交出结果（调试窗口：要看到和听写一样的内容，不赶时间）。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    Merged(crate::providers::capabilities::OcrProvider),
    /// 先交出软件文字，截图识别的结果另走一个通道：听写结束时识别还没完也不耽误已读到的文字。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    Separate(crate::providers::capabilities::OcrProvider, oneshot::Sender<CapturedActiveAppContext>),
}

pub(crate) struct ContextCaptureHandle {
    started: std::time::Instant,
    deadline: std::time::Instant,
    receiver: Option<oneshot::Receiver<CapturedActiveAppContext>>,
    /// 听写过程中先取到的结果；正式解析直接用它，保证与边说边整理时看到的一致。
    ready: Option<CapturedActiveAppContext>,
    cancelled: Arc<AtomicBool>,
    /// 正文读取在独立线程/进程中执行，超时不能抹去已同步获得的窗口元信息。
    fallback: CapturedActiveAppContext,
    /// 软件文字不够时另行截图识别的结果（`Supplement::Separate`）。
    ocr: Option<oneshot::Receiver<CapturedActiveAppContext>>,
    ocr_ready: Option<CapturedActiveAppContext>,
}

impl ContextCaptureHandle {
    /// 结果已经到达时取出并留在句柄里；还没到时返回 `None`，不等待。截图识别的补充已经到了就合进去。
    fn ready(&mut self) -> Option<CapturedActiveAppContext> {
        if self.ready.is_none() {
            self.ready = self.receiver.as_mut().and_then(|receiver| receiver.try_recv().ok());
        }
        if self.ocr_ready.is_none() {
            self.ocr_ready = self.ocr.as_mut().and_then(|receiver| receiver.try_recv().ok());
        }
        let ready = self.ready.clone()?;
        Some(match &self.ocr_ready {
            Some(ocr) => ready.with_ocr(ocr),
            None => ready,
        })
    }
}

#[derive(Clone)]
pub(crate) struct ContextCaptureCancellation {
    capture_cancelled: Arc<AtomicBool>,
    /// 动态上下文的采集，开了才有。
    monitor_closed: Option<Arc<AtomicBool>>,
    session_cancelled: Arc<AtomicBool>,
}

impl ContextCaptureCancellation {
    pub(crate) fn cancel(&self) {
        self.session_cancelled.store(true, Ordering::Release);
        self.capture_cancelled.store(true, Ordering::Release);
        if let Some(closed) = &self.monitor_closed {
            closed.store(true, Ordering::Release);
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.session_cancelled.load(Ordering::Acquire)
    }
}

pub(crate) struct DictationContextCaptureHandle {
    initial: InitialCapture,
    /// 开了动态上下文时，说话过程中跟着用户的操作补充，见 `dynamic.rs`。
    #[cfg(any(windows, target_os = "macos"))]
    monitor: Option<dynamic_monitor::DynamicMonitor>,
}

/// 听写开头那一次读取。
enum InitialCapture {
    Eager(ContextCaptureHandle),
    /// 插件 OCR 可能按次收费：先读软件文字，不够时才在听写结束、确定要做智能处理后提交识别。
    #[cfg(any(windows, target_os = "macos"))]
    DeferredOcr(ContextCaptureHandle, DeferredOcrCaptureHandle),
}

impl DictationContextCaptureHandle {
    /// 已经读到的上下文，按正式整理时的格式给出；还没读到，或要到听写结束才识别（延迟 OCR）时为 `None`。
    pub(crate) fn ready_for_prompt(&mut self) -> Option<String> {
        let context = match &mut self.initial {
            InitialCapture::Eager(handle) => handle.ready()?,
            #[cfg(any(windows, target_os = "macos"))]
            InitialCapture::DeferredOcr(handle, _) => handle.ready()?,
        };
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(monitor) = &self.monitor {
            return Some(context.format_with_dynamic(&monitor.entries()));
        }
        Some(context.format_for_prompt())
    }

    /// 识别文字更新时记下已识别的字数，用来估计每个字是什么时候说的。没开动态上下文时什么也不做。
    pub(crate) fn note_transcript(&self, chars: usize) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(monitor) = &self.monitor {
            monitor.note_transcript(chars);
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = chars;
    }

    /// 录音停了就不再观察用户的操作：收尾这段时间里切换窗口、移动鼠标不是说话时做的。
    pub(crate) fn stop_watching(&self) {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(monitor) = &self.monitor {
            monitor.stop();
        }
    }

    pub(crate) fn cancellation(&self) -> ContextCaptureCancellation {
        let cancelled = match &self.initial {
            InitialCapture::Eager(handle) => Arc::clone(&handle.cancelled),
            #[cfg(any(windows, target_os = "macos"))]
            InitialCapture::DeferredOcr(_, handle) => Arc::clone(&handle.cancelled),
        };
        #[cfg(any(windows, target_os = "macos"))]
        let monitor_closed = self.monitor.as_ref().map(dynamic_monitor::DynamicMonitor::closed);
        #[cfg(not(any(windows, target_os = "macos")))]
        let monitor_closed = None;
        ContextCaptureCancellation {
            capture_cancelled: cancelled,
            monitor_closed,
            session_cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[cfg(windows)]
type PlatformPreparedOcrCapture = windows::PreparedOcrCapture;
#[cfg(target_os = "macos")]
type PlatformPreparedOcrCapture = macos::PreparedOcrCapture;

#[cfg(any(windows, target_os = "macos"))]
pub(crate) struct DeferredOcrCaptureHandle {
    deadline: std::time::Instant,
    receiver: Option<oneshot::Receiver<PlatformPreparedOcrCapture>>,
    cancelled: Arc<AtomicBool>,
    fallback: CapturedActiveAppContext,
}

pub(crate) struct ContextCaptureService {
    latest: Arc<Mutex<Option<ActiveAppContextSummary>>>,
    in_flight: Arc<AtomicUsize>,
}

impl Drop for ContextCaptureHandle {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Drop for DeferredOcrCaptureHandle {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Default for ContextCaptureService {
    fn default() -> Self {
        Self {
            latest: Arc::new(Mutex::new(None)),
            in_flight: Arc::new(AtomicUsize::new(0)),
        }
    }
}

struct CapturePermit {
    in_flight: Arc<AtomicUsize>,
}

impl Drop for CapturePermit {
    fn drop(&mut self) {
        self.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_capture(in_flight: &Arc<AtomicUsize>) -> Option<CapturePermit> {
    in_flight
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            (current < MAX_CONCURRENT_CAPTURES).then_some(current + 1)
        })
        .ok()?;
    Some(CapturePermit {
        in_flight: Arc::clone(in_flight),
    })
}

impl ContextCaptureService {
    pub(crate) fn begin_dictation_capture(
        &self,
        target: ActivationTarget,
        blocked_apps: Vec<String>,
        ocr_provider: crate::providers::capabilities::OcrProvider,
        defer_ocr: bool,
    ) -> DictationContextCaptureHandle {
        // 说话过程中跟着用户的操作补充上下文，Windows 与 macOS 上均启用。
        #[cfg(any(windows, target_os = "macos"))]
        let monitor = Some(dynamic_monitor::DynamicMonitor::start(target, blocked_apps.clone()));
        #[cfg(any(windows, target_os = "macos"))]
        let initial = if defer_ocr {
            let native = self.begin_capture_inner(
                target,
                blocked_apps.clone(),
                CaptureOptions::for_context(ocr_provider.clone()),
                Supplement::No,
            );
            InitialCapture::DeferredOcr(
                native,
                self.begin_deferred_ocr_capture(target, blocked_apps, ocr_provider),
            )
        } else {
            let (reply, receiver) = oneshot::channel();
            let mut native = self.begin_capture_inner(
                target,
                blocked_apps,
                CaptureOptions::for_context(ocr_provider.clone()),
                Supplement::Separate(ocr_provider, reply),
            );
            native.ocr = Some(receiver);
            InitialCapture::Eager(native)
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let initial = {
            let _ = defer_ocr;
            InitialCapture::Eager(self.begin_capture_inner(
                target,
                blocked_apps,
                CaptureOptions::for_context(ocr_provider),
                Supplement::No,
            ))
        };
        DictationContextCaptureHandle {
            initial,
            #[cfg(any(windows, target_os = "macos"))]
            monitor,
        }
    }

    pub(crate) fn begin_selection_capture(
        &self,
        target: ActivationTarget,
        copy_selection: bool,
    ) -> ContextCaptureHandle {
        let mut options = CaptureOptions::for_method(
            ActiveAppContextExtractionMethod::NativeText,
            crate::providers::capabilities::OcrProvider::default_local(),
        );
        options.selection_only = true;
        options.copy_selection = copy_selection;
        self.begin_capture_inner(target, Vec::new(), options, Supplement::No)
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn begin_deferred_ocr_capture(
        &self,
        target: ActivationTarget,
        blocked_apps: Vec<String>,
        ocr_provider: crate::providers::capabilities::OcrProvider,
    ) -> DeferredOcrCaptureHandle {
        let options =
            CaptureOptions::for_method(ActiveAppContextExtractionMethod::Ocr, ocr_provider);
        let deadline = options.deadline;
        #[cfg(windows)]
        let fallback = windows::baseline_context(target, &blocked_apps, options.method);
        #[cfg(target_os = "macos")]
        let fallback = macos::baseline_context(target, &blocked_apps, options.method);
        let (reply, receiver) = oneshot::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let Some(permit) = try_acquire_capture(&self.in_flight) else {
            let mut completed = fallback.clone();
            if completed.status != CaptureStatus::Blocked {
                completed.status = CaptureStatus::Failed;
                completed
                    .diagnostics
                    .push("上下文任务繁忙，未执行密码检查与截图。".into());
            }
            let _ = reply.send(PlatformPreparedOcrCapture::without_image(
                completed,
                options.ocr_provider,
                options.max_chars,
            ));
            return DeferredOcrCaptureHandle {
                deadline,
                receiver: Some(receiver),
                cancelled,
                fallback,
            };
        };
        let thread_cancelled = Arc::clone(&cancelled);
        let _ = std::thread::Builder::new()
            .name("active-app-context-prepare".into())
            .spawn(move || {
                #[cfg(windows)]
                let prepared =
                    windows::prepare_ocr_capture(target, &blocked_apps, options, &thread_cancelled);
                #[cfg(target_os = "macos")]
                let prepared =
                    macos::prepare_ocr_capture(target, &blocked_apps, options, &thread_cancelled);
                // 接收方一拿到截图就可能立即申请 OCR 配额；先释放准备阶段配额，
                // 避免并发上限已满时被自己的截图任务挡住。
                drop(permit);
                let _ = reply.send(prepared);
            });
        DeferredOcrCaptureHandle {
            deadline,
            receiver: Some(receiver),
            cancelled,
            fallback,
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    pub(crate) fn begin_debug_capture(
        &self,
        target: ActivationTarget,
        blocked_apps: Vec<String>,
        debug_window_handle: Option<isize>,
        method: ActiveAppContextExtractionMethod,
        ocr_provider: crate::providers::capabilities::OcrProvider,
        max_capture_side_override: Option<u32>,
    ) -> ContextCaptureHandle {
        let mut options = CaptureOptions::for_method(method, ocr_provider);
        options.debug = true;
        options.occluding_window_handle = debug_window_handle;
        options.max_capture_side_override = max_capture_side_override;
        // 和听写一样：先读软件文字，不足阈值时再截图识别补全。
        let supplement = match options.method {
            ActiveAppContextExtractionMethod::NativeText
                if cfg!(any(windows, target_os = "macos", target_os = "linux")) =>
            {
                Supplement::Merged(options.ocr_provider.clone())
            }
            _ => Supplement::No,
        };
        self.begin_capture_inner(target, blocked_apps, options, supplement)
    }

    fn begin_capture_inner(
        &self,
        target: ActivationTarget,
        blocked_apps: Vec<String>,
        options: CaptureOptions,
        supplement: Supplement,
    ) -> ContextCaptureHandle {
        let timeout = options.method.timeout();
        let started = options.deadline - timeout;
        let deadline = options.deadline;
        #[cfg(windows)]
        let fallback = windows::baseline_context(target, &blocked_apps, options.method);
        #[cfg(target_os = "macos")]
        let fallback = macos::baseline_context(target, &blocked_apps, options.method);
        #[cfg(not(any(windows, target_os = "macos")))]
        let fallback = CapturedActiveAppContext {
            capture_method: options.method,
            process_id: target.process_id,
            ..Default::default()
        };
        let (reply, receiver) = oneshot::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let Some(permit) = try_acquire_capture(&self.in_flight) else {
            let mut fallback = fallback;
            let _ = fallback.use_metadata_fallback("上下文任务繁忙，仅使用基础窗口信息。 ");
            let _ = reply.send(fallback);
            return ContextCaptureHandle {
                started,
                deadline,
                receiver: Some(receiver),
                ready: None,
                cancelled,
                fallback: CapturedActiveAppContext::default(),
                ocr: None,
                ocr_ready: None,
            };
        };
        let request = CaptureRequest {
            target,
            blocked_apps,
            options,
            cancelled: Arc::clone(&cancelled),
            reply,
            supplement,
        };
        let _ = std::thread::Builder::new()
            .name("active-app-context".into())
            .spawn(move || {
                if request.cancelled.load(Ordering::Acquire) {
                    crate::development_debug_log(
                        "active-app-context",
                        "捕获任务在启动前已取消，跳过平台读取",
                    );
                    return;
                }
                #[cfg(windows)]
                let provider = windows::WindowsActiveAppContextProvider;
                #[cfg(target_os = "macos")]
                let provider = macos::MacActiveAppContextProvider;
                #[cfg(not(any(windows, target_os = "macos")))]
                let provider = unsupported::UnsupportedActiveAppContextProvider;
                let ocr_options = |ocr_provider| request.options.as_ocr(ocr_provider);
                let result = provider.capture(
                    request.target,
                    &request.blocked_apps,
                    request.options.clone(),
                    &request.cancelled,
                );
                let wants_ocr = result.needs_ocr_supplement() && !request.cancelled.load(Ordering::Acquire);
                match request.supplement {
                    Supplement::No => {
                        let _ = request.reply.send(result);
                    }
                    Supplement::Merged(ocr_provider) => {
                        let result = match wants_ocr {
                            true => {
                                let ocr = provider.capture(request.target, &request.blocked_apps, ocr_options(ocr_provider), &request.cancelled);
                                result.with_ocr(&ocr)
                            }
                            false => result,
                        };
                        let _ = request.reply.send(result);
                    }
                    Supplement::Separate(ocr_provider, ocr_reply) => {
                        let _ = request.reply.send(result);
                        if wants_ocr {
                            let ocr = provider.capture(request.target, &request.blocked_apps, ocr_options(ocr_provider), &request.cancelled);
                            let _ = ocr_reply.send(ocr);
                        }
                    }
                }
                drop(permit);
            });
        ContextCaptureHandle {
            started,
            deadline,
            receiver: Some(receiver),
            ready: None,
            cancelled,
            fallback,
            ocr: None,
            ocr_ready: None,
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    pub(crate) async fn resolve(&self, handle: ContextCaptureHandle) -> CapturedActiveAppContext {
        let max_wait = handle.deadline.saturating_duration_since(handle.started);
        self.resolve_with_wait(handle, max_wait).await
    }

    pub(crate) async fn resolve_for_dictation(
        &self,
        handle: ContextCaptureHandle,
    ) -> CapturedActiveAppContext {
        self.resolve_with_wait(handle, DICTATION_RESOLVE_WAIT).await
    }

    /// 选区捕获的解析：给足捕获自己的截止时间。
    ///
    /// 不能用 `resolve_for_dictation`。`DICTATION_RESOLVE_WAIT` 只有 150ms，它的前提是「捕获在
    /// 听写开始时就发起、结束时多半已完成，只做兜底短等」；而选区捕获是当场发起当场
    /// 解析，150ms 就是全部预算。探针给自己的预算是 650ms，光剪贴板回退一项就约 370ms，
    /// 于是在最需要它的那批应用（Chromium / Electron / VS Code / PDF）里必然超时；
    /// 而超时会置 cancelled → 探针被 kill，此刻它正处于「已 Ctrl+C 复制、尚未恢复备份」，
    /// 用户原有的剪贴板就此被选区文本永久覆盖。
    pub(crate) async fn resolve_for_selection(
        &self,
        handle: ContextCaptureHandle,
    ) -> CapturedActiveAppContext {
        let max_wait = handle.deadline.saturating_duration_since(handle.started);
        self.resolve_with_wait(handle, max_wait).await
    }

    pub(crate) async fn resolve_dictation_capture(
        &self,
        handle: DictationContextCaptureHandle,
    ) -> CapturedActiveAppContext {
        #[cfg(any(windows, target_os = "macos"))]
        let (entries, spoken) = match handle.monitor {
            Some(monitor) => monitor.finish().await,
            None => (Vec::new(), Vec::new()),
        };
        #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
        let mut context = match handle.initial {
            InitialCapture::Eager(handle) => self.resolve_for_dictation(handle).await,
            #[cfg(any(windows, target_os = "macos"))]
            InitialCapture::DeferredOcr(native, deferred) => {
                let native = self.resolve_for_dictation(native).await;
                match native.needs_ocr_supplement() {
                    true => {
                        let ocr = self.resolve_deferred_ocr_for_dictation(deferred).await;
                        native.with_ocr(&ocr)
                    }
                    false => native,
                }
            }
        };
        #[cfg(any(windows, target_os = "macos"))]
        {
            context.dynamic = entries;
            context.spoken = spoken;
        }
        context
    }

    #[cfg(any(windows, target_os = "macos"))]
    async fn resolve_deferred_ocr_for_dictation(
        &self,
        mut handle: DeferredOcrCaptureHandle,
    ) -> CapturedActiveAppContext {
        let mut preparation_receiver = handle
            .receiver
            .take()
            .expect("deferred OCR preparation should be resolved only once");
        // 先取已经完成的开始阶段截图。听写本身可能超过准备截止时间，不能因此
        // 丢弃早已准备好的截图；只有尚未完成的准备任务才受旧截止时间约束。
        let preparation_remaining = handle
            .deadline
            .saturating_duration_since(std::time::Instant::now())
            .min(DICTATION_RESOLVE_WAIT);
        let prepared = match preparation_receiver.try_recv() {
            Ok(prepared) => Some(prepared),
            Err(TryRecvError::Closed) => None,
            Err(TryRecvError::Empty) if preparation_remaining.is_zero() => None,
            Err(TryRecvError::Empty) => {
                match tokio::time::timeout(preparation_remaining, &mut preparation_receiver).await {
                    Ok(Ok(prepared)) => Some(prepared),
                    Ok(Err(_)) | Err(_) => None,
                }
            }
        };
        let Some(prepared) = prepared else {
            return unverified_preparation_failure(
                handle.fallback.clone(),
                "OCR 截图准备未及时完成，未使用未经密码检查的窗口信息。",
            );
        };
        if !prepared.has_image() {
            return prepared.into_context();
        }

        let Some(permit) = try_acquire_capture(&self.in_flight) else {
            return metadata_fallback(
                prepared.into_context(),
                "OCR 任务繁忙，仅使用基础窗口信息。",
            );
        };
        // OCR 的总截止从真正提交识别时重新计时，不能复用听写开始时的截图截止。
        let started = std::time::Instant::now();
        let deadline = started + ActiveAppContextExtractionMethod::Ocr.timeout();
        let fallback = prepared.context_for_fallback();
        let (reply, mut receiver) = oneshot::channel();
        let cancelled = Arc::clone(&handle.cancelled);
        let worker_cancelled = Arc::clone(&cancelled);
        let _ = std::thread::Builder::new()
            .name("active-app-context-ocr".into())
            .spawn(move || {
                #[cfg(windows)]
                let result = windows::recognize_prepared_ocr(prepared, deadline, &worker_cancelled);
                #[cfg(target_os = "macos")]
                let result = macos::recognize_prepared_ocr(prepared, deadline, &worker_cancelled);
                drop(permit);
                let _ = reply.send(result);
            });

        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let mut result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Closed) => metadata_fallback(
                fallback,
                "OCR 工作线程在返回结果前断开，仅使用基础窗口信息。",
            ),
            Err(TryRecvError::Empty) if remaining.is_zero() => {
                metadata_fallback(fallback, "OCR 已到截止，仅使用基础窗口信息。")
            }
            Err(TryRecvError::Empty) => {
                match tokio::time::timeout(remaining, &mut receiver).await {
                    Ok(Ok(result)) => result,
                    Ok(Err(_)) => metadata_fallback(
                        fallback,
                        "OCR 工作线程在返回结果前断开，仅使用基础窗口信息。",
                    ),
                    Err(_) => metadata_fallback(fallback, "OCR 等待超时，仅使用基础窗口信息。"),
                }
            }
        };
        if result.status == CaptureStatus::TimedOut {
            result.elapsed_ms = deadline.saturating_duration_since(started).as_millis() as u64;
        }
        result
    }

    async fn resolve_with_wait(
        &self,
        mut handle: ContextCaptureHandle,
        max_wait: std::time::Duration,
    ) -> CapturedActiveAppContext {
        let started = handle.started;
        let deadline = handle.deadline;
        let fallback = handle.fallback.clone();
        let ready = handle.ready.take();
        let ocr_ready = handle.ocr_ready.take();
        let ocr_receiver = handle.ocr.take();
        let mut receiver = handle
            .receiver
            .take()
            .expect("context capture handle should be resolved only once");
        let remaining = deadline
            .saturating_duration_since(std::time::Instant::now())
            .min(max_wait);
        crate::development_debug_log(
            "active-app-context",
            format_args!(
                "等待上下文结果：本次最多等待 {} ms，距总截止还剩 {} ms，已运行 {} ms",
                max_wait.as_millis(),
                deadline
                    .saturating_duration_since(std::time::Instant::now())
                    .as_millis(),
                started.elapsed().as_millis(),
            ),
        );
        // 听写可能持续超过捕获硬截止，但 OCR 已在截止前完成并写入通道。
        // 必须先读取已就绪的结果，不能因为“现在已过截止”而错误丢弃它。
        let mut result = match ready.map_or_else(|| receiver.try_recv(), Ok) {
            Ok(result) => {
                crate::development_debug_log(
                    "active-app-context",
                    "上下文结果已就绪，即使当前已过总截止仍会用于本次语音输入",
                );
                result
            }
            Err(TryRecvError::Closed) => {
                crate::development_debug_log(
                    "active-app-context",
                    "上下文工作线程在返回结果前断开",
                );
                metadata_fallback(
                    fallback,
                    "上下文工作线程在返回结果前断开，仅使用基础窗口信息。",
                )
            }
            Err(TryRecvError::Empty) if remaining.is_zero() => {
                crate::development_debug_log(
                    "active-app-context",
                    "等待正文时已到总截止且任务尚未完成；本次使用已取得的基础窗口信息",
                );
                metadata_fallback(fallback, "正文读取已到截止，仅使用基础窗口信息。")
            }
            Err(TryRecvError::Empty) => {
                match tokio::time::timeout(remaining, &mut receiver).await {
                    Ok(Ok(result)) => result,
                    Ok(Err(_)) => {
                        crate::development_debug_log(
                            "active-app-context",
                            "上下文工作线程在返回结果前断开",
                        );
                        metadata_fallback(
                            fallback,
                            "上下文工作线程在返回结果前断开，仅使用基础窗口信息。",
                        )
                    }
                    Err(_) => {
                        crate::development_debug_log(
                        "active-app-context",
                        format_args!(
                            "本次等待 {} ms 后仍未获得正文；后台上下文任务可能仍在结束，本次使用基础窗口信息",
                            remaining.as_millis(),
                        ),
                    );
                        metadata_fallback(fallback, "正文读取等待超时，仅使用基础窗口信息。")
                    }
                }
            }
        };
        if result.status == CaptureStatus::TimedOut {
            result.elapsed_ms = deadline.saturating_duration_since(started).as_millis() as u64;
        }
        // 截图识别的补充：已经到了就合进去，没到最多再等一会儿，等不到就只用已读到的软件文字。
        let ocr = match (ocr_ready, ocr_receiver) {
            (Some(ocr), _) => Some(ocr),
            (None, Some(mut receiver)) => match receiver.try_recv() {
                Ok(ocr) => Some(ocr),
                Err(TryRecvError::Closed) => None,
                Err(TryRecvError::Empty) => tokio::time::timeout(max_wait.min(DICTATION_RESOLVE_WAIT), receiver)
                    .await
                    .ok()
                    .and_then(Result::ok),
            },
            (None, None) => None,
        };
        if let Some(ocr) = ocr {
            result = result.with_ocr(&ocr);
        }
        crate::development_debug_log(
            "active-app-context",
            format_args!(
                "上下文解析结果：状态={:?}，返回耗时 {} ms，诊断：{}",
                result.status,
                result.elapsed_ms,
                result.diagnostics.join("；"),
            ),
        );
        result
    }

    pub(crate) fn remember(&self, context: &CapturedActiveAppContext) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some(ActiveAppContextSummary::from(context));
        }
    }

    pub(crate) fn latest_summary(&self) -> Option<ActiveAppContextSummary> {
        self.latest.lock().ok().and_then(|value| value.clone())
    }
}

fn metadata_fallback(
    mut fallback: CapturedActiveAppContext,
    reason: impl Into<String>,
) -> CapturedActiveAppContext {
    if fallback.status == CaptureStatus::Blocked {
        return fallback;
    }
    if !fallback.use_metadata_fallback(reason) {
        fallback.status = CaptureStatus::TimedOut;
    }
    fallback
}

#[cfg(any(windows, target_os = "macos"))]
fn unverified_preparation_failure(
    mut fallback: CapturedActiveAppContext,
    reason: impl Into<String>,
) -> CapturedActiveAppContext {
    if fallback.status != CaptureStatus::Blocked {
        fallback.status = CaptureStatus::TimedOut;
        fallback.diagnostics.push(reason.into());
    }
    fallback
}

#[cfg(windows)]
pub(crate) fn configure_native_probe_path(path: PathBuf) {
    native_probe::configure_path(path);
}

pub(crate) fn shutdown() {
    #[cfg(windows)]
    {
        native_probe::shutdown();
        ocr::shutdown();
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) fn reset_debug_capture() {}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) fn set_debug_capture_overrides(
    _ocr_model: Option<String>,
    _max_capture_side: Option<u32>,
) {
}

pub(crate) fn activation_target() -> Option<ActivationTarget> {
    #[cfg(windows)]
    {
        windows::activation_target()
    }
    #[cfg(target_os = "macos")]
    {
        macos::activation_target()
    }
    #[cfg(target_os = "linux")]
    {
        linux::activation_target()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        unsupported::activation_target()
    }
}

pub(crate) fn same_activation_target(left: ActivationTarget, right: ActivationTarget) -> bool {
    left.process_id == right.process_id && left.window_handle == right.window_handle
}

/// 恢复听写启动时的目标窗口。仅用于用户在悬浮窗确认失败降级后，避免原文被
/// 注入到刚刚点击的悬浮 WebView 中。
pub(crate) fn activate_target(target: ActivationTarget) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::activate_target(target)
    }
    #[cfg(target_os = "macos")]
    {
        macos::activate_target(target)
    }
    #[cfg(target_os = "linux")]
    {
        linux::activate_target(target)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = target;
        Err("当前平台不支持恢复原输入窗口".into())
    }
}

/// 连击点击处的可编辑性判定结果：明确可输入、明确不可输入，或系统无法确定（交由工字光标兜底）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputHitEditability {
    Editable,
    NotEditable,
    Unknown,
}

pub(crate) fn should_trigger_rapid_click_input(
    verdict: InputHitEditability,
    cursor_is_ibeam: bool,
) -> bool {
    match verdict {
        InputHitEditability::Editable => true,
        InputHitEditability::NotEditable => false,
        InputHitEditability::Unknown => cursor_is_ibeam,
    }
}

/// 判断鼠标快速连击的位置是否处于文字输入区域。
/// 明确可编辑时放行，明确非输入控件/只读区/密码框拦截，系统无法判断时结合工字光标智能放行。
pub(crate) fn target_accepts_rapid_click_input(
    target: Option<ActivationTarget>,
    position: (i32, i32),
    cursor_is_ibeam: bool,
) -> bool {
    #[cfg(windows)]
    {
        let Some(target) = target else {
            return false;
        };
        let verdict = windows::rapid_click_input_verdict(target, position);
        return should_trigger_rapid_click_input(verdict, cursor_is_ibeam);
    }
    #[cfg(target_os = "macos")]
    {
        let process_id = target.map_or(0, |value| value.process_id);
        let verdict = macos::rapid_click_input_verdict(process_id, position);
        let ibeam = matches!(verdict, InputHitEditability::Unknown)
            && (cursor_is_ibeam || crate::macos_native::cursor_is_ibeam());
        return should_trigger_rapid_click_input(verdict, ibeam);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (target, position);
        cursor_is_ibeam
    }
}

/// 跨进程控件树检查超时时的快速兜底：直接依据系统工字光标裁决，不阻塞悬浮球唤出。
pub(crate) fn rapid_click_timeout_fallback(cursor_is_ibeam: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        return cursor_is_ibeam || crate::macos_native::cursor_is_ibeam();
    }
    #[cfg(not(target_os = "macos"))]
    {
        cursor_is_ibeam
    }
}

/// 焦点能否输入文字：`Some(true)` 能，`Some(false)` 确定不能，`None` 判断不了。
/// 不暴露无障碍控件的软件（如 Qt 写的微信）焦点永远是整个窗口，只能判为 `None`；
/// 调用方按误判的代价自己决定把 `None` 当成哪一边。
pub(crate) fn focused_target_editability(target: ActivationTarget) -> Result<Option<bool>, String> {
    #[cfg(windows)]
    {
        return windows::focused_target_editability(target);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::focused_target_editability(target);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = target;
        Ok(Some(false))
    }
}

pub(crate) fn target_is_sensitive(target: ActivationTarget) -> Result<bool, String> {
    #[cfg(windows)]
    {
        return windows::focused_target_is_password(target);
    }
    #[cfg(target_os = "macos")]
    {
        return crate::macos_native::focused_input_is_secure(target.process_id);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = target;
        Ok(false)
    }
}

pub(crate) fn inspect_target_for_injection(
    target: ActivationTarget,
) -> Result<TargetInjectionCheck, String> {
    #[cfg(windows)]
    {
        return windows::inspect_target_for_injection(target);
    }
    #[cfg(target_os = "macos")]
    {
        let is_sensitive = crate::macos_native::focused_input_is_secure(target.process_id)?;
        if is_sensitive {
            return Ok(TargetInjectionCheck {
                is_sensitive: true,
                editable: Some(false),
            });
        }
        let editable = macos::focused_target_editability(target).unwrap_or(None);
        return Ok(TargetInjectionCheck {
            is_sensitive: false,
            editable,
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = target;
        Ok(TargetInjectionCheck {
            is_sensitive: false,
            editable: None,
        })
    }
}

/// 听写启动时解析前台软件标识。同步、无跨进程调用，可在每次启动时无条件调用。
pub(crate) fn app_identity(target: ActivationTarget) -> Option<AppIdentity> {
    #[cfg(windows)]
    {
        windows::app_identity(target)
    }
    #[cfg(target_os = "macos")]
    {
        macos::app_identity(target)
    }
    #[cfg(target_os = "linux")]
    {
        linux::app_identity(target)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        unsupported::app_identity(target)
    }
}

/// 当前可切换的顶层窗口列表，供应用规则的软件下拉框使用。
pub(crate) fn list_running_apps() -> Vec<AppIdentity> {
    #[cfg(windows)]
    {
        windows::list_running_apps()
    }
    #[cfg(target_os = "macos")]
    {
        macos::list_running_apps()
    }
    #[cfg(target_os = "linux")]
    {
        linux::list_running_apps()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        unsupported::list_running_apps()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_target_requires_the_same_process_and_window() {
        let target = ActivationTarget {
            window_handle: 12,
            process_id: 34,
            cursor_position: None,
        };
        assert!(same_activation_target(target, target));
        assert!(!same_activation_target(
            target,
            ActivationTarget {
                window_handle: 13,
                ..target
            }
        ));
    }

    #[tokio::test]
    async fn expired_capture_returns_timeout_without_updating_latest_summary() {
        let service = ContextCaptureService::default();
        let (_sender, receiver) = oneshot::channel();
        let timeout = ActiveAppContextExtractionMethod::NativeText.timeout();
        // 两个时刻取自同一个 now：等待上限是二者之差，分开取在慢机器上会多出几毫秒。
        let now = std::time::Instant::now();
        let result = service
            .resolve(ContextCaptureHandle {
                started: now - timeout - std::time::Duration::from_millis(1),
                deadline: now - std::time::Duration::from_millis(1),
                receiver: Some(receiver),
                ready: None,
                cancelled: Arc::new(AtomicBool::new(false)),
                fallback: CapturedActiveAppContext::default(),
                ocr: None,
                ocr_ready: None,
            })
            .await;
        assert_eq!(result.status, CaptureStatus::TimedOut);
        assert_eq!(result.elapsed_ms, timeout.as_millis() as u64);
        assert!(service.latest_summary().is_none());
    }

    #[tokio::test]
    async fn completed_capture_is_used_even_if_dictation_finishes_after_deadline() {
        let service = ContextCaptureService::default();
        let (sender, receiver) = oneshot::channel();
        sender
            .send(CapturedActiveAppContext {
                status: CaptureStatus::Captured,
                app_name: "ChatGPT".into(),
                ocr_text: vec!["已完成的 OCR 内容".into()],
                ..Default::default()
            })
            .expect("receiver should accept the completed capture");

        let result = service
            .resolve_for_dictation(ContextCaptureHandle {
                started: std::time::Instant::now()
                    - ActiveAppContextExtractionMethod::Ocr.timeout()
                    - std::time::Duration::from_millis(1),
                deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
                receiver: Some(receiver),
                ready: None,
                cancelled: Arc::new(AtomicBool::new(false)),
                fallback: CapturedActiveAppContext::default(),
                ocr: None,
                ocr_ready: None,
            })
            .await;

        assert_eq!(result.status, CaptureStatus::Captured);
        assert_eq!(
            result.format_for_prompt(),
            "应用：ChatGPT\n窗口可见文字：已完成的 OCR 内容"
        );
    }

    /// 选区捕获必须按自己的截止时间等，不能用听写那 150ms 的兜底短等。
    ///
    /// 探针自己的预算是 650ms，光剪贴板回退一项就约 370ms。拿 150ms 去等，在 Chromium /
    /// Electron / VS Code / PDF 这批只能靠剪贴板回退的应用里必然超时：用户明明选中了文本，
    /// 却被告知「请先选中需要修改的文本」；超时还会置 cancelled，把正在「已复制、未恢复
    /// 备份」的探针直接 kill 掉。
    #[tokio::test]
    async fn selection_capture_waits_for_its_own_deadline_not_the_dictation_grace() {
        let slow_capture = || {
            let (sender, receiver) = oneshot::channel();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let _ = sender.send(CapturedActiveAppContext {
                    status: CaptureStatus::Captured,
                    selected_text: Some("选中的文本".into()),
                    ..Default::default()
                });
            });
            ContextCaptureHandle {
                started: std::time::Instant::now(),
                deadline: std::time::Instant::now()
                    + ActiveAppContextExtractionMethod::NativeText.timeout(),
                receiver: Some(receiver),
                ready: None,
                cancelled: Arc::new(AtomicBool::new(false)),
                fallback: CapturedActiveAppContext::default(),
                ocr: None,
                ocr_ready: None,
            }
        };

        let service = ContextCaptureService::default();
        let handle = slow_capture();
        let cancelled = handle.cancelled.clone();
        let dictation = service.resolve_for_dictation(handle).await;
        assert_eq!(
            dictation.status,
            CaptureStatus::TimedOut,
            "听写的 150ms 兜底短等本来就等不到这种捕获"
        );
        assert!(
            cancelled.load(Ordering::Acquire),
            "超时会把捕获置为已取消，探针随即被 kill"
        );

        let service = ContextCaptureService::default();
        let selection = service.resolve_for_selection(slow_capture()).await;
        assert_eq!(selection.status, CaptureStatus::Captured);
        assert_eq!(selection.selected_text.as_deref(), Some("选中的文本"));
    }

    #[tokio::test]
    async fn timeout_uses_synchronously_captured_window_metadata() {
        let service = ContextCaptureService::default();
        let (_sender, receiver) = oneshot::channel();
        let result = service
            .resolve(ContextCaptureHandle {
                started: std::time::Instant::now(),
                deadline: std::time::Instant::now() + std::time::Duration::from_millis(1),
                receiver: Some(receiver),
                ready: None,
                cancelled: Arc::new(AtomicBool::new(false)),
                fallback: CapturedActiveAppContext {
                    app_name: "msedge".into(),
                    window_title: Some("文档 - Microsoft Edge".into()),
                    ..Default::default()
                },
                ocr: None,
                ocr_ready: None,
            })
            .await;

        assert_eq!(result.status, CaptureStatus::Captured);
        assert_eq!(
            result.format_for_prompt(),
            "应用：msedge\n窗口：文档 - Microsoft Edge"
        );
    }

    fn eager_dictation_handle(handle: ContextCaptureHandle) -> DictationContextCaptureHandle {
        DictationContextCaptureHandle {
            initial: InitialCapture::Eager(handle),
            #[cfg(any(windows, target_os = "macos"))]
            monitor: None,
        }
    }

    #[tokio::test]
    async fn context_read_during_dictation_is_reused_by_the_final_resolve() {
        let service = ContextCaptureService::default();
        let (sender, receiver) = oneshot::channel();
        let mut handle = eager_dictation_handle(ContextCaptureHandle {
            started: std::time::Instant::now(),
            deadline: std::time::Instant::now()
                + ActiveAppContextExtractionMethod::Ocr.timeout(),
            receiver: Some(receiver),
            ready: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            fallback: CapturedActiveAppContext::default(),
            ocr: None,
            ocr_ready: None,
        });
        assert_eq!(handle.ready_for_prompt(), None);
        sender
            .send(CapturedActiveAppContext {
                status: CaptureStatus::Captured,
                app_name: "Claude".into(),
                ocr_text: vec!["屏幕上的文字".into()],
                ..Default::default()
            })
            .expect("receiver should accept the capture");
        let early = handle.ready_for_prompt().expect("capture already arrived");
        assert!(early.contains("屏幕上的文字"));

        let result = service.resolve_dictation_capture(handle).await;
        assert_eq!(result.format_for_prompt(), early);
    }

    #[test]
    fn dropping_capture_handle_cancels_pending_work() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (_sender, receiver) = oneshot::channel();
        let handle = ContextCaptureHandle {
            started: std::time::Instant::now(),
            deadline: std::time::Instant::now()
                + ActiveAppContextExtractionMethod::NativeText.timeout(),
            receiver: Some(receiver),
            ready: None,
            cancelled: Arc::clone(&cancelled),
            fallback: CapturedActiveAppContext::default(),
            ocr: None,
            ocr_ready: None,
        };

        drop(handle);

        assert!(cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn dictation_cancellation_survives_after_the_capture_handle_is_moved() {
        let capture_cancelled = Arc::new(AtomicBool::new(false));
        let (_sender, receiver) = oneshot::channel();
        let handle = eager_dictation_handle(ContextCaptureHandle {
            started: std::time::Instant::now(),
            deadline: std::time::Instant::now()
                + ActiveAppContextExtractionMethod::NativeText.timeout(),
            receiver: Some(receiver),
            ready: None,
            cancelled: Arc::clone(&capture_cancelled),
            fallback: CapturedActiveAppContext::default(),
            ocr: None,
            ocr_ready: None,
        });
        let cancellation = handle.cancellation();

        cancellation.cancel();

        assert!(cancellation.is_cancelled());
        assert!(capture_cancelled.load(Ordering::Acquire));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn unfinished_password_check_never_promotes_window_metadata() {
        let result = unverified_preparation_failure(
            CapturedActiveAppContext {
                app_name: "password-manager".into(),
                window_title: Some("secret".into()),
                ..Default::default()
            },
            "未完成密码检查",
        );

        assert_eq!(result.status, CaptureStatus::TimedOut);
        assert!(result.format_for_prompt().is_empty());
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[tokio::test]
    async fn completed_preparation_survives_its_start_deadline() {
        let service = ContextCaptureService::default();
        let (sender, receiver) = oneshot::channel();
        assert!(sender
            .send(PlatformPreparedOcrCapture::without_image(
                CapturedActiveAppContext {
                    status: CaptureStatus::Sensitive,
                    capture_method: ActiveAppContextExtractionMethod::Ocr,
                    ..Default::default()
                },
                crate::providers::capabilities::OcrProvider::default_local(),
                model::DEFAULT_MAX_CHARS,
            ))
            .is_ok());

        let result = service
            .resolve_deferred_ocr_for_dictation(DeferredOcrCaptureHandle {
                deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
                receiver: Some(receiver),
                cancelled: Arc::new(AtomicBool::new(false)),
                fallback: CapturedActiveAppContext::default(),
            })
            .await;

        assert_eq!(result.status, CaptureStatus::Sensitive);
    }

    #[test]
    fn capture_slots_are_bounded_and_released() {
        let in_flight = Arc::new(AtomicUsize::new(0));
        let permits = (0..MAX_CONCURRENT_CAPTURES)
            .map(|_| try_acquire_capture(&in_flight).expect("slot should be available"))
            .collect::<Vec<_>>();
        assert!(try_acquire_capture(&in_flight).is_none());
        drop(permits);
        assert!(try_acquire_capture(&in_flight).is_some());
    }

    #[test]
    fn rapid_click_input_gate_uses_ibeam_only_for_unknown_verdict() {
        assert!(should_trigger_rapid_click_input(InputHitEditability::Editable, false));
        assert!(should_trigger_rapid_click_input(InputHitEditability::Editable, true));
        assert!(!should_trigger_rapid_click_input(InputHitEditability::NotEditable, false));
        assert!(!should_trigger_rapid_click_input(InputHitEditability::NotEditable, true));
        assert!(!should_trigger_rapid_click_input(InputHitEditability::Unknown, false));
        assert!(should_trigger_rapid_click_input(InputHitEditability::Unknown, true));
    }
}
