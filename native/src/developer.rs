use super::*;
use engine::{Source, Stage, Task};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

fn directory() -> Option<std::path::PathBuf> {
    crate::settings_ext::effective_data_dir().map(|d| d.join("dev-traces"))
}

fn runs_file() -> Option<std::path::PathBuf> {
    directory().map(|d| d.join("runs.json"))
}

fn trial_source(task: Page, _visible: Page, _external: bool) -> bool {
    task == Page::Dictation
}

#[cfg(test)]
#[test]
fn capture_accepts_global_and_trial_dictation() {
    assert!(trial_source(Page::Dictation, Page::Dictation, false));
    assert!(trial_source(Page::Dictation, Page::Settings, false));
    assert!(trial_source(Page::Dictation, Page::Dictation, true));
    assert!(!trial_source(Page::Captions, Page::Captions, false));
}

fn audio_enabled_file() -> Option<std::path::PathBuf> {
    directory().map(|d| d.join("audio").join("enabled"))
}

pub(crate) fn load_audio_enabled() -> bool {
    audio_enabled_file().is_some_and(|p| p.exists())
}

pub(crate) fn load_dev_audio_enabled() -> bool {
    load_audio_enabled()
}

fn persist_audio_enabled(enabled: bool) {
    let Some(path) = audio_enabled_file() else {
        return;
    };
    let Ok(_guard) = crate::settings_ext::try_enter_data_write() else {
        return;
    };
    if enabled {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, b"on\n");
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn training_samples_off_file() -> Option<std::path::PathBuf> {
    directory().map(|d| d.join("training-samples.off"))
}

pub(crate) fn load_training_samples_enabled() -> bool {
    training_samples_off_file().is_some_and(|p| !p.exists())
}

fn persist_training_samples_enabled(enabled: bool) {
    let Some(path) = training_samples_off_file() else {
        return;
    };
    let Ok(_guard) = crate::settings_ext::try_enter_data_write() else {
        return;
    };
    if enabled {
        let _ = std::fs::remove_file(path);
    } else {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, b"off\n");
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_loopback_host(host: &str, expected_port: u16) -> bool {
    let trimmed = host.trim().to_ascii_lowercase();
    let expected = expected_port.to_string();
    if let Some(rest) = trimmed.strip_prefix('[') {
        return rest.split_once(']').is_some_and(|(h, tail)| {
            h == "::1" && tail.strip_prefix(':') == Some(expected.as_str())
        });
    }
    matches!(
        trimmed.split_once(':'),
        Some((h, p)) if matches!(h, "127.0.0.1" | "localhost") && p == expected
    )
}

fn new_run_id() -> (String, u64) {
    let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
    let suffix = &uuid::Uuid::new_v4().simple().to_string()[..8];
    (format!("{now_ms}-{suffix}"), now_ms)
}

fn api_kind(kind: &str) -> &'static str {
    match kind {
        "听写" | "dictation" => "dictation",
        "智能测试" | "智能处理测试" | "smart-test" => "smart-test",
        "模型测速" | "本地模型对比" | "model-bench" => "model-bench",
        "助手" | "assistant" => "assistant",
        _ => "dictation",
    }
}

fn api_outcome(outcome: &str) -> &'static str {
    match outcome {
        "成功" | "succeeded" => "succeeded",
        "失败" | "failed" => "failed",
        "已取消" | "cancelled" => "cancelled",
        "未结束" | "abandoned" => "abandoned",
        _ => "failed",
    }
}

fn run_api_id(r: &Run) -> String {
    if !r.run_id.is_empty() {
        r.run_id.clone()
    } else {
        r.id.to_string()
    }
}

fn build_run_llm_calls(r: &Run) -> Vec<serde_json::Value> {
    if !r.llm_calls.is_empty() {
        return r.llm_calls.clone();
    }
    if r.model.is_empty() && r.provider.is_empty() {
        return Vec::new();
    }
    let duration_ms = r
        .phases
        .iter()
        .find(|(name, _)| name == Stage::Process.status() || name == "actual")
        .map(|(_, d)| *d);
    vec![serde_json::json!({
        "scope": if api_kind(&r.kind) == "dictation" { "smart-text" } else { api_kind(&r.kind) },
        "variant": if r.variant.is_empty() { "actual" } else { r.variant.as_str() },
        "providerId": (!r.provider.is_empty()).then_some(r.provider.as_str()),
        "modelId": (!r.model.is_empty()).then_some(r.model.as_str()),
        "reasoning": (!r.reasoning.is_empty()).then_some(r.reasoning.as_str()),
        "temperature": r.temperature,
        "durationMs": duration_ms,
        "firstTokenMs": r.first_token_ms,
        "firstVisibleMs": r.first_visible_ms,
        "usage": {
            "promptTokens": r.prompt_tokens,
            "completionTokens": r.completion_tokens,
        },
        "inputChars": r.input_chars,
        "outputChars": r.output_chars,
        "systemPrompt": r.system_prompt,
        "userPrompt": r.user_prompt,
        "outputText": r.output_text,
    })]
}

fn run_to_api_record(r: &Run) -> serde_json::Value {
    let conn_ms = match (r.fresh_ms, r.reused_ms) {
        (Some(f), Some(re)) if re < f => Some(f - re),
        _ => None,
    };
    let bottleneck = r
        .phases
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "准备录音" | "录音" | "准备模型"))
        .max_by_key(|(_, d)| *d)
        .map(|(name, _)| name.as_str());
    let summary = r
        .hints
        .first()
        .cloned()
        .unwrap_or_else(|| format!("{}{}，总耗时 {}", r.kind, r.outcome, ms(r.total)));
    serde_json::json!({
        "id": run_api_id(r),
        "numericId": r.id,
        "kind": api_kind(&r.kind),
        "startedAtMs": r.started_at_ms,
        "time": r.time,
        "outcome": api_outcome(&r.outcome),
        "sensitive": r.sensitive,
        "overlapped": r.overlapped,
        "totalMs": r.total,
        "waitMs": r.wait,
        "phases": r.phases.iter().map(|(n, d)| serde_json::json!({ "name": n, "durationMs": d })).collect::<Vec<_>>(),
        "timeline": r.timeline,
        "llm": build_run_llm_calls(r),
        "connection": (r.fresh_ms.is_some() || r.reused_ms.is_some()).then(|| serde_json::json!({
            "freshMs": r.fresh_ms,
            "reusedMs": r.reused_ms,
            "connectionMs": conn_ms,
        })),
        "analysis": {
            "bottleneck": bottleneck,
            "summary": summary,
            "hints": r.hints,
        },
        "rawText": r.raw_text,
        "appName": r.app_name,
        "activeAppContext": r.active_app_context,
        "providerId": (!r.provider.is_empty()).then_some(r.provider.as_str()),
        "modelId": (!r.model.is_empty()).then_some(r.model.as_str()),
    })
}

fn read_runs_from_disk_and_mem(mem: &[Run], limit: Option<usize>) -> Vec<Run> {
    if limit == Some(0) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in mem {
        let key = run_api_id(r);
        if seen.insert(key) {
            out.push(r.clone());
            if limit.is_some_and(|l| out.len() >= l) {
                return out;
            }
        }
    }
    if let Some(dir) = directory() {
        let _lock = RUNS_FILE_LOCK.lock().ok();
        for path in daily_runs_files(&dir) {
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in raw.lines().rev() {
                if let Ok(run) = serde_json::from_str::<Run>(line) {
                    let key = run_api_id(&run);
                    if seen.insert(key) {
                        out.push(run);
                        if limit.is_some_and(|l| out.len() >= l) {
                            return out;
                        }
                    }
                }
            }
        }
    }
    out
}

fn find_run_by_api_id(mem: &[Run], id: &str) -> Option<Run> {
    if id == "latest" {
        return read_runs_from_disk_and_mem(mem, Some(1)).into_iter().next();
    }
    let matches_run = |r: &Run| -> bool {
        (!r.run_id.is_empty() && r.run_id == id) || r.id.to_string() == id
    };
    if let Some(found) = mem.iter().find(|r| matches_run(r)) {
        return Some(found.clone());
    }
    if let Some(dir) = directory() {
        let _lock = RUNS_FILE_LOCK.lock().ok();
        for path in daily_runs_files(&dir) {
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in raw.lines().rev() {
                if let Ok(run) = serde_json::from_str::<Run>(line)
                    && matches_run(&run)
                {
                    return Some(run);
                }
            }
        }
    }
    None
}

#[derive(Clone, Default, serde::Serialize)]
struct DevApiSnapshot {
    runs: Vec<Run>,
    samples_enabled: bool,
    audio_enabled: bool,
    data_dir: String,
    models: serde_json::Value,
    bench_snapshot: serde_json::Value,
    pointer_probe: serde_json::Value,
    prefs: Option<crate::application::Preferences>,
}

struct DevApiHandle {
    url: String,
    token: String,
}

static DEV_API_STATE: OnceLock<Arc<Mutex<DevApiSnapshot>>> = OnceLock::new();
static DEV_API_HANDLE: OnceLock<DevApiHandle> = OnceLock::new();
static DEV_API_ENABLED: AtomicBool = AtomicBool::new(false);
static DICTATION_TRACKING: AtomicBool = AtomicBool::new(false);
static DEV_API_OP: Mutex<Option<&'static str>> = Mutex::new(None);
static UI_DEV_OP: Mutex<Option<&'static str>> = Mutex::new(None);
static DEV_API_CANCEL: Mutex<Option<Arc<crate::cancellation::CancellationFlag>>> = Mutex::new(None);
static SMART_EVAL_ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static RUNS_FILE_LOCK: Mutex<()> = Mutex::new(());
static API_RUN_TX: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Run>>> = Mutex::new(None);

const DEV_API_PORT: u16 = 5156;
const RUN_RETENTION_DAYS: i64 = 14;
const RUN_MAX_BYTES: u64 = 200 * 1024 * 1024;
const DEFAULT_API_LIST_LIMIT: usize = 50;
const BASELINE_SYSTEM_PROMPT: &str = "只回复一个字：好";
const BASELINE_USER_PROMPT: &str = "好";
const SCRUBBED_CONTENT: &str = "[敏感输入，未记录]";

struct DevApiOpGuard {
    cancel: Arc<crate::cancellation::CancellationFlag>,
}
impl Drop for DevApiOpGuard {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(mut slot) = DEV_API_CANCEL.lock()
            && slot.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &self.cancel))
        {
            *slot = None;
        }
        if let Ok(mut guard) = DEV_API_OP.lock() {
            *guard = None;
        }
    }
}

fn acquire_dev_api_op(kind: &'static str) -> Result<DevApiOpGuard, &'static str> {
    let mut guard = DEV_API_OP.lock().map_err(|_| "状态锁失败")?;
    if DICTATION_TRACKING.load(Ordering::Acquire) {
        return Err("正在语音输入，结束后再试");
    }
    if let Ok(ui) = UI_DEV_OP.lock()
        && let Some(current) = *ui
    {
        return Err(if current == "model-bench" {
            "模型测速正在进行，结束后再试"
        } else {
            "对比测试正在进行，结束后再试"
        });
    }
    if let Some(current) = *guard {
        return Err(if current == "model-bench" {
            "模型测速正在进行，结束后再试"
        } else {
            "对比测试正在进行，结束后再试"
        });
    }
    let cancel = Arc::new(crate::cancellation::CancellationFlag::new(false));
    if let Ok(mut slot) = DEV_API_CANCEL.lock() {
        *slot = Some(cancel.clone());
    }
    *guard = Some(kind);
    Ok(DevApiOpGuard { cancel })
}

fn cancel_active_dev_api_op() {
    if let Ok(slot) = DEV_API_CANCEL.lock()
        && let Some(flag) = slot.as_ref()
    {
        flag.store(true, Ordering::Release);
    }
}

fn set_ui_dev_op(kind: Option<&'static str>) {
    if let Ok(mut ui) = UI_DEV_OP.lock() {
        *ui = kind;
    }
}

pub(crate) fn is_dev_api_busy() -> bool {
    dev_api_busy()
}

fn dev_api_busy() -> bool {
    DEV_API_OP.lock().ok().is_some_and(|g| g.is_some())
        || SMART_EVAL_ACTIVE.load(Ordering::Acquire) > 0
}

pub(crate) fn sync_ui_bench_snapshot(snapshot: serde_json::Value) {
    if let Ok(mut guard) = api_snapshot().lock() {
        guard.bench_snapshot = snapshot;
    }
}

fn strip_screen_context_block(text: &str) -> (String, Option<String>) {
    let Some(start_idx) = text.find("<screen_context>") else {
        return (text.to_owned(), None);
    };
    let after_open = start_idx + "<screen_context>".len();
    let Some(rel_end) = text[after_open..].find("</screen_context>") else {
        return (text.to_owned(), None);
    };
    let end_tag_start = after_open + rel_end;
    let end_tag_end = end_tag_start + "</screen_context>".len();
    let extracted = text[after_open..end_tag_start].trim().to_owned();
    let mut stripped = String::with_capacity(text.len());
    stripped.push_str(text[..start_idx].trim_end());
    let tail = text[end_tag_end..].trim_start();
    if !stripped.is_empty() && !tail.is_empty() {
        stripped.push('\n');
    }
    stripped.push_str(tail);
    (stripped, Some(extracted))
}

fn build_models_list(p: &crate::application::Preferences) -> serde_json::Value {
    let current_id = p
        .dictation_service()
        .or_else(|| p.default_service())
        .map(|s| s.id.as_str());
    let items: Vec<serde_json::Value> = engine::bench::benchmarkable_services(p)
        .into_iter()
        .map(|svc| {
            let pid = svc
                .provider_id
                .clone()
                .unwrap_or_else(|| crate::services::service_adapter(&svc).to_owned());
            let pname = crate::benchmark::service_provider_name(p, &svc);
            serde_json::json!({
                "providerId": pid,
                "providerName": pname,
                "model": svc.model,
                "current": current_id == Some(svc.id.as_str()),
            })
        })
        .collect();
    serde_json::Value::Array(items)
}

pub(crate) const PREVIEW_ANSWER_SESSION_ID: &str = "__sayit_dev_preview__";
static PREVIEW_INDICATOR: AtomicBool = AtomicBool::new(false);
static PREVIEW_ORB: AtomicBool = AtomicBool::new(false);
static PREVIEW_ORB_MENU: AtomicBool = AtomicBool::new(false);
static PREVIEW_SUBTITLE: AtomicBool = AtomicBool::new(false);
static PREVIEW_RECORDER: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_preview_indicator() -> bool {
    PREVIEW_INDICATOR.load(Ordering::Acquire)
}

pub(crate) fn is_preview_subtitle() -> bool {
    PREVIEW_SUBTITLE.load(Ordering::Acquire)
}
pub(crate) fn clear_preview_subtitle() {
    PREVIEW_SUBTITLE.store(false, Ordering::Release);
}
pub(crate) fn is_preview_recorder() -> bool {
    PREVIEW_RECORDER.load(Ordering::Acquire)
}
pub(crate) fn clear_preview_recorder() {
    PREVIEW_RECORDER.store(false, Ordering::Release);
}

pub(crate) fn set_api_enabled(enabled: bool) {
    DEV_API_ENABLED.store(enabled, Ordering::Release);
}

pub(crate) fn is_orb_preview() -> bool {
    PREVIEW_ORB.load(Ordering::Acquire)
}

pub(crate) fn is_orb_menu_preview() -> bool {
    PREVIEW_ORB_MENU.load(Ordering::Acquire)
}

pub(crate) fn clear_orb_menu_preview() {
    PREVIEW_ORB_MENU.store(false, Ordering::Release);
}

fn api_snapshot() -> &'static Arc<Mutex<DevApiSnapshot>> {
    DEV_API_STATE.get_or_init(|| Arc::new(Mutex::new(DevApiSnapshot::default())))
}

fn sync_dev_api_runs(runs: &[Run], samples: bool, audio: bool) {
    if let Ok(mut guard) = api_snapshot().lock() {
        guard.runs = runs.to_vec();
        guard.samples_enabled = samples;
        guard.audio_enabled = audio;
        guard.data_dir = directory()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
    }
}

pub(crate) fn sync_dev_api_context(s: Studio) {
    if let Ok(mut guard) = api_snapshot().lock() {
        let p = s.prefs.get_untracked();
        guard.models = build_models_list(&p);
        guard.prefs = Some(p);
    }
}

pub(crate) fn ensure_dev_api_started() -> Option<(String, String)> {
    if !DEV_API_ENABLED.load(Ordering::Acquire) {
        return None;
    }
    if let Some(handle) = DEV_API_HANDLE.get() {
        return Some((handle.url.clone(), handle.token.clone()));
    }
    let rt = engine::local_runtime().ok()?;
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let std_listener = std::net::TcpListener::bind(("127.0.0.1", DEV_API_PORT))
        .or_else(|_| std::net::TcpListener::bind("127.0.0.1:0"))
        .ok()?;
    let port = std_listener.local_addr().ok()?.port();
    std_listener.set_nonblocking(true).ok()?;
    let tokio_listener = {
        let _guard = rt.enter();
        tokio::net::TcpListener::from_std(std_listener).ok()?
    };
    let url = format!("http://127.0.0.1:{port}");
    let shared = api_snapshot().clone();
    let token_srv = token.clone();
    rt.spawn(async move {
        use axum::{
            Json, Router,
            extract::{Path as AxumPath, Query, State},
            http::{HeaderMap, StatusCode},
            routing::{get, post},
        };
        #[derive(Clone)]
        struct AppCtx {
            state: Arc<Mutex<DevApiSnapshot>>,
            token: String,
            port: u16,
        }
        #[derive(serde::Deserialize, Default)]
        struct LimitQuery {
            limit: Option<usize>,
        }
        type ApiErr = (StatusCode, Json<serde_json::Value>);
        fn err_json(status: StatusCode, msg: impl Into<String>) -> ApiErr {
            (status, Json(serde_json::json!({ "error": msg.into() })))
        }
        fn authorized(headers: &HeaderMap, expected: &str, port: u16) -> Result<(), ApiErr> {
            if !DEV_API_ENABLED.load(Ordering::Acquire) {
                return Err(err_json(StatusCode::NOT_FOUND, "开发者模式未开启"));
            }
            if !headers
                .get("host")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|h| is_loopback_host(h, port))
            {
                return Err(err_json(StatusCode::FORBIDDEN, "仅允许本机回环访问"));
            }
            let ok = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "))
                .is_some_and(|tok| constant_time_eq(tok.as_bytes(), expected.as_bytes()));
            if ok {
                Ok(())
            } else {
                Err(err_json(StatusCode::UNAUTHORIZED, "访问令牌无效"))
            }
        }
        fn summarize_run(r: &Run) -> serde_json::Value {
            let bottleneck = r
                .phases
                .iter()
                .filter(|(name, _)| !matches!(name.as_str(), "准备录音" | "录音" | "准备模型"))
                .max_by_key(|(_, d)| *d)
                .map(|(name, _)| name.as_str());
            let conn_ms = match (r.fresh_ms, r.reused_ms) {
                (Some(f), Some(re)) if re < f => Some(f - re),
                _ => None,
            };
            let llm_ms = r
                .phases
                .iter()
                .find(|(name, _)| name == Stage::Process.status() || name == "actual")
                .map(|(_, d)| *d);
            serde_json::json!({
                "id": run_api_id(r),
                "kind": api_kind(&r.kind),
                "startedAtMs": r.started_at_ms,
                "time": r.time,
                "outcome": api_outcome(&r.outcome),
                "sensitive": r.sensitive,
                "overlapped": r.overlapped,
                "totalMs": r.total,
                "waitMs": r.wait,
                "bottleneck": bottleneck,
                "summary": r.hints.first().cloned().unwrap_or_else(|| format!("{}{}，总耗时 {}", r.kind, r.outcome, ms(r.total))),
                "connectionMs": conn_ms,
                "providerId": (!r.provider.is_empty()).then_some(r.provider.as_str()),
                "modelId": (!r.model.is_empty()).then_some(r.model.as_str()),
                "llmMs": llm_ms,
            })
        }
        fn dist_json(mut values: Vec<u64>) -> serde_json::Value {
            values.sort_unstable();
            let pct = |p: usize| -> u64 {
                if values.is_empty() {
                    0
                } else {
                    values[(values.len() - 1) * p / 100]
                }
            };
            serde_json::json!({
                "samples": values.len(),
                "p50Ms": pct(50),
                "p90Ms": pct(90),
                "maxMs": values.last().copied().unwrap_or(0),
            })
        }
        async fn status_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let snap = ctx.state.lock().map(|g| g.clone()).unwrap_or_default();
            Ok(Json(serde_json::json!({
                "app": "sayit-nsh",
                "version": crate::settings_ext::app_version(),
                "tracesDir": snap.data_dir,
                "dataDir": snap.data_dir,
                "samplesEnabled": snap.samples_enabled,
                "audioEnabled": snap.audio_enabled,
                "runCount": snap.runs.len(),
                "endpoints": {
                    "GET /runs?limit=50": "运行记录摘要，从新到旧",
                    "GET /runs/{id}": "一次运行的完整记录，id 可写 latest",
                    "GET /stats?limit=50": "最近若干次语音输入的各阶段与各模型耗时分布",
                    "POST /smart-test": "对比测试，会调用模型并产生费用",
                    "POST /smart-eval": "模板回归评测",
                    "GET /models": "可以测速的大模型列表",
                    "POST /model-bench": "多模型并发测速",
                    "GET /model-bench": "测速进度和最近一次结果",
                    "POST /pointer-probe": "指向测试",
                    "GET /pointer-probe": "指向测试进度和最近一次结果"
                },
            })))
        }
        async fn runs_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            Query(query): Query<LimitQuery>,
        ) -> Result<Json<Vec<serde_json::Value>>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let limit = query.limit.unwrap_or(DEFAULT_API_LIST_LIMIT);
            let mem = ctx
                .state
                .lock()
                .map(|g| g.runs.clone())
                .unwrap_or_default();
            let runs = read_runs_from_disk_and_mem(&mem, Some(limit))
                .iter()
                .map(summarize_run)
                .collect();
            Ok(Json(runs))
        }
        async fn run_by_id_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            AxumPath(id): AxumPath<String>,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let mem = ctx
                .state
                .lock()
                .map(|g| g.runs.clone())
                .unwrap_or_default();
            let run = find_run_by_api_id(&mem, &id);
            run.map(|r| Json(run_to_api_record(&r)))
                .ok_or_else(|| err_json(StatusCode::NOT_FOUND, "没有这条运行记录"))
        }
        async fn stats_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            Query(query): Query<LimitQuery>,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let limit = query.limit.unwrap_or(DEFAULT_API_LIST_LIMIT);
            let mem = ctx
                .state
                .lock()
                .map(|g| g.runs.clone())
                .unwrap_or_default();
            let runs = read_runs_from_disk_and_mem(&mem, Some(limit));
            let ok: Vec<&Run> = runs
                .iter()
                .filter(|r| api_kind(&r.kind) == "dictation" && api_outcome(&r.outcome) == "succeeded" && !r.overlapped)
                .collect();
            let wait_vals: Vec<u64> = ok.iter().filter_map(|r| r.wait).collect();
            let phase_specs = [
                ("准备录音", false),
                ("录音", false),
                ("收尾", true),
                (Stage::Recognize.status(), true),
                (Stage::Process.status(), true),
                (Stage::Rules.status(), true),
                (Stage::Output.status(), true),
            ];
            let phases: Vec<serde_json::Value> = phase_specs
                .into_iter()
                .filter_map(|(name, waiting)| {
                    let vals: Vec<u64> = ok
                        .iter()
                        .filter_map(|r| r.phases.iter().find(|(n, _)| n == name).map(|v| v.1))
                        .collect();
                    if vals.is_empty() {
                        return None;
                    }
                    let mut row = dist_json(vals);
                    row["name"] = serde_json::json!(name);
                    row["waiting"] = serde_json::json!(waiting);
                    Some(row)
                })
                .collect();
            let mut by_model: BTreeMap<String, (Vec<u64>, Vec<u64>)> = BTreeMap::new();
            for r in &ok {
                if !r.model.is_empty() {
                    let key = if r.provider.is_empty() {
                        r.model.clone()
                    } else {
                        format!("{} / {}", r.provider, r.model)
                    };
                    let entry = by_model.entry(key).or_default();
                    let dur = r
                        .phases
                        .iter()
                        .find(|(n, _)| n == Stage::Process.status())
                        .map(|(_, d)| *d)
                        .unwrap_or_else(|| r.wait.unwrap_or(r.total));
                    entry.0.push(dur);
                    entry.1.push(r.input_chars as u64);
                }
            }
            let models: Vec<serde_json::Value> = by_model
                .into_iter()
                .map(|(name, (durs, prompts))| {
                    let mut row = dist_json(durs);
                    row["name"] = serde_json::json!(name);
                    row["avgPromptChars"] = serde_json::json!(
                        prompts.iter().sum::<u64>() / (prompts.len().max(1) as u64)
                    );
                    row
                })
                .collect();
            Ok(Json(serde_json::json!({
                "runs": ok.len(),
                "wait": dist_json(wait_vals),
                "phases": phases,
                "models": models,
            })))
        }
        async fn models_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let models = ctx
                .state
                .lock()
                .map(|g| {
                    g.prefs
                        .as_ref()
                        .map(build_models_list)
                        .unwrap_or_else(|| g.models.clone())
                })
                .unwrap_or_else(|_| serde_json::json!([]));
            Ok(Json(models))
        }
        async fn smart_test_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            Json(payload): Json<serde_json::Value>,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let smart_guard = acquire_dev_api_op("smart-test")
                .map_err(|msg| err_json(StatusCode::CONFLICT, msg))?;
            // 独立后台任务执行，客户端断连时仍能完成收尾与持久化并安全释放互斥锁。
            let state = ctx.state.clone();
            let handle = tokio::spawn(async move {
                let _smart_guard = smart_guard;
                let cancel = _smart_guard.cancel.clone();
                let from_run = payload
                    .get("fromRun")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let mut text = payload
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut dev_ctx = payload
                    .get("context")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let provider_override = payload
                    .get("providerId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let model_override = payload
                    .get("model")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let (mut prefs, mem_runs) = {
                    let guard = state
                        .lock()
                        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "状态锁失败"))?;
                    let prefs = guard
                        .prefs
                        .clone()
                        .ok_or_else(|| err_json(StatusCode::SERVICE_UNAVAILABLE, "配置尚未就绪"))?;
                    (prefs, guard.runs.clone())
                };
                let fallback_run = if text.trim().is_empty() || from_run.is_some() {
                    let target_run = from_run.as_deref().unwrap_or("latest");
                    if target_run == "latest" {
                        read_runs_from_disk_and_mem(&mem_runs, Some(100))
                            .into_iter()
                            .find(|r| {
                                !r.sensitive
                                    && (!r.raw_text.trim().is_empty()
                                        || !r.user_prompt.trim().is_empty())
                            })
                    } else {
                        let candidate = find_run_by_api_id(&mem_runs, target_run);
                        if candidate.as_ref().is_some_and(|r| r.sensitive) {
                            return Err(err_json(
                                StatusCode::BAD_REQUEST,
                                "敏感输入框的语音输入记录不支持重放",
                            ));
                        }
                        candidate
                    }
                } else {
                    None
                };
                if provider_override.is_some() || model_override.is_some() {
                    let matches_provider = |svc: &crate::application::Service, p: &str| {
                        svc.id == p
                            || svc.id.starts_with(&format!("{p}:"))
                            || svc.provider_id.as_deref() == Some(p)
                            || crate::services::service_adapter(svc).eq_ignore_ascii_case(p)
                    };
                    let exact = prefs.services.iter().find(|svc| {
                        let p_ok = provider_override
                            .as_deref()
                            .is_none_or(|p| matches_provider(svc, p));
                        let m_ok = model_override
                            .as_deref()
                            .is_none_or(|m| svc.model == m || svc.id == m);
                        p_ok && m_ok
                    });
                    let fallback_same_provider = if exact.is_none() {
                        provider_override.as_deref().and_then(|p| {
                            prefs.services.iter().find(|svc| matches_provider(svc, p))
                        })
                    } else {
                        None
                    };
                    let Some(mut svc) = exact.or(fallback_same_provider).cloned() else {
                        return Err(err_json(StatusCode::BAD_REQUEST, "找不到指定的模型或供应商"));
                    };
                    if let Some(m) = model_override {
                        svc.model = m;
                    }
                    let id = svc.id.clone();
                    prefs.execution = crate::application::ExecutionMode::Custom;
                    prefs.polish = true;
                    prefs
                        .selection
                        .routes
                        .insert(crate::services::DEFAULT_MODEL.into(), id.clone());
                    prefs
                        .selection
                        .routes
                        .insert(crate::services::DICTATION_POLISH.into(), id.clone());
                    prefs.selection.routes.insert(Task::Polish.usage().into(), id);
                    if let Some(slot) = prefs.services.iter_mut().find(|s| s.id == svc.id) {
                        *slot = svc;
                    }
                }
                let svc_opt = prefs.dictation_service().cloned();
                let mut replay_system_prompt: Option<String> = None;
                let mut replayed_user_prompt: Option<String> = None;
                let mut replay_raw_text = text.clone();
                let mut replay_app_name = String::new();
                if let Some(run) = fallback_run {
                    let target_provider = svc_opt
                        .as_ref()
                        .map(|s| {
                            s.provider_id
                                .clone()
                                .unwrap_or_else(|| crate::services::service_adapter(s).to_owned())
                        })
                        .unwrap_or_else(|| "本地模型".into());
                    let switching_provider = !run.provider.is_empty()
                        && !run.provider.eq_ignore_ascii_case(&target_provider);
                    let run_raw = if !run.raw_text.trim().is_empty() {
                        run.raw_text.clone()
                    } else {
                        strip_screen_context_block(&run.user_prompt).0
                    };
                    replay_app_name = run.app_name.clone();
                    if dev_ctx.trim().is_empty() && !run.active_app_context.trim().is_empty() {
                        dev_ctx = run.active_app_context.clone();
                    }
                    if text.trim().is_empty() {
                        replay_raw_text = run_raw.clone();
                        // 同供应商且走云端时精确重放原始提示词；跨供应商或目标为本地模型时用 raw_text 重建提示词，避免双重包装。
                        if !switching_provider
                            && svc_opt.is_some()
                            && !run.system_prompt.trim().is_empty()
                            && !run.user_prompt.trim().is_empty()
                        {
                            text = run.user_prompt.clone();
                            replayed_user_prompt = Some(run.user_prompt.clone());
                            replay_system_prompt = Some(run.system_prompt.clone());
                        } else {
                            text = run_raw;
                        }
                    }
                    if !replay_app_name.trim().is_empty() && prefs.polish && replayed_user_prompt.is_none() {
                        prefs.apply_scene(&replay_app_name);
                    }
                }
                if text.trim().is_empty() {
                    return Err(err_json(
                        StatusCode::BAD_REQUEST,
                        "没有能重放的语音输入记录：需要一次走过智能处理、且不是敏感输入框的语音输入",
                    ));
                }
                let preempted = || {
                    cancel.load(Ordering::Acquire) || DICTATION_TRACKING.load(Ordering::Acquire)
                };
                let (run_id, started_at_ms) = new_run_id();
                let started = Instant::now();
                let has_replay_sys = replay_system_prompt.is_some();
                let system_prompt = replay_system_prompt
                    .unwrap_or_else(|| crate::services::polish_prompt(&prefs));
                let creds = crate::services::directory();
                let mut llm_calls: Vec<serde_json::Value> = Vec::new();
                let provider_label = svc_opt
                    .as_ref()
                    .map(|s| {
                        s.provider_id
                            .clone()
                            .unwrap_or_else(|| crate::services::service_adapter(s).to_owned())
                    })
                    .unwrap_or_else(|| "本地模型".into());
                let model_label = svc_opt
                    .as_ref()
                    .map(|s| s.model.clone())
                    .unwrap_or_else(|| prefs.selection.local_polish.label().into());

                if preempted() {
                    return Err(err_json(StatusCode::CONFLICT, "正在语音输入，已中止对比测试"));
                }
                let baseline_started = Instant::now();
                let baseline_res = if let Some(ref svc) = svc_opt {
                    crate::services::complete_for_dictation(
                        svc,
                        creds.clone(),
                        BASELINE_SYSTEM_PROMPT,
                        BASELINE_USER_PROMPT,
                        &prefs,
                        &cancel,
                    )
                    .await
                } else {
                    engine::bench::measure_local_polish(
                        &prefs,
                        BASELINE_SYSTEM_PROMPT,
                        BASELINE_USER_PROMPT,
                        &cancel,
                    )
                    .await
                    .map(|m| m.output)
                };
                let baseline_ms = baseline_started.elapsed().as_millis() as u64;
                llm_calls.push(serde_json::json!({
                    "variant": "baseline",
                    "providerId": &provider_label,
                    "modelId": &model_label,
                    "durationMs": baseline_ms,
                    "ok": baseline_res.is_ok(),
                }));

                let mut cancelled_by_preempt = preempted();
                let actual_started = Instant::now();
                let actual_res = if cancelled_by_preempt {
                    Err("语音输入开始，已中止对比测试".into())
                } else if let Some(ref svc) = svc_opt
                    && (has_replay_sys || replayed_user_prompt.is_some())
                {
                    let prompt_to_send = replayed_user_prompt.as_deref().unwrap_or(&text);
                    crate::services::complete_for_dictation(
                        svc,
                        creds.clone(),
                        &system_prompt,
                        prompt_to_send,
                        &prefs,
                        &cancel,
                    )
                    .await
                } else {
                    let actual_prefs = prefs.clone();
                    let actual_text = if replay_raw_text.trim().is_empty() {
                        strip_screen_context_block(&text).0
                    } else {
                        replay_raw_text.clone()
                    };
                    let actual_ctx = dev_ctx.clone();
                    let actual_cancel = cancel.clone();
                    tokio::task::spawn_blocking(move || {
                        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
                        engine::Job {
                            corrections: Vec::new(),
                            page: Page::Developer,
                            command: String::new(),
                            dev_screen: actual_ctx,
                            cue_dir: None,
                            mic: Default::default(),
                            credentials: crate::services::directory(),
                            source: Source::Text(Task::Polish, actual_text),
                            settings: actual_prefs,
                            ask: engine::AskRuntime::default(),
                            stop: Arc::new(engine::Stop::default()),
                            cancel: actual_cancel,
                            tx,
                        }
                        .run()
                    })
                    .await
                    .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "智能测试线程异常退出"))?
                };
                let actual_ms = actual_started.elapsed().as_millis() as u64;
                llm_calls.push(serde_json::json!({
                    "variant": "actual",
                    "providerId": &provider_label,
                    "modelId": &model_label,
                    "durationMs": actual_ms,
                    "ok": actual_res.is_ok(),
                }));

                cancelled_by_preempt |= preempted();
                let (stream_json, connection_json, first_tok, first_vis, fresh_ms, reused_ms) =
                    if cancelled_by_preempt {
                        (None, None, None, None, None, None)
                    } else if let Some(ref svc) = svc_opt {
                        let rendered_for_stream = if let Some(ref rp) = replayed_user_prompt {
                            rp.clone()
                        } else {
                            let raw_for_stream = if replay_raw_text.trim().is_empty() {
                                strip_screen_context_block(&text).0
                            } else {
                                replay_raw_text.clone()
                            };
                            prefs
                                .render_dictation_with_learning(
                                    &raw_for_stream,
                                    svc,
                                    &dev_ctx,
                                    &[],
                                )
                                .unwrap_or_else(|_| text.clone())
                        };
                        let stream_res = engine::bench::measure_service(
                            &prefs,
                            svc,
                            creds.clone(),
                            &system_prompt,
                            &rendered_for_stream,
                            crate::services::Thinking::Model,
                            &cancel,
                            |_| {},
                        )
                        .await;
                        let (sj, ft, fv) = match stream_res {
                            Ok(m) => {
                                llm_calls.push(serde_json::json!({
                                    "variant": "stream",
                                    "providerId": &provider_label,
                                    "modelId": &model_label,
                                    "durationMs": m.total,
                                    "firstTokenMs": m.first,
                                    "firstVisibleMs": m.visible,
                                    "usage": { "outputTokens": m.tokens },
                                    "ok": true,
                                }));
                                (
                                    serde_json::json!({
                                        "ok": true,
                                        "firstTokenMs": m.first,
                                        "firstVisibleMs": m.visible,
                                        "totalMs": m.total,
                                        "tokens": m.tokens,
                                        "rate": m.rate,
                                    }),
                                    m.first,
                                    m.visible,
                                )
                            }
                            Err(e) => {
                                llm_calls.push(serde_json::json!({
                                    "variant": "stream",
                                    "providerId": &provider_label,
                                    "modelId": &model_label,
                                    "ok": false,
                                    "error": &e,
                                }));
                                (serde_json::json!({ "ok": false, "error": e }), None, None)
                            }
                        };
                        let (conn_json, fm, rm) = if !preempted()
                            && let Ok(url) = reqwest::Url::parse(&svc.endpoint)
                            && let Some(host) = url.host_str()
                        {
                            let origin = match url.port() {
                                Some(port) => format!("{}://{host}:{port}", url.scheme()),
                                None => format!("{}://{host}", url.scheme()),
                            };
                            let build_cli = || {
                                reqwest::Client::builder()
                                    .redirect(reqwest::redirect::Policy::none())
                                    .timeout(std::time::Duration::from_secs(10))
                                    .build()
                                    .ok()
                            };
                            let timed_get = |cli: reqwest::Client, u: String| async move {
                                let t = Instant::now();
                                let resp = cli.get(&u).send().await.ok()?;
                                let _ = resp.bytes().await.ok()?;
                                Some(t.elapsed().as_millis() as u64)
                            };
                            let first = match build_cli() {
                                Some(c) => timed_get(c, origin.clone()).await,
                                None => None,
                            };
                            let (second, reused) = match build_cli() {
                                Some(c) => {
                                    let s1 = timed_get(c.clone(), origin.clone()).await;
                                    let s2 = timed_get(c, origin.clone()).await;
                                    (s1, s2)
                                }
                                None => (None, None),
                            };
                            let fresh = match (first, second) {
                                (Some(a), Some(b)) => Some(a.min(b)),
                                (a, b) => a.or(b),
                            };
                            let conn_ms = match (fresh, reused) {
                                (Some(f), Some(r)) if r < f => Some(f - r),
                                _ => None,
                            };
                            (
                                Some(serde_json::json!({
                                    "origin": origin,
                                    "freshMs": fresh,
                                    "reusedMs": reused,
                                    "connectionMs": conn_ms,
                                })),
                                fresh,
                                reused,
                            )
                        } else {
                            (None, None, None)
                        };
                        (Some(sj), conn_json, ft, fv, fm, rm)
                    } else {
                        (None, None, None, None, None, None)
                    };

                let elapsed_ms = started.elapsed().as_millis() as u64;
                let outcome_zh = if cancelled_by_preempt {
                    "已取消"
                } else if actual_res.is_ok() {
                    "成功"
                } else {
                    "失败"
                };
                let outcome_en = api_outcome(outcome_zh);
                let output_text = actual_res.as_ref().cloned().unwrap_or_default();
                let mut hints = Vec::new();
                let bottleneck = if cancelled_by_preempt {
                    hints.push("语音输入开始，已中止对比测试".into());
                    "cancelled"
                } else if let Some(conn) = fresh_ms
                    .zip(reused_ms)
                    .and_then(|(f, r)| f.checked_sub(r))
                    .filter(|&c| c >= 200)
                {
                    hints.push(format!(
                        "建立连接占了 {}（新建 {}，复用 {}）",
                        ms(conn),
                        ms(fresh_ms.unwrap_or(0)),
                        ms(reused_ms.unwrap_or(0))
                    ));
                    "connection"
                } else if baseline_ms * 100 >= actual_ms.max(1) * 55 {
                    hints.push(format!(
                        "主要慢在模型或网络本身：极短提示词也要 {}，真实提示词 {}",
                        ms(baseline_ms),
                        ms(actual_ms)
                    ));
                    "network_or_model"
                } else {
                    hints.push(format!(
                        "主要慢在这次的输入输出：极短提示词只要 {}，真实提示词要 {}",
                        ms(baseline_ms),
                        ms(actual_ms)
                    ));
                    "prompt"
                };
                let saved_run = {
                    let mut guard = state
                        .lock()
                        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "状态锁失败"))?;
                    let next_id = guard.runs.iter().map(|r| r.id).max().unwrap_or(0) + 1;
                    let run = Run {
                        id: next_id,
                        run_id: run_id.clone(),
                        started_at_ms,
                        time: chrono::Local::now().format("%H:%M:%S").to_string(),
                        kind: "智能测试".into(),
                        outcome: outcome_zh.into(),
                        total: elapsed_ms,
                        wait: Some(actual_ms),
                        phases: vec![
                            ("baseline".into(), baseline_ms),
                            ("actual".into(), actual_ms),
                        ],
                        model: model_label,
                        provider: provider_label,
                        input_chars: text.chars().count(),
                        output_chars: output_text.chars().count(),
                        system_prompt,
                        user_prompt: replayed_user_prompt.unwrap_or_else(|| text.clone()),
                        raw_text: replay_raw_text,
                        app_name: replay_app_name,
                        active_app_context: dev_ctx,
                        output_text: output_text.clone(),
                        hints: hints.clone(),
                        fresh_ms,
                        reused_ms,
                        variant: "smart-test".into(),
                        first_token_ms: first_tok,
                        first_visible_ms: first_vis,
                        llm_calls: llm_calls.clone(),
                        ..Default::default()
                    };
                    guard.runs.insert(0, run.clone());
                    if guard.runs.len() > 200 {
                        guard.runs.truncate(200);
                    }
                    append_persisted_run(run.clone());
                    if let Ok(tx_guard) = API_RUN_TX.lock()
                        && let Some(tx) = tx_guard.as_ref()
                    {
                        let _ = tx.send(run.clone());
                    }
                    run
                };

                let mut resp = run_to_api_record(&saved_run);
                if let Some(obj) = resp.as_object_mut() {
                    obj.insert("ok".into(), serde_json::json!(!cancelled_by_preempt && actual_res.is_ok()));
                    obj.insert("kind".into(), serde_json::json!("smart-test"));
                    obj.insert("outcome".into(), serde_json::json!(outcome_en));
                    obj.insert("totalMs".into(), serde_json::json!(elapsed_ms));
                    obj.insert("elapsedMs".into(), serde_json::json!(elapsed_ms));
                    obj.insert("baselineOk".into(), serde_json::json!(baseline_res.is_ok()));
                    obj.insert("baselineMs".into(), serde_json::json!(baseline_ms));
                    obj.insert("actualMs".into(), serde_json::json!(actual_ms));
                    obj.insert("stream".into(), serde_json::json!(stream_json));
                    obj.insert("connection".into(), serde_json::json!(connection_json));
                    obj.insert("llm".into(), serde_json::json!(llm_calls));
                    obj.insert(
                        "analysis".into(),
                        serde_json::json!({
                            "bottleneck": bottleneck,
                            "summary": hints.first().cloned().unwrap_or_default(),
                            "hints": hints,
                        }),
                    );
                    match actual_res {
                        Ok(output) => {
                            obj.insert("output".into(), serde_json::json!(output));
                        }
                        Err(error) => {
                            obj.insert("error".into(), serde_json::json!(error));
                        }
                    }
                }
                Ok::<_, ApiErr>(Json(resp))
            });
            handle
                .await
                .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "对比测试任务异常终止"))?
        }
        async fn smart_eval_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            Json(payload): Json<serde_json::Value>,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            struct EvalCounterGuard;
            impl Drop for EvalCounterGuard {
                fn drop(&mut self) {
                    SMART_EVAL_ACTIVE.fetch_sub(1, Ordering::AcqRel);
                }
            }
            SMART_EVAL_ACTIVE.fetch_add(1, Ordering::AcqRel);
            let _eval_guard = EvalCounterGuard;
            let cases = payload
                .get("cases")
                .or_else(|| payload.get("items"))
                .and_then(serde_json::Value::as_array)
                .cloned()
                .ok_or_else(|| err_json(StatusCode::BAD_REQUEST, "缺少评测样本 cases"))?;
            if cases.len() > 50 {
                return Err(err_json(StatusCode::BAD_REQUEST, "单次模板评测样本不能超过 50 条"));
            }
            let template_override = payload
                .get("template")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            let prefs = ctx
                .state
                .lock()
                .ok()
                .and_then(|g| g.prefs.clone())
                .ok_or_else(|| err_json(StatusCode::SERVICE_UNAVAILABLE, "配置尚未就绪"))?;
            let sem = Arc::new(tokio::sync::Semaphore::new(4));
            let mut join_set = tokio::task::JoinSet::new();
            for (idx, item) in cases.into_iter().enumerate() {
                let text = item
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let app_name = item
                    .get("appName")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let dev_ctx = item
                    .get("context")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut p_clone = prefs.clone();
                if let Some(ref tpl) = template_override {
                    let active_idx = p_clone.polish_templates.active;
                    if let Some(item) = p_clone.polish_templates.items.get_mut(active_idx) {
                        item.prompt = tpl.clone();
                    }
                }
                if !app_name.trim().is_empty() && p_clone.polish {
                    p_clone.apply_scene(&app_name);
                }
                let sem_c = sem.clone();
                join_set.spawn(async move {
                    let _permit = sem_c.acquire_owned().await.ok();
                    let started = Instant::now();
                    let text_for_job = text.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
                        engine::Job {
                            corrections: Vec::new(),
                            page: Page::Developer,
                            command: String::new(),
                            dev_screen: dev_ctx,
                            cue_dir: None,
                            mic: Default::default(),
                            credentials: crate::services::directory(),
                            source: Source::Text(Task::Polish, text_for_job),
                            settings: p_clone,
                            ask: engine::AskRuntime::default(),
                            stop: Arc::new(engine::Stop::default()),
                            cancel: Arc::new(crate::cancellation::CancellationFlag::new(false)),
                            tx,
                        }
                        .run()
                    })
                    .await
                    .map_err(|_| "评测线程异常退出".to_owned())
                    .and_then(|r| r);
                    let elapsed_ms = started.elapsed().as_millis() as u64;
                    let entry = match res {
                        Ok(val) => serde_json::json!({
                            "appName": app_name,
                            "text": text,
                            "input": text,
                            "output": val,
                            "error": serde_json::Value::Null,
                            "ms": elapsed_ms,
                            "elapsedMs": elapsed_ms,
                        }),
                        Err(err) => serde_json::json!({
                            "appName": app_name,
                            "text": text,
                            "input": text,
                            "output": serde_json::Value::Null,
                            "error": err,
                            "ms": elapsed_ms,
                            "elapsedMs": elapsed_ms,
                        }),
                    };
                    (idx, entry)
                });
            }
            let mut indexed = Vec::new();
            while let Some(done) = join_set.join_next().await {
                if let Ok(pair) = done {
                    indexed.push(pair);
                }
            }
            indexed.sort_by_key(|(idx, _)| *idx);
            let results: Vec<_> = indexed.into_iter().map(|(_, v)| v).collect();
            Ok(Json(serde_json::Value::Array(results)))
        }
        async fn model_bench_get_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let snap = ctx
                .state
                .lock()
                .map(|g| g.bench_snapshot.clone())
                .unwrap_or(serde_json::Value::Null);
            Ok(Json(snap))
        }
        async fn model_bench_post_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            Json(payload): Json<serde_json::Value>,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let bench_guard = acquire_dev_api_op("model-bench")
                .map_err(|msg| err_json(StatusCode::CONFLICT, msg))?;
            // 独立后台任务运行，确保客户端断开也能正常收尾持久化并响应听写抢占/取消信号。
            let state = ctx.state.clone();
            let handle = tokio::spawn(async move {
                let _bench_guard = bench_guard;
                let shared_cancel = _bench_guard.cancel.clone();
                let (prefs, runs_copy) = {
                    let guard = state
                        .lock()
                        .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "状态锁失败"))?;
                    let prefs = guard
                        .prefs
                        .clone()
                        .ok_or_else(|| err_json(StatusCode::SERVICE_UNAVAILABLE, "配置尚未就绪"))?;
                    (prefs, guard.runs.clone())
                };
                let rounds = payload
                    .get("rounds")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(3)
                    .clamp(1, 5) as usize;
                let from_run = payload
                    .get("fromRun")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let mut system = "你是写作助手。直接输出正文，不要解释。".to_owned();
                let mut prompt_text = payload
                    .get("prompt")
                    .or_else(|| payload.get("text"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| engine::bench::STANDARD.to_owned());
                let mut prompt_source = if payload.get("prompt").or_else(|| payload.get("text")).is_some() {
                    "custom"
                } else {
                    "standard"
                };
                let mut replay_origin_provider = String::new();
                if let Some(target_run) = from_run {
                    let found = if target_run == "latest" {
                        read_runs_from_disk_and_mem(&runs_copy, Some(100))
                            .into_iter()
                            .find(|r| {
                                !r.sensitive
                                    && (!r.raw_text.trim().is_empty()
                                        || !r.user_prompt.trim().is_empty())
                            })
                    } else {
                        find_run_by_api_id(&runs_copy, target_run).filter(|r| !r.sensitive)
                    };
                    if let Some(run) = found {
                        prompt_source = "replay";
                        replay_origin_provider = run.provider.clone();
                        if !run.system_prompt.trim().is_empty() {
                            system = run.system_prompt.clone();
                        }
                        if !run.user_prompt.trim().is_empty() {
                            prompt_text = run.user_prompt.clone();
                        } else if !run.raw_text.trim().is_empty() {
                            prompt_text = run.raw_text.clone();
                        }
                    } else {
                        return Err(err_json(
                            StatusCode::BAD_REQUEST,
                            "没有能重放的语音输入记录：需要一次走过智能处理、且不是敏感输入框的语音输入",
                        ));
                    }
                }
                let reasoning_str = payload
                    .get("reasoningEffort")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let thinking = match reasoning_str {
                    "zero" | "none" => crate::services::Thinking::Off,
                    "low" => crate::services::Thinking::Low,
                    "medium" => crate::services::Thinking::Medium,
                    "high" => crate::services::Thinking::High,
                    "xhigh" => crate::services::Thinking::XHigh,
                    "max" => crate::services::Thinking::Max,
                    _ => crate::services::Thinking::Model,
                };
                let matches_provider = |svc: &crate::application::Service, p: &str| {
                    svc.id == p
                        || svc.id.starts_with(&format!("{p}:"))
                        || svc.provider_id.as_deref() == Some(p)
                        || crate::services::service_adapter(svc).eq_ignore_ascii_case(p)
                };
                enum BenchTarget {
                    Service(String, crate::application::Service),
                    Local(String),
                }
                let mut targets: Vec<BenchTarget> = Vec::new();
                if let Some(models_arr) = payload.get("models").and_then(serde_json::Value::as_array)
                    && !models_arr.is_empty()
                {
                    for item in models_arr {
                        let pid = item
                            .get("providerId")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .unwrap_or("");
                        let model = item
                            .get("model")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .unwrap_or("");
                        if pid.eq_ignore_ascii_case("local") {
                            let name = if model.is_empty() {
                                prefs.selection.local_polish.label().to_owned()
                            } else {
                                model.to_owned()
                            };
                            targets.push(BenchTarget::Local(name));
                            continue;
                        }
                        let matched = prefs
                            .services
                            .iter()
                            .find(|svc| {
                                (pid.is_empty() || matches_provider(svc, pid))
                                    && (model.is_empty() || svc.model == model || svc.id == model)
                            })
                            .or_else(|| {
                                (!pid.is_empty()).then(|| {
                                    prefs.services.iter().find(|svc| matches_provider(svc, pid))
                                })?
                            });
                        if let Some(mut svc) = matched.cloned() {
                            if !model.is_empty() {
                                svc.model = model.to_owned();
                            }
                            let provider_id = if !pid.is_empty() {
                                pid.to_owned()
                            } else {
                                svc.provider_id
                                    .clone()
                                    .unwrap_or_else(|| crate::services::service_adapter(&svc).to_owned())
                            };
                            targets.push(BenchTarget::Service(provider_id, svc));
                        }
                    }
                } else if let Some(services_arr) =
                    payload.get("services").and_then(serde_json::Value::as_array)
                    && !services_arr.is_empty()
                {
                    for id in services_arr.iter().filter_map(serde_json::Value::as_str) {
                        if id.eq_ignore_ascii_case("local") {
                            targets.push(BenchTarget::Local(
                                prefs.selection.local_polish.label().to_owned(),
                            ));
                        } else if let Some(svc) = prefs
                            .services
                            .iter()
                            .find(|svc| svc.id == id || svc.model == id)
                            .cloned()
                        {
                            let provider_id = svc
                                .provider_id
                                .clone()
                                .unwrap_or_else(|| crate::services::service_adapter(&svc).to_owned());
                            targets.push(BenchTarget::Service(provider_id, svc));
                        }
                    }
                } else if let Some(svc) = prefs
                    .dictation_service()
                    .or_else(|| prefs.default_service())
                    .cloned()
                {
                    let provider_id = svc
                        .provider_id
                        .clone()
                        .unwrap_or_else(|| crate::services::service_adapter(&svc).to_owned());
                    targets.push(BenchTarget::Service(provider_id, svc));
                }
                if targets.is_empty() {
                    return Err(err_json(StatusCode::BAD_REQUEST, "请先选择要测速的模型"));
                }
                if prompt_source == "replay" {
                    let any_different_provider = targets.iter().any(|t| match t {
                        BenchTarget::Local(_) => replay_origin_provider != "本地模型",
                        BenchTarget::Service(pid, _) => {
                            !replay_origin_provider.is_empty()
                                && !replay_origin_provider.eq_ignore_ascii_case(pid)
                        }
                    });
                    if any_different_provider {
                        let (stripped, _) = strip_screen_context_block(&prompt_text);
                        prompt_text = stripped;
                    }
                }
                let bench_started = Instant::now();
                let (bench_id, started_at_ms) = new_run_id();
                let init_models: Vec<serde_json::Value> = targets
                    .iter()
                    .map(|target| match target {
                        BenchTarget::Service(pid, svc) => serde_json::json!({
                            "providerId": pid,
                            "providerName": crate::benchmark::service_provider_name(&prefs, svc),
                            "modelId": svc.model,
                            "reasoningEffective": if reasoning_str.is_empty() {
                                svc.thinking.as_deref().unwrap_or("default")
                            } else {
                                reasoning_str
                            },
                            "samples": [],
                            "summary": {
                                "firstTokenMs": serde_json::Value::Null,
                                "firstOutputMs": serde_json::Value::Null,
                                "lastTokenMs": serde_json::Value::Null,
                                "tokensPerSec": serde_json::Value::Null,
                                "outputTokens": serde_json::Value::Null,
                                "tokensEstimated": false,
                                "failures": 0
                            }
                        }),
                        BenchTarget::Local(name) => serde_json::json!({
                            "providerId": "local",
                            "providerName": "本地模型",
                            "modelId": name,
                            "reasoningEffective": "off",
                            "samples": [],
                            "summary": {
                                "firstTokenMs": serde_json::Value::Null,
                                "firstOutputMs": serde_json::Value::Null,
                                "lastTokenMs": serde_json::Value::Null,
                                "tokensPerSec": serde_json::Value::Null,
                                "outputTokens": serde_json::Value::Null,
                                "tokensEstimated": false,
                                "failures": 0
                            }
                        }),
                    })
                    .collect();
                let live_state = Arc::new(Mutex::new(serde_json::json!({
                    "id": bench_id,
                    "running": true,
                    "rounds": rounds,
                    "startedAtMs": started_at_ms,
                    "models": init_models,
                })));
                if let Ok(mut guard) = state.lock()
                    && let Ok(cur) = live_state.lock()
                {
                    guard.bench_snapshot = cur.clone();
                }
                let mut join_set = tokio::task::JoinSet::new();
                for (row_idx, target) in targets.into_iter().enumerate() {
                    let sys = system.clone();
                    let txt = prompt_text.clone();
                    let state_shared = live_state.clone();
                    let ctx_state = state.clone();
                    let prefs_row = prefs.clone();
                    let cancel = shared_cancel.clone();
                    join_set.spawn(async move {
                        let mut first_ms_list: Vec<u64> = Vec::new();
                        let mut vis_ms_list: Vec<u64> = Vec::new();
                        let mut total_ms_list: Vec<u64> = Vec::new();
                        let mut rates: Vec<f64> = Vec::new();
                        let mut toks: Vec<f64> = Vec::new();
                        let mut any_estimated = false;
                        let mut failures = 0usize;
                        let mut samples_json: Vec<serde_json::Value> = Vec::new();
                        for _ in 0..rounds {
                            if cancel.load(Ordering::Acquire)
                                || DICTATION_TRACKING.load(Ordering::Acquire)
                            {
                                break;
                            }
                            let res = match &target {
                                BenchTarget::Service(_, svc) => {
                                    let creds = crate::services::directory();
                                    engine::bench::measure_service(
                                        &prefs_row,
                                        svc,
                                        creds,
                                        &sys,
                                        &txt,
                                        thinking,
                                        &cancel,
                                        |_| {},
                                    )
                                    .await
                                }
                                BenchTarget::Local(_) => {
                                    engine::bench::measure_local_polish(
                                        &prefs_row, &sys, &txt, &cancel,
                                    )
                                    .await
                                }
                            };
                            match res {
                                Ok(m) => {
                                    if let Some(f) = m.first {
                                        first_ms_list.push(f);
                                    }
                                    if let Some(v) = m.visible {
                                        vis_ms_list.push(v);
                                    }
                                    if let Some(tot) = m.total {
                                        total_ms_list.push(tot);
                                    }
                                    if let Some(r) = m.rate {
                                        rates.push(r);
                                    }
                                    if let Some(tk) = m.tokens {
                                        toks.push(tk);
                                    }
                                    any_estimated |= m.estimated;
                                    samples_json.push(serde_json::json!({
                                        "firstTokenMs": m.first,
                                        "firstOutputMs": m.visible,
                                        "lastTokenMs": m.total,
                                        "outputChars": m.output.chars().count(),
                                        "reasoningChars": 0,
                                        "outputTokens": m.tokens,
                                        "tokensEstimated": m.estimated,
                                        "tokensPerSec": m.rate,
                                        "finished": true,
                                        "error": serde_json::Value::Null,
                                    }));
                                }
                                Err(err) => {
                                    failures += 1;
                                    samples_json.push(serde_json::json!({
                                        "firstTokenMs": serde_json::Value::Null,
                                        "firstOutputMs": serde_json::Value::Null,
                                        "lastTokenMs": 0,
                                        "outputChars": 0,
                                        "reasoningChars": 0,
                                        "outputTokens": serde_json::Value::Null,
                                        "tokensEstimated": false,
                                        "tokensPerSec": serde_json::Value::Null,
                                        "finished": true,
                                        "error": err,
                                    }));
                                }
                            }
                            let median_u64 = |vals: &[u64]| -> Option<u64> {
                                if vals.is_empty() {
                                    return None;
                                }
                                let mut s = vals.to_vec();
                                s.sort_unstable();
                                Some(s[(s.len() - 1) / 2])
                            };
                            let median_f64 = |vals: &[f64]| -> Option<f64> {
                                if vals.is_empty() {
                                    return None;
                                }
                                let mut s = vals.to_vec();
                                s.sort_by(|a, b| a.total_cmp(b));
                                Some(s[(s.len() - 1) / 2])
                            };
                            let summary = serde_json::json!({
                                "firstTokenMs": median_u64(&first_ms_list),
                                "firstOutputMs": median_u64(&vis_ms_list),
                                "lastTokenMs": median_u64(&total_ms_list),
                                "tokensPerSec": median_f64(&rates),
                                "outputTokens": median_f64(&toks),
                                "tokensEstimated": any_estimated,
                                "failures": failures,
                            });
                            if let Ok(mut snap) = state_shared.lock() {
                                if let Some(row) = snap
                                    .get_mut("models")
                                    .and_then(serde_json::Value::as_array_mut)
                                    .and_then(|arr| arr.get_mut(row_idx))
                                {
                                    row["samples"] =
                                        serde_json::Value::Array(samples_json.clone());
                                    row["summary"] = summary;
                                }
                                if let Ok(mut guard) = ctx_state.lock() {
                                    guard.bench_snapshot = snap.clone();
                                }
                            }
                        }
                    });
                }
                while join_set.join_next().await.is_some() {}
                let was_cancelled = shared_cancel.load(Ordering::Acquire)
                    || DICTATION_TRACKING.load(Ordering::Acquire);
                let total_ms = bench_started.elapsed().as_millis() as u64;
                let (final_snap, bench_rows, analysis_hints, all_failed) = {
                    let mut snap = live_state
                        .lock()
                        .map(|mut g| {
                            g["running"] = serde_json::Value::Bool(false);
                            if let Some(arr) =
                                g.get_mut("models").and_then(serde_json::Value::as_array_mut)
                            {
                                arr.sort_by_key(|row| {
                                    row["summary"]["firstTokenMs"].as_u64().unwrap_or(u64::MAX)
                                });
                            }
                            g.clone()
                        })
                        .unwrap_or_else(|_| serde_json::json!({ "running": false }));
                    let empty = Vec::new();
                    let rows_arr = snap["models"].as_array().unwrap_or(&empty);
                    let row_name = |r: &serde_json::Value| {
                        format!(
                            "{} / {}",
                            r["providerName"].as_str().unwrap_or(""),
                            r["modelId"].as_str().unwrap_or("")
                        )
                    };
                    let fastest_first = rows_arr
                        .iter()
                        .filter_map(|r| Some((r["summary"]["firstTokenMs"].as_u64()?, row_name(r))))
                        .min_by_key(|(v, _)| *v);
                    let fastest_rate = rows_arr
                        .iter()
                        .filter_map(|r| {
                            Some((r["summary"]["tokensPerSec"].as_f64()?, row_name(r)))
                        })
                        .max_by(|a, b| a.0.total_cmp(&b.0));
                    let mut parts = Vec::new();
                    if let Some((f, name)) = fastest_first {
                        parts.push(format!("首字最快的是 {name}（{}）", ms(f)));
                    }
                    if let Some((r, name)) = fastest_rate {
                        parts.push(format!("生成最快的是 {name}（{r:.0} token/秒）"));
                    }
                    let summary_str = if was_cancelled {
                        "测速已取消".to_owned()
                    } else if parts.is_empty() {
                        "所有模型都没有测出结果".to_owned()
                    } else {
                        parts.join("，")
                    };
                    let mut hints = Vec::new();
                    let failed_rows = rows_arr
                        .iter()
                        .filter(|r| r["summary"]["failures"].as_u64().unwrap_or(0) > 0)
                        .count();
                    if failed_rows > 0 {
                        hints.push(format!("{failed_rows} 个模型有失败的轮次，详情见每轮明细"));
                    }
                    if rows_arr.iter().any(|r| {
                        r["summary"]["firstTokenMs"].is_null()
                            && !r["summary"]["lastTokenMs"].is_null()
                    }) {
                        hints.push("首字为空的模型不支持流式，只能看总耗时".to_owned());
                    }
                    if rows_arr.iter().any(|r| {
                        r["summary"]["tokensEstimated"].as_bool().unwrap_or(false)
                    }) {
                        hints.push("带 ≈ 的模型没有返回 token 用量，速度是按字符估算的".to_owned());
                    }
                    let all_failed = !rows_arr.is_empty()
                        && rows_arr.iter().all(|r| {
                            r["summary"]["failures"].as_u64().unwrap_or(0) as usize >= rounds
                        });
                    let bench_rows: Vec<(String, Option<u64>, Option<f64>, Option<u64>)> = rows_arr
                        .iter()
                        .map(|r| {
                            (
                                row_name(r),
                                r["summary"]["firstTokenMs"].as_u64(),
                                r["summary"]["tokensPerSec"].as_f64(),
                                r["summary"]["lastTokenMs"].as_u64(),
                            )
                        })
                        .collect();
                    snap["kind"] = serde_json::json!("model-bench");
                    snap["outcome"] = serde_json::json!(if was_cancelled {
                        "cancelled"
                    } else if all_failed {
                        "failed"
                    } else {
                        "succeeded"
                    });
                    snap["totalMs"] = serde_json::json!(total_ms);
                    snap["promptSource"] = serde_json::json!(prompt_source);
                    snap["systemPrompt"] = serde_json::json!(&system);
                    snap["userPrompt"] = serde_json::json!(&prompt_text);
                    snap["analysis"] = serde_json::json!({
                        "summary": summary_str,
                        "hints": hints,
                    });
                    snap["timestamp"] = serde_json::json!(chrono::Utc::now().timestamp_millis());
                    let mut run_hints = vec![summary_str];
                    run_hints.extend(hints);
                    (snap, bench_rows, run_hints, all_failed)
                };
                if let Ok(mut guard) = state.lock() {
                    guard.bench_snapshot = final_snap.clone();
                    let next_id = guard.runs.iter().map(|r| r.id).max().unwrap_or(0) + 1;
                    let run = Run {
                        id: next_id,
                        run_id: bench_id,
                        started_at_ms,
                        time: chrono::Local::now().format("%H:%M:%S").to_string(),
                        kind: "模型测速".into(),
                        outcome: if was_cancelled {
                            "已取消"
                        } else if all_failed {
                            "失败"
                        } else {
                            "成功"
                        }
                        .into(),
                        total: total_ms,
                        system_prompt: system,
                        user_prompt: prompt_text,
                        hints: analysis_hints,
                        bench_rows,
                        ..Default::default()
                    };
                    guard.runs.insert(0, run.clone());
                    if guard.runs.len() > 200 {
                        guard.runs.truncate(200);
                    }
                    append_persisted_run(run.clone());
                    if let Ok(tx_guard) = API_RUN_TX.lock()
                        && let Some(tx) = tx_guard.as_ref()
                    {
                        let _ = tx.send(run);
                    }
                }
                Ok::<_, ApiErr>(Json(final_snap))
            });
            handle
                .await
                .map_err(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "测速任务异常终止"))?
        }
        async fn pointer_probe_get_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
        ) -> Result<Json<serde_json::Value>, ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            #[cfg(windows)]
            {
                Ok(Json(crate::pointer::api_current()))
            }
            #[cfg(not(windows))]
            {
                Ok(Json(serde_json::json!({
                    "running": false,
                    "status": "unsupported",
                    "error": "指向测试仅支持 Windows",
                })))
            }
        }
        async fn pointer_probe_post_ep(
            State(ctx): State<AppCtx>,
            headers: HeaderMap,
            payload: Option<Json<serde_json::Value>>,
        ) -> Result<(StatusCode, Json<serde_json::Value>), ApiErr> {
            authorized(&headers, &ctx.token, ctx.port)?;
            let seconds = payload
                .and_then(|Json(v)| v.get("seconds").and_then(serde_json::Value::as_u64))
                .unwrap_or(15);
            #[cfg(windows)]
            {
                match crate::pointer::api_start(seconds) {
                    Ok(res) => Ok((StatusCode::OK, Json(res))),
                    Err(err) => Ok((
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({ "error": err })),
                    )),
                }
            }
            #[cfg(not(windows))]
            {
                let _ = seconds;
                Ok((
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({ "error": "指向测试仅支持 Windows" })),
                ))
            }
        }
        let app = Router::new()
            .route("/", get(status_ep))
            .route("/status", get(status_ep))
            .route("/runs", get(runs_ep))
            .route("/runs/{id}", get(run_by_id_ep))
            .route("/stats", get(stats_ep))
            .route("/models", get(models_ep))
            .route("/smart-test", post(smart_test_ep))
            .route("/smart-eval", post(smart_eval_ep))
            .route("/model-bench", get(model_bench_get_ep).post(model_bench_post_ep))
            .route(
                "/pointer-probe",
                get(pointer_probe_get_ep).post(pointer_probe_post_ep),
            )
            .with_state(AppCtx {
                state: shared,
                token: token_srv,
                port,
            });
        let _ = axum::serve(tokio_listener, app).await;
    });
    let _ = DEV_API_HANDLE.set(DevApiHandle {
        url: url.clone(),
        token: token.clone(),
    });
    Some((url, token))
}

fn daily_runs_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<std::path::PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("runs-") && n.ends_with(".jsonl"))
        })
        .collect();
    files.sort_unstable_by(|a, b| b.file_name().cmp(&a.file_name()));
    files
}

fn prune_daily_runs(dir: &std::path::Path) {
    let cutoff = chrono::Local::now().date_naive() - chrono::Duration::days(RUN_RETENTION_DAYS);
    let mut kept: Vec<(std::path::PathBuf, u64)> = Vec::new();
    for path in daily_runs_files(dir) {
        let expired = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("runs-")?.strip_suffix(".jsonl"))
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .is_some_and(|date| date < cutoff);
        if expired {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        kept.push((path, size));
    }
    let mut total: u64 = kept.iter().map(|(_, s)| *s).sum();
    // kept is newest-first; remove oldest from back when exceeding 200MB.
    while total > RUN_MAX_BYTES && kept.len() > 1 {
        if let Some((oldest, size)) = kept.pop() {
            let _ = std::fs::remove_file(oldest);
            total = total.saturating_sub(size);
        }
    }
}

fn load_persisted_runs() -> Vec<Run> {
    let Some(dir) = directory() else {
        return Vec::new();
    };
    let daily = daily_runs_files(&dir);
    if !daily.is_empty() {
        let mut out = Vec::new();
        for path in daily {
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in raw.lines().rev() {
                if out.len() >= 200 {
                    return out;
                }
                if let Ok(run) = serde_json::from_str::<Run>(line) {
                    out.push(run);
                }
            }
        }
        return out;
    }
    let Some(legacy) = runs_file() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(legacy) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn append_persisted_run(run: Run) {
    let _ = std::thread::Builder::new()
        .name("dev-runs-append".into())
        .spawn(move || {
            let Ok(_file_lock) = RUNS_FILE_LOCK.lock() else {
                return;
            };
            let Ok(_guard) = crate::settings_ext::try_enter_data_write() else {
                return;
            };
            let Some(dir) = directory() else {
                return;
            };
            let _ = std::fs::create_dir_all(&dir);
            let name = format!("runs-{}.jsonl", chrono::Local::now().format("%Y-%m-%d"));
            let path = dir.join(name);
            if let Ok(line) = serde_json::to_string(&run) {
                use std::io::Write;
                let mut opts = std::fs::OpenOptions::new();
                opts.create(true).append(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                if let Ok(mut f) = opts.open(&path) {
                    let _ = writeln!(f, "{line}");
                }
            }
            prune_daily_runs(&dir);
        });
}

fn remove_persisted_runs() {
    let _ = std::thread::Builder::new()
        .name("dev-runs-clear".into())
        .spawn(|| {
            let Ok(_file_lock) = RUNS_FILE_LOCK.lock() else {
                return;
            };
            let Ok(_guard) = crate::settings_ext::try_enter_data_write() else {
                return;
            };
            if let Some(dir) = directory() {
                for path in daily_runs_files(&dir) {
                    let _ = std::fs::remove_file(path);
                }
            }
            if let Some(path) = runs_file() {
                let _ = std::fs::remove_file(path);
            }
        });
}

fn collect(s: Studio) -> View {
    let t = theme();
    let tools = s.tools;
    let active = move || tools.collection().is_some();
    if !s.preview {
        sync_dev_api_context(s);
    }
    let api_info = if s.preview {
        Some(("http://127.0.0.1:48912".to_owned(), "dev-preview-token".to_owned()))
    } else {
        ensure_dev_api_started()
    };
    let mut body = view();
    for (idx, (label, value, hint)) in [
        (
            "保存训练样本",
            tools.samples,
            "将非敏感听写样本（含云端与本地模型）追加保存到 training-samples.jsonl，不保存快捷短语。",
        ),
        (
            "保存语音输入录音",
            tools.audio,
            "保存原始声音和识别音频，最长 10 分钟。保活时含最多 300 毫秒预录。自动滚动保留最近 40 次。",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        body = body.child(
            toggle(
                label,
                move || value.get(),
                move || {
                    if s.preview || s.busy.get_untracked().is_some() {
                        return;
                    }
                    if directory().is_none() {
                        s.message.set("找不到测试版数据目录".into());
                        return;
                    }
                    value.update(|v| *v = !*v);
                    if idx == 0 {
                        persist_training_samples_enabled(value.get_untracked());
                    } else {
                        persist_audio_enabled(value.get_untracked());
                    }
                    sync_dev_api_runs(
                        &tools.runs.get_untracked(),
                        tools.samples.get_untracked(),
                        tools.audio.get_untracked(),
                    );
                },
            )
            .disabled(move || s.busy.get().is_some())
            .tooltip(line(hint, 12., t.fg).max_w(px(280.))),
        );
    }
    let dir_display = if s.preview {
        r"C:\Users\example\AppData\Roaming\com.henjicc.sayit.nshbeta\dev-traces".to_owned()
    } else {
        directory()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "dev-traces".into())
    };
    let (api_url, api_token) = api_info.unwrap_or_else(|| ("未启动".into(), String::new()));
    let api_url_copy = api_url.clone();
    let api_tok_copy = api_token.clone();
    body.child(when(active, move || {
        line(
            "训练样本与录音采集开关均会持久化保存在本机。文件均保存在本机。",
            12.,
            t.muted,
        )
    }))
    .child(group("数据位置"))
    .child(row(
        "记录目录",
        view()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .min_w(px(0.))
            .child(
                text(dir_display)
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .min_w(px(0.))
                    .truncate(),
            )
            .when(!s.preview, |v| {
                v.child(secondary("打开文件夹", move || {
                    let Some(path) = directory() else {
                        s.message.set("找不到测试版数据目录".into());
                        return;
                    };
                    if !path.exists() {
                        if let Err(e) = std::fs::create_dir_all(&path) {
                            s.message.set(format!("无法创建记录目录：{e}"));
                            return;
                        }
                    }
                    spawn(async move {
                        if let Err(e) = nsh_core::element::open_path(path).await {
                            s.message.set(e)
                        }
                    });
                }))
            }),
    ))
    .child(row(
        "本地接口",
        view()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(
                text(api_url)
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .text_color(rgb(t.muted)),
            )
            .child(copy_button(move || api_url_copy.clone(), s.message)),
    ))
    .when(!api_token.is_empty(), |v| {
        let reveal_tok = signal(false);
        let tok_for_display = api_token.clone();
        v.child(row(
            "访问令牌",
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .min_w(px(0.))
                .max_w(relative(0.74))
                .child(dynamic(move || {
                    let shown = if reveal_tok.get() {
                        tok_for_display.clone()
                    } else {
                        format!(
                            "{}••••••••",
                            &tok_for_display[..tok_for_display.len().min(8)]
                        )
                    };
                    text(shown)
                        .font_family(MONO_FONT)
                        .text_size(px(11.5))
                        .text_color(rgb(t.muted))
                        .min_w(px(0.))
                }))
                .child(
                    action("显示或隐藏访问令牌", move || {
                        reveal_tok.update(|v| *v = !*v)
                    })
                    .px(px(6.))
                    .h(px(24.))
                    .child(dynamic(move || {
                        line(if reveal_tok.get() { "隐藏" } else { "显示" }, 11.5, t.subtle)
                    })),
                )
                .child(copy_button(move || api_tok_copy.clone(), s.message)),
        ))
    })
}

#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: u64,
    pub run_id: String,
    pub started_at_ms: u64,
    pub time: String,
    pub kind: String,
    pub outcome: String,
    pub total: u64,
    pub wait: Option<u64>,
    pub phases: Vec<(String, u64)>,
    pub model: String,
    pub provider: String,
    pub reasoning: String,
    pub temperature: Option<f32>,
    pub input_chars: usize,
    pub output_chars: usize,
    pub system_prompt: String,
    pub user_prompt: String,
    pub raw_text: String,
    pub app_name: String,
    pub active_app_context: String,
    pub output_text: String,
    pub hints: Vec<String>,
    pub timeline: Vec<(String, u64)>,
    pub fresh_ms: Option<u64>,
    pub reused_ms: Option<u64>,
    pub variant: String,
    pub first_token_ms: Option<u64>,
    pub first_visible_ms: Option<u64>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub prompt_breakdown: Option<engine::PromptBreakdown>,
    pub bench_rows: Vec<(String, Option<u64>, Option<f64>, Option<u64>)>,
    pub llm_calls: Vec<serde_json::Value>,
    pub sensitive: bool,
    pub overlapped: bool,
}

impl Run {
    fn label(&self) -> String {
        format!(
            "#{}  {} · {} · {}",
            self.id, self.time, self.kind, self.outcome
        )
    }
}

struct Pending {
    start: Instant,
    run: Run,
}
impl Pending {
    fn mark(&mut self, label: &str) {
        let now = self.start.elapsed().as_millis() as u64;
        if let Some((_, duration)) = self.run.phases.last_mut() {
            *duration = now.saturating_sub(self.run.total);
        }
        self.run.total = now;
        self.run.phases.push((label.to_owned(), 0));
        self.run.timeline.push((label.to_owned(), now));
    }
}

#[derive(Clone, Copy)]
pub struct Tools {
    pub(crate) samples: Signal<bool>,
    pub(crate) audio: Signal<bool>,
    permit: Stored<Arc<AtomicBool>>,
    pub active: Signal<Option<bool>>,
    pub latest: Signal<String>,
    pub latest_app: Signal<String>,
    pub latest_scene: Signal<String>,
    pub bench: [benchmark::Panel; 2],
    pending: Stored<Option<Pending>>,
    pub runs: Signal<Vec<Run>>,
    pub selected: Signal<String>,
    input: Signal<String>,
    context: Signal<String>,
    output: Signal<String>,
    custom: Signal<bool>,
    source: Signal<String>,
}

impl Tools {
    pub fn new(persistent: bool, developer_enabled: bool) -> Self {
        let initial_runs = if persistent && developer_enabled {
            load_persisted_runs()
        } else {
            Vec::new()
        };
        let initial_samples = persistent && developer_enabled && load_training_samples_enabled();
        let initial_audio = persistent && developer_enabled && load_audio_enabled();
        if persistent {
            set_api_enabled(developer_enabled);
            sync_dev_api_runs(&initial_runs, initial_samples, initial_audio);
        }
        Self {
            samples: signal(initial_samples),
            audio: signal(initial_audio),
            permit: stored(Arc::new(AtomicBool::new(true))),
            active: signal(None),
            latest: signal(String::new()),
            latest_app: signal(String::new()),
            latest_scene: signal(String::new()),
            bench: [benchmark::Panel::new(false), benchmark::Panel::new(true)],
            pending: stored(None),
            runs: signal(initial_runs),
            selected: signal(String::new()),
            input: signal(
                crate::i18n::t("嗯，我我觉得这个方案其实可以再简单一点，然后明天发给大家。")
                    .into_owned(),
            ),
            context: signal(
                crate::i18n::t("应用：Visual Studio Code\n窗口：方案说明.md\n窗口可见文字：Tauri；OCR；上下文捕获")
                    .into_owned(),
            ),
            output: signal(String::new()),
            custom: signal(false),
            source: signal(String::new()),
        }
    }
    pub fn watch(self, s: Studio) {
        if s.preview {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Run>();
        if let Ok(mut guard) = API_RUN_TX.lock() {
            *guard = Some(tx);
        }
        spawn(async move {
            while let Some(run) = rx.recv().await {
                if s.exiting.get() {
                    break;
                }
                self.runs.update(|v| {
                    if !v.iter().any(|existing| existing.id == run.id) {
                        v.insert(0, run);
                        v.truncate(200);
                    }
                });
            }
        });
    }
    pub fn collection(self) -> Option<&'static str> {
        match (self.samples.get(), self.audio.get()) {
            (true, true) => Some("正在保存训练样本和录音"),
            (true, false) => Some("正在保存训练样本"),
            (false, true) => Some("正在保存录音"),
            _ => None,
        }
    }
    #[cfg(windows)]
    pub fn preview_collection(self) {
        self.samples.set(true);
        self.audio.set(true);
    }
    pub fn trace(self, s: Studio, page: Page) -> Option<engine::trace::Trace> {
        let external = s.output.get_untracked().is_some();
        if s.preview
            || !s.developer.get_untracked()
            || !trial_source(page, s.page.get_untracked(), external)
        {
            return None;
        }
        let samples = self.samples.get_untracked();
        let audio = self.audio.get_untracked();
        if !samples && !audio {
            return None;
        }
        let Some(directory) = directory() else {
            s.message.set("找不到测试版数据目录，已跳过采集".into());
            return None;
        };
        Some(engine::trace::Trace {
            directory,
            samples,
            audio,
            active: self.permit.get(),
        })
    }
    pub fn activate_dev_mode(self) {
        let samples = load_training_samples_enabled();
        let audio = load_audio_enabled();
        self.samples.set(samples);
        self.audio.set(audio);
        if self.runs.with_untracked(Vec::is_empty) {
            self.runs.set(load_persisted_runs());
        }
        set_api_enabled(true);
        let _ = ensure_dev_api_started();
        sync_dev_api_runs(&self.runs.get_untracked(), samples, audio);
    }
    pub fn deactivate_dev_mode(self) {
        self.samples.set(false);
        self.audio.set(false);
        self.permit
            .replace(Arc::new(AtomicBool::new(true)))
            .store(false, Ordering::Release);
        self.pending.replace(None);
        DICTATION_TRACKING.store(false, Ordering::Release);
        set_ui_dev_op(None);
        cancel_active_dev_api_op();
        self.active.set(None);
        set_api_enabled(false);
    }
    pub fn mark_sensitive(self) {
        self.pending.with(|p| {
            if let Some(p) = p {
                p.run.sensitive = true;
            }
        });
    }
    pub fn set_local_preload_ms(self, ms_val: u64) {
        self.bench[1].set_preload_ms(ms_val);
    }
    pub fn record_bench_rows(
        self,
        rows: Vec<(String, Option<u64>, Option<f64>, Option<u64>)>,
    ) {
        self.pending.with(|p| {
            if let Some(p) = p {
                p.run.bench_rows = rows;
            }
        });
    }
    pub fn clear(self) {
        self.samples.set(false);
        self.audio.set(false);
        self.permit
            .replace(Arc::new(AtomicBool::new(true)))
            .store(false, Ordering::Release);
        self.pending.replace(None);
        DICTATION_TRACKING.store(false, Ordering::Release);
        set_ui_dev_op(None);
        cancel_active_dev_api_op();
        self.active.set(None);
        self.latest.set(String::new());
        self.latest_app.set(String::new());
        self.latest_scene.set(String::new());
        for b in self.bench {
            b.clear()
        }
        self.runs.set(Vec::new());
        self.selected.set(String::new());
        self.output.set(String::new());
        self.context.set(String::new());
        self.source.set(String::new());
        self.custom.set(false);
        set_api_enabled(false);
        sync_dev_api_runs(&[], false, false);
        remove_persisted_runs();
    }
    pub fn tracking(self) -> bool {
        self.pending.with(|v| v.is_some())
    }
    pub fn begin(self, page: Page, live: bool) {
        let overlapped = page == Page::Dictation
            && (dev_api_busy() || self.active.get_untracked().is_some());
        if page == Page::Dictation {
            DICTATION_TRACKING.store(true, Ordering::Release);
            cancel_active_dev_api_op();
        }
        let kind = match page {
            Page::Dictation => "听写",
            Page::Assistant => "助手",
            Page::Developer => match self.active.get_untracked() {
                Some(true) => {
                    set_ui_dev_op(Some("model-bench"));
                    "本地模型对比"
                }
                Some(false) => {
                    set_ui_dev_op(Some("model-bench"));
                    "模型测速"
                }
                None => {
                    set_ui_dev_op(Some("smart-test"));
                    "智能处理测试"
                }
            },
            _ => return,
        };
        let id = self
            .runs
            .with_untracked(|v| v.first().map_or(1, |r| r.id + 1));
        let (run_id, started_at_ms) = new_run_id();
        let mut current = Pending {
            start: Instant::now(),
            run: Run {
                id,
                run_id,
                started_at_ms,
                time: chrono::Local::now().format("%H:%M:%S").to_string(),
                kind: kind.to_owned(),
                outcome: "未结束".to_owned(),
                overlapped,
                ..Default::default()
            },
        };
        current.mark(if live { "准备录音" } else { "准备模型" });
        self.pending.replace(Some(current));
    }
    pub fn record_replay_metrics(self, metrics: engine::ReplayMetrics) {
        self.pending.with(|p| {
            if let Some(p) = p {
                p.run.variant = metrics.variant;
                p.run.fresh_ms = metrics.fresh_ms;
                p.run.reused_ms = metrics.reused_ms;
                p.run.first_token_ms = metrics.first_token_ms;
                p.run.first_visible_ms = metrics.first_visible_ms;
                p.run.prompt_tokens = metrics.prompt_tokens;
                p.run.completion_tokens = metrics.completion_tokens;
                p.run.prompt_breakdown = Some(metrics.breakdown);
            }
        });
    }
    pub fn record_llm_meta(
        self,
        model: String,
        provider: String,
        reasoning: String,
        system_prompt: String,
        user_prompt: String,
        output_text: String,
    ) {
        self.pending.with(|p| {
            if let Some(p) = p {
                let is_local_or_acp =
                    provider == "本地模型" || provider.starts_with("acp:");
                p.run.temperature = if !is_local_or_acp && reasoning.is_empty() {
                    Some(crate::services::DEFAULT_LLM_TEMPERATURE as f32)
                } else {
                    None
                };
                p.run.model = model;
                p.run.provider = provider;
                p.run.reasoning = reasoning;
                p.run.input_chars = user_prompt.chars().count();
                p.run.output_chars = output_text.chars().count();
                p.run.system_prompt = system_prompt;
                p.run.user_prompt = user_prompt;
                p.run.output_text = output_text;
            }
        });
    }
    pub fn record_dictation_context(
        self,
        raw_text: String,
        app_name: String,
        active_app_context: String,
    ) {
        self.pending.with(|p| {
            if let Some(p) = p {
                p.run.raw_text = raw_text;
                p.run.app_name = app_name;
                p.run.active_app_context = active_app_context;
            }
        });
    }
    pub fn stop(self) {
        self.pending.with(|p| {
            if let Some(p) = p
                && p.run.wait.is_none()
            {
                p.mark("收尾");
                p.run.wait = Some(p.run.total)
            }
        })
    }
    pub fn stage(self, stage: Stage) {
        self.pending.with(|p| {
            if let Some(p) = p {
                p.mark(stage.status())
            }
        })
    }
    pub fn recording(self) {
        self.pending.with(|p| {
            if let Some(p) = p
                && p.run.wait.is_none()
            {
                p.mark("录音")
            }
        })
    }
    pub fn finish(self, outcome: &'static str) {
        DICTATION_TRACKING.store(false, Ordering::Release);
        set_ui_dev_op(None);
        let Some(mut pending) = self.pending.replace(None) else {
            return;
        };
        pending.mark("结束");
        let mut run = pending.run;
        run.phases.pop();
        run.outcome = outcome.to_owned();
        run.wait = run.wait.map(|when| run.total.saturating_sub(when));
        if run.sensitive {
            if !run.user_prompt.is_empty() {
                run.user_prompt = SCRUBBED_CONTENT.to_owned();
            }
            if !run.raw_text.is_empty() {
                run.raw_text = SCRUBBED_CONTENT.to_owned();
            }
            if !run.active_app_context.is_empty() {
                run.active_app_context.clear();
            }
            if !run.output_text.is_empty() {
                run.output_text = SCRUBBED_CONTENT.to_owned();
            }
        }
        // 自动生成诊断结论与建议（对齐 DeveloperPage.tsx analysis.hints）。
        let mut hints = Vec::new();
        if run.overlapped {
            hints.push("这次语音输入期间有测试或测速在跑，耗时不具代表性，已排除出统计".to_owned());
        }
        if let Some(w) = run.wait
            && w >= 2000
        {
            hints.push(format!(
                "松开后等待偏长（{}），建议检查识别与润色模型耗时占比。",
                ms(w)
            ));
        }
        if let Some((_, proc_ms)) = run
            .phases
            .iter()
            .find(|(k, _)| k == Stage::Process.status())
            && *proc_ms >= 1200
        {
            hints.push(format!(
                "智能处理耗时 {}，可考虑关闭思考档位或切换更快的模型。",
                ms(*proc_ms)
            ));
        }
        if !run.model.is_empty() {
            hints.push(format!("本次处理模型：{}", run.model));
        }
        run.hints = hints;
        let persisted = run.clone();
        self.runs.update(|v| {
            // 先合并本地 HTTP API 写入的新记录，避免界面听写收尾覆写丢弃 API 产出的记录。
            if let Ok(guard) = api_snapshot().lock() {
                for api_run in guard.runs.iter().rev() {
                    if !v.iter().any(|existing| existing.id == api_run.id) {
                        v.insert(0, api_run.clone());
                    }
                }
            }
            let max_id = v.iter().map(|r| r.id).max().unwrap_or(0);
            if run.id <= max_id {
                run.id = max_id + 1;
            }
            v.insert(0, run);
            v.truncate(200);
        });
        let snapshot = self.runs.get_untracked();
        sync_dev_api_runs(
            &snapshot,
            self.samples.get_untracked(),
            self.audio.get_untracked(),
        );
        let final_run = snapshot.first().cloned().unwrap_or(persisted);
        append_persisted_run(final_run);
        let selected = self.selected.get_untracked();
        if !selected.is_empty() && !snapshot.iter().any(|r| r.label() == selected) {
            self.selected.set(String::new());
        }
    }
    pub fn selection(self) -> String {
        let picked = self.selected.get();
        if picked.is_empty() {
            self.runs
                .with(|v| v.first().map(Run::label).unwrap_or_default())
        } else {
            picked
        }
    }
    pub fn labels(self) -> Vec<String> {
        self.runs
            .with_untracked(|v| v.iter().map(Run::label).collect())
    }

    pub fn dev_context(self) -> String {
        self.context.get_untracked()
    }
    fn start(self, s: Studio, replay: bool) {
        if is_dev_api_busy() {
            s.message.set("开发接口正在运行测试，结束后再试".into());
            return;
        }
        let text = if !replay {
            self.input.get_untracked()
        } else if self.custom.get_untracked() {
            self.source.get_untracked()
        } else {
            self.latest.get_untracked()
        };
        if text.trim().is_empty() {
            s.message.set("请先输入测试文本或完成一次语音输入。".into());
            return;
        }
        self.output.set(String::new());
        s.start(
            Page::Developer,
            if replay {
                Source::Replay(text)
            } else {
                Source::Text(Task::Polish, text)
            },
        )
    }
    pub fn measure(self, row: usize, round: usize, sample: engine::bench::Measurement) {
        if let Some(compare) = self.active.get_untracked() {
            self.bench[compare as usize].measure(row, round, sample)
        }
    }
    pub fn complete(self, s: Studio, result: Result<String, String>, cancelled: bool) {
        if !s.developer.get_untracked() {
            return;
        }
        let outcome = if cancelled {
            "已取消"
        } else if result.is_ok() {
            "成功"
        } else {
            "失败"
        };
        if let Some(compare) = self.active.get_untracked() {
            self.active.set(None);
            self.bench[compare as usize].finish(cancelled);
            self.record_bench_rows(self.bench[compare as usize].summary_rows());
            self.finish(outcome);
            if let Err(e) = result {
                s.message.set(e)
            }
            return;
        }
        self.finish(outcome);
        if cancelled {
            s.message.set("已取消测试".into());
            return;
        }
        match result {
            Ok(text) => self.output.set(text),
            Err(e) => s.message.set(e),
        }
    }
}

pub(crate) fn ms(n: u64) -> String {
    if n < 1000 {
        format!("{n} 毫秒")
    } else {
        format!("{:.2} 秒", n as f64 / 1000.)
    }
}

fn percentiles(mut values: Vec<u64>) -> [u64; 2] {
    if values.is_empty() {
        return [0, 0];
    }
    values.sort_unstable();
    [5, 9].map(|p| values[(values.len() * p).div_ceil(10) - 1])
}

fn stats(s: Studio) -> View {
    let runs = s.tools.runs.get();
    let successful = runs
        .iter()
        .filter(|r| r.kind == "听写" && r.outcome == "成功" && !r.overlapped)
        .collect::<Vec<_>>();
    let metric = |label: &str, values: Vec<u64>| {
        let [p50, p90] = percentiles(values);
        row(
            label,
            line(format!("{} / {}", ms(p50), ms(p90)), 13., theme().muted),
        )
    };
    let mut stats = view()
        .child(group(&format!("最近 {} 次成功的语音输入", successful.len())).pt(px(0.)))
        .child(metric(
            "松开到出字：中位 / 较慢",
            successful.iter().filter_map(|r| r.wait).collect(),
        ));
    for label in [
        "准备录音",
        "录音",
        "收尾",
        Stage::Recognize.status(),
        Stage::Process.status(),
        Stage::Rules.status(),
        Stage::Output.status(),
    ] {
        let values = successful
            .iter()
            .filter_map(|r| {
                r.phases
                    .iter()
                    .find(|(name, _)| name == label)
                    .map(|v| v.1)
            })
            .collect::<Vec<_>>();
        if !values.is_empty() {
            stats = stats.child(metric(label, values));
        }
    }
    // 按模型耗时分布（对齐 DeveloperPage.tsx OverviewPanel stats.models）。
    let mut by_model: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for r in &successful {
        if !r.model.is_empty() {
            by_model
                .entry(r.model.clone())
                .or_default()
                .push(r.wait.unwrap_or(r.total));
        }
    }
    if !by_model.is_empty() {
        stats = stats.child(group("按模型耗时分布"));
        for (model, vals) in by_model {
            let n = vals.len();
            let [p50, p90] = percentiles(vals);
            stats = stats.child(row(
                &format!("{model}（{n} 次）"),
                line(format!("{} / {}", ms(p50), ms(p90)), 13., theme().muted),
            ));
        }
    }
    stats
}

fn expandable_block(title: &'static str, content: String) -> View {
    let open = signal(false);
    let t = theme();
    view()
        .gap(px(4.))
        .child(
            action(title, move || open.update(|v| *v = !*v))
                .px(px(0.))
                .h(px(26.))
                .justify_start()
                .child(
                    view()
                        .transition_transform()
                        .duration(duration(FAST))
                        .rotate(move || deg(if open.get() { 90. } else { 0. }))
                        .child(glyph(NEXT, t.subtle, 13.)),
                )
                .child(line(
                    format!("{title}（{} 字符）", content.chars().count()),
                    12.,
                    t.muted,
                )),
        )
        .child(when(
            move || open.get(),
            move || {
                view()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .p(px(10.))
                    .child(
                        text(content.clone())
                            .font_family(MONO_FONT)
                            .text_size(px(11.5))
                            .text_color(rgb(t.fg)),
                    )
            },
        ))
}

fn detail(run: Run) -> View {
    let t = theme();
    let wait = run
        .wait
        .map(|n| format!("，松开后等待 {}", ms(n)))
        .unwrap_or_default();
    let max = run.phases.iter().map(|v| v.1).max().unwrap_or(1).max(1);
    let has_llm = !run.model.is_empty()
        || !run.system_prompt.is_empty()
        || !run.user_prompt.is_empty()
        || !run.output_text.is_empty();
    view()
        .child(group("结论").pt(px(0.)))
        .child(line(
            format!(
                "{}{}，总耗时 {}{wait}。",
                run.kind,
                run.outcome,
                ms(run.total)
            ),
            13.,
            t.fg,
        ))
        .when(!run.hints.is_empty(), |v| {
            v.child(
                view()
                    .mt(px(8.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .bg(rgb(t.surface))
                    .p(px(10.))
                    .children(run.hints.iter().map(|h| line(format!("· {h}"), 12., t.muted))),
            )
        })
        .child(group("耗时"))
        .children(run.phases.iter().map(|(name, n)| {
            let n = *n;
            let waiting = !matches!(name.as_str(), "准备录音" | "录音" | "准备模型");
            row(
                name,
                view()
                    .w(px(256.))
                    .max_w(relative(0.65))
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(12.))
                    .when(waiting, |v| {
                        v.child(
                            view()
                                .flex_1()
                                .h(px(6.))
                                .rounded_full()
                                .bg(rgb(t.strong))
                                .child(
                                    view()
                                        .rounded_full()
                                        .h_full()
                                        .bg(rgb(t.subtle))
                                        .w(relative(n as f32 / max as f32)),
                                ),
                        )
                    })
                    .child(
                        view()
                            .w(px(80.))
                            .items_end()
                            .child(line(ms(n), 12., t.muted)),
                    ),
            )
        }))
        .when(run.fresh_ms.is_some() || run.reused_ms.is_some(), |v| {
            v.child(group("连接复用")).child(row(
                "新建 / 复用",
                line(
                    format!(
                        "{} / {}",
                        run.fresh_ms.map_or_else(|| "—".into(), ms),
                        run.reused_ms.map_or_else(|| "—".into(), ms)
                    ),
                    12.5,
                    t.muted,
                ),
            ))
        })
        .when_some(run.prompt_breakdown.clone(), |v, pb| {
            let total_chars = (pb.template_chars
                + pb.input_chars
                + pb.context_chars
                + pb.hotwords_chars
                + pb.learned_chars)
                .max(1);
            let pct = |c: usize| (c * 100) / total_chars;
            v.child(group("Prompt 字符拆分"))
                .child(row(
                    "模板 / 原文",
                    line(
                        format!(
                            "{}（{}%） / {}（{}%）",
                            pb.template_chars,
                            pct(pb.template_chars),
                            pb.input_chars,
                            pct(pb.input_chars)
                        ),
                        12.,
                        t.muted,
                    ),
                ))
                .child(row(
                    "上下文 / 热词 / 学习",
                    line(
                        format!(
                            "{}（{}%） / {}（{}%） / {}（{}%）",
                            pb.context_chars,
                            pct(pb.context_chars),
                            pb.hotwords_chars,
                            pct(pb.hotwords_chars),
                            pb.learned_chars,
                            pct(pb.learned_chars)
                        ),
                        12.,
                        t.muted,
                    ),
                ))
        })
        .when(has_llm, |v| {
            let mut card = view()
                .gap(px(4.))
                .child(group("大模型调用明细"))
                .when(!run.variant.is_empty(), |c| {
                    c.child(row("测试变体", line(run.variant.clone(), 12.5, t.accent)))
                })
                .when(!run.model.is_empty(), |c| {
                    c.child(row(
                        "模型",
                        line(
                            if run.provider.is_empty() {
                                run.model.clone()
                            } else {
                                format!("{} · {}", run.provider, run.model)
                            },
                            12.5,
                            t.fg,
                        ),
                    ))
                })
                .when(!run.reasoning.is_empty(), |c| {
                    c.child(row("思考档位", line(run.reasoning.clone(), 12.5, t.muted)))
                })
                .when_some(run.temperature, |c, temp| {
                    c.child(row("温度", line(format!("{temp:.2}"), 12.5, t.muted)))
                })
                .when(run.first_token_ms.is_some() || run.first_visible_ms.is_some(), |c| {
                    c.child(row(
                        "首字 / 正文首字",
                        line(
                            format!(
                                "{} / {}",
                                run.first_token_ms.map_or_else(|| "—".into(), ms),
                                run.first_visible_ms.map_or_else(|| "—".into(), ms)
                            ),
                            12.5,
                            t.muted,
                        ),
                    ))
                })
                .when(run.prompt_tokens.is_some() || run.completion_tokens.is_some(), |c| {
                    c.child(row(
                        "输入 / 输出 token",
                        line(
                            format!(
                                "{} / {}",
                                run.prompt_tokens.map_or_else(|| "—".into(), |n| n.to_string()),
                                run.completion_tokens.map_or_else(|| "—".into(), |n| n.to_string()),
                            ),
                            12.5,
                            t.muted,
                        ),
                    ))
                })
                .child(row(
                    "输入 / 输出字符",
                    line(
                        format!("{} / {}", run.input_chars, run.output_chars),
                        12.5,
                        t.muted,
                    ),
                ));
            if !run.system_prompt.is_empty() {
                card = card.child(expandable_block("System Prompt", run.system_prompt.clone()));
            }
            if !run.user_prompt.is_empty() {
                card = card.child(expandable_block("User Prompt", run.user_prompt.clone()));
            }
            if !run.output_text.is_empty() {
                card = card.child(expandable_block("模型输出", run.output_text.clone()));
            }
            v.child(card)
        })
        .when(!run.bench_rows.is_empty(), |v| {
            v.child(group("模型测速回放")).children(run.bench_rows.iter().map(
                |(name, first, rate, total)| {
                    row(
                        name,
                        line(
                            format!(
                                "首字 {} · 速率 {} tok/s · 总计 {}",
                                first.map_or_else(|| "—".into(), ms),
                                rate.map_or_else(|| "—".into(), |r| format!("{r:.0}")),
                                total.map_or_else(|| "—".into(), ms),
                            ),
                            12.,
                            t.muted,
                        ),
                    )
                },
            ))
        })
        .when(!run.timeline.is_empty(), |v| {
            let timeline_json = serde_json::to_string_pretty(&run.timeline).unwrap_or_default();
            v.child(group("事件时间线"))
                .children(run.timeline.iter().map(|(ev, at)| {
                    row(
                        ev,
                        text(format!("+{at} ms"))
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .text_color(rgb(t.subtle)),
                    )
                }))
                .child(expandable_block("时间线原始 JSON", timeline_json))
        })
}

fn records(s: Studio) -> View {
    let selected = s.tools.selection();
    let run = s
        .tools
        .runs
        .with(|v| v.iter().find(|r| r.label() == selected).cloned());
    match run {
        Some(run) => detail(run),
        None => view().child(line(
            "还没有记录，开发者模式下语音输入一次就会出现。",
            13.,
            theme().muted,
        )),
    }
}

fn smart(s: Studio) -> View {
    let t = theme();
    let tools = s.tools;
    let active = move || s.busy.get().is_some();
    let model_ready = move || {
        s.prefs.with(|p| p.dictation_service().is_some())
            || (!s.cloud_only() && s.local_status(None) != engine::Model::Missing)
    };
    let template_uses_context = move || {
        s.prefs.with(|p| {
            p.polish_templates
                .current()
                .prompt
                .contains(crate::smart_prompt::ACTIVE_APP_CONTEXT_PLACEHOLDER)
        })
    };
    let field = move |label: &'static str, placeholder: &'static str, value: Signal<String>, read: bool| {
        view()
            .gap(px(8.))
            .p(px(14.))
            .child(line(label, 12., t.subtle))
            .child(
                editor(
                    label,
                    placeholder,
                    100.,
                    move || value.get(),
                    move |v| value.set(v.into()),
                )
                .readonly(read)
                .disabled(move || !read && active()),
            )
    };
    let run = move |repeat: bool| {
        dynamic(move || {
            if s.busy.get().is_some_and(|v| v.0 == Page::Developer) && tools.active.get().is_none()
            {
                return stop_button("取消测试", 28., move || s.stop());
            }
            button(
                if repeat { "开始测试" } else { "试运行" },
                true,
                move || tools.start(s, repeat),
            )
            .h(px(28.))
            .disabled(move || {
                active()
                    || !model_ready()
                    || repeat && !tools.custom.get() && tools.latest.with(String::is_empty)
            })
        })
    };
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(line("模板试运行", 12., t.muted))
                .child(run(false)),
        )
        .child(dynamic(move || {
            let (tpl_name, model_label, is_cloud) = s.prefs.with(|p| {
                let tpl = p.polish_templates.current().label();
                match p.dictation_service() {
                    Some(svc) => (tpl, svc.title(), true),
                    None => (tpl, p.selection.local_polish.label().to_owned(), false),
                }
            });
            let message = if !model_ready() {
                "请先在「模型与服务」中配置在线润色模型或安装本地润色模型。".to_owned()
            } else if is_cloud {
                format!("当前模板「{tpl_name}」· 模型「{model_label}」（云端请求可能产生费用）。")
            } else {
                format!("当前模板「{tpl_name}」· 模型「{model_label}」，仅在本机运行。")
            };
            line(message, 12., t.muted).mx(px(14.)).mt(px(12.))
        }))
        .child(field("输入", "输入要润色的口语文本…", tools.input, false))
        .child(when(template_uses_context, move || {
            field(
                "模拟当前软件上下文",
                "例如：Visual Studio Code ·正在编辑 native/src/developer.rs",
                tools.context,
                false,
            )
        }))
        .child(field("输出", "", tools.output, true))
        .child(row(
            "测试内容",
            segments(
                &["重放最近一次语音输入", "自定义文本"],
                move || tools.custom.get() as usize,
                move |i| tools.custom.set(i == 1),
            )
            .w(px(310.))
            .max_w(relative(0.8))
            .disabled(active),
        ))
        .child(when(
            move || tools.custom.get(),
            move || field("测试文本", "输入自定义测试文本…", tools.source, false),
        ))
        .child(row("向当前模型发 3 次请求", run(true)))
        .child(dynamic(move || {
            let recent = tools
                .runs
                .with(|v| v.iter().find(|r| r.kind == "智能处理测试").cloned());
            recent.map_or_else(view, detail)
        }))
}

pub(crate) mod native_preview {
    use super::*;
    use crate::overlay_host as host;
    use sayit_overlay_core::{
        answer::{AnswerView, Command as AnswerCommand, MotionKind, Turn},
        geom::PxRect,
        indicator::{Command as IndicatorCommand, IndicatorState},
        orb::{Command as OrbCommand, OrbPhase},
        orb_menu::Command as OrbMenuCommand,
        recorder::Command as RecorderCommand,
        subtitle::Command as SubtitleCommand,
    };
    use std::sync::atomic::{AtomicU32, Ordering};

    const DICTATION_TEXT: &str =
        "今天下午三点开会，讨论下个季度的产品计划，记得把上周的数据带上。";
    const SUBTITLE_TEXT: &str = "欢迎来到今天的分享。我们先看一下过去一年的整体情况，然后再讨论接下来的计划，最后留十分钟回答大家的问题。";
    const SUBTITLE_TRANSLATION: &str = "Welcome to today's session. We'll first look at the past year, then discuss what comes next, and leave ten minutes for questions.";
    const NOTICE_TEXT: &str = "这是一条测试通知，几秒后自动消失";
    const ANSWER_SHORT: &str = "使用边界框作为 MiniMax H3 图像的放置位置。\n这个周末试试看，把你做出来的东西分享出来。";
    const ANSWER_LONG: &str = "比如要生成「今天天气很好」：\n\n1. 小模型一口气猜出「今天 / 天气 / 很 / 好」四个词\n2. 大模型跑**一次**，发现前三个对、第四个该是「不错」\n3. 保留前三个，从第四个接着生成\n\n> 猜对得越多，提速越明显。";

    static TEST_ROUND: AtomicU32 = AtomicU32::new(0);
    static ORB_TOUCHED: AtomicBool = AtomicBool::new(false);

    pub(crate) fn stop_all(s: Studio) {
        TEST_ROUND.fetch_add(1, Ordering::AcqRel);
        PREVIEW_INDICATOR.store(false, Ordering::Release);
        PREVIEW_ORB_MENU.store(false, Ordering::Release);
        PREVIEW_SUBTITLE.store(false, Ordering::Release);
        PREVIEW_RECORDER.store(false, Ordering::Release);
        host::post_if_started::<crate::indicator::Capsule>(IndicatorCommand::Hide);
        host::post_if_started::<crate::subtitle_overlay::SubtitleWindow>(SubtitleCommand::Hide);
        host::post_if_started::<crate::recorder_overlay::RecorderWindow>(RecorderCommand::Hide);
        host::post_if_started::<crate::answer::Card>(AnswerCommand::Hide(MotionKind::Appear));
        host::post_if_started::<crate::orb_menu::OrbMenuWindow>(OrbMenuCommand::Hide);
        if ORB_TOUCHED.swap(false, Ordering::AcqRel) {
            PREVIEW_ORB.store(false, Ordering::Release);
            crate::orb::restore_after_preview(s);
        }
    }

    pub(super) fn show(s: Studio, window: &str, scene: &str) -> Result<(), String> {
        if s.busy.get_untracked().is_some() {
            return Err("麦克风正在使用，结束后再测试".into());
        }
        stop_all(s);
        let round = TEST_ROUND.fetch_add(1, Ordering::AcqRel) + 1;
        let (work, _mon, dpi) = crate::orb::primary_monitor_metrics();
        let scale = (dpi as f32 / 96.0).max(1.0);
        match window {
            "indicator" => {
                PREVIEW_INDICATOR.store(true, Ordering::Release);
                crate::indicator::preview_style(&s.prefs.get_untracked());
                if scene == "notice" {
                    host::post::<crate::indicator::Capsule>(IndicatorCommand::ShowNotice(
                        NOTICE_TEXT.into(),
                    ));
                } else {
                    let st = IndicatorState::from_str(scene)
                        .ok_or_else(|| format!("未知的胶囊状态：{scene}"))?;
                    host::post::<crate::indicator::Capsule>(IndicatorCommand::Prepare);
                    host::post::<crate::indicator::Capsule>(IndicatorCommand::SetText {
                        text: if scene == "recording" {
                            DICTATION_TEXT.into()
                        } else {
                            String::new()
                        },
                        fade: false,
                        preview_from: None,
                    });
                    host::post::<crate::indicator::Capsule>(IndicatorCommand::SetState(st));
                    if scene == "recording" {
                        spawn_wave_feed(round, true, false, false);
                    }
                }
            }
            "orb" => {
                let phase = OrbPhase::from_str(scene)
                    .ok_or_else(|| format!("未知的悬浮球状态：{scene}"))?;
                ORB_TOUCHED.store(true, Ordering::Release);
                PREVIEW_ORB.store(true, Ordering::Release);
                let sz = (56.0 * scale).round() as i32;
                host::post::<crate::orb::OrbWindow>(OrbCommand::SetRect {
                    x: work.x + work.width - sz - 36,
                    y: work.y + work.height / 2 - sz / 2,
                    size: sz,
                });
                host::post::<crate::orb::OrbWindow>(OrbCommand::SetOpacity(1.0));
                host::post::<crate::orb::OrbWindow>(OrbCommand::Show);
                host::post::<crate::orb::OrbWindow>(OrbCommand::SetState {
                    phase,
                    transient: false,
                    can_submit: matches!(phase, OrbPhase::Success | OrbPhase::Submitting),
                });
                if phase == OrbPhase::Recording {
                    spawn_wave_feed(round, false, true, false);
                }
            }
            "subtitle" => {
                let translated = scene == "translated";
                let mut user_style = s.prefs.with_untracked(|p| p.style.clone());
                user_style.translate = translated;
                let (screen_w, screen_h) = {
                    #[cfg(target_os = "macos")]
                    {
                        sayit_overlay_macos::reference_size().unwrap_or((
                            (f64::from(work.width) / f64::from(scale)).max(640.0),
                            (f64::from(work.height) / f64::from(scale)).max(360.0),
                        ))
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let (_, mon, dpi) = crate::orb::primary_monitor_metrics();
                        let s_f = f64::from(dpi.max(96)) / 96.0;
                        (
                            (f64::from(mon.width) / s_f).max(640.0),
                            (f64::from(mon.height) / s_f).max(360.0),
                        )
                    }
                };
                let (width, height, anchor, offset_y, cfg) =
                    crate::subtitle_overlay::build_presentation(&user_style, screen_w, screen_h);
                PREVIEW_SUBTITLE.store(true, Ordering::Release);
                host::post::<crate::subtitle_overlay::SubtitleWindow>(SubtitleCommand::SetLayout {
                    width,
                    height,
                    anchor,
                    offset_y,
                });
                host::post::<crate::subtitle_overlay::SubtitleWindow>(SubtitleCommand::SetConfig(
                    Box::new(cfg),
                ));
                host::post::<crate::subtitle_overlay::SubtitleWindow>(SubtitleCommand::SetText {
                    text: SUBTITLE_TEXT.into(),
                    fade: false,
                });
                host::post::<crate::subtitle_overlay::SubtitleWindow>(
                    SubtitleCommand::SetTranslation(if translated {
                        SUBTITLE_TRANSLATION.into()
                    } else {
                        String::new()
                    }),
                );
                host::post::<crate::subtitle_overlay::SubtitleWindow>(SubtitleCommand::Show);
            }
            "recorder" => {
                let (mic_lost, sys_lost) = match scene {
                    "micLost" => (true, false),
                    "systemLost" => (false, true),
                    _ => (false, false),
                };
                PREVIEW_RECORDER.store(true, Ordering::Release);
                host::post::<crate::recorder_overlay::RecorderWindow>(RecorderCommand::Show {
                    position: None,
                });
                host::post::<crate::recorder_overlay::RecorderWindow>(RecorderCommand::SetLost {
                    mic: mic_lost,
                    system: sys_lost,
                });
                spawn_wave_feed(round, false, false, true);
            }
            "answer" => {
                let hotkey = crate::shortcuts::primary(s).map(|k| crate::shortcuts::label(&k.key));
                let thread = || AnswerView {
                    session_id: PREVIEW_ANSWER_SESSION_ID.into(),
                    label: "问答 · 第 2 轮".into(),
                    earlier: vec![Turn {
                        question: "解释一下这段".into(),
                        answer: "投机解码：小模型先猜几个字，大模型一次核对。".into(),
                    }],
                    question: Some("能举个具体的例子吗？".into()),
                    text: ANSWER_LONG.into(),
                    can_follow_up: true,
                    hotkey: hotkey.clone(),
                    ..AnswerView::default()
                };
                let view = match scene {
                    "short" => AnswerView {
                        session_id: PREVIEW_ANSWER_SESSION_ID.into(),
                        label: "翻译".into(),
                        text: ANSWER_SHORT.into(),
                        can_follow_up: true,
                        hotkey: hotkey.clone(),
                        ..AnswerView::default()
                    },
                    "thread" | "voice" => thread(),
                    "streaming" => AnswerView {
                        reasoning: "用户想知道投机解码的具体例子，先举一个短句……".into(),
                        text: ANSWER_LONG.chars().take(40).collect(),
                        streaming: true,
                        ..thread()
                    },
                    "error" => AnswerView {
                        session_id: PREVIEW_ANSWER_SESSION_ID.into(),
                        label: "问答".into(),
                        error: Some("大语言模型请求失败：网络连接超时".into()),
                        can_follow_up: true,
                        hotkey: hotkey.clone(),
                        ..AnswerView::default()
                    },
                    _ => return Err(format!("未知的回答窗状态：{scene}")),
                };
                let pointer = (work.x + work.width / 2, work.y + work.height / 2);
                host::post::<crate::answer::Card>(AnswerCommand::Show {
                    view,
                    pointer,
                    work,
                    focus: false,
                    motion: MotionKind::Appear,
                    dock_rect: None,
                    open_history: false,
                });
                if scene == "voice" {
                    host::post::<crate::answer::Card>(AnswerCommand::Voice {
                        active: true,
                        text: "那这个小模型一般选多大的比较合适".into(),
                        hotkey: true,
                    });
                }
            }
            "orbMenu" => {
                let err = (scene == "error").then(|| "请先结束当前悬浮球语音输入".to_owned());
                let sz = (56.0 * scale).round() as i32;
                let orb_rect = PxRect::new(work.x + sz, work.y + work.height / 2 - sz / 2, sz, sz);
                let view = crate::orb_menu::menu_view_for(s, err);
                PREVIEW_ORB_MENU.store(true, Ordering::Release);
                host::post::<crate::orb_menu::OrbMenuWindow>(OrbMenuCommand::Show {
                    view,
                    orb: orb_rect,
                    work,
                    focus: true,
                });
            }
            _ => return Err(format!("未知的原生窗口：{window}")),
        }
        Ok(())
    }

    fn spawn_wave_feed(round: u32, ind: bool, orb: bool, rec: bool) {
        spawn(async move {
            let mut tick = 0u32;
            while TEST_ROUND.load(Ordering::Acquire) == round && tick < 200 {
                timer(std::time::Duration::from_millis(100)).await;
                if TEST_ROUND.load(Ordering::Acquire) != round {
                    break;
                }
                tick += 1;
                let lvl = (((tick as f32 * 0.45).sin() * 0.5 + 0.5) * 0.72 + 0.12).clamp(0., 1.);
                let peaks: Vec<f32> = (0..6)
                    .map(|i| (((tick as f32 + i as f32) * 0.55).sin() * 0.5 + 0.5) * lvl)
                    .collect();
                if ind {
                    host::post_if_started::<crate::indicator::Capsule>(
                        IndicatorCommand::SetWaveform {
                            level: lvl,
                            peaks: peaks.clone(),
                        },
                    );
                }
                if orb {
                    host::post_if_started::<crate::orb::OrbWindow>(OrbCommand::SetWaveform {
                        level: lvl,
                        peaks,
                    });
                }
                if rec {
                    host::post_if_started::<crate::recorder_overlay::RecorderWindow>(
                        RecorderCommand::Levels {
                            mic: lvl,
                            system: (lvl * 0.65).clamp(0., 1.),
                        },
                    );
                }
            }
        });
    }
}

struct WindowGroup {
    key: &'static str,
    title: &'static str,
    hint: &'static str,
    scenes: &'static [(&'static str, &'static str)],
}

const NATIVE_WINDOW_GROUPS: &[WindowGroup] = &[
    WindowGroup {
        key: "indicator",
        title: "语音输入胶囊",
        hint: "在 Windows 上，智能处理中可以把鼠标移到胶囊上、点一下，看悬停和点击的反馈；Mac 上胶囊不响应鼠标。",
        scenes: &[
            ("recording", "录音"),
            ("processing", "处理中"),
            ("smartProcessing", "智能处理"),
            ("fallback", "已复制，请粘贴"),
            ("notice", "通知"),
        ],
    },
    WindowGroup {
        key: "orb",
        title: "悬浮球",
        hint: "可以悬停、点击、右键和拖动；收起后回到原来的位置。",
        scenes: &[
            ("idle", "空闲"),
            ("armed", "待命"),
            ("positioning", "定位中"),
            ("moving", "移动中"),
            ("recording", "录音"),
            ("processing", "处理中"),
            ("smartProcessing", "智能处理"),
            ("success", "完成"),
            ("fallback", "已复制"),
            ("error", "出错"),
            ("cancelled", "已取消"),
            ("busy", "忙碌"),
            ("submitting", "发送中"),
            ("submitted", "已发送"),
        ],
    },
    WindowGroup {
        key: "subtitle",
        title: "实时字幕条",
        hint: "可以悬停看控制条、点锁定和重置、拖动；点关闭只收起字幕条。译文只在字幕设置里开了翻译时显示。",
        scenes: &[("original", "原文"), ("translated", "原文和译文")],
    },
    WindowGroup {
        key: "recorder",
        title: "会议录制条",
        hint: "可以拖动、悬停和点停止；点停止只收起录制条，拖到的位置不会保存。",
        scenes: &[
            ("recording", "录制中"),
            ("micLost", "麦克风断开"),
            ("systemLost", "电脑声音断开"),
        ],
    },
    WindowGroup {
        key: "answer",
        title: "智能助手回答窗",
        hint: "出现在指针附近。可以滚动、拖选和复制正文，在输入框打字，点展开前几轮和关闭；其余按钮在测试中不发请求。",
        scenes: &[
            ("short", "短结果"),
            ("thread", "多轮追问"),
            ("streaming", "生成中"),
            ("voice", "语音追问"),
            ("error", "出错"),
        ],
    },
    WindowGroup {
        key: "orbMenu",
        title: "悬浮球设置面板",
        hint: "贴着屏幕左侧中间出现。可以拖滑块、滚轮微调、点开关和按钮；测试中不改真实设置，点别处或按 Esc 收起。",
        scenes: &[("default", "默认"), ("error", "出错")],
    },
];

fn windows(s: Studio) -> View {
    let t = theme();
    let showing = signal(None::<(&'static str, &'static str)>);
    let err_msg = signal(String::new());

    cleanup(move || {
        if !s.preview {
            native_preview::stop_all(s);
        }
    });

    let mut body = view();
    for (group_id, grp) in NATIVE_WINDOW_GROUPS.iter().enumerate() {
        let win_key = grp.key;
        body = body
            .child(group(grp.title).pt(px(if group_id == 0 { 0. } else { 22. })))
            .child(line(grp.hint, 12., t.subtle).pb(px(8.)))
            .child(
                view().flex_row().flex_wrap().gap(px(8.)).children(
                    grp.scenes.iter().map(move |&(scene_key, label)| {
                        dynamic(move || {
                            let select = move || {
                                err_msg.set(String::new());
                                if !s.preview {
                                    if let Err(e) = native_preview::show(s, win_key, scene_key) {
                                        err_msg.set(e);
                                        return;
                                    }
                                }
                                showing.set(Some((win_key, scene_key)));
                            };
                            if showing.get() == Some((win_key, scene_key)) {
                                button(label, true, select).h(px(28.))
                            } else {
                                secondary(label, select).h(px(28.))
                            }
                        })
                    }),
                ),
            );
    }
    body.child(when(
        move || !err_msg.with(String::is_empty),
        move || line(err_msg.get(), 12., t.err).mt(px(12.)),
    ))
    .child(
        view()
            .items_start()
            .mt(px(20.))
            .child(button("收起", false, move || {
                err_msg.set(String::new());
                showing.set(None);
                if !s.preview {
                    native_preview::stop_all(s);
                }
            })),
    )
}

pub fn page(s: Studio, tab: usize) -> View {
    match tab {
        0 => collect(s),
        1 => view().child(dynamic(move || stats(s))),
        2 => view().child(dynamic(move || records(s))),
        3 => smart(s),
        4 => s.tools.bench[0].view(s),
        5 => windows(s),
        #[cfg(windows)]
        6 => crate::pointer::page(s),
        _ => s.tools.bench[1].view(s),
    }
}

#[cfg(windows)]
pub fn sample(s: Studio) {
    s.tools.runs.set(vec![Run {
        id: 1,
        time: "10:20:30".into(),
        kind: "听写".into(),
        outcome: "成功".into(),
        total: 3580,
        wait: Some(580),
        phases: vec![
            ("准备录音".into(), 120),
            ("录音".into(), 2880),
            ("收尾".into(), 35),
            (Stage::Recognize.status().into(), 150),
            (Stage::Process.status().into(), 390),
            (Stage::Rules.status().into(), 5),
        ],
        model: "SayIt-Polish 4B".into(),
        provider: "本地模型".into(),
        ..Default::default()
    }])
}

#[cfg(test)]
#[test]
fn timing_uses_nearest_rank_for_wait_percentiles() {
    assert_eq!(percentiles(vec![320, 280, 200, 180, 640]), [280, 640]);
}

#[cfg(test)]
#[test]
fn dev_api_host_and_token_guards_reject_rebinding_and_mismatch() {
    assert!(is_loopback_host("127.0.0.1:43210", 43210));
    assert!(is_loopback_host("localhost:8080", 8080));
    assert!(is_loopback_host("[::1]:8080", 8080));
    assert!(!is_loopback_host("127.0.0.1:9999", 43210));
    assert!(!is_loopback_host("localhost", 8080));
    assert!(!is_loopback_host("evil.com:8080", 8080));
    assert!(!is_loopback_host("[::1]evil.com", 8080));
    assert!(!is_loopback_host("127.0.0.1:abc", 8080));
    assert!(constant_time_eq(b"secret123", b"secret123"));
    assert!(!constant_time_eq(b"secret123", b"secret124"));
    assert!(!constant_time_eq(b"secret123", b"secret12"));
}
