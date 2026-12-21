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
/// 显存/内存吃紧让出后的最短冷却时长，防止与重负载程序反复拉锯抖动。
const YIELD_COOLDOWN: Duration = Duration::from_secs(60);
/// 常规吃紧判定必须真实持续达到此时长才触发让出，防高频 DXGI 事件打穿。
const PRESSURE_CONFIRM_DURATION: Duration = Duration::from_secs(2);
/// 冷却结束后恢复装回必须真实持续充裕达到此时长（滞回）。
const RECOVERY_CONFIRM_DURATION: Duration = Duration::from_secs(15);
/// 新自动加载模型后的短暂保护窗口，避免刚分配完显存瞬间抖动被误判。
const LOAD_GRACE_PERIOD: Duration = Duration::from_secs(8);
/// Windows DXGI 事件唤醒后的最小评估节流间隔，避免游戏加载资源时高频刷屏争锁。
#[cfg(windows)]
const WATCHER_MIN_EVAL_INTERVAL: Duration = Duration::from_secs(1);

/// 预热时给系统和其他程序保留的安全显存/内存余量（MB）。
const WARMUP_VRAM_RESERVE_MB: u64 = 1200;
const WARMUP_UNIFIED_RESERVE_MB: u64 = 2048;
const WARMUP_RAM_RESERVE_MB: u64 = 1536;

/// 自动恢复装回时要求比预热更宽裕的滞回余量（MB）。
const RECOVERY_VRAM_RESERVE_MB: u64 = 1500;
const RECOVERY_UNIFIED_RESERVE_MB: u64 = 2048;
const RECOVERY_RAM_RESERVE_MB: u64 = 1536;

/// 触发自动让出的危险水位（MB）。
const PRESSURE_VRAM_FLOOR_MB: u64 = 650;
/// 独立显卡显存压力判定的最低总显存阈值（MB）：过滤 Windows 核显 128/512MB 伪专用显存，核显统一按物理内存判定。
const MIN_DISCRETE_VRAM_MB: u64 = 2048;
const PRESSURE_RAM_FLOOR_MB: u64 = 1024;
const PRESSURE_MAC_RAM_FLOOR_MB: u64 = 1536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModelFootprint {
    pub(crate) mb: u64,
    pub(crate) uses_gpu: bool,
    /// 让出优先级：数值越大越先让出（润色大模型优先于 GPU 识别，GPU 优先于 CPU）。
    pub(crate) yield_priority: u8,
}

/// 本地模型的预估显存/内存占用，与前端 `localModelNeeds.ts` 保持同一份实测基线。
pub(crate) fn model_footprint(plugin_id: &str, engine: &str) -> ModelFootprint {
    match plugin_id {
        "official.llama-polish-9b" => ModelFootprint { mb: 5500, uses_gpu: true, yield_priority: 100 },
        "official.llama-polish-4b" => ModelFootprint { mb: 3500, uses_gpu: true, yield_priority: 90 },
        "official.llama-polish-1.7b" => ModelFootprint { mb: 1800, uses_gpu: true, yield_priority: 80 },
        "official.transcribe-qwen3-asr-1.7b" => ModelFootprint { mb: 1800, uses_gpu: true, yield_priority: 50 },
        "official.transcribe-cohere-2.0" => ModelFootprint { mb: 1700, uses_gpu: true, yield_priority: 45 },
        "official.transcribe-qwen3-asr-0.6b" => ModelFootprint { mb: 1000, uses_gpu: true, yield_priority: 40 },
        "official.transcribe-cohere-2.0-nano" => ModelFootprint { mb: 600, uses_gpu: false, yield_priority: 20 },
        "official.sherpa-funasr-nano-ctc" => ModelFootprint { mb: 550, uses_gpu: false, yield_priority: 18 },
        "official.sherpa-sensevoice-small" => ModelFootprint { mb: 450, uses_gpu: false, yield_priority: 15 },
        "official.sherpa-paraformer-online" => ModelFootprint { mb: 300, uses_gpu: false, yield_priority: 12 },
        "official.sherpa-ct-punct-zh-en" => ModelFootprint { mb: 100, uses_gpu: false, yield_priority: 5 },
        _ if engine == crate::providers::local_llm::ENGINE => {
            ModelFootprint { mb: 3500, uses_gpu: true, yield_priority: 85 }
        }
        _ if engine == "transcribe-cpp" => {
            ModelFootprint { mb: 1700, uses_gpu: true, yield_priority: 45 }
        }
        _ => ModelFootprint { mb: 500, uses_gpu: false, yield_priority: 15 },
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ResourceSnapshot {
    pub(crate) gpu_memory_mb: u64,
    /// `None` 表示读不到显存余量；`Some(0)` 表示显存已被吃满或超预算。
    pub(crate) gpu_available_mb: Option<u64>,
    pub(crate) memory_mb: u64,
    pub(crate) memory_available_mb: Option<u64>,
    pub(crate) unified_memory: bool,
    /// macOS 系统内存压力等级：0=正常，1=警告，2=严重；Windows 固定为 0。
    pub(crate) pressure_level: i32,
}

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

    fn vram_reserve(&self, recovery: bool) -> u64 {
        if self.unified_memory {
            if recovery { RECOVERY_UNIFIED_RESERVE_MB } else { WARMUP_UNIFIED_RESERVE_MB }
        } else if recovery {
            RECOVERY_VRAM_RESERVE_MB
        } else {
            WARMUP_VRAM_RESERVE_MB
        }
    }

    fn ram_reserve(&self, recovery: bool) -> u64 {
        if recovery { RECOVERY_RAM_RESERVE_MB } else { WARMUP_RAM_RESERVE_MB }
    }

    /// 检查资源是否足以再放入指定占用的模型（带安全余量）。
    fn can_fit(&self, fp: ModelFootprint, extra_vram_mb: u64, extra_ram_mb: u64, recovery: bool) -> bool {
        if self.pressure_level > 0 {
            return false;
        }
        if self.unified_memory {
            let shared_extra = extra_vram_mb + extra_ram_mb;
            let avail = if fp.uses_gpu {
                self.gpu_available_mb
            } else {
                self.memory_available_mb
            };
            let Some(avail) = avail else {
                return false;
            };
            if fp.uses_gpu && self.gpu_memory_mb == 0 {
                return false;
            }
            return avail >= fp.mb + shared_extra + self.vram_reserve(recovery);
        }
        if fp.uses_gpu {
            let Some(gpu_avail) = self.gpu_available_mb else {
                return false;
            };
            if self.gpu_memory_mb == 0 {
                return false;
            }
            let need_vram = fp.mb + extra_vram_mb + self.vram_reserve(recovery);
            if gpu_avail < need_vram {
                return false;
            }
            if let Some(mem_avail) = self.memory_available_mb {
                let need_ram = extra_ram_mb + self.ram_reserve(recovery);
                if mem_avail < need_ram {
                    return false;
                }
            }
            true
        } else {
            let Some(mem_avail) = self.memory_available_mb else {
                return false;
            };
            mem_avail >= fp.mb + extra_ram_mb + self.ram_reserve(recovery)
        }
    }

    fn has_gpu_pressure(&self) -> bool {
        if self.pressure_level >= 1 {
            return true;
        }
        if self.unified_memory {
            return self
                .memory_available_mb
                .is_some_and(|avail| avail < PRESSURE_MAC_RAM_FLOOR_MB);
        }
        let vram_low = self.gpu_memory_mb >= MIN_DISCRETE_VRAM_MB
            && self
                .gpu_available_mb
                .is_some_and(|avail| avail < PRESSURE_VRAM_FLOOR_MB);
        let ram_low = self
            .memory_available_mb
            .is_some_and(|avail| avail < PRESSURE_RAM_FLOOR_MB);
        vram_low || ram_low
    }

    fn has_ram_pressure(&self) -> bool {
        if self.pressure_level >= 1 {
            return true;
        }
        let floor = if self.unified_memory {
            PRESSURE_MAC_RAM_FLOOR_MB
        } else {
            PRESSURE_RAM_FLOOR_MB
        };
        self.memory_available_mb.is_some_and(|avail| avail < floor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutoState {
    /// 资源充裕，自动保持热驻留。
    Active,
    /// 因显存/内存吃紧或用户主动立即释放而进入冷却，冷却并恢复充裕后再静默装回。
    Yielded { since: Instant },
    /// 硬件余量暂不足以静默预热，退回传统按需（用时加载）。
    Deferred,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AutoResidencySummary {
    pub(crate) active: Vec<String>,
    pub(crate) yielded: Vec<String>,
    pub(crate) deferred: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Decision {
    /// 需要立即退出子进程的本地润色模型 ID。
    pub(crate) release_polish_id: Option<String>,
    /// 需要一并清理 LINGER 短期缓存的本地识别模型 ID。
    pub(crate) evict_lingering_asr_ids: Vec<String>,
    /// 本轮变更的日志事件 `(event_name, plugin_id, reason)`。
    pub(crate) events: Vec<(&'static str, String, &'static str)>,
    /// 当前合并后的目标驻留清单（pinned + active auto）是否发生变化。
    pub(crate) sync_needed: bool,
    /// 是否正处于吃紧确认期（建议缩短下一次检查间隔）。
    pub(crate) fast_recheck: bool,
}

#[derive(Default)]
pub(crate) struct ResidencyController {
    pinned: Vec<LocalModelSpec>,
    auto: Vec<LocalModelSpec>,
    auto_states: HashMap<String, AutoState>,
    last_activated: HashMap<String, Instant>,
    /// 插件替换/卸载/下载期间暂停对应插件的自动托管与预热，防止后台重新锁住文件。
    suspended: HashMap<String, usize>,
    all_suspended: usize,
    disabled_until_restart: bool,
    pressure_since: Option<Instant>,
    recovery_since: Option<Instant>,
}

impl ResidencyController {
    pub(crate) fn has_auto_models(&self) -> bool {
        !self.disabled_until_restart && !self.auto.is_empty()
    }

    pub(crate) fn is_blocked(&self, plugin_id: &str) -> bool {
        self.disabled_until_restart
            || self.all_suspended > 0
            || self.suspended.contains_key(plugin_id)
    }

    pub(crate) fn is_yielded(&self, plugin_id: &str) -> bool {
        matches!(self.auto_states.get(plugin_id), Some(AutoState::Yielded { .. }))
    }

    pub(crate) fn is_auto_active(&self, plugin_id: &str) -> bool {
        matches!(self.auto_states.get(plugin_id), Some(AutoState::Active))
    }

    pub(crate) fn summary(&self) -> AutoResidencySummary {
        let mut active = Vec::new();
        let mut yielded = Vec::new();
        let mut deferred = Vec::new();
        for spec in &self.auto {
            match self.auto_states.get(&spec.plugin_id) {
                Some(AutoState::Active) => active.push(spec.plugin_id.clone()),
                Some(AutoState::Yielded { .. }) => yielded.push(spec.plugin_id.clone()),
                _ => deferred.push(spec.plugin_id.clone()),
            }
        }
        AutoResidencySummary { active, yielded, deferred }
    }

    /// 显式将指定模型标记为让出冷却态（如用户从「常驻」切到「按需」并点击立即释放）。
    pub(crate) fn mark_yielded(&mut self, plugin_id: &str, now: Instant) {
        self.auto_states
            .insert(plugin_id.to_string(), AutoState::Yielded { since: now });
        self.recovery_since = None;
    }

    /// 估算尚未加载完毕的 pinned 与 Active auto 模型即将占用的显存/内存，防止并发冷加载挤爆显存。
    fn pending_active_reserve(&self, loaded_ids: &HashSet<String>) -> (u64, u64) {
        let mut vram = 0u64;
        let mut ram = 0u64;
        let mut seen = HashSet::new();
        let active_specs = self.pinned.iter().chain(
            self.auto
                .iter()
                .filter(|spec| self.auto_states.get(&spec.plugin_id) == Some(&AutoState::Active)),
        );
        for spec in active_specs {
            if self.is_blocked(&spec.plugin_id)
                || loaded_ids.contains(&spec.plugin_id)
                || !seen.insert(spec.plugin_id.as_str())
            {
                continue;
            }
            let fp = model_footprint(&spec.plugin_id, &spec.engine);
            if fp.uses_gpu {
                vram += fp.mb;
            } else {
                ram += fp.mb;
            }
        }
        (vram, ram)
    }

    /// 本地润色进程只保留单个常驻槽位，检查当前是否已有 pinned 或 Active 的润色模型占槽。
    fn has_active_polish_slot(&self) -> bool {
        self.pinned
            .iter()
            .any(|spec| !self.is_blocked(&spec.plugin_id) && spec.engine == crate::providers::local_llm::ENGINE)
            || self.auto.iter().any(|spec| {
                !self.is_blocked(&spec.plugin_id)
                    && spec.engine == crate::providers::local_llm::ENGINE
                    && self.auto_states.get(&spec.plugin_id) == Some(&AutoState::Active)
            })
    }

    /// 更新当前被功能选用的 pinned 与 auto 目标清单。
    /// 若 `allow_auto_warmup` 为 false（如刚启动延迟窗口内），新 auto 模型暂标为 Deferred，待延迟后再评估。
    pub(crate) fn set_targets(
        &mut self,
        pinned: Vec<LocalModelSpec>,
        auto: Vec<LocalModelSpec>,
        snapshot: &ResourceSnapshot,
        loaded_ids: &HashSet<String>,
        now: Instant,
        allow_auto_warmup: bool,
    ) -> Decision {
        self.pinned = pinned;
        self.auto = auto;
        let valid_ids: HashSet<&str> = self.auto.iter().map(|s| s.plugin_id.as_str()).collect();
        self.auto_states.retain(|id, _| valid_ids.contains(id.as_str()));
        self.last_activated.retain(|id, _| valid_ids.contains(id.as_str()));
        // 润色进程全局单槽：若已有 pinned 润色或超过一个 Active 润色，多余的 auto 润色退回 Deferred。
        let mut polish_slot_taken = self.pinned.iter().any(|spec| {
            !self.is_blocked(&spec.plugin_id) && spec.engine == crate::providers::local_llm::ENGINE
        });
        for spec in &self.auto {
            if spec.engine != crate::providers::local_llm::ENGINE {
                continue;
            }
            if self.auto_states.get(&spec.plugin_id) == Some(&AutoState::Active) {
                if polish_slot_taken {
                    self.auto_states.insert(spec.plugin_id.clone(), AutoState::Deferred);
                } else {
                    polish_slot_taken = true;
                }
            }
        }

        let mut decision = Decision {
            sync_needed: true,
            ..Default::default()
        };

        if self.disabled_until_restart {
            return decision;
        }

        if !allow_auto_warmup {
            for spec in &self.auto {
                self.auto_states
                    .entry(spec.plugin_id.clone())
                    .or_insert(AutoState::Deferred);
            }
            return decision;
        }

        self.plan_initial_warmup(snapshot, loaded_ids, now, &mut decision);
        decision
    }

    /// 评估当前尚未激活的新/延迟 auto 模型：识别模型优先于润色模型，放得下的纳入静默预热。
    fn plan_initial_warmup(
        &mut self,
        snapshot: &ResourceSnapshot,
        loaded_ids: &HashSet<String>,
        now: Instant,
        decision: &mut Decision,
    ) {
        if self.disabled_until_restart || self.all_suspended > 0 {
            return;
        }
        let mut candidates: Vec<&LocalModelSpec> = self
            .auto
            .iter()
            .filter(|spec| {
                !self.is_blocked(&spec.plugin_id)
                    && !matches!(
                        self.auto_states.get(&spec.plugin_id),
                        Some(AutoState::Active | AutoState::Yielded { .. })
                    )
            })
            .collect();
        // 识别和标点模型优先预热，大模型（润色）排在后面，避免显存刚够识别时被润色挤掉。
        candidates.sort_by_key(|spec| model_footprint(&spec.plugin_id, &spec.engine).yield_priority);

        let (mut planned_vram, mut planned_ram) = self.pending_active_reserve(loaded_ids);
        let mut polish_slot_taken = self.has_active_polish_slot();
        for spec in candidates {
            let is_polish = spec.engine == crate::providers::local_llm::ENGINE;
            if is_polish && polish_slot_taken {
                self.auto_states.insert(spec.plugin_id.clone(), AutoState::Deferred);
                continue;
            }
            let fp = model_footprint(&spec.plugin_id, &spec.engine);
            let already_loaded = loaded_ids.contains(&spec.plugin_id);
            if already_loaded || snapshot.can_fit(fp, planned_vram, planned_ram, false) {
                self.auto_states.insert(spec.plugin_id.clone(), AutoState::Active);
                self.last_activated.insert(spec.plugin_id.clone(), now);
                if is_polish {
                    polish_slot_taken = true;
                }
                if !already_loaded {
                    if fp.uses_gpu {
                        planned_vram += fp.mb;
                    } else {
                        planned_ram += fp.mb;
                    }
                }
                decision.sync_needed = true;
                decision.events.push(("localModel.autoWarmup", spec.plugin_id.clone(), "sufficientResources"));
            } else {
                self.auto_states.insert(spec.plugin_id.clone(), AutoState::Deferred);
            }
        }
    }

    /// 周期或事件触发的资源评估：吃紧时按真实时间持续确认后分层让出（含 LINGER 态），
    /// 冷却且真实持续充裕稳定后再静默装回。
    pub(crate) fn evaluate(
        &mut self,
        snapshot: &ResourceSnapshot,
        loaded_ids: &HashSet<String>,
        now: Instant,
        pipeline_idle: bool,
    ) -> Decision {
        let mut decision = Decision::default();
        if self.disabled_until_restart || self.all_suspended > 0 || self.auto.is_empty() {
            self.pressure_since = None;
            self.recovery_since = None;
            return decision;
        }

        // 所有当前占用资源的 auto 模型（包含 Active 自动待命，以及 Yielded/Deferred 被主动听写后留在 LINGER 的模型）。
        let occupying_specs: Vec<&LocalModelSpec> = self
            .auto
            .iter()
            .filter(|spec| {
                !self.is_blocked(&spec.plugin_id)
                    && (self.auto_states.get(&spec.plugin_id) == Some(&AutoState::Active)
                        || loaded_ids.contains(&spec.plugin_id))
            })
            .collect();

        // 1. 检查是否存在吃紧信号。
        let has_gpu_occupant = occupying_specs
            .iter()
            .any(|spec| model_footprint(&spec.plugin_id, &spec.engine).uses_gpu);
        let under_pressure = !occupying_specs.is_empty()
            && ((has_gpu_occupant && snapshot.has_gpu_pressure()) || snapshot.has_ram_pressure());

        if under_pressure {
            self.recovery_since = None;
            let confirmed = if snapshot.pressure_level >= 2 {
                true
            } else {
                let first = *self.pressure_since.get_or_insert(now);
                now.duration_since(first) >= PRESSURE_CONFIRM_DURATION
            };

            if !confirmed || !pipeline_idle {
                decision.fast_recheck = true;
                return decision;
            }

            // 按让出优先级从大到小选出最先让出的模型（不在加载保护期内优先；严重压力直接让）。
            let mut candidates: Vec<(&LocalModelSpec, ModelFootprint)> = occupying_specs
                .into_iter()
                .map(|spec| (spec, model_footprint(&spec.plugin_id, &spec.engine)))
                .filter(|(_, fp)| snapshot.has_ram_pressure() || fp.uses_gpu)
                .filter(|(spec, _)| {
                    let is_active = self.auto_states.get(&spec.plugin_id) == Some(&AutoState::Active);
                    !is_active
                        || snapshot.pressure_level >= 2
                        || self
                            .last_activated
                            .get(&spec.plugin_id)
                            .is_none_or(|t| now.duration_since(*t) >= LOAD_GRACE_PERIOD)
                })
                .collect();
            candidates.sort_by(|a, b| b.1.yield_priority.cmp(&a.1.yield_priority));

            if let Some((victim, _)) = candidates.first() {
                let victim_id = victim.plugin_id.clone();
                let is_polish = victim.engine == crate::providers::local_llm::ENGINE;
                self.auto_states
                    .insert(victim_id.clone(), AutoState::Yielded { since: now });
                self.pressure_since = None;
                decision.sync_needed = true;
                decision.fast_recheck = true;
                if is_polish {
                    decision.release_polish_id = Some(victim_id.clone());
                } else {
                    decision.evict_lingering_asr_ids.push(victim_id.clone());
                }
                let reason = if snapshot.pressure_level >= 2 {
                    "criticalMemoryPressure"
                } else if snapshot.has_gpu_pressure() {
                    "vramPressure"
                } else {
                    "ramPressure"
                };
                decision.events.push(("localModel.autoYielded", victim_id, reason));
            }
            return decision;
        }

        self.pressure_since = None;

        // 2. 资源不吃紧时，检查是否有 Yielded（已过冷却）或 Deferred 模型可以静默恢复/预热。
        let mut recoverable: Vec<&LocalModelSpec> = self
            .auto
            .iter()
            .filter(|spec| {
                !self.is_blocked(&spec.plugin_id)
                    && match self.auto_states.get(&spec.plugin_id) {
                        Some(AutoState::Yielded { since }) => now.duration_since(*since) >= YIELD_COOLDOWN,
                        Some(AutoState::Deferred) => true,
                        _ => false,
                    }
            })
            .collect();

        if recoverable.is_empty() {
            self.recovery_since = None;
            return decision;
        }

        // 识别优先、润色在后。
        recoverable.sort_by_key(|spec| model_footprint(&spec.plugin_id, &spec.engine).yield_priority);

        let (mut planned_vram, mut planned_ram) = self.pending_active_reserve(loaded_ids);
        let mut polish_slot_taken = self.has_active_polish_slot();
        let mut fit_list = Vec::new();
        for spec in recoverable {
            let is_polish = spec.engine == crate::providers::local_llm::ENGINE;
            if is_polish && polish_slot_taken {
                continue;
            }
            let fp = model_footprint(&spec.plugin_id, &spec.engine);
            let already_loaded = loaded_ids.contains(&spec.plugin_id);
            if already_loaded || snapshot.can_fit(fp, planned_vram, planned_ram, true) {
                fit_list.push(spec.plugin_id.clone());
                if is_polish {
                    polish_slot_taken = true;
                }
                if !already_loaded {
                    if fp.uses_gpu {
                        planned_vram += fp.mb;
                    } else {
                        planned_ram += fp.mb;
                    }
                }
            }
        }

        if fit_list.is_empty() {
            self.recovery_since = None;
            return decision;
        }

        let first_ok = *self.recovery_since.get_or_insert(now);
        if now.duration_since(first_ok) < RECOVERY_CONFIRM_DURATION {
            return decision;
        }

        self.recovery_since = None;
        for id in fit_list {
            let was_yielded = matches!(self.auto_states.get(&id), Some(AutoState::Yielded { .. }));
            self.auto_states.insert(id.clone(), AutoState::Active);
            self.last_activated.insert(id.clone(), now);
            decision.sync_needed = true;
            decision.events.push((
                if was_yielded {
                    "localModel.autoRestored"
                } else {
                    "localModel.autoWarmup"
                },
                id,
                "resourcesRecovered",
            ));
        }
        decision
    }

    /// 返回当前实际应保持热驻留的 `(polish, recognizers)`（`pinned` ∪ 处于 `Active` 的 `auto`，排除被挂起/禁用的项）。
    pub(crate) fn effective_resident_specs(&self) -> (Option<LocalModelSpec>, Vec<LocalModelSpec>) {
        if self.disabled_until_restart || self.all_suspended > 0 {
            return (None, Vec::new());
        }
        let mut polish = None;
        let mut recognizers = Vec::new();
        let mut seen = HashSet::new();
        let all = self.pinned.iter().chain(
            self.auto
                .iter()
                .filter(|spec| self.auto_states.get(&spec.plugin_id) == Some(&AutoState::Active)),
        );
        for spec in all {
            if self.is_blocked(&spec.plugin_id) || !seen.insert(spec.plugin_id.as_str()) {
                continue;
            }
            if spec.engine == crate::providers::local_llm::ENGINE {
                if polish.is_none() {
                    polish = Some(spec.clone());
                }
            } else {
                recognizers.push(spec.clone());
            }
        }
        (polish, recognizers)
    }
}

struct ResidencyRuntime {
    controller: Mutex<ResidencyController>,
    /// 串行化向 `local_llm` 与 `local_asr::cache` 下发决策，并配合 `generation` 丢弃过期并发决策。
    apply_lock: Mutex<()>,
    generation: AtomicU64,
    warmup_ready: AtomicBool,
    watcher_started: AtomicBool,
}

fn runtime() -> &'static ResidencyRuntime {
    static RUNTIME: OnceLock<ResidencyRuntime> = OnceLock::new();
    RUNTIME.get_or_init(|| ResidencyRuntime {
        controller: Mutex::new(ResidencyController::default()),
        apply_lock: Mutex::new(()),
        generation: AtomicU64::new(0),
        warmup_ready: AtomicBool::new(false),
        watcher_started: AtomicBool::new(false),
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

    let (gen, decision, polish, recognizers, has_auto) = {
        let mut ctrl = rt
            .controller
            .lock()
            .map_err(|_| "模型驻留托管状态锁失败".to_string())?;
        let decision = ctrl.set_targets(pinned, auto, &snapshot, &loaded_ids, Instant::now(), warmup_ready);
        let (polish, recognizers) = ctrl.effective_resident_specs();
        let has_auto = ctrl.has_auto_models();
        let gen = rt.generation.fetch_add(1, Ordering::AcqRel) + 1;
        (gen, decision, polish, recognizers, has_auto)
    };

    apply_decision(app, gen, decision, polish, recognizers, &snapshot)?;

    if !warmup_ready {
        ensure_startup_warmup_scheduled(app.clone());
    }
    if has_auto {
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
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        tauri::async_runtime::spawn(run_polling_watcher(app));
    }
}

fn run_evaluation_tick(app: &AppHandle) -> bool {
    let rt = runtime();
    let probe_specs = rt
        .controller
        .lock()
        .ok()
        .filter(|ctrl| ctrl.has_auto_models())
        .map(|ctrl| ctrl.pinned.iter().chain(ctrl.auto.iter()).cloned().collect::<Vec<_>>());
    let Some(probe_specs) = probe_specs else {
        return false;
    };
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
    if decision.sync_needed
        || decision.release_polish_id.is_some()
        || !decision.evict_lingering_asr_ids.is_empty()
    {
        let _ = apply_decision(app, gen, decision, polish, recognizers, &snapshot);
    }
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
/// 显存预算变化时立即唤醒并做 1 秒最小节流。
#[cfg(windows)]
fn run_windows_watcher(app: AppHandle) {
    use windows::core::Interface;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    let mut dxgi_subscription: Option<(IDXGIAdapter3, u32, HANDLE)> = (|| {
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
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
        let (_, adapter3) = best?;
        let event = unsafe { CreateEventW(None, false, false, None) }.ok()?;
        let cookie = unsafe { adapter3.RegisterVideoMemoryBudgetChangeNotificationEvent(event) }.ok()?;
        Some((adapter3, cookie, event))
    })();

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
        if let Some((_, _, event)) = &dxgi_subscription {
            unsafe {
                WaitForSingleObject(*event, wait_ms);
            }
        } else {
            std::thread::sleep(Duration::from_millis(u64::from(wait_ms)));
        }
        let elapsed = last_eval.elapsed();
        if elapsed < WATCHER_MIN_EVAL_INTERVAL {
            std::thread::sleep(WATCHER_MIN_EVAL_INTERVAL - elapsed);
        }
        last_eval = Instant::now();
        fast_recheck = run_evaluation_tick(&app);
    }

    if let Some((adapter3, cookie, event)) = dxgi_subscription.take() {
        unsafe {
            adapter3.UnregisterVideoMemoryBudgetChangeNotification(cookie);
            let _ = CloseHandle(event);
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn run_polling_watcher(app: AppHandle) {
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
}
