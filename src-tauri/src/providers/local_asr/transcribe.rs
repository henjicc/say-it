//! transcribe.cpp（ggml）整句识别：GGUF 权重，有可用 GPU 时走 Vulkan/Metal，否则用 CPU。
use std::collections::HashSet;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use transcribe_cpp::{
    Backend, CancelToken, DeviceType, Error, Feature, Model, ModelOptions, RunOptions, Session,
    SessionOptions, TimestampKind, Transcript, TranscriptStyle,
};

use super::online::{check_cancel, int_param, string_param, SAMPLE_RATE};
use super::transcribe_event;
use crate::cancellation::CancellationFlag;
use serde_json::Value;

const CANCELLED: &str = "本地语音识别已取消";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RunMode {
    Realtime,
    File,
}

pub(super) struct TranscribeOutput {
    pub text: String,
    /// 模型未经整理的输出（Qwen3-ASR 带 `language …<asr_text>` 前缀），给同一句话的下一次识别当草稿。
    pub raw_text: String,
    pub words: Vec<(String, i64, i64)>,
}

/// Windows 显卡适配器的运行时身份：用于在 DXGI 工厂失效时区分
/// 「普通插拔显示器/改分辨率（LUID 与驱动版本不变）」与「真正的显卡驱动更新/WDDM 重置」。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GpuAdapterIdentity {
    pub luid_low: u32,
    pub luid_high: i32,
    pub umd_version: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuChange {
    Unchanged,
    DriverReset,
    Appeared,
}

pub(crate) fn classify_gpu_change(
    baseline: Option<GpuAdapterIdentity>,
    current: Option<GpuAdapterIdentity>,
) -> GpuChange {
    match (baseline, current) {
        (None, None) => GpuChange::Unchanged,
        (None, Some(_)) => GpuChange::Appeared,
        (Some(_), None) => GpuChange::DriverReset,
        (Some(prev), Some(next)) => {
            let luid_changed = prev.luid_low != next.luid_low || prev.luid_high != next.luid_high;
            let version_changed =
                prev.umd_version != 0 && next.umd_version != 0 && prev.umd_version != next.umd_version;
            if luid_changed || version_changed {
                GpuChange::DriverReset
            } else {
                GpuChange::Unchanged
            }
        }
    }
}

fn looks_like_gpu_driver_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("device lost")
        || lower.contains("devicelost")
        || lower.contains("out of device memory")
        || lower.contains("out of memory")
        || lower.contains("vk_error")
        || lower.contains("vulkan")
}

/// 标记进程内是否已加载并初始化过 `transcribe-cpp` 后端（Windows 下会固定绑定旧 Vulkan ICD DLL）。
static VULKAN_BACKEND_INITIALIZED: AtomicBool = AtomicBool::new(false);
/// 标记进程内是否曾实际在 GPU 上打开过 `transcribe-cpp` 模型（决定是否需要向用户展示降级提示）。
static VULKAN_GPU_USED: AtomicBool = AtomicBool::new(false);
/// 标记显卡驱动更新后进程内旧 Vulkan 上下文已永久失效：后续强制走 CPU，且跳过旧 GPU 会话的 Vulkan 析构调用。
static VULKAN_GPU_INVALIDATED: AtomicBool = AtomicBool::new(false);
/// 仅在首次发生 GPU → CPU 降级时向界面发出一次温和提示。
static GPU_RESET_NOTICE_EMITTED: AtomicBool = AtomicBool::new(false);
static GPU_RESET_NOTICE_PENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_gpu_invalidated() -> bool {
    VULKAN_GPU_INVALIDATED.load(Ordering::Acquire)
}

pub(crate) fn take_gpu_reset_notice() -> bool {
    GPU_RESET_NOTICE_PENDING.swap(false, Ordering::AcqRel)
}

/// 由 DXGI 驱动重置监控或运行时故障兜底触发：若进程内已初始化过 Vulkan 后端，则立即熔断 GPU 路径。
pub(crate) fn notify_gpu_driver_reset() -> bool {
    if !VULKAN_BACKEND_INITIALIZED.load(Ordering::Acquire) {
        return false;
    }
    let was_invalid = VULKAN_GPU_INVALIDATED.swap(true, Ordering::AcqRel);
    if VULKAN_GPU_USED.load(Ordering::Acquire)
        && !GPU_RESET_NOTICE_EMITTED.swap(true, Ordering::AcqRel)
    {
        GPU_RESET_NOTICE_PENDING.store(true, Ordering::Release);
    }
    !was_invalid
}

#[cfg(windows)]
mod windows_dxgi_guard {
    use super::{GpuAdapterIdentity, GpuChange, classify_gpu_change, notify_gpu_driver_reset};
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory1,
    };
    use windows::core::Interface;

    struct State {
        factory: Option<IDXGIFactory1>,
        baseline: Option<GpuAdapterIdentity>,
    }

    // `IDXGIFactory1` 仅在互斥锁保护下做只读 `IsCurrent()` 与重新枚举，Windows crate 已为其实现 `Send`。
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();

    fn state() -> &'static Mutex<State> {
        STATE.get_or_init(|| {
            Mutex::new(State {
                factory: None,
                baseline: None,
            })
        })
    }

    pub(crate) fn query_primary_gpu_identity_from(
        factory: &IDXGIFactory1,
    ) -> Option<GpuAdapterIdentity> {
        let mut best: Option<(u64, GpuAdapterIdentity)> = None;
        for index in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            let dedicated = desc.DedicatedVideoMemory as u64;
            if software || dedicated == 0 {
                continue;
            }
            if best.as_ref().is_none_or(|(prev, _)| dedicated > *prev) {
                let umd_version =
                    unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.unwrap_or(0);
                best = Some((
                    dedicated,
                    GpuAdapterIdentity {
                        luid_low: desc.AdapterLuid.LowPart,
                        luid_high: desc.AdapterLuid.HighPart,
                        umd_version,
                    },
                ));
            }
        }
        best.map(|(_, id)| id)
    }

    pub(super) fn record_baseline() {
        let Ok(mut guard) = state().lock() else {
            return;
        };
        if guard.baseline.is_some() {
            return;
        }
        if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
            guard.baseline = query_primary_gpu_identity_from(&factory);
            guard.factory = Some(factory);
        }
    }

    /// 纳秒级快路径检查 `IDXGIFactory1::IsCurrent()`；仅在工厂失效时重枚举并比对独显 LUID/驱动版本。
    pub(super) fn check_driver_reset() -> bool {
        if super::is_gpu_invalidated() {
            return true;
        }
        let Ok(mut guard) = state().lock() else {
            return super::is_gpu_invalidated();
        };
        if let Some(factory) = &guard.factory {
            if unsafe { factory.IsCurrent().as_bool() } {
                return false;
            }
        } else if guard.baseline.is_none() {
            return false;
        }
        let next_factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        let current = next_factory
            .as_ref()
            .and_then(query_primary_gpu_identity_from);
        let change = classify_gpu_change(guard.baseline, current);
        guard.factory = next_factory;
        match change {
            GpuChange::DriverReset => {
                if super::VULKAN_BACKEND_INITIALIZED.load(Ordering::Acquire) {
                    notify_gpu_driver_reset();
                    true
                } else {
                    guard.baseline = current;
                    false
                }
            }
            GpuChange::Appeared => {
                if guard.baseline.is_none() {
                    guard.baseline = current;
                }
                super::is_gpu_invalidated()
            }
            GpuChange::Unchanged => super::is_gpu_invalidated(),
        }
    }
}

#[cfg(windows)]
pub(crate) fn query_primary_gpu_identity_from(
    factory: &windows::Win32::Graphics::Dxgi::IDXGIFactory1,
) -> Option<GpuAdapterIdentity> {
    windows_dxgi_guard::query_primary_gpu_identity_from(factory)
}

fn record_gpu_baseline() {
    #[cfg(windows)]
    windows_dxgi_guard::record_baseline();
}

pub(crate) fn check_gpu_driver_reset() -> bool {
    #[cfg(windows)]
    {
        windows_dxgi_guard::check_driver_reset()
    }
    #[cfg(not(windows))]
    {
        is_gpu_invalidated()
    }
}

struct SessionSlot {
    /// 显卡驱动重置后进程内旧 `nvoglv64.dll` 的 `VkDevice` 已失效，
    /// 此时跳过 `ggml_vk_cleanup` 析构以避免 `vkWaitForFences` 触发 `std::terminate` 或 NVIDIA OOM 弹窗。
    inner: ManuallyDrop<Session>,
    on_gpu: bool,
}

impl Drop for SessionSlot {
    fn drop(&mut self) {
        if !(self.on_gpu && is_gpu_invalidated()) {
            // SAFETY: 仅在 `Drop` 中释放一次，且当前后端为 CPU 或 Vulkan 上下文仍有效。
            unsafe { ManuallyDrop::drop(&mut self.inner) };
        }
    }
}

pub struct TranscribeRecognizer {
    model_path: String,
    params: Value,
    plugin_id: String,
    // 会话持有模型引用；一个会话同一时刻只能跑一次识别。
    session: Mutex<SessionSlot>,
    cancel: CancelToken,
    language: Option<String>,
    on_gpu: AtomicBool,
    device_name: String,
    load_model_ms: u64,
    warmup_ms: u64,
    cpu_preview: bool,
    supports_vocabulary: bool,
    supports_context: bool,
    supports_transcript_style: bool,
    supports_word_timestamps: bool,
    realtime_style: TranscriptStyle,
    file_style: TranscriptStyle,
}

/// 后端模块只能在进程内登记一次，且必须早于任何模型加载。
fn init_backends() -> Result<(), String> {
    static INIT: OnceLock<Result<(), String>> = OnceLock::new();
    let res = INIT
        .get_or_init(|| {
            transcribe_cpp::init_logging();
            transcribe_cpp::init_backends_default()
                .map_err(|error| format!("加载本地推理后端失败：{error}"))
        })
        .clone();
    if res.is_ok() {
        #[cfg(windows)]
        {
            VULKAN_BACKEND_INITIALIZED.store(true, Ordering::Release);
            record_gpu_baseline();
        }
    }
    res
}

pub(super) fn create_recognizer(
    path: &str,
    params: &Value,
    plugin_id: &str,
) -> Result<TranscribeRecognizer, String> {
    init_backends()?;
    if check_gpu_driver_reset() {
        return open(path, params, plugin_id, Backend::Cpu);
    }
    // 显卡驱动异常或显存不足时仍要能用，只是慢一些。
    open(path, params, plugin_id, Backend::Auto).or_else(|gpu_error| {
        if looks_like_gpu_driver_error(&gpu_error) {
            let _ = check_gpu_driver_reset();
        }
        let recognizer = open(path, params, plugin_id, Backend::Cpu)?;
        transcribe_event(
            "warn",
            "localAsr.gpuFallback",
            serde_json::json!({
                "pluginId": plugin_id,
                "errorDetail": super::redact_paths(&gpu_error),
            }),
        );
        Ok(recognizer)
    })
}

fn build_session(
    path: &str,
    params: &Value,
    backend: Backend,
    cancel: &CancelToken,
) -> Result<(Session, bool, String, bool, bool, bool, bool), String> {
    let options = ModelOptions {
        backend,
        ..Default::default()
    };
    let model = Model::load_with(path, &options)
        .map_err(|error| format!("加载本地模型失败：{error}"))?;
    let device = model
        .device()
        .map_err(|error| format!("读取本地推理设备失败：{error}"))?;
    let on_gpu = matches!(device.device_type, DeviceType::Gpu | DeviceType::Igpu);
    let device_name = device.name.clone();
    let supports_vocabulary = model.supports(Feature::Vocabulary);
    let supports_context = model.supports(Feature::ContextPrompt);
    let supports_transcript_style = model.supports(Feature::TranscriptStyle);
    let supports_word_timestamps = model.capabilities().ok().is_some_and(|caps| {
        matches!(
            caps.max_timestamp_kind,
            TimestampKind::Word | TimestampKind::Token
        )
    });
    let mut session = model
        .session_with(&SessionOptions {
            n_threads: int_param(params, "numThreads", 0),
            ..Default::default()
        })
        .map_err(|error| format!("创建本地识别会话失败：{error}"))?;
    session.set_cancel_token(cancel);
    Ok((
        session,
        on_gpu,
        device_name,
        supports_vocabulary,
        supports_context,
        supports_transcript_style,
        supports_word_timestamps,
    ))
}

fn open(
    path: &str,
    params: &Value,
    plugin_id: &str,
    backend: Backend,
) -> Result<TranscribeRecognizer, String> {
    let load_started = std::time::Instant::now();
    let cancel = CancelToken::new();
    let (
        session,
        on_gpu,
        device_name,
        supports_vocabulary,
        supports_context,
        supports_transcript_style,
        supports_word_timestamps,
    ) = build_session(path, params, backend, &cancel)?;
    if on_gpu {
        VULKAN_GPU_USED.store(true, Ordering::Release);
        record_gpu_baseline();
    }
    let load_model_ms = load_started.elapsed().as_millis() as u64;
    let language = Some(string_param(params, "language", "auto")).filter(|v| v != "auto");
    let mut recognizer = TranscribeRecognizer {
        model_path: path.to_owned(),
        params: params.clone(),
        plugin_id: plugin_id.to_owned(),
        session: Mutex::new(SessionSlot {
            inner: ManuallyDrop::new(session),
            on_gpu,
        }),
        cancel,
        language,
        on_gpu: AtomicBool::new(on_gpu),
        device_name,
        load_model_ms,
        warmup_ms: 0,
        cpu_preview: params["cpuPreview"].as_bool().unwrap_or(false),
        supports_vocabulary,
        supports_context,
        supports_transcript_style,
        supports_word_timestamps,
        realtime_style: parse_transcript_style(&string_param(
            params,
            "realtimeTranscriptStyle",
            "default",
        )),
        file_style: parse_transcript_style(&string_param(
            params,
            "fileTranscriptStyle",
            "default",
        )),
    };
    // GPU 后端在第一次推理时编译着色器，新装显卡驱动后首次可达十秒。放在加载阶段做，
    // 与用户说话的时间重叠，而不是压在松开快捷键之后。
    // 预热静音固定走 auto 语种与无时间戳，避免小参数多语模型在显式语种下对纯静音产生复读。
    let warmup_started = std::time::Instant::now();
    {
        let mut session = recognizer.session.lock().map_err(|_| "本地识别器锁失败")?;
        let warmup_options = RunOptions {
            timestamps: TimestampKind::None,
            ..Default::default()
        };
        if let Err(err) = run_session_once(
            &mut session.inner,
            &recognizer.cancel,
            &vec![0.0; SAMPLE_RATE as usize],
            &warmup_options,
            None,
        ) {
            if session.on_gpu && (check_gpu_driver_reset() || looks_like_gpu_driver_error(&err)) {
                notify_gpu_driver_reset();
            }
            return Err(err);
        }
    }
    recognizer.warmup_ms = warmup_started.elapsed().as_millis() as u64;
    Ok(recognizer)
}

impl TranscribeRecognizer {
    pub(super) fn on_gpu(&self) -> bool {
        self.on_gpu.load(Ordering::Acquire)
    }

    pub(super) fn device_name(&self) -> &str {
        &self.device_name
    }

    pub(super) fn load_model_ms(&self) -> u64 {
        self.load_model_ms
    }

    pub(super) fn warmup_ms(&self) -> u64 {
        self.warmup_ms
    }
    /// 整句识别只要几百毫秒，可以在说话过程中反复识别当前这句话来给出预览。
    pub(super) fn fast_enough_for_preview(&self) -> bool {
        self.on_gpu() || self.cpu_preview
    }

    fn switch_slot_to_cpu(&self, slot: &mut SessionSlot, reason: &str) -> Result<(), String> {
        let (cpu_session, ..) =
            build_session(&self.model_path, &self.params, Backend::Cpu, &self.cancel)?;
        *slot = SessionSlot {
            inner: ManuallyDrop::new(cpu_session),
            on_gpu: false,
        };
        self.on_gpu.store(false, Ordering::Release);
        transcribe_event(
            "warn",
            "localAsr.gpuDriverResetFallback",
            serde_json::json!({
                "pluginId": self.plugin_id,
                "reason": super::redact_paths(reason),
            }),
        );
        Ok(())
    }

    /// `draft` 是同一句话上一次识别的原始输出：支持草稿验证的模型一次前向验证多个 token，结果不变，只是更快。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn recognize<'a>(
        &self,
        samples: &[f32],
        mode: RunMode,
        hotwords: impl Iterator<Item = &'a str>,
        context: &str,
        dynamic_vocab: &[String],
        rolling_context: &str,
        draft: Option<&str>,
        cancel: Option<&CancellationFlag>,
    ) -> Result<TranscribeOutput, String> {
        let mut session = self.session.lock().map_err(|_| "本地识别器锁失败")?;
        check_cancel(cancel)?;
        // 推理前做一次纳秒级 DXGI 校验：若显卡驱动已更新，先就地切至 CPU，绝不触碰失效的旧 Vulkan 设备。
        if session.on_gpu && check_gpu_driver_reset() {
            self.switch_slot_to_cpu(&mut session, "dxgi_driver_reset_precheck")?;
        }
        let want_words = mode == RunMode::File && self.supports_word_timestamps;
        let timestamps = if want_words {
            TimestampKind::Word
        } else {
            TimestampKind::None
        };
        let transcript_style = if self.supports_transcript_style {
            match mode {
                RunMode::Realtime => self.realtime_style,
                RunMode::File => self.file_style,
            }
        } else {
            TranscriptStyle::Default
        };
        let vocabulary = if self.supports_vocabulary {
            merge_vocabulary(hotwords, dynamic_vocab)
        } else {
            Vec::new()
        };
        let prompt = if self.supports_context {
            merge_prompt_context(context, rolling_context)
        } else {
            None
        };
        let options = RunOptions {
            language: self.language.clone(),
            timestamps,
            transcript_style,
            vocabulary,
            prompt,
            draft: draft.map(str::to_string),
            ..Default::default()
        };
        let mut output = match run_session_once(
            &mut session.inner,
            &self.cancel,
            samples,
            &options,
            cancel,
        ) {
            Ok(out) => out,
            Err(err)
                if session.on_gpu
                    && err != CANCELLED
                    && (check_gpu_driver_reset() || looks_like_gpu_driver_error(&err)) =>
            {
                notify_gpu_driver_reset();
                self.switch_slot_to_cpu(&mut session, &err)?;
                run_session_once(&mut session.inner, &self.cancel, samples, &options, cancel)?
            }
            Err(err) => return Err(err),
        };
        // 小参数自回归 ASR（如 Qwen3-ASR-0.6B）在短句/低信噪比/歌曲间奏下偶发直接复读热词词表、
        // 个人背景或滚动上文；检出后立刻清掉热词与上下文重跑同一段音频，防止背景说明污染识别结果。
        if !options.vocabulary.is_empty() || options.prompt.is_some() {
            if let Some(reason) = detect_prompt_echo(
                &output.text,
                &options.vocabulary,
                context,
                rolling_context,
            ) {
                transcribe_event(
                    "warn",
                    "localAsr.vocabEchoRetry",
                    serde_json::json!({
                        "reason": reason,
                        "vocabCount": options.vocabulary.len(),
                        "contextChars": context.chars().count(),
                        "rollingContextChars": rolling_context.chars().count(),
                        "echoChars": output.text.chars().count(),
                    }),
                );
                check_cancel(cancel)?;
                let clean_options = RunOptions {
                    language: self.language.clone(),
                    timestamps,
                    transcript_style,
                    vocabulary: Vec::new(),
                    prompt: None,
                    ..Default::default()
                };
                output = run_session_once(
                    &mut session.inner,
                    &self.cancel,
                    samples,
                    &clean_options,
                    cancel,
                )?;
            }
        }
        // Cohere Transcribe 2 在 auto 语种下按空格切词，中文/日文整句会被合为单个超长词块；
        // 文件模式检测到此类粘连时按文字语种显式补跑一次，既保留多语种自动识别又产出逐字时间。
        if want_words && self.language.is_none() {
            if let Some(explicit_lang) = cjk_auto_word_retry_lang(&output.text, &output.words) {
                check_cancel(cancel)?;
                let explicit_options = RunOptions {
                    language: Some(explicit_lang.to_string()),
                    timestamps: TimestampKind::Word,
                    transcript_style,
                    vocabulary: Vec::new(),
                    prompt: None,
                    ..Default::default()
                };
                if let Ok(retried) = run_session_once(
                    &mut session.inner,
                    &self.cancel,
                    samples,
                    &explicit_options,
                    cancel,
                ) {
                    if !retried.text.is_empty() && retried.words.len() > output.words.len() {
                        output = retried;
                    }
                }
            }
        }
        Ok(output)
    }
}

fn parse_transcript_style(raw: &str) -> TranscriptStyle {
    match raw.trim().to_ascii_lowercase().as_str() {
        "clean" => TranscriptStyle::Clean,
        "verbatim" => TranscriptStyle::Verbatim,
        _ => TranscriptStyle::Default,
    }
}

/// 当词级时间戳里出现包含 ≥6 个无空格汉字/假名的单个词块时，说明对齐器未能对 CJK 文本分词。
fn cjk_auto_word_retry_lang(text: &str, words: &[(String, i64, i64)]) -> Option<&'static str> {
    let has_merged_cjk = words
        .iter()
        .any(|(word, _, _)| word.chars().filter(|ch| is_cjk(*ch) || is_kana(*ch)).count() >= 6);
    if !has_merged_cjk {
        return None;
    }
    let has_kana = text.chars().any(is_kana);
    Some(if has_kana { "ja" } else { "zh" })
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF)
}

fn transcript_to_output(transcript: Transcript) -> TranscribeOutput {
    let words = transcript
        .words
        .into_iter()
        .map(|word| (word.text, word.t0_ms, word.t1_ms))
        .collect();
    TranscribeOutput {
        text: transcript.text.trim().to_string(),
        raw_text: transcript.raw_text,
        words,
    }
}

fn run_session_once(
    session: &mut Session,
    cancel_token: &CancelToken,
    samples: &[f32],
    options: &RunOptions,
    cancel: Option<&CancellationFlag>,
) -> Result<TranscribeOutput, String> {
    cancel_token.reset();
    let done = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        // 原生库在解码步之间轮询自己的取消标记，这里把会话的取消转交过去。
        let watcher = cancel.map(|flag| {
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    if flag.load(Ordering::Acquire) {
                        cancel_token.cancel();
                        return;
                    }
                    std::thread::park_timeout(Duration::from_millis(20));
                }
            })
        });
        let result = session.run(samples, options);
        done.store(true, Ordering::Release);
        if let Some(watcher) = watcher {
            watcher.thread().unpark();
        }
        result
    });
    match result {
        Ok(transcript) => Ok(transcript_to_output(transcript)),
        Err(Error::Aborted { .. }) => Err(CANCELLED.into()),
        // 生成预算用尽或输出开始重复时，已得到的部分仍是有效文本。
        Err(error @ (Error::OutputTruncated { .. } | Error::OutputRepetition { .. })) => {
            transcribe_event(
                "warn",
                "localAsr.incompleteOutput",
                serde_json::json!({ "message": error.to_string() }),
            );
            Ok(error
                .partial()
                .cloned()
                .map(transcript_to_output)
                .unwrap_or(TranscribeOutput {
                    text: String::new(),
                    raw_text: String::new(),
                    words: Vec::new(),
                }))
        }
        Err(error) => Err(format!("本地语音识别失败：{error}")),
    }
}

/// 检测本地 ASR 输出是否触发了 Prompt 复读幻觉（热词词表泄露、个人背景复读或滚动上文复读）。
pub(super) fn detect_prompt_echo(
    text: &str,
    vocabulary: &[String],
    base_context: &str,
    rolling_context: &str,
) -> Option<&'static str> {
    if text.trim().is_empty() {
        return None;
    }
    if !vocabulary.is_empty() && is_vocabulary_echo(text, vocabulary) {
        return Some("vocabulary_echo");
    }
    if !base_context.trim().is_empty() && is_base_context_echo(text, base_context) {
        return Some("context_echo");
    }
    if !rolling_context.trim().is_empty() && is_rolling_context_echo(text, rolling_context) {
        return Some("rolling_context_echo");
    }
    None
}

/// 检测本地 ASR 输出是否为“复读注入热词列表”的幻觉结果。
/// 正常口语夹带 2~3 个热词会伴随大量非热词实词/虚词；热词复读则是几乎全由词表项拼成、
/// 高比例按序复现，或连续密集按注入顺序倾泻 5 个以上热词（即便后面还拼接了复读上文）。
pub(super) fn is_vocabulary_echo(text: &str, vocabulary: &[String]) -> bool {
    if vocabulary.len() < 3 || text.trim().is_empty() {
        return false;
    }
    let vocab_lower: Vec<String> = vocabulary
        .iter()
        .map(|term| term.trim().to_lowercase())
        .filter(|term| !term.is_empty())
        .collect();
    if vocab_lower.len() < 3 {
        return false;
    }

    let tokens = split_echo_tokens(text);
    if tokens.len() < 4 {
        return false;
    }

    enum ClassifiedToken {
        Vocab(usize),
        NonVocab { cjk_chars: usize },
    }

    let mut classified = Vec::with_capacity(tokens.len());
    let mut matched_count = 0usize;
    let mut matched_indices = Vec::new();
    let mut non_vocab_ascii = 0usize;
    let mut non_vocab_cjk_chars = 0usize;

    for tok in &tokens {
        if let Some(idx) = match_vocab_index(tok, &vocab_lower) {
            matched_count += 1;
            matched_indices.push(idx);
            classified.push(ClassifiedToken::Vocab(idx));
        } else if tok.chars().any(is_cjk) {
            let cjk_chars = tok.chars().filter(|c| is_cjk(*c)).count();
            non_vocab_cjk_chars += cjk_chars;
            classified.push(ClassifiedToken::NonVocab { cjk_chars });
        } else {
            non_vocab_ascii += 1;
            classified.push(ClassifiedToken::NonVocab { cjk_chars: 0 });
        }
    }

    if matched_count < 4 {
        return false;
    }

    let in_order_run = longest_increasing_subsequence(&matched_indices);
    let non_vocab_units = non_vocab_ascii + non_vocab_cjk_chars;

    // 规则 A：几乎全由热词组成（允许夹杂 1~2 个漏匹配或变形词）。
    let almost_all_vocab = non_vocab_cjk_chars <= 2
        && non_vocab_ascii <= 2
        && matched_count >= non_vocab_units.saturating_mul(2);
    // 规则 B：至少 4 个词按注入词表顺序复现，且热词占比 >= 75%。
    let ordered_echo =
        in_order_run >= 4 && matched_count.saturating_mul(4) >= (matched_count + non_vocab_units).saturating_mul(3);
    // 规则 C：局部高密度按注入顺序连续倾泻 >= 5 个热词（区间内最多允许 2 个非词表残片/汉字）。
    // 专门拦截「先背整串热词、紧接着再背滚动上文」导致整段热词占比被稀释的复合幻觉。
    let mut ordered_burst = false;
    for start in 0..classified.len() {
        let ClassifiedToken::Vocab(mut last_idx) = classified[start] else {
            continue;
        };
        let mut run = 1usize;
        let mut gap_tokens = 0usize;
        let mut gap_cjk = 0usize;
        let mut total_non_vocab_tokens = 0usize;
        let mut total_non_vocab_cjk = 0usize;
        for token in &classified[start + 1..] {
            match *token {
                ClassifiedToken::Vocab(idx) if idx > last_idx => {
                    run += 1;
                    last_idx = idx;
                    gap_tokens = 0;
                    gap_cjk = 0;
                    if run >= 5 {
                        ordered_burst = true;
                        break;
                    }
                }
                ClassifiedToken::Vocab(_) => break,
                ClassifiedToken::NonVocab { cjk_chars } => {
                    gap_tokens += 1;
                    gap_cjk += cjk_chars;
                    total_non_vocab_tokens += 1;
                    total_non_vocab_cjk += cjk_chars;
                    if gap_tokens > 1
                        || gap_cjk > 2
                        || total_non_vocab_tokens > 2
                        || total_non_vocab_cjk > 2
                    {
                        break;
                    }
                }
            }
        }
        if ordered_burst {
            break;
        }
    }

    almost_all_vocab || ordered_echo || ordered_burst
}

/// 检测本地 ASR 是否复读传入的个人背景（`customization.context`）。
/// 除长子串复读外，若较短的个人背景（≥ 6 字）几乎整段被原样复读，也一并拦截。
pub(super) fn is_base_context_echo(text: &str, base_context: &str) -> bool {
    let text_chars = normalize_echo_chars(text);
    let ctx_chars = normalize_echo_chars(base_context);
    if text_chars.len() < 6 || ctx_chars.len() < 6 {
        return false;
    }
    let lcs = longest_common_substring_len(&text_chars, &ctx_chars);
    lcs >= 18
        || (lcs >= 12 && lcs.saturating_mul(2) >= text_chars.len())
        || (lcs == ctx_chars.len() && lcs.saturating_mul(4) >= text_chars.len().saturating_mul(3))
}

/// 检测本地 ASR 是否直接照抄前一段传入的 `rolling_context`（去标点与空白后比对最长公共子串）。
pub(super) fn is_rolling_context_echo(text: &str, rolling_context: &str) -> bool {
    let text_chars = normalize_echo_chars(text);
    let ctx_chars = normalize_echo_chars(rolling_context);
    if text_chars.len() < 12 || ctx_chars.len() < 12 {
        return false;
    }
    let lcs = longest_common_substring_len(&text_chars, &ctx_chars);
    lcs >= 18 || (lcs >= 12 && lcs.saturating_mul(2) >= text_chars.len())
}

fn normalize_echo_chars(text: &str) -> Vec<char> {
    text.chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || is_cjk(*ch))
        .flat_map(char::to_lowercase)
        .collect()
}

fn longest_common_substring_len(a: &[char], b: &[char]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    let mut best = 0usize;
    for &ca in a {
        for (j, &cb) in b.iter().enumerate() {
            if ca == cb {
                let len = prev[j] + 1;
                curr[j + 1] = len;
                if len > best {
                    best = len;
                }
            } else {
                curr[j + 1] = 0;
            }
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    best
}

fn match_vocab_index(tok: &str, vocab_lower: &[String]) -> Option<usize> {
    if let Some(idx) = vocab_lower.iter().position(|v| v == tok) {
        return Some(idx);
    }
    // 兼容模型对英文词尾增减 1~2 位数字/字符的轻度变形（如 Gemini -> gemini4）。
    if tok.is_ascii() && tok.len() >= 4 {
        return vocab_lower.iter().position(|v| {
            v.is_ascii()
                && v.len() >= 4
                && ((tok.starts_with(v.as_str()) && tok.len() - v.len() <= 2)
                    || (v.starts_with(tok) && v.len() - tok.len() <= 2))
        });
    }
    None
}

fn split_echo_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_kind: u8 = 0; // 1 = ascii alnum, 2 = cjk
    let flush = |buf: &mut String, dest: &mut Vec<String>| {
        if !buf.is_empty() {
            dest.push(buf.to_lowercase());
            buf.clear();
        }
    };
    for ch in text.chars() {
        let kind = if ch.is_ascii_alphanumeric() || ch == '-' {
            1
        } else if is_cjk(ch) {
            2
        } else {
            0
        };
        if kind == 0 {
            flush(&mut cur, &mut out);
            cur_kind = 0;
        } else if cur_kind != 0 && cur_kind != kind {
            flush(&mut cur, &mut out);
            cur.push(ch);
            cur_kind = kind;
        } else {
            cur.push(ch);
            cur_kind = kind;
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn longest_increasing_subsequence(nums: &[usize]) -> usize {
    let mut tails: Vec<usize> = Vec::new();
    for &x in nums {
        let pos = tails.partition_point(|&v| v < x);
        if pos == tails.len() {
            tails.push(x);
        } else {
            tails[pos] = x;
        }
    }
    tails.len()
}

/// 跨句段传递给本地识别模型的近期文本窗口上限（按字符数截断），保持术语与语境连贯同时控制提示长度。
pub(super) const MAX_ROLLING_CONTEXT_CHARS: usize = 80;

pub(super) fn append_rolling_context(buf: &mut String, segment_text: &str, max_chars: usize) {
    let text = segment_text.trim();
    if text.is_empty() || max_chars == 0 {
        return;
    }
    if buf.chars().last().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && text.chars().next().is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        buf.push(' ');
    }
    buf.push_str(text);
    let total = buf.chars().count();
    if total > max_chars {
        if let Some((byte_idx, _)) = buf.char_indices().nth(total - max_chars) {
            buf.drain(..byte_idx);
        }
        // 若截断点落在一句话中间，尽量推进到前 20 字内的子句分隔符后，避免向 ASR 注入残词开头。
        let min_keep = max_chars / 2;
        if let Some(cut_after) = buf
            .char_indices()
            .take(20)
            .find_map(|(idx, ch)| {
                matches!(ch, '。' | '？' | '！' | '，' | '；' | '\n')
                    .then_some(idx + ch.len_utf8())
            })
        {
            let rest = buf[cut_after..].trim_start();
            if rest.chars().count() >= min_keep {
                let trim_offset = buf.len() - rest.len();
                buf.drain(..trim_offset);
            }
        }
    }
}

pub(super) fn merge_prompt_context(base: &str, rolling: &str) -> Option<String> {
    let base = base.trim();
    let rolling = rolling.trim();
    match (base.is_empty(), rolling.is_empty()) {
        (true, true) => None,
        (false, true) => Some(base.to_string()),
        (true, false) => Some(rolling.to_string()),
        (false, false) => Some(format!("{base}\n{rolling}")),
    }
}

/// 合并用户全局热词与本次听写的屏幕动态热词：用户热词优先，按不区分大小写去重。
pub(super) fn merge_vocabulary<'a>(
    globals: impl IntoIterator<Item = &'a str>,
    dynamic_vocab: &[String],
) -> Vec<String> {
    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    for text in globals {
        let text = text.trim();
        if !text.is_empty() && seen.insert(text.to_lowercase()) {
            merged.push(text.to_string());
        }
    }
    for term in dynamic_vocab {
        let text = term.trim();
        if !text.is_empty() && seen.insert(text.to_lowercase()) {
            merged.push(text.to_string());
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_global_hotwords_before_dynamic_terms_without_case_duplicates() {
        let globals = ["Claude", "子代理"];
        let dynamic = vec![
            "claude".into(),
            "Neon".into(),
            "Hydrogen".into(),
            "子代理".into(),
            "星辰AI".into(),
        ];
        assert_eq!(
            merge_vocabulary(globals, &dynamic),
            vec!["Claude", "子代理", "Neon", "Hydrogen", "星辰AI"]
        );
    }

    #[test]
    fn detects_vocabulary_echo_without_flagging_normal_speech() {
        let vocab: Vec<String> = [
            "AlphaOS", "Agent", "工具箱", "Artifacts", "WorkSpace", "Nova",
            "Redesign", "Software", "Model", "Prototype", "Fluid", "Morph",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        // 整串复读注入词表（含轻微变形 Model4 与末尾标点）必须命中。
        assert!(is_vocabulary_echo(
            "AlphaOS Agent 工具箱 Artifacts WorkSpace Nova Redesign Software Model4 Prototype Fluid Morph。",
            &vocab,
        ));
        // 短段按序复读前 4 项也应命中。
        assert!(is_vocabulary_echo("AlphaOS Agent 工具箱 Artifacts", &vocab));

        // 正常中文提问里带 3 个热词，绝不误判。
        assert!(!is_vocabulary_echo("帮我看看 Nova 和 WorkSpace 的工具箱怎么用", &vocab));
        // 正常英文问句里带 3 个热词，绝不误判。
        assert!(!is_vocabulary_echo("How does Nova use WorkSpace Artifacts", &vocab));
        // 仅提及 2 个热词的短语不误判。
        assert!(!is_vocabulary_echo("Nova WorkSpace", &vocab));
        // 正常句子按序提及 5 个热词但由正常中文实词连接，不误判。
        assert!(!is_vocabulary_echo(
            "帮我在 AlphaOS 里用 Agent 打开工具箱查看 Artifacts 再回到 WorkSpace",
            &vocab,
        ));
    }

    #[test]
    fn detects_compound_vocab_and_rolling_context_echo_without_false_positives() {
        let vocab: Vec<String> = [
            "AlphaOS", "Agent", "工具箱", "Artifacts", "WorkSpace", "Nova", "Redesign",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let rolling = "看看有没有一个插件可以装在本地客户端上实现很方便的操作并且要真的顺手那种";

        // 复合幻觉：连续按序吐出热词，紧接着复读大段滚动上文（整段热词占比远低于 75%）。
        assert_eq!(
            detect_prompt_echo(
                "AlphaOS Agent 工具箱 Artifacts WorkSpace Nova Redesign 看看有没有一个插件可以装在本地客户端上实现很方便的操作",
                &vocab,
                "",
                rolling,
            ),
            Some("vocabulary_echo"),
        );

        // 纯滚动上文复读（无热词）：照抄前一段 20+ 字。
        assert_eq!(
            detect_prompt_echo(
                "有没有一个插件可以装在本地客户端上实现很方便的操作，或者别的方案？",
                &vocab,
                "",
                rolling,
            ),
            Some("rolling_context_echo"),
        );

        // 正常续说仅复用了前一段中的短名词短语（< 12 字），绝不误判。
        assert_eq!(
            detect_prompt_echo("本地客户端上装完以后记得重启一下看看效果", &vocab, "", rolling),
            None,
        );
    }

    #[test]
    fn detects_personal_context_echo_without_flagging_normal_speech() {
        let bio = "我从事软件开发，平时常聊代码、架构、Git 与主流开发框架，表达希望简洁准确。";

        // 整句原样复读个人背景必须命中。
        assert_eq!(
            detect_prompt_echo(bio, &[], bio, ""),
            Some("context_echo"),
        );
        // 复读其中大段片段（含轻微标点变化）必须命中。
        assert_eq!(
            detect_prompt_echo("平时常聊代码架构Git与主流开发框架，表达希望简洁准确", &[], bio, ""),
            Some("context_echo"),
        );
        // 较短的个人背景被整句原样复读也应命中。
        let short_bio = "我从事软件开发";
        assert_eq!(
            detect_prompt_echo("我从事软件开发。", &[], short_bio, ""),
            Some("context_echo"),
        );
        // 正常口述仅提及背景里的少量术语，绝不误判。
        assert_eq!(
            detect_prompt_echo("今天帮我看一下这个 Git 分支的架构代码", &[], bio, ""),
            None,
        );
    }

    #[test]
    fn detects_merged_cjk_words_for_auto_timestamp_retry() {
        assert_eq!(
            cjk_auto_word_retry_lang("今天天气不错。", &[("今天天气不错。".into(), 0, 1200)]),
            Some("zh")
        );
        assert_eq!(
            cjk_auto_word_retry_lang(
                "今日はとても良い天気です。",
                &[("今日はとても良い天気です。".into(), 0, 2000)],
            ),
            Some("ja")
        );
        // 已经拆成单字或英文分词时不需要重跑。
        assert_eq!(
            cjk_auto_word_retry_lang(
                "今天天气不错。",
                &[("今".into(), 0, 150), ("天".into(), 150, 300)],
            ),
            None
        );
        assert_eq!(
            cjk_auto_word_retry_lang(
                "Hello world from Cohere.",
                &[("Hello".into(), 0, 200), ("world".into(), 200, 500)],
            ),
            None
        );
    }

    #[test]
    fn gpu_change_distinguishes_monitor_hotplug_from_driver_reset() {
        let base = GpuAdapterIdentity {
            luid_low: 0x1001,
            luid_high: 0,
            umd_version: 3200150000,
        };
        // 普通插拔显示器/分辨率变化：LUID 与驱动版本一致，不得误判为驱动重置。
        assert_eq!(classify_gpu_change(Some(base), Some(base)), GpuChange::Unchanged);
        assert_eq!(classify_gpu_change(None, None), GpuChange::Unchanged);
        // 显卡驱动更新后分配新 LUID 或 UMD 版本变化：必须识别为驱动重置。
        assert_eq!(
            classify_gpu_change(
                Some(base),
                Some(GpuAdapterIdentity {
                    luid_low: 0x2002,
                    ..base
                }),
            ),
            GpuChange::DriverReset,
        );
        assert_eq!(
            classify_gpu_change(
                Some(base),
                Some(GpuAdapterIdentity {
                    umd_version: 3200160000,
                    ..base
                }),
            ),
            GpuChange::DriverReset,
        );
        // 驱动卸载中途独显暂时消失：识别为驱动重置。
        assert_eq!(classify_gpu_change(Some(base), None), GpuChange::DriverReset);
        // 独显重新上线：识别为 Appeared，便于重启润色子进程重新拿回 GPU。
        assert_eq!(classify_gpu_change(None, Some(base)), GpuChange::Appeared);
    }

    #[test]
    fn detects_gpu_driver_failure_error_messages() {
        assert!(looks_like_gpu_driver_error("ggml_vulkan: vk::DeviceLostError"));
        assert!(looks_like_gpu_driver_error("VK_ERROR_OUT_OF_DEVICE_MEMORY"));
        assert!(looks_like_gpu_driver_error("NVIDIA OpenGL driver out of memory"));
        assert!(!looks_like_gpu_driver_error("本地语音识别已取消"));
        assert!(!looks_like_gpu_driver_error("找不到模型文件"));
    }
}
