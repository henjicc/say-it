/// 显存/内存吃紧让出后的最短冷却时长，防止与重负载程序反复拉锯抖动。
const YIELD_COOLDOWN: Duration = Duration::from_secs(60);
/// 常规吃紧判定必须真实持续达到此时长才触发让出，防高频 DXGI 事件打穿。
const PRESSURE_CONFIRM_DURATION: Duration = Duration::from_secs(2);
/// 冷却结束后恢复装回必须真实持续充裕达到此时长（滞回）。
const RECOVERY_CONFIRM_DURATION: Duration = Duration::from_secs(15);
/// 新自动加载模型后的短暂保护窗口，避免刚分配完显存瞬间抖动被误判。
const LOAD_GRACE_PERIOD: Duration = Duration::from_secs(8);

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
        _ if engine == LLM_ENGINE => {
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
            .any(|spec| !self.is_blocked(&spec.plugin_id) && spec.engine == LLM_ENGINE)
            || self.auto.iter().any(|spec| {
                !self.is_blocked(&spec.plugin_id)
                    && spec.engine == LLM_ENGINE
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
            !self.is_blocked(&spec.plugin_id) && spec.engine == LLM_ENGINE
        });
        for spec in &self.auto {
            if spec.engine != LLM_ENGINE {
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
            let is_polish = spec.engine == LLM_ENGINE;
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
                let is_polish = victim.engine == LLM_ENGINE;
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
            let is_polish = spec.engine == LLM_ENGINE;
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
            if spec.engine == LLM_ENGINE {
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
