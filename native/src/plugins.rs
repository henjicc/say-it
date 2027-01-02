use super::*;
use crate::engine::cloud::{
    self,
    wire::{Connector, Inspection, PackageResult, Packages},
};
use nsh_core::file_dialog::{FileFilter, OpenDialog};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc;

#[path = "../../src-tauri/src/application/model_version.rs"]
mod version;

pub const TAB: usize = crate::provider::FIRST + cloud::PROVIDERS.len();
pub const ICON: &str = "M4.8 3.2h3.8a1.6 1.6 0 0 1 1.6 1.6v3.8a1.6 1.6 0 0 1-1.6 1.6H4.8a1.6 1.6 0 0 1-1.6-1.6V4.8a1.6 1.6 0 0 1 1.6-1.6zM4.8 13.8h3.8q1.6 0 1.6 1.6v3.8q0 1.6-1.6 1.6H4.8q-1.6 0-1.6-1.6v-3.8q0-1.6 1.6-1.6zM15.4 13.8h3.8q1.6 0 1.6 1.6v3.8q0 1.6-1.6 1.6h-3.8q-1.6 0-1.6-1.6v-3.8q0-1.6 1.6-1.6zM16.4 3.5q1-1 2 0l2.1 2.1q1 1 0 2l-2.1 2.1q-1 1-2 0l-2.1-2.1q-1-1 0-2z";
const DIALOG: (Page, usize) = (Page::Models, 3);

fn packages_to_host(op: Packages) -> sayit_sdk_host::host::PackageOp {
    use sayit_sdk_host::host::{PackageOp, SecretString};
    match op {
        Packages::Scan => PackageOp::Scan,
        Packages::Catalog => PackageOp::Catalog,
        Packages::Inspect(path) => PackageOp::Inspect(path),
        Packages::Install {
            file,
            digest,
            trust,
            expected_id,
        } => PackageOp::Install {
            file,
            digest,
            trust,
            expected_id,
        },
        Packages::Official { id, version } => PackageOp::Official { id, version },
        Packages::OfficialModelManifest { id, version } => {
            PackageOp::OfficialModelManifest { id, version }
        }
        Packages::Remove { id, version } => PackageOp::Remove { id, version },
        Packages::Enable {
            id,
            version,
            enabled,
        } => PackageOp::Enable {
            id,
            version,
            enabled,
        },
        Packages::RunAction {
            id,
            digest,
            provider,
            action,
            config,
            secrets,
            browser_session,
        } => PackageOp::RunAction {
            id,
            digest,
            provider,
            action,
            config,
            secrets: secrets
                .into_iter()
                .map(|(k, v)| (k, SecretString::new(v)))
                .collect(),
            browser_session: browser_session.map(SecretString::new),
        },
        Packages::ClearAllBrowserData => PackageOp::ClearAllBrowserData,
    }
}

fn extension_from_host(e: sayit_sdk_host::host::Extension) -> cloud::wire::Extension {
    cloud::wire::Extension {
        id: e.id,
        digest: e.digest,
        provider: e.provider,
        display_name: e.display_name,
        credential_provider: e.credential_provider,
        secret: e.secret,
        secret_fields: e.secret_fields,
        config_fields: e
            .config_fields
            .into_iter()
            .map(|f| cloud::wire::ExtensionField {
                key: f.key,
                label: f.label,
                field_type: f.field_type,
                secret: f.secret,
            })
            .collect(),
        actions: e.actions,
        browser_session: e.browser_session,
        browser_auto_sync: e.browser_auto_sync,
        supports_customization: e.supports_customization,
        models: e
            .models
            .into_iter()
            .map(|m| cloud::wire::ExtensionModel {
                id: m.id,
                label: m.label,
                category: m.category,
                supports_alignment_timestamps: m.supports_alignment_timestamps,
                scenes: m.scenes,
            })
            .collect(),
        llm_models: e
            .llm_models
            .into_iter()
            .map(|m| cloud::wire::ExtensionLlmModel {
                id: m.id,
                label: m.label,
                reasoning: m.reasoning,
                web_search: m.web_search,
                vision: m.vision,
                model_discovery: m.model_discovery,
            })
            .collect(),
    }
}

fn connector_from_host(c: sayit_sdk_host::host::Connector) -> Connector {
    Connector {
        extension: c.extension.map(extension_from_host),
        id: c.id,
        name: c.name,
        description: c.description,
        version: c.version,
        capabilities: c.capabilities,
        hosts: c.hosts,
        permissions: c.permissions,
        notes: c.notes,
        trust: c.trust,
        enabled: c.enabled,
        bytes: c.bytes,
    }
}

fn package_result_from_host(res: sayit_sdk_host::host::PackageResult) -> PackageResult {
    use sayit_sdk_host::host::PackageResult as HostResult;
    match res {
        HostResult::Catalog(list) => {
            PackageResult::Catalog(list.into_iter().map(connector_from_host).collect())
        }
        HostResult::Installed(list, errs) => {
            PackageResult::Installed(list.into_iter().map(connector_from_host).collect(), errs)
        }
        HostResult::Preview(i) => PackageResult::Preview(Inspection {
            plugin: connector_from_host(i.plugin),
            digest: i.digest,
            signer: i.signer,
            previous: i.previous,
            permissions: i.permissions,
            credential_provider: i.credential_provider,
        }),
        HostResult::ModelPack {
            id,
            name,
            version,
            description,
            trust,
            official_signed,
            signer,
            digest,
            has_embedded_weights,
            missing_weight_bytes,
            files,
            manifest_json,
        } => PackageResult::ModelPack {
            id,
            name,
            version,
            description,
            trust,
            official_signed,
            signer,
            digest,
            has_embedded_weights,
            missing_weight_bytes,
            files,
            manifest_json,
        },
        HostResult::ModelInstalled {
            id,
            name,
            version,
            missing_download,
            manifest_json,
        } => PackageResult::ModelInstalled {
            id,
            name,
            version,
            missing_download,
            manifest_json,
        },
        HostResult::OfficialModelManifestJson(raw) => PackageResult::OfficialModelManifestJson(raw),
        HostResult::Action(val) => PackageResult::Action(val),
    }
}

fn request(
    op: Packages,
    cancel: Option<Arc<crate::cancellation::CancellationFlag>>,
) -> Result<PackageResult, String> {
    request_host_with_progress(packages_to_host(op), cancel, |_| {})
}

fn request_host(
    op: sayit_sdk_host::host::PackageOp,
    cancel: Option<Arc<crate::cancellation::CancellationFlag>>,
) -> Result<PackageResult, String> {
    request_host_with_progress(op, cancel, |_| {})
}

fn request_host_with_progress(
    host_op: sayit_sdk_host::host::PackageOp,
    cancel: Option<Arc<crate::cancellation::CancellationFlag>>,
    mut on_progress: impl FnMut(String),
) -> Result<PackageResult, String> {
    crate::init_sdk_host();
    sayit_sdk_host::host::set_ui_locale(crate::i18n::active_tag());
    if cancel
        .as_ref()
        .is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire))
    {
        return Err("已取消目录刷新".to_owned());
    }
    let Some(cancel) = cancel else {
        let mut progress = |_percent: u8, message: String| on_progress(message);
        return sayit_sdk_host::host::packages_run_with_progress(host_op, &mut progress)
            .map(package_result_from_host);
    };
    let (prog_tx, prog_rx) = std::sync::mpsc::channel::<String>();
    let (done_tx, done_rx) =
        std::sync::mpsc::sync_channel::<Result<sayit_sdk_host::host::PackageResult, String>>(1);
    std::thread::Builder::new()
        .name("nsh-plugin-pkg".into())
        .spawn(move || {
            let mut progress = |_percent: u8, message: String| {
                let _ = prog_tx.send(message);
            };
            let res = sayit_sdk_host::host::packages_run_with_progress(host_op, &mut progress);
            let _ = done_tx.send(res);
        })
        .map_err(|e| format!("启动插件管理线程失败：{e}"))?;
    loop {
        while let Ok(msg) = prog_rx.try_recv() {
            on_progress(msg);
        }
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err("已取消目录刷新".to_owned());
        }
        match done_rx.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(res) => {
                while let Ok(msg) = prog_rx.try_recv() {
                    on_progress(msg);
                }
                return res.map(package_result_from_host);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("插件管理线程异常退出".into());
            }
        }
    }
}

pub(crate) fn clear_all_browser_data_blocking() {
    let _ = request(Packages::ClearAllBrowserData, None);
}

#[derive(Clone)]
enum Pending {
    Model(crate::packs::VerifiedOfficialPack),
    LocalModelPack {
        file: PathBuf,
        id: String,
        name: String,
        version: String,
        description: String,
        trust: String,
        signer: Option<String>,
        digest: String,
        has_embedded_weights: bool,
        missing_weight_bytes: u64,
        files: std::collections::BTreeMap<String, (u64, String)>,
        manifest_json: Option<String>,
    },
    Install(PathBuf, Inspection),
    Remove(Connector),
    Action {
        ext: cloud::wire::Extension,
        action: String,
    },
}

fn action_label(code: &str) -> Option<&'static str> {
    match code {
        "openLogin" => Some("打开登录窗口"),
        "syncSession" => Some("获取并保护登录会话"),
        "clearSession" => Some("清除登录会话"),
        "diagnose" => Some("运行诊断"),
        _ => None,
    }
}

fn ensure_online_plugin_action_allowed(s: Studio, action: &str) -> Result<(), String> {
    if action != "clearSession"
        && s.prefs
            .with_untracked(|p| p.execution == crate::application::ExecutionMode::Local)
    {
        return Err("当前为纯本地模式，已禁止插件联网操作。如需使用请先切换至自定义或纯云端模式。".into());
    }
    Ok(())
}

fn is_silent_refresh_exempt_action(action: &str) -> bool {
    matches!(action, "clearSession" | "clear-session" | "diagnose")
}

fn build_action_op_from_prefs(
    p: &crate::application::Preferences,
    preview: bool,
    ext: &cloud::wire::Extension,
    action: String,
    cancel: &crate::cancellation::CancellationFlag,
) -> Result<sayit_sdk_host::host::PackageOp, String> {
    use sayit_sdk_host::host::{PackageOp, SecretString};
    if p.execution == crate::application::ExecutionMode::Local
        && !matches!(action.as_str(), "clearSession" | "clear-session")
    {
        return Err("当前为纯本地模式，已禁止插件联网操作。如需使用请先切换至自定义或纯云端模式。".into());
    }
    let mut config = serde_json::Map::new();
    if let Some(base) = ext.credential_provider.as_deref()
        && let Some(base_cfg) = p.provider_config.get(base)
    {
        for (k, v) in base_cfg {
            config.insert(k.clone(), v.clone());
        }
    }
    let config_key = format!("plugin:{}", ext.id);
    if let Some(plugin_cfg) = p.provider_config.get(&config_key) {
        for (k, v) in plugin_cfg {
            config.insert(k.clone(), v.clone());
        }
    }
    let mut secrets = std::collections::BTreeMap::new();
    let mut browser_session = None;
    if !preview {
        for field in ext.secret_field_keys() {
            let acc = ext.account_for(&field);
            if let Some(val) = crate::services::credential(crate::services::directory(), &acc)?
                && !val.trim().is_empty()
            {
                secrets.insert(field, SecretString::new(val));
            }
        }
        if ext.browser_session {
            if ext.browser_auto_sync && !is_silent_refresh_exempt_action(&action) {
                let fresh = cloud::refresh_browser_session_silent(
                    &ext.id,
                    &ext.digest,
                    &ext.provider,
                    crate::services::directory(),
                    &ext.session_account(),
                    cancel,
                )?;
                if !fresh.trim().is_empty() {
                    browser_session = Some(SecretString(fresh));
                }
            } else {
                browser_session = crate::services::credential(
                    crate::services::directory(),
                    &ext.session_account(),
                )?
                .filter(|v| !v.trim().is_empty())
                .map(SecretString::new);
            }
        }
    }
    Ok(PackageOp::RunAction {
        id: ext.id.clone(),
        digest: ext.digest.clone(),
        provider: ext.provider.clone(),
        action,
        config,
        secrets,
        browser_session,
    })
}

fn build_action_op(
    s: Studio,
    ext: &cloud::wire::Extension,
    action: String,
) -> Result<sayit_sdk_host::host::PackageOp, String> {
    let prefs = s.prefs.get_untracked();
    let never = crate::cancellation::CancellationFlag::new(false);
    build_action_op_from_prefs(&prefs, s.preview, ext, action, &never)
}

pub(crate) fn fetch_official_model_manifest(
    id: &str,
    version: &str,
    cancel: Option<Arc<crate::cancellation::CancellationFlag>>,
) -> Result<String, String> {
    match request(
        Packages::OfficialModelManifest {
            id: id.to_owned(),
            version: version.to_owned(),
        },
        cancel,
    )? {
        PackageResult::OfficialModelManifestJson(raw) => Ok(raw),
        _ => Err("无法获取已签名的官方模型清单".into()),
    }
}

#[derive(Clone, Copy)]
pub struct Manager {
    installed: Signal<Vec<Connector>>,
    catalog: Signal<Vec<Connector>>,
    pub(crate) errors: Signal<Vec<String>>,
    pub(crate) catalog_error: Signal<String>,
    refreshing: Signal<bool>,
    cancel: Stored<Arc<crate::cancellation::CancellationFlag>>,
    pending: Stored<Option<Pending>>,
    pending_inspect: Stored<std::collections::VecDeque<PathBuf>>,
    inspecting_path: Stored<Option<PathBuf>>,
    preview_path: Stored<Option<PathBuf>>,
    pending_routes_backfilled: Stored<bool>,
    pending_official: Stored<std::collections::VecDeque<(String, String)>>,
    login_session: Stored<Arc<std::sync::Mutex<Option<Arc<cloud::BrowserLoginHandle>>>>>,
    login_gen: Stored<u64>,
    login_open_for: Signal<Option<String>>,
    pub busy: Signal<bool>,
    modal_installing: Signal<bool>,
    last_install_error: Signal<Option<String>>,
    manual_scan: Stored<bool>,
    status: Signal<&'static str>,
    progress_text: Signal<String>,
    pub(crate) active: Signal<String>,
    tx: Stored<mpsc::UnboundedSender<sayit_sdk_host::host::PackageOp>>,
    rx: Stored<Option<mpsc::UnboundedReceiver<sayit_sdk_host::host::PackageOp>>>,
    owner: nsh_core::element::Owner,
}

impl Manager {
    fn spawn_root<T: 'static>(self, future: impl std::future::Future<Output = T> + 'static) {
        let _ = self.owner.run(|| spawn(future));
    }

    pub fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let login = Arc::new(std::sync::Mutex::new(None));
        let session = login.clone();
        cleanup(move || {
            if let Some(handle) = Self::take_matching_login(&session, None) {
                Self::close_in_background(handle);
            }
        });
        Self {
            installed: signal(vec![]),
            catalog: signal(vec![]),
            errors: signal(vec![]),
            catalog_error: signal(String::new()),
            refreshing: signal(false),
            cancel: stored(Arc::default()),
            pending: stored(None),
            pending_inspect: stored(std::collections::VecDeque::new()),
            inspecting_path: stored(None),
            preview_path: stored(None),
            pending_routes_backfilled: stored(false),
            pending_official: stored(std::collections::VecDeque::new()),
            login_session: stored(login),
            login_gen: stored(0),
            login_open_for: signal(None),
            busy: signal(false),
            modal_installing: signal(false),
            last_install_error: signal(None),
            manual_scan: stored(false),
            status: signal(""),
            progress_text: signal(String::new()),
            active: signal(String::new()),
            tx: stored(tx),
            rx: stored(Some(rx)),
            owner: nsh_core::element::Owner::current(),
        }
    }

    fn take_matching_login(
        slot: &Arc<std::sync::Mutex<Option<Arc<cloud::BrowserLoginHandle>>>>,
        only_for: Option<&str>,
    ) -> Option<Arc<cloud::BrowserLoginHandle>> {
        let mut guard = slot.lock().ok()?;
        let matches = match (guard.as_ref(), only_for) {
            (Some(handle), Some(id)) => handle.plugin_id == id,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if matches { guard.take() } else { None }
    }

    fn close_in_background(handle: Arc<cloud::BrowserLoginHandle>) {
        handle.request_close();
        if let Err(e) = std::thread::Builder::new()
            .name("plugin-login-close-bg".into())
            .spawn(move || handle.close_and_wait())
        {
            crate::dlog!("无法启动登录窗口清理线程：{e}");
        }
    }

    pub fn close_login_window_nonblocking(self, only_for: Option<&str>) {
        let slot = self.login_session.get();
        if let Some(handle) = Self::take_matching_login(&slot, only_for) {
            self.login_gen.with(|g| *g = g.wrapping_add(1));
            self.login_open_for.try_set(None);
            Self::close_in_background(handle);
        } else if only_for.is_none() {
            self.login_open_for.try_set(None);
        }
    }

    pub async fn close_login_and_wait(self, only_for: Option<&str>) {
        self.close_login_and_wait_opts(only_for, false).await;
    }

    pub async fn close_login_and_wait_opts(self, only_for: Option<&str>, clear_data: bool) {
        let slot = self.login_session.get();
        if let Some(handle) = Self::take_matching_login(&slot, only_for) {
            self.login_gen.with(|g| *g = g.wrapping_add(1));
            self.login_open_for.try_set(None);
            let _ = nsh_core::element::blocking(move || {
                if clear_data {
                    handle.clear_browsing_data();
                }
                handle.close_and_wait();
            })
            .await;
        } else if only_for.is_none() {
            self.login_open_for.try_set(None);
        }
    }

    fn open_login(self, s: Studio, ext: cloud::wire::Extension) {
        if let Err(err) = ensure_online_plugin_action_allowed(s, "openLogin") {
            s.message.set(err);
            return;
        }
        if s.preview {
            s.message.set("预览模式不打开真实插件登录窗口".into());
            return;
        }
        if self.busy.get_untracked() || s.busy.get_untracked().is_some() {
            return;
        }
        let slot = self.login_session.get();
        let existing = slot.lock().ok().and_then(|g| g.clone());
        if let Some(handle) = existing
            && handle.plugin_id == ext.id
            && handle.digest == ext.digest
            && handle.is_alive()
        {
            self.spawn_root(async move {
                let res = nsh_core::element::blocking(move || handle.focus())
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
                match res {
                    Ok(()) => {
                        s.message.try_set(
                            "已唤起插件登录窗口，完成登录后点击「获取并保护登录会话」".into(),
                        );
                    }
                    Err(err) => {
                        s.message.try_set(err);
                    }
                }
            });
            return;
        }

        let epoch = self.login_gen.with(|g| {
            *g = g.wrapping_add(1);
            *g
        });
        self.busy.set(true);
        self.active.set(ext.id.clone());
        self.status.set("正在打开插件登录窗口…");
        let plugin_id = ext.id.clone();
        let digest = ext.digest.clone();
        let provider = ext.provider.clone();
        let (closed_tx, mut closed_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        self.spawn_root(async move {
            if closed_rx.recv().await.is_some() && self.login_gen.get() == epoch {
                let _ = Self::take_matching_login(&self.login_session.get(), Some(&plugin_id));
                self.login_open_for.try_set(None);
            }
        });
        let pid_state = ext.id.clone();
        self.spawn_root(async move {
            let pid_run = pid_state.clone();
            let slot_run = slot.clone();
            let res = nsh_core::element::blocking(move || {
                // 先在锁外关闭旧登录窗口，再在锁外启动新窗口，绝不持锁等待 30s IPC。
                let old = slot_run.lock().ok().and_then(|mut g| g.take());
                if let Some(old_handle) = old {
                    old_handle.close_and_wait();
                }
                let handle = Arc::new(cloud::BrowserLoginHandle::open(
                    pid_run,
                    digest,
                    provider,
                    move || {
                        let _ = closed_tx.send(());
                    },
                )?);
                Ok::<Arc<cloud::BrowserLoginHandle>, String>(handle)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            self.busy.try_set(false);
            self.active.try_set(String::new());
            self.status.try_set("");
            match res {
                Ok(handle) => {
                    if s.exiting.get() || self.login_gen.get() != epoch {
                        Self::close_in_background(handle);
                    } else {
                        if let Ok(mut guard) = slot.lock() {
                            *guard = Some(handle);
                        }
                        self.login_open_for.try_set(Some(pid_state));
                        s.message.try_set(
                            "已打开插件登录窗口，完成登录后点击「获取并保护登录会话」".into(),
                        );
                    }
                }
                Err(err) => {
                    self.login_open_for.try_set(None);
                    s.message.try_set(err);
                }
            }
            s.finish_exit();
        });
    }

    fn sync_session(self, s: Studio, ext: cloud::wire::Extension) {
        if let Err(err) = ensure_online_plugin_action_allowed(s, "syncSession") {
            s.message.set(err);
            return;
        }
        if s.preview {
            s.message.set("预览模式不读取真实浏览器 Cookie".into());
            return;
        }
        if self.busy.get_untracked() || s.busy.get_untracked().is_some() {
            return;
        }
        let slot = self.login_session.get();
        let handle = slot.lock().ok().and_then(|g| g.clone());
        let Some(handle) = handle else {
            s.message
                .set("请先点击「打开登录窗口」并完成登录".into());
            return;
        };
        if handle.plugin_id != ext.id || handle.digest != ext.digest || !handle.is_alive() {
            self.close_login_window_nonblocking(None);
            s.message
                .set("登录窗口已过期或关闭，请重新点击「打开登录窗口」".into());
            return;
        }
        self.busy.set(true);
        self.active.set(ext.id.clone());
        self.status.set("正在获取并保护登录会话…");
        self.spawn_root(async move {
            let handle_run = handle.clone();
            let res = nsh_core::element::blocking(move || handle_run.sync())
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            self.busy.try_set(false);
            self.active.try_set(String::new());
            self.status.try_set("");
            match res {
                Ok((cookie_count, session_json)) => {
                    let mut next = s.prefs.get_untracked();
                    next.asr_keys.insert(ext.session_credential_id());
                    next.sync_provider_services();
                    match crate::services::save_credential(
                        s,
                        next,
                        &ext.session_account(),
                        session_json.as_str(),
                    ) {
                        Ok(()) => {
                            // 仅在加密凭据落盘成功后才关闭登录窗口，保存失败时保留窗口避免重复登录。
                            self.close_login_window_nonblocking(Some(&ext.id));
                            s.message.try_set(format!(
                                "已保护 {cookie_count} 个 Cookie，登录会话已保存。"
                            ));
                        }
                        Err(err) => {
                            s.message.try_set(err);
                        }
                    }
                }
                Err(err) => {
                    if !handle.is_alive() {
                        self.close_login_window_nonblocking(Some(&ext.id));
                    }
                    s.message.try_set(err);
                }
            }
            s.finish_exit();
        });
    }

    fn clear_session(self, s: Studio, ext: cloud::wire::Extension) {
        if self.busy.get_untracked() || s.busy.get_untracked().is_some() {
            return;
        }
        self.busy.set(true);
        self.active.set(ext.id.clone());
        self.status.set("正在清除登录会话…");
        self.spawn_root(async move {
            // 必须先清理浏览数据并等待登录 WebView 进程完全退出，再清理 plugin-webviews 目录。
            self.close_login_and_wait_opts(Some(&ext.id), true).await;
            let op = build_action_op(s, &ext, "clearSession".into());
            let action_res = match op {
                Ok(pkg) => nsh_core::element::blocking(move || request_host(pkg, None))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r),
                Err(err) => Err(err),
            };
            let mut next = s.prefs.get_untracked();
            next.asr_keys.remove(&ext.session_credential_id());
            next.sync_provider_services();
            let cred_res =
                crate::services::save_credential(s, next, &ext.session_account(), "");
            self.busy.try_set(false);
            self.active.try_set(String::new());
            self.status.try_set("");
            match (action_res, cred_res) {
                (Ok(PackageResult::Action(val)), Ok(())) => {
                    let msg = val
                        .get("message")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .unwrap_or("已清除插件登录会话");
                    s.message.try_set(msg.to_owned());
                }
                (Err(e), _) | (_, Err(e)) => {
                    s.message.try_set(e);
                }
                _ => {
                    s.message.try_set("已清除插件登录会话".into());
                }
            }
            s.finish_exit();
        });
    }

    fn dispatch_action(self, s: Studio, ext: cloud::wire::Extension, action: String) {
        if s.preview {
            return;
        }
        if let Err(err) = ensure_online_plugin_action_allowed(s, &action) {
            s.message.set(err);
            return;
        }
        if ext.browser_session
            && ext.browser_auto_sync
            && !is_silent_refresh_exempt_action(&action)
        {
            if self.busy.get_untracked() {
                return;
            }
            let prefs = s.prefs.get_untracked();
            let cancel = self.cancel.get();
            self.busy.set(true);
            self.progress_text.set("正在自动续期插件登录会话…".into());
            self.spawn_root(async move {
                let res = nsh_core::element::blocking(move || {
                    build_action_op_from_prefs(&prefs, false, &ext, action, &cancel)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
                let _ = self.busy.try_set(false);
                let _ = self.progress_text.try_set(String::new());
                match res {
                    Ok(op) => self.dispatch_host(op),
                    Err(err) => {
                        let _ = s.message.try_set(err);
                    }
                }
            });
            return;
        }
        match build_action_op(s, &ext, action) {
            Ok(op) => self.dispatch_host(op),
            Err(err) => s.message.set(err),
        }
    }

    fn prune_removed_plugin_state(self, s: Studio, plugin_id: &str) {
        // 对齐主分支与卸载确认弹窗承诺：保留非敏感配置（provider_config/asr_visibility/llm_thinking）与 API 密钥，
        // 仅清理浏览器登录会话凭据（含停用或未受信任插件）及实例权限批准，避免重装丢失配置或残留失效会话状态。
        let mut session_entries: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        let prefix = format!("plugin-session:{plugin_id}:");
        s.prefs.with_untracked(|p| {
            for ext in p
                .extensions
                .iter()
                .filter(|ext| ext.id == plugin_id && ext.browser_session)
            {
                session_entries.insert(ext.session_credential_id(), ext.session_account());
            }
            for key in &p.asr_keys {
                if key.starts_with(&prefix) {
                    session_entries.insert(
                        key.clone(),
                        format!("credential:v1:{key}:browserSession"),
                    );
                }
            }
        });
        self.installed.with_untracked(|list| {
            for conn in list.iter().filter(|c| c.id == plugin_id) {
                if let Some(ext) = conn.extension.as_ref().filter(|e| e.browser_session) {
                    session_entries.insert(ext.session_credential_id(), ext.session_account());
                }
            }
        });
        if !s.preview {
            let dir = crate::services::directory();
            for account in session_entries.values() {
                let _ = crate::services::delete_credential_only(dir.clone(), account);
            }
            // 同步清理正式版无 digest 的历史插件登录会话键，防止卸载后仍残留旧会话。
            let legacy_session = format!("credential:v1:plugin-session:{plugin_id}:browserSession");
            let _ = crate::services::delete_credential_only(dir, &legacy_session);
        }
        s.update_models(|p| {
            for cred_id in session_entries.keys() {
                p.asr_keys.remove(cred_id);
            }
            p.revoke_plugin_instance_approvals(plugin_id, None);
            p.sync_provider_services();
        });
    }

    pub(crate) fn available_updates(
        self,
        p: &crate::application::Preferences,
    ) -> Vec<(Connector, Connector)> {
        let installed = self.installed.get();
        let catalog = self.catalog.get();
        installed
            .into_iter()
            .filter_map(|inst| {
                let next = catalog.iter().find(|e| {
                    e.id == inst.id
                        && version::is_newer_model_version(&e.version, &inst.version)
                        && p.ignored_plugin_updates.get(&e.id).map(String::as_str)
                            != Some(e.version.as_str())
                })?;
                Some((inst, next.clone()))
            })
            .collect()
    }

    pub(crate) fn update_count(self, p: &crate::application::Preferences) -> usize {
        self.available_updates(p).len()
    }

    pub(crate) fn installed_name(self, id: &str) -> Option<String> {
        self.installed.with(|list| {
            list.iter()
                .find(|c| c.id == id)
                .map(|c| c.name.clone())
                .filter(|n| !n.trim().is_empty())
        })
    }

    pub(crate) fn update_count_untracked(self, p: &crate::application::Preferences) -> usize {
        let installed = self.installed.get_untracked();
        let catalog = self.catalog.get_untracked();
        installed
            .iter()
            .filter(|inst| {
                catalog.iter().any(|e| {
                    e.id == inst.id
                        && version::is_newer_model_version(&e.version, &inst.version)
                        && p.ignored_plugin_updates.get(&e.id).map(String::as_str)
                            != Some(e.version.as_str())
                })
            })
            .count()
    }

    pub(crate) fn rescan(self) {
        self.installed.try_set(Vec::new());
        self.dispatch(Packages::Scan);
    }

    pub fn clear_pending(self) {
        self.pending.replace(None);
        self.preview_path.replace(None);
    }

    pub(crate) fn enqueue_inspect(self, s: Studio, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let active_inspect = self.inspecting_path.with(|p| p.clone());
        let active_preview = if s.modal.get_untracked() == Some(DIALOG) {
            self.preview_path.with(|p| p.clone())
        } else {
            None
        };
        self.pending_inspect.with(|q| {
            collect_unique_inspect_paths(
                paths,
                active_inspect.as_deref(),
                active_preview.as_deref(),
                q,
            );
        });
        self.pump_inspect(s);
    }

    pub(crate) fn install_all_official(self, items: Vec<(String, String)>) {
        if items.is_empty() {
            return;
        }
        self.pending_official.with(|q| {
            for item in items {
                if !q.contains(&item) {
                    q.push_back(item);
                }
            }
        });
        self.pump_official();
    }

    fn pump_official(self) {
        if self.busy.get_untracked() {
            return;
        }
        let next = self.pending_official.with(|q| q.pop_front());
        if let Some((id, version)) = next {
            self.dispatch(Packages::Official { id, version });
        }
    }

    fn pump_inspect(self, s: Studio) {
        if self.busy.get_untracked()
            || s.busy.get_untracked().is_some()
            || s.modal.get_untracked().is_some()
        {
            return;
        }
        let next = self.pending_inspect.with(|q| q.pop_front());
        if let Some(path) = next {
            if s.page.get_untracked() != Page::Models {
                if s.try_go(Page::Models) {
                    s.tab.set(TAB);
                }
            } else if s.tab.get_untracked() != TAB {
                s.tab.set(TAB);
            }
            self.dispatch(Packages::Inspect(path));
        }
    }

    pub fn watch(self, s: Studio) {
        if s.preview {
            return;
        }
        if crate::settings_ext::effective_data_dir()
            .or_else(nsh_core::element::data_dir)
            .is_some_and(|root| {
                root.join("connectors/plugins").is_dir() || root.join("plugins").is_dir()
            })
        {
            self.dispatch(Packages::Scan);
        }
        let section = computed(move || match (s.page.get(), s.tab.get()) {
            (Page::Models, TAB) => Some(Page::Models),
            (Page::Assistant, 3) => Some(Page::Assistant),
            _ => None,
        });
        effect(move || {
            if let Some(page) = section.get() {
                if page == Page::Models {
                    self.refresh_catalog(s);
                }
                self.dispatch(Packages::Scan);
            }
        });
        effect(move || {
            let modal_closed = s.modal.get().is_none();
            if modal_closed {
                self.preview_path.replace(None);
            }
            let app_idle = s.busy.get().is_none();
            let idle = !self.busy.get();
            if modal_closed && app_idle && idle {
                self.pump_inspect(s);
            }
        });
        let mut rx = self.rx.replace(None).expect("插件管理队列");
        spawn(async move {
            while let Some(op) = rx.recv().await {
                self.handle(s, op).await;
                self.inspecting_path.replace(None);
                self.busy.set(false);
                self.active.set(String::new());
                self.status.set("");
                self.progress_text.set(String::new());
                self.pump_official();
                self.pump_inspect(s);
                s.finish_exit();
            }
        });
    }

    pub fn cancel_refresh(self) {
        self.cancel
            .get()
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub(crate) fn refresh_catalog(self, s: Studio) {
        if self.refreshing.get_untracked() {
            return;
        }
        self.refreshing.set(true);
        self.catalog_error.set(String::new());
        let cancel = self.cancel.get();
        self.spawn_root(async move {
            let response =
                nsh_core::element::blocking(move || request(Packages::Catalog, Some(cancel)))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
            self.apply_catalog(response);
            self.refreshing.set(false);
            s.finish_exit();
        });
    }
    fn apply_catalog(self, response: Result<PackageResult, String>) {
        match response {
            Ok(PackageResult::Catalog(entries)) => self.catalog.set(entries),
            Ok(_) => self.catalog_error.set("目录响应格式不正确".into()),
            Err(e) => self.catalog_error.set(e),
        }
    }
    pub fn refreshing(self) -> bool {
        self.refreshing.get_untracked()
    }

    async fn handle(self, s: Studio, op: sayit_sdk_host::host::PackageOp) {
        use sayit_sdk_host::host::PackageOp;
        let mut id = String::new();
        let mut removed_id: Option<String> = None;
        let is_scan_op = matches!(op, PackageOp::Scan);
        let is_install_op = matches!(op, PackageOp::Install { .. } | PackageOp::Official { .. });
        self.last_install_error.set(None);
        let prev_ids: std::collections::HashSet<String> = if is_install_op {
            self.installed
                .with_untracked(|items| items.iter().map(|p| p.id.clone()).collect())
        } else {
            std::collections::HashSet::new()
        };
        let label = match &op {
            PackageOp::Scan => "正在扫描…",
            PackageOp::Inspect(_) => "正在校验插件包…",
            PackageOp::Install { expected_id, .. } => {
                self.close_login_and_wait(None).await;
                if let Some(eid) = expected_id {
                    id = eid.clone();
                }
                "正在安装…"
            }
            PackageOp::Official { id: key, .. } => {
                self.close_login_and_wait(Some(key)).await;
                id = key.clone();
                "正在下载并校验官方插件包…"
            }
            PackageOp::Catalog | PackageOp::OfficialModelManifest { .. } => {
                unreachable!("官方目录与模型清单独立刷新")
            }
            PackageOp::Enable {
                id: key, enabled, ..
            } => {
                if !enabled {
                    self.close_login_and_wait(Some(key)).await;
                }
                id = key.clone();
                "正在更新插件状态…"
            }
            PackageOp::Remove { id: key, .. } => {
                self.close_login_and_wait_opts(Some(key), true).await;
                removed_id = Some(key.clone());
                id = key.clone();
                "正在卸载…"
            }
            PackageOp::RunAction { id: key, .. } => {
                id = key.clone();
                "正在执行插件操作…"
            }
            PackageOp::ClearAllBrowserData => {
                self.close_login_and_wait(None).await;
                "正在清理浏览器数据…"
            }
        };
        self.active.set(id);
        self.status.set(label);
        self.progress_text.set(String::new());
        let file = if let PackageOp::Inspect(file) = &op {
            Some(file.clone())
        } else {
            None
        };
        let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let work = nsh_core::element::blocking(move || {
            request_host_with_progress(op, None, |msg| {
                let _ = prog_tx.send(msg);
            })
        });
        tokio::pin!(work);
        let result = loop {
            tokio::select! {
                Some(msg) = prog_rx.recv() => {
                    let _ = self.progress_text.try_set(msg);
                }
                done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
            }
        };
        match result {
            Ok(PackageResult::Catalog(_) | PackageResult::OfficialModelManifestJson(_)) => {
                self.errors.set(vec!["插件管理响应格式不正确".into()])
            }
            Ok(PackageResult::Installed(list, errors)) => {
                if let Some(pid) = removed_id.as_deref() {
                    self.prune_removed_plugin_state(s, pid);
                }
                let extensions: Vec<_> = list
                    .iter()
                    .filter(|p| p.enabled && p.trust != "signed-untrusted")
                    .filter_map(|p| p.extension.clone())
                    .collect();
                let discovered_keys = if !s.preview
                    && let Some(dir) = crate::services::directory()
                {
                    let mut probe_prefs = s.prefs.get_untracked();
                    probe_prefs.extensions = extensions.clone();
                    nsh_core::element::blocking(move || {
                        crate::services::scan_saved_keys_in_vault(&dir, &probe_prefs)
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default()
                } else {
                    std::collections::BTreeSet::new()
                };
                let (extensions_changed, has_new_keys, has_stale_plugin_services) =
                    s.prefs.with_untracked(|p| {
                        (
                            p.extensions != extensions,
                            discovered_keys.iter().any(|k| !p.asr_keys.contains(k)),
                            extensions.is_empty()
                                && p.services
                                    .iter()
                                    .any(|svc| svc.endpoint.starts_with("plugin:")),
                        )
                    });
                if extensions_changed || has_new_keys || has_stale_plugin_services {
                    fn apply_installed_extensions(
                        p: &mut crate::application::Preferences,
                        extensions: Vec<cloud::wire::Extension>,
                        extensions_changed: bool,
                        discovered_keys: &std::collections::BTreeSet<String>,
                        initial: bool,
                    ) {
                        if extensions_changed {
                            let vanished: Vec<(String, String)> = p
                                .extensions
                                .iter()
                                .filter(|old| {
                                    !extensions
                                        .iter()
                                        .any(|cur| cur.id == old.id && cur.digest == old.digest)
                                })
                                .map(|old| (old.id.clone(), old.digest.clone()))
                                .collect();
                            for (old_id, old_digest) in vanished {
                                p.revoke_plugin_instance_approvals(&old_id, Some(&old_digest));
                            }
                            p.extensions = extensions;
                        }
                        if initial {
                            let applied = crate::services::apply_discovered_saved_keys_initial(
                                p,
                                discovered_keys,
                            );
                            if !applied || p.extensions.is_empty() {
                                p.sync_provider_services_initial();
                            }
                        } else if !crate::services::apply_discovered_saved_keys(p, discovered_keys)
                        {
                            p.sync_provider_services();
                        }
                    }

                    let backfill_pending_routes =
                        is_scan_op && !self.pending_routes_backfilled.replace(true);
                    if is_scan_op {
                        s.prefs.update(|p| {
                            apply_installed_extensions(
                                p,
                                extensions,
                                extensions_changed,
                                &discovered_keys,
                                true,
                            );
                            if backfill_pending_routes {
                                let _ = crate::formal_migration::apply_pending_plugin_routes(p);
                            }
                        });
                    } else {
                        s.update_models(|p| {
                            apply_installed_extensions(
                                p,
                                extensions,
                                extensions_changed,
                                &discovered_keys,
                                false,
                            );
                        });
                    }
                } else if is_scan_op && !self.pending_routes_backfilled.replace(true) {
                    let mut candidate = s.prefs.get_untracked();
                    if crate::formal_migration::apply_pending_plugin_routes(&mut candidate) {
                        s.prefs.set(candidate);
                    }
                }
                let newly_installed_interpret = is_install_op
                    && list.iter().any(|p| {
                        !prev_ids.contains(&p.id)
                            && p.enabled
                            && p.capabilities.iter().any(|c| c == "speech-translation")
                    });
                let installed_target = is_install_op
                    .then(|| {
                        let target_id = self.active.get_untracked();
                        if !target_id.is_empty() {
                            list.iter()
                                .find(|p| p.id == target_id)
                                .map(|p| (p.clone(), prev_ids.contains(&p.id)))
                        } else {
                            list.iter()
                                .find(|p| !prev_ids.contains(&p.id))
                                .map(|p| (p.clone(), false))
                        }
                    })
                    .flatten();
                let installed_count = list.len();
                let scan_err_count = errors.len();
                self.installed.set(list);
                self.errors.set(errors);
                if is_scan_op && self.manual_scan.replace(false) {
                    if scan_err_count > 0 {
                        s.message.set(format!(
                            "已重新扫描插件（发现 {installed_count} 个，{scan_err_count} 项存在问题）"
                        ));
                    } else {
                        s.message
                            .set(format!("已重新扫描插件（共 {installed_count} 个已安装）"));
                    }
                }
                if newly_installed_interpret && s.try_go(Page::Assistant) {
                    s.tab.set(3);
                    s.message
                        .set("已安装同声传译插件，可在同声传译页直接启用".into());
                } else if let Some((plugin, was_update)) = installed_target {
                    let pname = plugin.name;
                    if was_update {
                        s.message.set(format!("已更新 {pname}"));
                    } else if let Some(ext) = plugin.extension.as_ref().filter(|_| plugin.enabled) {
                        let missing_cred_route = s.prefs.with_untracked(|prefs| {
                            if let Some(base_id) = ext.credential_provider.as_deref() {
                                if ext.all_keys_saved(&prefs.asr_keys) {
                                    None
                                } else {
                                    cloud::PROVIDERS
                                        .iter()
                                        .position(|(k, _)| *k == base_id)
                                        .map(|i| (crate::provider::FIRST + i, None))
                                        .or(Some((TAB, Some(format!("plugin:{}", plugin.id)))))
                                }
                            } else {
                                if !ext.all_keys_saved(&prefs.asr_keys) {
                                    Some((TAB, Some(format!("plugin:{}", plugin.id))))
                                } else {
                                    None
                                }
                            }
                        });
                        if let Some((target_tab, custom_key)) = missing_cred_route {
                            let msg = format!("已安装 {pname}，配置密钥后即可使用");
                            s.toast_action.replace(Some((
                                msg.clone(),
                                "去配置".into(),
                                Arc::new(move || {
                                    if s.try_go(Page::Models) {
                                        s.active_custom_provider.set(custom_key.clone());
                                        s.tab.set(target_tab);
                                    }
                                }),
                            )));
                            s.message.set(msg);
                        } else {
                            s.message.set(format!("已安装 {pname}"));
                        }
                    } else {
                        s.message.set(format!("已安装 {pname}"));
                    }
                }
            }
            Ok(PackageResult::ModelPack {
                id,
                name,
                version,
                description,
                trust,
                official_signed,
                signer,
                digest,
                has_embedded_weights,
                missing_weight_bytes,
                files,
                manifest_json,
            }) => {
                if let Some(file) = file {
                    if s.modal.get_untracked().is_some() {
                        self.pending_inspect.with(|q| {
                            if !q.iter().any(|existing| same_inspect_path(existing, &file)) {
                                q.push_front(file);
                            }
                        });
                    } else if !has_embedded_weights && official_signed {
                        match crate::packs::Pack::from_official_manifest(
                            &id,
                            &version,
                            &files,
                            manifest_json.as_deref(),
                        ) {
                            Ok(crate::packs::VerifiedOfficialPack::Known {
                                pack,
                                manifest,
                                raw_json,
                            }) => {
                                let same_version = s
                                    .prefs
                                    .with_untracked(|p| pack.manifest_for(p).version == manifest.version);
                                if same_version
                                    && pack.status(s.installed.get_untracked())
                                        == engine::Model::Current
                                {
                                    s.message.set(format!("{} 已安装", manifest.name))
                                } else {
                                    self.preview_path.replace(Some(file));
                                    self.open(
                                        s,
                                        Pending::Model(crate::packs::VerifiedOfficialPack::Known {
                                            pack,
                                            manifest,
                                            raw_json,
                                        }),
                                    )
                                }
                            }
                            Ok(extra @ crate::packs::VerifiedOfficialPack::Extra { .. }) => {
                                self.preview_path.replace(Some(file));
                                self.open(s, Pending::Model(extra))
                            }
                            Err(e) => {
                                s.message.set(e.clone());
                                self.errors.set(vec![e]);
                            }
                        }
                    } else {
                        self.preview_path.replace(Some(file.clone()));
                        self.open(
                            s,
                            Pending::LocalModelPack {
                                file,
                                id,
                                name,
                                version,
                                description,
                                trust,
                                signer,
                                digest,
                                has_embedded_weights,
                                missing_weight_bytes,
                                files,
                                manifest_json,
                            },
                        );
                    }
                }
            }
            Ok(PackageResult::ModelInstalled {
                id,
                name,
                version,
                missing_download,
                manifest_json,
            }) => {
                let prefs = s.prefs.get_untracked();
                if let Some(root) = crate::settings_ext::cached_effective_data_dir() {
                    crate::packs::clear_pack_corrupt_marks(&root, &prefs, &id, &version);
                }
                s.data_root_rev.update(|v| *v = v.wrapping_add(1));
                s.downloads.refresh_extra_installed();
                s.installed.set(engine::Models::detect(&prefs));
                crate::engine::residency::wake();
                let display = if name.trim().is_empty() { id.as_str() } else { name.as_str() };
                if missing_download
                    && let Some(raw) = manifest_json.as_deref()
                    && let Ok(parsed) = serde_json::from_str::<crate::packs::Manifest>(raw)
                {
                    if let Some(pack) = crate::packs::Pack::ALL
                        .into_iter()
                        .find(|p| p.manifest().id == id)
                    {
                        s.downloads
                            .install_verified_known(pack, parsed, Some(raw.to_owned()));
                    } else {
                        s.downloads
                            .install_verified_extra(parsed, raw.to_owned());
                    }
                    if s.try_go(Page::Models) {
                        s.tab.set(1);
                    }
                    s.message
                        .set(format!("已安装 {display}，正在下载缺失的权重文件…"));
                } else {
                    if s.try_go(Page::Models) {
                        s.tab.set(1);
                    }
                    s.message.set(format!(
                        "已安装离线模型包 {display} {}",
                        version_label(&version)
                    ));
                }
            }
            Ok(PackageResult::Preview(info)) => {
                if let Some(file) = file {
                    if s.modal.get_untracked().is_some() {
                        self.pending_inspect.with(|q| {
                            if !q.iter().any(|existing| same_inspect_path(existing, &file)) {
                                q.push_front(file);
                            }
                        });
                    } else {
                        self.preview_path.replace(Some(file.clone()));
                        self.open(s, Pending::Install(file, info));
                    }
                }
            }
            Ok(PackageResult::Action(val)) => {
                let msg = val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .or_else(|| val.get("status").and_then(|v| v.as_str()))
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .unwrap_or("操作完成");
                s.message.set(msg.to_owned());
            }

            Err(e) => {
                if is_scan_op {
                    self.manual_scan.replace(false);
                }
                if is_install_op {
                    self.last_install_error.set(Some(e.clone()));
                }
                s.message.set(e.clone());
                self.errors.set(vec![e]);
            }
        }
    }

    pub fn interpret_status(self) -> &'static str {
        if self.busy.get() {
            return "正在检查同声传译插件…";
        }
        if !self.errors.with(Vec::is_empty) {
            return "请检查同声传译插件状态";
        }
        self.installed.with(|items| {
            match items.iter().find(|p| {
                p.capabilities
                    .iter()
                    .any(|kind| kind == "speech-translation")
            }) {
                Some(p) if p.enabled => "已安装同声传译插件",
                Some(_) => "同声传译插件未启用",
                None => "尚未安装同声传译插件",
            }
        })
    }

    fn try_dispatch_host(self, op: sayit_sdk_host::host::PackageOp) -> bool {
        if self.busy.get_untracked() {
            return false;
        }
        let inspecting = match &op {
            sayit_sdk_host::host::PackageOp::Inspect(path) => Some(path.clone()),
            _ => None,
        };
        self.busy.set(true);
        if let Some(path) = inspecting {
            self.inspecting_path.replace(Some(path));
        }
        if self.tx.with(|tx| tx.send(op)).is_err() {
            self.inspecting_path.replace(None);
            self.busy.set(false);
            self.errors.set(vec!["插件管理已停止".into()]);
            return false;
        }
        true
    }
    fn dispatch_host(self, op: sayit_sdk_host::host::PackageOp) {
        let _ = self.try_dispatch_host(op);
    }
    pub(crate) fn try_dispatch(self, op: Packages) -> bool {
        self.try_dispatch_host(packages_to_host(op))
    }
    pub(crate) fn dispatch(self, op: Packages) {
        let _ = self.try_dispatch(op);
    }
    fn open(self, s: Studio, value: Pending) {
        self.pending.replace(Some(value));
        s.modal.set(Some(DIALOG));
    }
}

fn normalize_inspect_path(path: &Path) -> PathBuf {
    let base = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let cleaned = crate::settings_ext::strip_verbatim(base);
    #[cfg(windows)]
    {
        PathBuf::from(cleaned.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        cleaned
    }
}

fn same_inspect_path(a: &Path, b: &Path) -> bool {
    normalize_inspect_path(a) == normalize_inspect_path(b)
}

fn collect_unique_inspect_paths(
    incoming: Vec<PathBuf>,
    active_inspect: Option<&Path>,
    active_preview: Option<&Path>,
    queued: &mut std::collections::VecDeque<PathBuf>,
) {
    for p in incoming {
        if active_inspect.is_some_and(|cur| same_inspect_path(cur, &p))
            || active_preview.is_some_and(|cur| same_inspect_path(cur, &p))
            || queued.iter().any(|existing| same_inspect_path(existing, &p))
        {
            continue;
        }
        queued.push_back(p);
    }
}

pub fn install_package_button(s: Studio, primary: bool) -> View {
    let manager = s.plugins;
    let disabled = move || s.busy.get().is_some();
    let install = move || {
        s.spawn_app(async move {
            let dialog = OpenDialog::files().filter(FileFilter::new("说吧包", ["sayit"]));
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(file) = paths.into_iter().next() {
                        manager.enqueue_inspect(s, vec![file])
                    }
                }
                Ok(None) => {}
                Err(e) => s.message.set(e),
            }
        });
    };
    let label = "安装 .sayit 包";
    if primary {
        button(label, true, install)
    } else {
        secondary(label, install)
    }
    .h(px(26.))
    .disabled(disabled)
}

pub fn actions(s: Studio) -> View {
    let manager = s.plugins;
    let disabled = move || manager.busy.get() || s.busy.get().is_some();
    let scanning = move || manager.busy.get() && manager.status.get() == "正在扫描…";
    view()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(dynamic(move || {
            button(
                if scanning() { "扫描中…" } else { "重新扫描" },
                false,
                move || {
                    manager.manual_scan.replace(true);
                    manager.refresh_catalog(s);
                    manager.dispatch(Packages::Scan)
                },
            )
            .disabled(disabled)
        }))
        .child(install_package_button(s, true))
}

fn permission_label(code: &str) -> &str {
    match code {
        "network" => "网络",
        "localNetwork" => "本机网络",
        "browserSession" => "浏览器会话",
        "cookies" => "Cookie",
        _ => code,
    }
}

fn format_permissions(perms: &[String]) -> String {
    perms
        .iter()
        .map(|code| crate::i18n::t(permission_label(code)).into_owned())
        .collect::<Vec<_>>()
        .join("、")
}

fn capability(code: &str) -> &str {
    match code {
        "asr" => "语音识别",
        "llm" => "大模型",
        "translation" => "翻译",
        "speech-translation" => "同声传译",
        "ocr" => "屏幕识别",
        "customization" => "热词",
        _ => code,
    }
}

fn version_label(v: &str) -> String {
    if v.starts_with(['v', 'V']) || v.is_empty() {
        v.to_owned()
    } else {
        format!("v{v}")
    }
}

fn item(s: Studio, plugin: Connector, installed: bool, update: Option<Connector>) -> View {
    let t = theme();
    let manager = s.plugins;
    let current = plugin.clone();
    let key = plugin.id.clone();
    let active = move || manager.active.with(|v| *v == key);
    let disabled = move || manager.busy.get() || s.busy.get().is_some();
    let configure_target = installed
        .then(|| {
            plugin.extension.as_ref().map(|e| {
                if let Some(base_id) = e.credential_provider.as_deref()
                    && let Some(idx) = cloud::PROVIDERS.iter().position(|(k, _)| *k == base_id)
                    && e.config_fields.iter().all(|f| f.secret || f.key == "model")
                    && e.actions.is_empty()
                {
                    (crate::provider::FIRST + idx, None)
                } else {
                    (TAB, Some(format!("plugin:{}", e.id)))
                }
            })
        })
        .flatten();
    let info = view()
        .flex_1()
        .min_w(px(0.))
        .gap(px(6.))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(crate::provider::brand(&format!("plugin:{}", plugin.id), 16.))
                .child(line(plugin.name.clone(), 13.5, t.fg).font_weight(FontWeight::MEDIUM))
                .child(if installed && let Some(next) = update.as_ref() {
                    line(
                        format!(
                            "{} → {}",
                            version_label(&plugin.version),
                            version_label(&next.version)
                        ),
                        12.,
                        t.accent,
                    )
                } else {
                    line(version_label(&plugin.version), 12., t.faint)
                })
                .when(!installed, |v| {
                    v.child(line(crate::model_list::bytes(plugin.bytes), 12., t.faint))
                        .children(plugin.capabilities.iter().map(|c| {
                            view()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(t.surface_bg())
                                .child(line(capability(c), 11., t.muted))
                        }))
                }),
        )
        .when(!plugin.description.is_empty(), |v| {
            v.child(line(plugin.description.clone(), 12., t.muted))
        })
        .when(!plugin.permissions.is_empty(), |v| {
            v.child(line(
                format!("权限：{}", format_permissions(&plugin.permissions)),
                12.,
                t.faint,
            ))
        })
        .when(!plugin.hosts.is_empty(), |v| {
            v.child(line(
                format!("访问域名：{}", plugin.hosts.join("、")),
                12.,
                t.faint,
            ))
        })
        .when(installed && plugin.trust != "trusted", |v| {
            let msg = if plugin.trust == "signed-untrusted" {
                "发布者签名尚未受信任，暂无法启用；请重新导入 .sayit 包并在安装提示中确认信任发布者密钥"
            } else {
                trust(&plugin.trust)
            };
            v.child(line(msg, 12., t.err))
        });
    let install = move |candidate: Connector, label: &'static str| {
        action(label, move || {
            manager.dispatch(Packages::Official {
                id: candidate.id.clone(),
                version: candidate.version.clone(),
            })
        })
        .child(glyph("M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4", t.accent, 14.))
        .child(line(label, 12., t.accent))
        .disabled(disabled)
    };
    view()
        .mx(px(-12.))
        .px(px(12.))
        .py(px(14.))
        .rounded(px(6.))
        .transition_colors()
        .duration(duration(FAST))
        .hover(move |v| v.bg(t.hover_bg()))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(info)
                .when_some(
                    configure_target.filter(|_| !installed || current.enabled),
                    |v, (target_tab, key_cfg)| {
                        v.child(secondary("配置", move || {
                            s.active_custom_provider.set(key_cfg.clone());
                            s.tab.set(target_tab);
                        }))
                    },
                )
                .when_some(update, |v, next| v.child(install(next, "更新")))
                .when(!installed, |v| v.child(install(plugin.clone(), "安装")))
                .when(installed, |v| {
                    let id = current.id.clone();
                    let version = current.version.clone();
                    let enabled = current.enabled;
                    v.child(
                        switch(
                            "启用插件",
                            move || enabled,
                            move || {
                                manager.dispatch(Packages::Enable {
                                    id: id.clone(),
                                    version: version.clone(),
                                    enabled: !enabled,
                                })
                            },
                        )
                        .disabled(disabled),
                    )
                    .child(
                        crate::widgets::danger_icon_button(
                            "卸载插件",
                            "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7",
                            16.,
                            move || manager.open(s, Pending::Remove(current.clone())),
                        )
                        .disabled(disabled),
                    )
                }),
        )
        .when(installed && plugin.enabled, |v| {
            let Some(ext) = &plugin.extension else {
                let unsupported = if crate::identity::IS_BETA {
                    "测试版暂不支持此插件的登录方式"
                } else {
                    "当前版本暂不支持此插件的登录方式"
                };
                return v.child(line(unsupported, 12., t.muted));
            };
            let mut section = v.gap(px(4.));
            let config_key = format!("plugin:{}", ext.id);
            if let Some(id) = &ext.credential_provider {
                section = section.child(line(
                    format!(
                        "使用{}已保存的密钥",
                        cloud::PROVIDERS
                            .iter()
                            .find(|(key, _)| key == id)
                            .map_or(id.as_str(), |(_, name)| *name)
                    ),
                    12.,
                    t.muted,
                ));
                for field in &ext.config_fields {
                    if field.secret || field.key == "model" {
                        continue;
                    }
                    let label = if field.label.trim().is_empty() {
                        field.key.clone()
                    } else {
                        field.label.clone()
                    };
                    section = section.child(crate::provider::config_field(
                        s,
                        config_key.clone(),
                        field.key.clone(),
                        label,
                        field.field_type.clone(),
                        String::new(),
                    ));
                }
            } else if !ext.config_fields.is_empty() {
                for field in &ext.config_fields {
                    if field.key == "model" {
                        continue;
                    }
                    let label = if field.label.trim().is_empty() {
                        field.key.clone()
                    } else {
                        field.label.clone()
                    };
                    if field.secret {
                        let acc = stored(ext.account_for(&field.key));
                        section = section.child(crate::provider::secret_field(
                            s,
                            label,
                            ext.credential_id_for(&field.key),
                            move || acc.get(),
                            None,
                        ));
                    } else {
                        section = section.child(crate::provider::config_field(
                            s,
                            config_key.clone(),
                            field.key.clone(),
                            label,
                            field.field_type.clone(),
                            String::new(),
                        ));
                    }
                }
            } else {
                for field in ext.secret_field_keys() {
                    let label = if field == "apiKey" {
                        "API Key".to_owned()
                    } else {
                        field.clone()
                    };
                    let acc = stored(ext.account_for(&field));
                    section = section.child(crate::provider::secret_field(
                        s,
                        label,
                        ext.credential_id_for(&field),
                        move || acc.get(),
                        None,
                    ));
                }
            }
            if ext.browser_session {
                let cred_id = stored(ext.session_credential_id());
                let plugin_id = stored(ext.id.clone());
                section = section.child(dynamic(move || {
                    let saved = s.prefs.with(|p| p.asr_keys.contains(&cred_id.get()));
                    let open = manager
                        .login_open_for
                        .with(|cur| cur.as_deref() == Some(plugin_id.get().as_str()));
                    let (msg, color) = if saved {
                        (
                            "已保存受保护的浏览器登录会话",
                            if dark() { t.success } else { 0x047857 },
                        )
                    } else if open {
                        ("登录窗口已打开，完成登录后请点击「获取并保护登录会话」", t.accent)
                    } else {
                        ("需要浏览器登录会话，请先打开登录窗口完成登录", t.muted)
                    };
                    line(msg, 12., color)
                }));
            }
            let declared_actions: Vec<(String, &'static str)> = ext
                .actions
                .iter()
                .filter_map(|code| action_label(code).map(|lbl| (code.clone(), lbl)))
                .collect();
            if !declared_actions.is_empty() {
                let ext_for_actions = ext.clone();
                section = section.child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.))
                        .pt(px(6.))
                        .children(declared_actions.into_iter().map(move |(code, lbl)| {
                            let e_clone = ext_for_actions.clone();
                            secondary(lbl, move || match code.as_str() {
                                "openLogin" | "syncSession" | "clearSession" => {
                                    manager.open(
                                        s,
                                        Pending::Action {
                                            ext: e_clone.clone(),
                                            action: code.clone(),
                                        },
                                    );
                                }
                                _ if !s.preview => {
                                    manager.dispatch_action(s, e_clone.clone(), code.clone());
                                }
                                _ => {}
                            })
                            .disabled(disabled)
                        })),
                );
            }
            if !ext.models.is_empty() {
                let row_disabled = move || manager.busy.get() || s.mode_locked();
                section = section.child(
                    view()
                        .pt(px(8.))
                        .gap(px(2.))
                        .child(line("识别 / 翻译 / 同传 / 屏幕文字模型", 12., t.muted).pb(px(2.)))
                        .children(ext.models.iter().map(|m| {
                            let model_id = m.id.clone();
                            let title_str = if m.label.trim().is_empty() {
                                m.id.clone()
                            } else {
                                m.label.clone()
                            };
                            let badge = match m.category.as_str() {
                                "realtime" => "实时识别",
                                "file" => "文件识别",
                                "translation" => "翻译",
                                "liveInterpret" => "同声传译",
                                "ocr" => "屏幕识别",
                                _ => "扩展",
                            };
                            dynamic(move || {
                                let mid = model_id.clone();
                                let shown = s.prefs.with(|p| {
                                    p.asr_visibility.get(&mid).copied().unwrap_or(true)
                                });
                                let switch_lbl = format!("显示 {title_str}");
                                let mid_write = model_id.clone();
                                row(
                                    &title_str,
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            view()
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .rounded(px(4.))
                                                .px(px(6.))
                                                .py(px(1.5))
                                                .child(line(badge, 11., t.subtle)),
                                        )
                                        .child(
                                            switch(
                                                &switch_lbl,
                                                move || shown,
                                                move || {
                                                    if untracked(row_disabled) {
                                                        return;
                                                    }
                                                    let key = mid_write.clone();
                                                    s.prefs.update(|p| {
                                                        p.asr_visibility.insert(key, !shown);
                                                    });
                                                },
                                            )
                                            .disabled(row_disabled),
                                        ),
                                )
                            })
                        })),
                );
            }
            if !ext.llm_models.is_empty() {
                let pid = format!("plugin:{}", ext.id);
                let ext_id = ext.id.clone();
                let ext_digest = ext.digest.clone();
                let row_disabled = move || manager.busy.get() || s.mode_locked();
                section = section.child(
                    view()
                        .pt(px(8.))
                        .gap(px(2.))
                        .child(line("大模型", 12., t.muted).pb(px(2.)))
                        .children(ext.llm_models.iter().map(|m| {
                            let model_obj = m.clone();
                            let pid_row = pid.clone();
                            let svc_id = format!("plugin:{ext_id}:{ext_digest}:{}", m.id);
                            dynamic(move || {
                                let vis_key =
                                    crate::application::Preferences::llm_visibility_key(
                                        &pid_row,
                                        &model_obj.id,
                                    );
                                let shown = s.prefs.with(|p| {
                                    p.asr_visibility.get(&vis_key).copied().unwrap_or(true)
                                });
                                let title_str = if model_obj.label.trim().is_empty() {
                                    model_obj.id.as_str()
                                } else {
                                    model_obj.label.as_str()
                                };
                                let switch_lbl = format!("显示 {title_str}");
                                let svc_check = svc_id.clone();
                                let vis_write = vis_key.clone();
                                row(
                                    title_str,
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.))
                                        .when(shown && model_obj.reasoning, |v| {
                                            v.child(crate::provider::thinking_picker(
                                                s,
                                                pid_row.clone(),
                                                model_obj.id.clone(),
                                                vec![
                                                    ("zero".into(), "不思考".into()),
                                                    ("low".into(), "思考：低".into()),
                                                    ("high".into(), "思考：高".into()),
                                                ],
                                                "zero".into(),
                                                row_disabled,
                                            ))
                                        })
                                        .child(
                                            switch(
                                                &switch_lbl,
                                                move || shown,
                                                move || {
                                                    if untracked(row_disabled) {
                                                        return;
                                                    }
                                                    let is_default = shown
                                                        && s.prefs.with_untracked(|p| {
                                                            p.default_service().is_some_and(
                                                                |svc| svc.id == svc_check,
                                                            )
                                                        });
                                                    let key = vis_write.clone();
                                                    s.update_models(|p| {
                                                        p.asr_visibility.insert(key, !shown);
                                                        p.sync_provider_services();
                                                    });
                                                    if is_default {
                                                        s.message.set("已隐藏原默认模型，可在插件页重新开启或在「用途」重选".into());
                                                    }
                                                },
                                            )
                                            .disabled(row_disabled),
                                        ),
                                )
                            })
                        })),
                );
            }
            section
        })
        .child(when(active, move || {
            view()
                .pt(px(6.))
                .gap(px(4.))
                .child(line(manager.status.get(), 12., t.accent))
                .child(
                    view()
                        .h(px(3.))
                        .w_full()
                        .rounded(px(2.))
                        .bg(rgb(t.well))
                        .child(view().h_full().w(relative(0.45)).rounded(px(2.)).bg(rgb(t.accent))),
                )
        }))
}

fn standalone_plugin_view(s: Studio, plugin_id: String) -> View {
    let t = theme();
    let manager = s.plugins;
    let query = signal(String::new());
    let disabled = move || manager.busy.get() || s.busy.get().is_some();
    let row_disabled = move || manager.busy.get() || s.mode_locked();
    view().gap(px(14.)).child(dynamic(move || {
        let Some(plugin) = manager
            .installed
            .with(|list| list.iter().find(|p| p.id == plugin_id).cloned())
        else {
            return view()
                .gap(px(10.))
                .child(line("该插件已卸载或不可用", 13., t.muted))
                .child(secondary("返回插件管理", move || {
                    s.active_custom_provider.set(None);
                }));
        };
        let mut body = view().gap(px(10.));
        body = body
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(line(version_label(&plugin.version), 12., t.faint))
                            .when(!plugin.permissions.is_empty(), |v| {
                                v.child(line(
                                    format!("权限：{}", format_permissions(&plugin.permissions)),
                                    12.,
                                    t.faint,
                                ))
                            }),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(secondary("返回全部插件", move || {
                                s.active_custom_provider.set(None);
                            }))
                            .child({
                                let id = plugin.id.clone();
                                let ver = plugin.version.clone();
                                let enabled = plugin.enabled;
                                switch(
                                    "启用插件",
                                    move || enabled,
                                    move || {
                                        manager.dispatch(Packages::Enable {
                                            id: id.clone(),
                                            version: ver.clone(),
                                            enabled: !enabled,
                                        })
                                    },
                                )
                                .disabled(disabled)
                            })
                            .child({
                                let p_rm = plugin.clone();
                                crate::widgets::danger_icon_button(
                                    "卸载插件",
                                    "M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15m-8 4v7m4-7v7",
                                    16.,
                                    move || manager.open(s, Pending::Remove(p_rm.clone())),
                                )
                                .disabled(disabled)
                            }),
                    ),
            )
            .when(!plugin.description.is_empty(), |v| {
                v.child(line(plugin.description.clone(), 12.5, t.muted))
            });
        let Some(ext) = plugin.extension.clone() else {
            return body.child(line("启用该插件后可配置密钥与模型", 12.5, t.subtle));
        };
        let config_key = format!("plugin:{}", ext.id);
        if let Some(base_id) = ext.credential_provider.as_deref() {
            let base_name = cloud::PROVIDERS
                .iter()
                .find(|(key, _)| *key == base_id)
                .map_or(base_id, |(_, name)| *name);
            let target_tab = cloud::PROVIDERS
                .iter()
                .position(|(key, _)| *key == base_id)
                .map(|idx| crate::provider::FIRST + idx);
            body = body.child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(line(format!("使用{base_name}已保存的密钥"), 12.5, t.muted))
                    .when_some(target_tab, |v, tab_idx| {
                        v.child(secondary("前往配置密钥", move || {
                            s.active_custom_provider.set(None);
                            s.tab.set(tab_idx);
                        }))
                    }),
            );
            for field in &ext.config_fields {
                if field.secret || field.key == "model" {
                    continue;
                }
                let label = if field.label.trim().is_empty() {
                    field.key.clone()
                } else {
                    field.label.clone()
                };
                body = body.child(crate::provider::config_field(
                    s,
                    config_key.clone(),
                    field.key.clone(),
                    label,
                    field.field_type.clone(),
                    String::new(),
                ));
            }
        } else if !ext.config_fields.is_empty() {
            for field in &ext.config_fields {
                if field.key == "model" {
                    continue;
                }
                let label = if field.label.trim().is_empty() {
                    field.key.clone()
                } else {
                    field.label.clone()
                };
                if field.secret {
                    let acc = stored(ext.account_for(&field.key));
                    body = body.child(crate::provider::secret_field(
                        s,
                        label,
                        ext.credential_id_for(&field.key),
                        move || acc.get(),
                        None,
                    ));
                } else {
                    body = body.child(crate::provider::config_field(
                        s,
                        config_key.clone(),
                        field.key.clone(),
                        label,
                        field.field_type.clone(),
                        String::new(),
                    ));
                }
            }
        } else {
            for field in ext.secret_field_keys() {
                let label = if field == "apiKey" {
                    "API Key".to_owned()
                } else {
                    field.clone()
                };
                let acc = stored(ext.account_for(&field));
                body = body.child(crate::provider::secret_field(
                    s,
                    label,
                    ext.credential_id_for(&field),
                    move || acc.get(),
                    None,
                ));
            }
        }
        if ext.browser_session {
            let cred_id = stored(ext.session_credential_id());
            let pid_s = stored(ext.id.clone());
            body = body.child(dynamic(move || {
                let saved = s.prefs.with(|p| p.asr_keys.contains(&cred_id.get()));
                let open = manager
                    .login_open_for
                    .with(|cur| cur.as_deref() == Some(pid_s.get().as_str()));
                let (msg, color) = if saved {
                    (
                        "已保存受保护的浏览器登录会话",
                        if dark() { t.success } else { 0x047857 },
                    )
                } else if open {
                    ("登录窗口已打开，完成登录后请点击「获取并保护登录会话」", t.accent)
                } else {
                    ("需要浏览器登录会话，请先打开登录窗口完成登录", t.muted)
                };
                line(msg, 12., color)
            }));
        }
        let declared_actions: Vec<(String, &'static str)> = ext
            .actions
            .iter()
            .filter_map(|code| action_label(code).map(|lbl| (code.clone(), lbl)))
            .collect();
        if !declared_actions.is_empty() {
            let ext_for_actions = ext.clone();
            body = body.child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(declared_actions.into_iter().map(move |(code, lbl)| {
                        let e_clone = ext_for_actions.clone();
                        secondary(lbl, move || match code.as_str() {
                            "openLogin" | "syncSession" | "clearSession" => {
                                manager.open(
                                    s,
                                    Pending::Action {
                                        ext: e_clone.clone(),
                                        action: code.clone(),
                                    },
                                );
                            }
                            _ if !s.preview => {
                                manager.dispatch_action(s, e_clone.clone(), code.clone());
                            }
                            _ => {}
                        })
                        .disabled(disabled)
                    })),
            );
        }
        if !ext.models.is_empty()
            || !ext.llm_models.is_empty()
            || s.prefs
                .with(|p| !p.resolved_plugin_llm_models(&ext).is_empty())
        {
            let ext_models = ext.models.clone();
            let ext_for_llm = ext.clone();
            let ext_id_outer = ext.id.clone();
            let ext_digest_outer = ext.digest.clone();
            body = body
                .child(editor(
                    "筛选模型",
                    "按名称或模型 ID 筛选…",
                    32.,
                    move || query.get(),
                    move |v| query.set(v.into()),
                ))
                .child(dynamic(move || {
                    let q = query.get().trim().to_lowercase();
                    let matches_q = |id: &str, lbl: &str| {
                        q.is_empty()
                            || id.to_lowercase().contains(&q)
                            || lbl.to_lowercase().contains(&q)
                    };
                    let mut list = view().gap(px(4.));
                    let filtered_models: Vec<_> = ext_models
                        .iter()
                        .filter(|m| matches_q(&m.id, &m.label))
                        .cloned()
                        .collect();
                    if !filtered_models.is_empty() {
                        list = list.child(group("识别 / 翻译 / 同传 / 屏幕文字模型")).children(
                            filtered_models.into_iter().map(|m| {
                                let model_id = m.id.clone();
                                let title_str = if m.label.trim().is_empty() {
                                    m.id.clone()
                                } else {
                                    m.label.clone()
                                };
                                let badge = match m.category.as_str() {
                                    "realtime" => "实时识别",
                                    "file" => "文件识别",
                                    "translation" => "翻译",
                                    "liveInterpret" => "同声传译",
                                    "ocr" => "屏幕识别",
                                    _ => "扩展",
                                };
                                dynamic(move || {
                                    let mid = model_id.clone();
                                    let shown = s.prefs.with(|p| {
                                        p.asr_visibility.get(&mid).copied().unwrap_or(true)
                                    });
                                    let mid_write = model_id.clone();
                                    row(
                                        &title_str,
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                view()
                                                    .border_1()
                                                    .border_color(rgb(t.line))
                                                    .rounded(px(4.))
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .child(line(badge, 11., t.subtle)),
                                            )
                                            .child(
                                                switch(
                                                    &title_str,
                                                    move || shown,
                                                    move || {
                                                        if untracked(row_disabled) {
                                                            return;
                                                        }
                                                        let key = mid_write.clone();
                                                        s.prefs.update(|p| {
                                                            p.asr_visibility.insert(key, !shown);
                                                        });
                                                    },
                                                )
                                                .disabled(row_disabled),
                                            ),
                                    )
                                })
                            }),
                        );
                    }
                    let resolved_llm =
                        s.prefs.with(|p| p.resolved_plugin_llm_models(&ext_for_llm));
                    let filtered_llm: Vec<_> = resolved_llm
                        .iter()
                        .filter(|m| matches_q(&m.id, &m.label))
                        .cloned()
                        .collect();
                    if !filtered_llm.is_empty() {
                        let pid_str = format!("plugin:{ext_id_outer}");
                        let ext_id = ext_id_outer.clone();
                        let ext_digest = ext_digest_outer.clone();
                        let discovery_model = ext_for_llm
                            .llm_models
                            .iter()
                            .find(|m| m.model_discovery)
                            .map(|m| m.id.clone());
                        let refreshing_plugin_llm = signal(false);
                        let ext_id_disc = ext_id_outer.clone();
                        let ext_digest_disc = ext_digest_outer.clone();
                        let pid_disc = pid_str.clone();
                        let header_row = view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(group("大模型"))
                            .when_some(discovery_model, |v, disc_model| {
                                v.child(
                                    secondary("刷新模型", move || {
                                        if s.preview || refreshing_plugin_llm.get_untracked() {
                                            return;
                                        }
                                        let prefs_snap = s.prefs.get_untracked();
                                        let Some(ext_snap) = prefs_snap
                                            .extensions
                                            .iter()
                                            .find(|e| e.id == ext_id_disc && e.digest == ext_digest_disc)
                                            .cloned()
                                        else {
                                            return;
                                        };
                                        let pid_save = pid_disc.clone();
                                        let ext_id_check = ext_id_disc.clone();
                                        let ext_digest_check = ext_digest_disc.clone();
                                        let model_req = disc_model.clone();
                                        let dir = crate::services::directory();
                                        s.prefs.update(|p| {
                                            p.models_attempted_at
                                                .insert(pid_save.clone(), chrono::Utc::now().timestamp());
                                        });
                                        refreshing_plugin_llm.set(true);
                                        s.spawn_app(async move {
                                            let res = nsh_core::element::blocking(move || {
                                                engine::cloud::sdk_discover_plugin_llm(
                                                    &prefs_snap,
                                                    &ext_snap,
                                                    &model_req,
                                                    dir,
                                                )
                                            })
                                            .await
                                            .map_err(|e| e.to_string())
                                            .and_then(|r| r);
                                            refreshing_plugin_llm.try_set(false);
                                            match res {
                                                Ok(names) => {
                                                    if names.iter().all(|n| n.trim().is_empty()) {
                                                        s.message.try_set(
                                                            "供应商没有返回可用模型，已保留原模型列表"
                                                                .into(),
                                                        );
                                                        return;
                                                    }
                                                    let same_ext = s.prefs.with_untracked(|p| {
                                                        p.extensions.iter().any(|e| {
                                                            e.id == ext_id_check
                                                                && e.digest == ext_digest_check
                                                        })
                                                    });
                                                    if !same_ext {
                                                        s.message.try_set(
                                                            "供应商配置在获取模型期间发生变化，请重新刷新"
                                                                .into(),
                                                        );
                                                        return;
                                                    }
                                                    let count = names.len();
                                                    s.update_models(|p| {
                                                        p.remote_llm_models
                                                            .insert(pid_save.clone(), names);
                                                        p.models_fetched_at.insert(
                                                            pid_save.clone(),
                                                            chrono::Utc::now().timestamp(),
                                                        );
                                                        p.sync_provider_services();
                                                    });
                                                    let _ = s.message.try_set(format!(
                                                        "已同步 {count} 个远端模型"
                                                    ));
                                                }
                                                Err(e) => {
                                                    let _ = s.message.try_set(e);
                                                }
                                            }
                                        });
                                    })
                                    .disabled(move || refreshing_plugin_llm.get() || row_disabled()),
                                )
                            });
                        list = list.child(header_row).children(filtered_llm.into_iter().map(
                            move |m| {
                                let pid_row = pid_str.clone();
                                let svc_id = format!("plugin:{ext_id}:{ext_digest}:{}", m.id);
                                dynamic(move || {
                                    let vis_key =
                                        crate::application::Preferences::llm_visibility_key(
                                            &pid_row, &m.id,
                                        );
                                    let shown = s.prefs.with(|p| {
                                        p.asr_visibility.get(&vis_key).copied().unwrap_or(true)
                                    });
                                    let title_str = if m.label.trim().is_empty() {
                                        m.id.as_str()
                                    } else {
                                        m.label.as_str()
                                    };
                                    let svc_check = svc_id.clone();
                                    let vis_write = vis_key.clone();
                                    row(
                                        title_str,
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.))
                                            .when(shown && m.reasoning, |v| {
                                                v.child(crate::provider::thinking_picker(
                                                    s,
                                                    pid_row.clone(),
                                                    m.id.clone(),
                                                    vec![
                                                        ("zero".into(), "不思考".into()),
                                                        ("low".into(), "思考：低".into()),
                                                        ("high".into(), "思考：高".into()),
                                                    ],
                                                    "zero".into(),
                                                    row_disabled,
                                                ))
                                            })
                                            .child(
                                                switch(
                                                    title_str,
                                                    move || shown,
                                                    move || {
                                                        if untracked(row_disabled) {
                                                            return;
                                                        }
                                                        let is_default = shown
                                                            && s.prefs.with_untracked(|p| {
                                                                p.default_service()
                                                                    .is_some_and(|svc| {
                                                                        svc.id == svc_check
                                                                    })
                                                            });
                                                        let key = vis_write.clone();
                                                        s.update_models(|p| {
                                                            p.asr_visibility.insert(key, !shown);
                                                            p.sync_provider_services();
                                                        });
                                                        if is_default {
                                                            s.message.set(
                                                                "已隐藏原默认模型，可在插件页重新开启或在「用途」重选"
                                                                    .into(),
                                                            );
                                                        }
                                                    },
                                                )
                                                .disabled(row_disabled),
                                            ),
                                    )
                                })
                            },
                        ));
                    }
                    list
                }));
        }
        body
    }))
}

pub fn panel(s: Studio) -> View {
    let manager = s.plugins;
    let t = theme();
    let drag = signal(false);
    view()
        .flex_col()
        .min_h(px(320.))
        .on_file_drag_enter(move |_: &FileDragEvent| drag.set(true))
        .on_file_drag_leave(move || drag.set(false))
        .on_file_drop(move |e: &FileDropEvent| {
            drag.set(false);
            let files: Vec<PathBuf> = e
                .uris
                .iter()
                .filter_map(|u| nsh_core::access::file_url_path(u))
                .filter(|p| {
                    p.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("sayit"))
                })
                .collect();
            if files.is_empty() {
                s.message.set("请拖入 .sayit 插件包或模型包".into());
                return;
            }
            manager.enqueue_inspect(s, files);
        })
        .child(when(
            move || drag.get(),
            move || line("松开以预览 .sayit 包", 12., t.accent),
        ))
        .child(dynamic(move || {
            if let Some(pid) = s
                .active_custom_provider
                .get()
                .and_then(|k| k.strip_prefix("plugin:").map(str::to_owned))
            {
                return standalone_plugin_view(s, pid);
            }
            let list = manager.installed.get();
            let catalog = manager.catalog.get();
            let available: Vec<_> = catalog
                .iter()
                .filter(|entry| !list.iter().any(|p| p.id == entry.id))
                .cloned()
                .collect();
            let empty = available.is_empty() && list.is_empty();
            let error = manager.catalog_error.get();
            let loading = manager.busy.get() && manager.active.with(String::is_empty);
            view()
                .when(loading, |v| {
                    v.child(
                        view()
                            .pb(px(10.))
                            .gap(px(4.))
                            .child(line(manager.status.get(), 12., t.accent))
                            .child(
                                view()
                                    .h(px(3.))
                                    .w_full()
                                    .rounded(px(2.))
                                    .bg(rgb(t.well))
                                    .child(
                                        view()
                                            .h_full()
                                            .w(relative(0.45))
                                            .rounded(px(2.))
                                            .bg(rgb(t.accent)),
                                    ),
                            ),
                    )
                })
                .when(!list.is_empty(), |v| {
                    v.child(group("已安装").pt(px(4.)))
                        .children(list.into_iter().map(|p| {
                            let update = catalog
                                .iter()
                                .find(|e| {
                                    e.id == p.id
                                        && version::is_newer_model_version(&e.version, &p.version)
                                })
                                .cloned();
                            item(s, p, true, update)
                        }))
                })
                .when(!available.is_empty(), |v| {
                    v.child(group("官方插件").pt(px(
                        if !manager.installed.with(Vec::is_empty) {
                            32.
                        } else {
                            4.
                        },
                    )))
                    .children(available.into_iter().map(|p| item(s, p, false, None)))
                })
                .when(manager.refreshing.get() && !loading, |v| {
                    v.child(line("正在读取官方插件列表…", 12., t.faint))
                })
                .when(!error.is_empty(), |v| {
                    v.child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(line(error.clone(), 12., t.err))
                            .child(secondary("重试", move || manager.refresh_catalog(s))),
                    )
                })
                .when(
                    empty && !loading && !manager.refreshing.get() && error.is_empty(),
                    |v| {
                        v.child(
                            view()
                                .w_full()
                                .px(px(14.))
                                .py(px(28.))
                                .items_center()
                                .child(line("把 .sayit 文件拖进窗口也能安装", 13., t.subtle)),
                        )
                    },
                )
                .children(manager.errors.get().into_iter().map(|e| line(e, 12., t.err)))
        }))
}

fn trust(state: &str) -> &'static str {
    match state {
        "trusted" => "签名可信",
        "signed-untrusted" => "签名有效，密钥未信任",
        "integrity-only" => "仅校验完整性",
        _ => "未签名",
    }
}

#[cfg(windows)]
pub fn sample(s: Studio, mode: &str) {
    let extension = matches!(mode, "pluginpicker" | "pluginkey" | "pluginactions").then(|| {
        let mut ext = cloud::wire::Extension {
            id: "example".into(),
            provider: "example".into(),
            digest: "sample".into(),
            secret: Some("apiKey".into()),
            secret_fields: vec!["apiKey".into()],
            models: vec![
                cloud::wire::ExtensionModel {
                    id: "rt".into(),
                    label: "示例语音服务".into(),
                    category: "realtime".into(),
                    scenes: vec!["dictationRealtime".into(), "subtitles".into()],
                    ..Default::default()
                },
                cloud::wire::ExtensionModel {
                    id: "mt".into(),
                    label: "示例翻译服务".into(),
                    category: "translation".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        if mode == "pluginactions" {
            ext.secret_fields = vec!["apiKey".into(), "appSecret".into()];
            ext.config_fields = vec![
                cloud::wire::ExtensionField {
                    key: "apiKey".into(),
                    label: "API Key".into(),
                    field_type: "password".into(),
                    secret: true,
                },
                cloud::wire::ExtensionField {
                    key: "appSecret".into(),
                    label: "App Secret".into(),
                    field_type: "password".into(),
                    secret: true,
                },
                cloud::wire::ExtensionField {
                    key: "region".into(),
                    label: "服务区域".into(),
                    field_type: "text".into(),
                    secret: false,
                },
            ];
            ext.browser_session = true;
            ext.actions = vec![
                "openLogin".into(),
                "syncSession".into(),
                "clearSession".into(),
                "diagnose".into(),
            ];
        }
        ext
    });
    if let Some(ext) = &extension {
        s.prefs.update(|p| {
            p.asr_keys.insert(ext.credential_id().unwrap());
            p.extensions = vec![ext.clone()];
        });
    }
    let installed = Connector {
        extension: Some(extension.unwrap_or_default()),
        id: "example".into(),
        name: "示例语音服务".into(),
        description: "连接本地语音服务".into(),
        version: "1.0.0".into(),
        capabilities: vec!["asr".into()],
        trust: "trusted".into(),
        enabled: true,
        ..Default::default()
    };
    let entry = Connector {
        id: "example-translation".into(),
        name: "示例翻译服务".into(),
        description: "翻译输入和字幕文本".into(),
        version: "1.2.0".into(),
        capabilities: vec!["translation".into()],
        hosts: vec!["example.org".into()],
        trust: "unsigned".into(),
        bytes: 24576,
        ..Default::default()
    };
    let m = s.plugins;
    m.installed.set(vec![installed.clone()]);
    m.apply_catalog(Ok(PackageResult::Catalog(vec![entry.clone()])));
    if mode == "modelimport" {
        let pack = crate::packs::Pack::Punctuation;
        m.open(
            s,
            Pending::Model(crate::packs::VerifiedOfficialPack::Known {
                pack,
                manifest: pack.manifest().clone(),
                raw_json: None,
            }),
        );
    }
    if mode == "pluginremove" {
        m.open(s, Pending::Remove(installed));
    }
    if mode == "plugininstall" {
        m.open(
            s,
            Pending::Install(
                PathBuf::new(),
                Inspection {
                    plugin: entry,
                    signer: None,
                    digest: String::new(),
                    previous: None,
                    permissions: vec!["network".into()],
                    credential_provider: None,
                },
            ),
        );
    }
}

pub fn importing_model(s: Studio) -> bool {
    s.plugins
        .pending
        .with(|p| matches!(p, Some(Pending::Model(_) | Pending::LocalModelPack { .. })))
}

pub fn removing(s: Studio) -> bool {
    s.plugins
        .pending
        .with(|p| matches!(p, Some(Pending::Remove(_))))
}

pub fn confirming_action(s: Studio) -> bool {
    s.plugins
        .pending
        .with(|p| matches!(p, Some(Pending::Action { .. })))
}

pub fn modal_installing(s: Studio) -> bool {
    s.plugins.modal_installing.get_untracked()
}

pub fn dialog(s: Studio) -> View {
    let t = theme();
    let manager = s.plugins;
    let close = move || s.modal.set(None);
    let accepted = signal(false);
    let mut body = view().gap(px(12.));
    let Some(pending) = manager.pending.get() else {
        return body;
    };
    enum SubmitAction {
        Model(crate::packs::VerifiedOfficialPack),
        LocalModelInstall { id: String, pkg: Packages },
        Ready(Packages),
        DeferredAction(cloud::wire::Extension, String),
    }
    let (label, action_to_run, consent, danger, remove) = match pending {
        Pending::Action { ext, action } => {
            let act_name = action_label(&action).unwrap_or(&action);
            let danger = action == "clearSession";
            body = body.child(
                line(format!("插件将执行“{act_name}”。是否继续？"), 14., t.muted)
                    .line_height(nsh_core::LineHeight::Multiple(1.625)),
            );
            (
                "继续",
                SubmitAction::DeferredAction(ext, action),
                false,
                danger,
                false,
            )
        }
        Pending::Model(verified) => {
            let (name, ver, total_bytes) = match &verified {
                crate::packs::VerifiedOfficialPack::Known { manifest, .. }
                | crate::packs::VerifiedOfficialPack::Extra { manifest, .. } => (
                    manifest.name.clone(),
                    manifest.version.clone(),
                    manifest.data.files.iter().map(|f| f.size_bytes).sum::<u64>(),
                ),
            };
            body = body
                .child(line(
                    format!("{name}  {}", version_label(&ver)),
                    14.,
                    t.fg,
                ))
                .child(
                    line(
                        format!(
                            "此包仅含模型清单，还需下载 {} 的权重文件。",
                            crate::model_list::bytes(total_bytes)
                        ),
                        13.,
                        t.muted,
                    )
                    .line_height(nsh_core::LineHeight::Multiple(1.625)),
                );
            (
                "下载并安装",
                SubmitAction::Model(verified),
                false,
                false,
                false,
            )
        }
        Pending::LocalModelPack {
            file,
            id,
            name,
            version,
            description,
            trust: pack_trust,
            signer,
            digest,
            has_embedded_weights,
            missing_weight_bytes,
            files,
            ..
        } => {
            let consent = pack_trust != "trusted";
            let total_bytes: u64 = files.values().map(|(sz, _)| *sz).sum();
            body = body
                .child(
                    line(
                        format!("{name}  {}", version_label(&version)),
                        14.,
                        t.fg,
                    )
                    .font_weight(FontWeight::MEDIUM),
                )
                .when(!description.is_empty(), |v| {
                    v.child(line(&description, 12., t.muted))
                })
                .child(line(
                    trust(&pack_trust),
                    12.,
                    if consent { t.err } else { t.success },
                ));
            if let Some(s_info) = signer {
                body = body.child(line(s_info, 12., t.muted));
            }
            if let Some(fname) = file.file_name().and_then(|n| n.to_str()) {
                body = body.child(line(format!("文件：{fname}"), 12., t.subtle));
            }
            let weight_note = if has_embedded_weights && missing_weight_bytes == 0 {
                format!(
                    "此离线包已内嵌全部模型权重（{}），确认后将校验并直接安装到本地模型目录。",
                    crate::model_list::bytes(total_bytes)
                )
            } else if has_embedded_weights {
                format!(
                    "此包已内嵌部分模型权重，安装后还将下载 {} 的缺失文件。",
                    crate::model_list::bytes(missing_weight_bytes)
                )
            } else {
                format!(
                    "此包仅含模型清单，不含权重文件。安装清单后还需联网下载 {} 的权重，或拖入内嵌权重的离线 .sayit 模型包。",
                    crate::model_list::bytes(missing_weight_bytes.max(total_bytes))
                )
            };
            body = body.child(
                line(weight_note, 13., t.muted)
                    .line_height(nsh_core::LineHeight::Multiple(1.625)),
            );
            if consent {
                let message = if pack_trust == "signed-untrusted" {
                    "信任此签名密钥和今后由它签名的插件"
                } else {
                    "我了解运行未签名插件的风险，并允许本次安装"
                };
                body = body.child(row(
                    message,
                    checkbox(
                        message,
                        move || accepted.get(),
                        move || accepted.update(|v| *v = !*v),
                    ),
                ));
            }
            (
                if missing_weight_bytes > 0 {
                    "安装并下载"
                } else {
                    "安装"
                },
                SubmitAction::LocalModelInstall {
                    id: id.clone(),
                    pkg: Packages::Install {
                        file,
                        digest,
                        trust: pack_trust,
                        expected_id: Some(id),
                    },
                },
                consent,
                false,
                false,
            )
        }
        Pending::Remove(plugin) => {
            body = body.child(line(format!("确认卸载“{}”吗？插件代码和插件数据会被删除，非敏感配置和本地加密凭据会保留，重新安装后可继续使用。",plugin.name), 14., t.muted).line_height(nsh_core::LineHeight::Multiple(1.625)));
            (
                "卸载",
                SubmitAction::Ready(Packages::Remove {
                    id: plugin.id,
                    version: plugin.version,
                }),
                false,
                true,
                true,
            )
        }
        Pending::Install(file, inspection) => {
            let p = inspection.plugin;
            let consent = p.trust != "trusted";
            body = body
                .child(
                    line(
                        format!("{}  {}", p.name, version_label(&p.version)),
                        14.,
                        t.fg,
                    )
                    .font_weight(FontWeight::MEDIUM),
                )
                .when(!p.description.is_empty(), |v| {
                    v.child(line(&p.description, 12., t.muted))
                })
                .child(line(
                    trust(&p.trust),
                    12.,
                    if consent { t.err } else { t.success },
                ));
            if let Some(fname) = file.file_name().and_then(|n| n.to_str()) {
                body = body.child(line(format!("文件：{fname}"), 12., t.subtle));
            }
            let model_names: Vec<String> = p
                .extension
                .as_ref()
                .map(|ext| {
                    let mut names: Vec<String> = ext
                        .models
                        .iter()
                        .map(|m| {
                            if !m.label.trim().is_empty() {
                                m.label.clone()
                            } else {
                                m.id.clone()
                            }
                        })
                        .collect();
                    for lm in &ext.llm_models {
                        let lbl = if !lm.label.trim().is_empty() {
                            lm.label.clone()
                        } else {
                            lm.id.clone()
                        };
                        if !names.contains(&lbl) {
                            names.push(lbl);
                        }
                    }
                    names
                })
                .unwrap_or_default();
            for text in [
                inspection
                    .previous
                    .map(|v| format!("将替换已安装的 {}", version_label(&v))),
                inspection.signer,
                (!model_names.is_empty()).then(|| format!("包含模型：{}", model_names.join("、"))),
                (!p.capabilities.is_empty()).then(|| {
                    format!(
                        "功能：{}",
                        p.capabilities
                            .iter()
                            .map(|v| capability(v))
                            .collect::<Vec<_>>()
                            .join("、")
                    )
                }),
                (!inspection.permissions.is_empty())
                    .then(|| format!("权限：{}", format_permissions(&inspection.permissions))),
                (!p.hosts.is_empty()).then(|| format!("访问域名：{}", p.hosts.join("、"))),
                inspection
                    .credential_provider
                    .map(|v| format!("使用已保存的 {v} 密钥")),
            ]
            .into_iter()
            .flatten()
            {
                body = body.child(line(text, 12., t.muted));
            }
            if consent {
                let message = if p.trust == "signed-untrusted" {
                    "信任此签名密钥和今后由它签名的插件"
                } else {
                    "我了解运行未签名插件的风险，并允许本次安装"
                };
                body = body.child(row(
                    message,
                    checkbox(
                        message,
                        move || accepted.get(),
                        move || accepted.update(|v| *v = !*v),
                    ),
                ));
            }
            (
                "安装",
                SubmitAction::Ready(Packages::Install {
                    file,
                    digest: inspection.digest,
                    trust: p.trust,
                    expected_id: Some(p.id),
                }),
                consent,
                false,
                false,
            )
        }
    };
    let model = matches!(action_to_run, SubmitAction::Model(_));
    let op = stored(Some(action_to_run));
    let installing = manager.modal_installing;
    let failed_error: Signal<Option<String>> = signal(None);
    installing.set(false);
    manager.last_install_error.set(None);
    cleanup(move || {
        installing.try_set(false);
    });
    let saw_busy = stored(false);
    effect(move || {
        if !installing.get() {
            return;
        }
        let busy = manager.busy.get();
        if busy {
            saw_busy.replace(true);
        } else if saw_busy.get() {
            installing.set(false);
            saw_busy.replace(false);
            if let Some(err) = manager.last_install_error.get_untracked() {
                failed_error.set(Some(err));
            } else {
                close();
            }
        }
    });
    let submit = move || {
        failed_error.set(None);
        manager.last_install_error.set(None);
        let action_opt = op.with(|slot| match slot.as_ref() {
            Some(SubmitAction::Ready(pkg)) if matches!(pkg, Packages::Install { .. }) => {
                Some(SubmitAction::Ready(pkg.clone()))
            }
            Some(SubmitAction::LocalModelInstall { id, pkg }) => {
                Some(SubmitAction::LocalModelInstall {
                    id: id.clone(),
                    pkg: pkg.clone(),
                })
            }
            _ => None,
        });
        let action_to_dispatch = action_opt.or_else(|| op.replace(None));
        if let Some(pending_op) = action_to_dispatch {
            if !s.preview {
                match pending_op {
                    SubmitAction::Model(verified) => {
                        close();
                        match verified {
                            crate::packs::VerifiedOfficialPack::Known {
                                pack,
                                manifest,
                                raw_json,
                            } => s.downloads.install_verified_known(pack, manifest, raw_json),
                            crate::packs::VerifiedOfficialPack::Extra { manifest, raw_json } => {
                                s.downloads.install_verified_extra(manifest, raw_json)
                            }
                        }
                        if s.try_go(Page::Models) {
                            s.tab.set(1);
                        }
                    }
                    SubmitAction::Ready(pkg) => {
                        let keep_open = matches!(pkg, Packages::Install { .. });
                        if keep_open {
                            installing.set(true);
                            if !manager.try_dispatch(pkg) {
                                installing.set(false);
                                failed_error.set(Some("插件管理正忙，请稍后重试安装。".into()));
                            }
                        } else {
                            close();
                            manager.dispatch(pkg);
                        }
                    }
                    SubmitAction::LocalModelInstall { id, pkg } => {
                        installing.set(true);
                        // 在整个解包覆盖周期内挂起该模型包驻留并同步释放句柄，避免后台调度重加载导致 Windows 文件锁失败。
                        let mgr = manager;
                        mgr.spawn_root(async move {
                            let suspend_guard = nsh_core::element::blocking(move || {
                                crate::engine::residency::suspend_pack_blocking(&id)
                            })
                            .await
                            .ok();
                            let mut waited = 0u32;
                            while mgr.busy.get_untracked() && !s.exiting.get() && waited < 200 {
                                timer(std::time::Duration::from_millis(50)).await;
                                waited += 1;
                            }
                            if s.exiting.get() || !mgr.try_dispatch(pkg) {
                                drop(suspend_guard);
                                installing.try_set(false);
                                if !s.exiting.get() {
                                    let _ = failed_error
                                        .try_set(Some("插件管理正忙，请稍后重试安装。".into()));
                                }
                                return;
                            }
                            // 保持挂起守卫直至本次插件解包流程结束再恢复驻留调度。
                            let mut install_waited = 0u32;
                            while mgr.busy.try_get() == Some(true)
                                && !s.exiting.get()
                                && install_waited < 6000
                            {
                                timer(std::time::Duration::from_millis(50)).await;
                                install_waited += 1;
                            }
                            drop(suspend_guard);
                        });
                    }
                    SubmitAction::DeferredAction(ext, act) if act == "openLogin" => {
                        close();
                        manager.open_login(s, ext);
                    }
                    SubmitAction::DeferredAction(ext, act) if act == "syncSession" => {
                        close();
                        manager.sync_session(s, ext);
                    }
                    SubmitAction::DeferredAction(ext, act) if act == "clearSession" => {
                        close();
                        manager.clear_session(s, ext);
                    }
                    SubmitAction::DeferredAction(ext, act) => {
                        close();
                        manager.dispatch_action(s, ext, act);
                    }
                }
            } else {
                close();
            }
        }
    };
    let disabled = move || {
        installing.get()
            || (consent && !accepted.get())
            || s.busy.get().is_some()
            || manager.busy.get()
            || s.resetting.get()
            || s.migrating_data_root.get()
    };
    let footer = view()
        .flex_row()
        .justify_end()
        .items_center()
        .gap(px(8.))
        .px(px(20.))
        .py(px(12.))
        .border_t_1()
        .border_color(rgb(t.line));
    let _ = model;
    let body_content = body
        .px(px(20.))
        .py(px(16.))
        .child(dynamic(move || {
            if !installing.get() {
                return view().into_element();
            }
            let prog = manager.progress_text.get();
            let st = manager.status.get();
            let msg = if !prog.is_empty() {
                prog
            } else if st.is_empty() {
                "正在解包并校验安装包…".to_owned()
            } else {
                st.to_owned()
            };
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .py(px(4.))
                .child(line(msg, 12.5, t.accent))
                .into_element()
        }))
        .child(dynamic(move || {
            view().when_some(failed_error.get(), |v, err| {
                v.child(line(err, 12.5, t.err).py(px(2.)))
            })
        }));
    view()
        .child(scroll().max_h(px(420.)).child(body_content))
        .child(if remove || danger {
            footer
                .child(danger_hover_button(label, submit).disabled(disabled).h(px(26.)))
                .child(
                    cancel_primary_button("取消", !s.preview, close)
                        .disabled(move || installing.get())
                        .h(px(26.)),
                )
        } else {
            footer
                .child(
                    secondary("取消", close)
                        .disabled(move || installing.get())
                        .h(px(26.)),
                )
                .child(dynamic(move || {
                    let btn_lbl = if failed_error.with(Option::is_some) {
                        "重试安装"
                    } else {
                        label
                    };
                    button(btn_lbl, true, submit).disabled(disabled).h(px(26.))
                }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_queue_dedups_active_preview_and_normalized_paths() {
        let dir = std::env::temp_dir().join(format!("sayit-inspect-dedup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Demo.sayit");
        std::fs::write(&file, b"demo").unwrap();
        let alt = dir.join(".").join("Demo.sayit");
        let other = dir.join("Other.sayit");
        std::fs::write(&other, b"other").unwrap();

        let mut queue = std::collections::VecDeque::new();
        collect_unique_inspect_paths(vec![file.clone(), alt.clone()], None, None, &mut queue);
        assert_eq!(queue.len(), 1);

        // 正在解析或正在弹窗预览同一文件时，不再重复入队
        let mut queue_active = std::collections::VecDeque::new();
        collect_unique_inspect_paths(
            vec![alt.clone(), other.clone()],
            Some(&file),
            None,
            &mut queue_active,
        );
        assert_eq!(queue_active.len(), 1);
        assert!(same_inspect_path(&queue_active[0], &other));

        let mut queue_preview = std::collections::VecDeque::new();
        collect_unique_inspect_paths(vec![alt], None, Some(&file), &mut queue_preview);
        assert!(queue_preview.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn diagnose_action_is_exempt_from_silent_browser_refresh() {
        assert!(is_silent_refresh_exempt_action("diagnose"));
        assert!(is_silent_refresh_exempt_action("clearSession"));
        assert!(is_silent_refresh_exempt_action("clear-session"));
        assert!(!is_silent_refresh_exempt_action("syncModels"));
    }

    #[test]
    fn pump_inspect_does_not_mutate_tab_when_try_go_fails_and_drains_after_app_idle() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static VERIFIED: AtomicBool = AtomicBool::new(false);
        VERIFIED.store(false, Ordering::Release);

        #[component]
        fn PumpInspectProbe() -> impl IntoElement {
            let s = Studio::new(false);
            // 切到字幕页并模拟阻止切页的状态（needs_setup = true），确保 try_go(Page::Models) 返回 false
            s.page.set(Page::Captions);
            s.tab.set(2);
            s.prefs.update(|p| p.needs_setup = true);

            let dir = std::env::temp_dir().join(format!(
                "sayit-pump-inspect-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Demo.sayit");
            std::fs::write(&file, b"demo").unwrap();

            // 忙态期间入队仅暂存不派发
            s.busy.set(Some((Page::Dictation, crate::state::Activity::Mic)));
            s.plugins.enqueue_inspect(s, vec![file.clone()]);
            assert_eq!(s.plugins.pending_inspect.with(|q| q.len()), 1);

            // 忙态解除后触发 pump_inspect，队列清空，且 try_go(Page::Models) 失败时不污染当前页 tab
            s.busy.set(None);
            s.plugins.pump_inspect(s);
            assert_eq!(s.plugins.pending_inspect.with(|q| q.len()), 0);
            assert_eq!(s.page.get_untracked(), Page::Captions);
            assert_eq!(s.tab.get_untracked(), 2);

            let _ = std::fs::remove_dir_all(&dir);
            VERIFIED.store(true, Ordering::Release);
            view()
        }

        let mut core = nsh_core::Core::new(nsh_core::ApproxTextEngine, size(px(640.), px(480.)));
        core.mount_root(&nsh_core::element::Root::new::<PumpInspectProbe>(|| ()));
        core.commit().expect("pump_inspect 测试挂载");
        assert!(VERIFIED.load(Ordering::Acquire));
    }
}
