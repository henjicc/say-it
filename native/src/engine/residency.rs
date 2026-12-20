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
        ResourceSnapshot {
            memory_available_mb: available,
            gpu_available_mb: available,
            gpu_memory_mb: available.unwrap_or_default(),
            unified_memory: true,
            pressure_level,
            ..Default::default()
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

pub(crate) fn studio_opened() {
    STUDIO_OPEN.store(true, Ordering::Release);
    nsh_core::prelude::cleanup(|| STUDIO_OPEN.store(false, Ordering::Release));
}

pub(crate) fn ready_models() -> String {
    READY.lock().expect("驻留诊断锁").join(", ")
}

pub(crate) fn is_ready(pack: Package) -> bool {
    READY
        .lock()
        .expect("驻留诊断锁")
        .iter()
        .any(|id| *id == pack.manifest().id)
}

pub(crate) fn recommend() -> (Option<Package>, Option<Package>, String) {
    let resources = snapshot();
    let fit = |pack: Package| {
        resources.can_fit(
            model_footprint(&pack.manifest().id, &pack.manifest().data.engine),
            0,
            0,
            true,
        )
    };
    let speech = [
        Package::Speech(SpeechModel::Qwen17),
        Package::Speech(SpeechModel::Cohere),
        Package::Speech(SpeechModel::Qwen06),
        Package::Speech(SpeechModel::CohereNano),
        Package::Speech(SpeechModel::FunAsr),
        Package::Speech(SpeechModel::SenseVoice),
        Package::Speech(SpeechModel::Paraformer),
    ];
    let polish = [
        Package::Text(Polish::Large),
        Package::Text(Polish::Balanced),
        Package::Text(Polish::Light),
    ];
    let choose = |packs: &[Package]| {
        packs
            .iter()
            .copied()
            .find(|pack| fit(*pack))
            .or_else(|| packs.first().copied())
    };
    let hint = if resources.gpu_memory_mb > 0 {
        format!(
            "{} · 显存 {} · 内存 {}",
            if resources.gpu_memory_mb >= 6_000 {
                "高性能显卡"
            } else {
                "独立显卡"
            },
            crate::model_list::bytes(resources.gpu_memory_mb.saturating_mul(1024 * 1024)),
            crate::model_list::bytes(resources.memory_mb.saturating_mul(1024 * 1024)),
        )
    } else {
        format!(
            "处理器模式 · 内存 {}",
            crate::model_list::bytes(resources.memory_mb.saturating_mul(1024 * 1024))
        )
    };
    (choose(&speech), choose(&polish), hint)
}

fn targets(p: &Preferences, available: Models) -> Vec<Package> {
    let mut list = vec![];
    if p.needs_setup || p.execution == crate::application::ExecutionMode::Cloud {
        return list;
    }
    let model = p.speech_model(Recognition::Dictation);
    if matches!(p.online_asr(Recognition::Dictation), Ok(None))
        && available.has(model)
        && mode(p, Package::Speech(model)) != LocalModelMode::Off
    {
        list.push(Package::Speech(model));
        if !model.built_in_punctuation()
            && !p.disable_punctuation
            && available.punctuation
            && mode(p, Package::Punctuation) != LocalModelMode::Off
        {
            list.push(Package::Punctuation);
        }
    }
    let local = p.local_model(None);
    if p.polish
        && p.dictation_route().is_none()
        && available.local(local) == Model::Current
        && mode(p, Package::Text(local)) != LocalModelMode::Off
    {
        list.push(Package::Text(local));
    }
    for pack in Package::ALL {
        if mode(p, pack) == LocalModelMode::Pinned
            && !list.contains(&pack)
            && pack.status(available) == Model::Current
        {
            list.push(pack);
        }
    }
    list
}

fn mode(p: &Preferences, pack: Package) -> LocalModelMode {
    p.local_model_modes
        .get(pack.manifest().id.as_str())
        .copied()
        .unwrap_or_default()
}

#[derive(Default)]
struct Plan {
    controller: ResidencyController,
    selected: Vec<(Package, PathBuf)>,
    selected_modes: Vec<LocalModelMode>,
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

fn select(active: &[(Package, PathBuf)], p: &Preferences) {
    let speech = p.speech_model(Recognition::Dictation);
    let polish = p.local_model(None);
    let path = |kind: &dyn Fn(Package) -> bool| {
        active
            .iter()
            .find(|(pack, _)| kind(*pack))
            .map(|(_, p)| p.as_path())
    };
    recognition::select(
        path(&|p| matches!(p, Package::Speech(model) if model == speech)),
        path(&|p| p == Package::Punctuation),
    );
    TEXT.select(path(
        &|p| matches!(p, Package::Text(model) if model == polish),
    ));
}

impl Plan {
    fn tick(&mut self, p: &Preferences, wanted: Vec<Package>, prewarm: bool) {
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
            .map(|(pack, _)| mode(p, *pack))
            .collect::<Vec<_>>();
        if selected != self.selected || selected_modes != self.selected_modes {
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
                .partition(|(_, (pack, _))| mode(p, *pack) == LocalModelMode::Pinned);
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
        select(&active, p);
        if STOP.load(Ordering::Acquire) || !STUDIO_OPEN.load(Ordering::Acquire) {
            release();
            return;
        }
        // 失焦时继续压力回收和诊断，只暂停新模型的加载。每轮最多加载一个。
        if prewarm
            && let Some((pack, path)) = active
                .iter()
                .find(|(p, _)| !loaded_ids.contains(&p.manifest().id))
        {
            let m = pack.manifest();
            // 错峰加载期间预算可能已经变化；不得依靠上轮的准入结果新分配权重。
            if !snapshot.can_fit(model_footprint(&m.id, &m.data.engine), 0, 0, false) {
                self.controller.mark_yielded(&m.id, now);
                return;
            }
            let result = match pack {
                Package::Text(_) => model_runtime()
                    .and_then(|rt| rt.block_on(LocalModel::open(path.clone(), &STOP)).map(drop)),
                _ => recognition::warm(*pack, p),
            };
            if let Err(error) = result {
                self.controller
                    .mark_yielded(&pack.manifest().id, Instant::now());
                crate::dlog!(
                    "[resident] {} 预热失败：{}",
                    pack.manifest().id,
                    super::redact_paths(&error)
                );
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
            timer(Duration::from_secs(3)).await;
            if STOP.load(Ordering::Acquire) {
                break;
            }
            if s.busy.try_get().flatten().is_some()
                || s.downloads.progress.try_get().flatten().is_some()
            {
                continue;
            }
            let Some(available) = s.available.try_get() else {
                break;
            };
            let (prefs, wanted) = if STUDIO_OPEN.load(Ordering::Acquire) {
                s.prefs
                    .with_untracked(|p| (p.clone(), targets(p, available)))
            } else {
                (Preferences::default(), vec![])
            };
            if wanted.is_empty() && plan.selected.is_empty() {
                continue;
            }
            let prewarm = s.foreground.get_untracked() || untracked(|| s.background_input());
            let result = nsh_core::element::blocking(move || {
                if let Ok(_guard) = crate::settings_ext::try_enter_data_write() {
                    plan.tick(&prefs, wanted, prewarm);
                }
                plan
            })
            .await;
            match result {
                Ok(next) => {
                    plan = next;
                    s.residency_rev.update(|v| *v = v.wrapping_add(1));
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
    select(&[], &Preferences::default());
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
            targets(&p, available),
            vec![
                Package::Speech(SpeechModel::Paraformer),
                Package::Punctuation,
                Package::Text(p.selection.local_polish)
            ]
        );
        p.execution = crate::application::ExecutionMode::Cloud;
        assert!(targets(&p, available).is_empty());
    }
}
