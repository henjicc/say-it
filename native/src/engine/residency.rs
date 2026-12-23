//! 驻留计划只保留选中的模型权重。音频流、热词、取消信号和上下文由各次任务独立持有。
use super::*;
use crate::{application::LocalModelMode, state::Studio};
use nsh_core::prelude::{spawn, timer, untracked};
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
fn mac_capacity_mb() -> (u64, u64) {
    use std::ffi::{c_char, c_void};
    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut c_void;
    }
    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *const c_void;
        // Apple Silicon 上 recommendedMaxWorkingSetSize 返回 NSUInteger。
        fn objc_msgSend(device: *mut c_void, sel: *const c_void) -> usize;
        fn objc_release(object: *mut c_void);
    }
    let mut memory = 0u64;
    let mut len = std::mem::size_of_val(&memory);
    unsafe {
        if libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut memory as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            memory = 0;
        }
        let device = MTLCreateSystemDefaultDevice();
        let working_set = if device.is_null() {
            0
        } else {
            let bytes = objc_msgSend(
                device,
                sel_registerName(c"recommendedMaxWorkingSetSize".as_ptr()),
            );
            objc_release(device);
            bytes as u64
        };
        (memory / (1024 * 1024), working_set / (1024 * 1024))
    }
}

#[cfg(target_os = "macos")]
fn snapshot() -> ResourceSnapshot {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // Apple Silicon 采用统一内存。每次采样都回查压力，避免错过恢复事件。
    unsafe {
        let mut level: i32 = 0;
        let mut len = std::mem::size_of_val(&level);
        let status = libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&mut level as *mut i32).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        );
        let pressure_level = if status != 0 || level >= 4 {
            2
        } else if level >= 2 {
            1
        } else {
            0
        };
        let host = *HOST.get_or_init(|| libc::mach_host_self());
        let mut stat: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let page = libc::sysconf(libc::_SC_PAGESIZE);
        let ok = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&mut stat as *mut libc::vm_statistics64).cast(),
            &mut count,
        ) == 0;
        let available = (ok && page > 0).then(|| {
            let pages = stat.free_count as u64
                + stat.inactive_count as u64
                + stat.purgeable_count as u64
                + stat.speculative_count as u64;
            pages * page as u64 / (1024 * 1024)
        });
        static CAPACITY: OnceLock<(u64, u64)> = OnceLock::new();
        let (memory_mb, gpu_memory_mb) = *CAPACITY.get_or_init(mac_capacity_mb);
        ResourceSnapshot {
            memory_mb,
            memory_available_mb: available,
            gpu_available_mb: available
                .filter(|_| gpu_memory_mb > 0)
                .map(|v| v.min(gpu_memory_mb)),
            gpu_memory_mb,
            unified_memory: true,
            pressure_level,
        }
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
}

type ProcessCell = Arc<tokio::sync::Mutex<Option<ModelProcess>>>;
pub(super) static TEXT: Slot<ProcessCell> = Slot::new();
static STOP: LazyLock<crate::cancellation::CancellationFlag> =
    LazyLock::new(|| crate::cancellation::CancellationFlag::new(false));

static STUDIO_OPEN: AtomicBool = AtomicBool::new(false);
static READY: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static LOADING: Mutex<Option<String>> = Mutex::new(None);
static FAIL_REASONS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
static LIVE_RECOMMENDATION: LazyLock<Mutex<(Option<Instant>, Recommendation)>> =
    LazyLock::new(|| Mutex::new((None, Recommendation::default())));
static RELEASE: Mutex<Vec<Package>> = Mutex::new(Vec::new());
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(crate) fn failure_reason(pack: Package) -> Option<String> {
    FAIL_REASONS
        .lock()
        .ok()
        .and_then(|map| map.get(&pack.manifest().id).cloned())
}

pub(crate) fn mode_changed(pack: Package, next: LocalModelMode, release: bool) {
    // 仅停用由下一轮常规清理回收；立即释放即使有下载也应唤醒调度器。
    if next == LocalModelMode::Off && !release {
        return;
    }
    if release {
        RELEASE.lock().expect("释放队列锁").push(pack);
    }
    WAKE.notify_one();
}

/// 同步释放单个本地模型包的常驻句柄与进程，避免卸载或更新替换权重时在 Windows 上触发文件占用失败。
pub(crate) fn release_pack_blocking(pack: Package) {
    match pack {
        Package::Text(_) => TEXT.select(None),
        _ => recognition::release_one(pack),
    }
    let id = pack.manifest().id.as_str();
    if let Ok(mut ready) = READY.lock() {
        ready.retain(|entry| *entry != id);
    }
    if let Ok(mut queue) = RELEASE.lock() {
        queue.push(pack);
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

/// 返回用于脱敏诊断摘要与 JSON 的设备显存/统一内存容量（GB）及是否统一内存。
pub(crate) fn hardware_memory_gb() -> (Option<f64>, bool) {
    let snap = snapshot();
    let unified = cfg!(target_os = "macos");
    let mb = if unified {
        snap.memory_mb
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
                } else if ready.contains(&id.as_str()) {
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

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Recommendation {
    pub picks: [Option<Package>; 2],
    pub footprint_mb: u64,
    pub unified: bool,
    pub unified_memory: bool,
    pub eased: bool,
    gpu_mb: u64,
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

fn targets(p: &Preferences, installed: Models, auto: bool) -> Vec<Package> {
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
        let model = prefs.speech_model(usage);
        if matches!(prefs.online_asr(usage), Ok(None)) && available.has(model) {
            push(Package::Speech(model));
            if !model.built_in_punctuation() && !prefs.disable_punctuation && available.punctuation
            {
                push(Package::Punctuation);
            }
        }
        if usage == Recognition::Dictation && prefs.polish && prefs.dictation_route().is_none() {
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
        Recognition::Recording,
    ] {
        include(p, usage);
    }
    for profile in p.profiles.iter().filter(|profile| profile.enabled) {
        let mut routed = p.clone();
        routed.apply_dictation_profile(profile);
        include(&routed, Recognition::Dictation);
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
}

fn loaded(pack: Package, path: &Path) -> bool {
    match pack {
        Package::Text(_) => TEXT.loaded(path).is_some_and(|cell| {
            cell.try_lock().map_or(true, |mut lease| {
                lease
                    .as_mut()
                    .is_some_and(|p| matches!(p.process.try_wait(), Ok(None)))
            })
        }),
        _ => recognition::loaded(pack, path),
    }
}

fn select(active: &[(Package, PathBuf)]) {
    recognition::select(|kind| {
        active
            .iter()
            .find(|(pack, _)| *pack == kind)
            .map(|(_, path)| path.clone())
    });
    TEXT.select(
        active
            .iter()
            .find_map(|(pack, path)| matches!(pack, Package::Text(_)).then_some(path.as_path())),
    );
}

impl Plan {
    fn tick(
        &mut self,
        p: &Preferences,
        wanted: Vec<Package>,
        prewarm: bool,
        busy: bool,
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
            release();
            *self = Self::default();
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
        let decision = self.controller.evaluate(&snapshot, &loaded_ids, now, true);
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
        select(&active);
        if STOP.load(Ordering::Acquire) {
            release();
            return;
        }
        // 自动预热随活动窗口和后台输入暂停，显式常驻的模型随用途保留。
        if !busy
            && let Some((pack, path)) = active.iter().find(|(pack, _)| {
                let id = &pack.manifest().id;
                (prewarm || pack.mode(p) == LocalModelMode::Pinned)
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
        let ready = active
            .iter()
            .filter(|(pack, path)| loaded(*pack, path))
            .map(|(pack, _)| pack.manifest().id.as_str())
            .collect();
        *READY.lock().expect("驻留诊断锁") = ready;
    }
}

pub(crate) fn watch(s: Studio) {
    spawn(async move {
        let mut plan = Plan::default();
        loop {
            tokio::select! {
                _ = timer(Duration::from_secs(3)) => {},
                _ = WAKE.notified() => {},
            }
            if STOP.load(Ordering::Acquire) {
                break;
            }
            let busy = s.busy.try_get().flatten().is_some()
                || s.downloads.progress.try_get().flatten().is_some();
            if busy && plan.releases.is_empty() && RELEASE.lock().expect("释放队列锁").is_empty()
            {
                continue;
            }
            let Some(installed) = s.installed.try_get() else {
                break;
            };
            let background = untracked(|| s.background_input());
            let auto = STUDIO_OPEN.load(Ordering::Acquire) || background;
            let (prefs, wanted) = s
                .prefs
                .with_untracked(|p| (p.clone(), targets(p, installed, auto)));
            if wanted.is_empty() && plan.selected.is_empty() {
                RELEASE.lock().expect("释放队列锁").clear();
                continue;
            }
            let prewarm = s.foreground.get_untracked() || background;
            plan.releases
                .append(&mut RELEASE.lock().expect("释放队列锁"));
            let (status_tx, mut status_rx) =
                tokio::sync::mpsc::unbounded_channel::<Vec<(Package, Status)>>();
            let work = nsh_core::element::blocking(move || {
                if let Ok(_guard) = crate::settings_ext::try_enter_data_write() {
                    plan.tick(&prefs, wanted, prewarm, busy, &|statuses| {
                        let _ = status_tx.send(statuses);
                    });
                }
                plan
            });
            tokio::pin!(work);
            let result = loop {
                tokio::select! {
                    Some(statuses) = status_rx.recv() => {
                        let _ = s.residency.try_set(statuses);
                    }
                    done = &mut work => break done,
                }
            };
            match result {
                Ok(next) => {
                    plan = next;
                    if s.residency.try_get().is_none() {
                        break;
                    }
                    s.residency.set(plan.statuses());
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
    select(&[]);
    READY.lock().expect("驻留诊断锁").clear();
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
}
