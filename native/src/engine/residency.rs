//! 驻留计划只保留选中的模型权重。音频流、热词、取消信号和上下文由各次任务独立持有。
use super::*;
use crate::{application::LocalModelMode, state::Studio};
use nsh_core::prelude::{computed, effect, spawn, timer};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, OnceLock};
use std::time::Instant;

const LLM_ENGINE: &str = "llama-cpp";
#[derive(Clone)]
pub(crate) struct LocalModelSpec {
    plugin_id: String,
    engine: String,
}

include!("../../../src-tauri/src/application/model_residency_policy.rs");

#[cfg(windows)]
include!("../../../src-tauri/src/application/model_hardware.rs");

#[cfg(windows)]
fn snapshot() -> ResourceSnapshot {
    let probe = hardware_probe();
    ResourceSnapshot {
        gpu_memory_mb: probe.summary.gpu_memory_mb,
        gpu_available_mb: probe.gpu_available_mb,
        memory_mb: probe.summary.memory_mb,
        memory_available_mb: probe.memory_available_mb,
        ..Default::default()
    }
}

#[cfg(target_os = "macos")]
fn snapshot() -> ResourceSnapshot {
    let hw = crate::macos_native::hardware();
    let memory_mb = hw.memory_bytes / (1024 * 1024);
    let gpu_memory_mb = hw.gpu_working_set_bytes / (1024 * 1024);
    let memory_available_mb =
        (hw.available_memory_bytes > 0).then_some(hw.available_memory_bytes / (1024 * 1024));
    let gpu_available_mb = if hw.unified_memory {
        memory_available_mb
            .filter(|_| gpu_memory_mb > 0)
            .map(|v| v.min(gpu_memory_mb))
    } else {
        None
    };
    let pressure_level = crate::macos_native::memory_pressure_level().clamp(0, 2);
    ResourceSnapshot {
        memory_mb,
        memory_available_mb,
        gpu_available_mb,
        gpu_memory_mb,
        unified_memory: hw.unified_memory,
        pressure_level,
    }
}

/// 供诊断摘要采集跨平台硬件信息：(memory_mb, memory_available_mb, gpu_name, gpu_memory_mb, gpu_available_mb, unified_memory)。
pub(crate) fn resource_snapshot_for_diag() -> (u64, Option<u64>, Option<String>, u64, Option<u64>, bool) {
    #[cfg(windows)]
    {
        let probe = hardware_probe();
        (
            probe.summary.memory_mb,
            probe.memory_available_mb,
            probe.summary.gpu_name,
            probe.summary.gpu_memory_mb,
            probe.gpu_available_mb,
            probe.summary.unified_memory,
        )
    }
    #[cfg(target_os = "macos")]
    {
        let hw = crate::macos_native::hardware();
        let memory_mb = hw.memory_bytes / (1024 * 1024);
        let memory_available_mb =
            (hw.available_memory_bytes > 0).then_some(hw.available_memory_bytes / (1024 * 1024));
        let gpu_memory_mb = hw.gpu_working_set_bytes / (1024 * 1024);
        let gpu_available_mb = if hw.unified_memory {
            memory_available_mb
                .filter(|_| gpu_memory_mb > 0)
                .map(|v| v.min(gpu_memory_mb))
        } else {
            None
        };
        (
            memory_mb,
            memory_available_mb,
            hw.gpu_name,
            gpu_memory_mb,
            gpu_available_mb,
            hw.unified_memory,
        )
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        (0, None, None, 0, None, false)
    }
}

struct Entry<T> {
    path: PathBuf,
    value: OnceLock<Result<T, String>>,
}
pub(super) struct Slot<T>(Mutex<Option<Arc<Entry<T>>>>);

impl<T: Clone> Slot<T> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(None))
    }
    fn current(&self) -> Option<Arc<Entry<T>>> {
        self.0.lock().expect("模型目录锁").clone()
    }
    pub(super) fn select(&self, path: Option<&Path>) {
        let previous = {
            let mut cell = self.0.lock().expect("模型目录锁");
            if cell.as_ref().map(|e| e.path.as_path()) == path {
                return;
            }
            std::mem::replace(
                &mut *cell,
                path.map(|p| {
                    Arc::new(Entry {
                        path: p.to_owned(),
                        value: OnceLock::new(),
                    })
                }),
            )
        };
        // 析构引擎和加载权重都可能阻塞，不能占着目录锁。
        drop(previous);
    }
    pub(super) fn get(
        &self,
        path: &Path,
        load: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(entry) = self.current().filter(|e| e.path == path) else {
            return load();
        };
        let result = entry.value.get_or_init(load).clone();
        if result.is_err() {
            let mut cell = self.0.lock().expect("模型目录锁");
            if cell.as_ref().is_some_and(|e| Arc::ptr_eq(e, &entry)) {
                *cell = None;
            }
        }
        result
    }
    pub(super) fn loaded(&self, path: &Path) -> Option<T> {
        self.current()
            .filter(|e| e.path == path)?
            .value
            .get()?
            .as_ref()
            .ok()
            .cloned()
    }
    pub(super) fn clear_if(&self, pred: impl FnOnce(&T) -> bool) {
        let evicted = {
            let mut cell = self.0.lock().expect("模型目录锁");
            let should_clear = cell
                .as_ref()
                .and_then(|e| e.value.get())
                .and_then(|r| r.as_ref().ok())
                .is_some_and(pred);
            if should_clear {
                cell.take()
            } else {
                None
            }
        };
        drop(evicted);
    }
}

fn clear_text_slot_for_plugin(plugin_id: &str) {
    if let Some(extra) = crate::packs::find_installed_extra_pack(plugin_id)
        && extra.kind() == crate::packs::ExtraPackKind::Polish
        && let Ok(file) = extra.model_file()
        && TEXT.current().is_some_and(|e| e.path == file)
    {
        TEXT.select(None);
    }
    TEXT.clear_if(|cell| {
        cell.try_lock().ok().is_some_and(|lease| {
            lease
                .as_ref()
                .is_some_and(|p| p.spec.plugin_id == plugin_id)
        })
    });
}

type ProcessCell = Arc<tokio::sync::Mutex<Option<ModelProcess>>>;
pub(super) static TEXT: Slot<ProcessCell> = Slot::new();
static STOP: LazyLock<crate::cancellation::CancellationFlag> =
    LazyLock::new(|| crate::cancellation::CancellationFlag::new(false));

static STUDIO_OPEN: AtomicBool = AtomicBool::new(false);
static FAST_RECHECK: AtomicBool = AtomicBool::new(false);
static READY: Mutex<Vec<String>> = Mutex::new(Vec::new());
static LAST_STATUSES: LazyLock<Mutex<Vec<(Package, Status)>>> = LazyLock::new(Default::default);
static EXTRA_STATUSES: LazyLock<Mutex<HashMap<String, Status>>> = LazyLock::new(Default::default);
static LOADING: Mutex<Option<String>> = Mutex::new(None);
static FAIL_REASONS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
static LIVE_RECOMMENDATION: LazyLock<Mutex<(Option<Instant>, Recommendation)>> =
    LazyLock::new(|| Mutex::new((None, Recommendation::default())));
static RELEASE: Mutex<Vec<Package>> = Mutex::new(Vec::new());
static EXTRA_RELEASE: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Default::default);
static SUSPENDED_PACKS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);
static RELEASE_ACKS: LazyLock<Mutex<Vec<std::sync::mpsc::SyncSender<()>>>> =
    LazyLock::new(Default::default);
static POLISH_RECONCILE: AtomicBool = AtomicBool::new(false);
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(crate) fn wake() {
    POLISH_RECONCILE.store(true, Ordering::Release);
    WAKE.notify_one();
}

pub(crate) fn wake_reconcile_polish() {
    POLISH_RECONCILE.store(true, Ordering::Release);
    FAST_RECHECK.store(true, Ordering::Release);
    WAKE.notify_one();
}

pub(crate) fn is_model_yielded(plugin_id: &str) -> bool {
    if let Ok(guard) = LAST_STATUSES.lock()
        && guard
            .iter()
            .any(|(pack, status)| pack.manifest().id == plugin_id && *status == Status::Yielded)
    {
        return true;
    }
    EXTRA_STATUSES
        .lock()
        .ok()
        .is_some_and(|map| map.get(plugin_id) == Some(&Status::Yielded))
}

fn release_unwanted_polish(keep_plugin_id: Option<&str>) {
    if !sayit_sdk_host::local_llm::release_polish_if_idle(keep_plugin_id) {
        POLISH_RECONCILE.store(true, Ordering::Release);
        FAST_RECHECK.store(true, Ordering::Release);
    }
}
#[cfg(windows)]
const VRAM_HEALTH_PROBE_INTERVAL: Duration = Duration::from_secs(30);
#[cfg(windows)]
const VRAM_DEMOTION_RECOVER_COOLDOWN: Duration = Duration::from_secs(120);

#[cfg(windows)]
pub(crate) fn notify_vram_demoted() {
    FAST_RECHECK.store(true, Ordering::Release);
    WAKE.notify_one();
}

fn is_pack_suspended(id: &str) -> bool {
    SUSPENDED_PACKS
        .lock()
        .ok()
        .is_some_and(|m| m.get(id).copied().unwrap_or(0) > 0)
}

pub(crate) struct SuspendPackGuard {
    id: String,
}

impl Drop for SuspendPackGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = SUSPENDED_PACKS.lock() {
            if let Some(cnt) = map.get_mut(&self.id) {
                if *cnt <= 1 {
                    map.remove(&self.id);
                } else {
                    *cnt -= 1;
                }
            }
        }
        WAKE.notify_one();
    }
}

/// 在卸载或覆盖重装本地模型包期间挂起该模型包的常驻预热并同步释放其权重句柄与子进程，
/// 防止后台 `residency::watch` 在删除/重命名前重新打开权重文件导致 Windows 文件锁失败。
pub(crate) fn suspend_pack_blocking(plugin_id: &str) -> SuspendPackGuard {
    if let Ok(mut map) = SUSPENDED_PACKS.lock() {
        *map.entry(plugin_id.to_owned()).or_insert(0) += 1;
    }
    let builtin = Package::ALL
        .into_iter()
        .find(|p| p.manifest().id == plugin_id);
    if let Some(pack) = builtin {
        match pack {
            Package::Text(_) => {
                TEXT.select(None);
                sayit_sdk_host::local_llm::release(Some(plugin_id));
            }
            _ => recognition::release_one(pack),
        }
    } else {
        recognition::release_extra(plugin_id);
        clear_text_slot_for_plugin(plugin_id);
        sayit_sdk_host::local_llm::release(Some(plugin_id));
    }
    if let Ok(mut ready) = READY.lock() {
        ready.retain(|entry| entry != plugin_id);
    }
    if let Ok(mut guard) = EXTRA_STATUSES.lock() {
        guard.remove(plugin_id);
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    if let Some(pack) = builtin {
        if let Ok(mut queue) = RELEASE.lock() {
            queue.push(pack);
        }
    } else if let Ok(mut queue) = EXTRA_RELEASE.lock() {
        queue.push(plugin_id.to_owned());
    }
    if let Ok(mut acks) = RELEASE_ACKS.lock() {
        acks.push(tx);
    }
    WAKE.notify_one();
    let _ = rx.recv_timeout(Duration::from_secs(2));
    SuspendPackGuard {
        id: plugin_id.to_owned(),
    }
}

pub(crate) fn failure_reason(pack: Package) -> Option<String> {
    FAIL_REASONS
        .lock()
        .ok()
        .and_then(|map| map.get(&pack.manifest().id).cloned())
}

pub(crate) fn failure_reason_id(id: &str) -> Option<String> {
    FAIL_REASONS
        .lock()
        .ok()
        .and_then(|map| map.get(id).cloned())
}

pub(crate) fn extra_status(id: &str) -> Option<Status> {
    EXTRA_STATUSES
        .lock()
        .ok()
        .and_then(|map| map.get(id).copied())
}

pub(crate) fn mode_changed(pack: Package, next: LocalModelMode, release: bool) {
    // 仅停用由下一轮常规清理回收；立即释放同步卸下句柄并等待调度器确认释放完成。
    if next == LocalModelMode::Off && !release {
        return;
    }
    if release {
        let id = pack.manifest().id.as_str();
        let released_now = match pack {
            Package::Text(_) => {
                TEXT.select(None);
                let done = sayit_sdk_host::local_llm::request_release_when_idle(id);
                if !done {
                    POLISH_RECONCILE.store(true, Ordering::Release);
                    FAST_RECHECK.store(true, Ordering::Release);
                }
                done
            }
            _ => {
                recognition::release_one(pack);
                true
            }
        };
        if released_now && let Ok(mut ready) = READY.lock() {
            ready.retain(|entry| entry != id);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        RELEASE.lock().expect("释放队列锁").push(pack);
        if let Ok(mut acks) = RELEASE_ACKS.lock() {
            acks.push(tx);
        }
        WAKE.notify_one();
        let _ = rx.recv_timeout(Duration::from_secs(2));
        return;
    }
    WAKE.notify_one();
}

pub(crate) fn studio_opened() {
    STUDIO_OPEN.store(true, Ordering::Release);
    nsh_core::prelude::cleanup(|| STUDIO_OPEN.store(false, Ordering::Release));
}

pub(crate) fn ready_models() -> String {
    READY.lock().expect("驻留诊断锁").join(", ")
}

pub(crate) fn status_snapshot() -> Vec<(Package, Status)> {
    LAST_STATUSES
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub(crate) fn extra_status_snapshot() -> HashMap<String, Status> {
    EXTRA_STATUSES
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub(crate) fn auto_residency_summary(p: &Preferences) -> serde_json::Value {
    let builtin = status_snapshot();
    let extra = extra_status_snapshot();
    let mut active = Vec::new();
    let mut yielded = Vec::new();
    let mut deferred = Vec::new();
    for pack in Package::ALL {
        if pack.mode(p) != LocalModelMode::OnDemand {
            continue;
        }
        let id = pack.manifest().id.clone();
        match builtin.iter().find(|(pk, _)| *pk == pack).map(|(_, st)| *st) {
            Some(Status::Ready) => active.push(id),
            Some(Status::Yielded) => yielded.push(id),
            Some(Status::Waiting) => deferred.push(id),
            _ => {}
        }
    }
    for pack in crate::packs::installed_extra_packs() {
        if pack.mode(p) != LocalModelMode::OnDemand {
            continue;
        }
        let id = pack.manifest.id;
        match extra.get(&id).copied() {
            Some(Status::Ready) => active.push(id),
            Some(Status::Yielded) => yielded.push(id),
            Some(Status::Waiting) => deferred.push(id),
            _ => {}
        }
    }
    serde_json::json!({
        "active": active,
        "yielded": yielded,
        "deferred": deferred,
    })
}

/// 返回用于脱敏诊断摘要与 JSON 的设备显存/统一内存容量（GB）及是否统一内存。
pub(crate) fn hardware_memory_gb() -> (Option<f64>, bool) {
    let snap = snapshot();
    let unified = snap.unified_memory;
    let mb = if unified {
        if snap.gpu_memory_mb > 0 {
            snap.gpu_memory_mb
        } else {
            snap.memory_mb
        }
    } else if snap.gpu_memory_mb > 0 {
        snap.gpu_memory_mb
    } else {
        snap.memory_mb
    };
    let gb = (mb > 0).then(|| mb as f64 / 1024.0);
    (gb, unified)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Status {
    Ready,
    Loading,
    Failed,
    Yielded,
    Waiting,
}

impl Plan {
    fn statuses(&self) -> Vec<(Package, Status)> {
        let ready = READY.lock().expect("驻留诊断锁");
        let loading = LOADING.lock().ok().and_then(|g| g.clone());
        self.selected
            .iter()
            .map(|(pack, _)| {
                let id = &pack.manifest().id;
                let status = if loading.as_deref() == Some(id.as_str()) {
                    Status::Loading
                } else if ready.iter().any(|entry| entry == id) {
                    Status::Ready
                } else if self.failed.contains(id) {
                    Status::Failed
                } else if self.controller.is_yielded(id) {
                    Status::Yielded
                } else {
                    Status::Waiting
                };
                (*pack, status)
            })
            .collect()
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Recommendation {
    pub picks: [Option<Package>; 2],
    pub footprint_mb: u64,
    pub unified: bool,
    pub unified_memory: bool,
    pub eased: bool,
    pub gpu_mb: u64,
}

fn minimum_gpu(pack: Package) -> u64 {
    match pack {
        Package::Speech(SpeechModel::Cohere | SpeechModel::Qwen17)
        | Package::Text(Polish::Light) => 4096,
        Package::Speech(SpeechModel::Qwen06) => 2048,
        Package::Text(Polish::Balanced) => 6144,
        Package::Text(Polish::Large) => 8192,
        _ => 0,
    }
}

fn footprint(pack: Package) -> ModelFootprint {
    let m = pack.manifest();
    model_footprint(&m.id, &m.data.engine)
}

impl Recommendation {
    pub fn insufficient(self, pack: Package) -> Option<u64> {
        let minimum = minimum_gpu(pack);
        (self.picks[0].is_some() && self.gpu_mb + 512 < minimum).then_some(minimum / 1024)
    }

    // 和 localModelNeeds.ts 一致，先为语音识别预留空间，再选能同时运行的整理模型。
    fn for_device(r: &ResourceSnapshot) -> Self {
        let total = r.gpu_memory_mb;
        if total == 0 && r.memory_mb == 0 {
            return Self::default();
        }
        let plan = |mb: u64| {
            let budget = mb + 512;
            let primary = Package::Speech(SpeechModel::Qwen17);
            let speech = if budget >= minimum_gpu(primary) {
                primary
            } else {
                Package::Speech(SpeechModel::FunAsr)
            };
            let fp = footprint(speech);
            let reserve = if r.unified_memory { 1024 } else { 512 };
            let left = budget.saturating_sub(reserve + if fp.uses_gpu { fp.mb } else { 0 });
            let polish = [Polish::Balanced, Polish::Light]
                .map(Package::Text)
                .into_iter()
                .find(|pack| budget >= minimum_gpu(*pack) && footprint(*pack).mb <= left);
            [Some(speech), polish]
        };
        let live = r
            .gpu_available_mb
            .filter(|v| *v > 0)
            .unwrap_or(total)
            .clamp(total * 3 / 5, total);
        let picks = plan(live);
        Self {
            picks,
            footprint_mb: picks.into_iter().flatten().map(|p| footprint(p).mb).sum(),
            unified: r.unified_memory
                || !picks
                    .into_iter()
                    .flatten()
                    .any(|pack| footprint(pack).uses_gpu),
            unified_memory: r.unified_memory,
            eased: picks != plan(total),
            gpu_mb: total,
        }
    }
}

pub(crate) fn recommend() -> Recommendation {
    if let Ok(mut guard) = LIVE_RECOMMENDATION.lock() {
        let stale = guard
            .0
            .is_none_or(|ts| ts.elapsed() >= Duration::from_secs(10));
        if stale {
            guard.1 = Recommendation::for_device(&snapshot());
            guard.0 = Some(Instant::now());
        }
        return guard.1;
    }
    Recommendation::for_device(&snapshot())
}

fn active_extra_asr_for(p: &Preferences, usage: Recognition) -> Option<crate::packs::ExtraPack> {
    if !matches!(p.online_asr(usage), Ok(None)) {
        return None;
    }
    let id = p.selection.extra_local_asr.get(&usage)?.trim();
    if id.is_empty() {
        return None;
    }
    let extra = crate::packs::find_installed_extra_pack(id)?;
    (extra.kind() == crate::packs::ExtraPackKind::Asr && extra.mode(p) != LocalModelMode::Off)
        .then_some(extra)
}

fn active_extra_polish_for(p: &Preferences, usage: &str) -> Option<crate::packs::ExtraPack> {
    let id = p.selection.extra_local_polish_for(usage)?;
    let extra = crate::packs::find_installed_extra_pack(id)?;
    (extra.kind() == crate::packs::ExtraPackKind::Polish && extra.mode(p) != LocalModelMode::Off)
        .then_some(extra)
}

#[cfg(test)]
fn targets(p: &Preferences, installed: Models, auto: bool) -> Vec<Package> {
    let has_extra_polish = active_extra_packs(p)
        .iter()
        .any(|e| e.kind() == crate::packs::ExtraPackKind::Polish);
    targets_with_extra(p, installed, auto, has_extra_polish)
}

fn targets_with_extra(
    p: &Preferences,
    installed: Models,
    auto: bool,
    has_extra_polish: bool,
) -> Vec<Package> {
    let mut list = vec![];
    if p.needs_setup || p.execution == crate::application::ExecutionMode::Cloud {
        return list;
    }
    let available = installed.enabled(p);
    let mut push = |pack: Package| {
        if (auto || pack.mode(p) == LocalModelMode::Pinned) && !list.contains(&pack) {
            list.push(pack);
        }
    };
    let mut include = |prefs: &Preferences, usage| {
        if let Some(extra_asr) = active_extra_asr_for(prefs, usage) {
            if extra_asr.manifest.data.engine != "transcribe-cpp"
                && !prefs.disable_punctuation
                && available.punctuation
            {
                push(Package::Punctuation);
            }
        } else {
            let model = prefs.speech_model(usage);
            if matches!(prefs.online_asr(usage), Ok(None)) && available.has(model) {
                push(Package::Speech(model));
                if !model.built_in_punctuation()
                    && !prefs.disable_punctuation
                    && available.punctuation
                {
                    push(Package::Punctuation);
                }
            }
        }
        if usage == Recognition::Dictation
            && !has_extra_polish
            && prefs.polish
            && prefs.dictation_route().is_none()
            && active_extra_polish_for(prefs, crate::services::DICTATION_POLISH).is_none()
        {
            let model = prefs.local_model(None);
            if available.local(model) == Model::Current {
                push(Package::Text(model));
            }
        }
    };
    for usage in [
        Recognition::Dictation,
        Recognition::Captions,
        Recognition::File,
    ] {
        include(p, usage);
    }
    for profile in p.profiles.iter().filter(|profile| profile.enabled) {
        let mut routed = p.clone();
        routed.apply_dictation_profile(profile);
        include(&routed, Recognition::Dictation);
    }
    drop(include);
    drop(push);
    // 扩展润色包在用时独占单槽 TEXT，绝不把内置 Package::Text 再塞进 targets。
    if !has_extra_polish {
        let mut push_local_polish = |model: Polish, allow_auto: bool| {
            let pack = Package::Text(model);
            if !list.iter().any(|item| matches!(item, Package::Text(_)))
                && available.local(model) == Model::Current
                && ((allow_auto && auto) || pack.mode(p) == LocalModelMode::Pinned)
                && !list.contains(&pack)
            {
                list.push(pack);
            }
        };
        // 非听写任务走内置本地模型时，仅用户显式设为 Pinned（「始终常驻」）才纳入，
        // 避免关闭听写润色与字幕翻译后仍强制常驻 4GB 本地模型。
        for task in [
            Task::Translate,
            Task::Edit,
            Task::Polish,
            Task::Summary,
            Task::Optimize,
        ] {
            if !p.uses_service(task)
                && !(task == Task::Translate && p.dedicated_translation().is_some())
                && active_extra_polish_for(p, task.usage()).is_none()
            {
                push_local_polish(p.local_model(Some(task)), false);
            }
        }
        if !p.cloud_captions() && active_extra_polish_for(p, "字幕翻译").is_none() {
            push_local_polish(p.subtitle_model(), p.style.translate);
        }
    }
    list.sort_by_key(|pack| pack.mode(p) != LocalModelMode::Pinned);
    list
}

#[derive(Default)]
struct Plan {
    controller: ResidencyController,
    selected: Vec<(Package, PathBuf)>,
    selected_modes: Vec<LocalModelMode>,
    failed: HashSet<String>,
    releases: Vec<Package>,
    extra_controller: ResidencyController,
    extra_selected: Vec<(String, PathBuf)>,
    extra_modes: Vec<LocalModelMode>,
    extra_failed: HashSet<String>,
    extra_releases: Vec<String>,
    had_extra_polish: bool,
    #[cfg(windows)]
    last_vram_probe: Option<Instant>,
    #[cfg(windows)]
    last_vram_recover: Option<Instant>,
}

#[cfg(windows)]
impl Plan {
    /// 空闲时检查已常驻的润色模型是否被 Windows WDDM 换出到共享内存；
    /// 确认换出且计入旧子进程可归还显存后余量充裕时，静默重建子进程以恢复满速推理。
    /// 返回重建（或跳过）后该润色模型当前是否处于已加载就绪态。
    fn maybe_recover_demoted_polish(
        &mut self,
        plugin_id: &str,
        engine: &str,
        path: &Path,
        snapshot: &ResourceSnapshot,
        busy: bool,
    ) -> bool {
        if busy
            || STOP.load(Ordering::Acquire)
            || is_pack_suspended(plugin_id)
            || snapshot.gpu_memory_mb < MIN_DISCRETE_VRAM_MB
        {
            return true;
        }
        let now = Instant::now();
        if self
            .last_vram_recover
            .is_some_and(|t| now.duration_since(t) < VRAM_DEMOTION_RECOVER_COOLDOWN)
        {
            return true;
        }
        let urgent = super::consume_local_llm_vram_demoted_flag();
        let due = urgent
            || self
                .last_vram_probe
                .is_none_or(|t| now.duration_since(t) >= VRAM_HEALTH_PROBE_INTERVAL);
        if !due {
            return true;
        }
        self.last_vram_probe = Some(now);
        let Some(reclaimable_local_mb) = super::probe_local_llm_vram_demoted(path) else {
            return true;
        };
        let fp = model_footprint(plugin_id, engine);
        let mut after_release = snapshot.clone();
        if let Some(avail) = after_release.gpu_available_mb {
            let cap = after_release.gpu_memory_mb;
            let next = avail.saturating_add(reclaimable_local_mb);
            after_release.gpu_available_mb = Some(if cap > 0 { next.min(cap) } else { next });
        }
        if !after_release.can_fit(fp, 0, 0, true) {
            return true;
        }
        if STOP.load(Ordering::Acquire) || is_pack_suspended(plugin_id) {
            return true;
        }
        self.last_vram_recover = Some(now);
        crate::dlog!(
            "[resident] 检测到润色模型 {plugin_id} 显存被换出到共享内存且当前显存充裕（可回收 {reclaimable_local_mb}MB），正在自动重建子进程"
        );
        TEXT.select(None);
        super::clear_local_llm_vram_demoted_flag();
        if STOP.load(Ordering::Acquire) || is_pack_suspended(plugin_id) {
            return false;
        }
        TEXT.select(Some(path));
        if let Err(err) = model_runtime()
            .and_then(|rt| rt.block_on(LocalModel::open(path.to_path_buf(), &STOP)).map(drop))
        {
            crate::dlog!(
                "[resident] 自动重建润色模型 {plugin_id} 失败：{}",
                super::redact_paths(&err)
            );
            return false;
        }
        true
    }
}

fn loaded(pack: Package, path: &Path) -> bool {
    match pack {
        Package::Text(_) => {
            TEXT.loaded(path).is_some_and(|cell| {
                cell.try_lock().map_or(true, |mut lease| {
                    lease
                        .as_mut()
                        .is_some_and(|p| matches!(p.process.try_wait(), Ok(None)))
                })
            }) || sayit_sdk_host::local_llm::has_loaded_plugin(&pack.manifest().id)
        }
        _ => recognition::loaded(pack, path),
    }
}

fn select(
    active: &[(Package, PathBuf)],
    has_extra_polish: bool,
    keep_polish_id: Option<&str>,
) {
    recognition::select(|kind| {
        active
            .iter()
            .find(|(pack, _)| *pack == kind)
            .map(|(_, path)| path.clone())
    });
    if !has_extra_polish {
        let active_text = active
            .iter()
            .find(|(pack, _)| matches!(pack, Package::Text(_)));
        TEXT.select(active_text.map(|(_, path)| path.as_path()));
        release_unwanted_polish(keep_polish_id);
    }
}

fn release_builtin(has_extra_polish: bool) {
    select(&[], has_extra_polish, None);
    if let Ok(mut ready) = READY.lock() {
        ready.retain(|id| !Package::ALL.iter().any(|p| p.manifest().id == *id));
    }
    if let Ok(mut guard) = LAST_STATUSES.lock() {
        guard.clear();
    }
}

impl Plan {
    fn tick(
        &mut self,
        p: &Preferences,
        wanted: Vec<Package>,
        prewarm: bool,
        busy: bool,
        has_extra_polish: bool,
        on_status: &impl Fn(Vec<(Package, Status)>),
    ) {
        let selected = wanted
            .into_iter()
            .filter_map(|pack| {
                let path = match pack {
                    Package::Text(m) => llm_model(p, m).ok()?.0,
                    _ => pack.dir(p),
                };
                Some((pack, path))
            })
            .collect::<Vec<_>>();
        let releases = std::mem::take(&mut self.releases);
        if selected.is_empty() {
            release_builtin(has_extra_polish);
            self.controller = ResidencyController::default();
            self.selected.clear();
            self.selected_modes.clear();
            self.failed.clear();
            on_status(Vec::new());
            return;
        }
        let snapshot = snapshot();
        let now = Instant::now();
        let loaded_ids = selected
            .iter()
            .filter(|(pack, path)| loaded(*pack, path))
            .map(|(pack, _)| pack.manifest().id.clone())
            .collect();
        let selected_modes = selected
            .iter()
            .map(|(pack, _)| pack.mode(p))
            .collect::<Vec<_>>();
        for pack in releases {
            if pack.mode(p) == LocalModelMode::OnDemand {
                self.controller.mark_yielded(&pack.manifest().id, now);
            }
        }
        if selected != self.selected || selected_modes != self.selected_modes {
            self.failed.retain(|id| {
                selected.iter().zip(&selected_modes).any(|(pair, mode)| {
                    pair.0.manifest().id == *id
                        && self
                            .selected
                            .iter()
                            .zip(&self.selected_modes)
                            .any(|(prev, m)| prev == pair && m == mode)
                })
            });
            let specs: Vec<LocalModelSpec> = selected
                .iter()
                .map(|(pack, _)| {
                    let m = pack.manifest();
                    LocalModelSpec {
                        plugin_id: m.id.clone(),
                        engine: m.data.engine.clone(),
                    }
                })
                .collect();
            let (pinned, auto): (Vec<_>, Vec<_>) = specs
                .into_iter()
                .zip(selected.iter())
                .partition(|(_, (pack, _))| pack.mode(p) == LocalModelMode::Pinned);
            self.controller.set_targets(
                pinned.into_iter().map(|(spec, _)| spec).collect(),
                auto.into_iter().map(|(spec, _)| spec).collect(),
                &snapshot,
                &loaded_ids,
                now,
                true,
            );
            self.selected = selected;
            self.selected_modes = selected_modes;
        }
        let decision = self.controller.evaluate(&snapshot, &loaded_ids, now, !busy);
        if decision.fast_recheck {
            FAST_RECHECK.store(true, Ordering::Release);
        }
        for (event, id, reason) in decision.events {
            crate::dlog!("[resident] {event} {id} {reason}");
        }
        let (resident_polish, resident_speech) = self.controller.effective_resident_specs();
        let resident_ids = resident_polish
            .into_iter()
            .chain(resident_speech)
            .map(|spec| spec.plugin_id)
            .collect::<HashSet<_>>();
        let active: Vec<_> = self
            .selected
            .iter()
            .filter(|(pack, _)| resident_ids.contains(&pack.manifest().id))
            .cloned()
            .collect();
        // 仍被偏好选中且未被显存压力驱逐（含按需 Deferred）的本地润色模型保留其正常 LINGER 生命周期，
        // 仅在切走、停用或 Yielded 驱逐时立即释放底层子进程。
        let keep_polish_id = self.selected.iter().find_map(|(pack, _)| {
            if !matches!(pack, Package::Text(_)) {
                return None;
            }
            let id = &pack.manifest().id;
            (!self.controller.is_yielded(id)).then(|| id.clone())
        });
        select(&active, has_extra_polish, keep_polish_id.as_deref());
        if STOP.load(Ordering::Acquire) {
            release();
            return;
        }
        // 自动预热随活动窗口和后台输入暂停，显式常驻的模型随用途保留。
        // 扩展润色包已独占单槽 TEXT 时跳过内置 Package::Text 预热，防止每轮抢槽重启。
        if !busy
            && let Some((pack, path)) = active.iter().find(|(pack, _)| {
                let id = &pack.manifest().id;
                !(has_extra_polish && matches!(pack, Package::Text(_)))
                    && (prewarm || pack.mode(p) == LocalModelMode::Pinned)
                    && !loaded_ids.contains(id)
                    && !self.failed.contains(id)
            })
        {
            let m = pack.manifest();
            let pinned = pack.mode(p) == LocalModelMode::Pinned;
            if !pinned && !snapshot.can_fit(footprint(*pack), 0, 0, false) {
                self.controller.mark_yielded(&m.id, now);
            } else {
                if let Ok(mut slot) = LOADING.lock() {
                    *slot = Some(m.id.clone());
                }
                on_status(self.statuses());
                let result = match pack {
                    Package::Text(_) => model_runtime().and_then(|rt| {
                        rt.block_on(LocalModel::open(path.clone(), &STOP)).map(drop)
                    }),
                    _ => recognition::warm(*pack, p),
                };
                if let Ok(mut slot) = LOADING.lock() {
                    *slot = None;
                }
                match result {
                    Ok(()) => {
                        if let Ok(mut reasons) = FAIL_REASONS.lock() {
                            reasons.remove(&m.id);
                        }
                    }
                    Err(error) => {
                        let redacted = super::redact_paths(&error);
                        if pinned {
                            self.failed.insert(m.id.clone());
                            if let Ok(mut reasons) = FAIL_REASONS.lock() {
                                reasons.insert(m.id.clone(), redacted.clone());
                            }
                        } else {
                            self.controller.mark_yielded(&m.id, Instant::now());
                        }
                        crate::dlog!("[resident] {} 预热失败：{}", m.id, redacted);
                    }
                }
            }
        }
        #[cfg(windows)]
        if !busy
            && !has_extra_polish
            && let Some((pack, path)) = active
                .iter()
                .find(|(pack, path)| matches!(pack, Package::Text(_)) && loaded(*pack, path))
                .cloned()
        {
            let m = pack.manifest();
            self.maybe_recover_demoted_polish(&m.id, &m.data.engine, &path, &snapshot, busy);
        }
        let builtin_ready: Vec<String> = active
            .iter()
            .filter(|(pack, path)| loaded(*pack, path))
            .map(|(pack, _)| pack.manifest().id.clone())
            .collect();
        if let Ok(mut ready) = READY.lock() {
            ready.retain(|id| !Package::ALL.iter().any(|p| p.manifest().id == *id));
            for id in builtin_ready {
                if !ready.contains(&id) {
                    ready.push(id);
                }
            }
        }
        let snap = self.statuses();
        if let Ok(mut guard) = LAST_STATUSES.lock() {
            *guard = snap;
        }
    }
}

fn active_extra_packs(p: &Preferences) -> Vec<crate::packs::ExtraPack> {
    if p.needs_setup || p.execution == crate::application::ExecutionMode::Cloud {
        return Vec::new();
    }
    let installed = crate::packs::installed_extra_packs();
    let find_enabled = |id: &str, kind: crate::packs::ExtraPackKind| {
        installed
            .iter()
            .find(|pack| {
                pack.manifest.id == id
                    && pack.kind() == kind
                    && pack.mode(p) != LocalModelMode::Off
            })
            .cloned()
    };
    let mut asr_ids = HashSet::<String>::new();
    let mut out = Vec::<crate::packs::ExtraPack>::new();
    for usage in [
        Recognition::Dictation,
        Recognition::Captions,
        Recognition::File,
    ] {
        if matches!(p.online_asr(usage), Ok(None))
            && let Some(id) = p.selection.extra_local_asr.get(&usage)
            && !id.trim().is_empty()
            && asr_ids.insert(id.clone())
            && let Some(pack) = find_enabled(id, crate::packs::ExtraPackKind::Asr)
        {
            out.push(pack);
        }
    }
    // TEXT 仅有一个单槽位进程：最多驻留一个扩展润色模型（听写润色优先，其次其他非云端助手任务），避免多包每轮互相覆盖重启。
    let mut chosen_polish: Option<crate::packs::ExtraPack> = None;
    if p.polish
        && p.dictation_route().is_none()
        && let Some(id) = p
            .selection
            .extra_local_polish_for(crate::services::DICTATION_POLISH)
    {
        chosen_polish = find_enabled(id, crate::packs::ExtraPackKind::Polish);
    }
    if chosen_polish.is_none() {
        for (task_key, id) in &p.selection.extra_local_polish {
            if task_key == crate::services::DICTATION_POLISH {
                continue;
            }
            if !id.trim().is_empty()
                && !p.selection.routes.contains_key(task_key)
                && let Some(pack) = find_enabled(id.trim(), crate::packs::ExtraPackKind::Polish)
            {
                chosen_polish = Some(pack);
                break;
            }
        }
    }
    if let Some(polish) = chosen_polish {
        out.push(polish);
    }
    out
}

impl Plan {
    fn tick_extra(
        &mut self,
        p: &Preferences,
        busy: bool,
        extras: &[crate::packs::ExtraPack],
        on_extra_status: &impl Fn(Vec<(String, Status)>),
    ) {
        if STOP.load(Ordering::Acquire) {
            release();
            return;
        }
        let now = Instant::now();
        let extra_releases = std::mem::take(&mut self.extra_releases);
        for id in &extra_releases {
            recognition::release_extra(id);
            if let Some(extra) = extras
                .iter()
                .find(|e| e.manifest.id == *id && e.kind() == crate::packs::ExtraPackKind::Polish)
                && let Ok(file) = extra.model_file()
                && TEXT.loaded(&file).is_some()
            {
                TEXT.select(None);
            }
            if extras
                .iter()
                .any(|e| e.manifest.id == *id && e.mode(p) == LocalModelMode::OnDemand)
            {
                self.extra_controller.mark_yielded(id, now);
            }
        }
        if extras.is_empty() {
            recognition::select_extra(&[]);
            if self.had_extra_polish
                && !self
                    .selected
                    .iter()
                    .any(|(pack, _)| matches!(pack, Package::Text(_)))
            {
                TEXT.select(None);
                release_unwanted_polish(None);
            }
            self.extra_controller = ResidencyController::default();
            self.extra_selected.clear();
            self.extra_modes.clear();
            self.extra_failed.clear();
            self.had_extra_polish = false;
            if let Ok(mut ready) = READY.lock() {
                ready.retain(|id| Package::ALL.iter().any(|pack| pack.manifest().id == *id));
            }
            if let Ok(mut guard) = EXTRA_STATUSES.lock() {
                guard.clear();
            }
            on_extra_status(Vec::new());
            return;
        }
        let snap = snapshot();
        let selected: Vec<(String, PathBuf)> = extras
            .iter()
            .map(|e| (e.manifest.id.clone(), e.dir.clone()))
            .collect();
        let selected_modes: Vec<LocalModelMode> = extras.iter().map(|e| e.mode(p)).collect();
        let extra_loaded = |extra: &crate::packs::ExtraPack| -> bool {
            match extra.kind() {
                crate::packs::ExtraPackKind::Asr => {
                    recognition::loaded_extra(&extra.manifest.id, &extra.dir)
                }
                crate::packs::ExtraPackKind::Polish => {
                    extra.model_file().ok().is_some_and(|f| {
                        TEXT.loaded(&f).is_some_and(|cell| {
                            cell.try_lock().map_or(true, |mut lease| {
                                lease
                                    .as_mut()
                                    .is_some_and(|proc| matches!(proc.process.try_wait(), Ok(None)))
                            })
                        })
                    }) || sayit_sdk_host::local_llm::has_loaded_plugin(&extra.manifest.id)
                }
                _ => false,
            }
        };
        let mut loaded_ids: HashSet<String> = extras
            .iter()
            .filter(|e| extra_loaded(e))
            .map(|e| e.manifest.id.clone())
            .collect();
        if selected != self.extra_selected || selected_modes != self.extra_modes {
            self.extra_failed.retain(|id| {
                selected.iter().zip(&selected_modes).any(|(pair, mode)| {
                    pair.0 == *id
                        && self
                            .extra_selected
                            .iter()
                            .zip(&self.extra_modes)
                            .any(|(prev, m)| prev == pair && m == mode)
                })
            });
            let (pinned, auto): (Vec<_>, Vec<_>) = extras
                .iter()
                .map(|e| {
                    (
                        LocalModelSpec {
                            plugin_id: e.manifest.id.clone(),
                            engine: e.manifest.data.engine.clone(),
                        },
                        e.mode(p) == LocalModelMode::Pinned,
                    )
                })
                .partition(|(_, is_pinned)| *is_pinned);
            self.extra_controller.set_targets(
                pinned.into_iter().map(|(s, _)| s).collect(),
                auto.into_iter().map(|(s, _)| s).collect(),
                &snap,
                &loaded_ids,
                now,
                !busy,
            );
            self.extra_selected = selected;
            self.extra_modes = selected_modes;
        }
        let decision = self.extra_controller.evaluate(&snap, &loaded_ids, now, !busy);
        if decision.fast_recheck {
            FAST_RECHECK.store(true, Ordering::Release);
        }
        for (event, id, reason) in decision.events {
            crate::dlog!("[resident] extra {event} {id} {reason}");
        }
        let (resident_polish, resident_speech) = self.extra_controller.effective_resident_specs();
        let resident_ids: HashSet<String> = resident_polish
            .into_iter()
            .chain(resident_speech)
            .map(|spec| spec.plugin_id)
            .collect();
        let active_asr: Vec<(String, PathBuf)> = extras
            .iter()
            .filter(|e| {
                e.kind() == crate::packs::ExtraPackKind::Asr
                    && resident_ids.contains(&e.manifest.id)
            })
            .map(|e| (e.manifest.id.clone(), e.dir.clone()))
            .collect();
        recognition::select_extra(&active_asr);
        let has_extra_polish = extras
            .iter()
            .any(|e| e.kind() == crate::packs::ExtraPackKind::Polish);
        let active_polish = extras.iter().find(|e| {
            e.kind() == crate::packs::ExtraPackKind::Polish
                && resident_ids.contains(&e.manifest.id)
        });
        let keep_extra_polish_id = extras.iter().find_map(|e| {
            (e.kind() == crate::packs::ExtraPackKind::Polish
                && !self.extra_controller.is_yielded(&e.manifest.id))
            .then_some(e.manifest.id.as_str())
        });
        let active_polish_file = active_polish.and_then(|e| e.model_file().ok());
        let builtin_has_text = self
            .selected
            .iter()
            .any(|(pack, _)| matches!(pack, Package::Text(_)));
        // 扩展润色切换、延后或被显存压力驱逐时同步收敛单槽 TEXT；
        // 若已切回内置润色包，则 TEXT 所有权已交回 `Plan::tick()`，禁止在此覆盖误杀刚加载好的内置润色进程。
        if has_extra_polish || (self.had_extra_polish && !builtin_has_text) {
            TEXT.select(active_polish_file.as_deref());
            release_unwanted_polish(keep_extra_polish_id);
        }
        self.had_extra_polish = has_extra_polish;
        for extra in extras {
            let id = &extra.manifest.id;
            if !resident_ids.contains(id) && loaded_ids.remove(id)
                && extra.kind() == crate::packs::ExtraPackKind::Asr
            {
                recognition::release_extra(id);
            }
        }
        let publish_statuses = |plan: &Self, loaded: &HashSet<String>, loading_id: Option<&str>| {
            let mut statuses: HashMap<String, Status> = HashMap::new();
            for extra in extras {
                let id = &extra.manifest.id;
                let status = if loading_id == Some(id.as_str()) {
                    Status::Loading
                } else if plan.extra_failed.contains(id) {
                    Status::Failed
                } else if loaded.contains(id) {
                    Status::Ready
                } else if plan.extra_controller.is_yielded(id) {
                    Status::Yielded
                } else {
                    Status::Waiting
                };
                statuses.insert(id.clone(), status);
            }
            if let Ok(mut guard) = EXTRA_STATUSES.lock() {
                *guard = statuses.clone();
            }
            let mut vec: Vec<(String, Status)> = statuses.into_iter().collect();
            vec.sort_by(|a, b| a.0.cmp(&b.0));
            on_extra_status(vec);
        };
        if STOP.load(Ordering::Acquire) {
            release();
            return;
        }
        if !busy
            && let Some(extra) = extras.iter().find(|e| {
                let id = &e.manifest.id;
                resident_ids.contains(id)
                    && !loaded_ids.contains(id)
                    && !self.extra_failed.contains(id)
            })
        {
            let id = &extra.manifest.id;
            let pinned = extra.mode(p) == LocalModelMode::Pinned;
            let fp = model_footprint(id, &extra.manifest.data.engine);
            if !pinned && !snap.can_fit(fp, 0, 0, false) {
                self.extra_controller.mark_yielded(id, now);
            } else {
                if let Ok(mut slot) = LOADING.lock() {
                    *slot = Some(id.clone());
                }
                publish_statuses(self, &loaded_ids, Some(id));
                let res = match extra.kind() {
                    crate::packs::ExtraPackKind::Asr => recognition::warm_extra(extra, p),
                    crate::packs::ExtraPackKind::Polish => extra.model_file().and_then(|file| {
                        TEXT.select(Some(file.as_path()));
                        model_runtime()
                            .and_then(|rt| rt.block_on(LocalModel::open(file, &STOP)).map(drop))
                    }),
                    _ => Ok(()),
                };
                if let Ok(mut slot) = LOADING.lock() {
                    *slot = None;
                }
                if STOP.load(Ordering::Acquire) {
                    release();
                    return;
                }
                match res {
                    Ok(()) => {
                        if extra.kind() != crate::packs::ExtraPackKind::Polish
                            || sayit_sdk_host::local_llm::has_loaded_plugin(id)
                        {
                            loaded_ids.insert(id.clone());
                        }
                        if let Ok(mut reasons) = FAIL_REASONS.lock() {
                            reasons.remove(id);
                        }
                    }
                    Err(err) => {
                        let redacted = super::redact_paths(&err);
                        if pinned {
                            self.extra_failed.insert(id.clone());
                            if let Ok(mut reasons) = FAIL_REASONS.lock() {
                                reasons.insert(id.clone(), redacted.clone());
                            }
                        } else {
                            self.extra_controller.mark_yielded(id, Instant::now());
                        }
                        crate::dlog!("[resident] extra {} 预热失败：{}", id, redacted);
                    }
                }
            }
        }
        #[cfg(windows)]
        if !busy
            && let Some(extra) = extras.iter().find(|e| {
                e.kind() == crate::packs::ExtraPackKind::Polish
                    && resident_ids.contains(&e.manifest.id)
                    && loaded_ids.contains(&e.manifest.id)
            })
            && let Ok(file) = extra.model_file()
        {
            let still_loaded = self.maybe_recover_demoted_polish(
                &extra.manifest.id,
                &extra.manifest.data.engine,
                &file,
                &snap,
                busy,
            );
            if !still_loaded {
                loaded_ids.remove(&extra.manifest.id);
            }
        }
        if let Ok(mut ready) = READY.lock() {
            ready.retain(|id| {
                Package::ALL.iter().any(|pack| pack.manifest().id == *id)
                    || loaded_ids.contains(id)
            });
            for id in &loaded_ids {
                if !ready.iter().any(|r| r == id) {
                    ready.push(id.clone());
                }
            }
        }
        publish_statuses(self, &loaded_ids, None);
    }
}

#[cfg(windows)]
fn start_windows_dxgi_watcher() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter3, IDXGIFactory1,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::core::Interface;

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
            if best.as_ref().is_none_or(|(prev, _)| dedicated > *prev)
                && let Ok(adapter3) = adapter.cast::<IDXGIAdapter3>()
            {
                best = Some((dedicated, adapter3));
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

    let _ = std::thread::Builder::new()
        .name("residency-dxgi".into())
        .spawn(|| {
            let (mut subscription, mut last_gpu) = subscribe_dxgi();
            let mut last_notify: Option<Instant> = None;
            while !STOP.load(Ordering::Acquire) {
                let waited_budget = if let Some(sub) = &subscription {
                    unsafe { WaitForSingleObject(sub.event, 1000) == WAIT_OBJECT_0 }
                } else {
                    std::thread::sleep(Duration::from_secs(1));
                    false
                };
                if STOP.load(Ordering::Acquire) {
                    break;
                }
                let needs_rebind = subscription
                    .as_ref()
                    .is_none_or(|sub| !unsafe { sub.factory.IsCurrent().as_bool() });
                if needs_rebind {
                    subscription = None;
                    let (next_sub, next_gpu) = subscribe_dxgi();
                    subscription = next_sub;
                    match transcribe::classify_gpu_change(last_gpu, next_gpu) {
                        transcribe::GpuChange::DriverReset => {
                            // 显卡驱动更新/WDDM 重置：先熔断旧进程内 Vulkan，再安全驱逐旧 GPU 语音模型，
                            // 并回收独立子进程 llm-engine 以便新驱动到位后重新启用 GPU 润色。
                            transcribe::notify_gpu_driver_reset();
                            recognition::release_gpu_gguf();
                            TEXT.select(None);
                            release_unwanted_polish(None);
                            crate::dlog!(
                                "[resident] 检测到显卡驱动重置，已熔断旧 Vulkan 上下文并回收常驻 GPU 模型"
                            );
                            FAST_RECHECK.store(true, Ordering::Release);
                            WAKE.notify_one();
                        }
                        transcribe::GpuChange::Appeared => {
                            // 驱动重装完成后独显重新上线：回收中途降级到 CPU 的 llm-engine 以便恢复 GPU。
                            TEXT.select(None);
                            release_unwanted_polish(None);
                            FAST_RECHECK.store(true, Ordering::Release);
                            WAKE.notify_one();
                        }
                        transcribe::GpuChange::Unchanged => {}
                    }
                    last_gpu = next_gpu;
                }
                if waited_budget {
                    if let Some(prev) = last_notify {
                        let elapsed = prev.elapsed();
                        if elapsed < Duration::from_secs(1) {
                            std::thread::sleep(Duration::from_secs(1) - elapsed);
                        }
                    }
                    last_notify = Some(Instant::now());
                    FAST_RECHECK.store(true, Ordering::Release);
                    WAKE.notify_one();
                }
            }
        });
}

pub(crate) fn watch(s: Studio) {
    #[cfg(windows)]
    start_windows_dxgi_watcher();
    let residency_key = computed(move || {
        s.prefs.with(|p| {
            (
                p.needs_setup,
                p.execution,
                p.polish,
                p.style.translate,
                p.disable_punctuation,
                p.selection.clone(),
                p.local_model_modes.clone(),
                p.profiles.clone(),
                p.services.clone(),
            )
        })
    });
    let initialized = std::cell::Cell::new(false);
    effect(move || {
        let _ = residency_key.get();
        if initialized.replace(true) {
            wake();
        }
    });
    spawn(async move {
        let mut plan = Plan::default();
        loop {
            let interval = if FAST_RECHECK.swap(false, Ordering::AcqRel) {
                Duration::from_millis(1_500)
            } else {
                Duration::from_secs(5)
            };
            tokio::select! {
                _ = timer(interval) => {},
                _ = WAKE.notified() => {},
            }
            if STOP.load(Ordering::Acquire) {
                break;
            }
            if transcribe::take_gpu_reset_notice() {
                let _ = s.message.try_set(
                    "检测到显卡驱动已更新，本地语音模型已临时切换至 CPU；重启「说吧！」后可恢复 GPU 加速"
                        .into(),
                );
            }
            let pending_release = !plan.releases.is_empty()
                || !plan.extra_releases.is_empty()
                || !RELEASE.lock().expect("释放队列锁").is_empty()
                || !EXTRA_RELEASE.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
                || !RELEASE_ACKS.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
            let busy = s.busy.try_get().flatten().is_some()
                || s.file_busy.try_get().flatten().is_some()
                || s.downloads.try_any_active()
                || s.plugins.busy.try_get() == Some(true)
                || sayit_sdk_host::local_llm::is_busy();
            if busy && !pending_release {
                if POLISH_RECONCILE.load(Ordering::Acquire) {
                    FAST_RECHECK.store(true, Ordering::Release);
                }
                continue;
            }
            let Some(installed) = s.installed.try_get() else {
                break;
            };
            // 先排空本次待释放队列与 ACK，再读取偏好和挂起表计算目标集合，消除 stale-ACK 竞态。
            let ack_batch = std::mem::take(
                &mut *RELEASE_ACKS.lock().unwrap_or_else(|e| e.into_inner()),
            );
            let builtin_releases = std::mem::take(&mut *RELEASE.lock().expect("释放队列锁"));
            let extra_releases = std::mem::take(
                &mut *EXTRA_RELEASE.lock().unwrap_or_else(|e| e.into_inner()),
            );
            // 主窗口隐藏到托盘不驱逐 auto 驻留模型（对齐主分支 model_residency.rs）。
            let auto = true;
            let (prefs, extras) = s.prefs.with_untracked(|p| {
                let mut extras = active_extra_packs(p);
                extras.retain(|e| !is_pack_suspended(&e.manifest.id));
                (p.clone(), extras)
            });
            let has_extra_polish = extras
                .iter()
                .any(|e| e.kind() == crate::packs::ExtraPackKind::Polish);
            let mut wanted = targets_with_extra(&prefs, installed, auto, has_extra_polish);
            wanted.retain(|w| !is_pack_suspended(&w.manifest().id));
            let has_extra = !extras.is_empty()
                || !extra_releases.is_empty()
                || !plan.extra_releases.is_empty()
                || !plan.extra_selected.is_empty()
                || !extra_status_snapshot().is_empty();
            plan.releases.extend(builtin_releases);
            plan.extra_releases.extend(extra_releases);
            if wanted.is_empty() && plan.selected.is_empty() && !has_extra {
                plan.releases.clear();
                plan.extra_releases.clear();
                if busy {
                    if POLISH_RECONCILE.load(Ordering::Acquire) {
                        FAST_RECHECK.store(true, Ordering::Release);
                    }
                } else if POLISH_RECONCILE.swap(false, Ordering::AcqRel) {
                    let _ = nsh_core::element::blocking(|| release_unwanted_polish(None)).await;
                }
                for tx in ack_batch {
                    let _ = tx.try_send(());
                }
                continue;
            }
            let prewarm = true;
            let (status_tx, mut status_rx) =
                tokio::sync::mpsc::unbounded_channel::<Vec<(Package, Status)>>();
            let (extra_tx, mut extra_rx) =
                tokio::sync::mpsc::unbounded_channel::<Vec<(String, Status)>>();
            let work = nsh_core::element::blocking(move || {
                if let Ok(_guard) = crate::settings_ext::try_enter_data_write() {
                    if !busy {
                        POLISH_RECONCILE.store(false, Ordering::Release);
                    }
                    plan.tick(&prefs, wanted, prewarm, busy, has_extra_polish, &|statuses| {
                        let _ = status_tx.send(statuses);
                    });
                    if !STOP.load(Ordering::Acquire) {
                        plan.tick_extra(&prefs, busy, &extras, &|statuses| {
                            let _ = extra_tx.send(statuses);
                        });
                    }
                } else if POLISH_RECONCILE.load(Ordering::Acquire) {
                    FAST_RECHECK.store(true, Ordering::Release);
                }
                if busy && POLISH_RECONCILE.load(Ordering::Acquire) {
                    FAST_RECHECK.store(true, Ordering::Release);
                }
                plan
            });
            tokio::pin!(work);
            let result = loop {
                tokio::select! {
                    Some(statuses) = status_rx.recv() => {
                        let _ = s.residency.try_set(statuses);
                    }
                    Some(extra_statuses) = extra_rx.recv() => {
                        let _ = s.extra_residency.try_set(extra_statuses);
                    }
                    done = &mut work => break done,
                }
            };
            for tx in ack_batch {
                let _ = tx.try_send(());
            }
            match result {
                Ok(next) => {
                    plan = next;
                    let mut extra_vec: Vec<(String, Status)> =
                        extra_status_snapshot().into_iter().collect();
                    extra_vec.sort_by(|a, b| a.0.cmp(&b.0));
                    if plan.statuses().iter().any(|(_, st)| *st == Status::Yielded)
                        || extra_vec.iter().any(|(_, st)| *st == Status::Yielded)
                    {
                        FAST_RECHECK.store(true, Ordering::Release);
                    }
                    if s.residency.try_get().is_none() {
                        break;
                    }
                    s.residency.set(plan.statuses());
                    let _ = s.extra_residency.try_set(extra_vec);
                }
                Err(e) => {
                    crate::dlog!("[resident] 调度退出：{e}");
                    break;
                }
            }
        }
    });
}

pub(crate) fn release() {
    select(&[], false, None);
    sayit_sdk_host::local_llm::release(None);
    #[cfg(windows)]
    super::clear_local_llm_vram_demoted_flag();
    recognition::select_extra(&[]);
    READY.lock().expect("驻留诊断锁").clear();
    if let Ok(mut guard) = EXTRA_STATUSES.lock() {
        guard.clear();
    }
}
/// 仅针对扩展模型包变更模式或释放驻留，绝不误卸载其他已常驻的内置模型；立即释放时同步等待释放完成。
pub(crate) fn mode_changed_extra(plugin_id: &str, mode: LocalModelMode, release_now: bool) {
    if let Some(pack) = crate::packs::Pack::ALL
        .into_iter()
        .find(|p| p.manifest().id == plugin_id)
    {
        mode_changed(pack, mode, release_now);
        return;
    }
    if mode == LocalModelMode::Off && !release_now {
        return;
    }
    if release_now {
        recognition::release_extra(plugin_id);
        clear_text_slot_for_plugin(plugin_id);
        let released_now = sayit_sdk_host::local_llm::request_release_when_idle(plugin_id);
        if !released_now {
            POLISH_RECONCILE.store(true, Ordering::Release);
            FAST_RECHECK.store(true, Ordering::Release);
        }
        if released_now {
            if let Ok(mut ready) = READY.lock() {
                ready.retain(|entry| entry != plugin_id);
            }
            if let Ok(mut guard) = EXTRA_STATUSES.lock() {
                guard.remove(plugin_id);
            }
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if let Ok(mut queue) = EXTRA_RELEASE.lock() {
            queue.push(plugin_id.to_owned());
        }
        if let Ok(mut acks) = RELEASE_ACKS.lock() {
            acks.push(tx);
        }
        WAKE.notify_one();
        let _ = rx.recv_timeout(Duration::from_secs(2));
        return;
    }
    WAKE.notify_one();
}
pub(crate) fn shutdown() {
    STOP.store(true, Ordering::Release);
    release();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_slot_shares_loads_without_reusing_obsolete_or_failed_weights() {
        let slot = Slot::new();
        let first = Path::new("first");
        let next = Path::new("next");
        slot.select(Some(first));
        let a = slot.get(first, || Ok(Arc::new(1))).unwrap();
        let b = slot.get(first, || panic!("重复加载")).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        slot.select(Some(next));
        assert!(slot.loaded(first).is_none());
        assert!(slot.get(next, || Err("加载失败".into())).is_err());
        slot.select(Some(next));
        let c = slot
            .get(next, || {
                slot.select(None);
                Ok(Arc::new(3))
            })
            .unwrap();
        assert_eq!(*c, 3);
        assert!(slot.loaded(next).is_none());
        assert_eq!(*a, 1);
    }

    #[test]
    fn recommendation_uses_the_combined_budget_and_limits_the_effect_of_pressure() {
        let mut r = ResourceSnapshot::default();
        assert_eq!(Recommendation::for_device(&r).picks, [None, None]);
        r.memory_mb = 16384;
        let cpu = Recommendation::for_device(&r);
        assert_eq!(
            cpu.picks,
            [Some(Package::Speech(SpeechModel::FunAsr)), None]
        );
        assert_eq!(cpu.footprint_mb, 550);
        r.gpu_memory_mb = 512;
        assert!(Recommendation::for_device(&r).unified);
        r.gpu_memory_mb = 8192;
        let full = Recommendation::for_device(&r);
        assert_eq!(
            full.picks,
            [
                Some(Package::Speech(SpeechModel::Qwen17)),
                Some(Package::Text(Polish::Balanced))
            ]
        );
        assert_eq!(full.footprint_mb, 5300);
        r.gpu_available_mb = Some(300);
        let tight = Recommendation::for_device(&r);
        assert!(tight.eased);
        assert_eq!(tight.picks[1], Some(Package::Text(Polish::Light)));
    }

    #[test]
    fn residency_follows_local_routes_and_punctuation() {
        let mut p = Preferences::default();
        p.needs_setup = false;
        p.execution = crate::application::ExecutionMode::Local;
        p.select_local_asr(Recognition::Dictation, SpeechModel::Paraformer);
        p.polish = true;
        p.disable_punctuation = false;
        let available = Models {
            speech: [true; SpeechModel::ALL.len()],
            punctuation: true,
            polish: [Model::Current; 3],
            text_engine: true,
        };
        assert_eq!(
            targets(&p, available, true),
            vec![
                Package::Speech(SpeechModel::Paraformer),
                Package::Punctuation,
                Package::Text(p.selection.local_polish)
            ]
        );
        let captions = Package::Speech(SpeechModel::Qwen17);
        let unused = Package::Speech(SpeechModel::Cohere);
        p.select_local_asr(Recognition::Captions, SpeechModel::Qwen17);
        for pack in [captions, unused] {
            p.local_model_modes
                .insert(pack.manifest().id.clone(), LocalModelMode::Pinned);
        }
        assert_eq!(targets(&p, available, false), vec![captions]);
        let enabled = targets(&p, available, true);
        assert!(enabled.contains(&captions) && !enabled.contains(&unused));
        p.local_model_modes
            .insert(captions.manifest().id.clone(), LocalModelMode::Off);
        assert!(!available.enabled(&p).has(SpeechModel::Qwen17));
        assert!(available.has(SpeechModel::Qwen17));
        assert!(captions.ensure_enabled(&p).is_err());
        assert!(!targets(&p, available, true).contains(&captions));
        p.execution = crate::application::ExecutionMode::Cloud;
        assert!(targets(&p, available, true).is_empty());
    }

    #[test]
    fn extra_controller_honors_immediate_release_cooldown_and_memory_pressure() {
        let mut ctrl = ResidencyController::default();
        let spec = LocalModelSpec {
            plugin_id: "extra-asr-demo".into(),
            engine: "sherpa-onnx".into(),
        };
        let t0 = Instant::now();
        let plenty = ResourceSnapshot {
            memory_mb: 32_768,
            memory_available_mb: Some(24_000),
            ..Default::default()
        };
        let mut loaded = HashSet::new();
        ctrl.set_targets(vec![], vec![spec.clone()], &plenty, &loaded, t0, true);
        let (_, speech) = ctrl.effective_resident_specs();
        assert_eq!(speech.len(), 1);

        // 模拟「立即释放」写入 mark_yielded 后，冷却期内不得立刻重新预热。
        ctrl.mark_yielded(&spec.plugin_id, t0);
        assert!(ctrl.is_yielded(&spec.plugin_id));
        let _ = ctrl.evaluate(&plenty, &loaded, t0 + Duration::from_secs(5), true);
        assert!(ctrl.effective_resident_specs().1.is_empty());

        // 模拟模型已加载后遭遇持续内存压力：过加载保护期并确认持续压力后驱逐出有效驻留集合。
        loaded.insert(spec.plugin_id.clone());
        let mut ctrl2 = ResidencyController::default();
        ctrl2.set_targets(vec![], vec![spec.clone()], &plenty, &loaded, t0, true);
        let tight = ResourceSnapshot {
            memory_mb: 16_384,
            memory_available_mb: Some(800),
            ..Default::default()
        };
        let d1 = ctrl2.evaluate(&tight, &loaded, t0 + Duration::from_secs(10), true);
        assert!(d1.fast_recheck);
        let _d2 = ctrl2.evaluate(&tight, &loaded, t0 + Duration::from_secs(13), true);
        assert!(ctrl2.effective_resident_specs().1.is_empty());
    }

    #[test]
    fn targets_exclude_recording_slot_and_gate_non_dictation_local_polish() {
        let mut p = Preferences::default();
        p.needs_setup = false;
        p.execution = crate::application::ExecutionMode::Local;
        p.polish = false;
        p.style.translate = false;
        p.select_local_asr(Recognition::Dictation, SpeechModel::Paraformer);
        p.select_local_asr(Recognition::Captions, SpeechModel::Paraformer);
        p.select_local_asr(Recognition::File, SpeechModel::Paraformer);
        p.select_local_asr(Recognition::Recording, SpeechModel::Cohere);
        p.selection
            .assistant_models
            .insert(Task::Translate.usage().into(), Polish::Light);
        let available = Models {
            speech: [true; SpeechModel::ALL.len()],
            punctuation: true,
            polish: [Model::Current; 3],
            text_engine: true,
        };

        // (1) 本地模式关掉听写润色与字幕翻译、且未设 Pinned 时，不强制常驻内置 Package::Text。
        let list = targets(&p, available, true);
        assert!(!list.contains(&Package::Speech(SpeechModel::Cohere)));
        assert!(!list.iter().any(|pack| matches!(pack, Package::Text(_))));

        // (2a) 开启本地实时双语字幕翻译时纳入字幕翻译对应的内置 Package::Text。
        p.style.translate = true;
        let with_sub_translate = targets(&p, available, true);
        assert!(with_sub_translate.contains(&Package::Text(p.subtitle_model())));

        // (2b) 关闭字幕翻译但显式把非听写内置模型设为 Pinned 时，仍纳入该 Package::Text。
        p.style.translate = false;
        let pinned_text = Package::Text(Polish::Light);
        p.local_model_modes
            .insert(pinned_text.manifest().id.clone(), LocalModelMode::Pinned);
        assert!(targets(&p, available, true).contains(&pinned_text));
        assert!(targets(&p, available, false).contains(&pinned_text));

        // (3) 存在扩展润色包（独占单槽 TEXT）时，即使开启润色/字幕翻译/Pinned 也不把内置 Package::Text 塞进 targets。
        p.polish = true;
        p.style.translate = true;
        let with_extra = targets_with_extra(&p, available, true, true);
        assert!(with_extra.contains(&Package::Speech(SpeechModel::Paraformer)));
        assert!(!with_extra.iter().any(|pack| matches!(pack, Package::Text(_))));
    }

    #[test]
    fn is_model_yielded_tracks_extra_status_entries() {
        let id = format!("test-yielded-{}", uuid::Uuid::new_v4().simple());
        assert!(!is_model_yielded(&id));
        EXTRA_STATUSES
            .lock()
            .unwrap()
            .insert(id.clone(), Status::Yielded);
        assert!(is_model_yielded(&id));
        EXTRA_STATUSES.lock().unwrap().remove(&id);
        assert!(!is_model_yielded(&id));
    }
}
