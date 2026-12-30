//! 零 Tauri 依赖的进程内 Windows TSF 输入法宿主。
//!
//! 直接装配规范水杉引擎（`MsimeEngine`）、TSF 命名管道服务端（`IpcServerHandle`）、
//! 会话管理器与语音流式上屏桥接（`SessionManager` / `ImeCommitBridge`）、
//! 屏幕上下文热词注入服务（`ImeScreenContextService`）、水杉神经重排（`neural::Model`）
//! 以及基于 `providers::local_llm` 的 AI 语义重排 / 句末续写 / 错拼纠错控制器。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sayit_overlay_core::ime_candidate::{CandidateBadge, CandidateItem as OverlayCandidateItem};
use tokio_util::sync::CancellationToken;

use crate::active_app_context::{ActivationTarget, CaptureStatus, CapturedActiveAppContext};
use crate::application::learning::LearningRule;
use crate::ime::ai_completion::{self, ImeAiCompleter};
use crate::ime::ai_correction::ImeAiCorrector;
use crate::ime::ai_rerank::{self, ImeAiReranker};
use crate::ime::dictionary;
use crate::ime::installer_windows;
use crate::ime::ipc_windows::IpcServerHandle;
use crate::ime::msime::MsimeEngine;
use crate::ime::neural;
use crate::ime::pinyin_table::PinyinTable as CanonicalPinyinTable;
use crate::ime::protocol::{
    CandidatePayload as CanonicalCandidatePayload, CandidateSource as CanonicalCandidateSource,
    InputRect as CanonicalInputRect, KeyResponseData,
};
use crate::ime::screen_context::{self, ImeScreenContextService, ScreenContextHost};
use crate::ime::session::{
    CandidateUiUpdate as CanonicalCandidateUiUpdate, ImeCommitBridge as CanonicalImeCommitBridge,
    ImeSessionState, ImeSnippetEntry, LoopbackEngine, SessionEvent, SessionManager,
};
use crate::state::ImeSettings;

pub use crate::ime::ImeDownloadProgress;
pub use crate::providers::alibabacloud::HotwordEntry;
pub use sayit_overlay_core::ime_candidate::{AiHintState, CandidateAction, ImeCandidateViewModel};

// ---------- 公开数据结构与回调契约 ----------

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct ImeSnippet {
    pub trigger: String,
    pub aliases: Vec<String>,
    pub shortcut_code: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImeProgress {
    pub phase: String,
    pub filename: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct NeuralStatusUpdate {
    pub tier: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct DedicatedModelUpdate {
    pub model_name: Option<String>,
    pub on_gpu: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl From<CanonicalInputRect> for InputRect {
    fn from(r: CanonicalInputRect) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CandidateSource {
    #[default]
    Normal,
    ScreenHotword,
    AiReranked,
}

impl From<CanonicalCandidateSource> for CandidateSource {
    fn from(s: CanonicalCandidateSource) -> Self {
        match s {
            CanonicalCandidateSource::Normal => Self::Normal,
            CanonicalCandidateSource::ScreenHotword => Self::ScreenHotword,
            CanonicalCandidateSource::AiReranked => Self::AiReranked,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CandidatePayload {
    pub text: String,
    pub comment: String,
    pub label: String,
    pub source: CandidateSource,
}

impl From<CanonicalCandidatePayload> for CandidatePayload {
    fn from(c: CanonicalCandidatePayload) -> Self {
        Self {
            text: c.text,
            comment: c.comment,
            label: c.label,
            source: c.source.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CandidateResponse {
    pub preedit: String,
    pub cursor: i32,
    pub composing: bool,
    pub ascii_mode: bool,
    pub full_shape: bool,
    pub schema_id: String,
    pub schema_name: String,
    pub candidates: Vec<CandidatePayload>,
    pub highlighted: usize,
    pub page: usize,
    pub is_last_page: bool,
}

impl From<KeyResponseData> for CandidateResponse {
    fn from(r: KeyResponseData) -> Self {
        Self {
            preedit: r.preedit,
            cursor: r.cursor,
            composing: r.composing,
            ascii_mode: r.status.ascii_mode,
            full_shape: r.status.full_shape,
            schema_id: r.status.schema_id,
            schema_name: r.status.schema_name,
            candidates: r.candidates.into_iter().map(Into::into).collect(),
            highlighted: r.highlighted,
            page: r.page,
            is_last_page: r.is_last_page,
        }
    }
}

impl CandidateResponse {
    /// 转换为 `sayit-overlay-core` Direct2D 候选条视图模型，供宿主共享悬浮窗线程直接渲染。
    pub fn to_view_model(&self, ai_hint: AiHintState) -> ImeCandidateViewModel {
        let candidates = self
            .candidates
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let badge = match c.source {
                    CandidateSource::Normal => CandidateBadge::None,
                    CandidateSource::ScreenHotword => CandidateBadge::ScreenHotword,
                    CandidateSource::AiReranked => CandidateBadge::AiReranked,
                };
                OverlayCandidateItem {
                    label: if c.label.is_empty() {
                        (i + 1).to_string()
                    } else {
                        c.label.clone()
                    },
                    text: c.text.clone(),
                    comment: c.comment.clone(),
                    badge,
                }
            })
            .collect();
        ImeCandidateViewModel {
            preedit: self.preedit.clone(),
            cursor: self.cursor.max(0) as usize,
            candidates,
            highlighted: self.highlighted,
            page: self.page,
            has_prev_page: self.page > 0,
            has_next_page: !self.is_last_page,
            ascii_mode: self.ascii_mode,
            ai_hint,
        }
    }
}

#[derive(Clone, Debug)]
pub enum CandidateUiUpdate {
    Sync {
        response: CandidateResponse,
        caret: Option<InputRect>,
        ai_hint: AiHintState,
    },
    MoveCaret(InputRect),
    Hide,
}

impl From<CanonicalCandidateUiUpdate> for CandidateUiUpdate {
    fn from(update: CanonicalCandidateUiUpdate) -> Self {
        match update {
            CanonicalCandidateUiUpdate::Sync {
                response,
                caret,
                ai_hint,
            } => Self::Sync {
                response: response.into(),
                caret: caret.map(Into::into),
                ai_hint,
            },
            CanonicalCandidateUiUpdate::MoveCaret(rect) => Self::MoveCaret(rect.into()),
            CanonicalCandidateUiUpdate::Hide => Self::Hide,
        }
    }
}

/// 从水杉拼音库加载的完整单字读音表快照，供宿主快捷短语同音匹配与简拼编码复用。
#[derive(Clone)]
pub struct LoadedPinyinTable(CanonicalPinyinTable);

impl LoadedPinyinTable {
    pub fn encode_term(&self, term: &str) -> Option<String> {
        self.0.encode_term(term)
    }

    pub fn encode_initials(&self, term: &str) -> Option<String> {
        self.0.encode_initials(term)
    }

    pub fn encode_syllables(&self, term: &str) -> Option<Vec<String>> {
        self.0.encode_syllables(term)
    }

    pub fn is_cjk(ch: char) -> bool {
        crate::ime::pinyin_table::is_cjk(ch)
    }
}

/// 面向听写交付层（`VoiceImeController`）的语音原生流式预览与上屏桥接契约。
pub trait ImeCommitBridge: Send + Sync {
    fn active_ime_session_for_foreground(&self, foreground_hwnd: Option<u64>) -> Option<u64>;
    fn is_ime_session_active_for_foreground(
        &self,
        session_id: u64,
        foreground_hwnd: Option<u64>,
    ) -> bool;
    fn push_voice_composition(&self, session_id: u64, text: &str, cursor: i32)
        -> Result<(), String>;
    fn commit_voice_text(&self, session_id: u64, text: &str) -> Result<(), String>;
    fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String>;
}

struct SessionManagerCommitBridge(Arc<SessionManager>);

impl ImeCommitBridge for SessionManagerCommitBridge {
    fn active_ime_session_for_foreground(&self, foreground_hwnd: Option<u64>) -> Option<u64> {
        CanonicalImeCommitBridge::active_ime_session_for_foreground(
            self.0.as_ref(),
            foreground_hwnd,
        )
    }

    fn is_ime_session_active_for_foreground(
        &self,
        session_id: u64,
        foreground_hwnd: Option<u64>,
    ) -> bool {
        CanonicalImeCommitBridge::is_ime_session_active_for_foreground(
            self.0.as_ref(),
            session_id,
            foreground_hwnd,
        )
    }

    fn push_voice_composition(
        &self,
        session_id: u64,
        text: &str,
        cursor: i32,
    ) -> Result<(), String> {
        CanonicalImeCommitBridge::push_voice_composition(self.0.as_ref(), session_id, text, cursor)
    }

    fn commit_voice_text(&self, session_id: u64, text: &str) -> Result<(), String> {
        CanonicalImeCommitBridge::commit_voice_text(self.0.as_ref(), session_id, text)
    }

    fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String> {
        CanonicalImeCommitBridge::cancel_voice_composition(self.0.as_ref(), session_id)
    }
}

/// 宿主提供的屏幕上下文与黑名单/个人词库回调，供 `ImeScreenContextService` 零耦合驱动。
pub trait NativeScreenContextProvider: Send + Sync + 'static {
    fn blocked_apps(&self) -> Vec<String>;
    fn personal_lexicon(&self) -> (Vec<HotwordEntry>, Vec<LearningRule>);
    fn capture_native_text(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext;
    fn capture_window_ocr(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext;
}

#[derive(Clone, Default)]
pub struct ImeHostCallbacks {
    pub screen_context: Option<Arc<dyn NativeScreenContextProvider>>,
    pub on_candidate_update: Option<Arc<dyn Fn(CandidateUiUpdate) + Send + Sync>>,
    pub on_pinyin_loaded: Option<Arc<dyn Fn(LoadedPinyinTable) + Send + Sync>>,
    pub on_neural_status: Option<Arc<dyn Fn(NeuralStatusUpdate) + Send + Sync>>,
    pub on_dedicated_model_status: Option<Arc<dyn Fn(DedicatedModelUpdate) + Send + Sync>>,
}

struct NativeScreenContextHostAdapter {
    sessions: Arc<SessionManager>,
    msime_engine: Arc<Mutex<Option<Arc<MsimeEngine>>>>,
    provider: Option<Arc<dyn NativeScreenContextProvider>>,
}

impl ScreenContextHost for NativeScreenContextHostAdapter {
    fn ime_settings(&self) -> ImeSettings {
        self.sessions.current_settings()
    }

    fn active_msime_engine(&self) -> Option<Arc<MsimeEngine>> {
        self.msime_engine.lock().ok().and_then(|g| g.clone())
    }

    fn focused_session_snapshot(&self) -> Option<ImeSessionState> {
        self.sessions.focused_session_snapshot()
    }

    fn effective_blocked_apps(&self) -> Vec<String> {
        let user_list = self
            .provider
            .as_ref()
            .map(|p| p.blocked_apps())
            .unwrap_or_default();
        screen_context::merge_builtin_blocked_apps(user_list)
    }

    fn personal_lexicon(&self) -> (Vec<HotwordEntry>, Vec<LearningRule>) {
        self.provider
            .as_ref()
            .map(|p| p.personal_lexicon())
            .unwrap_or_default()
    }

    fn capture_native_text(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext {
        match &self.provider {
            Some(p) => p.capture_native_text(target, blocked, cancel),
            None => CapturedActiveAppContext {
                status: CaptureStatus::Empty,
                ..Default::default()
            },
        }
    }

    fn capture_window_ocr(
        &self,
        target: ActivationTarget,
        blocked: &[String],
        cancel: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext {
        match &self.provider {
            Some(p) => p.capture_window_ocr(target, blocked, cancel),
            None => CapturedActiveAppContext {
                status: CaptureStatus::Empty,
                ..Default::default()
            },
        }
    }
}

fn convert_snippets(items: Vec<ImeSnippet>) -> Vec<ImeSnippetEntry> {
    let pinyin = crate::application::snippets::shared_pinyin_table();
    let guard = pinyin.read().ok();
    items
        .into_iter()
        .filter(|s| !s.content.is_empty())
        .map(|s| {
            let shortcut_code =
                crate::application::snippets::normalize_shortcut_code(&s.shortcut_code);
            let mut trigger_pinyins = Vec::new();
            let mut trigger_initials = Vec::new();
            if let Some(table) = guard.as_deref() {
                for raw in
                    std::iter::once(s.trigger.as_str()).chain(s.aliases.iter().map(String::as_str))
                {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(py) = table.encode_term(trimmed) {
                        if !trigger_pinyins.contains(&py) {
                            trigger_pinyins.push(py);
                        }
                    }
                    if let Some(init) = table.encode_initials(trimmed) {
                        if init.len() >= 2 && !trigger_initials.contains(&init) {
                            trigger_initials.push(init);
                        }
                    }
                }
            }
            ImeSnippetEntry {
                trigger: s.trigger.trim().to_string(),
                shortcut_code,
                trigger_pinyins,
                trigger_initials,
                content: s.content,
            }
        })
        .collect()
}

// ---------- 静态安装 / 提权 CLI / 资源准备入口 ----------

/// 统一校验产品身份与目录隔离边界：
/// - 正式版允许系统级 TSF 操作（若传入 `data_root` 须为绝对路径）；
/// - 原生测试版转交 `installer_windows::ensure_nsh_ime_isolated` 强制拦截未隔离 DLL 与跨目录访问；
/// - 未知产品身份一律拒绝。
fn ensure_ime_product_allowed(product_id: &str, data_root: Option<&Path>) -> Result<(), String> {
    match product_id.trim() {
        crate::nsh_wire::PRODUCT_ID_PRODUCTION => {
            if let Some(root) = data_root {
                if !root.is_absolute() {
                    return Err("输入法数据目录必须为绝对路径".into());
                }
            }
            Ok(())
        }
        crate::nsh_wire::NSH_PRODUCT_ID => {
            installer_windows::ensure_nsh_ime_isolated(product_id, data_root)
        }
        other => Err(format!("未知的输入法产品身份「{other}」，已拒绝系统级操作")),
    }
}

fn check_cli_subcommand_for_args<I, S>(product_id: &str, args: I) -> Result<bool, (i32, String)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    match installer_windows::parse_cli_action(args) {
        Ok(None) => Ok(false),
        Ok(Some(action)) => {
            let check_root = match &action {
                installer_windows::ImeCliAction::Register { source_dir }
                    if product_id.trim() == crate::nsh_wire::NSH_PRODUCT_ID =>
                {
                    Some(source_dir.as_path())
                }
                _ => None,
            };
            if let Err(err) = ensure_ime_product_allowed(product_id, check_root) {
                return Err((2, err));
            }
            Ok(true)
        }
        Err(err) => {
            if let Err(iso_err) = ensure_ime_product_allowed(product_id, None) {
                return Err((2, iso_err));
            }
            Err((2, err))
        }
    }
}

/// 供 `main()` 顶部调用：按产品身份校验隔离边界；若以 `--ime-register` / `--ime-unregister` 提权子命令启动则执行并返回退出码。
pub fn handle_cli_subcommand_if_present_for(product_id: &str) -> Option<i32> {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    match check_cli_subcommand_for_args(product_id, &args) {
        Ok(false) => None,
        Ok(true) => installer_windows::handle_cli_subcommand_if_present(),
        Err((code, err)) => {
            eprintln!("[ime-cli] {err}");
            Some(code)
        }
    }
}

/// 正式版默认入口：以正式版身份检查并执行 `--ime-register` / `--ime-unregister` 提权子命令。
pub fn handle_cli_subcommand_if_present() -> Option<i32> {
    handle_cli_subcommand_if_present_for(crate::nsh_wire::PRODUCT_ID_PRODUCTION)
}

pub fn is_tsf_registered() -> bool {
    installer_windows::is_tsf_registered()
}

pub fn ensure_nsh_ime_isolated(product_id: &str, data_root: Option<&Path>) -> Result<(), String> {
    installer_windows::ensure_nsh_ime_isolated(product_id, data_root)
}

pub fn register_tsf(
    product_id: &str,
    data_root: &Path,
    mut on_progress: impl FnMut(ImeProgress),
) -> Result<bool, String> {
    ensure_ime_product_allowed(product_id, Some(data_root))?;
    if !data_root.is_absolute() {
        return Err("输入法数据目录必须为绝对路径".into());
    }
    on_progress(ImeProgress {
        phase: "downloading".into(),
        filename: "sayit-tsf".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
    });
    let cache_dir = crate::async_rt::block_on(installer_windows::ensure_tsf_dlls_cached_in(
        data_root,
        |p| {
            on_progress(ImeProgress {
                phase: "downloading".into(),
                filename: p.filename,
                downloaded_bytes: p.downloaded_bytes,
                total_bytes: p.total_bytes,
            });
        },
    ))?;
    crate::async_rt::block_on(dictionary::ensure_dictionary_ready_in(data_root, |p| {
        on_progress(ImeProgress {
            phase: "downloading".into(),
            filename: p.filename,
            downloaded_bytes: p.downloaded_bytes,
            total_bytes: p.total_bytes,
        });
    }))?;
    on_progress(ImeProgress {
        phase: "registering".into(),
        filename: String::new(),
        downloaded_bytes: 0,
        total_bytes: 0,
    });
    installer_windows::invoke_elevated_register(&cache_dir)?;
    Ok(installer_windows::is_tsf_registered())
}

pub fn unregister_tsf(
    product_id: &str,
    mut on_progress: impl FnMut(ImeProgress),
) -> Result<bool, String> {
    ensure_ime_product_allowed(product_id, None)?;
    if installer_windows::is_tsf_registered() {
        on_progress(ImeProgress {
            phase: "unregistering".into(),
            filename: String::new(),
            downloaded_bytes: 0,
            total_bytes: 0,
        });
        installer_windows::invoke_elevated_unregister()?;
    }
    Ok(installer_windows::is_tsf_registered())
}

pub fn ensure_grammar_model(
    data_root: &Path,
    on_progress: impl FnMut(ImeDownloadProgress),
) -> Result<PathBuf, String> {
    if !data_root.is_absolute() {
        return Err("输入法数据目录必须为绝对路径".into());
    }
    crate::async_rt::block_on(dictionary::ensure_grammar_model_ready_in(
        data_root,
        on_progress,
    ))
}

// ---------- 进程内完整 Windows TSF 输入法宿主 ----------

pub struct NativeImeHost {
    sessions: Arc<SessionManager>,
    screen_context: Arc<ImeScreenContextService>,
    ai_reranker: Arc<ImeAiReranker>,
    ai_completer: Arc<ImeAiCompleter>,
    ai_corrector: Arc<ImeAiCorrector>,
    msime_engine: Arc<Mutex<Option<Arc<MsimeEngine>>>>,
    server: Mutex<Option<IpcServerHandle>>,
    data_root: Mutex<Option<PathBuf>>,
    callbacks: Mutex<ImeHostCallbacks>,
    neural_io: Arc<tokio::sync::Mutex<()>>,
    neural_cancel: Mutex<Option<CancellationToken>>,
    llm_io: Arc<tokio::sync::Mutex<()>>,
    llm_gen: Arc<AtomicU64>,
}

impl Default for NativeImeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeImeHost {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(SessionManager::default()),
            screen_context: Arc::new(ImeScreenContextService::default()),
            ai_reranker: Arc::new(ImeAiReranker::default()),
            ai_completer: Arc::new(ImeAiCompleter::default()),
            ai_corrector: Arc::new(ImeAiCorrector::default()),
            msime_engine: Arc::new(Mutex::new(None)),
            server: Mutex::new(None),
            data_root: Mutex::new(None),
            callbacks: Mutex::new(ImeHostCallbacks::default()),
            neural_io: Arc::new(tokio::sync::Mutex::new(())),
            neural_cancel: Mutex::new(None),
            llm_io: Arc::new(tokio::sync::Mutex::new(())),
            llm_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn is_tsf_registered() -> bool {
        is_tsf_registered()
    }

    pub fn handle_cli_subcommand_if_present_for(product_id: &str) -> Option<i32> {
        handle_cli_subcommand_if_present_for(product_id)
    }

    pub fn handle_cli_subcommand_if_present() -> Option<i32> {
        handle_cli_subcommand_if_present()
    }

    pub fn register_tsf(
        product_id: &str,
        data_root: &Path,
        on_progress: impl FnMut(ImeProgress),
    ) -> Result<bool, String> {
        register_tsf(product_id, data_root, on_progress)
    }

    pub fn unregister_tsf(
        product_id: &str,
        on_progress: impl FnMut(ImeProgress),
    ) -> Result<bool, String> {
        unregister_tsf(product_id, on_progress)
    }

    /// 启动进程内完整 TSF 输入法服务，返回已监听的 Named Pipe 名称。
    pub fn start(
        &self,
        product_id: &str,
        data_root: PathBuf,
        settings: ImeSettings,
        snippets: Vec<ImeSnippet>,
        callbacks: ImeHostCallbacks,
        mut on_progress: impl FnMut(ImeProgress),
    ) -> Result<String, String> {
        ensure_ime_product_allowed(product_id, Some(&data_root))?;
        if !data_root.is_absolute() {
            return Err("输入法数据目录必须为绝对路径".into());
        }
        if !installer_windows::is_tsf_registered() {
            return Err("系统输入法尚未注册，请先开启以完成注册".into());
        }

        // 先停止可能存在的旧实例，释放水杉学习库与管道句柄后再加载新词库。
        self.stop();

        let manifest = dictionary::load_ime_pack_manifest()?;
        let dirs = dictionary::default_ime_dirs(&data_root)?;
        if !dictionary::dictionary_ready(&dirs, &manifest.components.dictionary) {
            crate::async_rt::block_on(dictionary::ensure_dictionary_ready_in(&data_root, |p| {
                on_progress(ImeProgress {
                    phase: "downloading".into(),
                    filename: p.filename,
                    downloaded_bytes: p.downloaded_bytes,
                    total_bytes: p.total_bytes,
                });
            }))?;
        }

        let resources = dirs.resources.clone();
        let readings = crate::ime::hotword_extractor::PinyinTable::load_from_resources(&resources)
            .map_err(|e| format!("读取水杉单字拼音失败：{e}"))?;
        crate::application::snippets::refresh_shared_pinyin(readings.clone());
        self.screen_context.reload_pinyin_table(readings.clone());
        if let Some(cb) = &callbacks.on_pinyin_loaded {
            cb(LoadedPinyinTable(readings));
        }

        let normalized = settings.normalized();
        let blocked_provider = callbacks.screen_context.clone();
        let engine = Arc::new(MsimeEngine::open(dirs, normalized.clone(), move |app_name| {
            let user_blocked = blocked_provider
                .as_ref()
                .map(|p| p.blocked_apps())
                .unwrap_or_default();
            let effective = screen_context::merge_builtin_blocked_apps(user_blocked);
            screen_context::is_app_blocked(app_name, &effective)
        })?);

        if let Ok(mut slot) = self.msime_engine.lock() {
            *slot = Some(Arc::clone(&engine));
        }
        if let Ok(mut slot) = self.data_root.lock() {
            *slot = Some(data_root.clone());
        }
        if let Ok(mut slot) = self.callbacks.lock() {
            *slot = callbacks.clone();
        }

        self.ai_reranker.reload_lexicon(&resources);
        self.sessions.set_settings(normalized.clone());
        self.sessions.set_snippets(convert_snippets(snippets));
        self.sessions.set_engine(engine);

        if let Some(cb) = callbacks.on_candidate_update.clone() {
            self.sessions
                .set_candidate_observer(Some(Arc::new(move |update| {
                    cb(update.into());
                })));
        } else {
            self.sessions.set_candidate_observer(None);
        }

        self.install_session_event_observer(callbacks.screen_context.clone());

        self.sessions.set_enabled(normalized.enabled);
        let server = match IpcServerHandle::start(Arc::clone(&self.sessions)) {
            Ok(srv) => srv,
            Err(err) => {
                self.stop();
                return Err(err);
            }
        };
        let pipe_name = server.pipe_name().to_string();
        if let Ok(mut guard) = self.server.lock() {
            *guard = Some(server);
        }

        self.sync_ime_llm_model(None);
        self.trigger_neural(&normalized);

        Ok(pipe_name)
    }

    fn install_session_event_observer(
        &self,
        screen_provider: Option<Arc<dyn NativeScreenContextProvider>>,
    ) {
        let sessions_ref = Arc::clone(&self.sessions);
        let msime_slot = Arc::clone(&self.msime_engine);
        let screen_ctx = Arc::clone(&self.screen_context);
        let reranker = Arc::clone(&self.ai_reranker);
        let completer = Arc::clone(&self.ai_completer);
        let corrector = Arc::clone(&self.ai_corrector);

        let is_blocked_app = {
            let provider = screen_provider.clone();
            move |app_name: &str| {
                let user = provider
                    .as_ref()
                    .map(|p| p.blocked_apps())
                    .unwrap_or_default();
                let effective = screen_context::merge_builtin_blocked_apps(user);
                screen_context::is_app_blocked(app_name, &effective)
            }
        };

        self.sessions.set_event_observer(Some(Arc::new(move |event| match event {
            SessionEvent::FocusIn(sess) => {
                reranker.bump_generation(sess.session_id);
                completer.bump_generation(sess.session_id);
                corrector.bump_generation(sess.session_id);
                let host: Arc<dyn ScreenContextHost> = Arc::new(NativeScreenContextHostAdapter {
                    sessions: Arc::clone(&sessions_ref),
                    msime_engine: Arc::clone(&msime_slot),
                    provider: screen_provider.clone(),
                });
                screen_ctx.on_session_focus_in_with_host(host, &sess);
            }
            SessionEvent::FocusOut(sid) => {
                reranker.bump_generation(sid);
                completer.bump_generation(sid);
                corrector.bump_generation(sid);
                screen_ctx.on_focus_lost();
            }
            SessionEvent::SessionRemoved(sid) => {
                reranker.clear_session(sid);
                completer.clear_session(sid);
                corrector.clear_session(sid);
            }
            SessionEvent::KeyActivity {
                session,
                key_revision,
                response,
                recent_committed,
                suppress_rerank,
            } => {
                reranker.bump_generation(session.session_id);
                completer.bump_generation(session.session_id);
                corrector.bump_generation(session.session_id);
                if session.is_protected() || is_blocked_app(&session.app_name) {
                    let msime = msime_slot.lock().ok().and_then(|g| g.clone());
                    screen_ctx.clear_all(msime.as_deref());
                    return;
                }
                let settings = sessions_ref.current_settings();
                let cached_screen = screen_ctx.cached_context();
                if !suppress_rerank {
                    let has_context = !recent_committed.trim().is_empty()
                        || cached_screen
                            .as_ref()
                            .is_some_and(|c| !c.summary.trim().is_empty());
                    if ai_rerank::should_trigger_rerank(&settings, &session, &response, has_context)
                    {
                        let sessions_cb = Arc::clone(&sessions_ref);
                        reranker.schedule(
                            session.session_id,
                            key_revision,
                            response,
                            cached_screen.clone(),
                            recent_committed.clone(),
                            move |sid, rev, result| {
                                let _ = sessions_cb.apply_ai_rerank(sid, rev, result);
                            },
                        );
                    }
                }
                if ai_completion::should_trigger_completion(
                    &settings,
                    &session,
                    &recent_committed,
                    cached_screen.as_ref(),
                ) {
                    let sessions_cb = Arc::clone(&sessions_ref);
                    completer.schedule(
                        session.session_id,
                        key_revision,
                        recent_committed,
                        cached_screen,
                        move |sid, rev, ghost| {
                            let _ = sessions_cb.apply_ai_completion(sid, rev, ghost);
                        },
                    );
                }
            }
            SessionEvent::CorrectionRequested {
                session,
                key_revision,
                input,
            } => {
                reranker.bump_generation(session.session_id);
                completer.bump_generation(session.session_id);
                if session.is_protected() || is_blocked_app(&session.app_name) {
                    let msime = msime_slot.lock().ok().and_then(|g| g.clone());
                    screen_ctx.clear_all(msime.as_deref());
                    let _ =
                        sessions_ref.apply_ai_correction(session.session_id, key_revision, None);
                    return;
                }
                let cached_screen = screen_ctx.cached_context();
                let sessions_cb = Arc::clone(&sessions_ref);
                corrector.trigger(
                    session.session_id,
                    key_revision,
                    input,
                    cached_screen,
                    move |sid, rev, suggestion| {
                        let _ = sessions_cb.apply_ai_correction(sid, rev, suggestion);
                    },
                );
            }
        })));
    }

    pub fn update_settings(&self, settings: ImeSettings) -> Result<(), String> {
        let normalized = settings.normalized();
        self.sessions.set_settings(normalized.clone());
        self.sessions.set_enabled(normalized.enabled);
        if let Some(engine) = self.active_msime_engine() {
            engine.reconfigure(normalized.clone())?;
            if !normalized.screen_hotwords_enabled {
                self.screen_context.clear_all(Some(engine.as_ref()));
                let provider = self
                    .callbacks
                    .lock()
                    .ok()
                    .and_then(|c| c.screen_context.clone());
                if let Some(provider) = provider {
                    let (global_hotwords, learning_rules) = provider.personal_lexicon();
                    self.screen_context.refresh_personal_hotwords_with(
                        &global_hotwords,
                        &learning_rules,
                        engine.as_ref(),
                    );
                }
            }
        } else if !normalized.screen_hotwords_enabled {
            self.screen_context.clear_all(None);
        }
        self.sync_ime_llm_model(None);
        self.trigger_neural(&normalized);
        Ok(())
    }

    pub fn update_snippets(&self, snippets: Vec<ImeSnippet>) {
        self.sessions.set_snippets(convert_snippets(snippets));
    }

    /// 同步专属轻量 0.6B 输入法模型进程生命周期；传 `None` 时自动扫描 `<data_root>/ime/models/`。
    /// 经 `llm_io` 与递增代次 `llm_gen` 串行化启停，防止快速切换导致旧代次误卸载新模型或覆盖 UI 状态。
    pub fn sync_ime_llm_model(&self, model_path: Option<PathBuf>) {
        let settings = self.sessions.current_settings();
        let should_run = settings.enabled
            && (settings.ranking_mode.uses_sayit()
                || settings.ai_correction_enabled
                || settings.ai_completion_enabled);
        let notify = self
            .callbacks
            .lock()
            .ok()
            .and_then(|c| c.on_dedicated_model_status.clone());
        let io_lock = Arc::clone(&self.llm_io);
        let gen_ref = Arc::clone(&self.llm_gen);
        if !should_run {
            let generation = self.llm_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            crate::async_rt::spawn(async move {
                let _guard = io_lock.lock().await;
                if gen_ref.load(Ordering::Acquire) != generation {
                    return;
                }
                let _ = crate::async_rt::spawn_blocking(
                    crate::providers::local_llm::release_ime_model,
                )
                .await;
                if gen_ref.load(Ordering::Acquire) != generation {
                    return;
                }
                if let Some(cb) = notify {
                    cb(DedicatedModelUpdate {
                        model_name: None,
                        on_gpu: false,
                        error: None,
                    });
                }
            });
            return;
        }
        let resolved = model_path.or_else(|| {
            let root = self.data_root.lock().ok().and_then(|g| g.clone())?;
            let dirs = dictionary::default_ime_dirs(&root).ok()?;
            dictionary::find_dedicated_ime_model(&dirs.models_dir)
        });
        let Some(path) = resolved else {
            return;
        };
        let generation = self.llm_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let screen_ctx = Arc::clone(&self.screen_context);
        crate::async_rt::spawn(async move {
            let _guard = io_lock.lock().await;
            if gen_ref.load(Ordering::Acquire) != generation {
                return;
            }
            match crate::providers::local_llm::ensure_ime_model_loaded(path).await {
                Ok((name, on_gpu)) => {
                    if gen_ref.load(Ordering::Acquire) != generation {
                        return;
                    }
                    if let Some(cb) = &notify {
                        cb(DedicatedModelUpdate {
                            model_name: Some(name),
                            on_gpu,
                            error: None,
                        });
                    }
                    if on_gpu {
                        let (warm_key, warm_prefix) = screen_ctx
                            .cached_context()
                            .filter(|ctx| !ctx.summary.is_empty())
                            .map(|ctx| {
                                (
                                    ctx.context_key,
                                    screen_context::format_llm_screen_prefix(&ctx.summary),
                                )
                            })
                            .unwrap_or_else(|| {
                                (
                                    ai_rerank::DEFAULT_RERANK_PREFIX_KEY.to_string(),
                                    ai_rerank::DEFAULT_RERANK_HEAD.to_string(),
                                )
                            });
                        let _ =
                            crate::providers::local_llm::warm_ime_prefix(warm_key, warm_prefix)
                                .await;
                    }
                }
                Err(err) => {
                    if gen_ref.load(Ordering::Acquire) != generation {
                        return;
                    }
                    crate::application::diagnostics::event(
                        "warn",
                        "imeLlm.loadFailed",
                        serde_json::json!({ "error": err }),
                    );
                    if let Some(cb) = &notify {
                        cb(DedicatedModelUpdate {
                            model_name: None,
                            on_gpu: false,
                            error: Some(err),
                        });
                    }
                }
            }
        });
    }

    fn cancel_neural_load(&self) {
        if let Some(prev) = self
            .neural_cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            prev.cancel();
        }
    }

    fn trigger_neural(&self, settings: &ImeSettings) {
        self.cancel_neural_load();
        let notify = self
            .callbacks
            .lock()
            .ok()
            .and_then(|c| c.on_neural_status.clone());
        if !settings.enabled || !settings.ranking_mode.uses_msime() {
            if let Some(cb) = notify {
                cb(NeuralStatusUpdate {
                    tier: None,
                    error: None,
                });
            }
            return;
        }
        let Some(engine) = self.active_msime_engine() else {
            return;
        };
        if let Some(Ok(tier)) = engine.model_status() {
            if let Some(cb) = notify {
                cb(NeuralStatusUpdate {
                    tier: Some(tier.to_string()),
                    error: None,
                });
            }
            return;
        }
        let Some(data_root) = self.data_root.lock().ok().and_then(|g| g.clone()) else {
            return;
        };
        let token = CancellationToken::new();
        *self.neural_cancel.lock().unwrap_or_else(|e| e.into_inner()) = Some(token.clone());
        let io_lock = Arc::clone(&self.neural_io);
        crate::async_rt::spawn(async move {
            let _guard = io_lock.lock().await;
            if token.is_cancelled() {
                return;
            }
            let result = neural::Model::prepare_in(&data_root, &token).await;
            if token.is_cancelled() {
                return;
            }
            let status = match &result {
                Ok(model) => NeuralStatusUpdate {
                    tier: Some(model.tier.to_string()),
                    error: None,
                },
                Err(err) => {
                    crate::application::diagnostics::event(
                        "warn",
                        "ime.msime.neuralFailed",
                        serde_json::json!({ "error": err }),
                    );
                    NeuralStatusUpdate {
                        tier: None,
                        error: Some(err.clone()),
                    }
                }
            };
            engine.set_model(result);
            if let Some(cb) = notify {
                cb(status);
            }
        });
    }

    pub fn handle_candidate_bar_action(&self, action: CandidateAction) {
        self.sessions.handle_candidate_bar_action(action);
    }

    pub fn stop(&self) {
        self.cancel_neural_load();
        self.llm_gen.fetch_add(1, Ordering::AcqRel);
        self.sessions.set_enabled(false);
        self.sessions.set_event_observer(None);
        self.sessions.set_candidate_observer(None);
        if let Some(server) = self.server.lock().ok().and_then(|mut g| g.take()) {
            // 同步等待旧 NamedPipeServer 句柄彻底释放，防止紧随其后的重启撞 `first_pipe_instance` 竞态。
            crate::async_rt::block_on(server.stop_async());
        }
        let engine = self.msime_engine.lock().ok().and_then(|mut g| g.take());
        self.screen_context.clear_all(engine.as_deref());
        self.sessions
            .set_engine(Arc::new(LoopbackEngine::default()));
        if let Some(engine) = engine {
            engine.release();
        }
        let llm_io = Arc::clone(&self.llm_io);
        crate::async_rt::block_on(async move {
            let _guard = llm_io.lock().await;
            let _ =
                crate::async_rt::spawn_blocking(crate::providers::local_llm::release_ime_model)
                    .await;
        });
    }

    fn active_msime_engine(&self) -> Option<Arc<MsimeEngine>> {
        self.msime_engine.lock().ok().and_then(|g| g.clone())
    }

    pub fn active_sessions(&self) -> usize {
        self.sessions.active_session_count()
    }

    pub fn focused_app(&self) -> Option<String> {
        self.sessions
            .focused_session_snapshot()
            .map(|s| s.app_name)
    }

    pub fn is_running(&self) -> bool {
        self.server
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(IpcServerHandle::is_alive))
            .unwrap_or(false)
    }

    pub fn pipe_name(&self) -> Option<String> {
        self.server.lock().ok().and_then(|g| {
            g.as_ref()
                .filter(|s| s.is_alive())
                .map(|s| s.pipe_name().to_string())
        })
    }

    pub fn neural_status(&self) -> NeuralStatusUpdate {
        match self.active_msime_engine().and_then(|e| e.model_status()) {
            Some(Ok(tier)) => NeuralStatusUpdate {
                tier: Some(tier.to_string()),
                error: None,
            },
            Some(Err(err)) => NeuralStatusUpdate {
                tier: None,
                error: Some(err),
            },
            None => NeuralStatusUpdate::default(),
        }
    }

    pub fn dedicated_model(&self) -> Option<String> {
        crate::providers::local_llm::active_ime_model_name()
            .and_then(|(name, gpu)| gpu.then_some(name))
    }

    pub fn commit_bridge(&self) -> Arc<dyn ImeCommitBridge> {
        Arc::new(SessionManagerCommitBridge(Arc::clone(&self.sessions)))
    }
}

impl Drop for NativeImeHost {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_host_rejects_nsh_beta_and_unknown_product_id_at_all_entry_points() {
        let beta_root = PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit.nshbeta");
        let prod_root = PathBuf::from(r"C:\Users\example\AppData\Local\com.henjicc.sayit");

        let reg_err = register_tsf(crate::nsh_wire::NSH_PRODUCT_ID, &beta_root, |_| {})
            .expect_err("测试版不得允许系统级 TSF 注册");
        assert!(reg_err.contains("sayit-tsf"), "unexpected error: {reg_err}");

        let unreg_err = unregister_tsf(crate::nsh_wire::NSH_PRODUCT_ID, |_| {})
            .expect_err("测试版不得允许系统级 TSF 卸载");
        assert!(
            unreg_err.contains("sayit-tsf"),
            "unexpected error: {unreg_err}"
        );

        let host = NativeImeHost::new();
        let start_err = host
            .start(
                crate::nsh_wire::NSH_PRODUCT_ID,
                beta_root.clone(),
                ImeSettings::default(),
                Vec::new(),
                ImeHostCallbacks::default(),
                |_| {},
            )
            .expect_err("测试版不得启动正式版共享命名管道输入法宿主");
        assert!(
            start_err.contains("sayit-tsf"),
            "unexpected error: {start_err}"
        );

        assert!(
            register_tsf("com.example.unknown", &beta_root, |_| {})
                .unwrap_err()
                .contains("未知")
        );
        assert!(
            unregister_tsf("com.example.unknown", |_| {})
                .unwrap_err()
                .contains("未知")
        );
        assert!(
            host.start(
                "com.example.unknown",
                beta_root.clone(),
                ImeSettings::default(),
                Vec::new(),
                ImeHostCallbacks::default(),
                |_| {},
            )
            .unwrap_err()
            .contains("未知")
        );

        // CLI 提权子命令守卫：常规启动放行；测试版/未知身份的注册与卸载返回退出码 2；正式版允许执行。
        assert_eq!(
            check_cli_subcommand_for_args(crate::nsh_wire::NSH_PRODUCT_ID, ["sayit.exe"]).unwrap(),
            false
        );
        assert_eq!(
            check_cli_subcommand_for_args(
                crate::nsh_wire::NSH_PRODUCT_ID,
                [
                    "sayit.exe",
                    "--ime-register",
                    "--source-dir",
                    r"C:\Users\example\cache",
                ],
            )
            .unwrap_err()
            .0,
            2
        );
        assert_eq!(
            check_cli_subcommand_for_args(
                crate::nsh_wire::NSH_PRODUCT_ID,
                ["sayit.exe", "--ime-unregister"],
            )
            .unwrap_err()
            .0,
            2
        );
        assert_eq!(
            check_cli_subcommand_for_args("com.example.unknown", ["sayit.exe", "--ime-unregister"])
                .unwrap_err()
                .0,
            2
        );
        assert_eq!(
            check_cli_subcommand_for_args(
                crate::nsh_wire::PRODUCT_ID_PRODUCTION,
                ["sayit.exe", "--ime-unregister"],
            )
            .unwrap(),
            true
        );
        assert!(
            ensure_ime_product_allowed(
                crate::nsh_wire::PRODUCT_ID_PRODUCTION,
                Some(Path::new("relative/ime")),
            )
            .is_err()
        );
        assert!(
            ensure_ime_product_allowed(crate::nsh_wire::PRODUCT_ID_PRODUCTION, Some(&prod_root))
                .is_ok()
        );
    }
}
