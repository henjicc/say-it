use crate::{
    application::{
        DEFAULT_HOTWORD_WEIGHT, ExecutionMode, HOTWORDS_PLACEHOLDER, Hotword, MAX_CONTEXT_CHARS,
        MAX_CONTEXT_TEMPLATE_CHARS, MAX_HOTWORD_CHARS, MAX_HOTWORD_WEIGHT, MAX_HOTWORDS,
        MIN_HOTWORD_WEIGHT, local_rules_schema::LocalRule, normalize_hotwords,
    },
    engine::cloud::wire::CustomizationOp,
    mcp::{self, PersonaProposal},
    state::Studio,
    widgets::*,
};
use nsh_core::{
    overlay::{Align, Placement},
    prelude::*,
};

const TRASH: &str = "M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14M10 11v6M14 11v6";
const DOWNLOAD: &str = "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3";
const SPARKLES: &str =
    "M12 3l1.9 5.3L19 10l-5.1 1.7L12 17l-1.9-5.3L5 10l5.1-1.7zM5 3v4M3 5h4M19 17v4M17 19h4";
const UP: &str = "M6 15l6-6 6 6";
const DOWN_CHEV: &str = "M6 9l6 6 6-6";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SyncPhase {
    #[default]
    Idle,
    Pending,
    Syncing,
    Done,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncLine {
    pub provider_id: String,
    pub display_name: String,
    pub ok: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SyncContextToken {
    workspace_ids: std::collections::BTreeMap<String, String>,
    binding_epoch: u64,
}

fn collect_bailian_workspaces(
    p: &crate::application::Preferences,
) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    map.insert(
        "bailian".into(),
        p.bailian_workspace_id_for("bailian")
            .unwrap_or_default()
            .to_owned(),
    );
    for cp in &p.custom_providers {
        if !cp.is_acp() && matches!(cp.adapter(), "bailian" | "sdk:bailian") && cp.id != "bailian" {
            map.insert(
                cp.id.clone(),
                p.bailian_workspace_id_for(&cp.id)
                    .unwrap_or_default()
                    .to_owned(),
            );
        }
    }
    map
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyncOpKind {
    Push,
    Pull,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SyncReconcileDecision {
    discard_stale: bool,
    apply_vocab_ids: bool,
    apply_pulled_hotwords: bool,
    schedule_followup_push: bool,
}

/// 异步云端热词请求返回时的归属与并发协调判定：
/// 1. 业务空间/密钥/重置版本任一变化或已不是最新请求时，直接丢弃过期结果，绝不写回新配置或篡改新任务状态；
/// 2. 同一绑定下，若同步/拉取/清除期间用户又编辑了本地热词，保留用户最新热词并补发下一轮同步，不丢失最后一次修改。
fn reconcile_sync_completion(
    op: SyncOpKind,
    req_token: &SyncContextToken,
    cur_token: &SyncContextToken,
    req_seq: u64,
    cur_seq: u64,
    req_hotwords_rev: u64,
    cur_hotwords_rev: u64,
    sync_still_available: bool,
    has_result: bool,
) -> SyncReconcileDecision {
    if !sync_still_available || req_token != cur_token || req_seq != cur_seq {
        return SyncReconcileDecision {
            discard_stale: true,
            apply_vocab_ids: false,
            apply_pulled_hotwords: false,
            schedule_followup_push: false,
        };
    }
    let edited_during_flight = cur_hotwords_rev != req_hotwords_rev;
    match op {
        SyncOpKind::Push => SyncReconcileDecision {
            discard_stale: false,
            apply_vocab_ids: has_result,
            apply_pulled_hotwords: false,
            schedule_followup_push: edited_during_flight,
        },
        SyncOpKind::Pull => SyncReconcileDecision {
            discard_stale: false,
            apply_vocab_ids: has_result,
            apply_pulled_hotwords: has_result && !edited_during_flight,
            schedule_followup_push: edited_during_flight,
        },
        SyncOpKind::Clear => SyncReconcileDecision {
            discard_stale: false,
            apply_vocab_ids: has_result,
            apply_pulled_hotwords: false,
            schedule_followup_push: edited_during_flight,
        },
    }
}

#[derive(Clone, Copy)]
pub struct LexiconState {
    pub phase: Signal<SyncPhase>,
    pub message: Signal<String>,
    pub results: Signal<Vec<SyncLine>>,
    pub busy: Signal<bool>,
    pub locking: Signal<bool>,
    pub proposal: Signal<Option<PersonaProposal>>,
    pub list_rev: Signal<u64>,
    pub selected_provider: Signal<String>,
    generation: Signal<u64>,
    binding_epoch: Signal<u64>,
    hotwords_rev: Signal<u64>,
    request_seq: Signal<u64>,
    cancel: Stored<Option<std::sync::Arc<crate::cancellation::CancellationFlag>>>,
}

impl LexiconState {
    pub fn new(preview: bool) -> Self {
        let initial_proposal = if preview {
            None
        } else {
            mcp::data_dir().and_then(|dir| mcp::read_proposal(&dir))
        };
        Self {
            phase: signal(SyncPhase::Idle),
            message: signal(String::new()),
            results: signal(Vec::new()),
            busy: signal(false),
            locking: signal(false),
            proposal: signal(initial_proposal),
            list_rev: signal(0),
            selected_provider: signal("bailian".into()),
            generation: signal(0),
            binding_epoch: signal(0),
            hotwords_rev: signal(0),
            request_seq: signal(0),
            cancel: stored(None),
        }
    }

    pub fn refresh_proposal(self, preview: bool) {
        if preview {
            return;
        }
        let next = mcp::data_dir().and_then(|dir| mcp::read_proposal(&dir));
        self.proposal.set(next);
    }

    pub fn bump_list(self) {
        self.list_rev.update(|v| *v = v.wrapping_add(1));
    }
}

fn current_sync_token(s: Studio) -> SyncContextToken {
    let workspace_ids = s.prefs.with_untracked(collect_bailian_workspaces);
    SyncContextToken {
        workspace_ids,
        binding_epoch: s.lexicon.binding_epoch.get_untracked(),
    }
}

fn try_sync_snapshot(s: Studio) -> Option<(SyncContextToken, u64, u64, bool)> {
    let prefs = s.prefs.try_get()?;
    let tok = SyncContextToken {
        workspace_ids: collect_bailian_workspaces(&prefs),
        binding_epoch: s.lexicon.binding_epoch.try_get()?,
    };
    let seq = s.lexicon.request_seq.try_get()?;
    let hw_rev = s.lexicon.hotwords_rev.try_get()?;
    let resetting = s.resetting.try_get().unwrap_or(true);
    let available = !resetting && !sync_providers_for(&prefs).is_empty();
    Some((tok, seq, hw_rev, available))
}

fn next_request_seq(s: Studio) -> u64 {
    let next = s.lexicon.request_seq.get_untracked().wrapping_add(1);
    s.lexicon.request_seq.set(next);
    next
}

fn cancel_inflight(s: Studio) {
    if let Some(flag) = s.lexicon.cancel.with(Option::take) {
        flag.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn begin_inflight_cancel(s: Studio) -> std::sync::Arc<crate::cancellation::CancellationFlag> {
    cancel_inflight(s);
    let flag = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
    s.lexicon.cancel.replace(Some(flag.clone()));
    flag
}

/// 更换密钥、修改业务空间、切换离线/在线模式或重置数据后立即取消并作废全部在途云端热词请求与防抖定时器。
pub fn invalidate_binding(s: Studio, is_reset: bool) {
    cancel_inflight(s);
    s.lexicon.binding_epoch.update(|v| *v = v.wrapping_add(1));
    if is_reset {
        s.lexicon.hotwords_rev.update(|v| *v = v.wrapping_add(1));
        s.lexicon.bump_list();
    }
    s.lexicon.generation.update(|v| *v = v.wrapping_add(1));
    s.lexicon.request_seq.update(|v| *v = v.wrapping_add(1));
    s.lexicon.busy.try_set(false);
    s.lexicon.locking.try_set(false);
    s.lexicon.phase.try_set(SyncPhase::Idle);
    s.lexicon.message.try_set(String::new());
    s.lexicon.results.try_set(Vec::new());
}

#[derive(Clone, Debug)]
struct SyncProvider {
    id: String,
    display_name: String,
    ext: Option<crate::engine::cloud::wire::Extension>,
}

fn sync_providers_for(p: &crate::application::Preferences) -> Vec<SyncProvider> {
    if p.execution == ExecutionMode::Local {
        return Vec::new();
    }
    let mut out = Vec::new();
    if p.asr_keys.contains("bailian")
        && !p.hidden_builtin_providers.iter().any(|h| h == "bailian")
    {
        out.push(SyncProvider {
            id: "bailian".into(),
            display_name: "阿里云百炼".into(),
            ext: None,
        });
    }
    for cp in &p.custom_providers {
        if cp.is_acp()
            || !matches!(cp.adapter(), "bailian" | "sdk:bailian")
            || cp.id == "bailian"
            || !p.asr_keys.contains(&cp.id)
        {
            continue;
        }
        if out.iter().any(|item| item.id == cp.id) {
            continue;
        }
        let name = if !cp.display_name.trim().is_empty() {
            cp.display_name.clone()
        } else {
            cp.id.clone()
        };
        out.push(SyncProvider {
            id: cp.id.clone(),
            display_name: name,
            ext: None,
        });
    }
    for ext in &p.extensions {
        if !ext.supports_customization || !ext.all_keys_saved(&p.asr_keys) {
            continue;
        }
        let name = if !ext.display_name.trim().is_empty() {
            ext.display_name.clone()
        } else {
            ext.provider.clone()
        };
        out.push(SyncProvider {
            id: format!("plugin:{}", ext.id),
            display_name: name,
            ext: Some(ext.clone()),
        });
    }
    out
}

fn has_bailian_sync(s: Studio) -> bool {
    s.prefs.with(|p| !sync_providers_for(p).is_empty())
}

fn has_bailian_sync_untracked(s: Studio) -> bool {
    s.prefs.with_untracked(|p| !sync_providers_for(p).is_empty())
}

fn bump_generation(s: Studio) -> u64 {
    let next = s.lexicon.generation.get_untracked().wrapping_add(1);
    s.lexicon.generation.set(next);
    next
}

fn reset_sync_status(s: Studio) {
    s.lexicon.phase.set(SyncPhase::Idle);
    s.lexicon.message.set(String::new());
}

fn schedule_push_internal(s: Studio, edited: bool) {
    if edited {
        s.lexicon.hotwords_rev.update(|v| *v = v.wrapping_add(1));
    }
    if s.preview || s.resetting.get_untracked() {
        return;
    }
    if !has_bailian_sync_untracked(s) {
        reset_sync_status(s);
        return;
    }
    let token = bump_generation(s);
    let expected_binding = current_sync_token(s);
    if !s.lexicon.busy.get_untracked() {
        s.lexicon.phase.set(SyncPhase::Pending);
        s.lexicon.message.set("待同步".into());
    }
    s.spawn_app(async move {
        timer(std::time::Duration::from_millis(1200)).await;
        let Some((cur_binding, _, _, sync_avail)) = try_sync_snapshot(s) else {
            return;
        };
        if s.lexicon.generation.try_get() != Some(token)
            || !sync_avail
            || cur_binding != expected_binding
            || s.lexicon.busy.try_get().unwrap_or(true)
        {
            return;
        }
        push_now(s);
    });
}

pub(crate) fn schedule_push(s: Studio) {
    schedule_push_internal(s, true);
}

fn build_customization_provider_config(
    prefs: &crate::application::Preferences,
    provider: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let mut cfg = serde_json::Map::new();
    if let Some(map) = prefs.provider_config.get(provider) {
        for (k, v) in map {
            if k == "vocabularyIds" || k == "vocabularyWorkspace" {
                continue;
            }
            cfg.insert(k.clone(), v.clone());
        }
    }
    if let Some(cp) = prefs.custom_providers.iter().find(|c| c.id == provider) {
        if !cp.kind.trim().is_empty() && !cfg.contains_key("kind") {
            cfg.insert("kind".into(), serde_json::Value::String(cp.kind.clone()));
        }
        let adapter = cp.adapter();
        if !adapter.is_empty() && !cfg.contains_key("adapter") {
            cfg.insert(
                "adapter".into(),
                serde_json::Value::String(adapter.to_owned()),
            );
        }
        let ep = cp.endpoint.trim();
        if !ep.is_empty() && !cfg.contains_key("endpoint") {
            cfg.insert("endpoint".into(), serde_json::Value::String(ep.to_owned()));
        }
    }
    cfg
}

fn push_now(s: Studio) {
    if s.preview || s.resetting.get_untracked() {
        return;
    }
    if !has_bailian_sync_untracked(s) {
        reset_sync_status(s);
        return;
    }
    let req_token = current_sync_token(s);
    let req_seq = next_request_seq(s);
    let req_hw_rev = s.lexicon.hotwords_rev.get_untracked();
    let cancel = begin_inflight_cancel(s);
    s.lexicon.busy.set(true);
    s.lexicon.phase.set(SyncPhase::Syncing);
    s.lexicon.message.set("正在同步到供应商…".into());
    let (hotwords, prefs_snap, targets) = s.prefs.with_untracked(|p| {
        (
            p.hotwords
                .iter()
                .map(|h| (h.text.clone(), h.weight))
                .collect::<Vec<_>>(),
            p.clone(),
            sync_providers_for(p),
        )
    });
    let empty = hotwords.is_empty();
    let dir = crate::services::directory();
    s.spawn_app(async move {
        let outcomes = nsh_core::element::blocking(move || {
            let mut results = Vec::new();
            for target in targets {
                let r = if let Some(ext) = &target.ext {
                    crate::engine::cloud::customization_sync_plugin(
                        dir.clone(),
                        &prefs_snap,
                        ext,
                        CustomizationOp::Push {
                            hotwords: hotwords.clone(),
                            existing_ids: Default::default(),
                        },
                        &cancel,
                    )
                } else {
                    let target_existing = prefs_snap.effective_bailian_vocab_ids_for(&target.id);
                    crate::engine::cloud::customization_sync_for_provider(
                        dir.clone(),
                        &prefs_snap,
                        &target.id,
                        build_customization_provider_config(&prefs_snap, &target.id),
                        CustomizationOp::Push {
                            hotwords: hotwords.clone(),
                            existing_ids: target_existing,
                        },
                        &cancel,
                    )
                };
                results.push((target, r));
            }
            results
        })
        .await;
        let outcomes = match outcomes {
            Ok(v) => v,
            Err(e) => {
                s.lexicon.busy.try_set(false);
                s.lexicon.phase.try_set(SyncPhase::Error);
                s.lexicon.message.try_set(format!("同步失败：{e}"));
                return;
            }
        };

        let Some((cur_token, cur_seq, cur_hw_rev, sync_avail)) = try_sync_snapshot(s) else {
            return;
        };
        let any_ok = outcomes.iter().any(|(_, r)| r.is_ok());
        let decision = reconcile_sync_completion(
            SyncOpKind::Push,
            &req_token,
            &cur_token,
            req_seq,
            cur_seq,
            req_hw_rev,
            cur_hw_rev,
            sync_avail,
            any_ok,
        );
        if decision.discard_stale {
            return;
        }

        s.lexicon.busy.try_set(false);
        let mut lines = Vec::new();
        let mut all_ok = !outcomes.is_empty();
        for (target, res) in outcomes {
            match res {
                Ok(r) => {
                    if target.ext.is_none() && decision.apply_vocab_ids {
                        let bound_ws = req_token
                            .workspace_ids
                            .get(&target.id)
                            .cloned()
                            .unwrap_or_default();
                        let tid = target.id.clone();
                        let v_ids = r.vocabulary_ids;
                        s.prefs.update(|p| {
                            p.set_bailian_vocab_binding_for(&tid, v_ids, bound_ws);
                        });
                    }
                    if !r.ok {
                        all_ok = false;
                    }
                    lines.push(SyncLine {
                        provider_id: target.id,
                        display_name: target.display_name,
                        ok: r.ok,
                        message: r.message,
                    });
                }
                Err(err) => {
                    all_ok = false;
                    lines.push(SyncLine {
                        provider_id: target.id,
                        display_name: target.display_name,
                        ok: false,
                        message: err,
                    });
                }
            }
        }
        s.lexicon.results.try_set(lines);
        if all_ok {
            s.lexicon.phase.try_set(SyncPhase::Done);
            s.lexicon.message.try_set(
                if empty {
                    "已清除供应商词表"
                } else {
                    "已同步到供应商"
                }
                .into(),
            );
        } else {
            s.lexicon.phase.try_set(SyncPhase::Error);
            s.lexicon.message.try_set("部分供应商同步失败".into());
        }
        if decision.schedule_followup_push {
            schedule_push_internal(s, false);
        }
    });
}

fn pull_now(s: Studio) {
    if s.preview {
        s.message.set("预览模式下不连接云端词表".into());
        return;
    }
    if s.resetting.get_untracked() {
        return;
    }
    if !has_bailian_sync_untracked(s) {
        reset_sync_status(s);
        s.message.set("请先开启云端服务并配置阿里云百炼 API Key".into());
        return;
    }
    if s.lexicon.busy.get_untracked() {
        return;
    }
    // 立即作废未触发的自动推送定时器，避免拉取完成后把云端词表多余回推。
    bump_generation(s);
    let req_token = current_sync_token(s);
    let req_seq = next_request_seq(s);
    let req_hw_rev = s.lexicon.hotwords_rev.get_untracked();
    let cancel = begin_inflight_cancel(s);
    s.lexicon.busy.set(true);
    s.lexicon.locking.set(true);
    s.lexicon.phase.set(SyncPhase::Syncing);
    s.lexicon.message.set("正在从供应商获取…".into());
    let dir = crate::services::directory();
    let (prefs_snap, target) = s.prefs.with_untracked(|p| {
        let providers = sync_providers_for(p);
        let sel = s.lexicon.selected_provider.get_untracked();
        let picked = providers
            .iter()
            .find(|item| item.id == sel)
            .or_else(|| providers.first())
            .cloned();
        (p.clone(), picked)
    });
    let Some(target) = target else {
        s.lexicon.busy.set(false);
        s.lexicon.locking.set(false);
        s.message.set("没有已启用且支持热词的供应商".into());
        return;
    };
    let target_id = target.id.clone();
    let target_name = target.display_name.clone();
    let is_bailian_target = target.ext.is_none();
    s.spawn_app(async move {
        let outcome = nsh_core::element::blocking(move || {
            if let Some(ext) = &target.ext {
                crate::engine::cloud::customization_sync_plugin(
                    dir,
                    &prefs_snap,
                    ext,
                    CustomizationOp::Pull,
                    &cancel,
                )
            } else {
                crate::engine::cloud::customization_sync_for_provider(
                    dir,
                    &prefs_snap,
                    &target.id,
                    build_customization_provider_config(&prefs_snap, &target.id),
                    CustomizationOp::Pull,
                    &cancel,
                )
            }
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|v| v);

        let Some((cur_token, cur_seq, cur_hw_rev, sync_avail)) = try_sync_snapshot(s) else {
            return;
        };
        let decision = reconcile_sync_completion(
            SyncOpKind::Pull,
            &req_token,
            &cur_token,
            req_seq,
            cur_seq,
            req_hw_rev,
            cur_hw_rev,
            sync_avail,
            outcome.is_ok(),
        );
        if decision.discard_stale {
            return;
        }

        s.lexicon.busy.try_set(false);
        s.lexicon.locking.try_set(false);
        match outcome {
            Ok(res) => {
                let bound_ws = req_token
                    .workspace_ids
                    .get(&target_id)
                    .cloned()
                    .unwrap_or_default();
                if decision.apply_pulled_hotwords
                    && let Some(words) = res.hotwords
                {
                    let list = normalize_hotwords(
                        words
                            .into_iter()
                            .map(|(text, weight)| Hotword { text, weight })
                            .collect(),
                    );
                    let count = list.len();
                    let tid = target_id.clone();
                    let v_ids = res.vocabulary_ids;
                    s.prefs.update(|p| {
                        p.hotwords = list;
                        if is_bailian_target {
                            p.set_bailian_vocab_binding_for(&tid, v_ids, bound_ws);
                        }
                    });
                    s.lexicon.bump_list();
                    s.lexicon.results.try_set(vec![SyncLine {
                        provider_id: target_id,
                        display_name: target_name,
                        ok: true,
                        message: format!("已获取 {count} 条热词"),
                    }]);
                    s.lexicon.phase.try_set(SyncPhase::Done);
                    s.lexicon.message.try_set("已从供应商获取".into());
                    s.message.try_set("获取热词完成".into());
                } else if decision.apply_vocab_ids {
                    if is_bailian_target {
                        let tid = target_id.clone();
                        let v_ids = res.vocabulary_ids;
                        s.prefs.update(|p| {
                            p.set_bailian_vocab_binding_for(&tid, v_ids, bound_ws);
                        });
                    }
                    if decision.schedule_followup_push {
                        s.message.try_set("拉取期间本地热词有新修改，已保留最新编辑并安排同步".into());
                    } else {
                        s.lexicon.phase.try_set(SyncPhase::Done);
                        s.lexicon.message.try_set("已从供应商获取".into());
                        s.message.try_set("获取热词完成".into());
                    }
                }
            }
            Err(err) => {
                s.lexicon.phase.try_set(SyncPhase::Error);
                s.lexicon.message.try_set(format!("获取失败：{err}"));
                s.lexicon.results.try_set(vec![SyncLine {
                    provider_id: target_id,
                    display_name: target_name,
                    ok: false,
                    message: err.clone(),
                }]);
                s.message.try_set(format!("获取热词失败：{err}"));
            }
        }
        if decision.schedule_followup_push {
            schedule_push_internal(s, false);
        }
    });
}

fn clear_now(s: Studio, on_done: impl Fn() + 'static) {
    if s.preview {
        on_done();
        return;
    }
    if s.resetting.get_untracked() {
        return;
    }
    if !has_bailian_sync_untracked(s) {
        reset_sync_status(s);
        s.message.set("没有已启用且支持热词的供应商".into());
        on_done();
        return;
    }
    if s.lexicon.busy.get_untracked() {
        return;
    }
    // 立即作废此前编辑排出的防抖推送，避免刚清除完云端词表又被旧定时器自动重建。
    bump_generation(s);
    let req_token = current_sync_token(s);
    let req_seq = next_request_seq(s);
    let req_hw_rev = s.lexicon.hotwords_rev.get_untracked();
    let cancel = begin_inflight_cancel(s);
    s.lexicon.busy.set(true);
    s.lexicon.locking.set(true);
    s.lexicon.phase.set(SyncPhase::Syncing);
    s.lexicon.message.set("正在清除供应商词表…".into());
    let (prefs_snap, targets) = s
        .prefs
        .with_untracked(|p| (p.clone(), sync_providers_for(p)));
    let dir = crate::services::directory();
    s.spawn_app(async move {
        let outcomes = nsh_core::element::blocking(move || {
            let mut results = Vec::new();
            for target in targets {
                let r = if let Some(ext) = &target.ext {
                    crate::engine::cloud::customization_sync_plugin(
                        dir.clone(),
                        &prefs_snap,
                        ext,
                        CustomizationOp::Clear {
                            existing_ids: Default::default(),
                        },
                        &cancel,
                    )
                } else {
                    let target_existing = prefs_snap.effective_bailian_vocab_ids_for(&target.id);
                    crate::engine::cloud::customization_sync_for_provider(
                        dir.clone(),
                        &prefs_snap,
                        &target.id,
                        build_customization_provider_config(&prefs_snap, &target.id),
                        CustomizationOp::Clear {
                            existing_ids: target_existing,
                        },
                        &cancel,
                    )
                };
                results.push((target, r));
            }
            results
        })
        .await;
        let outcomes = match outcomes {
            Ok(v) => v,
            Err(e) => {
                s.lexicon.busy.try_set(false);
                s.lexicon.locking.try_set(false);
                s.lexicon.phase.try_set(SyncPhase::Error);
                s.lexicon.message.try_set(format!("同步失败：{e}"));
                on_done();
                return;
            }
        };

        let Some((cur_token, cur_seq, cur_hw_rev, sync_avail)) = try_sync_snapshot(s) else {
            return;
        };
        let any_ok = outcomes.iter().any(|(_, r)| r.is_ok());
        let decision = reconcile_sync_completion(
            SyncOpKind::Clear,
            &req_token,
            &cur_token,
            req_seq,
            cur_seq,
            req_hw_rev,
            cur_hw_rev,
            sync_avail,
            any_ok,
        );
        if decision.discard_stale {
            return;
        }

        s.lexicon.busy.try_set(false);
        s.lexicon.locking.try_set(false);
        let mut lines = Vec::new();
        let mut all_ok = !outcomes.is_empty();
        let mut first_err = String::new();
        for (target, res) in outcomes {
            match res {
                Ok(r) => {
                    if target.ext.is_none() && decision.apply_vocab_ids {
                        let bound_ws = req_token
                            .workspace_ids
                            .get(&target.id)
                            .cloned()
                            .unwrap_or_default();
                        let tid = target.id.clone();
                        let v_ids = r.vocabulary_ids;
                        s.prefs.update(|p| {
                            p.set_bailian_vocab_binding_for(&tid, v_ids, bound_ws);
                        });
                    }
                    if !r.ok {
                        all_ok = false;
                        if first_err.is_empty() {
                            first_err = r.message.clone();
                        }
                    }
                    lines.push(SyncLine {
                        provider_id: target.id,
                        display_name: target.display_name,
                        ok: r.ok,
                        message: r.message,
                    });
                }
                Err(err) => {
                    all_ok = false;
                    if first_err.is_empty() {
                        first_err = err.clone();
                    }
                    lines.push(SyncLine {
                        provider_id: target.id,
                        display_name: target.display_name,
                        ok: false,
                        message: err,
                    });
                }
            }
        }
        s.lexicon.results.try_set(lines);
        if all_ok {
            s.lexicon.phase.try_set(SyncPhase::Done);
            s.lexicon.message.try_set("已清除供应商词表".into());
            s.message.try_set("清除云端词表完成".into());
        } else {
            s.lexicon.phase.try_set(SyncPhase::Error);
            s.lexicon.message.try_set("部分供应商同步失败".into());
            s.message.try_set(format!("清除云端词表失败：{first_err}"));
        }
        on_done();
        if decision.schedule_followup_push {
            schedule_push_internal(s, false);
        }
    });
}

pub fn apply_proposal_to_prefs(
    prefs: &mut crate::application::Preferences,
    proposal: &PersonaProposal,
) -> bool {
    let mut hotwords_changed = false;
    if !proposal.add_hotwords.is_empty() {
        let mut existing: std::collections::HashSet<String> = prefs
            .hotwords
            .iter()
            .map(|h| h.text.trim().to_lowercase())
            .collect();
        let mut added = Vec::new();
        for raw in &proposal.add_hotwords {
            let trimmed: String = raw.trim().chars().take(MAX_HOTWORD_CHARS).collect();
            if trimmed.is_empty() {
                continue;
            }
            if existing.insert(trimmed.to_lowercase()) {
                added.push(Hotword::new(trimmed));
            }
        }
        if !added.is_empty() {
            let mut merged = added;
            merged.append(&mut prefs.hotwords);
            prefs.hotwords = normalize_hotwords(merged);
            hotwords_changed = true;
        }
    }
    if let Some(tpl) = &proposal.context_template {
        let trimmed: String = tpl
            .trim()
            .chars()
            .take(MAX_CONTEXT_TEMPLATE_CHARS)
            .collect();
        if !trimmed.is_empty() {
            prefs.context = trimmed;
        }
    }
    if !proposal.add_replace_rules.is_empty() {
        let mut existing_finds: std::collections::HashSet<String> = prefs
            .rule_table
            .iter()
            .filter(|r| r.is_find_mode())
            .map(|r| r.find.trim().to_lowercase())
            .collect();
        let mut added_rules = Vec::new();
        for rule in &proposal.add_replace_rules {
            let find = rule.find.trim();
            if find.is_empty() || !existing_finds.insert(find.to_lowercase()) {
                continue;
            }
            added_rules.push(LocalRule {
                id: uuid::Uuid::new_v4().to_string(),
                enabled: true,
                name: String::new(),
                pattern: String::new(),
                flags: "gi".into(),
                replacement: rule.replacement.clone(),
                mode: "find".into(),
                find: find.to_owned(),
                ..Default::default()
            });
        }
        if !added_rules.is_empty() {
            prefs.rules = true;
            prefs.rule_table.extend(added_rules);
        }
    }
    hotwords_changed
}

fn add_hotwords_from_input(s: Studio, raw: &str) -> bool {
    if s.lexicon.locking.get_untracked() {
        return false;
    }
    let items: Vec<String> = raw
        .split(['\n', '，', ',', '、'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(MAX_HOTWORD_CHARS).collect())
        .collect();
    if items.is_empty() {
        return false;
    }
    let current_len = s.prefs.with_untracked(|p| p.hotwords.len());
    if current_len >= MAX_HOTWORDS {
        s.message.set(format!("热词最多 {MAX_HOTWORDS} 个"));
        return false;
    }
    let mut existing: std::collections::HashSet<String> = s.prefs.with_untracked(|p| {
        p.hotwords
            .iter()
            .map(|h| h.text.trim().to_lowercase())
            .collect()
    });
    let mut to_add = Vec::new();
    for item in items {
        if existing.insert(item.to_lowercase()) {
            to_add.push(Hotword::new(item));
        }
    }
    if to_add.is_empty() {
        s.message.set("该词已经在热词表中".into());
        return false;
    }
    let available = MAX_HOTWORDS.saturating_sub(current_len);
    let truncated = to_add.len() > available;
    to_add.truncate(available);
    s.prefs.update(|p| {
        let mut merged = to_add;
        merged.append(&mut p.hotwords);
        p.hotwords = normalize_hotwords(merged);
    });
    s.lexicon.bump_list();
    if truncated {
        s.message.set(format!("已达上限，最多保留 {MAX_HOTWORDS} 个热词"));
    }
    schedule_push(s);
    true
}

fn remove_hotword_at(s: Studio, index: usize) {
    if s.lexicon.locking.get_untracked() {
        return;
    }
    let mut removed = false;
    s.prefs.update(|p| {
        if index < p.hotwords.len() {
            p.hotwords.remove(index);
            removed = true;
        }
    });
    if removed {
        s.lexicon.bump_list();
        schedule_push(s);
    }
}

pub fn header_right(s: Studio) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .child(dynamic(move || {
            let sync_visible = has_bailian_sync(s)
                || (s.preview && !s.lexicon.results.with(Vec::is_empty));
            let phase = s.lexicon.phase.get();
            let msg = s.lexicon.message.get();
            if !sync_visible || phase == SyncPhase::Idle || msg.is_empty() {
                return view();
            }
            let color = if phase == SyncPhase::Error {
                t.err
            } else {
                t.subtle
            };
            view().child(line(msg, 12., color))
        }))
        .child(
            text(move || {
                s.prefs
                    .with(|p| format!("{} / {MAX_HOTWORDS}", p.hotwords.len()))
            })
            .font_family(FONT)
            .text_size(px(12.))
            .text_color(rgb(t.subtle)),
        )
}

fn proposal_banner(s: Studio) -> View {
    let t = theme();
    view().child(dynamic(move || {
        let Some(proposal) = s.lexicon.proposal.get() else {
            return view();
        };
        let p_apply = proposal.clone();
        let rules_preview = proposal
            .add_replace_rules
            .iter()
            .map(|r| format!("{} → {}", r.find, r.replacement))
            .collect::<Vec<_>>()
            .join("；");
        let words_preview = proposal.add_hotwords.join("、");
        let ctx_preview = proposal.context_template.clone().unwrap_or_default();

        view()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(t.soft_border))
            .bg(rgb(t.soft))
            .px(px(14.))
            .py(px(12.))
            .gap(px(8.))
            .child(
                view()
                    .flex_row()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(4.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(glyph(SPARKLES, t.accent, 14.))
                                    .child(
                                        line("收到外部 AI 的个性设定建议", 12., t.accent)
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .when(!proposal.summary.is_empty(), |v| {
                                v.child(raw_line(proposal.summary.clone(), 12., t.fg))
                            }),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .child(button("忽略", false, move || {
                                if !s.preview {
                                    if let Some(dir) = mcp::data_dir() {
                                        if let Err(err) = mcp::dismiss_proposal(&dir) {
                                            s.message.set(format!("忽略建议失败：{err}"));
                                            return;
                                        }
                                    }
                                }
                                s.lexicon.proposal.set(None);
                                s.bump_proposal_epoch();
                            }))
                            .child(
                                primary_face(action("应用建议", move || {
                                    if s.lexicon.locking.get_untracked() {
                                        return;
                                    }
                                    // 先清理磁盘提案文件，避免清理失败时重复弹出同一提案或吞掉错误。
                                    if !s.preview {
                                        if let Some(dir) = mcp::data_dir() {
                                            if let Err(err) = mcp::dismiss_proposal(&dir) {
                                                s.message.set(format!(
                                                    "应用建议失败：无法清理提案文件（{err}）"
                                                ));
                                                return;
                                            }
                                        }
                                    }
                                    let mut hotwords_changed = false;
                                    s.prefs.update(|prefs| {
                                        hotwords_changed = apply_proposal_to_prefs(prefs, &p_apply);
                                    });
                                    if hotwords_changed {
                                        s.lexicon.bump_list();
                                        schedule_push(s);
                                    }
                                    s.lexicon.proposal.set(None);
                                    s.bump_proposal_epoch();
                                    s.message.set("已应用外部 AI 的个性设定建议".into());
                                }))
                                .h(px(28.))
                                .disabled(move || s.lexicon.locking.get())
                                .child(glyph(CHECK, on_accent(), 13.))
                                .child(
                                    line("应用建议", 12., on_accent())
                                        .font_weight(FontWeight::MEDIUM),
                                ),
                            ),
                    ),
            )
            .when(
                !words_preview.is_empty() || !ctx_preview.is_empty() || !rules_preview.is_empty(),
                |v| {
                    v.child(
                        view()
                            .gap(px(4.))
                            .when(!words_preview.is_empty(), |v| {
                                v.child(line(format!("新增常用词：{words_preview}"), 12., t.muted))
                            })
                            .when(!ctx_preview.is_empty(), |v| {
                                v.child(line(format!("更新个人背景：{ctx_preview}"), 12., t.muted))
                            })
                            .when(!rules_preview.is_empty(), |v| {
                                v.child(line(format!("新增自动替换：{rules_preview}"), 12., t.muted))
                            }),
                    )
                },
            )
    }))
}

fn add_bar(s: Studio) -> View {
    let draft = signal(String::new());
    let locked = move || {
        s.lexicon.locking.get() || s.prefs.with(|p| p.hotwords.len() >= MAX_HOTWORDS)
    };
    let submit = move || {
        let raw = draft.get_untracked();
        if add_hotwords_from_input(s, &raw) {
            draft.set(String::new());
        }
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(
            editor(
                "新热词",
                "输入新热词，回车添加（人名、品牌名、专业术语）",
                30.,
                move || draft.get(),
                move |v| draft.set(v.to_owned()),
            )
            .flex_1()
            .max_length(MAX_HOTWORD_CHARS as u32)
            .readonly(locked)
            .on_submit(move |_: &str| submit()),
        )
        .child(
            button("+ 添加", true, submit)
                .h(px(30.))
                .disabled(move || locked() || draft.with(|v| v.trim().is_empty())),
        )
}

fn inline_weight_stepper(s: Studio, index: usize) -> View {
    let t = theme();
    let draft = signal(None::<String>);
    let read = move || {
        s.prefs.with(|p| {
            p.hotwords
                .get(index)
                .map_or(DEFAULT_HOTWORD_WEIGHT, |h| h.weight)
        })
    };
    let commit = move |delta: i32| {
        if s.lexicon.locking.get_untracked() {
            draft.set(None);
            return;
        }
        let base = draft
            .get_untracked()
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or_else(|| {
                s.prefs.with_untracked(|p| {
                    p.hotwords
                        .get(index)
                        .map_or(DEFAULT_HOTWORD_WEIGHT, |h| h.weight)
                })
            });
        let next = base
            .saturating_add(delta)
            .clamp(MIN_HOTWORD_WEIGHT, MAX_HOTWORD_WEIGHT);
        let mut changed = false;
        s.prefs.update(|p| {
            if let Some(item) = p.hotwords.get_mut(index) {
                if item.weight != next {
                    item.weight = next;
                    changed = true;
                }
            }
        });
        draft.set(None);
        if changed {
            schedule_push(s);
        }
    };

    view()
        .flex_row()
        .items_center()
        .justify_end()
        .w(px(72.))
        .h(px(28.))
        .gap(px(4.))
        .child(
            editor(
                &format!("第 {} 个热词的权重", index + 1),
                "",
                26.,
                move || draft.get().unwrap_or_else(|| read().to_string()),
                move |v| draft.set(Some(v.to_owned())),
            )
            .w(px(34.))
            .px(px(2.))
            .text_right()
            .text_size(px(13.))
            .bg(rgba(0))
            .border_color(rgba(0))
            .on_submit(move |_: &str| commit(0))
            .on_blur(move || {
                if draft.get_untracked().is_some() {
                    commit(0);
                }
            }),
        )
        .child(
            view()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .child(
                    action("增加权重", move || commit(1))
                        .w(px(18.))
                        .h(px(12.))
                        .px(px(0.))
                        .rounded(px(3.))
                        .focusable(false)
                        .hover(move |v| v.bg(rgb(t.soft)))
                        .child(glyph(UP, t.subtle, 11.)),
                )
                .child(
                    action("减少权重", move || commit(-1))
                        .w(px(18.))
                        .h(px(12.))
                        .px(px(0.))
                        .rounded(px(3.))
                        .focusable(false)
                        .hover(move |v| v.bg(rgb(t.soft)))
                        .child(glyph(DOWN_CHEV, t.subtle, 11.)),
                ),
        )
}

fn hotword_row(s: Studio, index: usize, initial_text: String) -> View {
    let t = theme();
    let draft = signal(initial_text);
    let hovered = signal(false);
    let focused = signal(false);

    let commit_text = move || {
        if s.lexicon.locking.get_untracked() {
            let current = s
                .prefs
                .with_untracked(|p| p.hotwords.get(index).map(|h| h.text.clone()))
                .unwrap_or_default();
            draft.set(current);
            return;
        }
        let raw = draft.get_untracked();
        let trimmed: String = raw.trim().chars().take(MAX_HOTWORD_CHARS).collect();
        let current = s
            .prefs
            .with_untracked(|p| p.hotwords.get(index).map(|h| h.text.clone()))
            .unwrap_or_default();
        if trimmed.is_empty() {
            draft.set(current);
            return;
        }
        if trimmed == current {
            draft.set(trimmed);
            return;
        }
        let lowered = trimmed.to_lowercase();
        let dup = s.prefs.with_untracked(|p| {
            p.hotwords
                .iter()
                .enumerate()
                .any(|(i, h)| i != index && h.text.trim().to_lowercase() == lowered)
        });
        if dup {
            draft.set(current);
            s.message.set("该词已经在热词表中".into());
            return;
        }
        s.prefs.update(|p| {
            if let Some(item) = p.hotwords.get_mut(index) {
                item.text = trimmed.clone();
            }
        });
        draft.set(trimmed);
        schedule_push(s);
    };

    view()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .h(px(40.))
        .px(px(8.))
        .border_b_1()
        .border_color(rgb(t.line))
        .transition_colors()
        .duration(duration(FAST))
        .hover(move |v| v.bg(t.hover_bg()))
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .border_b_1()
                .border_color(move || -> AdaptiveColor {
                    if focused.get() {
                        rgb(t.accent).into()
                    } else {
                        rgba(0).into()
                    }
                })
                .child(
                    editor(
                        &format!("第 {} 个热词", index + 1),
                        "热词",
                        28.,
                        move || draft.get(),
                        move |v| draft.set(v.to_owned()),
                    )
                    .w_full()
                    .px(px(0.))
                    .max_length(MAX_HOTWORD_CHARS as u32)
                    .text_size(px(13.))
                    .bg(rgba(0))
                    .border_color(rgba(0))
                    .on_focus(move || focused.set(true))
                    .on_submit(move |_: &str| commit_text())
                    .on_blur(move || {
                        focused.set(false);
                        commit_text();
                    }),
                ),
        )
        .child(
            view()
                .w(px(88.))
                .flex_row()
                .justify_end()
                .child(inline_weight_stepper(s, index)),
        )
        .child(
            view().w(px(32.)).flex_row().justify_end().child(
                crate::widgets::danger_icon_button("删除热词", TRASH, 14., move || {
                    remove_hotword_at(s, index)
                })
                .label(move || {
                    let word = draft.get();
                    let raw = if word.trim().is_empty() {
                        format!("删除热词 {}", index + 1)
                    } else {
                        format!("删除热词 {}", word.trim())
                    };
                    crate::i18n::t(&raw).into_owned()
                })
                .w(px(28.))
                .h(px(28.))
                .disabled(move || s.lexicon.locking.get())
                .opacity(move || {
                    if hovered.get() || focused.get() {
                        1.0_f32
                    } else {
                        0.0_f32
                    }
                })
                .focus_visible(|v| v.opacity(1.0)),
            ),
        )
}

fn provider_dropdown(s: Studio) -> View {
    let t = theme();
    let open = signal(false);
    let place_up = signal(false);
    let cursor = signal(None::<usize>);
    let anchor = element_ref();
    let close = move || {
        open.set(false);
        cursor.set(None);
    };
    let toggle = move || {
        if open.get_untracked() {
            close();
            return;
        }
        let providers = s.prefs.with_untracked(sync_providers_for);
        let sel = s.lexicon.selected_provider.get_untracked();
        cursor.set(providers.iter().position(|p| p.id == sel).or(Some(0)));
        open.set(true);
        spawn(async move {
            if let (Some(rect), Some(win)) = (
                anchor.measure().await,
                nsh_core::element::desktop::window_state(),
            ) {
                let below = (win.bounds.size.height.0
                    - (rect.page.y.0 + rect.frame.size.height.0)
                    - 16.)
                    .max(0.);
                let above = (rect.page.y.0 - 16.).max(0.);
                place_up.try_set(below < 180. && above > below);
            }
        });
    };
    let current_label = move || {
        let providers = s.prefs.with(sync_providers_for);
        let sel = s.lexicon.selected_provider.get();
        providers
            .iter()
            .find(|p| p.id == sel)
            .or_else(|| providers.first())
            .map(|p| p.display_name.clone())
            .unwrap_or_else(|| "阿里云百炼".into())
    };
    view()
        .child(
            action("云端词表所属的供应商", toggle)
                .element_ref(&anchor)
                .role(AccessibilityRole::Combobox)
                .accessibility_state(move || AccessibilityState {
                    expanded: Some(open.get()),
                    has_popup: true,
                    ..Default::default()
                })
                .on_key_down(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), "ArrowDown" | "ArrowUp") && !open.get_untracked() {
                        toggle();
                    }
                })
                .h(px(30.))
                .px(px(8.))
                .gap(px(6.))
                .child(
                    text(move || crate::i18n::t(&current_label()).into_owned())
                        .font_family(FONT)
                        .text_size(px(13.))
                        .text_color(rgb(t.fg)),
                )
                .child(
                    view()
                        .transition_transform()
                        .duration(duration(FAST))
                        .rotate(move || deg(if open.get() { 180. } else { 0. }))
                        .child(glyph(DOWN, t.muted, 13.)),
                ),
        )
        .child(dynamic(move || {
            if !open.get() || outgoing() {
                return view().into_element();
            }
            let providers = s.prefs.with(sync_providers_for);
            let sel = s.lexicon.selected_provider.get();
            let active_id = providers
                .iter()
                .find(|p| p.id == sel)
                .or_else(|| providers.first())
                .map(|p| p.id.clone())
                .unwrap_or_else(|| "bailian".into());
            let count = providers.len();
            let ids_enter: Vec<String> = providers.iter().map(|p| p.id.clone()).collect();
            for (key, forward) in [("down", true), ("up", false)] {
                on_key_with(
                    key,
                    KeyOptions {
                        when: nsh_core::keymap::When::NotEditing,
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| {
                        if !open.get_untracked() || count == 0 {
                            return;
                        }
                        cursor.update(|c| {
                            *c = Some(match (*c, forward) {
                                (None, true) => 0,
                                (None, false) => count - 1,
                                (Some(i), true) => (i + 1) % count,
                                (Some(i), false) => (i + count - 1) % count,
                            });
                        });
                    },
                );
            }
            on_key_with(
                "enter",
                KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    if !open.get_untracked() {
                        return;
                    }
                    if let Some(i) = cursor.get_untracked()
                        && let Some(id_val) = ids_enter.get(i)
                    {
                        s.lexicon.selected_provider.set(id_val.clone());
                        close();
                        anchor.focus();
                    }
                },
            );
            let up = place_up.get();
            overlay()
                .anchor(&anchor)
                .placement(if up { Placement::Top } else { Placement::Bottom })
                .align(Align::End)
                .offset(px(4.))
                .margin(px(8.))
                .min_w(px(148.))
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus();
                })
                .child(slide(
                    view()
                        .role(AccessibilityRole::Listbox)
                        .label(crate::i18n::t("云端词表所属的供应商").into_owned())
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .shadow(menu_shadow())
                        .p(px(4.))
                        .children(providers.into_iter().enumerate().map(move |(idx, item)| {
                            let is_active = item.id == active_id;
                            let id_click = item.id.clone();
                            action(&item.display_name, move || {
                                s.lexicon.selected_provider.set(id_click.clone());
                                close();
                                anchor.focus();
                            })
                            .role(AccessibilityRole::Option)
                            .accessibility_state(AccessibilityState {
                                selected: is_active,
                                ..Default::default()
                            })
                            .h(px(30.))
                            .px(px(8.))
                            .justify_between()
                            .gap(px(8.))
                            .bg(move || {
                                if is_active {
                                    rgb(t.soft)
                                } else if cursor.get() == Some(idx) {
                                    t.hover_bg()
                                } else {
                                    rgba(0)
                                }
                            })
                            .hover(move |v| v.bg(t.hover_bg()))
                            .child(line(
                                item.display_name,
                                13.,
                                if is_active { t.accent } else { t.fg },
                            ))
                            .when(is_active, |v| v.child(glyph(CHECK, t.accent, 14.)))
                        })),
                    if up { 4. } else { -4. },
                    true,
                    140.,
                ))
                .into_element()
        }))
}

fn clear_confirm_modal(s: Studio, open: Signal<bool>) -> View {
    let t = theme();
    let close = move || {
        if !s.lexicon.busy.get_untracked() {
            open.set(false);
        }
    };
    view().child(dynamic(move || {
        if !open.get() || outgoing() {
            return view().into_element();
        }
        let prev_focus = capture_focus_origin();
        let modal_overlay_ref = element_ref();
        restore_focus_on_unmount(modal_overlay_ref, prev_focus);
        let start = if reduce_motion() { 1. } else { 0. };
        let scrim = animated_value(start);
        let phase = animated_value(start);
        let scale = animated_value(0.975 + 0.025 * start);
        let offset = animated_value((1. - start) * 8.);
        if start < 1. {
            let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
            let _ = scrim.timing(1., duration(160.), ease);
            let _ = phase.timing(1., duration(180.), ease);
            let _ = scale.timing(1., duration(180.), ease);
            let _ = offset.timing(0., duration(180.), ease);
        }
        overlay()
            .element_ref(&modal_overlay_ref)
            .absolute()
            .inset(px(0.))
            .on_cancel(close)
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .bg(rgba(if dark() { 0x000000ad } else { 0x0f172a4d }))
                    .bind_opacity(&scrim)
                    .on_press(close),
            )
            .child(
                view()
                    .w_full()
                    .max_w(px(430.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bg(t.overlay_bg())
                    .when(t.glass, |v| v.backdrop_blur(px(12.)))
                    .shadow(menu_shadow())
                    .role(AccessibilityRole::AlertDialog)
                    .label(crate::i18n::t("清除云端词表").into_owned())
                    .bind_opacity(&phase)
                    .bind_scale(&scale)
                    .bind_translate_y(&offset)
                    .child(
                        view()
                            .px(px(20.))
                            .py(px(14.))
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .child(
                                line("清除云端词表", 15., t.fg).font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(view().px(px(20.)).py(px(16.)).child(line(
                        "将删除所有已启用供应商在云端保存的热词词表。上面的热词列表会保留，下次修改时会重新上传。",
                        13.,
                        t.subtle,
                    )))
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .items_center()
                            .gap(px(8.))
                            .px(px(20.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(rgb(t.line))
                            .child(
                                danger_hover_dynamic(
                                    "清除词表",
                                    move || {
                                        if s.lexicon.busy.get() {
                                            "正在清除…"
                                        } else {
                                            "清除词表"
                                        }
                                    },
                                    move || {
                                        clear_now(s, move || {
                                            open.try_set(false);
                                        });
                                    },
                                )
                                .h(px(26.))
                                .disabled(move || s.lexicon.busy.get()),
                            )
                            .child(
                                cancel_primary_button("取消", !s.preview, close)
                                    .h(px(26.))
                                    .disabled(move || s.lexicon.busy.get()),
                            ),
                    ),
            )
            .into_element()
    }))
}

pub fn hotwords_tab(s: Studio) -> View {
    s.lexicon.refresh_proposal(s.preview);
    let t = theme();
    let clear_open = signal(
        s.preview && std::env::args().nth(11).as_deref() == Some("hotwordsclear"),
    );
    let initial_epoch = s.lexicon.binding_epoch.get_untracked();
    effect(move || {
        if s.lexicon.binding_epoch.get() != initial_epoch {
            clear_open.try_set(false);
        }
    });

    view()
        .gap(px(12.))
        .child(proposal_banner(s))
        .child(add_bar(s))
        .child(
            view()
                .border_t_1()
                .border_color(rgb(t.line))
                .child(dynamic(move || {
                    let _rev = s.lexicon.list_rev.get();
                    let snapshot = s.prefs.with_untracked(|p| p.hotwords.clone());
                    if snapshot.is_empty() {
                        return view()
                            .items_center()
                            .py(px(40.))
                            .border_b_1()
                            .border_color(rgb(t.line))
                            .child(line(
                                "还没有热词，在上方输入常用人名、品牌名或术语即可添加。",
                                12.,
                                t.subtle,
                            ));
                    }
                    view()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(12.))
                                .h(px(32.))
                                .px(px(8.))
                                .border_b_1()
                                .border_color(rgb(t.line))
                                .child(
                                    line("词语", 11.5, t.subtle)
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex_1(),
                                )
                                .child(
                                    view().w(px(88.)).flex_row().justify_end().pr(px(4.)).child(
                                        line("权重", 11.5, t.subtle)
                                            .font_weight(FontWeight::MEDIUM)
                                            .tooltip(tip("数值越高，发音相近时越优先识别成这个词。部分识别服务不支持此设置。")),
                                    ),
                                )
                                .child(view().w(px(32.))),
                        )
                        .child(
                            scroll().max_h(px(416.)).child(
                                view().children(
                                    snapshot
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, item)| hotword_row(s, i, item.text)),
                                ),
                            ),
                        )
                })),
        )
        .child(when(
            move || has_bailian_sync(s),
            move || {
                view()
                    .child(group("供应商同步").tooltip(tip("需要云端热词表的服务会自动同步，你无需手动上传。")))
                    .child(
                        row(
                            "云端词表",
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(provider_dropdown(s))
                                .child(
                                    action("获取", move || pull_now(s))
                                        .h(px(28.))
                                        .px(px(8.))
                                        .gap(px(5.))
                                        .disabled(move || s.lexicon.busy.get())
                                        .child(glyph(DOWNLOAD, t.muted, 14.))
                                        .child(line("获取", 12.5, t.muted)),
                                )
                                .child(
                                    danger_text_button("清除", move || clear_open.set(true))
                                        .h(px(28.))
                                        .disabled(move || s.lexicon.busy.get()),
                                ),
                        )
                        .tooltip(tip("获取会用云端词表替换当前热词列表，上下文模板不受影响。")),
                    )
                    .child(dynamic(move || {
                        let lines = s.lexicon.results.get();
                        if lines.is_empty() {
                            return view();
                        }
                        view().py(px(6.)).gap(px(4.)).children(lines.into_iter().map(
                            |item| {
                                let sep = if crate::i18n::current() == crate::i18n::Locale::En {
                                    ": "
                                } else {
                                    "："
                                };
                                raw_line(
                                    format!(
                                        "{}{sep}{}",
                                        crate::i18n::t(&item.display_name),
                                        crate::i18n::t(&item.message)
                                    ),
                                    12.,
                                    if item.ok { t.subtle } else { t.err },
                                )
                            },
                        ))
                    }))
            },
        ))
        .child(clear_confirm_modal(s, clear_open))
}

pub fn context_tab(s: Studio) -> View {
    let t = theme();
    let tpl_ref = element_ref();
    let preview = computed(move || s.prefs.with(|p| p.render_context_preview()));
    let can_insert = move || {
        s.prefs.with(|p| {
            p.context.chars().count() + HOTWORDS_PLACEHOLDER.len() <= MAX_CONTEXT_TEMPLATE_CHARS
        })
    };

    view()
        .gap(px(20.))
        .child(
            view()
                .gap(px(10.))
                .child(crate::search::mark(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            line("模板", 12., t.muted)
                                .font_weight(FontWeight::MEDIUM)
                                .tooltip(tip("在这里写下录音中可能出现的人名、术语和背景信息，帮助支持此功能的模型识别。请写出具体人名或术语，只有笼统描述无法帮助纠正这些词。留空则不使用；点击“插入热词”可带上热词表。")),
                        )
                        .child(
                            button("插入热词", false, move || {
                                if !untracked(can_insert) {
                                    s.message.set(format!(
                                        "上下文模板已接近 {MAX_CONTEXT_TEMPLATE_CHARS} 字符上限"
                                    ));
                                    return;
                                }
                                tpl_ref.focus();
                                tpl_ref.insert_text(HOTWORDS_PLACEHOLDER);
                            })
                            .disabled(move || !can_insert()),
                        ),
                    "模板",
                ))
                .child(
                    editor(
                        "上下文模板",
                        "例如：\n本次录音涉及以下术语：{{hotwords}}。内容为一场关于语音识别的技术分享。",
                        176.,
                        move || s.prefs.with(|p| p.context.clone()),
                        move |v| {
                            let next: String = v.chars().take(MAX_CONTEXT_TEMPLATE_CHARS).collect();
                            s.prefs.update(|p| p.context = next);
                        },
                    )
                    .element_ref(&tpl_ref)
                    .max_length(MAX_CONTEXT_TEMPLATE_CHARS as u32),
                ),
        )
        .child(
            view()
                .gap(px(10.))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            line("发送内容预览", 12., t.muted)
                                .font_weight(FontWeight::MEDIUM)
                                .tooltip(tip("这里是识别时会使用的背景文字，最多保留 400 个字符。")),
                        )
                        .child(
                            text(move || {
                                crate::i18n::t(&format!(
                                    "{} / {MAX_CONTEXT_CHARS} 字符",
                                    preview.with(|v| v.chars().count())
                                ))
                                .into_owned()
                            })
                            .font_family(FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.subtle)),
                        ),
                )
                .child(scroll().max_h(px(240.)).child(dynamic(move || {
                    let rendered = preview.get();
                    if rendered.is_empty() {
                        line("（未填写，识别时不使用背景文字）", 12.5, t.subtle)
                    } else {
                        text(rendered)
                            .font_family(MONO_FONT)
                            .text_size(px(12.5))
                            .line_height(nsh_core::LineHeight::Multiple(1.55))
                            .text_color(rgb(t.muted))
                    }
                }))),
        )
}

fn simple_hotwords_tab(s: Studio) -> View {
    let t = theme();
    view()
        .gap(px(12.))
        .child(add_bar(s))
        .child(dynamic(move || {
            let _rev = s.lexicon.list_rev.get();
            let snapshot = s.prefs.with_untracked(|p| p.hotwords.clone());
            if snapshot.is_empty() {
                return view()
                    .items_center()
                    .py(px(28.))
                    .child(line(
                        "还没有常用词，输入人名、产品名或专有名词后按回车添加。",
                        12.5,
                        t.subtle,
                    ));
            }
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.))
                .children(snapshot.into_iter().enumerate().map(|(idx, item)| {
                    let word = item.text;
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(t.line))
                        .bg(t.surface_bg())
                        .pl(px(8.))
                        .pr(px(4.))
                        .py(px(3.))
                        .child(raw_line(word.clone(), 12.5, t.fg))
                        .child(
                            action(&format!("删除 {word}"), move || {
                                remove_hotword_at(s, idx);
                            })
                            .disabled(move || s.lexicon.locking.get())
                            .w(px(18.))
                            .h(px(18.))
                            .px(px(0.))
                            .rounded(px(4.))
                            .child(glyph(CLOSE, t.subtle, 11.)),
                        )
                }))
        }))
        .child(
            line(
                "添加常用人名、公司名或专业术语后，语音识别与润色会优先按这些词输出；如需权重调节或云端词表管理，可在专业模式「词库」中查看。",
                12.,
                t.subtle,
            )
            .line_height(nsh_core::LineHeight::Multiple(1.5)),
        )
}

pub fn persona_modal(s: Studio) -> View {
    s.lexicon.refresh_proposal(s.preview);
    let t = theme();
    let tab = signal(usize::from(
        s.preview && std::env::args().nth(11).as_deref() == Some("personabg"),
    ));

    view()
        .flex_1()
        .min_h(px(0.))
        .child(
            view()
                .flex_none()
                .border_b_1()
                .border_color(rgb(t.line))
                .px(px(20.))
                .py(px(12.))
                .gap(px(10.))
                .child(proposal_banner(s))
                .child(
                    segments(
                        &["常用词", "个人背景"],
                        move || tab.get(),
                        move |i| tab.set(i),
                    )
                    .w_full(),
                ),
        )
        .child(dynamic(move || {
            if tab.get() == 0 {
                scroll()
                    .flex_1()
                    .min_h(px(0.))
                    .child(view().px(px(20.)).py(px(16.)).child(simple_hotwords_tab(s)))
                    .into_element()
            } else {
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(20.))
                    .py(px(16.))
                    .gap(px(12.))
                    .child(line(
                        "用一两句话介绍你的职业、常用工具或表达习惯，润色模型会更准确地理解同音词与专业语境。",
                        12.,
                        t.muted,
                    ))
                    .child(
                        editor(
                            "个人背景",
                            "例如：我做桌面软件开发和视频剪辑，平时经常聊 Rust、React、达芬奇，输出希望简洁直接。",
                            164.,
                            move || s.prefs.with(|p| p.context.clone()),
                            move |v| {
                                let existing_len =
                                    s.prefs.with_untracked(|p| p.context.chars().count());
                                let cap = MAX_CONTEXT_CHARS
                                    .max(existing_len)
                                    .min(MAX_CONTEXT_TEMPLATE_CHARS);
                                let next: String = v.chars().take(cap).collect();
                                s.prefs.update(|p| p.context = next);
                            },
                        )
                        .max_length(MAX_CONTEXT_TEMPLATE_CHARS as u32),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(line("留空则不使用背景说明", 12., t.subtle))
                            .child(dynamic(move || {
                                let len = s.prefs.with(|p| p.context.chars().count());
                                line(
                                    format!("{len} / {MAX_CONTEXT_CHARS}"),
                                    12.,
                                    if len > MAX_CONTEXT_CHARS {
                                        t.warn
                                    } else {
                                        t.subtle
                                    },
                                )
                            })),
                    )
                    .into_element()
            }
        }))
}

/// 紧凑/单栏页内联词库视图（用于窄窗 `<720px` 与单栏词库页，避免弹窗套三层标签与双倍留白）。
pub fn compact_view(s: Studio) -> View {
    s.lexicon.refresh_proposal(s.preview);
    let t = theme();
    let preview = computed(move || s.prefs.with(|p| p.render_context_preview()));

    view()
        .gap(px(12.))
        .child(proposal_banner(s))
        .child(group("常用词").pt(px(4.)))
        .child(add_bar(s))
        .child(dynamic(move || {
            let _rev = s.lexicon.list_rev.get();
            let words = s.prefs.with(|p| p.hotwords.clone());
            if words.is_empty() {
                return view().items_center().py(px(20.)).child(line(
                    "还没有常用词，输入容易听错的人名、品牌名或术语后回车即可添加。",
                    12.,
                    t.subtle,
                ));
            }
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.))
                .children(words.into_iter().enumerate().map(|(i, item)| {
                    let term = item.text;
                    let del_label = format!("删除 {term}");
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.line))
                        .bg(t.surface_bg())
                        .pl(px(10.))
                        .pr(px(4.))
                        .py(px(4.))
                        .child(raw_line(term, 12., t.fg))
                        .child(
                            action(&del_label, move || remove_hotword_at(s, i))
                                .w(px(18.))
                                .h(px(18.))
                                .px(px(0.))
                                .rounded(px(4.))
                                .disabled(move || s.lexicon.locking.get())
                                .child(glyph(CLOSE, t.faint, 11.)),
                        )
                }))
        }))
        .child(group("上下文"))
        .child(
            editor(
                "上下文模板",
                "例如：我做桌面软件开发和视频剪辑，平时经常聊 Rust、React、达芬奇，输出希望简洁直接。",
                128.,
                move || s.prefs.with(|p| p.context.clone()),
                move |v| {
                    let next: String = v.chars().take(MAX_CONTEXT_TEMPLATE_CHARS).collect();
                    s.prefs.update(|p| p.context = next);
                },
            )
            .max_length(MAX_CONTEXT_TEMPLATE_CHARS as u32),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(line("发送内容预览上限", 12., t.subtle))
                .child(
                    text(move || {
                        crate::i18n::t(&format!(
                            "{} / {MAX_CONTEXT_CHARS} 字符",
                            preview.with(|v| v.chars().count())
                        ))
                        .into_owned()
                    })
                    .font_family(FONT)
                    .text_size(px(12.))
                    .text_color(rgb(t.subtle)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::Preferences;
    use crate::mcp::ProposedReplaceRule;

    #[test]
    fn applying_persona_proposal_merges_hotwords_context_and_rules_without_duplicates() {
        let mut prefs = Preferences::default();
        prefs.hotwords = vec![Hotword {
            text: "Antigravity".into(),
            weight: 5,
        }];
        prefs.rule_table = vec![LocalRule {
            id: "r1".into(),
            enabled: true,
            mode: "find".into(),
            find: "克劳德".into(),
            replacement: "Claude".into(),
            ..Default::default()
        }];
        let proposal = PersonaProposal {
            id: "p1".into(),
            created_at: 1,
            source: "mcp".into(),
            summary: "测试建议".into(),
            add_hotwords: vec!["antigravity".into(), "Qwen".into(), "说吧".into()],
            context_template: Some("日常聊 {{hotwords}}".into()),
            add_replace_rules: vec![
                ProposedReplaceRule {
                    find: "克劳德".into(),
                    replacement: "Claude".into(),
                },
                ProposedReplaceRule {
                    find: "千问".into(),
                    replacement: "Qwen".into(),
                },
            ],
        };
        let changed = apply_proposal_to_prefs(&mut prefs, &proposal);
        assert!(changed);
        assert_eq!(prefs.hotwords.len(), 3);
        assert_eq!(prefs.hotwords[0].text, "Qwen");
        assert_eq!(prefs.hotwords[1].text, "说吧");
        assert_eq!(prefs.hotwords[2].text, "Antigravity");
        assert_eq!(prefs.hotwords[2].weight, 5);
        assert_eq!(prefs.context, "日常聊 {{hotwords}}");
        assert!(prefs.rules);
        assert_eq!(prefs.rule_table.len(), 2);
        assert_eq!(prefs.rule_table[1].find, "千问");
        assert_eq!(prefs.rule_table[1].replacement, "Qwen");
    }

    #[test]
    fn hotword_sync_discards_stale_responses_and_preserves_inflight_edits() {
        let mut ws_a = std::collections::BTreeMap::new();
        ws_a.insert("bailian".into(), "ws-1".into());
        let tok_a = SyncContextToken {
            workspace_ids: ws_a,
            binding_epoch: 1,
        };

        // 1. 同步途中换 Key / 重置数据（binding_epoch 递增）：晚到的旧 Push / Pull / Clear 一律丢弃，绝不写回新配置。
        let tok_new_key = SyncContextToken {
            binding_epoch: 2,
            ..tok_a.clone()
        };
        for op in [SyncOpKind::Push, SyncOpKind::Pull, SyncOpKind::Clear] {
            let d = reconcile_sync_completion(op, &tok_a, &tok_new_key, 1, 1, 10, 10, true, true);
            assert!(d.discard_stale);
            assert!(!d.apply_vocab_ids);
            assert!(!d.apply_pulled_hotwords);
            assert!(!d.schedule_followup_push);
        }

        // 2. 同步途中修改 workspaceId 或切到本地模式/正在重置：晚到结果必须丢弃。
        let mut ws_b = std::collections::BTreeMap::new();
        ws_b.insert("bailian".into(), "ws-2".into());
        let tok_new_ws = SyncContextToken {
            workspace_ids: ws_b,
            ..tok_a.clone()
        };
        assert!(
            reconcile_sync_completion(
                SyncOpKind::Push,
                &tok_a,
                &tok_new_ws,
                1,
                1,
                10,
                10,
                true,
                true
            )
            .discard_stale
        );
        assert!(
            reconcile_sync_completion(SyncOpKind::Push, &tok_a, &tok_a, 1, 1, 10, 10, false, true)
                .discard_stale
        );

        // 3. 并发重叠：旧请求 seq=1 在新请求 seq=2 发起后才返回，必须按 seq 丢弃。
        assert!(
            reconcile_sync_completion(SyncOpKind::Push, &tok_a, &tok_a, 1, 2, 10, 10, true, true)
                .discard_stale
        );

        // 4. 同一绑定下，Push 期间用户再次修改热词（hotwords_rev 10 -> 11）：保存有效 ID 且触发补发同步，不丢最后一次编辑。
        let d_push =
            reconcile_sync_completion(SyncOpKind::Push, &tok_a, &tok_a, 3, 3, 10, 11, true, true);
        assert!(!d_push.discard_stale);
        assert!(d_push.apply_vocab_ids);
        assert!(d_push.schedule_followup_push);

        // 5. Pull 期间本地热词被修改：绝不用旧云端热词覆盖用户最新编辑，同时安排补推。
        let d_pull =
            reconcile_sync_completion(SyncOpKind::Pull, &tok_a, &tok_a, 4, 4, 10, 11, true, true);
        assert!(!d_pull.discard_stale);
        assert!(d_pull.apply_vocab_ids);
        assert!(!d_pull.apply_pulled_hotwords);
        assert!(d_pull.schedule_followup_push);

        // 6. 正式版与测试版各自隔离百炼词表前缀，不同业务空间的旧词表 ID 自动失效；非 ASCII 业务空间被拒绝。
        let mut p = Preferences::default();
        p.bailian_vocab_ids.insert(
            "fun-asr-realtime-2026-02-28".into(),
            "vocab-deskhwrl-prod".into(),
        );
        p.bailian_vocab_ids
            .insert("fun-asr".into(), "vocab-nshbhwfa-beta1".into());
        let eff = p.effective_bailian_vocab_ids();
        if crate::identity::IS_BETA {
            assert!(!eff.contains_key("fun-asr-realtime-2026-02-28"));
            assert_eq!(
                eff.get("fun-asr").map(String::as_str),
                Some("vocab-nshbhwfa-beta1")
            );
        } else {
            assert_eq!(
                eff.get("fun-asr-realtime-2026-02-28").map(String::as_str),
                Some("vocab-deskhwrl-prod")
            );
            assert!(!eff.contains_key("fun-asr"));
        }
        let prod_only = sayit_sdk_host::host::filter_bailian_vocab_ids(
            sayit_sdk_host::host::PRODUCT_ID_PRODUCTION,
            &p.bailian_vocab_ids,
        );
        assert_eq!(
            prod_only
                .get("fun-asr-realtime-2026-02-28")
                .map(String::as_str),
            Some("vocab-deskhwrl-prod")
        );
        assert!(!prod_only.contains_key("fun-asr"));
        let beta_only = sayit_sdk_host::host::filter_bailian_vocab_ids(
            sayit_sdk_host::host::PRODUCT_ID_NSH_BETA,
            &p.bailian_vocab_ids,
        );
        assert!(!beta_only.contains_key("fun-asr-realtime-2026-02-28"));
        assert_eq!(
            beta_only.get("fun-asr").map(String::as_str),
            Some("vocab-nshbhwfa-beta1")
        );

        p.provider_config
            .entry("bailian".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("默认空间"));
        assert_eq!(p.bailian_workspace_id(), None);
        assert_eq!(p.bailian_workspace_id_for("bailian"), None);

        // 非 ASCII 或含空格的 workspaceId 在 collect_bailian_workspaces 与 effective_bailian_vocab_ids 间口径一致
        p.provider_config
            .entry("bailian".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws 1"));
        assert_eq!(p.bailian_workspace_id(), None);
        assert_eq!(p.bailian_workspace_id_for("bailian"), None);
        let workspaces = collect_bailian_workspaces(&p);
        let bound_ws = workspaces.get("bailian").cloned().unwrap_or_default();
        assert_eq!(bound_ws, "");
        let valid_id = if crate::identity::IS_BETA {
            "vocab-nshbhwfa-sync"
        } else {
            "vocab-deskhwrl-sync"
        };
        p.set_bailian_vocab_binding_for(
            "bailian",
            std::collections::BTreeMap::from([(
                "fun-asr-realtime-2026-02-28".into(),
                valid_id.into(),
            )]),
            bound_ws,
        );
        assert_eq!(
            p.effective_bailian_vocab_ids_for("bailian")
                .get("fun-asr-realtime-2026-02-28")
                .map(String::as_str),
            Some(valid_id)
        );

        // 自定义百炼实例同样过滤非法 workspaceId
        p.provider_config
            .entry("llm-bailian-work".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws 空格"));
        assert_eq!(p.bailian_workspace_id_for("llm-bailian-work"), None);

        // 切换为合法 workspaceId 后旧空间的测试版词表绑定自动失效。
        p.provider_config
            .entry("bailian".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws-new"));
        assert_eq!(p.bailian_workspace_id(), Some("ws-new"));
        assert_eq!(p.bailian_workspace_id_for("bailian"), Some("ws-new"));
        assert!(p.effective_bailian_vocab_ids().is_empty());
    }

    #[test]
    fn sync_providers_includes_custom_bailian_instances_with_saved_keys() {
        use crate::application::CustomProvider;

        let mut p = Preferences {
            execution: ExecutionMode::Custom,
            ..Default::default()
        };
        p.custom_providers.push(CustomProvider {
            id: "llm-bailian-work".into(),
            kind: "llm:bailian".into(),
            display_name: "百炼企业账号".into(),
            ..Default::default()
        });
        p.custom_providers.push(CustomProvider {
            id: "llm-bailian-nokey".into(),
            kind: "llm:bailian".into(),
            display_name: "百炼未配置".into(),
            ..Default::default()
        });
        p.custom_providers.push(CustomProvider {
            id: "llm-deepseek-1".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek".into(),
            ..Default::default()
        });
        p.asr_keys.insert("llm-bailian-work".into());
        p.asr_keys.insert("llm-deepseek-1".into());

        let providers = sync_providers_for(&p);
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "llm-bailian-work");
        assert_eq!(providers[0].display_name, "百炼企业账号");

        p.asr_keys.insert("bailian".into());
        let both = sync_providers_for(&p);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].id, "bailian");
        assert_eq!(both[1].id, "llm-bailian-work");

        p.execution = ExecutionMode::Local;
        assert!(sync_providers_for(&p).is_empty());
    }

    #[test]
    fn build_customization_provider_config_reads_live_workspace_id_and_custom_endpoint() {
        use crate::application::CustomProvider;

        let mut p = Preferences::default();
        p.provider_config
            .entry("bailian".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws-live-42"));
        let builtin = build_customization_provider_config(&p, "bailian");
        assert_eq!(
            builtin.get("workspaceId").and_then(|v| v.as_str()),
            Some("ws-live-42")
        );

        p.custom_providers.push(CustomProvider {
            id: "llm-bailian-work".into(),
            kind: "llm:bailian".into(),
            display_name: "百炼企业".into(),
            endpoint: "https://proxy.example.com/compatible-mode/v1".into(),
            ..Default::default()
        });
        p.provider_config
            .entry("llm-bailian-work".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws-corp"));
        let custom = build_customization_provider_config(&p, "llm-bailian-work");
        assert_eq!(
            custom.get("workspaceId").and_then(|v| v.as_str()),
            Some("ws-corp")
        );
        assert_eq!(
            custom.get("kind").and_then(|v| v.as_str()),
            Some("llm:bailian")
        );
        assert_eq!(
            custom.get("adapter").and_then(|v| v.as_str()),
            Some("bailian")
        );
        assert_eq!(
            custom.get("endpoint").and_then(|v| v.as_str()),
            Some("https://proxy.example.com/compatible-mode/v1")
        );
    }

    #[test]
    fn hidden_builtin_bailian_is_excluded_and_custom_bailian_vocab_ids_stay_isolated() {
        use crate::application::CustomProvider;

        let mut p = Preferences {
            execution: ExecutionMode::Custom,
            ..Default::default()
        };
        p.asr_keys.insert("bailian".into());
        p.hidden_builtin_providers.push("bailian".into());
        p.custom_providers.push(CustomProvider {
            id: "llm-bailian-work".into(),
            kind: "llm:bailian".into(),
            display_name: "百炼企业".into(),
            ..Default::default()
        });
        p.asr_keys.insert("llm-bailian-work".into());

        // 隐藏内置百炼后不再参与同步，仅保留自定义百炼实例
        let providers = sync_providers_for(&p);
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "llm-bailian-work");

        // 内置与自定义百炼词表 ID 严格独立存储与读取
        let vocab_prefix = if crate::identity::IS_BETA {
            "vocab-nshbhwfa"
        } else {
            "vocab-deskhwfa"
        };
        let builtin_vid = format!("{vocab_prefix}-builtin");
        let custom_vid = format!("{vocab_prefix}-custom");
        p.set_bailian_vocab_binding_for(
            "bailian",
            std::collections::BTreeMap::from([("fun-asr".into(), builtin_vid.clone())]),
            "".into(),
        );
        p.set_bailian_vocab_binding_for(
            "llm-bailian-work",
            std::collections::BTreeMap::from([("fun-asr".into(), custom_vid.clone())]),
            "ws-work".into(),
        );
        // workspaceId 尚未设为 ws-work 时自定义词表不生效
        assert!(p.effective_bailian_vocab_ids_for("llm-bailian-work").is_empty());

        p.provider_config
            .entry("llm-bailian-work".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws-work"));
        assert_eq!(
            p.effective_bailian_vocab_ids_for("llm-bailian-work").get("fun-asr"),
            Some(&custom_vid)
        );
        assert_eq!(
            p.effective_bailian_vocab_ids_for("bailian").get("fun-asr"),
            Some(&builtin_vid)
        );

        // 清除自定义百炼词表绑定不影响内置百炼
        p.clear_bailian_vocab_binding_for("llm-bailian-work");
        assert!(p.effective_bailian_vocab_ids_for("llm-bailian-work").is_empty());
        assert_eq!(
            p.effective_bailian_vocab_ids_for("bailian").get("fun-asr"),
            Some(&builtin_vid)
        );
    }
}
