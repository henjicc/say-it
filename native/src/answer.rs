use crate::{
    application::{Page, Recognition, Service},
    engine::{Source, Task},
    overlay_host as host,
    state::Studio,
};
use nsh_core::prelude::*;
use sayit_overlay_core::{
    answer::{
        Answer, AnswerAction, AnswerStep, AnswerView, CapsuleAnchor, CapsulePhase, Citation,
        Command, HistoryItem, MotionKind, PermissionPrompt, StepState, Turn,
    },
    assistant_dock::{
        AssistantDock, DockAction, DockBubble, DockCommand, DockEdge, DockStatus, MAX_BUBBLES,
        compute_dock_bounds, predict_dock_pill_screen_rect, snap_dock_to_nearest_edge,
    },
    canvas::TextEngine,
    geom::PxRect,
    look::{Look, Tone},
    spec::{OverlaySpec, Placement},
};
use std::sync::OnceLock;

enum Action {
    Card(String, AnswerAction),
    Switch {
        from: String,
        draft: String,
        to: String,
    },
    Dock(DockAction),
}
static ACTIONS: OnceLock<tokio::sync::mpsc::UnboundedSender<Action>> = OnceLock::new();
fn dispatch(action: Action) {
    if ACTIONS
        .get()
        .is_some_and(|sender| sender.send(action).is_err())
    {
        eprintln!("[assistant] 窗口操作通道已关闭")
    }
}

// 动作归属取自真正显示在悬浮窗线程上的会话，避免两个消息队列交错时串发；
// 紧凑胶囊态不触发 `with_draft_switch`，由 `CAPSULE_SESSION_ID` 同步当前胶囊会话 ID。
thread_local! {
    static ACTIVE_CARD:std::cell::RefCell<String>=const{std::cell::RefCell::new(String::new())};
}
static CAPSULE_SESSION_ID: OnceLock<std::sync::Mutex<String>> = OnceLock::new();
fn set_capsule_session_id(id: &str) {
    if let Ok(mut guard) = CAPSULE_SESSION_ID
        .get_or_init(|| std::sync::Mutex::new(String::new()))
        .lock()
    {
        guard.clear();
        guard.push_str(id);
    }
}
fn clear_capsule_session_id() {
    set_capsule_session_id("");
}
fn capsule_session_id() -> String {
    CAPSULE_SESSION_ID
        .get()
        .and_then(|m| m.lock().ok())
        .map(|g| g.clone())
        .unwrap_or_default()
}
pub(crate) struct Card;
impl OverlaySpec for Card {
    const NAME: &'static str = "sayit-nsh-answer";
    const TITLE: &'static str = crate::identity::TITLE_ANSWER;
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    const FOCUSABLE: bool = true;
    const GPU_COMPOSITION: bool = true;
    type Command = Command;
    type Action = AnswerAction;
    type Model<T: TextEngine + 'static> = Answer<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> Answer<T::Layout> {
        Answer::new(dpi, look).with_draft_switch(|from, draft, to| {
            ACTIVE_CARD.with(|id| id.replace(to.into()));
            dispatch(Action::Switch {
                from: from.into(),
                draft: draft.into(),
                to: to.into(),
            });
        })
    }
    fn dispatch(action: AnswerAction) {
        let id = if matches!(
            action,
            AnswerAction::CapsuleTakenOver
                | AnswerAction::ExpandCapsule
                | AnswerAction::StopVoice
                | AnswerAction::CancelVoice
        ) {
            let cap = capsule_session_id();
            if !cap.is_empty() {
                cap
            } else {
                ACTIVE_CARD.with(|id| id.borrow().clone())
            }
        } else {
            ACTIVE_CARD.with(|id| id.borrow().clone())
        };
        dispatch(Action::Card(id, action));
    }
}
struct Dock;
impl OverlaySpec for Dock {
    const NAME: &'static str = "sayit-nsh-assistant-dock";
    const TITLE: &'static str = crate::identity::TITLE_ANSWER_BUBBLE;
    const PLACEMENT: Placement = Placement::Free;
    const CLICK_THROUGH: bool = false;
    const FOCUSABLE: bool = false;
    type Command = DockCommand;
    type Action = DockAction;
    type Model<T: TextEngine + 'static> = AssistantDock<T::Layout>;
    fn model<T: TextEngine + 'static>(dpi: u32, look: &Look) -> AssistantDock<T::Layout> {
        AssistantDock::new(dpi, look)
    }
    fn dispatch(action: DockAction) {
        dispatch(Action::Dock(action));
    }
}

fn localize_view_for(locale: crate::i18n::Locale, mut view: AnswerView) -> AnswerView {
    view.label = crate::i18n::t_for(locale, &view.label).into_owned();
    for step in &mut view.steps {
        step.label = crate::i18n::t_for(locale, &step.label).into_owned();
    }
    if let Some(err) = view.error.as_deref() {
        view.error = Some(crate::i18n::t_for(locale, err).into_owned());
    }
    if let Some(perm) = view.pending_permission.as_mut() {
        perm.title = crate::i18n::t_for(locale, &perm.title).into_owned();
    }
    view
}

fn localize_command_for(locale: crate::i18n::Locale, command: Command) -> Command {
    match command {
        Command::Show {
            view,
            pointer,
            work,
            focus,
            motion,
            dock_rect,
            open_history,
        } => Command::Show {
            view: localize_view_for(locale, view),
            pointer,
            work,
            focus,
            motion,
            dock_rect,
            open_history,
        },
        Command::Update(view) => Command::Update(localize_view_for(locale, view)),
        Command::ShowCapsule {
            phase,
            text,
            pointer,
            work,
            anchor,
        } => Command::ShowCapsule {
            phase,
            text: if phase == CapsulePhase::Listening || text.is_empty() {
                text
            } else {
                crate::i18n::t_for(locale, &text).into_owned()
            },
            pointer,
            work,
            anchor,
        },
        Command::UpdateCapsule { phase, text } => Command::UpdateCapsule {
            phase,
            text: if phase == CapsulePhase::Listening || text.is_empty() {
                text
            } else {
                crate::i18n::t_for(locale, &text).into_owned()
            },
        },
        other => other,
    }
}

fn post(command: Command) {
    host::post::<Card>(localize_command_for(crate::i18n::current(), command))
}
fn hide_dock() {
    host::post_if_started::<Dock>(DockCommand::HideImmediate)
}
fn set_dock_add_hidden(hidden: bool) {
    host::post_if_started::<Dock>(DockCommand::SetAddHidden(hidden))
}
pub(crate) fn look(
    dark: bool,
    follow_system: bool,
    colors: crate::application::Colors,
    orb: &crate::application::OrbAppearance,
) -> Look {
    #[cfg(target_os = "macos")]
    let mut look = Look::MACOS_DEFAULT;
    #[cfg(not(target_os = "macos"))]
    let mut look = Look::WINDOWS_LEGACY;
    use sayit_overlay_core::look::Locale;
    look.locale = match crate::i18n::current() {
        crate::i18n::Locale::ZhHans => Locale::ZhHans,
        crate::i18n::Locale::ZhHant => Locale::ZhHant,
        crate::i18n::Locale::En => Locale::En,
    };
    let rgb = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    look.theme.tone = if dark { Tone::Dark } else { Tone::Light };
    look.theme.accent = rgb(colors.accent);
    let default_bg = if follow_system {
        if dark { [18, 18, 18] } else { [248, 249, 251] }
    } else if dark {
        [17, 19, 24]
    } else {
        [246, 248, 251]
    };
    look.theme.custom_background = (!colors.soft).then(|| {
        colors
            .background
            .filter(|&c| crate::widgets::same_tone(c, dark))
            .map(rgb)
            .unwrap_or(default_bg)
    });
    #[cfg(target_os = "macos")]
    {
        use sayit_overlay_core::look::{Glass, GlassMaterial};
        look.glass = orb.glass_enabled.then(|| Glass {
            material: match orb.glass_material.as_str() {
                "underWindow" | "underWindowBackground" => GlassMaterial::UnderWindow,
                "content" | "popover" => GlassMaterial::Content,
                _ => GlassMaterial::Sidebar,
            },
            tint_percent: orb.glass_tint.clamp(0, 40) as u8,
            border_percent: orb.glass_border.clamp(0, 30) as u8,
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = orb;
    look
}

#[derive(Clone, Copy)]
struct Monitor {
    pointer: (i32, i32),
    work: PxRect,
    scale: f64,
}
fn monitor() -> Result<Monitor, String> {
    let anchor = host::cursor_anchor().ok_or("无法获取鼠标位置")?;
    let (work, _, dpi) = host::monitor_metrics_for_anchor(anchor);
    Ok(Monitor {
        pointer: anchor.px,
        work,
        scale: f64::from(dpi.max(96)) / 96.,
    })
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Mode {
    #[default]
    Closed,
    Capsule,
    Open,
    Folding,
    Folded,
    Expanding,
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Pending {
    #[default]
    None,
    Question,
    FollowUp,
    Discard,
}
struct Parked {
    view: AnswerView,
    unread: bool,
    history_id: Option<uuid::Uuid>,
    service: Option<Service>,
    acp_session: Option<crate::engine::AcpResumeInfo>,
    screen_target: Option<crate::context::ScreenCaptureTarget>,
    precaptured_screen: Option<String>,
    precaptured_screen_text: Option<String>,
    insert_target: Option<crate::delivery::VerifiedInputTarget>,
    edit_mode: bool,
    local_edit_origin: bool,
    edit_command: String,
    edit_selection: String,
    app_name: String,
    app_candidates: Vec<String>,
    sensitive: bool,
    pending: Pending,
    ask_cancel: Option<std::sync::Arc<crate::cancellation::CancellationFlag>>,
    request_id: u64,
    previous: Option<AnswerView>,
    steers: Vec<String>,
    step_ids: Vec<Option<String>>,
    queued_permissions: std::collections::VecDeque<PermissionPrompt>,
    acp_permission_tx:
        std::sync::Arc<std::sync::Mutex<Option<std::sync::mpsc::SyncSender<Vec<u8>>>>>,
}
#[derive(Default)]
pub struct Session {
    parked: Vec<Parked>,
    drafts: std::collections::HashMap<String, String>,
    previous: Option<AnswerView>,
    steers: Vec<String>,
    view: AnswerView,
    unread: bool,
    history_id: Option<uuid::Uuid>,
    voice_recording: bool,
    voice_discard: bool,
    voice_hotkey: bool,
    capsule_from_dock_add: bool,
    last_anchor: Option<(i32, i32)>,
    last_bounds: Option<PxRect>,
    user_dragged: bool,
    pending_dock_anchor: std::cell::Cell<Option<((i32, i32), DockEdge, PxRect)>>,
    service: Option<Service>,
    acp_session: Option<crate::engine::AcpResumeInfo>,
    screen_target: Option<crate::context::ScreenCaptureTarget>,
    precaptured_screen: Option<String>,
    precaptured_screen_text: Option<String>,
    insert_target: Option<crate::delivery::VerifiedInputTarget>,
    edit_mode: bool,
    local_edit_origin: bool,
    edit_command: String,
    edit_selection: String,
    app_name: String,
    app_candidates: Vec<String>,
    sensitive: bool,
    insert_gen: u64,
    insert_cancel: Option<std::sync::Arc<crate::cancellation::CancellationFlag>>,
    inserting: bool,
    step_ids: Vec<Option<String>>,
    queued_permissions: std::collections::VecDeque<PermissionPrompt>,
    acp_permission_tx:
        std::sync::Arc<std::sync::Mutex<Option<std::sync::mpsc::SyncSender<Vec<u8>>>>>,
    ask_cancel: Option<std::sync::Arc<crate::cancellation::CancellationFlag>>,
    active_request_id: u64,
    next_request_id: u64,
    mode: Mode,
    pending: Pending,
    monitor: Option<Monitor>,
    dock: Option<(Option<(i32, i32)>, DockEdge)>,
    focused: bool,
    speech: Option<crate::cancellation::CancelOnDrop>,
    speaker: std::sync::Arc<std::sync::Mutex<()>>,
}
fn close_acp_session_key(session_id: &str) {
    let trimmed = session_id.trim();
    if !trimmed.is_empty() {
        crate::engine::cloud::acp_close_session(&format!("ask:{trimmed}"));
    }
}

fn summary_label(question: &str) -> String {
    let first = question
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return "新对话".into();
    }
    let mut chars = first.chars();
    let head: String = chars.by_ref().take(18).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// 本地选区编辑产生的会话仅在问答模型同样是本机端点时允许追问和中途补充；
/// 若问答模型是云端服务则禁止追问和补充，避免本地选区原文外发云端。
fn can_follow_up_for_session(
    p: &crate::application::Preferences,
    local_edit_origin: bool,
) -> bool {
    let Some(ask_svc) = p.service(Task::Ask) else {
        return false;
    };
    !local_edit_origin || crate::services::is_local_endpoint(&ask_svc.endpoint)
}

fn can_regenerate_session(has_service: bool, edit_mode: bool) -> bool {
    has_service || edit_mode
}

fn format_edit_display_question(selection: &str, command: &str) -> String {
    let sel = selection.trim();
    let cmd = command.trim();
    if sel.is_empty() {
        cmd.to_owned()
    } else if cmd.is_empty() {
        sel.to_owned()
    } else {
        format!("{cmd}\n\n{sel}")
    }
}

#[allow(clippy::too_many_arguments)]
fn persist_answer_history(
    s: Studio,
    history_id: &mut Option<uuid::Uuid>,
    view: &AnswerView,
    service: &Option<Service>,
    acp_session: &Option<crate::engine::AcpResumeInfo>,
    app_name: &str,
    app_candidates: &[String],
    sensitive: bool,
    edit_mode: bool,
    status: &'static str,
    text: String,
    error: Option<String>,
) {
    let should_save = s.prefs.with_untracked(|prefs| {
        prefs.history
            && prefs.save_history
            && !sensitive
            && !prefs.history_prefs.is_app_excluded(app_name)
            && !app_candidates
                .iter()
                .any(|c| prefs.history_prefs.is_app_excluded(c))
    });
    if !should_save {
        return;
    }
    let kind = if edit_mode {
        Task::Edit.usage()
    } else {
        Task::Ask.usage()
    };
    let mut record = crate::history::Record::new(kind, status, text);
    record.source = view.question.clone().unwrap_or_default();
    record.app_name = app_name.to_owned();
    record.question_service = service.clone();
    if let Some(err) = error {
        record.error = err;
    }
    let meta = crate::history::AssistantConversationMeta {
        turns: view
            .earlier
            .iter()
            .map(|turn| crate::history::AssistantConversationTurn {
                question: turn.question.clone(),
                user_payload: turn.question.clone(),
                assistant: turn.answer.clone(),
            })
            .collect(),
        service_id: service.as_ref().map(|svc| svc.id.clone()),
        acp_session_id: acp_session.as_ref().map(|info| info.session_id.clone()),
        acp_cwd: acp_session.as_ref().map(|info| info.cwd.clone()),
        acp_permission_mode: acp_session
            .as_ref()
            .map(|info| info.permission_mode.clone()),
        acp_allow_web: acp_session.as_ref().map(|info| info.allow_web),
    };
    if let Ok(json) = serde_json::to_string(&meta) {
        record.assistant_meta = json;
    }
    if let Some(existing_id) = *history_id {
        record.id = existing_id;
    }
    let saved_id = s.history.upsert_record(record, true, s.message);
    *history_id = Some(saved_id);
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AssistantOpenTarget {
    Url(String),
    LocalPath {
        path: std::path::PathBuf,
        reveal_only: bool,
    },
}

fn validate_http_external_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("仅支持打开合法的 http 或 https 链接".into());
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| "仅支持打开合法的 http 或 https 链接".to_owned())?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none() {
        return Err("仅支持打开 http 或 https 链接".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("仅支持打开安全的网页链接".into());
    }
    Ok(parsed.into())
}

fn is_unc_or_device_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && matches!(bytes[0], b'\\' | b'/') && matches!(bytes[1], b'\\' | b'/')
}

fn is_unc_or_device_path(path: &std::path::Path) -> bool {
    if is_unc_or_device_str(&path.to_string_lossy()) {
        return true;
    }
    matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(
                prefix.kind(),
                std::path::Prefix::UNC(..)
                    | std::path::Prefix::VerbatimUNC(..)
                    | std::path::Prefix::DeviceNS(..)
            )
    )
}

fn is_windows_drive_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn is_safe_relative_subpath(raw: &str) -> bool {
    if raw.is_empty() || is_unc_or_device_str(raw) || is_windows_drive_path(raw) {
        return false;
    }
    if raw.starts_with(['/', '\\']) {
        return false;
    }
    !matches!(
        std::path::Path::new(raw).components().next(),
        Some(std::path::Component::Prefix(_) | std::path::Component::RootDir)
    )
}

fn has_non_drive_url_scheme(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    if colon < 2 {
        return false;
    }
    let scheme = &s[..colon];
    scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn strip_path_line_anchor(raw: &str) -> &str {
    let without_hash = match raw.rfind('#') {
        Some(idx)
            if raw[idx + 1..].starts_with(['L', 'l'])
                || raw[idx + 1..].chars().all(|c| c.is_ascii_digit() || c == '-') =>
        {
            &raw[..idx]
        }
        _ => raw,
    };
    let min_colon = if is_windows_drive_path(without_hash) { 2 } else { 0 };
    let mut cur = without_hash;
    for _ in 0..2 {
        let Some(idx) = cur.rfind(':') else {
            break;
        };
        if idx <= min_colon {
            break;
        }
        let suffix = &cur[idx + 1..];
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            cur = &cur[..idx];
        } else {
            break;
        }
    }
    cur
}

fn expand_home_path(raw: &str) -> Option<std::path::PathBuf> {
    let rest = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))?;
    if !is_safe_relative_subpath(rest) {
        return None;
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)?;
    Some(home.join(rest))
}

fn normalized_extension(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let cleaned = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let dot = cleaned.rfind('.')?;
    if dot == 0 || dot + 1 >= cleaned.len() {
        return None;
    }
    Some(cleaned[dot + 1..].to_ascii_lowercase())
}

fn is_bundle_executable_ext(ext: &str) -> bool {
    matches!(
        ext,
        "app"
            | "workflow"
            | "action"
            | "pkg"
            | "mpkg"
            | "bundle"
            | "prefpane"
            | "kext"
            | "plugin"
            | "xpc"
            | "appex"
    )
}

fn is_dangerous_file_ext(ext: &str) -> bool {
    is_bundle_executable_ext(ext)
        || matches!(
            ext,
            "exe"
                | "bat"
                | "cmd"
                | "com"
                | "msi"
                | "msp"
                | "msix"
                | "msixbundle"
                | "appx"
                | "appxbundle"
                | "appref-ms"
                | "ps1"
                | "psm1"
                | "vbs"
                | "vbe"
                | "js"
                | "jse"
                | "wsf"
                | "wsh"
                | "scr"
                | "pif"
                | "hta"
                | "lnk"
                | "url"
                | "scf"
                | "msc"
                | "jar"
                | "chm"
                | "reg"
                | "inf"
                | "cpl"
                | "settingcontent-ms"
                | "library-ms"
                | "searchconnector-ms"
                | "command"
                | "terminal"
                | "tool"
                | "webloc"
                | "inetloc"
                | "sh"
                | "csh"
                | "zsh"
                | "py"
                | "pyw"
                | "dmg"
                | "scpt"
                | "scptd"
                | "applescript"
                | "osascript"
        )
}

fn has_ntfs_ads(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.contains(':'))
}

fn check_single_path_reveal_only(path: &std::path::Path) -> bool {
    if has_ntfs_ads(path) {
        return true;
    }
    if let Some(ext) = normalized_extension(path) {
        if is_bundle_executable_ext(&ext) {
            return true;
        }
        if !path.is_dir() && is_dangerous_file_ext(&ext) {
            return true;
        }
    }
    #[cfg(unix)]
    if let Ok(meta) = std::fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt;
        if meta.is_file() && (meta.permissions().mode() & 0o111) != 0 {
            return true;
        }
    }
    false
}

fn should_reveal_instead_of_open(path: &std::path::Path) -> bool {
    if check_single_path_reveal_only(path) {
        return true;
    }
    if let Ok(canonical) = std::fs::canonicalize(path)
        && check_single_path_reveal_only(&canonical)
    {
        return true;
    }
    false
}

fn resolve_assistant_open_target(
    raw: &str,
    base_dir: Option<&std::path::Path>,
) -> Result<AssistantOpenTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("链接或路径无效".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return validate_http_external_url(trimmed).map(AssistantOpenTarget::Url);
    }
    if lower.starts_with("file://") {
        let stripped = trimmed.split(['#', '?']).next().unwrap_or(trimmed);
        let parsed = reqwest::Url::parse(stripped).map_err(|_| "无效的 file:// 路径".to_owned())?;
        if let Some(host) = parsed.host_str()
            && !host.is_empty()
            && !host.eq_ignore_ascii_case("localhost")
        {
            return Err("不支持打开远程网络共享路径".into());
        }
        let path = parsed
            .to_file_path()
            .map_err(|()| "无法解析本地文件路径".to_owned())?;
        if is_unc_or_device_path(&path) || !path.exists() {
            return Err("目标文件或目录不存在".into());
        }
        let reveal_only = should_reveal_instead_of_open(&path);
        return Ok(AssistantOpenTarget::LocalPath { path, reveal_only });
    }
    if is_unc_or_device_str(trimmed) {
        return Err("不支持打开远程网络共享路径".into());
    }
    let stripped = strip_path_line_anchor(trimmed);
    if has_non_drive_url_scheme(stripped) {
        return Err("仅支持打开网页链接或本地文件路径".into());
    }
    let mut candidates = Vec::with_capacity(2);
    candidates.push(trimmed);
    if stripped != trimmed && !stripped.is_empty() {
        candidates.push(stripped);
    }
    for candidate in candidates {
        if is_unc_or_device_str(candidate) {
            continue;
        }
        let resolved = if let Some(expanded) = expand_home_path(candidate) {
            Some(expanded)
        } else if is_windows_drive_path(candidate) || candidate.starts_with('/') {
            Some(std::path::PathBuf::from(candidate))
        } else if let Some(dir) = base_dir {
            if !is_unc_or_device_path(dir) && is_safe_relative_subpath(candidate) {
                if let (Ok(base_canon), Ok(cand_canon)) =
                    (std::fs::canonicalize(dir), std::fs::canonicalize(dir.join(candidate)))
                {
                    cand_canon.starts_with(&base_canon).then_some(cand_canon)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(path) = resolved
            && !is_unc_or_device_path(&path)
            && path.exists()
        {
            let reveal_only = should_reveal_instead_of_open(&path);
            return Ok(AssistantOpenTarget::LocalPath { path, reveal_only });
        }
    }
    Err("目标文件或目录不存在".into())
}

fn fresh(label: &str) -> AnswerView {
    AnswerView {
        session_id: uuid::Uuid::new_v4().to_string(),
        label: label.into(),
        can_fold: true,
        ..Default::default()
    }
}

impl Session {
    fn motion(&self) -> MotionKind {
        if self.dock.is_some_and(|(_, edge)| edge == DockEdge::Left) {
            MotionKind::LeftDock
        } else {
            MotionKind::RightDock
        }
    }
    fn target(&self, m: Monitor) -> PxRect {
        let (pos, edge) = self.dock.unwrap_or((None, DockEdge::Right));
        predict_dock_pill_screen_rect(
            pos,
            edge,
            m.work,
            self.parked.len() + 1,
            self.parked.len(),
            m.scale,
        )
    }
    pub(crate) fn active_voice(&self) -> bool {
        self.voice_recording || self.voice_discard
    }
    /// 仅当当前回答窗任务运行在全局 `s.busy` 通道（语音追问或无独立 `ask_cancel` 的前台任务）时返回 true；
    /// 通过 `spawn_ask_for_active` 并发运行的独立气泡自带 `ask_cancel`，绝不与全局 `s.busy` 串扰。
    pub(crate) fn owns_studio_busy(&self) -> bool {
        self.active_voice() || (self.active() && self.ask_cancel.is_none())
    }
    pub(crate) fn cancel_all_asks(&mut self) {
        self.active_request_id = self.active_request_id.wrapping_add(1);
        if let Some(flag) = self.ask_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        for p in &mut self.parked {
            p.request_id = p.request_id.wrapping_add(1);
            if let Some(flag) = p.ask_cancel.take() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        }
    }
    pub(crate) fn cancel_pending_insert(&mut self) {
        self.insert_gen = self.insert_gen.wrapping_add(1);
        if let Some(flag) = self.insert_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        self.inserting = false;
    }
    fn compute_can_insert(&self) -> bool {
        self.insert_target.is_some()
            && !self.inserting
            && !self.view.streaming
            && !self.view.text.trim().is_empty()
    }
    fn park(&mut self) -> Result<(), String> {
        if self.mode == Mode::Closed {
            return Ok(());
        }
        let is_empty_blank = self.view.is_blank
            && self.view.question.is_none()
            && self.view.earlier.is_empty()
            && !self.active()
            && !self.voice_recording
            && !self.inserting;
        if is_empty_blank {
            self.cancel_pending_insert();
            self.stop_speech();
            self.drafts.remove(&self.view.session_id);
            close_acp_session_key(&self.view.session_id);
            self.mode = Mode::Closed;
            return Ok(());
        }
        if self.parked.len() >= MAX_BUBBLES - 1 {
            if let Some(evict) = self.parked.iter().position(|p| !p.view.streaming) {
                let removed = self.parked.remove(evict);
                self.drafts.remove(&removed.view.session_id);
                close_acp_session_key(&removed.view.session_id);
            } else {
                return Err("所有挂起的对话都在生成中，请先关闭一个。".into());
            }
        }
        self.cancel_pending_insert();
        self.stop_speech();
        self.parked.push(Parked {
            view: std::mem::take(&mut self.view),
            unread: std::mem::take(&mut self.unread),
            history_id: self.history_id.take(),
            service: self.service.take(),
            acp_session: self.acp_session.take(),
            screen_target: self.screen_target.take(),
            precaptured_screen: self.precaptured_screen.take(),
            precaptured_screen_text: self.precaptured_screen_text.take(),
            insert_target: self.insert_target.take(),
            edit_mode: std::mem::take(&mut self.edit_mode),
            local_edit_origin: std::mem::take(&mut self.local_edit_origin),
            edit_command: std::mem::take(&mut self.edit_command),
            edit_selection: std::mem::take(&mut self.edit_selection),
            app_name: std::mem::take(&mut self.app_name),
            app_candidates: std::mem::take(&mut self.app_candidates),
            sensitive: std::mem::take(&mut self.sensitive),
            pending: std::mem::take(&mut self.pending),
            ask_cancel: self.ask_cancel.take(),
            request_id: std::mem::take(&mut self.active_request_id),
            previous: self.previous.take(),
            steers: std::mem::take(&mut self.steers),
            step_ids: std::mem::take(&mut self.step_ids),
            queued_permissions: std::mem::take(&mut self.queued_permissions),
            acp_permission_tx: std::mem::replace(
                &mut self.acp_permission_tx,
                std::sync::Arc::new(std::sync::Mutex::new(None)),
            ),
        });
        self.mode = Mode::Closed;
        Ok(())
    }
    fn save_draft(&mut self, id: String, text: String) {
        if !text.is_empty()
            && (self.view.session_id == id || self.parked.iter().any(|c| c.view.session_id == id))
        {
            self.drafts.insert(id, text);
        }
    }
    fn show(&mut self, s: Studio, history: bool, origin: Option<PxRect>) {
        let expand = origin.is_some();
        if s.preview {
            return;
        }
        let m = match if expand {
            self.monitor.ok_or_else(|| "找不到气泡所在屏幕".to_owned())
        } else {
            monitor()
        } {
            Ok(m) => m,
            Err(e) => {
                s.message.set(e);
                return;
            }
        };
        if !self.active() && self.view.label != "查词" {
            let _ = self.sync_service(s);
        }
        let (tts, vision_supported, vision_authorized, web_supported, hotkey) =
            s.prefs.with_untracked(|p| {
                let key = p
                    .shortcuts
                    .0
                    .first()
                    .map(|b| b.key.as_str())
                    .filter(|k| !k.trim().is_empty())
                    .map(crate::shortcuts::label);
                (
                    self.supports_speech(p),
                    self.supports_vision(p),
                    self.vision_authorized(p),
                    self.supports_web(p),
                    key,
                )
            });
        self.view.hotkey = hotkey;
        self.view.tts_supported = tts;
        self.view.vision_supported = vision_supported;
        if !vision_authorized {
            self.view.has_screen = false;
        }
        self.view.web_supported = web_supported;
        if !web_supported {
            self.view.has_web = false;
        }
        self.view.can_insert = self.compute_can_insert();
        self.unread = false;
        self.capsule_from_dock_add = false;
        set_dock_add_hidden(false);
        self.monitor = Some(m);
        let mut pointer = self.last_anchor.unwrap_or(m.pointer);
        let mut motion = MotionKind::Appear;
        let mut dock_rect = None;
        if let Some(rect) = origin {
            pointer = (
                if rect.x > m.work.x + m.work.width / 2 {
                    rect.right() - (520. * m.scale).round() as i32
                } else {
                    rect.x
                },
                rect.y,
            );
            dock_rect = Some(rect);
            motion = self.motion();
            self.mode = Mode::Expanding;
        } else {
            self.mode = Mode::Open;
            self.sync_dock();
        }
        if self.mode == Mode::Expanding {
            self.focused = false;
        }

        clear_capsule_session_id();
        post(Command::Show {
            view: self.view.clone(),
            pointer,
            work: m.work,
            focus: true,
            motion,
            dock_rect,
            open_history: history,
        });
        if history {
            self.history(s)
        }
    }
    pub(crate) fn show_capsule(&mut self, s: Studio, phase: CapsulePhase, text: &str) {
        if s.preview {
            return;
        }
        if self.capsule_from_dock_add && self.mode == Mode::Capsule {
            self.update_capsule(phase, text);
            return;
        }
        if self.mode != Mode::Capsule && self.mode != Mode::Closed {
            if let Err(err) = self.park() {
                s.message.set(err);
                return;
            }
            self.sync_dock();
        }
        if self.view.session_id.is_empty() {
            self.blank_with_targets(s, None, None, None, None, String::new(), Vec::new(), false);
        }
        let Ok(m) = monitor() else {
            return;
        };
        self.monitor = Some(m);
        self.mode = Mode::Capsule;
        self.focused = false;
        set_capsule_session_id(&self.view.session_id);
        post(Command::ShowCapsule {
            phase,
            text: text.to_owned(),
            pointer: m.pointer,
            work: m.work,
            anchor: CapsuleAnchor::CursorLeft,
        });
    }
    pub(crate) fn show_capsule_from_dock_add(
        &mut self,
        s: Studio,
        add_rect: PxRect,
        grow_left: bool,
    ) {
        if s.preview {
            return;
        }
        let center = (
            add_rect.x + add_rect.width / 2,
            add_rect.y + add_rect.height / 2,
        );
        let work = self
            .monitor
            .map(|m| m.work)
            .or_else(|| monitor().ok().map(|m| m.work))
            .unwrap_or_default();
        if self.monitor.is_none()
            && let Ok(m) = monitor()
        {
            self.monitor = Some(m);
        }
        self.mode = Mode::Capsule;
        self.capsule_from_dock_add = true;
        self.focused = false;
        self.sync_dock();
        set_capsule_session_id(&self.view.session_id);
        post(Command::ShowCapsule {
            phase: CapsulePhase::Listening,
            text: String::new(),
            pointer: center,
            work,
            anchor: CapsuleAnchor::DockAdd {
                add_rect,
                grow_left,
            },
        });
    }
    pub(crate) fn update_capsule(&self, phase: CapsulePhase, text: &str) {
        if self.mode == Mode::Capsule {
            post(Command::UpdateCapsule {
                phase,
                text: text.to_owned(),
            });
        }
    }
    pub(crate) fn hide_capsule_if_active(&mut self) {
        if self.mode == Mode::Capsule {
            self.mode = Mode::Closed;
            self.capsule_from_dock_add = false;
            clear_capsule_session_id();
            set_dock_add_hidden(false);
            self.sync_dock();
            post(Command::Hide(MotionKind::Appear));
        }
    }
    pub(crate) fn is_capsule(&self) -> bool {
        self.mode == Mode::Capsule
    }
    fn history(&self, s: Studio) {
        post(Command::SetHistory(s.history.questions()))
    }
    fn update(&self) {
        match self.mode {
            Mode::Closed | Mode::Capsule => (),
            Mode::Folded => self.sync_dock(),
            _ => post(Command::Update(self.view.clone())),
        }
    }
    fn bubble(view: &AnswerView, unread: bool) -> DockBubble {
        let status = if view.streaming {
            DockStatus::Running
        } else if view.error.is_some() {
            DockStatus::Error
        } else {
            DockStatus::Done
        };
        let raw_title = view.question.as_deref().unwrap_or(&view.label);
        let title = if view.question.is_some() {
            raw_title.to_owned()
        } else {
            crate::i18n::t(raw_title).into_owned()
        };
        DockBubble {
            id: view.session_id.clone(),
            title: title.chars().take(40).collect(),
            status,
            unread,
            ..Default::default()
        }
    }
    fn seed_dock_anchor_from_last_answer(&mut self, bubble_count: usize) {
        if !self.parked.is_empty() && !self.user_dragged {
            return;
        }
        let Some(visual_rect) = self.last_bounds else {
            return;
        };
        if self.dock.is_some() && !self.user_dragged {
            return;
        }
        let Some(m) = self.monitor else {
            return;
        };
        let template =
            compute_dock_bounds(None, DockEdge::Right, m.work, bubble_count.max(1), m.scale);
        let candidate = PxRect::new(
            visual_rect.x + (visual_rect.width - template.width) / 2,
            visual_rect.y + (visual_rect.height - template.height) / 2,
            template.width,
            template.height,
        );
        let (snapped, edge) = snap_dock_to_nearest_edge(candidate, m.work, m.scale);
        let pos = (snapped.x, snapped.y);
        self.dock = Some((Some(pos), edge));
        self.pending_dock_anchor.set(Some((pos, edge, m.work)));
        self.user_dragged = false;
    }
    fn sync_dock(&self) {
        let Some(m) = self.monitor else { return };
        let mut bubbles: Vec<_> = self
            .parked
            .iter()
            .map(|c| Self::bubble(&c.view, c.unread))
            .collect();
        if self.mode == Mode::Folded {
            bubbles.push(Self::bubble(&self.view, self.unread));
        }
        if bubbles.is_empty() {
            hide_dock()
        } else {
            if let Some((custom_pos, edge, work)) = self.pending_dock_anchor.take() {
                host::post::<Dock>(DockCommand::SetAnchor {
                    custom_pos,
                    edge,
                    work,
                });
            }
            host::post::<Dock>(DockCommand::Sync {
                bubbles,
                work: m.work,
            });
        }
    }
    fn fold(&mut self) {
        if self.mode != Mode::Open || self.voice_recording || self.inserting {
            return;
        }
        self.capsule_from_dock_add = false;
        set_dock_add_hidden(false);
        self.seed_dock_anchor_from_last_answer(self.parked.len() + 1);
        if let Some(m) = self.monitor {
            self.mode = Mode::Folding;
            post(Command::FoldTo {
                target: self.target(m),
                motion: self.motion(),
            });
        }
    }
    fn close(&mut self, s: Studio) {
        self.cancel_pending_insert();
        self.stop_speech();
        self.capsule_from_dock_add = false;
        set_dock_add_hidden(false);
        if self.voice_recording {
            self.voice_recording = false;
            self.voice_discard = true;
            self.voice_hotkey = false;
            s.cancel_active();
        }
        if let Some(flag) = self.ask_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Release);
            self.pending = Pending::None;
        } else if !matches!(self.pending, Pending::None | Pending::Discard) {
            self.pending = Pending::Discard;
            s.stop();
        }
        close_acp_session_key(&self.view.session_id);
        self.drafts.remove(&self.view.session_id);
        self.steers.clear();
        self.step_ids.clear();
        self.queued_permissions.clear();
        self.acp_permission_tx = std::sync::Arc::new(std::sync::Mutex::new(None));
        self.acp_session = None;
        self.screen_target = None;
        self.precaptured_screen = None;
        self.precaptured_screen_text = None;
        self.insert_target = None;
        self.edit_mode = false;
        self.local_edit_origin = false;
        self.edit_command.clear();
        self.edit_selection.clear();
        self.app_name.clear();
        self.app_candidates.clear();
        self.sensitive = false;
        self.history_id = None;
        self.previous = None;
        self.last_anchor = None;
        self.user_dragged = false;
        self.mode = Mode::Closed;
        self.capsule_from_dock_add = false;
        self.view = AnswerView::default();
        self.service = None;
        self.focused = false;
        clear_capsule_session_id();
        set_dock_add_hidden(false);
        post(Command::Hide(MotionKind::Appear));
        self.sync_dock();
    }
}
impl Session {
    pub fn history_window(&mut self, s: Studio) {
        if self.mode == Mode::Closed {
            self.blank(s);
        }
        self.show(s, true, None);
    }

    fn blank(&mut self, s: Studio) {
        // 仅在主窗或已聚焦回答窗内打开空白会话时调用：前台已是本进程，不触发跨进程 UIA 探测。
        let screen = crate::context::capture_screen_target();
        let app = screen
            .as_ref()
            .map(|t| t.app_name.clone())
            .unwrap_or_default();
        let cands = (!app.trim().is_empty())
            .then(|| vec![app.clone()])
            .unwrap_or_default();
        let sens = crate::context::sensitive(&app);
        self.blank_with_targets(s, screen, None, None, None, app, cands, sens);
    }

    #[allow(clippy::too_many_arguments)]
    fn blank_with_targets(
        &mut self,
        s: Studio,
        screen_target: Option<crate::context::ScreenCaptureTarget>,
        insert_target: Option<crate::delivery::VerifiedInputTarget>,
        precaptured_screen: Option<String>,
        precaptured_screen_text: Option<String>,
        app_name: String,
        app_candidates: Vec<String>,
        sensitive: bool,
    ) {
        self.cancel_pending_insert();
        self.service = s.prefs.with_untracked(|p| p.service(Task::Ask).cloned());
        self.history_id = None;
        self.acp_session = None;
        self.step_ids.clear();
        self.queued_permissions.clear();
        let resolved_app = if !app_name.trim().is_empty() {
            app_name
        } else {
            insert_target
                .as_ref()
                .map(|t| t.app_name.clone())
                .filter(|a| !a.trim().is_empty())
                .or_else(|| screen_target.as_ref().map(|t| t.app_name.clone()))
                .unwrap_or_default()
        };
        let mut cands = app_candidates;
        if !resolved_app.trim().is_empty() && !cands.iter().any(|c| c == &resolved_app) {
            cands.push(resolved_app.clone());
        }
        if let Some(a) = insert_target
            .as_ref()
            .map(|t| t.app_name.trim())
            .filter(|a| !a.is_empty())
            && !cands.iter().any(|c| c == a)
        {
            cands.push(a.to_owned());
        }
        if let Some(a) = screen_target
            .as_ref()
            .map(|t| t.app_name.trim())
            .filter(|a| !a.is_empty())
            && !cands.iter().any(|c| c == a)
        {
            cands.push(a.to_owned());
        }
        self.sensitive = sensitive
            || crate::context::sensitive(&resolved_app)
            || cands.iter().any(|c| crate::context::sensitive(c));
        self.app_name = resolved_app;
        self.app_candidates = cands;
        self.screen_target = screen_target;
        self.insert_target = insert_target;
        self.edit_mode = false;
        self.local_edit_origin = false;
        self.edit_command.clear();
        self.edit_selection.clear();
        self.view = fresh("新对话");
        self.view.is_blank = true;
        self.view.can_follow_up = self.service.is_some();
        s.prefs.with_untracked(|p| {
            self.view.hotkey = p
                .shortcuts
                .0
                .first()
                .map(|b| b.key.as_str())
                .filter(|k| !k.trim().is_empty())
                .map(crate::shortcuts::label);
            let vision = self.supports_vision(p);
            let vision_ok = self.vision_authorized(p);
            let web = self.supports_web(p);
            self.view.vision_supported = vision;
            self.view.has_screen = vision_ok && self.screen_target.is_some();
            self.view.web_supported = web;
            self.view.has_web = web && p.assistant.web_search_enabled;
        });
        self.precaptured_screen = (self.view.has_screen && !self.sensitive)
            .then_some(precaptured_screen)
            .flatten();
        self.precaptured_screen_text = (!self.sensitive)
            .then_some(precaptured_screen_text)
            .flatten();
        if self.service.is_none() {
            self.view.error = Some("请先在助手中选择问答模型。".into());
        }
    }
    pub fn definition(&mut self, s: Studio, text: String) -> bool {
        if self.park().is_err() {
            return false;
        }
        self.acp_session = None;
        self.screen_target = None;
        self.precaptured_screen = None;
        self.precaptured_screen_text = None;
        self.insert_target = None;
        self.edit_mode = false;
        self.local_edit_origin = false;
        self.edit_command.clear();
        self.edit_selection.clear();
        self.app_name.clear();
        self.app_candidates.clear();
        self.sensitive = false;
        self.history_id = None;
        self.previous = None;
        self.view = fresh("查词");
        self.service = None;
        self.view.text = text;
        self.show(s, false, None);
        true
    }

    pub fn open_readonly_edit(
        &mut self,
        s: Studio,
        selection: String,
        command: String,
        history_id: Option<uuid::Uuid>,
    ) -> Result<String, String> {
        let targets = s.take_pending_ask_targets();
        self.park()?;
        if let Some((screen, insert, _precaptured, _screen_text, app, app_cands, sens)) = targets {
            self.blank_with_targets(s, screen, insert, None, None, app, app_cands, sens);
        } else {
            self.blank(s);
        }
        let (service, local_edit, can_follow_up, tts_supported) = match s.prefs.with_untracked(|p| {
            let route = p.resolve_task_route(Task::Edit).map(|r| match r {
                crate::services::TaskRoute::Online(svc) => Some(svc.clone()),
                crate::services::TaskRoute::Local => None,
            });
            let is_local = matches!(route, Ok(None));
            let can_follow_up = can_follow_up_for_session(p, is_local);
            let tts = route.as_ref().is_ok_and(Option::is_some) && p.voice().is_some();
            (route, is_local, can_follow_up, tts)
        }) {
            (Ok(Some(svc)), false, can_follow_up, tts) => (Some(svc), false, can_follow_up, tts),
            (Ok(None), true, can_follow_up, _) => {
                if !s.assistant_ready(Task::Edit) {
                    return Err("翻译、选区编辑和纪要需要 SayIt Polish v2.2 模型".into());
                }
                (None, true, can_follow_up, false)
            }
            _ => return Err("请先配置可用的选区编辑模型。".into()),
        };
        self.service = service;
        self.history_id = history_id;
        self.edit_mode = true;
        self.local_edit_origin = local_edit;
        self.edit_command = command.clone();
        self.edit_selection = selection.clone();
        self.precaptured_screen = None;
        self.precaptured_screen_text = None;
        self.view.label = "改写".into();
        self.view.is_blank = false;
        self.view.can_follow_up = can_follow_up;
        self.view.vision_supported = false;
        self.view.has_screen = false;
        self.view.web_supported = false;
        self.view.has_web = false;
        self.view.tts_supported = tts_supported;
        self.view.error = None;
        self.view.question = Some(format_edit_display_question(&selection, &command));
        self.view.streaming = true;
        self.pending = Pending::Question;
        self.show(s, false, None);
        Ok(selection)
    }

    pub fn open_edit_result(
        &mut self,
        s: Studio,
        selection: String,
        command: String,
        text: String,
        history_id: Option<uuid::Uuid>,
    ) -> Result<(), String> {
        let targets = s.take_pending_ask_targets();
        self.park()?;
        if let Some((screen, insert, _precaptured, _screen_text, app, app_cands, sens)) = targets {
            self.blank_with_targets(s, screen, insert, None, None, app, app_cands, sens);
        } else {
            self.blank(s);
        }
        let (service, local_edit, can_follow_up, tts_supported) = s.prefs.with_untracked(|p| {
            let route = p.resolve_task_route(Task::Edit);
            let svc = match route {
                Ok(crate::services::TaskRoute::Online(s)) => Some(s.clone()),
                _ => None,
            };
            let is_local = matches!(route, Ok(crate::services::TaskRoute::Local));
            let can_follow_up = can_follow_up_for_session(p, is_local);
            let tts = svc.is_some() && p.voice().is_some();
            (svc, is_local, can_follow_up, tts)
        });
        self.service = service;
        self.history_id = history_id;
        self.edit_mode = true;
        self.local_edit_origin = local_edit;
        self.edit_command = command.clone();
        self.edit_selection = selection.clone();
        self.precaptured_screen = None;
        self.precaptured_screen_text = None;
        self.view.label = "改写".into();
        self.view.is_blank = false;
        self.view.error = None;
        self.view.question = Some(format_edit_display_question(&selection, &command));
        self.view.text = text.clone();
        self.view.citations = extract_citations(&self.view.text);
        self.view.can_follow_up = can_follow_up;
        self.view.vision_supported = false;
        self.view.has_screen = false;
        self.view.web_supported = false;
        self.view.has_web = false;
        self.view.tts_supported = tts_supported;
        self.view.can_insert = self.compute_can_insert();
        persist_answer_history(
            s,
            &mut self.history_id,
            &self.view,
            &self.service,
            &self.acp_session,
            &self.app_name,
            &self.app_candidates,
            self.sensitive,
            true,
            "已完成",
            text,
            None,
        );
        self.show(s, false, None);
        Ok(())
    }

    pub fn active(&self) -> bool {
        self.pending != Pending::None
    }
    pub fn web_enabled(&self) -> bool {
        self.view.has_web
    }
    pub fn build_ask_runtime(
        &self,
        p: &crate::application::Preferences,
    ) -> crate::engine::AskRuntime {
        let mut user_q = self.view.question.clone().unwrap_or_default();
        if !self.steers.is_empty() {
            user_q.push_str("\n\n用户中途补充要求（请直接融入本次回答）：");
            for item in &self.steers {
                user_q.push_str("\n- ");
                user_q.push_str(item);
            }
        }
        let history_prefix = if self.view.earlier.is_empty() {
            String::new()
        } else {
            let mut left = 32_000usize.saturating_sub(user_q.len());
            let mut chunks = Vec::new();
            for turn in self.view.earlier.iter().rev() {
                let entry = format!("用户：{}\n助手：{}\n", turn.question, turn.answer);
                if entry.len() > left {
                    break;
                }
                left -= entry.len();
                chunks.push(entry);
            }
            if chunks.is_empty() {
                String::new()
            } else {
                chunks.reverse();
                let mut buf = String::from("以下是之前的多轮对话上下文：\n");
                for entry in chunks {
                    buf.push_str(&entry);
                }
                buf
            }
        };
        let vision_disabled_by_user = self.vision_authorized(p) && !self.view.has_screen;
        crate::engine::AskRuntime {
            session_key: (!self.view.session_id.is_empty()).then(|| self.view.session_id.clone()),
            capture_screen: !self.edit_mode
                && !self.sensitive
                && self.view.has_screen
                && self.vision_authorized(p)
                && self.screen_target.is_some(),
            screen_target: (!self.sensitive).then(|| self.screen_target.clone()).flatten(),
            precaptured_screen: (!self.edit_mode && !self.sensitive)
                .then(|| self.precaptured_screen.clone())
                .flatten(),
            screen_text: (!self.edit_mode && !self.sensitive && !vision_disabled_by_user)
                .then(|| self.precaptured_screen_text.clone())
                .flatten(),
            allow_live_screen_text: !self.edit_mode
                && !self.sensitive
                && !vision_disabled_by_user
                && self.previous.is_none()
                && self.view.earlier.is_empty(),
            edit_mode: self.edit_mode,
            app_name: self.app_name.clone(),
            acp_resume: self.acp_session.clone(),
            acp_user_prompt: (!user_q.trim().is_empty()).then_some(user_q),
            acp_history_prefix: history_prefix,
            acp_permission_tx: Some(self.acp_permission_tx.clone()),
        }
    }
    pub fn set_acp_session(&mut self, info: crate::engine::AcpResumeInfo) {
        if matches!(self.pending, Pending::Question | Pending::FollowUp) {
            self.acp_session = Some(info);
        }
    }
    pub fn step(&mut self, s: Option<Studio>, id: String, title: String, active: bool) {
        if !matches!(self.pending, Pending::Question | Pending::FollowUp) {
            return;
        }
        let state = if active {
            StepState::Active
        } else {
            StepState::Done
        };
        let key = (!id.trim().is_empty()).then_some(id);
        if let Some(k) = key.as_deref()
            && let Some(pos) = self
                .step_ids
                .iter()
                .position(|existing| existing.as_deref() == Some(k))
            && pos < self.view.steps.len()
        {
            if !title.trim().is_empty() {
                self.view.steps[pos].label = title;
            }
            self.view.steps[pos].state = state;
        } else {
            let label = if title.trim().is_empty() {
                "正在执行工具".into()
            } else {
                title
            };
            self.step_ids.push(key);
            self.view.steps.push(AnswerStep { label, state });
        }
        if self.mode == Mode::Capsule {
            if let Some(studio) = s {
                self.show(studio, false, None);
            }
        } else if self.mode == Mode::Open || self.mode == Mode::Expanding {
            self.update();
        }
    }
    pub fn permission(&mut self, s: Studio, request_id: String, title: String, detail: String) {
        if !matches!(self.pending, Pending::Question | Pending::FollowUp) {
            return;
        }
        let prompt = PermissionPrompt {
            request_id,
            title,
            detail,
        };
        if self.view.pending_permission.is_none() {
            self.view.pending_permission = Some(prompt);
        } else {
            self.queued_permissions.push_back(prompt);
        }
        // 自动折叠为停靠气泡、正在折叠动画中或仍在紧凑胶囊态收到敏感工具审批请求时，必须自动展开聚焦以便用户及时确认。
        if matches!(self.mode, Mode::Folded | Mode::Folding) {
            let origin = self.monitor.map(|m| self.target(m));
            self.show(s, false, origin);
        } else if self.mode == Mode::Capsule {
            self.show(s, false, None);
        } else {
            self.update();
        }
    }
    pub fn hotkey_follows_up(&self) -> bool {
        self.mode == Mode::Open
            && self.focused
            && self.view.can_follow_up
            && !self.voice_recording
            && !self.voice_discard
            && !self.inserting
            && !(self.active() && self.ask_cancel.is_none())
    }

    /// 准备通过全局听写快捷键在回答窗内语音追问；只更新会话态并投递 UI 命令，
    /// 调用方须在释放 `s.answer` 借用后再调用 `s.start(Page::Assistant, Source::Live)`。
    pub fn prepare_voice_from_hotkey(&mut self, s: Studio) -> Result<bool, String> {
        if !self.hotkey_follows_up() || s.audio_busy_untracked() {
            return Ok(false);
        }
        s.prefs
            .with_untracked(|p| p.online_asr(Recognition::Dictation))
            .map_err(|e| e.to_string())?;
        self.stop_speech();
        self.update();
        self.voice_recording = true;
        self.voice_discard = false;
        self.voice_hotkey = true;
        post(Command::Voice {
            active: true,
            text: String::new(),
            hotkey: true,
        });
        Ok(true)
    }

    fn capsule_recording_voice(&self, s: Studio) -> bool {
        self.mode == Mode::Capsule
            && self.pending != Pending::Question
            && (self.voice_recording
                || matches!(
                    s.busy.get_untracked(),
                    Some((
                        Page::Assistant,
                        crate::Activity::Preparing
                            | crate::Activity::Mic
                            | crate::Activity::Processing
                    ))
                )
                || self.capsule_from_dock_add)
    }

    pub fn stop_voice_from_hotkey(&mut self, s: Studio, cancel: bool) -> bool {
        let capsule_voice = self.capsule_recording_voice(s);
        if !self.voice_recording && !capsule_voice {
            return false;
        }
        if cancel {
            if self.voice_recording {
                self.voice_recording = false;
                self.voice_discard = true;
            }
            self.voice_hotkey = false;
            if capsule_voice {
                self.hide_capsule_if_active();
                self.sync_dock();
            } else {
                post(Command::Voice {
                    active: false,
                    text: String::new(),
                    hotkey: false,
                });
            }
            s.cancel_active();
        } else {
            s.stop();
        }
        true
    }

    pub fn manual(&mut self, s: Studio, text: &str, use_capsule: bool) -> Result<(), String> {
        let targets = s.take_pending_ask_targets();
        let was_capsule = self.mode == Mode::Capsule;
        if !was_capsule {
            self.park()?;
        }
        if let Some((screen, insert, precaptured, screen_text, app, app_cands, sens)) = targets {
            self.blank_with_targets(s, screen, insert, precaptured, screen_text, app, app_cands, sens);
        } else if !was_capsule || self.service.is_none() {
            let screen = crate::context::capture_screen_target();
            let app = screen
                .as_ref()
                .map(|t| t.app_name.clone())
                .unwrap_or_default();
            let cands = (!app.trim().is_empty())
                .then(|| vec![app.clone()])
                .unwrap_or_default();
            let sens = crate::context::sensitive(&app);
            self.blank_with_targets(s, screen, None, None, None, app, cands, sens);
        }
        self.view.is_blank = false;
        self.view.label = summary_label(text);
        self.view.question = Some(text.into());
        self.view.streaming = true;
        self.pending = Pending::Question;
        if use_capsule || was_capsule {
            if was_capsule {
                set_capsule_session_id(&self.view.session_id);
                self.update_capsule(CapsulePhase::Thinking, text);
            } else {
                self.show_capsule(s, CapsulePhase::Thinking, text);
            }
        } else {
            self.show(s, false, None);
        }
        Ok(())
    }

    fn sync_service(&mut self, s: Studio) -> Result<(), String> {
        if self.edit_mode {
            let route = s.prefs.with_untracked(|p| {
                let res = p.resolve_task_route(Task::Edit).map(|r| match r {
                    crate::services::TaskRoute::Online(svc) => Some(svc.clone()),
                    crate::services::TaskRoute::Local => None,
                });
                let is_local = matches!(res, Ok(None));
                let can_follow_up = can_follow_up_for_session(p, is_local);
                (res, is_local, can_follow_up)
            });
            match route {
                (Ok(None), true, can_follow_up) => {
                    if !s.assistant_ready(Task::Edit) {
                        return Err("翻译、选区编辑和纪要需要 SayIt Polish v2.2 模型".into());
                    }
                    if self.service.is_some() {
                        self.acp_session = None;
                        close_acp_session_key(&self.view.session_id);
                    }
                    self.service = None;
                    self.local_edit_origin = true;
                    self.view.can_follow_up = can_follow_up;
                    self.view.tts_supported = false;
                    self.view.vision_supported = false;
                    self.view.has_screen = false;
                    self.view.web_supported = false;
                    self.view.has_web = false;
                    return Ok(());
                }
                (Ok(Some(next)), false, can_follow_up) => {
                    if self.service.as_ref() != Some(&next) {
                        self.acp_session = None;
                        close_acp_session_key(&self.view.session_id);
                        self.service = Some(next);
                    }
                    self.view.can_follow_up = can_follow_up;
                    self.view.vision_supported = false;
                    self.view.has_screen = false;
                    self.view.web_supported = false;
                    self.view.has_web = false;
                    s.prefs.with_untracked(|p| {
                        self.view.tts_supported = self.supports_speech(p);
                    });
                    return Ok(());
                }
                _ => return Err("请在助手中确认要提交的内容和模型。".into()),
            }
        }
        if self.local_edit_origin
            && !s
                .prefs
                .with_untracked(|p| can_follow_up_for_session(p, true))
        {
            return Err("当前选区改写来自本地模型，暂不支持向云端问答模型追问或补充。".into());
        }
        let next = s.prefs.with_untracked(|p| p.service(Task::Ask).cloned());
        let Some(next) = next else {
            return Err("请在助手中确认要提交的内容和模型。".into());
        };
        if self.service.as_ref() != Some(&next) {
            // 切换问答模型后允许已有与挂起会话沿新模型继续，但必须重置旧 ACP 会话。
            self.acp_session = None;
            close_acp_session_key(&self.view.session_id);
            self.service = Some(next);
            self.view.can_follow_up = true;
            s.prefs.with_untracked(|p| {
                self.view.tts_supported = self.supports_speech(p);
                self.view.vision_supported = self.supports_vision(p);
                if !self.vision_authorized(p) {
                    self.view.has_screen = false;
                }
                self.view.web_supported = self.supports_web(p);
                if !self.view.web_supported {
                    self.view.has_web = false;
                }
            });
        }
        Ok(())
    }
    fn supports_speech(&self, p: &crate::application::Preferences) -> bool {
        self.service.is_some() && p.voice().is_some()
    }
    fn supports_vision(&self, p: &crate::application::Preferences) -> bool {
        self.service
            .as_ref()
            .is_some_and(|s| p.ask_capabilities_for(s).vision)
    }
    fn vision_authorized(&self, p: &crate::application::Preferences) -> bool {
        self.service
            .as_ref()
            .is_some_and(|s| p.screen_vision_authorized(s))
    }
    fn supports_web(&self, p: &crate::application::Preferences) -> bool {
        self.service
            .as_ref()
            .is_some_and(|s| p.supports_web_search_for(s))
    }

    pub(crate) fn stop_speech(&mut self) {
        self.speech = None;
        self.view.tts_playing = false;
    }
    pub(crate) fn before_capture(&mut self) -> std::sync::Arc<std::sync::Mutex<()>> {
        if self.view.tts_playing {
            self.stop_speech();
            self.update();
        }
        self.speaker.clone()
    }
    fn speak(&mut self, s: Studio) -> Result<(), String> {
        self.sync_service(s)?;
        if s.preview || s.exiting.get() || self.view.streaming || self.view.text.trim().is_empty() {
            return Err("没有可朗读的回答".into());
        }
        let (provider, account) = s
            .prefs
            .with_untracked(|p| p.voice())
            .ok_or("当前模型不支持语音播报")?;
        let answer = self.view.text.clone();
        let (workspace_id, endpoint) = s.prefs.with_untracked(|p| {
            let ws = p.bailian_workspace_id().map(str::to_owned);
            let ep = (provider == crate::engine::cloud::wire::VoiceProvider::DeepSeek)
                .then(|| {
                    self.service
                        .as_ref()
                        .map(|svc| svc.endpoint.trim())
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                        .or_else(|| {
                            p.custom_providers
                                .iter()
                                .find(|c| c.id == "llm-deepseek" || c.adapter() == "deepseek")
                                .map(|c| c.endpoint.trim().to_owned())
                                .filter(|v| !v.is_empty())
                        })
                })
                .flatten();
            (ws, ep)
        });
        let dir = crate::services::directory();
        let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        let speaker = self.speaker.clone();
        self.speech = Some(cancel.cancel_on_drop());
        self.view.tts_playing = true;
        self.view.error = None;
        self.update();
        s.spawn_app(async move {
            let flag = cancel.clone();
            let result = nsh_core::element::blocking(move || {
                let _playing = speaker.lock().map_err(|_| "语音播放线程异常退出")?;
                crate::engine::cloud::read_aloud(
                    provider,
                    account,
                    dir,
                    answer,
                    workspace_id,
                    endpoint,
                    &flag,
                )
            })
            .await
            .map_err(|_| "语音播报线程退出".to_owned())
            .and_then(|v| v);
            if cancel.load(std::sync::atomic::Ordering::Acquire) || s.exiting.get() {
                return;
            }
            s.answer.with(|c| {
                c.stop_speech();
                if let Err(e) = result {
                    c.view.error = Some(e)
                }
                c.update();
            });
        });
        Ok(())
    }
    pub fn resume(&mut self, s: Studio) -> Result<Source, String> {
        self.sync_service(s)?;
        self.acp_permission_tx = std::sync::Arc::new(std::sync::Mutex::new(None));
        Ok(Source::Text(Task::Ask, self.steered_prompt()?))
    }
    fn steered_prompt(&self) -> Result<String, String> {
        let mut text = conversation(&self.view)?;
        if !self.steers.is_empty() {
            text.push_str("\n\n用户中途补充要求（请直接融入本次回答）：");
            for item in &self.steers {
                text.push_str("\n- ");
                text.push_str(item);
            }
        }
        Ok(text)
    }
    fn merge_steers(&mut self) {
        if let Some(question) = &mut self.view.question {
            for item in self.steers.drain(..) {
                question.push_str("\n补充：");
                question.push_str(&item);
            }
        }
    }
    fn request(&mut self, s: Studio, question: Option<String>) -> Result<Source, String> {
        let regenerate = question.is_none();
        let next_edit_mode = regenerate && self.edit_mode;
        let saved_edit_mode = self.edit_mode;
        self.edit_mode = next_edit_mode;
        if let Err(err) = self.sync_service(s) {
            self.edit_mode = saved_edit_mode;
            return Err(err);
        }
        if !next_edit_mode && saved_edit_mode {
            // 改写会话后续追问转为普通多轮问答，携带原改写结果作为上下文。
            self.edit_command.clear();
            self.edit_selection.clear();
        }
        let is_first_blank_turn = self.view.is_blank
            && self.view.earlier.is_empty()
            && self.view.question.is_none();
        if !is_first_blank_turn {
            self.precaptured_screen = None;
            self.precaptured_screen_text = None;
        }
        let mut view = self.view.clone();
        if let Some(question) = question {
            if let Some(q) = view.question.take()
                && !view.text.is_empty()
            {
                view.earlier.push(Turn {
                    question: q,
                    answer: std::mem::take(&mut view.text),
                });
            }
            if view.label == "新对话" {
                view.label = summary_label(&question);
            }
            view.question = Some(question);
        }
        let prompt = if regenerate && self.edit_mode && !self.edit_selection.trim().is_empty() {
            self.edit_selection.clone()
        } else {
            conversation(&view)?
        };
        self.cancel_pending_insert();
        self.stop_speech();
        self.step_ids.clear();
        self.queued_permissions.clear();
        if regenerate {
            // 重新生成必须放弃含当前待重做轮次的旧 ACP 会话，改由历史上下文重建。
            self.acp_session = None;
            close_acp_session_key(&self.view.session_id);
        }
        view.tts_playing = false;
        view.text.clear();
        view.reasoning.clear();
        view.steps.clear();
        view.citations.clear();
        view.pending_permission = None;
        view.can_insert = false;
        view.error = None;
        view.is_blank = false;
        view.streaming = true;
        self.previous = regenerate.then(|| std::mem::take(&mut self.view));
        self.view = view;
        self.pending = Pending::FollowUp;
        self.update();
        Ok(Source::Text(Task::Ask, prompt))
    }

    pub fn append(&mut self, s: Option<Studio>, delta: &str, notes: &str) {
        if matches!(self.pending, Pending::Question | Pending::FollowUp) {
            self.view.text.push_str(delta);
            self.view.reasoning.push_str(notes);
            if delta.contains("http") || delta.contains("](") || delta.contains(')') {
                self.view.citations = extract_citations(&self.view.text);
            }
            if self.mode == Mode::Capsule {
                if !delta.is_empty() {
                    if let Some(studio) = s {
                        self.show(studio, false, None);
                    }
                } else if !notes.is_empty() {
                    let label = self
                        .view
                        .question
                        .as_deref()
                        .filter(|q| !q.trim().is_empty())
                        .unwrap_or("深度思考中…");
                    self.update_capsule(CapsulePhase::Thinking, label);
                }
            } else if self.mode == Mode::Open || self.mode == Mode::Expanding {
                self.update()
            }
        }
    }

    pub fn partial(&self, text: &str) {
        if self.voice_recording {
            if self.mode == Mode::Capsule {
                self.update_capsule(CapsulePhase::Listening, text);
            } else {
                post(Command::Voice {
                    active: true,
                    text: text.into(),
                    hotkey: self.voice_hotkey,
                })
            }
        } else if self.mode == Mode::Capsule {
            self.update_capsule(CapsulePhase::Listening, text);
        }
    }

    pub fn level(&self, peak: f32) {
        if self.voice_recording || self.mode == Mode::Capsule {
            post(Command::Level(peak))
        }
    }

    fn failed(&mut self, error: String) -> Option<String> {
        let restore = if let Some(mut old) = self.previous.take() {
            old.pinned = self.view.pinned;
            self.view = old;
            let steers = std::mem::take(&mut self.steers);
            (!steers.is_empty()).then(|| steers.join("\n"))
        } else {
            // 保留已流出的正文与思考过程，仅在下方附加错误提示；仅当尚无正文流出时恢复草稿。
            self.merge_steers();
            self.view.text.trim().is_empty().then(|| self.view.question.clone()).flatten()
        };
        self.view.error = Some(error);
        restore
    }
    pub fn complete(
        &mut self,
        s: Studio,
        result: &Result<String, String>,
        cancelled: bool,
    ) -> bool {
        if self.voice_discard || self.voice_recording {
            return self.complete_voice(s, result, cancelled);
        }
        self.complete_ask(s, result, cancelled)
    }

    fn complete_voice(
        &mut self,
        s: Studio,
        result: &Result<String, String>,
        cancelled: bool,
    ) -> bool {
        if self.voice_discard {
            self.voice_discard = false;
            self.voice_recording = false;
            self.voice_hotkey = false;
            if !self.active() {
                self.hide_capsule_if_active();
                set_dock_add_hidden(false);
                if self.mode == Mode::Closed {
                    self.sync_dock();
                }
            }
            return true;
        }
        self.voice_recording = false;
        self.voice_hotkey = false;
        let from_capsule = self.mode == Mode::Capsule;
        if !from_capsule {
            post(Command::Voice {
                active: false,
                text: String::new(),
                hotkey: false,
            });
        }
        if !cancelled {
            match result {
                Ok(text) => {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() && self.view.can_follow_up && self.service.is_some() {
                        let followup = trimmed.to_owned();
                        if from_capsule {
                            self.view.is_blank = false;
                            if self.view.label == "新对话" {
                                self.view.label = summary_label(&followup);
                            }
                            self.view.question = Some(followup.clone());
                            self.view.streaming = true;
                            self.pending = Pending::Question;
                            self.update_capsule(CapsulePhase::Thinking, &followup);
                            s.spawn_app(async move {
                                if !s.exiting.get() {
                                    spawn_ask_for_active(s, s.prefs.get_untracked(), followup);
                                }
                            });
                            return true;
                        }
                        s.spawn_app(async move {
                            if s.exiting.get() {
                                return;
                            }
                            let next = s
                                .answer
                                .with(|c| c.command(s, AnswerAction::Send(followup)));
                            match next {
                                Ok(Some(Source::Text(Task::Ask, prompt))) => {
                                    spawn_ask_for_active(s, s.prefs.get_untracked(), prompt);
                                }
                                Ok(Some(source)) => s.start(Page::Assistant, source),
                                Ok(None) => {}
                                Err(err) => {
                                    s.answer.with(|c| {
                                        c.view.error = Some(err);
                                        c.update();
                                    });
                                }
                            }
                        });
                    } else if from_capsule {
                        self.close(s);
                    } else {
                        post(Command::Paste(text.clone()));
                    }
                }
                Err(e) => {
                    if from_capsule {
                        self.view.error = Some(e.clone());
                        self.show(s, false, None);
                    } else {
                        self.view.error = Some(e.clone());
                        self.update();
                    }
                }
            }
        } else if from_capsule {
            self.close(s);
        }
        true
    }

    fn complete_ask(
        &mut self,
        s: Studio,
        result: &Result<String, String>,
        cancelled: bool,
    ) -> bool {
        let pending = std::mem::take(&mut self.pending);
        match pending {
            Pending::None => false,
            Pending::Discard => {
                self.hide_capsule_if_active();
                set_dock_add_hidden(false);
                if self.mode == Mode::Closed {
                    self.sync_dock();
                }
                true
            }
            Pending::Question | Pending::FollowUp => {
                self.view.streaming = false;
                self.view.pending_permission = None;
                self.queued_permissions.clear();
                self.step_ids.clear();
                self.view.steps.retain(|step| step.state == StepState::Done);
                if self.mode == Mode::Folded {
                    self.unread = true;
                }
                if let Ok(text) = result
                    && !cancelled
                {
                    self.previous = None;
                    self.merge_steers();
                    self.view.text = text.clone();
                    self.view.citations = extract_citations(&self.view.text);
                    self.view.can_insert = self.compute_can_insert();
                    self.view.error = None;
                    if pending == Pending::Question {
                        s.responses[2].replace(text.clone());
                    }
                    persist_answer_history(
                        s,
                        &mut self.history_id,
                        &self.view,
                        &self.service,
                        &self.acp_session,
                        &self.app_name,
                        &self.app_candidates,
                        self.sensitive,
                        self.edit_mode,
                        "已完成",
                        text.clone(),
                        None,
                    );
                    if self.view.tts_supported
                        && s.prefs.with_untracked(|p| p.auto_speak())
                        && let Err(e) = self.speak(s)
                    {
                        self.view.error = Some(e);
                    }
                } else {
                    let reason = match result {
                        Err(e) if !cancelled => e.clone(),
                        _ => "已取消".into(),
                    };
                    let had_previous = self.previous.is_some();
                    let failed_draft_text = self.view.text.clone();
                    if let Some(draft) = self.failed(reason.clone())
                        && self.mode != Mode::Closed
                        && self.mode != Mode::Capsule
                    {
                        post(Command::RestoreDraft(draft))
                    }
                    // 重新生成失败或已有前序已完成轮次的追问失败不得覆盖历史库里原本的「已完成」回答。
                    if !cancelled && result.is_err() && !had_previous && self.view.earlier.is_empty()
                    {
                        persist_answer_history(
                            s,
                            &mut self.history_id,
                            &self.view,
                            &self.service,
                            &self.acp_session,
                            &self.app_name,
                            &self.app_candidates,
                            self.sensitive,
                            self.edit_mode,
                            "失败",
                            failed_draft_text,
                            Some(reason),
                        );
                    }
                }
                if self.mode == Mode::Capsule {
                    if cancelled {
                        self.close(s);
                    } else {
                        self.show(s, false, None);
                    }
                } else {
                    self.update();
                }
                cancelled || result.is_ok() || pending == Pending::FollowUp
            }
        }
    }
    fn command(&mut self, s: Studio, action: AnswerAction) -> Result<Option<Source>, String> {
        use AnswerAction::*;
        if matches!(self.mode, Mode::Closed | Mode::Folded) {
            return Ok(None);
        }
        let voice_busy = self.voice_recording || self.inserting;
        let busy = self.active() || self.voice_recording || self.inserting;
        match action {
            Close => self.close(s),
            Focused(focus) => {
                let lost = self.focused && !focus;
                self.focused = focus;
                if lost
                    && !self.inserting
                    && !self.voice_recording
                    && self.view.pending_permission.is_none()
                    && !self.view.pinned
                    && !foreground_is_screen_capture()
                {
                    let is_empty_blank =
                        self.view.is_blank && self.view.question.is_none() && !self.active();
                    if is_empty_blank {
                        self.close(s);
                    } else if s.prefs.with_untracked(|p| p.assistant.auto_fold) {
                        self.fold();
                    } else {
                        self.close(s);
                    }
                }
            }
            Fold => self.fold(),
            FoldLanded if self.mode == Mode::Folding => {
                self.mode = Mode::Folded;
                self.sync_dock();
            }
            ExpandTakenOver if self.mode == Mode::Expanding => {
                self.mode = Mode::Open;
                self.sync_dock();
            }
            CapsuleTakenOver => {
                if self.mode == Mode::Capsule && self.capsule_from_dock_add {
                    set_dock_add_hidden(true);
                }
            }
            ExpandCapsule => {
                if self.mode == Mode::Capsule {
                    self.show(s, false, None);
                }
            }
            SetPinned(pinned) => {
                self.view.pinned = pinned;
                self.update();
            }
            OpenHistory => self.history(s),
            SelectHistory(id) if !voice_busy => {
                let record = s.history.question(&id).ok_or("该条历史记录已不可用")?;
                if self.history_id == Some(record.id) {
                    self.show(s, false, None);
                    return Ok(None);
                }
                if let Some(i) = self
                    .parked
                    .iter()
                    .position(|p| p.history_id == Some(record.id))
                {
                    let item = self.parked.remove(i);
                    if let Err(err) = self.park() {
                        self.parked.insert(i, item);
                        return Err(err);
                    }
                    self.view = item.view;
                    self.unread = false;
                    self.history_id = item.history_id;
                    self.service = item.service;
                    self.acp_session = item.acp_session;
                    self.screen_target = item.screen_target;
                    self.precaptured_screen = item.precaptured_screen;
                    self.precaptured_screen_text = item.precaptured_screen_text;
                    self.insert_target = item.insert_target;
                    self.edit_mode = item.edit_mode;
                    self.local_edit_origin = item.local_edit_origin;
                    self.edit_command = item.edit_command;
                    self.edit_selection = item.edit_selection;
                    self.app_name = item.app_name;
                    self.app_candidates = item.app_candidates;
                    self.sensitive = item.sensitive;
                    self.pending = item.pending;
                    self.ask_cancel = item.ask_cancel;
                    self.active_request_id = item.request_id;
                    self.previous = item.previous;
                    self.steers = item.steers;
                    self.step_ids = item.step_ids;
                    self.queued_permissions = item.queued_permissions;
                    self.acp_permission_tx = item.acp_permission_tx;
                    self.show(s, false, None);
                    return Ok(None);
                }
                self.park()?;
                self.blank_with_targets(s, None, None, None, None, String::new(), Vec::new(), false);
                self.history_id = Some(record.id);
                self.view.is_blank = false;
                self.view.label = summary_label(&record.source);
                self.view.question = Some(record.source);
                self.view.text = record.text;
                self.view.citations = extract_citations(&self.view.text);
                let parsed_meta = (!record.assistant_meta.is_empty())
                    .then(|| {
                        serde_json::from_str::<crate::history::AssistantConversationMeta>(
                            &record.assistant_meta,
                        )
                        .ok()
                    })
                    .flatten();
                let record_meta_has_service = parsed_meta
                    .as_ref()
                    .and_then(|m| m.service_id.as_deref())
                    .is_some_and(|id| !id.trim().is_empty());
                let is_local_edit_history = record.kind == "选区改写"
                    && record.question_service.is_none()
                    && !record_meta_has_service;
                self.local_edit_origin = is_local_edit_history;
                if let Some(meta) = parsed_meta {
                    self.view.earlier = meta
                        .turns
                        .into_iter()
                        .map(|t| Turn {
                            question: t.question,
                            answer: t.assistant,
                        })
                        .collect();
                    let same_service = self.service.as_ref().map(|svc| svc.id.as_str())
                        == meta.service_id.as_deref();
                    if same_service
                        && let (Some(sid), Some(cwd)) = (meta.acp_session_id, meta.acp_cwd)
                    {
                        self.acp_session = Some(crate::engine::AcpResumeInfo {
                            session_id: sid,
                            cwd,
                            permission_mode: meta
                                .acp_permission_mode
                                .unwrap_or_else(|| "auto".into()),
                            allow_web: meta.acp_allow_web.unwrap_or(false),
                        });
                    } else {
                        self.acp_session = None;
                    }
                } else if self.service != record.question_service {
                    self.acp_session = None;
                }
                if is_local_edit_history {
                    let allow = s
                        .prefs
                        .with_untracked(|p| can_follow_up_for_session(p, true));
                    self.service = allow
                        .then(|| s.prefs.with_untracked(|p| p.service(Task::Ask).cloned()))
                        .flatten();
                    self.view.can_follow_up = allow;
                } else {
                    if self.service.is_none() {
                        self.service = s.prefs.with_untracked(|p| p.service(Task::Ask).cloned());
                    }
                    self.view.can_follow_up = self.service.is_some();
                }
                self.show(s, false, None);
            }
            NewSession if !voice_busy => {
                self.park()?;
                self.blank(s);
                self.show(s, false, None);
            }
            Send(text) if !voice_busy && matches!(self.pending, Pending::Question | Pending::FollowUp) => {
                let was_edit = self.edit_mode;
                self.edit_mode = false;
                if let Err(err) = self.sync_service(s) {
                    self.edit_mode = was_edit;
                    return Err(err);
                }
                if was_edit {
                    self.edit_command.clear();
                    self.edit_selection.clear();
                }
                if let Some(flag) = self.ask_cancel.take() {
                    flag.store(true, std::sync::atomic::Ordering::Release);
                    self.view.pending_permission = None;
                    self.queued_permissions.clear();
                    self.view.citations.clear();
                    self.acp_session = None;
                    close_acp_session_key(&self.view.session_id);
                    supplement(&mut self.view, &mut self.step_ids, &text);
                    self.steers.push(text);
                    let prompt = self.steered_prompt()?;
                    self.update();
                    return Ok(Some(Source::Text(Task::Ask, prompt)));
                }
                s.interrupt_answer()?;
                self.view.pending_permission = None;
                self.queued_permissions.clear();
                self.view.citations.clear();
                self.acp_session = None;
                close_acp_session_key(&self.view.session_id);
                supplement(&mut self.view, &mut self.step_ids, &text);
                self.steers.push(text);
                self.update();
            }
            Send(text) => {
                if busy {
                    return Err("请先结束当前任务。".into());
                }
                return self.request(s, Some(text)).map(Some);
            }
            Regenerate if !busy => {
                if !can_regenerate_session(self.service.is_some(), self.edit_mode) {
                    return Err("当前结果没有可重新提交的原始提问。".into());
                }
                return self.request(s, None).map(Some);
            }
            StartVoice
                if !self.voice_recording
                    && !self.voice_discard
                    && !self.inserting
                    && !(self.active() && self.ask_cancel.is_none())
                    && !s.audio_busy_untracked()
                    && self.view.can_follow_up =>
            {
                s.prefs
                    .with_untracked(|p| p.online_asr(Recognition::Dictation))
                    .map_err(|e| e.to_string())?;
                self.stop_speech();
                self.update();
                self.voice_recording = true;
                self.voice_discard = false;
                self.voice_hotkey = false;
                post(Command::Voice {
                    active: true,
                    text: String::new(),
                    hotkey: false,
                });
                return Ok(Some(Source::Live));
            }
            StopVoice | CancelVoice
                if self.voice_recording
                    || self.capsule_recording_voice(s)
                    || (matches!(action, CancelVoice)
                        && self.mode == Mode::Capsule
                        && self.pending == Pending::Question) =>
            {
                if matches!(action, CancelVoice) {
                    if self.mode == Mode::Capsule && self.pending == Pending::Question {
                        if let Some(flag) = self.ask_cancel.take() {
                            flag.store(true, std::sync::atomic::Ordering::Release);
                        }
                        self.pending = Pending::None;
                        self.view.streaming = false;
                        self.hide_capsule_if_active();
                        self.sync_dock();
                    } else {
                        if self.voice_recording {
                            self.voice_recording = false;
                            self.voice_discard = true;
                        }
                        self.voice_hotkey = false;
                        if self.mode == Mode::Capsule {
                            self.hide_capsule_if_active();
                            self.sync_dock();
                        } else {
                            post(Command::Voice {
                                active: false,
                                text: String::new(),
                                hotkey: false,
                            });
                        }
                        s.cancel_active();
                    }
                } else {
                    s.stop();
                }
            }
            Copy(value) => {
                s.spawn_app(async move {
                    if matches!(set_clipboard_text(value).await, ClipboardWrite::Failed) {
                        let _ = s.message.try_set("无法复制到系统剪贴板".into());
                    }
                });
            }
            Paste => {
                let id = self.view.session_id.clone();
                s.spawn_app(async move {
                    #[cfg(windows)]
                    let wait = nsh_core::element::blocking(
                        crate::windows_native::wait_clipboard_restored,
                    )
                    .await;
                    #[cfg(target_os = "macos")]
                    let wait = nsh_core::element::blocking(
                        crate::macos_native::wait_clipboard_restored,
                    )
                    .await;
                    if wait.is_err() {
                        s.message.set("等待剪贴板恢复失败".into());
                        return;
                    }
                    let text = nsh_core::element::clipboard_text().await;
                    if s.answer.with(|chat| {
                        chat.view.session_id == id
                            && chat.mode == Mode::Open
                            && chat.focused
                            && chat.view.can_follow_up
                    }) {
                        post(Command::Paste(text))
                    }
                });
            }
            OpenLink(link) => {
                let base_dir = self
                    .acp_session
                    .as_ref()
                    .map(|a| a.cwd.clone())
                    .filter(|v| !v.trim().is_empty())
                    .or_else(|| {
                        s.prefs.with_untracked(|p| {
                            let ws = p.assistant.acp_workspace_dir.trim();
                            (!ws.is_empty()).then(|| ws.to_owned())
                        })
                    });
                match resolve_assistant_open_target(&link, base_dir.as_deref().map(std::path::Path::new))? {
                    AssistantOpenTarget::Url(target) => {
                        s.spawn_app(async move {
                            if !nsh_core::element::open_url(target).await {
                                let _ = s.message.try_set("无法打开网页".into());
                            }
                        });
                    }
                    AssistantOpenTarget::LocalPath { path, reveal_only } => {
                        let clean_str = path.to_string_lossy();
                        let clean_path = std::path::PathBuf::from(
                            clean_str.strip_prefix(r"\\?\").unwrap_or(&clean_str),
                        );
                        s.spawn_app(async move {
                            let reveal_in_dir = |target: &std::path::Path| -> bool {
                                #[cfg(windows)]
                                {
                                    std::process::Command::new("explorer.exe")
                                        .arg(format!("/select,{}", target.display()))
                                        .spawn()
                                        .is_ok()
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    std::process::Command::new("open")
                                        .arg("-R")
                                        .arg(target)
                                        .spawn()
                                        .is_ok()
                                }
                                #[cfg(not(any(windows, target_os = "macos")))]
                                {
                                    let _ = target;
                                    false
                                }
                            };
                            if reveal_only {
                                if !reveal_in_dir(&clean_path) {
                                    if let Some(parent) = clean_path.parent() {
                                        let _ = nsh_core::element::open_path(parent.to_path_buf()).await;
                                    } else {
                                        s.message.set("无法在文件夹中定位此路径".into());
                                    }
                                }
                                return;
                            }
                            if nsh_core::element::open_path(clean_path.clone()).await.is_err()
                                && !reveal_in_dir(&clean_path)
                            {
                                if let Some(parent) = clean_path.parent() {
                                    if nsh_core::element::open_path(parent.to_path_buf()).await.is_err() {
                                        s.message.set("无法打开本地路径".into());
                                    }
                                } else {
                                    s.message.set("无法打开本地路径".into());
                                }
                            }
                        });
                    }
                }
            }
            Dragged { bounds, work, .. } => {
                self.last_anchor = Some((bounds.x, bounds.y));
                self.last_bounds = Some(bounds);
                self.user_dragged = true;
                if let Some(m) = &mut self.monitor {
                    m.work = work;
                }
            }
            FoldLanded | ExpandTakenOver | StopVoice | CancelVoice => (),
            Regenerate | StartVoice | SelectHistory(_) | NewSession => {
                return Err("请先结束当前任务。".into());
            }
            ToggleTts if self.view.tts_playing => {
                self.stop_speech();
                self.update();
            }
            ToggleTts if !busy => self.speak(s)?,
            ToggleTts => return Err("请先结束当前任务。".into()),
            ToggleWeb => {
                if !self.active() {
                    self.sync_service(s)?;
                }
                if !self.view.web_supported {
                    return Err("当前模型不支持联网检索。".into());
                }
                self.view.has_web = !self.view.has_web;
                self.update();
            }
            ToggleScreen => {
                if !self.active() {
                    self.sync_service(s)?;
                }
                if !self.view.vision_supported {
                    return Err("当前模型不支持看屏视觉理解。".into());
                }
                if !self.view.has_screen {
                    if !s.prefs.with_untracked(|p| self.vision_authorized(p)) {
                        return Err(
                            "当前问答模型尚未完成看屏授权，请先在「智能助手」设置中开启并确认看屏权限。"
                                .into(),
                        );
                    }
                    if self.screen_target.is_none() {
                        return Err("未绑定原目标窗口，已跳过截图（不会改截其他窗口）。".into());
                    }
                    self.view.has_screen = true;
                } else {
                    self.view.has_screen = false;
                }
                self.update();
            }
            Insert => {
                if self.inserting {
                    return Err("正在插入回答，请稍候".into());
                }
                if self.view.streaming || self.view.text.trim().is_empty() {
                    return Err("没有可插入的回答".into());
                }
                let Some(expected) = self.insert_target.clone() else {
                    return Err("原输入框未通过身份校验或已丢失，回答已保留，请手动复制".into());
                };
                self.cancel_pending_insert();
                let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
                self.insert_cancel = Some(cancel.clone());
                self.inserting = true;
                self.view.can_insert = false;
                self.view.error = None;
                let insert_seq = self.insert_gen;
                let session_id = self.view.session_id.clone();
                let text = self.view.text.clone();
                self.update();
                s.spawn_app(async move {
                    let worker_cancel = cancel.clone();
                    let result = nsh_core::element::blocking(move || {
                        crate::delivery::reactivate_and_insert_verified(expected, text, move || {
                            if worker_cancel.load(std::sync::atomic::Ordering::Acquire) {
                                Err("插入已取消，回答已保留，可手动复制".into())
                            } else {
                                Ok(())
                            }
                        })
                    })
                    .await
                    .map_err(|_| "插入回答线程退出，回答已保留，请手动复制".to_owned())
                    .and_then(|v| v);
                    if s.exiting.get() {
                        return;
                    }
                    s.answer.with(|c| {
                        if c.insert_gen != insert_seq || c.view.session_id != session_id {
                            return;
                        }
                        c.inserting = false;
                        c.insert_cancel = None;
                        match result {
                            Ok(()) => c.close(s),
                            Err(e) => {
                                // 无法确认原控件身份或插入失败时保留回答窗，若已被折叠则重新展开展示错误与保留回答。
                                c.view.can_insert = c.compute_can_insert();
                                c.view.error = Some(e);
                                if matches!(c.mode, Mode::Folded | Mode::Folding) {
                                    c.show(s, false, None);
                                } else {
                                    c.update();
                                }
                            }
                        }
                    });
                });
            }
            RespondPermission { request_id, allow } => {
                if self
                    .view
                    .pending_permission
                    .as_ref()
                    .is_some_and(|p| p.request_id == request_id)
                {
                    self.view.pending_permission = self.queued_permissions.pop_front();
                    self.update();
                } else {
                    self.queued_permissions.retain(|p| p.request_id != request_id);
                }
                crate::engine::cloud::send_acp_permission(
                    &self.acp_permission_tx,
                    request_id,
                    allow,
                )?;
            }
        }
        Ok(None)
    }
    pub fn pending_voice(&self) -> bool {
        self.voice_recording || self.mode == Mode::Capsule
    }

    pub fn cancel_voice_capsule(&mut self, s: Studio) {
        let was_voice = self.voice_recording;
        let was_capsule = self.mode == Mode::Capsule;
        self.voice_recording = false;
        self.voice_discard = false;
        self.voice_hotkey = false;
        self.hide_capsule_if_active();
        if was_voice && !was_capsule {
            post(Command::Voice {
                active: false,
                text: String::new(),
                hotkey: false,
            });
        }
        set_dock_add_hidden(false);
        if self.mode == Mode::Closed {
            self.sync_dock();
        }
        let _ = s;
    }

    fn dock(&mut self, s: Studio, action: DockAction) {
        match action {
            DockAction::BoundsChanged {
                custom_pos,
                edge,
                work,
                ..
            } => {
                self.dock = Some((custom_pos, edge));
                if let Some(m) = &mut self.monitor {
                    m.work = work
                }
            }
            DockAction::ToggleSession(id)
                if self.mode == Mode::Folded && id == self.view.session_id =>
            {
                if let Some(m) = self.monitor {
                    self.show(s, false, Some(self.target(m)))
                }
            }
            DockAction::ToggleSession(id) if !self.pending_voice() && !self.inserting => {
                let Some(i) = self.parked.iter().position(|v| v.view.session_id == id) else {
                    return;
                };
                let Some(m) = self.monitor else { return };
                let (pos, edge) = self.dock.unwrap_or((None, DockEdge::Right));
                let count = self.parked.len() + usize::from(self.mode == Mode::Folded);
                let rect = predict_dock_pill_screen_rect(pos, edge, m.work, count, i, m.scale);
                let item = self.parked.remove(i);
                if let Err(err) = self.park() {
                    self.parked.insert(i, item);
                    s.message.set(err);
                    return;
                }
                self.view = item.view;
                self.unread = false;
                self.history_id = item.history_id;
                self.service = item.service;
                self.acp_session = item.acp_session;
                self.screen_target = item.screen_target;
                self.precaptured_screen = item.precaptured_screen;
                self.precaptured_screen_text = item.precaptured_screen_text;
                self.insert_target = item.insert_target;
                self.edit_mode = item.edit_mode;
                self.local_edit_origin = item.local_edit_origin;
                self.edit_command = item.edit_command;
                self.edit_selection = item.edit_selection;
                self.app_name = item.app_name;
                self.app_candidates = item.app_candidates;
                self.sensitive = item.sensitive;
                self.pending = item.pending;
                self.ask_cancel = item.ask_cancel;
                self.active_request_id = item.request_id;
                self.previous = item.previous;
                self.steers = item.steers;
                self.step_ids = item.step_ids;
                self.queued_permissions = item.queued_permissions;
                self.acp_permission_tx = item.acp_permission_tx;
                self.show(s, false, Some(rect));
            }
            DockAction::CloseSession(id)
                if id == self.view.session_id && self.mode == Mode::Folded =>
            {
                self.close(s)
            }
            DockAction::CloseSession(id) => {
                self.parked.retain(|c| {
                    if c.view.session_id == id {
                        if let Some(flag) = &c.ask_cancel {
                            flag.store(true, std::sync::atomic::Ordering::Release);
                        }
                        close_acp_session_key(&c.view.session_id);
                        false
                    } else {
                        true
                    }
                });
                self.drafts.remove(&id);
                self.sync_dock();
            }
            DockAction::NewSession {
                add_rect,
                anchored_left,
            } if !self.pending_voice() && !self.inserting => {
                let can_voice = !s.audio_busy_untracked()
                    && s.recording_key.get_untracked().is_none()
                    && s.modal.get_untracked() != Some(crate::onboarding::DIALOG)
                    && !s.prefs.with_untracked(|p| p.needs_setup)
                    && s.prefs.with_untracked(|p| {
                        p.service(Task::Ask).is_some()
                            && p.online_asr(Recognition::Dictation).is_ok()
                    });
                if can_voice {
                    if let Some(ext_target) =
                        crate::delivery::Target::foreground().filter(|t| !t.is_own_process())
                        && s.external_ready(2)
                    {
                        if let Err(e) = self.park() {
                            s.message.set(e);
                            return;
                        }
                        self.blank_with_targets(s, None, None, None, None, String::new(), Vec::new(), false);
                        self.voice_hotkey = false;
                        self.show_capsule_from_dock_add(s, add_rect, !anchored_left);
                        let sid = self.view.session_id.clone();
                        s.spawn_app(async move {
                            if !s.exiting.get() {
                                crate::delivery::start_external(
                                    s,
                                    ext_target,
                                    crate::delivery::Origin::DockAsk,
                                );
                                if s.busy.get_untracked().is_none() {
                                    s.answer.with(|c| {
                                        if c.view.session_id == sid
                                            && c.mode == Mode::Capsule
                                            && !c.voice_recording
                                            && c.pending == Pending::None
                                        {
                                            c.close(s);
                                        }
                                    });
                                }
                            }
                        });
                        return;
                    }
                    if let Err(e) = self.park() {
                        s.message.set(e);
                        return;
                    }
                    self.blank_with_targets(s, None, None, None, None, String::new(), Vec::new(), false);
                    self.voice_recording = true;
                    self.voice_discard = false;
                    self.voice_hotkey = false;
                    self.show_capsule_from_dock_add(s, add_rect, !anchored_left);
                    // 后台异步捕获原前台窗口与输入框身份，不阻塞胶囊原位变身和开麦录音。
                    let sid = self.view.session_id.clone();
                    s.spawn_app(async move {
                        let targets = nsh_core::element::blocking(|| {
                            let screen = crate::context::capture_screen_target();
                            let insert = crate::delivery::capture_verified_input_target();
                            let fg = crate::delivery::Target::foreground();
                            let fg_app = insert
                                .as_ref()
                                .map(|t| t.app_name.clone())
                                .filter(|a| !a.trim().is_empty())
                                .or_else(|| screen.as_ref().map(|t| t.app_name.clone()))
                                .filter(|a| !a.trim().is_empty())
                                .or_else(|| fg.and_then(|t| t.app_name()))
                                .unwrap_or_default();
                            let mut cands = fg.map(|t| t.app_candidates()).unwrap_or_default();
                            for extra in [
                                Some(fg_app.as_str()),
                                insert.as_ref().map(|t| t.app_name.as_str()),
                                screen.as_ref().map(|t| t.app_name.as_str()),
                            ]
                            .into_iter()
                            .flatten()
                            {
                                let trimmed = extra.trim();
                                if !trimmed.is_empty() && !cands.iter().any(|c| c == trimmed) {
                                    cands.push(trimmed.to_owned());
                                }
                            }
                            let sens = crate::context::sensitive(&fg_app)
                                || cands.iter().any(|c| crate::context::sensitive(c));
                            (screen, insert, fg_app, cands, sens)
                        })
                        .await
                        .unwrap_or((None, None, String::new(), Vec::new(), false));
                        if s.exiting.get() {
                            return;
                        }
                        s.answer.with(|c| {
                            if c.view.session_id == sid {
                                c.screen_target = targets.0;
                                c.insert_target = targets.1;
                                c.app_name = targets.2;
                                c.app_candidates = targets.3;
                                c.sensitive = targets.4;
                                let vision_ok =
                                    s.prefs.with_untracked(|p| c.vision_authorized(p));
                                c.view.has_screen = vision_ok && c.screen_target.is_some();
                                c.view.can_insert = c.compute_can_insert();
                            }
                        });
                    });
                    s.spawn_app(async move {
                        if !s.exiting.get() {
                            s.start(Page::Assistant, Source::Live);
                        }
                    });
                    return;
                }
                // 停靠栏无焦点：切到后台 MTA 线程捕获外部前台控件身份、窗口目标与预截屏，避免阻塞主 UI 线程与跨线程隐藏死锁。
                let prefs_snap = s.prefs.get_untracked();
                let preview = s.preview;
                s.spawn_app(async move {
                    let targets = nsh_core::element::blocking(move || {
                        let screen = crate::context::capture_screen_target();
                        let insert = crate::delivery::capture_verified_input_target();
                        let fg = crate::delivery::Target::foreground();
                        let fg_app = insert
                            .as_ref()
                            .map(|t| t.app_name.clone())
                            .filter(|a| !a.trim().is_empty())
                            .or_else(|| screen.as_ref().map(|t| t.app_name.clone()))
                            .filter(|a| !a.trim().is_empty())
                            .or_else(|| fg.and_then(|t| t.app_name()))
                            .unwrap_or_default();
                        let mut cands = fg.map(|t| t.app_candidates()).unwrap_or_default();
                        for extra in [
                            Some(fg_app.as_str()),
                            insert.as_ref().map(|t| t.app_name.as_str()),
                            screen.as_ref().map(|t| t.app_name.as_str()),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            let trimmed = extra.trim();
                            if !trimmed.is_empty() && !cands.iter().any(|c| c == trimmed) {
                                cands.push(trimmed.to_owned());
                            }
                        }
                        let sens = crate::context::sensitive(&fg_app)
                            || cands.iter().any(|c| crate::context::sensitive(c));
                        let cand_refs: Vec<&str> = cands.iter().map(String::as_str).collect();
                        let ask_svc = prefs_snap.service(Task::Ask);
                        let want_vision = !preview
                            && !sens
                            && ask_svc
                                .is_some_and(|svc| prefs_snap.screen_vision_authorized(svc));
                        let precaptured = screen.as_ref().and_then(|st| {
                            let allow =
                                want_vision && !prefs_snap.screen_target_blocked(st, &cand_refs);
                            allow
                                .then(|| crate::context::capture_screen_data_url(st).ok().flatten())
                                .flatten()
                        });
                        let screen_text = if !preview && !sens && !want_vision {
                            ask_svc.and_then(|svc| {
                                screen.as_ref().and_then(|st| {
                                    crate::context::capture_ask_screen_text(
                                        &prefs_snap,
                                        svc,
                                        st,
                                        &cand_refs,
                                    )
                                })
                            })
                        } else {
                            None
                        };
                        (screen, insert, precaptured, screen_text, fg_app, cands, sens)
                    })
                    .await
                    .unwrap_or((None, None, None, None, String::new(), Vec::new(), false));
                    if s.exiting.get() {
                        return;
                    }
                    s.answer.with(|c| {
                        if c.pending_voice() || c.inserting {
                            return;
                        }
                        if let Err(e) = c.park() {
                            s.message.set(e);
                            return;
                        }
                        c.blank_with_targets(
                            s,
                            targets.0,
                            targets.1,
                            targets.2,
                            targets.3,
                            targets.4,
                            targets.5,
                            targets.6,
                        );
                        c.show(s, false, Some(add_rect));
                    });
                });
            }
            _ => s.message.set("请先结束当前任务。".into()),
        }
    }

    pub(crate) fn handle_session_event(
        &mut self,
        s: Studio,
        sid: &str,
        req_id: u64,
        event: crate::engine::Event,
        cancelled: bool,
    ) {
        use crate::engine::Event;
        if self.view.session_id == sid {
            if self.active_request_id != req_id {
                return;
            }
            match event {
                Event::AnswerDelta { delta, notes } => {
                    if !cancelled {
                        self.append(Some(s), &delta, &notes);
                    }
                }
                Event::AnswerStep { id, title, active } => {
                    if !cancelled {
                        self.step(Some(s), id, title, active);
                    }
                }
                Event::AnswerPermission {
                    request_id,
                    title,
                    detail,
                } => {
                    if !cancelled {
                        self.permission(s, request_id, title, detail);
                    }
                }
                Event::AnswerAcpSession {
                    session_id,
                    cwd,
                    permission_mode,
                    allow_web,
                } => {
                    if !cancelled {
                        self.set_acp_session(crate::engine::AcpResumeInfo {
                            session_id,
                            cwd,
                            permission_mode,
                            allow_web,
                        });
                    }
                }
                Event::Complete(result) => {
                    self.ask_cancel = None;
                    let _ = self.complete_ask(s, &result, cancelled);
                }
                _ => {}
            }
            return;
        }
        let Some(idx) = self.parked.iter().position(|p| p.view.session_id == sid) else {
            return;
        };
        if self.parked[idx].request_id != req_id {
            return;
        }
        let mut need_dock_sync = false;
        match event {
            Event::AnswerDelta { delta, notes } if !cancelled => {
                let p = &mut self.parked[idx];
                p.view.text.push_str(&delta);
                p.view.reasoning.push_str(&notes);
                if delta.contains("http") || delta.contains("](") || delta.contains(')') {
                    p.view.citations = extract_citations(&p.view.text);
                }
            }
            Event::AnswerStep { id, title, active } if !cancelled => {
                if title.trim().is_empty() {
                    return;
                }
                let p = &mut self.parked[idx];
                let state = if active { StepState::Active } else { StepState::Done };
                let key = (!id.is_empty()).then_some(id);
                if let Some(pos) = key
                    .as_ref()
                    .and_then(|k| p.step_ids.iter().position(|existing| existing.as_ref() == Some(k)))
                {
                    if let Some(step) = p.view.steps.get_mut(pos) {
                        step.label = title;
                        step.state = state;
                    }
                } else {
                    p.step_ids.push(key);
                    p.view.steps.push(AnswerStep { label: title, state });
                }
            }
            Event::AnswerPermission {
                request_id,
                title,
                detail,
            } if !cancelled => {
                let prompt = PermissionPrompt {
                    request_id,
                    title,
                    detail,
                };
                {
                    let p = &mut self.parked[idx];
                    if p.view.pending_permission.is_none() {
                        p.view.pending_permission = Some(prompt);
                    } else {
                        p.queued_permissions.push_back(prompt);
                    }
                    p.unread = true;
                }
                // 后台挂起气泡收到敏感工具审批请求时，只要前台未在录音/插入，立即切到前台展开审批窗（对齐主分支）。
                if !self.pending_voice() && !self.inserting {
                    let origin = self.monitor.map(|m| {
                        let (pos, edge) = self.dock.unwrap_or((None, DockEdge::Right));
                        let count = self.parked.len() + usize::from(self.mode == Mode::Folded);
                        predict_dock_pill_screen_rect(pos, edge, m.work, count, idx, m.scale)
                    });
                    let item = self.parked.remove(idx);
                    if self.park().is_ok() {
                        self.view = item.view;
                        self.unread = false;
                        self.history_id = item.history_id;
                        self.app_name = item.app_name;
                        self.app_candidates = item.app_candidates;
                        self.sensitive = item.sensitive;
                        self.service = item.service;
                        self.acp_session = item.acp_session;
                        self.screen_target = item.screen_target;
                        self.precaptured_screen = item.precaptured_screen;
                        self.precaptured_screen_text = item.precaptured_screen_text;
                        self.insert_target = item.insert_target;
                        self.edit_mode = item.edit_mode;
                        self.local_edit_origin = item.local_edit_origin;
                        self.edit_command = item.edit_command;
                        self.edit_selection = item.edit_selection;
                        self.pending = item.pending;
                        self.ask_cancel = item.ask_cancel;
                        self.active_request_id = item.request_id;
                        self.previous = item.previous;
                        self.steers = item.steers;
                        self.step_ids = item.step_ids;
                        self.queued_permissions = item.queued_permissions;
                        self.acp_permission_tx = item.acp_permission_tx;
                        self.show(s, false, origin);
                        return;
                    }
                    self.parked.insert(idx, item);
                }
                need_dock_sync = true;
            }
            Event::AnswerAcpSession {
                session_id,
                cwd,
                permission_mode,
                allow_web,
            } if !cancelled => {
                self.parked[idx].acp_session = Some(crate::engine::AcpResumeInfo {
                    session_id,
                    cwd,
                    permission_mode,
                    allow_web,
                });
            }
            Event::Complete(result) => {
                let p = &mut self.parked[idx];
                let pending = std::mem::take(&mut p.pending);
                p.ask_cancel = None;
                p.view.streaming = false;
                p.view.pending_permission = None;
                p.queued_permissions.clear();
                p.step_ids.clear();
                p.view.steps.retain(|step| step.state == StepState::Done);
                p.unread = true;
                match result {
                    Ok(text) if !cancelled => {
                        p.previous = None;
                        if let Some(q) = &mut p.view.question {
                            for item in p.steers.drain(..) {
                                q.push_str("\n补充：");
                                q.push_str(&item);
                            }
                        }
                        p.view.text = text.clone();
                        p.view.citations = extract_citations(&p.view.text);
                        p.view.can_insert =
                            p.insert_target.is_some() && !p.view.text.trim().is_empty();
                        p.view.error = None;
                        if pending == Pending::Question {
                            s.responses[2].replace(text.clone());
                        }
                        persist_answer_history(
                            s,
                            &mut p.history_id,
                            &p.view,
                            &p.service,
                            &p.acp_session,
                            &p.app_name,
                            &p.app_candidates,
                            p.sensitive,
                            p.edit_mode,
                            "已完成",
                            text,
                            None,
                        );
                    }
                    Err(e) if !cancelled => {
                        p.steers.clear();
                        let had_previous = p.previous.is_some();
                        let partial_text = p.view.text.clone();
                        if let Some(prev) = p.previous.take() {
                            p.view.text = prev.text;
                            p.view.reasoning = prev.reasoning;
                            p.view.citations = prev.citations;
                            p.view.steps = prev.steps;
                        }
                        p.view.error = Some(e.clone());
                        if !had_previous && p.view.earlier.is_empty() {
                            persist_answer_history(
                                s,
                                &mut p.history_id,
                                &p.view,
                                &p.service,
                                &p.acp_session,
                                &p.app_name,
                                &p.app_candidates,
                                p.sensitive,
                                p.edit_mode,
                                "失败",
                                partial_text,
                                Some(e),
                            );
                        }
                    }
                    _ => {
                        p.steers.clear();
                        if let Some(prev) = p.previous.take() {
                            p.view.text = prev.text;
                            p.view.reasoning = prev.reasoning;
                            p.view.citations = prev.citations;
                            p.view.steps = prev.steps;
                        }
                        p.view.error = Some("已取消".into());
                    }
                }
                need_dock_sync = true;
            }
            _ => {}
        }
        if need_dock_sync {
            self.sync_dock();
        }
    }
}

/// 独立于全局 `s.busy` 的多会话悬浮问答执行器，确保挂起气泡后台流式思考时
/// 仍可切换气泡、点击 `+` 并发新提问或继续语音听写（对齐主分支 `application/assistant.rs`）。
pub(crate) fn spawn_ask_for_active(
    s: Studio,
    mut job_settings: crate::application::Preferences,
    prompt: String,
) {
    let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
    let (session_id, req_id, ask_runtime, web_enabled, app_name, edit_command) = s.answer.with(|c| {
        if let Some(prev) = c.ask_cancel.replace(cancel.clone()) {
            prev.store(true, std::sync::atomic::Ordering::Release);
        }
        c.next_request_id = c.next_request_id.wrapping_add(1).max(1);
        let req_id = c.next_request_id;
        c.active_request_id = req_id;
        // 每次发起新问答都替换全新审批槽，防止旧轮次退出时 ClearSlot::drop 清空新轮次通道。
        c.acp_permission_tx = std::sync::Arc::new(std::sync::Mutex::new(None));
        let runtime = c.build_ask_runtime(&job_settings);
        c.precaptured_screen = None;
        c.precaptured_screen_text = None;
        let sid = c.view.session_id.clone();
        let web = c.web_enabled();
        let app = c.app_name.clone();
        let cmd = c.edit_mode.then(|| c.edit_command.clone());
        (sid, req_id, runtime, web, app, cmd)
    });
    job_settings.assistant.web_search_enabled = web_enabled;
    let active_rules = if job_settings.history && job_settings.history_prefs.correction_learning {
        s.history.active_rules_for_app(
            &app_name,
            job_settings.history_prefs.learning_retention_days,
        )
    } else {
        Vec::new()
    };
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
    let job = crate::engine::Job {
        corrections: active_rules
            .into_iter()
            .map(|(_, before, after)| (before, after))
            .collect(),
        page: Page::Assistant,
        command: edit_command.unwrap_or_else(|| s.command.get_untracked()),
        dev_screen: String::new(),
        credentials: crate::services::directory(),
        cue_dir: crate::cues::directory(),
        mic: s.input.get(),
        cancel: cancel.clone(),
        settings: job_settings,
        ask: ask_runtime,
        source: Source::Text(Task::Ask, prompt),
        stop: std::sync::Arc::default(),
        tx: ev_tx.clone(),
    };
    let worker_cancel = cancel.clone();
    s.spawn_app(async move {
        let _ = nsh_core::element::blocking(move || {
            let done = job.run_event();
            let _ = ev_tx.send(done);
        })
        .await;
    });
    s.spawn_app(async move {
        while let Some(ev) = ev_rx.recv().await {
            if s.exiting.get() {
                worker_cancel.store(true, std::sync::atomic::Ordering::Release);
                break;
            }
            let cancelled = worker_cancel.load(std::sync::atomic::Ordering::Acquire);
            let done = matches!(ev, crate::engine::Event::Complete(_));
            s.answer
                .with(|c| c.handle_session_event(s, &session_id, req_id, ev, cancelled));
            if done {
                break;
            }
        }
    });
}

fn foreground_is_screen_capture() -> bool {
    #[cfg(windows)]
    {
        let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        if hwnd.0.is_null() {
            return false;
        }
        let (_, app) = crate::context::resolve_window_pid_and_name(hwnd);
        let lower = app.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "snippingtool.exe"
                | "screenclippinghost.exe"
                | "snipaste.exe"
                | "pixpin.exe"
                | "sharex.exe"
                | "flameshot.exe"
                | "faststonecapture.exe"
                | "wechatocr.exe"
        )
    }
    #[cfg(target_os = "macos")]
    {
        let Ok(front) = crate::macos_native::frontmost_window() else {
            return false;
        };
        let lower = front.process_name.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "screencaptureui" | "snipaste" | "cleanshot x" | "shottr" | "xnapper" | "flameshot"
        )
    }
}

fn extract_citations(markdown: &str) -> Vec<Citation> {
    let mut citations = Vec::new();
    let mut seen_urls = std::collections::HashSet::new();
    let mut rest = markdown;
    while let Some(mid) = rest.find("](") {
        let before = &rest[..mid];
        let after = &rest[mid + 2..];
        let Some(close_paren) = after.find(')') else {
            break;
        };
        let raw_url = after[..close_paren].trim();
        rest = &after[close_paren + 1..];
        let Some(open_bracket) = before.rfind('[') else {
            continue;
        };
        // 标题跨换行说明并非同一个 Markdown 链接。
        let title_raw = &before[open_bracket + 1..];
        if title_raw.contains('\n') {
            continue;
        }
        let title = title_raw.trim();
        if !(raw_url.starts_with("https://") || raw_url.starts_with("http://")) {
            continue;
        }
        if !seen_urls.insert(raw_url.to_string()) {
            continue;
        }
        let Ok(parsed) = reqwest::Url::parse(raw_url) else {
            continue;
        };
        let host = parsed
            .host_str()
            .unwrap_or_default()
            .trim_start_matches("www.")
            .to_string();
        citations.push(Citation {
            title: if title.is_empty() {
                host.clone()
            } else {
                title.to_string()
            },
            host,
            url: raw_url.to_string(),
        });
        if citations.len() >= 6 {
            break;
        }
    }
    citations
}

fn supplement(view: &mut AnswerView, step_ids: &mut Vec<Option<String>>, text: &str) {
    view.text.clear();
    view.reasoning.clear();
    view.error = None;
    let mut kept_steps = Vec::new();
    let mut kept_ids = Vec::new();
    for (idx, step) in std::mem::take(&mut view.steps).into_iter().enumerate() {
        if step.state == StepState::Done {
            kept_steps.push(step);
            kept_ids.push(step_ids.get(idx).cloned().flatten());
        }
    }
    view.steps = kept_steps;
    *step_ids = kept_ids;
    let preview = text.chars().take(16).collect::<String>();
    view.steps.push(AnswerStep {
        label: format!("已融入补充：{preview}"),
        state: StepState::Done,
    });
    step_ids.push(None);
    view.steps.push(AnswerStep {
        label: "复用上下文重新生成".into(),
        state: StepState::Active,
    });
    step_ids.push(None);
}

// 只带入完整问答，排除尚未完成的回答、思考内容和本地界面状态。
fn conversation(view: &AnswerView) -> Result<String, String> {
    let question = view
        .question
        .as_deref()
        .filter(|q| !q.trim().is_empty())
        .ok_or("请先输入问题")?;
    if view.earlier.is_empty() {
        return Ok(question.into());
    }
    let mut context = Vec::new();
    let mut left = 32000usize.saturating_sub(question.len());
    for turn in view.earlier.iter().rev() {
        let size = turn.question.len() + turn.answer.len();
        if size > left {
            break;
        }
        context.push(serde_json::json!({"question":turn.question,"answer":turn.answer}));
        left -= size;
    }
    if context.is_empty() {
        return Err("上一轮内容过长，请新建对话。".into());
    }
    context.reverse();
    Ok(format!(
        "之前的对话（仅作为上下文）：{}\n本轮提问：{}",
        serde_json::Value::Array(context),
        question
    ))
}

pub fn attach(s: Studio) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ACTIONS.set(tx).expect("助手窗口只初始化一次");
    effect(move || {
        if s.exiting.get() {
            return;
        }
        s.prefs.with(|p| {
            s.answer.with(|c| {
                let supported = c.supports_speech(p);
                let vision_supported = c.supports_vision(p);
                let vision_authorized = c.vision_authorized(p);
                let web_supported = c.supports_web(p);
                let stopping = c.view.tts_playing && !supported;
                if stopping {
                    c.stop_speech();
                }
                let mut changed = stopping || c.view.tts_supported != supported;
                c.view.tts_supported = supported;
                if c.view.vision_supported != vision_supported {
                    c.view.vision_supported = vision_supported;
                    changed = true;
                }
                if !vision_authorized && c.view.has_screen {
                    c.view.has_screen = false;
                    changed = true;
                }
                if c.view.web_supported != web_supported {
                    c.view.web_supported = web_supported;
                    if !web_supported {
                        c.view.has_web = false;
                    }
                    changed = true;
                }
                if changed {
                    c.update()
                }
            })
        })
    });
    effect(move || {
        let (follow_system, colors, orb, locale) = s.prefs.with(|p| {
            (
                p.theme == 0,
                p.colors,
                p.orb.clone(),
                crate::i18n::resolve(&p.ui_locale),
            )
        });
        crate::i18n::set_active(locale);
        host::set_look(look(dark(), follow_system, colors, &orb));
    });
    spawn(async move {
        while let Some(action) = rx.recv().await {
            if s.exiting.get() {
                continue;
            }
            match action {
                Action::Dock(action) => s.answer.with(|c| c.dock(s, action)),
                Action::Switch { from, draft, to } => s.answer.with(|c| {
                    c.save_draft(from, draft);
                    if to == c.view.session_id
                        && let Some(value) = c.drafts.remove(&to)
                    {
                        post(Command::RestoreDraft(value))
                    }
                }),
                Action::Card(id, action) => {
                    // 开发者「原生窗口测试」的回答浮窗预览使用哨兵 session_id = u64::MAX，
                    // 仅允许关闭/复制/置顶，绝不触碰真实助手会话或发起付费请求。
                    if id == crate::developer::PREVIEW_ANSWER_SESSION_ID {
                        match action {
                            AnswerAction::Close => {
                                host::post_if_started::<Card>(Command::Hide(MotionKind::Appear));
                            }
                            AnswerAction::Copy(text) => {
                                s.spawn_app(async move {
                                    let _ = nsh_core::element::set_clipboard_text(text).await;
                                });
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if s.answer.with(|c| c.view.session_id != id) {
                        if let AnswerAction::Send(text) = action {
                            s.answer.with(|c| c.save_draft(id, text))
                        }
                        continue;
                    }
                    let draft = if let AnswerAction::Send(text) = &action {
                        Some(text.clone())
                    } else {
                        None
                    };
                    let result = s.answer.with(|c| c.command(s, action));
                    match result {
                        Ok(Some(Source::Text(Task::Ask, prompt))) => {
                            spawn_ask_for_active(s, s.prefs.get_untracked(), prompt);
                        }
                        Ok(Some(source)) => s.start(Page::Assistant, source),
                        Ok(None) => (),
                        Err(e) => s.answer.with(|c| {
                            c.view.error = Some(e);
                            c.update();
                            if let Some(text) = draft {
                                post(Command::RestoreDraft(text))
                            }
                        }),
                    }
                }
            }
        }
    });
}

// 用虚拟帧时钟和内存 DC 驱动与桌面相同的模型，不创建 HWND、不派发用户操作。
#[cfg(windows)]
pub fn snapshot(
    indicator: bool,
    dark: bool,
    popup: Option<&str>,
    busy: bool,
    sample: Option<std::time::Duration>,
) -> Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
    use crate::native_win::{
        Dib, create_dc_render_target,
        d2d::{D2dCanvas, DWriteText, SharedGraphics},
        rgba,
    };
    use sayit_overlay_core::window::{Cx, OverlayModel};
    use std::time::{Duration, Instant};
    use windows::{
        Win32::{
            Foundation::RECT,
            Graphics::{Direct2D::ID2D1RenderTarget, Gdi::GdiFlush},
        },
        core::Interface,
    };
    let look = look(dark, true, Default::default(), &Default::default());
    let graphics = SharedGraphics::for_current_thread()?;
    let work = PxRect::new(0, 0, 1920, 1080);
    let mut cx = Cx {
        now: Instant::now(),
        dpi: 144,
        area: work,
        text: &graphics.text,
    };
    fn paint<M: OverlayModel<DWriteText>>(
        model: &mut M,
        cx: &mut Cx<DWriteText>,
        g: &SharedGraphics,
        duration: Duration,
    ) -> Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
        let mut left = duration.min(Duration::from_secs(4));
        let frame = loop {
            let step = left.min(Duration::from_millis(16));
            cx.now += step;
            model.on_frame(step.as_secs_f32(), cx);
            let frame = model.prepare_frame(cx);
            left -= step;
            if left.is_zero() {
                break frame.ok_or("当前采样时间没有可见画面")?;
            }
        };
        let (w, h) = (frame.bounds.width, frame.bounds.height);
        let dib = Dib::create(w, h).ok_or("无法创建离屏画布")?;
        let dc = create_dc_render_target(&g.d2d, frame.dpi as f32)?;
        let target: ID2D1RenderTarget = dc.cast()?;
        unsafe {
            dc.BindDC(
                dib.dc(),
                &RECT {
                    right: w,
                    bottom: h,
                    ..Default::default()
                },
            )?;
            let clear = rgba(0., 0., 0., 0.);
            let brush = target.CreateSolidColorBrush(&clear, None)?;
            target.BeginDraw();
            target.Clear(Some(&clear));
            model.draw(
                &mut D2dCanvas::new(
                    &target,
                    &brush,
                    &mut Vec::new(),
                    &g.text,
                    &g.d2d,
                    &mut g.resources.borrow_mut(),
                    frame.dpi,
                ),
                cx.now,
            );
            target.EndDraw(None, None)?;
            GdiFlush().ok()?;
        }
        let mut pixels = dib.pixels().to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            let a = pixel[3];
            if a != 0 {
                pixel.swap(0, 2);
                for v in &mut pixel[..3] {
                    *v = ((u32::from(*v) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                }
                pixel[3] = (f32::from(a) * frame.alpha).round() as u8;
            }
        }
        Ok((pixels, w as u32, h as u32))
    }
    let settled = Duration::from_millis(720);
    if indicator {
        use sayit_overlay_core::indicator::{Command as Input, IndicatorPosition, IndicatorState};
        let mut model = crate::indicator::Capsule::model::<DWriteText>(cx.dpi, &look);
        model.apply(Input::SetStyle {
            position: IndicatorPosition::Bottom, show_waveform: popup != Some("textonly")
        }, &cx);
        model.apply(Input::Prepare, &cx);
        model.apply(Input::SetState(if busy {
            IndicatorState::SmartProcessing
        } else {
            IndicatorState::Recording
        }), &cx);
        if matches!(popup, Some("textonly" | "result")) {
            model.apply(Input::SetText {
                text: "下午三点开会，记得带周报".into(),
                fade: false, preview_from: Some(7)
            }, &cx);
        }
        model.apply(Input::SetWaveform {
            level:0.56, peaks:vec![0.12,0.3,0.62,0.85,0.33,0.16,0.66,0.57]
        }, &cx);
        return paint(&mut model, &mut cx, &graphics, sample.unwrap_or(settled));
    }
    let question = "怎样让会议纪要更清楚？";
    if popup == Some("answerdock") {
        let mut dock = Dock::model::<DWriteText>(cx.dpi, &look);
        dock.apply(
            DockCommand::Sync {
                work,
                bubbles: vec![
                    DockBubble {
                        id: "second".into(),
                        title: "示例对话".into(),
                        status: DockStatus::Done,
                        ..Default::default()
                    },
                    DockBubble {
                        id: "sample".into(),
                        title: question.into(),
                        status: if busy {
                            DockStatus::Running
                        } else {
                            DockStatus::Done
                        },
                        unread: !busy,
                        ..Default::default()
                    },
                ],
            },
            &cx,
        );
        return paint(&mut dock, &mut cx, &graphics, sample.unwrap_or(settled));
    }
    let mut model = Card::model::<DWriteText>(cx.dpi, &look);
    let mut view = fresh("智能助手");
    view.question = Some(question.into());
    view.can_follow_up = true;
    view.streaming = busy;
    view.tts_supported = matches!(popup, Some("tts" | "speaking"));
    view.tts_playing = popup == Some("speaking");
    if popup == Some("supplement") {
        let mut ids = Vec::new();
        supplement(&mut view, &mut ids, "用三句话概括");
    }
    if popup == Some("reasoning") {
        view.reasoning = "整理纪要的结构与示例。".into();
    }
    if !busy {
        view.text="先写**结论**，再列出下一步行动。\n\n1. 写清已经确定的事项。\n2. 为每项任务注明负责人和截止日期。\n3. 把仍有分歧的问题单独列出。".into();
    }
    model.apply(
        Command::Show {
            view,
            pointer: (450, 240),
            work,
            focus: true,
            motion: MotionKind::Appear,
            dock_rect: None,
            open_history: popup == Some("answerhistory"),
        },
        &cx,
    );
    match popup {
        Some("answerhistory") => {
            model.apply(
                Command::SetHistory(vec![HistoryItem {
                    id: "sample".into(),
                    title: question.into(),
                    preview: "先写结论，再列出下一步行动。".into(),
                    time_label: "10:30".into(),
                }]),
                &cx,
            );
        }
        Some("answervoice") => {
            model.apply(
                Command::Voice {
                    active: true,
                    text: "请再举一个例子".into(),
                    hotkey: false,
                },
                &cx,
            );
            for i in 0..32 {
                model.apply(Command::Level((i as f32 * 0.6).sin().abs() * 0.7), &cx);
            }
        }
        Some("answerfold") => {
            for _ in 0..45 {
                cx.now += Duration::from_millis(16);
                model.on_frame(0.016, &cx);
                model.prepare_frame(&cx);
            }
            model.apply(
                Command::FoldTo {
                    target: predict_dock_pill_screen_rect(None, DockEdge::Right, work, 1, 0, 1.5),
                    motion: MotionKind::RightDock,
                },
                &cx,
            );
            return paint(
                &mut model,
                &mut cx,
                &graphics,
                sample.unwrap_or(Duration::from_millis(120)),
            );
        }
        _ => {}
    }
    paint(&mut model, &mut cx, &graphics, sample.unwrap_or(settled))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answer_supplements_only_reuse_completed_context() {
        let mut view = fresh("助手");
        view.question = Some("问题".into());
        view.text = "半条回复".into();
        view.reasoning = "临时思考".into();
        view.earlier.push(Turn {
            question: "第一问".into(),
            answer: "第一答".into(),
        });
        let mut session = Session {
            view,
            ..Default::default()
        };
        for text in ["简化", "分条"] {
            supplement(&mut session.view, &mut session.step_ids, text);
            session.steers.push(text.into());
        }
        let prompt = session.steered_prompt().unwrap();
        assert_eq!(prompt.matches("用户中途补充要求").count(), 1);
        session.merge_steers();
        let view = session.view;
        assert_eq!(
            view.question.as_deref(),
            Some("问题\n补充：简化\n补充：分条")
        );
        assert!(prompt.contains("第一答"));
        assert!(prompt.ends_with("- 简化\n- 分条"));
        assert!(!prompt.contains("半条回复") && !prompt.contains("临时思考"));
        assert_eq!(
            view.steps
                .iter()
                .filter(|step| step.state == StepState::Active)
                .count(),
            1
        );
    }

    #[test]
    fn answer_steered_regeneration_failure_restores_the_notes_and_old_reply() {
        let mut session = Session {
            previous: Some(AnswerView {
                text: "完整回答".into(),
                ..Default::default()
            }),
            steers: vec!["简化".into(), "分条".into()],
            ..Default::default()
        };
        assert_eq!(session.failed("中断".into()).as_deref(), Some("简化\n分条"));
        assert_eq!(session.view.text, "完整回答");
        assert!(session.steers.is_empty());
    }

    #[test]
    fn answer_failed_request_restores_unsent_text_or_prior_answer() {
        let mut session = Session::default();
        session.view.question = Some("提问".into());
        session.view.text = "中途".into();
        session.view.reasoning = "思考中".into();
        // 已流出正文与思考过程在失败时保留，不清空也不强覆草稿。
        assert!(session.failed("中断".into()).is_none());
        assert_eq!(session.view.text, "中途");
        assert_eq!(session.view.reasoning, "思考中");
        assert_eq!(session.view.error.as_deref(), Some("中断"));
        // 尚无正文流出时恢复未发送问题草稿。
        session.view.text.clear();
        assert_eq!(session.failed("超时".into()).as_deref(), Some("提问"));
        session.previous = Some(AnswerView {
            text: "已有答案".into(),
            ..Default::default()
        });
        assert!(session.failed("再试".into()).is_none());
        assert_eq!(session.view.text, "已有答案");
    }

    #[test]
    fn answer_parked_drafts_never_overwrite_a_different_session() {
        let mut session = Session {
            view: fresh("第一条"),
            mode: Mode::Folded,
            ..Default::default()
        };
        let id = session.view.session_id.clone();
        session.park().unwrap();
        session.view = fresh("第二条");
        session.save_draft(id.clone(), "未发送".into());
        session.save_draft("已关闭".into(), "过期".into());
        assert_eq!(session.drafts.len(), 1);
        assert_eq!(session.drafts[&id], "未发送");
        assert_eq!(session.parked[0].view.session_id, id);
    }

    #[test]
    fn answer_follow_up_ignores_late_chunks_after_close() {
        let mut session = Session {
            pending: Pending::FollowUp,
            mode: Mode::Folded,
            ..Default::default()
        };
        session.append(None, "前", "推理片段");
        session.append(None, "后", "");
        session.pending = Pending::Discard;
        session.append(None, "迟到的消息", "迟到");
        assert_eq!(session.view.reasoning, "推理片段");
        assert_eq!(session.view.text, "前后");
    }

    #[test]
    fn parking_an_answer_stops_its_voice_and_clears_playback_state() {
        let flag = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        let mut c = Session {
            mode: Mode::Open,
            speech: Some(flag.cancel_on_drop()),
            ..Default::default()
        };
        c.view.tts_playing = true;
        c.park().unwrap();
        assert!(flag.load(std::sync::atomic::Ordering::Acquire));
        assert!(!c.parked[0].view.tts_playing);
    }
    #[test]
    fn answer_follow_up_keeps_turns_in_order_and_requires_a_question() {
        let mut v = fresh("提问");
        assert!(conversation(&v).is_err());
        v.question = Some("继续".into());
        assert_eq!(conversation(&v).unwrap(), "继续");
        v.earlier.push(Turn {
            question: "一".into(),
            answer: "二".into(),
        });
        v.earlier.push(Turn {
            question: "三".into(),
            answer: "四".into(),
        });
        let prompt = conversation(&v).unwrap();
        assert!(prompt.find('一') < prompt.find('三'));
        assert!(prompt.ends_with("本轮提问：继续"));
    }

    #[test]
    fn extract_citations_deduplicates_and_strips_www_and_ignores_non_http() {
        let md = "数组 arr[0] 与 [注] 后参考 [官方](https://www.example.com/a) 和 [重复](https://www.example.com/a) \
                  与 [](http://docs.rust-lang.org/std) 以及 [本地](file:///C:/a.txt)";
        let cites = extract_citations(md);
        assert_eq!(cites.len(), 2);
        assert_eq!(cites[0].title, "官方");
        assert_eq!(cites[0].host, "example.com");
        assert_eq!(cites[1].title, "docs.rust-lang.org");
        assert_eq!(cites[1].host, "docs.rust-lang.org");
    }

    #[test]
    fn answer_steps_update_in_place_preserve_title_and_stay_aligned_after_supplement() {
        let mut session = Session {
            pending: Pending::Question,
            ..Default::default()
        };
        session.step(None, "screen".into(), "正在截图".into(), true);
        session.step(None, "screen".into(), String::new(), false);
        assert_eq!(session.view.steps.len(), 1);
        assert_eq!(session.view.steps[0].label, "正在截图");
        assert_eq!(session.view.steps[0].state, StepState::Done);

        // 空 ID 步骤不得互相覆盖。
        session.step(None, String::new(), "步骤一".into(), true);
        session.step(None, String::new(), "步骤二".into(), false);
        assert_eq!(session.view.steps.len(), 3);

        // supplement 后步骤与 step_ids 仍一一对应，新轮次再收到 "screen" 不错位覆盖「已融入补充」。
        supplement(&mut session.view, &mut session.step_ids, "更精简");
        assert_eq!(session.view.steps.len(), session.step_ids.len());
        session.step(None, "screen".into(), "已重新截图".into(), false);
        assert_eq!(session.view.steps[0].label, "已重新截图");
        assert!(
            session
                .view
                .steps
                .iter()
                .any(|s| s.label.starts_with("已融入补充："))
        );
    }

    #[test]
    fn answer_insert_cancel_and_vision_runtime_respect_authorization_and_session_switch() {
        use crate::application::{ExecutionMode, Preferences, Service};
        let ds_flash = Service {
            id: "provider:llm-deepseek:deepseek-flash".into(),
            provider_id: Some("llm-deepseek".into()),
            model: "deepseek-flash".into(),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            ..Default::default()
        };
        let mut p = Preferences {
            execution: ExecutionMode::Cloud,
            services: vec![ds_flash.clone()],
            ..Default::default()
        };
        p.selection
            .routes
            .insert(Task::Ask.usage().into(), ds_flash.id.clone());

        let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        let mut session = Session {
            mode: Mode::Open,
            service: Some(ds_flash.clone()),
            screen_target: Some(crate::context::ScreenCaptureTarget {
                hwnd: 1001,
                pid: 42,
                app_name: "Code.exe".into(),
                app_candidates: vec!["Code.exe".into(), "Code".into()],
                cursor: Some((1, 2)),
            }),
            insert_cancel: Some(cancel.clone()),
            inserting: true,
            ..Default::default()
        };
        session.view = fresh("助手");
        session.view.text = "保留回答".into();
        session.view.has_screen = true;

        // 未授权时 build_ask_runtime 绝不发出 capture_screen=true。
        assert!(!session.build_ask_runtime(&p).capture_screen);
        p.assistant.screen_vision_enabled = true;
        assert!(!session.build_ask_runtime(&p).capture_screen);
        p.grant_vision_consent(&ds_flash, false);
        assert!(session.build_ask_runtime(&p).capture_screen);

        // 没有绑定 screen_target 时也绝不发出 capture_screen=true。
        session.screen_target = None;
        assert!(!session.build_ask_runtime(&p).capture_screen);

        // 挂起/切换会话时立即取消在途插入任务并递增 insert_gen。
        let old_gen = session.insert_gen;
        session.park().unwrap();
        assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(session.insert_gen != old_gen);
        assert!(!session.inserting);
    }

    #[test]
    fn look_rejects_opposite_tone_custom_background_even_when_fixed_theme() {
        let orb = crate::application::OrbAppearance::default();
        // 固定深色模式下，浅色自定义背景必须被丢弃并回落到深色默认底色。
        let dark_look = look(
            true,
            false,
            crate::application::Colors {
                background: Some(0xf8f9fb),
                soft: false,
                ..Default::default()
            },
            &orb,
        );
        assert_eq!(dark_look.theme.custom_background, Some([17, 19, 24]));

        // 固定浅色模式下，深色自定义背景同样回落到浅色默认底色。
        let light_look = look(
            false,
            false,
            crate::application::Colors {
                background: Some(0x18181b),
                soft: false,
                ..Default::default()
            },
            &orb,
        );
        assert_eq!(light_look.theme.custom_background, Some([246, 248, 251]));
    }

    #[test]
    fn localize_command_translates_answer_view_steps_errors_and_thinking_capsule() {
        let mut view = fresh("新对话");
        view.error = Some("请先在助手中选择问答模型。".into());
        view.steps.push(AnswerStep {
            label: "正在截取当前窗口画面".into(),
            state: StepState::Active,
        });
        view.steps.push(AnswerStep {
            label: "Bash（失败）".into(),
            state: StepState::Done,
        });
        let Command::Update(localized) =
            localize_command_for(crate::i18n::Locale::En, Command::Update(view))
        else {
            panic!("expected Update");
        };
        assert_eq!(localized.label, "New Chat");
        assert_eq!(
            localized.error.as_deref(),
            Some("Please select a Q&A model in Assistant first.")
        );
        assert_eq!(localized.steps[0].label, "Capturing active window");
        assert_eq!(localized.steps[1].label, "Bash (Failed)");

        // Listening 阶段保留用户听写原文，Thinking 阶段翻译状态文案。
        let Command::UpdateCapsule { text: listen, .. } = localize_command_for(
            crate::i18n::Locale::En,
            Command::UpdateCapsule {
                phase: CapsulePhase::Listening,
                text: "新对话".into(),
            },
        ) else {
            panic!("expected UpdateCapsule");
        };
        assert_eq!(listen, "新对话");
        let Command::UpdateCapsule { text: think, .. } = localize_command_for(
            crate::i18n::Locale::En,
            Command::UpdateCapsule {
                phase: CapsulePhase::Thinking,
                text: "正在截取当前窗口画面".into(),
            },
        ) else {
            panic!("expected UpdateCapsule");
        };
        assert_eq!(think, "Capturing active window");
    }

    #[test]
    fn hotkey_follows_up_allows_concurrent_streaming_and_blocks_duplicate_voice() {
        let mut session = Session {
            mode: Mode::Open,
            focused: true,
            pending: Pending::Question,
            ask_cancel: Some(std::sync::Arc::new(crate::cancellation::CancellationFlag::new(
                false,
            ))),
            ..Default::default()
        };
        session.view.can_follow_up = true;
        // 独立并发流式问答期间允许触发语音插话追问。
        assert!(session.hotkey_follows_up());

        // 正在语音录制或待丢弃时禁止重复触发。
        session.voice_recording = true;
        assert!(!session.hotkey_follows_up());
        session.voice_recording = false;
        session.voice_discard = true;
        assert!(!session.hotkey_follows_up());

        // 每轮新请求替换独立 acp_permission_tx Arc，旧槽置空不影响新槽。
        let old_slot = session.acp_permission_tx.clone();
        let (tx, _rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
        session.acp_permission_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));
        *old_slot.lock().unwrap() = None;
        assert!(session.acp_permission_tx.lock().unwrap().is_some());
    }

    #[test]
    fn local_edit_allows_regenerate_and_blocks_cloud_followup() {
        use crate::application::{ExecutionMode, Preferences, Service};

        assert!(can_regenerate_session(false, true));
        assert!(can_regenerate_session(true, false));
        assert!(!can_regenerate_session(false, false));

        let cloud_ask = Service {
            id: "svc-cloud".into(),
            endpoint: "https://api.example.invalid/v1/chat/completions".into(),
            model: "cloud-model".into(),
            ..Default::default()
        };
        let local_ask = Service {
            id: "svc-local".into(),
            endpoint: "http://127.0.0.1:11434/v1/chat/completions".into(),
            model: "local-qwen".into(),
            ..Default::default()
        };

        let mut p = Preferences {
            execution: ExecutionMode::Custom,
            services: vec![cloud_ask.clone(), local_ask.clone()],
            ..Default::default()
        };
        p.selection
            .routes
            .insert(Task::Ask.usage().into(), cloud_ask.id.clone());

        // 本地选区编辑 + 云端问答：禁止追问/补充，避免原文外发
        assert!(!can_follow_up_for_session(&p, true));
        // 云端选区编辑 + 云端问答：允许追问
        assert!(can_follow_up_for_session(&p, false));

        // 问答也指向本机端点时：本地选区编辑照旧允许追问
        p.selection
            .routes
            .insert(Task::Ask.usage().into(), local_ask.id.clone());
        assert!(can_follow_up_for_session(&p, true));

        // 无问答服务时一律不允许追问
        p.selection.routes.remove(Task::Ask.usage());
        assert!(!can_follow_up_for_session(&p, true));
        assert!(!can_follow_up_for_session(&p, false));
    }
}
