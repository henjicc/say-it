//! 本地模型弹性驻留托管（增强版「按需」）。
//!
//! - `pinned`（常驻）：用户明确要求一直留在显存/内存中，不因其他程序吃紧而主动让出。
//! - `auto`（按需，默认）：当前被功能选用且权重就绪的本地模型，在显存与内存充裕时后台静默预热并保持待命；
//!   当其他程序（3A 游戏、剪辑渲染、生图等）导致显存预算或系统内存吃紧时自动释放让路；
//!   冷却并确认资源恢复充裕稳定后再静默装回。让出期间用户主动语音输入照常按需加载。

use crate::providers::plugin::LocalModelSpec;
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// 启动后首次静默预热的延迟，避开主窗口刚启动的初始化高峰。
const STARTUP_WARMUP_DELAY: Duration = Duration::from_secs(3);
/// Windows DXGI 事件唤醒后的最小评估节流间隔，避免游戏加载资源时高频刷屏争锁。
#[cfg(windows)]
const WATCHER_MIN_EVAL_INTERVAL: Duration = Duration::from_secs(1);
/// Windows 后台空闲巡检 `sayit-llm` 是否被 WDDM 换出到共享内存的最小间隔。
#[cfg(windows)]
const VRAM_HEALTH_PROBE_INTERVAL: Duration = Duration::from_secs(30);
/// 触发 WDDM 换出自动重建后的冷却期，防止极端驱动行为下反复重启震荡。
#[cfg(windows)]
const VRAM_DEMOTION_RECOVER_COOLDOWN: Duration = Duration::from_secs(120);

use crate::providers::local_llm::ENGINE as LLM_ENGINE;
include!("model_residency_policy.rs");

impl ResourceSnapshot {
    pub(crate) fn capture() -> Self {
        let probe = crate::application::setup::probe_hardware();
        #[cfg(target_os = "macos")]
        let pressure_level = crate::macos_native::memory_pressure_level();
        #[cfg(not(target_os = "macos"))]
        let pressure_level = 0;
        Self {
            gpu_memory_mb: probe.summary.gpu_memory_mb,
            gpu_available_mb: probe.gpu_available_mb,
            memory_mb: probe.summary.memory_mb,
            memory_available_mb: probe.memory_available_mb,
            unified_memory: probe.summary.unified_memory,
            pressure_level,
        }
    }
}

struct ResidencyRuntime {
    controller: Mutex<ResidencyController>,
    /// 串行化向 `local_llm` 与 `local_asr::cache` 下发决策，并配合 `generation` 丢弃过期并发决策。
    apply_lock: Mutex<()>,
    generation: AtomicU64,
    warmup_ready: AtomicBool,
    watcher_started: AtomicBool,
    #[cfg(windows)]
    last_vram_probe: Mutex<Option<Instant>>,
    #[cfg(windows)]
    last_vram_recover: Mutex<Option<Instant>>,
}

fn runtime() -> &'static ResidencyRuntime {
    static RUNTIME: OnceLock<ResidencyRuntime> = OnceLock::new();
    RUNTIME.get_or_init(|| ResidencyRuntime {
        controller: Mutex::new(ResidencyController::default()),
        apply_lock: Mutex::new(()),
        generation: AtomicU64::new(0),
        warmup_ready: AtomicBool::new(false),
        watcher_started: AtomicBool::new(false),
        #[cfg(windows)]
        last_vram_probe: Mutex::new(None),
        #[cfg(windows)]
        last_vram_recover: Mutex::new(None),
    })
}

/// 收集给定模型清单中当前实际驻留在进程/缓存中的模型 ID（含 LINGER 态）。
/// 必须在**不持有 `controller` 锁**的前提下调用，且只调用无反向回调的纯内部查询，杜绝跨锁死锁。
fn probe_loaded_ids(specs: &[LocalModelSpec]) -> HashSet<String> {
    let mut loaded = HashSet::new();
    for spec in specs {
        if spec.engine == crate::providers::local_llm::ENGINE {
            if crate::providers::local_llm::has_loaded_plugin(&spec.plugin_id) {
                loaded.insert(spec.plugin_id.clone());
            }
        } else if crate::providers::local_asr::cache::is_loaded_or_lingering(spec) {
            loaded.insert(spec.plugin_id.clone());
        }
    }
    loaded
}

pub(crate) fn is_yielded(plugin_id: &str) -> bool {
    runtime()
        .controller
        .lock()
        .is_ok_and(|ctrl| ctrl.is_yielded(plugin_id))
}

pub(crate) fn is_auto_active(plugin_id: &str) -> bool {
    runtime()
        .controller
        .lock()
        .is_ok_and(|ctrl| ctrl.is_auto_active(plugin_id))
}

pub(crate) fn diagnostic_summary() -> AutoResidencySummary {
    runtime()
        .controller
        .lock()
        .map(|ctrl| ctrl.summary())
        .unwrap_or(AutoResidencySummary {
            active: Vec::new(),
            yielded: Vec::new(),
            deferred: Vec::new(),
        })
}

/// 将指定模型标记为让出冷却态（用于「常驻切按需并立即释放」等用户显式释放场景）。
pub(crate) fn mark_yielded(plugin_id: &str) {
    if let Ok(mut ctrl) = runtime().controller.lock() {
        ctrl.mark_yielded(plugin_id, Instant::now());
    }
}

/// 插件安装/卸载/下载/重载期间阻止后台弹性托管拉起模型文件。
pub(crate) struct ResidencySuspension(Option<String>);

pub(crate) fn suspend(plugin_id: &str) -> ResidencySuspension {
    let rt = runtime();
    if let Ok(mut ctrl) = rt.controller.lock() {
        *ctrl.suspended.entry(plugin_id.to_string()).or_default() += 1;
        rt.generation.fetch_add(1, Ordering::AcqRel);
    }
    ResidencySuspension(Some(plugin_id.to_string()))
}

pub(crate) fn suspend_all() -> ResidencySuspension {
    let rt = runtime();
    if let Ok(mut ctrl) = rt.controller.lock() {
        ctrl.all_suspended += 1;
        rt.generation.fetch_add(1, Ordering::AcqRel);
    }
    ResidencySuspension(None)
}

impl Drop for ResidencySuspension {
    fn drop(&mut self) {
        if let Ok(mut ctrl) = runtime().controller.lock() {
            if let Some(id) = &self.0 {
                if let Some(count) = ctrl.suspended.get_mut(id) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        ctrl.suspended.remove(id);
                    }
                }
            } else {
                ctrl.all_suspended = ctrl.all_suspended.saturating_sub(1);
            }
        }
    }
}

/// 数据根迁移或应用退出前永久禁用后台预热与恢复，避免重新拉起子进程锁住目录。
pub(crate) fn disable_until_restart() {
    let rt = runtime();
    if let Ok(mut ctrl) = rt.controller.lock() {
        ctrl.disabled_until_restart = true;
        rt.generation.fetch_add(1, Ordering::AcqRel);
    }
}

/// 同步常驻（pinned）与增强按需（auto）模型清单，并启动后台资源压力监听。
pub(crate) fn sync_models(
    app: &AppHandle,
    pinned: Vec<LocalModelSpec>,
    auto: Vec<LocalModelSpec>,
) -> Result<(), String> {
    let rt = runtime();
    let warmup_ready = rt.warmup_ready.load(Ordering::Acquire);
    let snapshot = if warmup_ready && !auto.is_empty() {
        ResourceSnapshot::capture()
    } else {
        ResourceSnapshot::default()
    };
    let loaded_ids = if warmup_ready && !auto.is_empty() {
        let probe_specs: Vec<LocalModelSpec> = pinned.iter().chain(auto.iter()).cloned().collect();
        probe_loaded_ids(&probe_specs)
    } else {
        HashSet::new()
    };

    let (gen, decision, polish, recognizers, needs_watcher) = {
        let mut ctrl = rt
            .controller
            .lock()
            .map_err(|_| "模型驻留托管状态锁失败".to_string())?;
        let decision = ctrl.set_targets(pinned, auto, &snapshot, &loaded_ids, Instant::now(), warmup_ready);
        let (polish, recognizers) = ctrl.effective_resident_specs();
        let has_auto = ctrl.has_auto_models();
        #[cfg(windows)]
        let needs_watcher = has_auto || polish.is_some();
        #[cfg(not(windows))]
        let needs_watcher = has_auto;
        let gen = rt.generation.fetch_add(1, Ordering::AcqRel) + 1;
        (gen, decision, polish, recognizers, needs_watcher)
    };

    apply_decision(app, gen, decision, polish, recognizers, &snapshot)?;

    if !warmup_ready {
        ensure_startup_warmup_scheduled(app.clone());
    }
    if needs_watcher {
        ensure_watcher_started(app.clone());
    }
    Ok(())
}

fn ensure_startup_warmup_scheduled(app: AppHandle) {
    static SCHEDULED: AtomicBool = AtomicBool::new(false);
    if SCHEDULED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_WARMUP_DELAY).await;
        let rt = runtime();
        rt.warmup_ready.store(true, Ordering::Release);
        let snapshot = tauri::async_runtime::spawn_blocking(ResourceSnapshot::capture)
            .await
            .unwrap_or_default();
        let probe_specs = rt
            .controller
            .lock()
            .ok()
            .map(|ctrl| ctrl.pinned.iter().chain(ctrl.auto.iter()).cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let loaded_ids = probe_loaded_ids(&probe_specs);
        let outcome = rt.controller.lock().ok().map(|mut ctrl| {
            let mut decision = Decision::default();
            ctrl.plan_initial_warmup(&snapshot, &loaded_ids, Instant::now(), &mut decision);
            let (polish, recognizers) = ctrl.effective_resident_specs();
            let gen = if decision.sync_needed {
                rt.generation.fetch_add(1, Ordering::AcqRel) + 1
            } else {
                rt.generation.load(Ordering::Acquire)
            };
            (gen, decision, polish, recognizers)
        });
        if let Some((gen, decision, polish, recognizers)) = outcome {
            if decision.sync_needed {
                let _ = apply_decision(&app, gen, decision, polish, recognizers, &snapshot);
            }
        }
    });
}

fn ensure_watcher_started(app: AppHandle) {
    if runtime()
        .watcher_started
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new()
            .name("sayit-vram-watcher".into())
            .spawn(move || run_windows_watcher(app));
    }
    #[cfg(target_os = "macos")]
    {
        tauri::async_runtime::spawn(run_macos_watcher(app));
    }
}

#[cfg(windows)]
fn snapshot_after_reclaiming_local_vram(
    snapshot: &ResourceSnapshot,
    reclaimable_local_mb: u64,
) -> ResourceSnapshot {
    let mut adjusted = snapshot.clone();
    if let Some(avail) = adjusted.gpu_available_mb {
        let cap = adjusted.gpu_memory_mb;
        let next = avail.saturating_add(reclaimable_local_mb);
        adjusted.gpu_available_mb = Some(if cap > 0 { next.min(cap) } else { next });
    }
    adjusted
}

#[cfg(windows)]
fn maybe_recover_demoted_polish_vram(
    app: &AppHandle,
    polish: Option<LocalModelSpec>,
    expected_gen: u64,
    snapshot: Option<&ResourceSnapshot>,
    pipeline_idle: bool,
) {
    let Some(spec) = polish else {
        return;
    };
    if !pipeline_idle || !crate::providers::local_llm::has_loaded_plugin(&spec.plugin_id) {
        return;
    }
    let rt = runtime();
    let now = Instant::now();
    if rt
        .last_vram_recover
        .lock()
        .ok()
        .is_some_and(|g| g.is_some_and(|t| now.duration_since(t) < VRAM_DEMOTION_RECOVER_COOLDOWN))
    {
        return;
    }
    let urgent = crate::providers::local_llm::take_vram_demoted_flag();
    let due_for_probe = urgent
        || rt
            .last_vram_probe
            .lock()
            .ok()
            .is_none_or(|g| g.is_none_or(|t| now.duration_since(t) >= VRAM_HEALTH_PROBE_INTERVAL));
    if !due_for_probe {
        return;
    }
    if let Ok(mut guard) = rt.last_vram_probe.lock() {
        *guard = Some(now);
    }
    let Some(reclaimable_local_mb) =
        crate::providers::local_llm::probe_vram_demoted_if_idle(&spec.plugin_id)
    else {
        return;
    };
    let fresh_snapshot;
    let snap = match snapshot {
        Some(existing) => existing,
        None => {
            fresh_snapshot = ResourceSnapshot::capture();
            &fresh_snapshot
        }
    };
    if snap.gpu_memory_mb < MIN_DISCRETE_VRAM_MB {
        return;
    }
    let fp = model_footprint(&spec.plugin_id, &spec.engine);
    // 重建前会先结束旧子进程并归还其专用显存占用，需把这部分可回收显存计入重装预算。
    let after_release = snapshot_after_reclaiming_local_vram(snap, reclaimable_local_mb);
    if !after_release.can_fit(fp, 0, 0, true) {
        return;
    }
    // 持 apply_lock 复查 generation、挂起/停用状态、当前驻留清单与管线空闲态，杜绝与迁移/卸载竞态。
    let Ok(_apply_guard) = rt.apply_lock.lock() else {
        return;
    };
    if expected_gen != rt.generation.load(Ordering::Acquire) {
        return;
    }
    let still_active = rt.controller.lock().ok().is_some_and(|ctrl| {
        !ctrl.disabled_until_restart
            && ctrl.all_suspended == 0
            && !ctrl.is_blocked(&spec.plugin_id)
            && ctrl
                .effective_resident_specs()
                .0
                .as_ref()
                .is_some_and(|p| p.plugin_id == spec.plugin_id)
    });
    if !still_active || !crate::application::idle_reclaim::pipeline_is_idle(&app.state()) {
        return;
    }
    if let Ok(mut guard) = rt.last_vram_recover.lock() {
        *guard = Some(now);
    }
    if crate::providers::local_llm::reload_resident_if_idle(spec.clone(), app) {
        crate::application::diagnostics::event(
            "info",
            "localModel.vramDemotedRecover",
            json!({
                "pluginId": spec.plugin_id,
                "reclaimableLocalMb": reclaimable_local_mb,
                "gpuAvailableMb": snap.gpu_available_mb,
                "memoryAvailableMb": snap.memory_available_mb,
            }),
        );
    }
}

fn run_evaluation_tick(app: &AppHandle) -> bool {
    let rt = runtime();
    let (has_auto, probe_specs, resident_polish, current_gen) = match rt.controller.lock() {
        Ok(ctrl) => {
            if ctrl.disabled_until_restart || ctrl.all_suspended > 0 {
                return false;
            }
            let has_auto = ctrl.has_auto_models();
            let specs = ctrl
                .pinned
                .iter()
                .chain(ctrl.auto.iter())
                .cloned()
                .collect::<Vec<_>>();
            let (polish, _) = ctrl.effective_resident_specs();
            (has_auto, specs, polish, rt.generation.load(Ordering::Acquire))
        }
        Err(_) => return false,
    };
    if !has_auto {
        #[cfg(windows)]
        if let Some(polish_spec) = resident_polish {
            let pipeline_idle = crate::application::idle_reclaim::pipeline_is_idle(&app.state());
            maybe_recover_demoted_polish_vram(
                app,
                Some(polish_spec),
                current_gen,
                None,
                pipeline_idle,
            );
        }
        #[cfg(not(windows))]
        let _ = (resident_polish, current_gen);
        return false;
    }
    if !rt.warmup_ready.load(Ordering::Acquire) {
        return false;
    }
    let snapshot = ResourceSnapshot::capture();
    let loaded_ids = probe_loaded_ids(&probe_specs);
    let pipeline_idle = crate::application::idle_reclaim::pipeline_is_idle(&app.state());
    let outcome = rt.controller.lock().ok().map(|mut ctrl| {
        let decision = ctrl.evaluate(&snapshot, &loaded_ids, Instant::now(), pipeline_idle);
        let (polish, recognizers) = ctrl.effective_resident_specs();
        let gen = if decision.sync_needed
            || decision.release_polish_id.is_some()
            || !decision.evict_lingering_asr_ids.is_empty()
        {
            rt.generation.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            rt.generation.load(Ordering::Acquire)
        };
        (gen, decision, polish, recognizers)
    });
    let Some((gen, decision, polish, recognizers)) = outcome else {
        return false;
    };
    let fast_recheck = decision.fast_recheck;
    let changed = decision.sync_needed
        || decision.release_polish_id.is_some()
        || !decision.evict_lingering_asr_ids.is_empty();
    let polish_for_health = (!changed).then(|| polish.clone()).flatten();
    if changed {
        let _ = apply_decision(app, gen, decision, polish, recognizers, &snapshot);
    }
    #[cfg(windows)]
    maybe_recover_demoted_polish_vram(
        app,
        polish_for_health,
        gen,
        Some(&snapshot),
        pipeline_idle,
    );
    #[cfg(not(windows))]
    let _ = polish_for_health;
    fast_recheck
}

fn apply_decision(
    app: &AppHandle,
    gen: u64,
    decision: Decision,
    polish: Option<LocalModelSpec>,
    recognizers: Vec<LocalModelSpec>,
    snapshot: &ResourceSnapshot,
) -> Result<(), String> {
    let rt = runtime();
    let _apply_guard = rt
        .apply_lock
        .lock()
        .map_err(|_| "模型驻留应用锁失败".to_string())?;
    // 丢弃并发下已经过期的旧决策，避免把已停用或旧模型重新写回。
    if gen != rt.generation.load(Ordering::Acquire) {
        return Ok(());
    }
    for (event_name, plugin_id, reason) in &decision.events {
        crate::application::diagnostics::event(
            "info",
            event_name,
            json!({
                "pluginId": plugin_id,
                "reason": reason,
                "gpuAvailableMb": snapshot.gpu_available_mb,
                "memoryAvailableMb": snapshot.memory_available_mb,
                "pressureLevel": snapshot.pressure_level,
            }),
        );
    }
    if polish.is_none() {
        crate::providers::local_llm::set_resident(None, app);
    }
    if let Some(release_id) = decision.release_polish_id {
        let _ = crate::providers::local_llm::release_if_idle(&release_id);
    }
    if !decision.evict_lingering_asr_ids.is_empty() {
        let _ = crate::providers::local_asr::cache::evict_lingering_for(&decision.evict_lingering_asr_ids);
    }
    // 先下发识别模型预载；若本次触发了后台识别模型加载且润色模型尚未加载，则等识别预载完成后再错峰加载润色，
    // 避免两个大模型同时抢占磁盘、PCIe 与 Vulkan 驱动导致双双变慢。
    let res = crate::providers::local_asr::cache::reconcile(recognizers, app);
    let stagger_polish = polish
        .as_ref()
        .is_some_and(|spec| !crate::providers::local_llm::has_loaded_plugin(&spec.plugin_id))
        && crate::providers::local_asr::cache::has_preload_in_flight();
    if stagger_polish {
        if let Some(ref spec) = polish {
            crate::providers::local_llm::clear_resident_if_different(&spec.plugin_id);
        }
        let deferred_app = app.clone();
        tauri::async_runtime::spawn(async move {
            crate::providers::local_asr::cache::wait_preloads_settled().await;
            let rt = runtime();
            let Ok(_guard) = rt.apply_lock.lock() else {
                return;
            };
            if gen != rt.generation.load(Ordering::Acquire) {
                return;
            }
            if let Some(ref spec) = polish {
                if let Ok(mut ctrl) = rt.controller.lock() {
                    ctrl.last_activated
                        .insert(spec.plugin_id.clone(), Instant::now());
                }
            }
            crate::providers::local_llm::set_resident(polish, &deferred_app);
            let _ = deferred_app.emit("plugin-registry-changed", ());
        });
    } else if polish.is_some() {
        crate::providers::local_llm::set_resident(polish, app);
    }
    if !decision.events.is_empty() {
        let _ = app.emit("plugin-registry-changed", ());
    }
    res
}

/// Windows 后台监控：订阅 DXGI 显存预算变更内核事件，无事时 5 秒轻醒检查物理内存；
/// 同时监测 `IDXGIFactory1::IsCurrent()`，在显示器变更时重建订阅，在显卡驱动更新/WDDM 重置时
/// 熔断进程内旧 Vulkan 上下文、驱逐旧 GPU 语音模型并回收润色子进程以便恢复新驱动 GPU。
#[cfg(windows)]
fn run_windows_watcher(app: AppHandle) {
    use crate::providers::local_asr::transcribe;
    use windows::core::Interface;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    struct DxgiWatcherSub {
        factory: IDXGIFactory1,
        adapter3: IDXGIAdapter3,
        cookie: u32,
        event: HANDLE,
    }

    impl Drop for DxgiWatcherSub {
        fn drop(&mut self) {
            unsafe {
                self.adapter3
                    .UnregisterVideoMemoryBudgetChangeNotification(self.cookie);
                let _ = CloseHandle(self.event);
            }
        }
    }

    fn subscribe_dxgi() -> (
        Option<DxgiWatcherSub>,
        Option<transcribe::GpuAdapterIdentity>,
    ) {
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return (None, None);
        };
        let identity = transcribe::query_primary_gpu_identity_from(&factory);
        let mut best: Option<(u64, IDXGIAdapter3)> = None;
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
                if let Ok(adapter3) = adapter.cast::<IDXGIAdapter3>() {
                    best = Some((dedicated, adapter3));
                }
            }
        }
        let Some((_, adapter3)) = best else {
            return (None, identity);
        };
        let Ok(event) = (unsafe { CreateEventW(None, false, false, None) }) else {
            return (None, identity);
        };
        let Ok(cookie) =
            (unsafe { adapter3.RegisterVideoMemoryBudgetChangeNotificationEvent(event) })
        else {
            unsafe {
                let _ = CloseHandle(event);
            }
            return (None, identity);
        };
        (
            Some(DxgiWatcherSub {
                factory,
                adapter3,
                cookie,
                event,
            }),
            identity,
        )
    }

    let (mut dxgi_subscription, mut last_gpu) = subscribe_dxgi();

    let mut fast_recheck = false;
    let mut last_eval = Instant::now() - WATCHER_MIN_EVAL_INTERVAL;
    loop {
        if runtime()
            .controller
            .lock()
            .is_ok_and(|c| c.disabled_until_restart)
        {
            break;
        }
        let wait_ms = if fast_recheck { 1_500 } else { 5_000 };
        if let Some(sub) = &dxgi_subscription {
            unsafe {
                WaitForSingleObject(sub.event, wait_ms);
            }
        } else {
            std::thread::sleep(Duration::from_millis(u64::from(wait_ms)));
        }
        let needs_rebind = dxgi_subscription
            .as_ref()
            .is_none_or(|sub| !unsafe { sub.factory.IsCurrent().as_bool() });
        if needs_rebind {
            dxgi_subscription = None;
            let (next_sub, next_gpu) = subscribe_dxgi();
            dxgi_subscription = next_sub;
            match transcribe::classify_gpu_change(last_gpu, next_gpu) {
                transcribe::GpuChange::DriverReset => {
                    transcribe::notify_gpu_driver_reset();
                    crate::providers::local_asr::cache::evict_gpu_transcribe();
                    crate::providers::local_llm::release(None);
                    let _ = app.emit("plugin-registry-changed", ());
                }
                transcribe::GpuChange::Appeared => {
                    crate::providers::local_llm::release(None);
                    let _ = app.emit("plugin-registry-changed", ());
                }
                transcribe::GpuChange::Unchanged => {}
            }
            last_gpu = next_gpu;
        }
        let elapsed = last_eval.elapsed();
        if elapsed < WATCHER_MIN_EVAL_INTERVAL {
            std::thread::sleep(WATCHER_MIN_EVAL_INTERVAL - elapsed);
        }
        last_eval = Instant::now();
        fast_recheck = run_evaluation_tick(&app);
    }
}

#[cfg(target_os = "macos")]
async fn run_macos_watcher(app: AppHandle) {
    let mut fast_recheck = false;
    loop {
        if runtime()
            .controller
            .lock()
            .is_ok_and(|c| c.disabled_until_restart)
        {
            break;
        }
        let wait = if fast_recheck {
            Duration::from_millis(1_500)
        } else {
            Duration::from_secs(3)
        };
        tokio::time::sleep(wait).await;
        let target = app.clone();
        fast_recheck = tauri::async_runtime::spawn_blocking(move || run_evaluation_tick(&target))
            .await
            .unwrap_or(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::plugin::ModelPackFileManifest;

    fn make_spec(plugin_id: &str, engine: &str) -> LocalModelSpec {
        LocalModelSpec {
            manifest_version: "1".into(),
            plugin_id: plugin_id.into(),
            provider_id: plugin_id.into(),
            engine: engine.into(),
            model_dir: "models".into(),
            files: vec![ModelPackFileManifest {
                path: "m.gguf".into(),
                sha256: "a".repeat(64),
                size_bytes: 1,
                download: None,
            }],
            params: json!({}),
        }
    }

    fn snap_8g(gpu_avail: Option<u64>, ram_avail: u64) -> ResourceSnapshot {
        ResourceSnapshot {
            gpu_memory_mb: 8192,
            gpu_available_mb: gpu_avail,
            memory_mb: 32768,
            memory_available_mb: Some(ram_avail),
            unified_memory: false,
            pressure_level: 0,
        }
    }

    #[test]
    fn eight_gb_gpu_auto_warms_asr_and_4b_polish_when_free() {
        let mut ctrl = ResidencyController::default();
        let now = Instant::now();
        let asr = make_spec("official.transcribe-qwen3-asr-1.7b", "transcribe-cpp");
        let polish = make_spec("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        let decision = ctrl.set_targets(
            vec![],
            vec![polish, asr],
            &snap_8g(Some(7200), 12000),
            &HashSet::new(),
            now,
            true,
        );
        assert!(decision.sync_needed);
        assert!(ctrl.is_auto_active("official.transcribe-qwen3-asr-1.7b"));
        assert!(ctrl.is_auto_active("official.llama-polish-4b"));
    }

    #[test]
    fn zero_available_vram_triggers_yield_and_high_frequency_events_respect_duration() {
        let mut ctrl = ResidencyController::default();
        let t0 = Instant::now();
        let asr = make_spec("official.transcribe-qwen3-asr-1.7b", "transcribe-cpp");
        let polish = make_spec("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        ctrl.set_targets(vec![], vec![polish, asr], &snap_8g(Some(7200), 12000), &HashSet::new(), t0, true);

        let t1 = t0 + LOAD_GRACE_PERIOD + Duration::from_secs(2);
        // 显存彻底归零（Some(0)），高频连续 5 次在 500ms 内触发时不应提前击穿 2 秒确认窗。
        for ms in [0, 100, 200, 300, 500] {
            let d = ctrl.evaluate(&snap_8g(Some(0), 10000), &HashSet::new(), t1 + Duration::from_millis(ms), true);
            assert!(d.fast_recheck);
            assert!(d.release_polish_id.is_none());
        }

        // 持续达到 2 秒后，精准先让出大头润色模型。
        let t2 = t1 + PRESSURE_CONFIRM_DURATION;
        let d2 = ctrl.evaluate(&snap_8g(Some(0), 10000), &HashSet::new(), t2, true);
        assert_eq!(d2.release_polish_id.as_deref(), Some("official.llama-polish-4b"));
        assert!(ctrl.is_yielded("official.llama-polish-4b"));
        assert!(ctrl.is_auto_active("official.transcribe-qwen3-asr-1.7b"));

        // 冷却期内即使显存充裕也不装回（此时识别模型已在显存中，剩余 6500 MB）。
        let loaded_asr = HashSet::from(["official.transcribe-qwen3-asr-1.7b".to_string()]);
        let t3 = t2 + Duration::from_secs(20);
        ctrl.evaluate(&snap_8g(Some(6500), 12000), &loaded_asr, t3, true);
        ctrl.evaluate(&snap_8g(Some(6500), 12000), &loaded_asr, t3 + Duration::from_secs(20), true);
        assert!(ctrl.is_yielded("official.llama-polish-4b"));

        // 冷却结束后高频事件不提前击穿 15 秒滞回；持续满 15 秒后静默装回。
        let t4 = t2 + YIELD_COOLDOWN + Duration::from_secs(1);
        ctrl.evaluate(&snap_8g(Some(6500), 12000), &loaded_asr, t4, true);
        ctrl.evaluate(&snap_8g(Some(6500), 12000), &loaded_asr, t4 + Duration::from_secs(10), true);
        assert!(ctrl.is_yielded("official.llama-polish-4b"));
        ctrl.evaluate(&snap_8g(Some(6500), 12000), &loaded_asr, t4 + RECOVERY_CONFIRM_DURATION, true);
        assert!(ctrl.is_auto_active("official.llama-polish-4b"));
    }

    #[test]
    fn pinned_models_are_never_yielded_and_busy_pipeline_defers_yield() {
        let mut ctrl = ResidencyController::default();
        let t0 = Instant::now();
        let pinned_asr = make_spec("official.transcribe-qwen3-asr-1.7b", "transcribe-cpp");
        let auto_polish = make_spec("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        ctrl.set_targets(
            vec![pinned_asr],
            vec![auto_polish],
            &snap_8g(Some(7200), 12000),
            &HashSet::new(),
            t0,
            true,
        );

        let t1 = t0 + LOAD_GRACE_PERIOD + Duration::from_secs(5);
        ctrl.evaluate(&snap_8g(Some(300), 10000), &HashSet::new(), t1, false);
        let busy = ctrl.evaluate(
            &snap_8g(Some(300), 10000),
            &HashSet::new(),
            t1 + PRESSURE_CONFIRM_DURATION,
            false,
        );
        assert!(busy.release_polish_id.is_none());
        assert!(ctrl.is_auto_active("official.llama-polish-4b"));

        let idle = ctrl.evaluate(
            &snap_8g(Some(300), 10000),
            &HashSet::new(),
            t1 + PRESSURE_CONFIRM_DURATION + Duration::from_secs(1),
            true,
        );
        assert_eq!(idle.release_polish_id.as_deref(), Some("official.llama-polish-4b"));
        let (polish, recognizers) = ctrl.effective_resident_specs();
        assert!(polish.is_none());
        assert_eq!(recognizers.len(), 1);
        assert_eq!(recognizers[0].plugin_id, "official.transcribe-qwen3-asr-1.7b");
    }

    #[test]
    fn lingering_deferred_model_is_evicted_under_vram_pressure() {
        let mut ctrl = ResidencyController::default();
        let t0 = Instant::now();
        let polish = make_spec("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        // 初始显存偏小，模型处于 Deferred 未预热。
        ctrl.set_targets(vec![], vec![polish], &snap_8g(Some(2500), 10000), &HashSet::new(), t0, true);
        assert!(!ctrl.is_auto_active("official.llama-polish-4b"));

        // 用户主动听写后模型进入 LINGER 驻留，此时游戏抢显存，同样触发释放。
        let loaded = HashSet::from(["official.llama-polish-4b".to_string()]);
        ctrl.evaluate(&snap_8g(Some(200), 10000), &loaded, t0 + Duration::from_secs(1), true);
        let d = ctrl.evaluate(
            &snap_8g(Some(200), 10000),
            &loaded,
            t0 + Duration::from_secs(1) + PRESSURE_CONFIRM_DURATION,
            true,
        );
        assert_eq!(d.release_polish_id.as_deref(), Some("official.llama-polish-4b"));
        assert!(ctrl.is_yielded("official.llama-polish-4b"));
    }

    #[test]
    fn macos_critical_memory_pressure_yields_immediately() {
        let mut ctrl = ResidencyController::default();
        let t0 = Instant::now();
        let polish = make_spec("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        let mac_ok = ResourceSnapshot {
            gpu_memory_mb: 12288,
            gpu_available_mb: Some(9000),
            memory_mb: 16384,
            memory_available_mb: Some(9000),
            unified_memory: true,
            pressure_level: 0,
        };
        ctrl.set_targets(vec![], vec![polish], &mac_ok, &HashSet::new(), t0, true);
        assert!(ctrl.is_auto_active("official.llama-polish-4b"));

        let mac_crit = ResourceSnapshot {
            gpu_available_mb: Some(1200),
            memory_available_mb: Some(1200),
            pressure_level: 2,
            ..mac_ok
        };
        let decision = ctrl.evaluate(&mac_crit, &HashSet::new(), t0 + Duration::from_secs(1), true);
        assert_eq!(decision.release_polish_id.as_deref(), Some("official.llama-polish-4b"));
        assert!(ctrl.is_yielded("official.llama-polish-4b"));
    }

    #[test]
    fn probe_loaded_ids_never_deadlocks_with_controller_lock_and_asr_status() {
        let asr = make_spec("official.transcribe-qwen3-asr-1.7b", "transcribe-cpp");
        let _guard = runtime().controller.lock().unwrap();
        // 即使在持有 controller 锁的极端情况下，底层纯查询也不得回调 controller 引发自死锁。
        assert!(!crate::providers::local_asr::cache::is_loaded_or_lingering(&asr));
        drop(_guard);
        assert!(probe_loaded_ids(&[asr.clone()]).is_empty());
        assert_eq!(crate::providers::local_asr::cache::status(&asr).unwrap().state, "unloaded");
    }

    #[test]
    fn igpu_small_dedicated_vram_does_not_trigger_false_vram_pressure() {
        let mut ctrl = ResidencyController::default();
        let t0 = Instant::now();
        let asr = make_spec("official.transcribe-qwen3-asr-0.6b", "transcribe-cpp");
        let igpu = ResourceSnapshot {
            gpu_memory_mb: 128,
            gpu_available_mb: Some(96),
            memory_mb: 16384,
            memory_available_mb: Some(8192),
            unified_memory: false,
            pressure_level: 0,
        };
        ctrl.set_targets(vec![], vec![asr], &igpu, &HashSet::new(), t0, true);
        let loaded = HashSet::from(["official.transcribe-qwen3-asr-0.6b".to_string()]);
        let d1 = ctrl.evaluate(&igpu, &loaded, t0 + Duration::from_secs(1), true);
        let d2 = ctrl.evaluate(
            &igpu,
            &loaded,
            t0 + Duration::from_secs(1) + PRESSURE_CONFIRM_DURATION,
            true,
        );
        assert!(d1.evict_lingering_asr_ids.is_empty());
        assert!(d2.evict_lingering_asr_ids.is_empty());
        assert!(!ctrl.is_yielded("official.transcribe-qwen3-asr-0.6b"));
    }

    #[test]
    fn at_most_one_polish_model_becomes_auto_active() {
        let mut ctrl = ResidencyController::default();
        let t0 = Instant::now();
        let p4 = make_spec("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        let p9 = make_spec("official.llama-polish-9b", crate::providers::local_llm::ENGINE);
        let snap_24g = ResourceSnapshot {
            gpu_memory_mb: 24576,
            gpu_available_mb: Some(22000),
            memory_mb: 32768,
            memory_available_mb: Some(20000),
            unified_memory: false,
            pressure_level: 0,
        };
        ctrl.set_targets(vec![], vec![p9, p4], &snap_24g, &HashSet::new(), t0, true);
        let active_count = [
            ctrl.is_auto_active("official.llama-polish-4b"),
            ctrl.is_auto_active("official.llama-polish-9b"),
        ]
        .into_iter()
        .filter(|&v| v)
        .count();
        assert_eq!(active_count, 1);

        let t1 = t0 + LOAD_GRACE_PERIOD + Duration::from_secs(2);
        ctrl.evaluate(&snap_8g(Some(200), 10000), &HashSet::new(), t1, true);
        let d = ctrl.evaluate(
            &snap_8g(Some(200), 10000),
            &HashSet::new(),
            t1 + PRESSURE_CONFIRM_DURATION,
            true,
        );
        assert!(d.release_polish_id.is_some());
        let (polish_after_yield, _) = ctrl.effective_resident_specs();
        assert!(polish_after_yield.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn demoted_vram_recovery_budget_accounts_for_reclaimable_local_vram() {
        // 8GB 独显（可用 7300 MB）：1.7B ASR 占 1800 MB，4B 润色（3500 MB）被换出 1000 MB 后旧子进程仍占 2500 MB，
        // 主进程实测 gpu_available_mb = 3000 MB；不加回旧子进程 2500 MB 会误拦自愈，加回后 5500 >= 3500 + 1500 放行。
        let snap = snap_8g(Some(3000), 12000);
        let fp_4b = model_footprint("official.llama-polish-4b", crate::providers::local_llm::ENGINE);
        assert!(!snap.can_fit(fp_4b, 0, 0, true));
        let adjusted = snapshot_after_reclaiming_local_vram(&snap, 2500);
        assert!(adjusted.can_fit(fp_4b, 0, 0, true));
        // 若显存真被外部重负载吃紧（即使回收旧子进程 2500 MB 也仅剩 3500 MB < 5000 MB），仍应拦截防震荡。
        let tight = snap_8g(Some(1000), 12000);
        assert!(!snapshot_after_reclaiming_local_vram(&tight, 2500).can_fit(fp_4b, 0, 0, true));
    }
}
