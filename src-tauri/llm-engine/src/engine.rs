//! llama.cpp 上的单会话文本改写：静态提示词与已口述的文字留检查点，每次只算新增部分；
//! 生成时用草稿批量验证（见 `draft`）。贪心解码；批量与逐个计算有浮点误差，极少数势均力敌的位置可能选到另一个 token。

use crate::draft::{propose, Reference};
use llama_cpp_sys_2 as sys;
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::time::Instant;

/// 只用一个序列：循环状态的回滚快照按序列分配，多一个序列就多占一份显存。
const WORK: i32 = 0;
/// 两个检查点：提示词里听写开始就确定的部分算完时，和已口述文字算完时。
const HEAD: usize = 0;
const BODY: usize = 1;
/// 平常一次前向验证的草稿 token 数。加载参数里的 `draft_tokens` 更长时，只在照抄上一版结果
/// 连续全中时用它：批量越大每个 token 越便宜，但猜不中的话整批白算。
const SHORT_DRAFT: usize = 7;
/// 检查点离字符串末尾留出的 token 数：拼上后续文字时，交界处的分词可能变化。
const HEAD_MARGIN: usize = 2;
const BODY_MARGIN: usize = 3;
/// 预先整理的提示词分块计算，块与块之间给语音识别让出显卡。块越小让得越及时，
/// 但每块都有固定开销；实测见 `docs/experience/本地识别与整理模型共用显卡的调度.md`。
const SPECULATIVE_PREFILL_CHUNK: usize = 64;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoadRequest {
    pub(crate) model: String,
    pub(crate) gpu: bool,
    pub(crate) threads: i32,
    pub(crate) context_tokens: u32,
    /// 一次前向最多验证的草稿 token 数，见 `SHORT_DRAFT`。
    pub(crate) draft_tokens: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunRequest {
    /// 提示词里听写开始时就确定的部分。
    pub(crate) head: String,
    /// 随口述增长的部分。
    pub(crate) body: String,
    /// 收尾部分，直到模型开始输出的位置。
    pub(crate) tail: String,
    /// 口述原文，输出多半照抄它。
    pub(crate) source: String,
    /// 同一段话上一版的整理结果，没有时为空。
    pub(crate) previous: String,
    pub(crate) max_tokens: usize,
    /// 边说边做的预先整理：正式请求一到就让路。
    pub(crate) speculative: bool,
    /// 可选停止序列：生成文本命中任一序列时立即截断并返回。
    #[serde(default)]
    pub(crate) stop: Vec<String>,
    /// 可选命名检查点键：命中时优先从 `ime_prefix` 状态快照恢复。
    #[serde(default)]
    pub(crate) prefix_key: Option<String>,
    /// 标记为输入法侧请求：绝不覆写听写专用的 `HEAD`/`BODY` 检查点。
    #[serde(default)]
    pub(crate) ime: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WarmPrefixRequest {
    pub(crate) prefix_key: String,
    pub(crate) prefix: String,
    #[serde(default = "default_true")]
    pub(crate) speculative: bool,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WarmPrefixOutcome {
    pub(crate) cancelled: bool,
    pub(crate) hit: bool,
    pub(crate) prefix_tokens: usize,
    pub(crate) elapsed_ms: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScoreRequest {
    #[serde(default)]
    pub(crate) prefix_key: Option<String>,
    /// 可选纯屏幕上下文前缀：未命中缓存时仅以此前缀写入命名检查点，
    /// 防止把含前文与 `assistant` 尾部的完整打分串覆写进共享屏幕前缀快照。
    #[serde(default)]
    pub(crate) screen_prefix: Option<String>,
    pub(crate) prefix: String,
    pub(crate) candidates: Vec<String>,
    #[serde(default = "default_true")]
    pub(crate) speculative: bool,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScoreOutcome {
    pub(crate) cancelled: bool,
    pub(crate) scores: Vec<f32>,
    pub(crate) prefix_hit: bool,
    pub(crate) prefix_tokens: usize,
    pub(crate) elapsed_ms: f64,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct VramStatus {
    pub(crate) local_used_mb: u64,
    pub(crate) non_local_used_mb: u64,
    pub(crate) demoted: bool,
}

/// 判定 Windows WDDM 是否已将本进程的专用显存分配降级换出（或加载期已大片溢入）系统共享内存：
/// 1. 运行期换出：专用显存基线足够大、共享内存较加载基线明显增长且专用显存同步回落；
/// 2. 加载期溢出：独立显存加载下共享内存绝对占用远超常规 staging buffer（>= 768 MB 且占本地显存 1/4 以上）。
#[cfg(any(windows, test))]
fn is_vram_demoted(
    baseline_local_mb: u64,
    baseline_non_local_mb: u64,
    current_local_mb: u64,
    current_non_local_mb: u64,
) -> bool {
    const MIN_BASELINE_LOCAL_MB: u64 = 512;
    const DEMOTION_DELTA_MB: u64 = 256;
    const LOAD_SPILL_NON_LOCAL_MB: u64 = 768;
    if baseline_local_mb < MIN_BASELINE_LOCAL_MB {
        return false;
    }
    let non_local_growth = current_non_local_mb.saturating_sub(baseline_non_local_mb);
    let local_drop = baseline_local_mb.saturating_sub(current_local_mb);
    let runtime_demoted =
        non_local_growth >= DEMOTION_DELTA_MB && local_drop >= DEMOTION_DELTA_MB;
    let load_spilled = current_non_local_mb >= LOAD_SPILL_NON_LOCAL_MB
        && current_non_local_mb.saturating_mul(4) >= current_local_mb;
    runtime_demoted || load_spilled
}

/// 计算可安全向 WDDM 申报的显存最小工作集保留量（字节）：
/// 仅在剩余预算充裕（>= 1 GiB）且不超过系统允许上限时申请，避免与前台高负载程序争抢显存。
#[cfg(any(windows, test))]
fn compute_vram_reservation_bytes(
    budget_bytes: u64,
    current_usage_bytes: u64,
    available_for_reservation_bytes: u64,
) -> u64 {
    const MIN_HEADROOM_BYTES: u64 = 1024 * 1024 * 1024;
    if current_usage_bytes == 0 || available_for_reservation_bytes == 0 {
        return 0;
    }
    if budget_bytes.saturating_sub(current_usage_bytes) < MIN_HEADROOM_BYTES {
        return 0;
    }
    current_usage_bytes.min(available_for_reservation_bytes)
}

#[cfg(windows)]
struct DxgiVramMonitor {
    adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter3,
    baseline_local_mb: u64,
    baseline_non_local_mb: u64,
    reserved_mb: u64,
}

#[cfg(windows)]
impl DxgiVramMonitor {
    fn attach(gpu_device_hint: Option<&str>) -> Option<Self> {
        use windows::core::Interface;
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
            DXGI_QUERY_VIDEO_MEMORY_INFO,
        };

        const MIN_DISCRETE_VRAM_BYTES: u64 = 2048 * 1024 * 1024;
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
        let hint_lower = gpu_device_hint
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let mut matched: Option<(u64, IDXGIAdapter3)> = None;
        let mut largest: Option<(u64, IDXGIAdapter3)> = None;
        for index in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            let dedicated = desc.DedicatedVideoMemory as u64;
            if software || dedicated < MIN_DISCRETE_VRAM_BYTES {
                continue;
            }
            let Ok(adapter3) = adapter.cast::<IDXGIAdapter3>() else {
                continue;
            };
            let name = String::from_utf16_lossy(&desc.Description)
                .trim_end_matches(char::from(0))
                .trim()
                .to_ascii_lowercase();
            if hint_lower
                .as_deref()
                .is_some_and(|hint| name.contains(hint) || hint.contains(&name))
                && matched.as_ref().is_none_or(|(prev, _)| dedicated > *prev)
            {
                matched = Some((dedicated, adapter3.clone()));
            }
            if largest.as_ref().is_none_or(|(prev, _)| dedicated > *prev) {
                largest = Some((dedicated, adapter3));
            }
        }
        let (_, adapter) = matched.or(largest)?;
        let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let mut non_local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe {
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)
                .ok()?;
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut non_local)
                .ok()?;
        }
        let reserve_bytes = compute_vram_reservation_bytes(
            local.Budget,
            local.CurrentUsage,
            local.AvailableForReservation,
        );
        let reserved_mb = if reserve_bytes > 0
            && unsafe {
                adapter.SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, reserve_bytes)
            }
            .is_ok()
        {
            reserve_bytes / (1024 * 1024)
        } else {
            0
        };
        Some(Self {
            adapter,
            baseline_local_mb: local.CurrentUsage / (1024 * 1024),
            baseline_non_local_mb: non_local.CurrentUsage / (1024 * 1024),
            reserved_mb,
        })
    }

    fn query(&self) -> VramStatus {
        use windows::Win32::Graphics::Dxgi::{
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
            DXGI_QUERY_VIDEO_MEMORY_INFO,
        };
        let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let mut non_local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let ok = unsafe {
            self.adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)
                .is_ok()
                && self
                    .adapter
                    .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut non_local)
                    .is_ok()
        };
        if !ok {
            return VramStatus {
                local_used_mb: self.baseline_local_mb,
                non_local_used_mb: self.baseline_non_local_mb,
                demoted: false,
            };
        }
        let local_used_mb = local.CurrentUsage / (1024 * 1024);
        let non_local_used_mb = non_local.CurrentUsage / (1024 * 1024);
        let demoted = is_vram_demoted(
            self.baseline_local_mb,
            self.baseline_non_local_mb,
            local_used_mb,
            non_local_used_mb,
        );
        VramStatus {
            local_used_mb,
            non_local_used_mb,
            demoted,
        }
    }
}

#[cfg(windows)]
impl Drop for DxgiVramMonitor {
    fn drop(&mut self) {
        if self.reserved_mb > 0 {
            use windows::Win32::Graphics::Dxgi::DXGI_MEMORY_SEGMENT_GROUP_LOCAL;
            unsafe {
                let _ = self
                    .adapter
                    .SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, 0);
            }
        }
    }
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunOutcome {
    pub(crate) text: String,
    pub(crate) cancelled: bool,
    pub(crate) prompt_tokens: usize,
    /// 提示词里这次真正计算的 token 数，其余来自检查点。
    pub(crate) prompt_evaluated: usize,
    pub(crate) output_tokens: usize,
    /// 生成阶段的前向次数；草稿全中时远小于输出 token 数。
    pub(crate) forward_passes: usize,
    pub(crate) prompt_ms: f64,
    pub(crate) generate_ms: f64,
    pub(crate) gpu_local_used_mb: u64,
    pub(crate) gpu_non_local_used_mb: u64,
    pub(crate) vram_demoted: bool,
}

pub(crate) struct Engine {
    model: *mut sys::llama_model,
    context: *mut sys::llama_context,
    vocab: *const sys::llama_vocab,
    /// 当前绑定在 `WORK` 序列上的 backend greedy sampler；`score` 解绑时立即释放并在切回 `run` 时重建，
    /// 避免重复传入 `is_init == true` 的 sampler 触发 `llama_sampler_chain_backend_init` 断言崩溃。
    sampler: *mut sys::llama_sampler,
    sampler_attached: bool,
    vocab_size: usize,
    batch: sys::llama_batch,
    context_tokens: usize,
    draft_tokens: usize,
    on_gpu: bool,
    gpu_device: Option<String>,
    gpu_total_mb: u64,
    gpu_free_mb: u64,
    checkpoints: [Checkpoint; 2],
    /// 供输入法屏幕上下文复用的独立命名状态快照，不干扰听写 `HEAD/BODY` 检查点。
    ime_prefix_checkpoint: Option<NamedCheckpoint>,
    /// 加载各阶段的耗时（毫秒）：读权重并传到显卡、建推理上下文、预热。
    load_stages: [u64; 3],
    #[cfg(windows)]
    vram_monitor: Option<DxgiVramMonitor>,
}

/// 某段提示词算完时的模型状态，存在内存里。
#[derive(Default)]
struct Checkpoint {
    tokens: Vec<i32>,
    state: Vec<u8>,
}

/// 带业务键的前缀状态快照；保存纯屏幕上下文前缀算完时的状态（便于 `score` 与 `run` 共同复用）。
struct NamedCheckpoint {
    key: String,
    tokens: Vec<i32>,
    state: Vec<u8>,
}

/// 创建全新未初始化（`is_init == false`）的 greedy sampler chain。
unsafe fn create_greedy_sampler() -> *mut sys::llama_sampler {
    let sampler = sys::llama_sampler_chain_init(sys::llama_sampler_chain_default_params());
    sys::llama_sampler_chain_add(sampler, sys::llama_sampler_init_greedy());
    sampler
}

/// `score` 时决定如何基于已有 `ime_prefix_checkpoint` 与可选 `screen_prefix` 计划增量评估：
/// 仅在缓存未命中且提供了 `screen_prefix` 时更新命名检查点，已命中同窗口屏幕前缀时绝不覆写。
#[derive(Debug, PartialEq, Eq)]
enum ScorePrefixPlan {
    /// 精确命中或前缀命中已有命名检查点：先恢复 `restored_len`，再增量评估剩余 token，不覆写检查点。
    ReuseExisting { restored_len: usize },
    /// 未命中缓存但提供了纯屏幕前缀：先评估 `save_len` 写入命名检查点，再评估剩余 token。
    BuildAndCacheScreen { save_len: usize },
    /// 无可缓存屏幕前缀：直接从头评估全部 `cache_tokens`，不改动命名检查点。
    EvaluateWithoutCaching,
}

fn plan_score_prefix(
    existing: Option<(&str, &[i32])>,
    prefix_key: Option<&str>,
    cache_tokens: &[i32],
    screen_tokens: Option<&[i32]>,
) -> ScorePrefixPlan {
    if let Some((saved_key, saved_tokens)) = existing {
        let key_ok = prefix_key.is_none_or(|k| saved_key == k);
        if key_ok && !saved_tokens.is_empty() && cache_tokens.starts_with(saved_tokens) {
            return ScorePrefixPlan::ReuseExisting {
                restored_len: saved_tokens.len(),
            };
        }
    }
    if prefix_key.is_some() {
        if let Some(st) = screen_tokens {
            let shared = common_prefix(cache_tokens, st);
            if shared > 0 {
                return ScorePrefixPlan::BuildAndCacheScreen { save_len: shared };
            }
        }
    }
    ScorePrefixPlan::EvaluateWithoutCaching
}

/// 计算全词表 logits 的数值稳定 `(max_val, ln(sum(exp(v - max_val))))`。
/// 保留两项分离避免大 `max_val` 下的 `f32` 精度损失；跳过小于 `max_val - 25.0` 的极小项。
fn log_sum_exp_parts(logits: &[f32]) -> Option<(f32, f32)> {
    if logits.is_empty() {
        return None;
    }
    let mut max_val = f32::NEG_INFINITY;
    for &v in logits {
        if v.is_finite() && v > max_val {
            max_val = v;
        }
    }
    if !max_val.is_finite() {
        return None;
    }
    let cutoff = max_val - 25.0;
    let mut sum_exp = 0.0f64;
    for &v in logits {
        if v >= cutoff && v.is_finite() {
            sum_exp += ((v - max_val) as f64).exp();
        }
    }
    if sum_exp <= 0.0 {
        return None;
    }
    Some((max_val, sum_exp.ln() as f32))
}

/// 从全词表 logits 中计算目标 token 的数值稳定 log-softmax。
fn log_softmax_target(logits: &[f32], target: usize) -> f32 {
    if logits.is_empty() || target >= logits.len() {
        return f32::NEG_INFINITY;
    }
    let target_val = logits[target];
    if !target_val.is_finite() {
        return f32::NEG_INFINITY;
    }
    let Some((max_val, ln_sum_exp)) = log_sum_exp_parts(logits) else {
        return f32::NEG_INFINITY;
    };
    (target_val - max_val) - ln_sum_exp
}

/// 若文本命中任一停止序列，返回最早命中位置并截断之前的内容。
fn trim_at_stop_sequence<'a>(text: &'a str, stops: &[String]) -> Option<&'a str> {
    if stops.is_empty() {
        return None;
    }
    let mut earliest: Option<usize> = None;
    for stop in stops {
        if stop.is_empty() {
            continue;
        }
        if let Some(pos) = text.find(stop.as_str()) {
            earliest = Some(match earliest {
                Some(prev) => prev.min(pos),
                None => pos,
            });
        }
    }
    earliest.map(|idx| &text[..idx])
}

/// 将前缀切分为「可持久化的检查点前缀（少 1 个 token）」与「尾 token」，
/// 便于恢复状态后以单次前向直接获得首候选 token 的 logits。
fn split_prefix_for_scoring(tokens: &[i32]) -> (&[i32], Option<i32>) {
    match tokens.split_last() {
        Some((&last, head)) => (head, Some(last)),
        None => (&[], None),
    }
}

unsafe extern "C" fn log_warnings(
    level: sys::ggml_log_level,
    text: *const std::os::raw::c_char,
    _: *mut std::os::raw::c_void,
) {
    if text.is_null() {
        return;
    }
    if level == sys::GGML_LOG_LEVEL_WARN || level == sys::GGML_LOG_LEVEL_ERROR {
        eprint!("{}", std::ffi::CStr::from_ptr(text).to_string_lossy());
    }
}

/// 权重是内存映射读进来的，传到显卡之后这些页还挂在进程名下，任务管理器里看着像占了几个 GB。
/// 让系统把暂时不用的页收回去；之后真用到的页会再读进来。模型在处理器上时权重就是工作内存，不做。
/// Apple 芯片的统一内存里，Metal 直接使用这些映射页，不存在拷贝后残留的问题。
#[cfg(windows)]
fn release_load_pages() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetProcessWorkingSetSize(process: *mut std::ffi::c_void, min: usize, max: usize) -> i32;
    }
    unsafe {
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

fn common_prefix(a: &[i32], b: &[i32]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// 查询当前已注册的首选 GPU/核显设备名称与显存（MB），用于诊断排查选卡与显存余量。
unsafe fn query_gpu_device() -> (Option<String>, u64, u64) {
    let dev = {
        let discrete = sys::ggml_backend_dev_by_type(sys::GGML_BACKEND_DEVICE_TYPE_GPU);
        if !discrete.is_null() {
            discrete
        } else {
            sys::ggml_backend_dev_by_type(sys::GGML_BACKEND_DEVICE_TYPE_IGPU)
        }
    };
    if dev.is_null() {
        return (None, 0, 0);
    }
    let name_ptr = {
        let desc = sys::ggml_backend_dev_description(dev);
        if !desc.is_null() {
            desc
        } else {
            sys::ggml_backend_dev_name(dev)
        }
    };
    let name = (!name_ptr.is_null())
        .then(|| std::ffi::CStr::from_ptr(name_ptr).to_string_lossy().trim().to_string())
        .filter(|s| !s.is_empty());
    let mut free = 0usize;
    let mut total = 0usize;
    sys::ggml_backend_dev_memory(dev, &mut free, &mut total);
    (name, (total as u64) / (1024 * 1024), (free as u64) / (1024 * 1024))
}

impl Engine {
    /// 模型是否跑在显卡上。
    pub(crate) fn on_gpu(&self) -> bool {
        self.on_gpu
    }

    pub(crate) fn gpu_device(&self) -> Option<&str> {
        self.gpu_device.as_deref()
    }

    pub(crate) fn gpu_total_mb(&self) -> u64 {
        self.gpu_total_mb
    }

    pub(crate) fn gpu_free_mb(&self) -> u64 {
        self.gpu_free_mb
    }

    pub(crate) fn load_stages(&self) -> [u64; 3] {
        self.load_stages
    }

    pub(crate) fn vram_status(&self) -> VramStatus {
        #[cfg(windows)]
        {
            if let Some(monitor) = self.vram_monitor.as_ref() {
                return monitor.query();
            }
        }
        VramStatus::default()
    }

    pub(crate) fn vram_reserved_mb(&self) -> u64 {
        #[cfg(windows)]
        {
            return self.vram_monitor.as_ref().map_or(0, |m| m.reserved_mb);
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    pub(crate) fn load(request: &LoadRequest) -> Result<Self, String> {
        if !(128..=131_072).contains(&request.context_tokens) {
            return Err(format!(
                "context_tokens 超出允许范围（128..=131072）：{}",
                request.context_tokens
            ));
        }
        if request.draft_tokens >= request.context_tokens {
            return Err(format!(
                "draft_tokens ({}) 必须小于 context_tokens ({})",
                request.draft_tokens, request.context_tokens
            ));
        }
        let path = CString::new(request.model.as_str()).map_err(|_| "模型路径含空字符")?;
        unsafe {
            sys::llama_log_set(Some(log_warnings), std::ptr::null_mut());
            sys::llama_backend_init();
            let on_gpu = request.gpu && sys::llama_supports_gpu_offload();
            let mut model_params = sys::llama_model_default_params();
            model_params.n_gpu_layers = if on_gpu { 999 } else { 0 };
            let started = Instant::now();
            let model = sys::llama_model_load_from_file(path.as_ptr(), model_params);
            if model.is_null() {
                return Err(format!("加载模型失败：{}", request.model));
            }
            let mut params = sys::llama_context_default_params();
            let model_ms = started.elapsed().as_millis() as u64;
            params.n_ctx = request.context_tokens;
            params.n_batch = request.context_tokens;
            params.n_seq_max = 1;
            // 混合结构的模型带循环状态，回滚被否决的草稿靠逐 token 快照，数量就是草稿上限。
            params.n_rs_seq = request.draft_tokens;
            params.n_threads = request.threads;
            params.n_threads_batch = request.threads;
            params.no_perf = true;
            // 取最大值放在显卡上做：每个位置只读回一个 token，不用把整张词表的分数拷回内存。
            let sampler = create_greedy_sampler();
            let mut sampler_config = sys::llama_sampler_seq_config {
                seq_id: WORK,
                sampler,
            };
            params.samplers = &mut sampler_config;
            params.n_samplers = 1;
            params.n_outputs_max_per_seq = request.draft_tokens + 1;
            // 不设的话后端按「整批每个位置都要输出」预留缓冲，白占近 1 GB 显存。
            params.n_outputs_max = request.draft_tokens + 1;
            let context = sys::llama_init_from_model(model, params);
            if context.is_null() {
                sys::llama_sampler_free(sampler);
                sys::llama_model_free(model);
                return Err("创建推理上下文失败".into());
            }
            let vocab = sys::llama_model_get_vocab(model);
            let raw_vocab_size = sys::llama_vocab_n_tokens(vocab);
            if raw_vocab_size <= 0 {
                sys::llama_free(context);
                sys::llama_sampler_free(sampler);
                sys::llama_model_free(model);
                return Err("模型词表大小无效".into());
            }
            let mut engine = Self {
                model,
                context,
                vocab,
                sampler,
                sampler_attached: true,
                vocab_size: raw_vocab_size as usize,
                batch: sys::llama_batch_init(request.context_tokens as i32, 0, 1),
                context_tokens: request.context_tokens as usize,
                draft_tokens: request.draft_tokens as usize,
                on_gpu,
                gpu_device: None,
                gpu_total_mb: 0,
                gpu_free_mb: 0,
                checkpoints: Default::default(),
                ime_prefix_checkpoint: None,
                load_stages: [model_ms, started.elapsed().as_millis() as u64 - model_ms, 0],
                #[cfg(windows)]
                vram_monitor: None,
            };
            let warm_started = Instant::now();
            engine.warm_up()?;
            engine.load_stages[2] = warm_started.elapsed().as_millis() as u64;
            if on_gpu {
                let (gpu_device, gpu_total_mb, gpu_free_mb) = query_gpu_device();
                engine.gpu_device = gpu_device;
                engine.gpu_total_mb = gpu_total_mb;
                engine.gpu_free_mb = gpu_free_mb;
                #[cfg(windows)]
                {
                    engine.vram_monitor = DxgiVramMonitor::attach(engine.gpu_device.as_deref());
                }
            }
            #[cfg(windows)]
            if on_gpu {
                release_load_pages();
            }
            Ok(engine)
        }
    }

    fn warm_up(&mut self) -> Result<(), String> {
        let filler = self.tokenize("。");
        let Some(&filler_token) = filler.first() else {
            return Err("模型预热分词结果为空".into());
        };
        // 后端第一次遇到某个输出位置数要花几百毫秒做准备，生成阶段只用这几种，加载时各跑一遍。
        let mut decode_sizes = vec![1, 1 + self.short_draft(), 1 + self.draft_tokens];
        decode_sizes.dedup();
        for size in decode_sizes {
            self.decode(&vec![filler_token; size], 0, true)?;
            unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), true) };
        }
        // Vulkan 后端（尤其启用 coopmat/coopmat2 时）首次遇到中/大批量 prefill 会现场编译着色器管线；
        // 在后台加载期把预填充常用的 64 与 512（默认 n_ubatch）档位一并预热，避免首次松手润色撞上十余秒卡顿。
        if self.on_gpu {
            let mut prefill_sizes = vec![
                SPECULATIVE_PREFILL_CHUNK.min(self.context_tokens),
                512usize.min(self.context_tokens),
            ];
            prefill_sizes.dedup();
            for size in prefill_sizes {
                if size > 1 + self.draft_tokens {
                    self.decode(&vec![filler_token; size], 0, false)?;
                    unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), true) };
                }
            }
        }
        Ok(())
    }

    fn short_draft(&self) -> usize {
        SHORT_DRAFT.min(self.draft_tokens)
    }

    fn tokenize(&self, text: &str) -> Vec<i32> {
        let mut tokens = vec![0i32; text.len() + 8];
        let mut count = unsafe {
            sys::llama_tokenize(
                self.vocab,
                text.as_ptr().cast(),
                text.len() as i32,
                tokens.as_mut_ptr(),
                tokens.len() as i32,
                false,
                true,
            )
        };
        if count < 0 {
            let needed = count.unsigned_abs() as usize;
            tokens.resize(needed, 0);
            count = unsafe {
                sys::llama_tokenize(
                    self.vocab,
                    text.as_ptr().cast(),
                    text.len() as i32,
                    tokens.as_mut_ptr(),
                    tokens.len() as i32,
                    false,
                    true,
                )
            };
        }
        tokens.truncate(count.max(0) as usize);
        tokens
    }

    fn append_piece(&self, token: i32, bytes: &mut Vec<u8>) {
        let mut buffer = vec![0u8; 64];
        let piece = |buffer: &mut Vec<u8>| unsafe {
            sys::llama_token_to_piece(
                self.vocab,
                token,
                buffer.as_mut_ptr().cast(),
                buffer.len() as i32,
                0,
                false,
            )
        };
        let mut length = piece(&mut buffer);
        // 缓冲区不够时返回所需长度的相反数。
        if length < 0 {
            buffer.resize(length.unsigned_abs() as usize, 0);
            length = piece(&mut buffer);
        }
        bytes.extend_from_slice(&buffer[..length.max(0) as usize]);
    }

    /// 把 `tokens` 接在工作序列的 `position` 之后算一遍；`all_logits` 为假时只取最后一个位置的输出。
    fn decode(&mut self, tokens: &[i32], position: usize, all_logits: bool) -> Result<(), String> {
        if tokens.is_empty() {
            return Ok(());
        }
        if tokens.len() > self.context_tokens
            || position.saturating_add(tokens.len()) > self.context_tokens
        {
            return Err(format!(
                "decode 批量长度越界（len={}, pos={}, ctx={}）",
                tokens.len(),
                position,
                self.context_tokens
            ));
        }
        unsafe {
            for (index, token) in tokens.iter().enumerate() {
                *self.batch.token.add(index) = *token;
                *self.batch.pos.add(index) = (position + index) as i32;
                *self.batch.n_seq_id.add(index) = 1;
                *(*self.batch.seq_id.add(index)) = WORK;
                *self.batch.logits.add(index) = (all_logits || index + 1 == tokens.len()) as i8;
            }
            self.batch.n_tokens = tokens.len() as i32;
            match sys::llama_decode(self.context, self.batch) {
                0 => Ok(()),
                code => Err(format!("推理失败（llama_decode 返回 {code}）")),
            }
        }
    }

    /// 上一次前向里第 `index` 个位置给出的下一个 token；-1 表示最后一个位置。
    fn argmax(&self, index: i32) -> Result<i32, String> {
        let sampled = unsafe { sys::llama_get_sampled_token_ith(self.context, index) };
        if sampled >= 0 {
            return Ok(sampled);
        }
        if self.vocab_size == 0 {
            return Err("模型词表为空".into());
        }
        // 后端不支持在显卡上采样时退回读取整张词表的分数。
        let ptr = unsafe { sys::llama_get_logits_ith(self.context, index) };
        if ptr.is_null() {
            return Err(format!("推理输出 logits 指针为空（index={index}）"));
        }
        let logits = unsafe { std::slice::from_raw_parts(ptr, self.vocab_size) };
        let mut best = 0;
        for (token, value) in logits.iter().enumerate() {
            if *value > logits[best] {
                best = token;
            }
        }
        Ok(best as i32)
    }

    /// 懒解绑 GPU backend sampler：仅在当前处于绑定态时解绑并释放旧 sampler（`is_init == true` 不可复用）。
    fn detach_backend_sampler(&mut self) {
        if !self.sampler_attached {
            return;
        }
        unsafe {
            sys::llama_set_sampler(self.context, WORK, std::ptr::null_mut());
            if !self.sampler.is_null() {
                sys::llama_sampler_free(self.sampler);
                self.sampler = std::ptr::null_mut();
            }
        }
        self.sampler_attached = false;
    }

    /// 懒重建并绑定全新 greedy sampler（`is_init == false`），保证切回 `run` 时听写吞吐零回归且不触发断言崩溃。
    fn ensure_backend_sampler(&mut self) {
        if self.sampler_attached {
            return;
        }
        unsafe {
            let fresh = create_greedy_sampler();
            sys::llama_set_sampler(self.context, WORK, fresh);
            self.sampler = fresh;
        }
        self.sampler_attached = true;
    }

    fn capture_work_state(&self) -> Vec<u8> {
        let mut state = vec![0u8; unsafe { sys::llama_state_seq_get_size(self.context, WORK) }];
        let written = unsafe {
            sys::llama_state_seq_get_data(self.context, state.as_mut_ptr(), state.len(), WORK)
        };
        state.truncate(written);
        state
    }

    /// 按指针引用恢复状态字节，避免每次恢复拷贝几十 MB 检查点缓冲。
    fn restore_state_raw(context: *mut sys::llama_context, state: &[u8]) -> bool {
        if state.is_empty() {
            return false;
        }
        unsafe {
            sys::llama_memory_clear(sys::llama_get_memory(context), false);
            sys::llama_state_seq_set_data(context, state.as_ptr(), state.len(), WORK) > 0
        }
    }

    fn save_checkpoint(&mut self, slot: usize, tokens: &[i32]) {
        let state = self.capture_work_state();
        self.checkpoints[slot] = Checkpoint {
            tokens: tokens.to_vec(),
            state,
        };
    }

    /// 让模型回到与 `prompt` 前缀一致的最长检查点，返回已有的 token 数。
    fn restore(&mut self, prompt: &[i32], prefix_key: Option<&str>) -> usize {
        if let Some(key) = prefix_key {
            if let Some(saved) = self.ime_prefix_checkpoint.as_ref() {
                if saved.key == key
                    && !saved.state.is_empty()
                    && !saved.tokens.is_empty()
                    && prompt.starts_with(&saved.tokens)
                    && prompt.len() > saved.tokens.len()
                    && Self::restore_state_raw(self.context, &saved.state)
                {
                    return saved.tokens.len();
                }
            }
        }
        unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), false) };
        for slot in [BODY, HEAD] {
            let saved = &self.checkpoints[slot];
            if saved.state.is_empty() || !prompt.starts_with(&saved.tokens) {
                continue;
            }
            let read = unsafe {
                sys::llama_state_seq_set_data(
                    self.context,
                    saved.state.as_ptr(),
                    saved.state.len(),
                    WORK,
                )
            };
            if read > 0 {
                return saved.tokens.len();
            }
        }
        0
    }

    /// 预热并缓存纯屏幕上下文前缀的状态快照，供后续 `score` 与极短续写/纠错共同复用。
    pub(crate) fn warm_prefix(
        &mut self,
        request: &WarmPrefixRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<WarmPrefixOutcome, String> {
        let started = Instant::now();
        if cancelled() {
            return Ok(WarmPrefixOutcome {
                cancelled: true,
                ..Default::default()
            });
        }
        let tokens = self.tokenize(&request.prefix);
        if tokens.len() + 64 > self.context_tokens {
            return Err("屏幕上下文前缀超出本地模型上下文上限".into());
        }
        let cache_tokens = &tokens[..tokens.len().saturating_sub(HEAD_MARGIN)];
        if let Some(existing) = self.ime_prefix_checkpoint.as_ref() {
            if existing.key == request.prefix_key && existing.tokens == cache_tokens {
                return Ok(WarmPrefixOutcome {
                    cancelled: false,
                    hit: true,
                    prefix_tokens: tokens.len(),
                    elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                });
            }
        }
        unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), false) };
        if !cache_tokens.is_empty() {
            if cancelled() {
                return Ok(WarmPrefixOutcome {
                    cancelled: true,
                    ..Default::default()
                });
            }
            self.decode(cache_tokens, 0, false)?;
            let state = self.capture_work_state();
            self.ime_prefix_checkpoint = Some(NamedCheckpoint {
                key: request.prefix_key.clone(),
                tokens: cache_tokens.to_vec(),
                state,
            });
        } else {
            self.ime_prefix_checkpoint = None;
        }
        Ok(WarmPrefixOutcome {
            cancelled: false,
            hit: false,
            prefix_tokens: tokens.len(),
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// 复用屏幕前缀状态快照对 Top-K 候选计算完整串对数概率（total logprob，不按 token 数平均）。
    /// 按 token 数平均会因 BPE 把生僻字/emoji 拆成多字节 token 而人为拉高其均值。
    pub(crate) fn score(
        &mut self,
        request: &ScoreRequest,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ScoreOutcome, String> {
        let started = Instant::now();
        if request.candidates.is_empty() {
            return Ok(ScoreOutcome::default());
        }
        if cancelled() {
            return Ok(ScoreOutcome {
                cancelled: true,
                ..Default::default()
            });
        }

        let prefix_tokens = self.tokenize(&request.prefix);
        if prefix_tokens.is_empty() {
            return Err("打分前缀为空".into());
        }
        if prefix_tokens.len() + 64 > self.context_tokens {
            return Err("打分前缀超出本地模型上下文上限".into());
        }

        let (cache_tokens, last_prefix_opt) = split_prefix_for_scoring(&prefix_tokens);
        let last_prefix_token = last_prefix_opt.ok_or("打分前缀缺少末尾 token")?;

        let screen_tokens_owned = request.screen_prefix.as_deref().map(|s| {
            let t = self.tokenize(s);
            let keep = t.len().saturating_sub(HEAD_MARGIN);
            t[..keep].to_vec()
        });
        let plan = plan_score_prefix(
            self.ime_prefix_checkpoint
                .as_ref()
                .filter(|c| !c.state.is_empty())
                .map(|c| (c.key.as_str(), c.tokens.as_slice())),
            request.prefix_key.as_deref(),
            cache_tokens,
            screen_tokens_owned.as_deref(),
        );

        // 1. 懒解绑 GPU backend sampler（连续 score 零重建，绝不二次 init 同一 sampler）。
        self.detach_backend_sampler();

        // 2. 按计划恢复或构建共享屏幕前缀，再增量评估剩余前缀直至倒数第 1 个 token，
        //    最后单次前向解码 `last_prefix_token` 复用所有候选共享的首 token logits 分布；
        //    绝不把带前文与 assistant 尾部的整段 prompt 覆写进 `ime_prefix_checkpoint`。
        let mut prefix_hit = false;
        match plan {
            ScorePrefixPlan::ReuseExisting { restored_len } => {
                let restored_ok = self
                    .ime_prefix_checkpoint
                    .as_ref()
                    .is_some_and(|saved| Self::restore_state_raw(self.context, &saved.state));
                if restored_ok {
                    prefix_hit = true;
                    if cache_tokens.len() > restored_len {
                        if cancelled() {
                            return Ok(ScoreOutcome {
                                cancelled: true,
                                ..Default::default()
                            });
                        }
                        self.decode(&cache_tokens[restored_len..], restored_len, false)?;
                    }
                } else {
                    unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), false) };
                    if !cache_tokens.is_empty() {
                        if cancelled() {
                            return Ok(ScoreOutcome {
                                cancelled: true,
                                ..Default::default()
                            });
                        }
                        self.decode(cache_tokens, 0, false)?;
                    }
                }
            }
            ScorePrefixPlan::BuildAndCacheScreen { save_len } => {
                unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), false) };
                if cancelled() {
                    return Ok(ScoreOutcome {
                        cancelled: true,
                        ..Default::default()
                    });
                }
                self.decode(&cache_tokens[..save_len], 0, false)?;
                let screen_state = self.capture_work_state();
                if let Some(key) = request.prefix_key.as_ref() {
                    self.ime_prefix_checkpoint = Some(NamedCheckpoint {
                        key: key.clone(),
                        tokens: cache_tokens[..save_len].to_vec(),
                        state: screen_state,
                    });
                }
                if cache_tokens.len() > save_len {
                    if cancelled() {
                        return Ok(ScoreOutcome {
                            cancelled: true,
                            ..Default::default()
                        });
                    }
                    self.decode(&cache_tokens[save_len..], save_len, false)?;
                }
            }
            ScorePrefixPlan::EvaluateWithoutCaching => {
                unsafe { sys::llama_memory_clear(sys::llama_get_memory(self.context), false) };
                if !cache_tokens.is_empty() {
                    if cancelled() {
                        return Ok(ScoreOutcome {
                            cancelled: true,
                            ..Default::default()
                        });
                    }
                    self.decode(cache_tokens, 0, false)?;
                }
            }
        }

        // 3. 对 `last_prefix_token` 仅做一次前向，直接读取共享的首候选 token logprob 分布。
        if cancelled() {
            return Ok(ScoreOutcome {
                cancelled: true,
                ..Default::default()
            });
        }
        self.decode(&[last_prefix_token], cache_tokens.len(), true)?;
        let first_logits_ptr = unsafe { sys::llama_get_logits_ith(self.context, 0) };
        if first_logits_ptr.is_null() {
            return Err("读取候选打分首 token logits 失败".into());
        }
        let first_logits_slice =
            unsafe { std::slice::from_raw_parts(first_logits_ptr, self.vocab_size) };
        let first_lse_parts = log_sum_exp_parts(first_logits_slice);

        // 预分词所有候选并直接查表得到每个候选的首 token logprob；
        // 单 token 候选无需任何状态保存/恢复或额外前向。
        let tokenized_cands: Vec<Vec<i32>> = request
            .candidates
            .iter()
            .map(|c| self.tokenize(c))
            .collect();
        let first_token_lps: Vec<Option<f32>> = tokenized_cands
            .iter()
            .map(|toks| {
                let (max_val, ln_sum_exp) = first_lse_parts?;
                let first_tok = *toks.first()?;
                if first_tok < 0 || (first_tok as usize) >= self.vocab_size {
                    return None;
                }
                let raw = first_logits_slice[first_tok as usize];
                raw.is_finite().then_some((raw - max_val) - ln_sum_exp)
            })
            .collect();

        let needs_multi_token = tokenized_cands
            .iter()
            .any(|t| t.len() > 1 && prefix_tokens.len() + t.len() < self.context_tokens);
        let eval_state_with_last = if needs_multi_token {
            Some(self.capture_work_state())
        } else {
            None
        };

        // 4. 仅对多 token 候选恢复 `eval_state_with_last` 并增量计算后续 token 的 logprob。
        let max_outputs = (self.draft_tokens + 1).max(1);
        let mut scores = Vec::with_capacity(tokenized_cands.len());

        for (cand_idx, cand_tokens) in tokenized_cands.iter().enumerate() {
            if cancelled() {
                return Ok(ScoreOutcome {
                    cancelled: true,
                    ..Default::default()
                });
            }
            if cand_tokens.is_empty() || prefix_tokens.len() + cand_tokens.len() >= self.context_tokens {
                scores.push(f32::NEG_INFINITY);
                continue;
            }

            let mut total_logprob = 0.0f64;
            let mut evaluated = 0usize;
            if let Some(lp0) = first_token_lps[cand_idx] {
                total_logprob += lp0 as f64;
                evaluated += 1;
            }

            if cand_tokens.len() > 1 {
                if let Some(saved) = eval_state_with_last.as_deref() {
                    if !Self::restore_state_raw(self.context, saved) {
                        return Err("恢复前缀状态快照失败".into());
                    }
                }
                // 输入 `[c_0, ..., c_{m-2}]` 位于 `prefix_tokens.len()` 之后，预测 `[c_1, ..., c_{m-1}]`。
                let input_seq = &cand_tokens[..cand_tokens.len() - 1];
                let mut offset = 0usize;
                while offset < input_seq.len() {
                    if cancelled() {
                        return Ok(ScoreOutcome {
                            cancelled: true,
                            ..Default::default()
                        });
                    }
                    let chunk_len = (input_seq.len() - offset).min(max_outputs);
                    let chunk = &input_seq[offset..offset + chunk_len];
                    self.decode(chunk, prefix_tokens.len() + offset, true)?;
                    for j in 0..chunk_len {
                        let target_tok = cand_tokens[offset + j + 1];
                        if target_tok < 0 || (target_tok as usize) >= self.vocab_size {
                            continue;
                        }
                        let logits_ptr = unsafe { sys::llama_get_logits_ith(self.context, j as i32) };
                        if logits_ptr.is_null() {
                            return Err("读取候选打分 logits 失败".into());
                        }
                        let logits =
                            unsafe { std::slice::from_raw_parts(logits_ptr, self.vocab_size) };
                        let lp = log_softmax_target(logits, target_tok as usize);
                        if lp.is_finite() {
                            total_logprob += lp as f64;
                            evaluated += 1;
                        }
                    }
                    offset += chunk_len;
                }
            }
            let total = if evaluated > 0 {
                total_logprob as f32
            } else {
                f32::NEG_INFINITY
            };
            scores.push(total);
        }

        Ok(ScoreOutcome {
            cancelled: false,
            scores,
            prefix_hit,
            prefix_tokens: prefix_tokens.len(),
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// `wait_turn` 在每块提示词和每次生成前向之前调用：预先整理时语音识别正占着显卡，就在这里等它用完。
    pub(crate) fn run(
        &mut self,
        request: &RunRequest,
        cancelled: &dyn Fn() -> bool,
        wait_turn: &dyn Fn(),
    ) -> Result<RunOutcome, String> {
        let started = Instant::now();
        // 从 score 切回 run 时按需绑定全新的 GPU greedy sampler；连续 run 零切换开销。
        self.ensure_backend_sampler();
        let head_and_body = format!("{}{}", request.head, request.body);
        let prompt = self.tokenize(&format!("{head_and_body}{}", request.tail));
        let required = prompt
            .len()
            .saturating_add(request.max_tokens)
            .saturating_add(self.draft_tokens)
            .saturating_add(1);
        if required > self.context_tokens {
            return Err("文本太长，超出本地模型的处理上限".into());
        }
        let head_end =
            common_prefix(&prompt, &self.tokenize(&request.head)).saturating_sub(HEAD_MARGIN);
        let body_end = common_prefix(&prompt, &self.tokenize(&head_and_body))
            .saturating_sub(BODY_MARGIN)
            .max(head_end);

        let restored = self.restore(&prompt, request.prefix_key.as_deref());
        let mut position = restored;
        let save_dictation_slots = !request.ime;
        let chunk = if request.speculative { SPECULATIVE_PREFILL_CHUNK } else { usize::MAX };
        for (slot, end) in [
            (save_dictation_slots.then_some(HEAD), head_end),
            (save_dictation_slots.then_some(BODY), body_end),
            (None, prompt.len()),
        ] {
            while end > position {
                wait_turn();
                if cancelled() {
                    // 预先整理算到一半让给正式请求时，已算的部分存成检查点，正式请求从这里接着算。
                    if let Some(slot) = slot {
                        if position > restored {
                            self.save_checkpoint(slot, &prompt[..position]);
                        }
                    }
                    return Ok(RunOutcome {
                        cancelled: true,
                        ..Default::default()
                    });
                }
                let stop = end.min(position.saturating_add(chunk));
                self.decode(&prompt[position..stop], position, false)?;
                position = stop;
            }
            // 恢复点可能比这个检查点更靠后（原文末尾的分词变了），此时模型状态不在 `end`，不能存。
            if let Some(slot) = slot {
                if end > 0 && position == end && self.checkpoints[slot].tokens != prompt[..end] {
                    self.save_checkpoint(slot, &prompt[..end]);
                }
            }
        }
        let mut outcome = RunOutcome {
            prompt_tokens: prompt.len(),
            prompt_evaluated: prompt.len() - restored,
            prompt_ms: started.elapsed().as_secs_f64() * 1000.0,
            ..Default::default()
        };
        let generation_started = Instant::now();
        let source_tokens = self.tokenize(&request.source);
        let previous_tokens = self.tokenize(&request.previous);
        let mut source = Reference::new(&source_tokens);
        let mut previous = Reference::new(&previous_tokens);
        let mut output: Vec<i32> = Vec::new();
        let mut output_bytes: Vec<u8> = Vec::new();
        // 检查点都留了余量，提示词的最后几个 token 每次都会重新计算，这里一定有输出可读。
        let mut next = self.argmax(-1)?;
        let mut step: Vec<i32> = Vec::with_capacity(self.draft_tokens + 1);
        // 上一次前向用的是上一版结果的草稿，并且全中。
        let mut previous_streak = false;
        let has_stop = !request.stop.is_empty();
        loop {
            let finished = unsafe { sys::llama_vocab_is_eog(self.vocab, next) };
            if finished || output.len() >= request.max_tokens {
                break;
            }
            wait_turn();
            if cancelled() {
                outcome.cancelled = true;
                break;
            }
            output.push(next);
            let prev_len = output_bytes.len();
            if has_stop {
                self.append_piece(next, &mut output_bytes);
                let max_stop = request.stop.iter().map(|s| s.len()).max().unwrap_or(0);
                let added = output_bytes.len().saturating_sub(prev_len);
                let scan_from = output_bytes
                    .len()
                    .saturating_sub(max_stop + added + 4);
                let tail = String::from_utf8_lossy(&output_bytes[scan_from..]);
                if trim_at_stop_sequence(&tail, &request.stop).is_some() {
                    break;
                }
            }
            let room = request.max_tokens - output.len();
            // 照抄原文的草稿平均两三个 token 就被标点或改字打断。显卡上多验证几个位置只比算一个贵一点；
            // 处理器上每个位置都要实打实地算，猜不中就是白算，所以只在照抄上一版结果时才猜。
            let proposal = propose(&mut previous, &mut source, &output)
                .filter(|proposal| proposal.from_previous || self.on_gpu);
            let size = match &proposal {
                Some(proposal) if proposal.from_previous && proposal.matched >= 2 && previous_streak => {
                    self.draft_tokens
                }
                _ => self.short_draft(),
            };
            let draft = proposal.as_ref().map_or(&[][..], |proposal| {
                &proposal.tokens[..proposal.tokens.len().min(size).min(room)]
            });
            step.clear();
            step.push(next);
            step.extend_from_slice(draft);
            // 有草稿就补齐到固定长度，多出的位置算完一并回滚：输出位置数只有几种，见 `warm_up`。
            if step.len() > 1 {
                step.resize(1 + size, next);
            }
            let step_position = prompt.len() + output.len() - 1;
            self.decode(&step, step_position, true)?;
            outcome.forward_passes += 1;

            let mut accepted = 0;
            next = self.argmax(0)?;
            let draft_prev_len = output_bytes.len();
            while accepted < draft.len() && draft[accepted] == next {
                output.push(next);
                if has_stop {
                    self.append_piece(next, &mut output_bytes);
                }
                accepted += 1;
                next = self.argmax(accepted as i32)?;
            }
            if has_stop {
                let max_stop = request.stop.iter().map(|s| s.len()).max().unwrap_or(0);
                let added = output_bytes.len().saturating_sub(draft_prev_len);
                let scan_from = output_bytes
                    .len()
                    .saturating_sub(max_stop + added + 4);
                let tail = String::from_utf8_lossy(&output_bytes[scan_from..]);
                if trim_at_stop_sequence(&tail, &request.stop).is_some() {
                    break;
                }
            }
            previous_streak = proposal.as_ref().is_some_and(|proposal| proposal.from_previous)
                && !draft.is_empty()
                && accepted == draft.len();
            if 1 + accepted < step.len() {
                let keep = (step_position + 1 + accepted) as i32;
                let memory = unsafe { sys::llama_get_memory(self.context) };
                if !unsafe { sys::llama_memory_seq_rm(memory, WORK, keep, -1) } {
                    return Err("回滚草稿失败".into());
                }
            }
        }
        let raw_text = if has_stop {
            String::from_utf8_lossy(&output_bytes).into_owned()
        } else {
            let mut bytes = Vec::new();
            for token in &output {
                self.append_piece(*token, &mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        };
        outcome.text = match trim_at_stop_sequence(&raw_text, &request.stop) {
            Some(trimmed) => trimmed.to_string(),
            None => raw_text,
        };
        outcome.output_tokens = output.len();
        outcome.generate_ms = generation_started.elapsed().as_secs_f64() * 1000.0;
        let vram = self.vram_status();
        outcome.gpu_local_used_mb = vram.local_used_mb;
        outcome.gpu_non_local_used_mb = vram.non_local_used_mb;
        outcome.vram_demoted = vram.demoted;
        Ok(outcome)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            if self.sampler_attached {
                sys::llama_set_sampler(self.context, WORK, std::ptr::null_mut());
            }
            sys::llama_batch_free(self.batch);
            sys::llama_free(self.context);
            if !self.sampler.is_null() {
                sys::llama_sampler_free(self.sampler);
            }
            sys::llama_model_free(self.model);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_softmax_target_is_numerically_stable_and_normalized() {
        let logits = [1000.0f32, 1002.0, 999.0];
        let p0 = log_softmax_target(&logits, 0).exp();
        let p1 = log_softmax_target(&logits, 1).exp();
        let p2 = log_softmax_target(&logits, 2).exp();
        assert!((p0 + p1 + p2 - 1.0).abs() < 1e-5);
        assert!(p1 > p0 && p0 > p2);
        assert!(log_softmax_target(&logits, 99).is_infinite());
    }

    #[test]
    fn trim_at_stop_sequence_picks_earliest_match() {
        let stops = vec!["。".to_string(), "\n".to_string()];
        assert_eq!(
            trim_at_stop_sequence("今天天气很好。明天见\n", &stops),
            Some("今天天气很好")
        );
        assert_eq!(
            trim_at_stop_sequence("第一行\n第二句。", &stops),
            Some("第一行")
        );
        assert_eq!(trim_at_stop_sequence("未命中停止符", &stops), None);
    }

    #[test]
    fn split_prefix_for_scoring_preserves_last_token_for_first_candidate_logits() {
        let (head, last) = split_prefix_for_scoring(&[10, 20, 30]);
        assert_eq!(head, &[10, 20]);
        assert_eq!(last, Some(30));

        let (head1, last1) = split_prefix_for_scoring(&[42]);
        assert!(head1.is_empty());
        assert_eq!(last1, Some(42));

        let (head0, last0) = split_prefix_for_scoring(&[]);
        assert!(head0.is_empty());
        assert_eq!(last0, None);
    }

    #[test]
    fn plan_score_prefix_reuses_screen_checkpoint_without_overwriting() {
        // 已命中同窗口屏幕前缀：只复用不覆写
        let plan = plan_score_prefix(
            Some(("win1", &[1, 2, 3])),
            Some("win1"),
            &[1, 2, 3, 4, 5],
            Some(&[1, 2, 3]),
        );
        assert_eq!(plan, ScorePrefixPlan::ReuseExisting { restored_len: 3 });

        // 切窗口未命中但提供纯屏幕前缀：仅缓存公共纯屏幕前缀，不含后段前文
        let plan2 = plan_score_prefix(
            Some(("win1", &[1, 2, 3])),
            Some("win2"),
            &[7, 8, 9, 10, 11],
            Some(&[7, 8, 9]),
        );
        assert_eq!(plan2, ScorePrefixPlan::BuildAndCacheScreen { save_len: 3 });

        // 无屏幕上下文时直接评估，不覆写检查点
        let plan3 = plan_score_prefix(Some(("win1", &[1, 2, 3])), None, &[9, 10], None);
        assert_eq!(plan3, ScorePrefixPlan::EvaluateWithoutCaching);
    }

    #[test]
    fn vram_demotion_and_reservation_thresholds_behave_conservatively() {
        // 正常波动不触发换出判定
        assert!(!is_vram_demoted(3618, 178, 3550, 240));
        // 实际 WDDM 降级：专用显存回落 ~1GB 且共享内存同步暴涨 ~1GB
        assert!(is_vram_demoted(3618, 178, 2603, 1192));
        // 仅有小幅共享内存增长但专用显存未掉（例如临时缓冲）不误判
        assert!(!is_vram_demoted(3618, 178, 3600, 600));
        // 加载期即已严重溢入共享内存（~1.1GB 在共享内存）也应被检出
        assert!(is_vram_demoted(2600, 1100, 2600, 1100));
        // 小显存/核显基线不触发
        assert!(!is_vram_demoted(256, 64, 0, 512));

        let gib = 1024 * 1024 * 1024u64;
        // 预算充裕（24 GB 中只用 3.6 GB）：按当前占用与可保留上限取较小值
        assert_eq!(
            compute_vram_reservation_bytes(24 * gib, 4 * gib, 10 * gib),
            4 * gib
        );
        assert_eq!(
            compute_vram_reservation_bytes(24 * gib, 4 * gib, 3 * gib),
            3 * gib
        );
        // 预算吃紧（剩余不足 1 GiB）：不强行保留显存
        assert_eq!(
            compute_vram_reservation_bytes(8 * gib, 7 * gib + 512 * 1024 * 1024, 4 * gib),
            0
        );
    }
}
