//! 原生插件浏览器登录（Windows WebView2 / macOS WKWebView），不依赖 Tauri。

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use url::Url;

use crate::providers::browser_session_capture::{requires_capture, validate_capture_for_sync};
use crate::providers::plugin::PluginBrowserSessionManifest;

const BROWSER_SYNC_TIMEOUT_MS: u64 = 3_000;
const CAPTURE_SYNC_TIMEOUT_MS: u64 = 10_000;
const SILENT_READY_TIMEOUT_MS: u64 = 15_000;
const POLL_INTERVAL_MS: u64 = 250;
const DEFAULT_LOGIN_WINDOW_TITLE: &str = "供应商登录";
const CLOSED_WINDOW_ERROR: &str = "登录窗口已关闭，请重新打开登录窗口";

const MULTI_PART_PUBLIC_SUFFIXES: &[&str] = &[
    "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "ac.cn", "co.uk", "org.uk", "ac.uk",
    "co.jp", "ne.jp", "or.jp", "com.au", "com.hk", "com.tw", "com.sg", "co.kr", "com.br",
];

fn registrable_domain(host: &str) -> Option<String> {
    let normalized = host.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.starts_with('[')
        || normalized.parse::<std::net::IpAddr>().is_ok()
    {
        return None;
    }
    let parts: Vec<&str> = normalized.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let last_two = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    if MULTI_PART_PUBLIC_SUFFIXES.contains(&last_two.as_str()) {
        if parts.len() >= 3 {
            Some(format!("{}.{}", parts[parts.len() - 3], last_two))
        } else {
            None
        }
    } else {
        Some(last_two)
    }
}

pub fn allowed_hosts_for_manifest(browser: &PluginBrowserSessionManifest) -> Vec<String> {
    let mut allowed_hosts = Vec::new();
    let mut push_host = |host: &str| {
        let normalized = host.trim().to_ascii_lowercase();
        if !normalized.is_empty() && !allowed_hosts.contains(&normalized) {
            allowed_hosts.push(normalized);
        }
    };
    if let Ok(url) = Url::parse(&browser.login_url) {
        if let Some(host) = url.host_str() {
            push_host(host);
        }
    }
    for allowed_url in &browser.allowed_urls {
        if let Ok(parsed) = Url::parse(allowed_url) {
            if let Some(host) = parsed.host_str() {
                push_host(host);
            }
        }
    }
    if let Some(capture) = browser.captured_url_cookie.as_ref() {
        push_host(&capture.url.host);
    }
    allowed_hosts
}

pub fn is_navigation_allowed(target: &Url, allowed_hosts: &[String]) -> bool {
    let scheme = target.scheme();
    if scheme == "about" {
        return target.as_str() == "about:blank";
    }
    if scheme != "https" {
        return false;
    }
    let Some(host) = target.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    allowed_hosts.iter().any(|allowed| {
        let allowed = allowed.trim().to_ascii_lowercase();
        if allowed.is_empty() {
            return false;
        }
        if host == allowed {
            return true;
        }
        // 允许同主域下的根域与 OAuth/SSO 子域（如 login.example.com <-> example.com / auth.example.com）。
        let Some(root) = registrable_domain(&allowed) else {
            return false;
        };
        host == root || host.ends_with(&format!(".{root}"))
    })
}

fn dedup_cookies(cookies: Vec<Value>) -> Vec<Value> {
    let mut key_to_index: HashMap<String, usize> = HashMap::new();
    let mut deduped = Vec::new();
    for cookie in cookies {
        let name = cookie.get("name").and_then(Value::as_str).unwrap_or_default();
        let domain = cookie
            .get("domain")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let path = cookie
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .unwrap_or("/");
        let key = format!("{name}|{domain}|{path}");
        if let Some(&idx) = key_to_index.get(&key) {
            deduped[idx] = cookie;
        } else {
            key_to_index.insert(key, deduped.len());
            deduped.push(cookie);
        }
    }
    deduped
}

fn missing_required_cookies(
    cookies: &[Value],
    browser: &PluginBrowserSessionManifest,
) -> Vec<String> {
    let cookie_names = cookies
        .iter()
        .filter_map(|cookie| cookie.get("name").and_then(Value::as_str))
        .collect::<HashSet<_>>();
    browser
        .required_cookie_names
        .iter()
        .filter(|name| !cookie_names.contains(name.as_str()))
        .cloned()
        .collect()
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn is_macos_system_root_symlink(path: &Path) -> bool {
    let expected = if path == Path::new("/var") {
        "private/var"
    } else if path == Path::new("/tmp") {
        "private/tmp"
    } else {
        return false;
    };
    std::fs::read_link(path).ok().is_some_and(|target| {
        target == Path::new(expected) || target == Path::new(&format!("/{expected}"))
    })
}

fn reject_symlink_in_path(path: &Path) -> Result<(), String> {
    let mut probe = PathBuf::new();
    for comp in path.components() {
        probe.push(comp);
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        match std::fs::symlink_metadata(&probe) {
            Ok(meta) => {
                if is_symlink_or_reparse_point(&meta) {
                    #[cfg(target_os = "macos")]
                    if is_macos_system_root_symlink(&probe) {
                        continue;
                    }
                    return Err(format!("拒绝访问符号链接或重解析点目录：{}", probe.display()));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => return Err(format!("读取目录信息失败（{}）：{err}", probe.display())),
        }
    }
    Ok(())
}

fn remove_dir_tree_no_follow(dir: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|err| format!("读取目录失败（{}）：{err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("遍历目录项失败（{}）：{err}", dir.display()))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|err| format!("读取路径信息失败（{}）：{err}", path.display()))?;
        if is_symlink_or_reparse_point(&meta) {
            return Err(format!("拒绝清除包含符号链接或重解析点的路径：{}", path.display()));
        }
        if meta.is_dir() {
            remove_dir_tree_no_follow(&path)?;
        } else {
            std::fs::remove_file(&path)
                .map_err(|err| format!("删除文件失败（{}）：{err}", path.display()))?;
        }
    }
    std::fs::remove_dir(dir)
        .map_err(|err| format!("删除目录失败（{}）：{err}", dir.display()))
}

pub fn clear_profile_data(data_dir: &Path) -> Result<(), String> {
    if data_dir.as_os_str().is_empty() || data_dir.parent().is_none() {
        return Err("插件登录数据目录路径无效".into());
    }
    let meta = match std::fs::symlink_metadata(data_dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(format!(
                "读取插件登录数据目录信息失败（{}）：{err}",
                data_dir.display()
            ));
        }
    };
    if is_symlink_or_reparse_point(&meta) {
        return Err(format!(
            "拒绝清除符号链接或重解析点目录：{}",
            data_dir.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!("插件登录数据路径不是目录：{}", data_dir.display()));
    }
    remove_dir_tree_no_follow(data_dir)
        .map_err(|err| format!("清除插件登录浏览数据失败：{err}"))
}

fn validate_allowed_urls(browser: &PluginBrowserSessionManifest) -> Result<Vec<String>, String> {
    let mut urls = Vec::with_capacity(browser.allowed_urls.len());
    for raw in &browser.allowed_urls {
        let parsed = Url::parse(raw).map_err(|err| err.to_string())?;
        urls.push(parsed.to_string());
    }
    Ok(urls)
}

fn validate_login_open_inputs(
    data_dir: &Path,
    browser: &PluginBrowserSessionManifest,
) -> Result<(Url, Vec<String>), String> {
    let login_url = Url::parse(&browser.login_url).map_err(|err| err.to_string())?;
    let allowed_hosts = allowed_hosts_for_manifest(browser);
    if !is_navigation_allowed(&login_url, &allowed_hosts) {
        return Err("插件登录地址不在允许的 HTTPS 域名白名单内".into());
    }
    reject_symlink_in_path(data_dir)?;
    Ok((login_url, allowed_hosts))
}

type OnClosedCallback = Box<dyn FnOnce() + Send + 'static>;

#[derive(Clone, Default)]
struct OnClosedHook(Arc<Mutex<Option<OnClosedCallback>>>);

impl OnClosedHook {
    fn new(callback: Option<OnClosedCallback>) -> Self {
        Self(Arc::new(Mutex::new(callback)))
    }

    #[cfg(target_os = "macos")]
    fn has_callback(&self) -> bool {
        match self.0.lock() {
            Ok(guard) => guard.is_some(),
            Err(poisoned) => poisoned.into_inner().is_some(),
        }
    }

    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn fire(&self) {
        let callback = match self.0.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(cb) = callback {
            cb();
        }
    }

    #[cfg(windows)]
    fn disarm(&self) {
        match self.0.lock() {
            Ok(mut guard) => {
                let _ = guard.take();
            }
            Err(poisoned) => {
                let _ = poisoned.into_inner().take();
            }
        }
    }
}

/// 根据 `(plugin_id, provider_id)` 生成确定性标准 RFC 4122 UUID 字符串，
/// 供 macOS 14+ `WKWebsiteDataStore.dataStoreForIdentifier:` 为每个插件创建独立持久化数据存储。
pub fn plugin_data_store_identifier(plugin_id: &str, provider_id: &str) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"sayit-wk-data-store-v1\0");
    hasher.update(plugin_id.trim().as_bytes());
    hasher.update(b"\0");
    hasher.update(provider_id.trim().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

#[cfg(any(target_os = "macos", test))]
const DATA_STORE_REMOVE_RETRY_DELAYS_MS: [u64; 3] = [120, 250, 400];

#[cfg(any(target_os = "macos", test))]
static CLEARED_DATA_STORES: std::sync::OnceLock<Mutex<HashSet<String>>> =
    std::sync::OnceLock::new();

#[cfg(any(target_os = "macos", test))]
fn cleared_data_stores() -> &'static Mutex<HashSet<String>> {
    CLEARED_DATA_STORES.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg(any(target_os = "macos", test))]
fn mark_plugin_data_cleared(plugin_id: &str, provider_id: &str) {
    let key = plugin_data_store_identifier(plugin_id, provider_id);
    if let Ok(mut set) = cleared_data_stores().lock() {
        set.insert(key);
    }
}

#[cfg(any(target_os = "macos", test))]
fn unmark_plugin_data_cleared(plugin_id: &str, provider_id: &str) {
    let key = plugin_data_store_identifier(plugin_id, provider_id);
    if let Ok(mut set) = cleared_data_stores().lock() {
        set.remove(&key);
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn was_plugin_data_cleared(plugin_id: &str, provider_id: &str) -> bool {
    let key = plugin_data_store_identifier(plugin_id, provider_id);
    cleared_data_stores()
        .lock()
        .ok()
        .is_some_and(|set| set.contains(&key))
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn is_transient_data_store_in_use_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    if lower.contains("permission")
        || lower.contains("denied")
        || lower.contains("not permitted")
        || err.contains("无权限")
        || err.contains("拒绝访问")
    {
        return false;
    }
    lower.contains("in use")
        || lower.contains("busy")
        || lower.contains("being used")
        || err.contains("正在使用")
        || err.contains("使用中")
        || err.contains("被占用")
        || err.contains("仍在使用")
        || lower.contains("wkerrordomain:1")
}

#[cfg(any(target_os = "macos", test))]
fn retry_remove_data_store(
    mut remove_once: impl FnMut() -> Result<(), String>,
    mut sleep_fn: impl FnMut(Duration),
) -> Result<(), String> {
    let mut attempt = 0usize;
    loop {
        match remove_once() {
            Ok(()) => return Ok(()),
            Err(err) => {
                if !is_transient_data_store_in_use_error(&err)
                    || attempt >= DATA_STORE_REMOVE_RETRY_DELAYS_MS.len()
                {
                    return Err(err);
                }
                sleep_fn(Duration::from_millis(
                    DATA_STORE_REMOVE_RETRY_DELAYS_MS[attempt],
                ));
                attempt += 1;
            }
        }
    }
}

fn resolve_clear_browsing_data_result(
    plugin_id: &str,
    clear_res: Result<(), String>,
    store_res: Result<(), String>,
    profile_res: Result<(), String>,
) -> Result<(), String> {
    match (clear_res, store_res, profile_res) {
        (_, _, Err(profile_err)) => Err(profile_err),
        (Ok(()), Err(store_err), Ok(())) => {
            #[cfg(any(target_os = "macos", test))]
            if is_transient_data_store_in_use_error(&store_err) {
                crate::dlog!(
                    "[browser-login] 插件 {plugin_id} 站点浏览数据已清空，但移除独立数据存储时仍被 WebKit 短暂占用，已记录并跳过：{store_err}"
                );
                return Ok(());
            }
            let _ = plugin_id;
            Err(store_err)
        }
        (Err(_), Err(store_err), Ok(())) => Err(store_err),
        (Err(clear_err), Ok(()), Ok(())) => {
            #[cfg(target_os = "macos")]
            {
                Err(clear_err)
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = clear_err;
                Ok(())
            }
        }
        (Ok(()), Ok(()), Ok(())) => Ok(()),
    }
}

/// 彻底删除指定插件专属的独立持久化浏览器数据存储（macOS 14+ `WKWebsiteDataStore`）。
/// 调用前必须确保对应插件的 `WKWebView` 已关闭释放；对 WebKit 进程异步拆除引发的瞬时占用做短暂退避重试。
pub fn remove_plugin_data_store(plugin_id: &str, provider_id: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let identifier = plugin_data_store_identifier(plugin_id, provider_id);
        let res = retry_remove_data_store(
            || macos_impl::remove_data_store(&identifier),
            std::thread::sleep,
        );
        if res.is_ok() {
            unmark_plugin_data_cleared(plugin_id, provider_id);
        }
        res
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (plugin_id, provider_id);
        Ok(())
    }
}

pub struct BrowserLoginSession {
    plugin_id: String,
    provider_id: String,
    browser: PluginBrowserSessionManifest,
    data_dir: PathBuf,
    backend: PlatformSession,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BrowserLoginSession>();
};

impl BrowserLoginSession {
    pub fn open(
        plugin_id: &str,
        provider_id: &str,
        data_dir: PathBuf,
        browser: PluginBrowserSessionManifest,
        on_closed: Option<Box<dyn FnOnce() + Send + 'static>>,
    ) -> Result<Self, String> {
        Self::open_with_visibility(plugin_id, provider_id, data_dir, browser, true, on_closed)
    }

    fn open_with_visibility(
        plugin_id: &str,
        provider_id: &str,
        data_dir: PathBuf,
        browser: PluginBrowserSessionManifest,
        visible: bool,
        on_closed: Option<Box<dyn FnOnce() + Send + 'static>>,
    ) -> Result<Self, String> {
        let (login_url, allowed_hosts) = validate_login_open_inputs(&data_dir, &browser)?;
        let title = browser
            .window_title
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(DEFAULT_LOGIN_WINDOW_TITLE)
            .to_owned();
        let backend = PlatformSession::open(OpenParams {
            plugin_id: plugin_id.to_owned(),
            provider_id: provider_id.to_owned(),
            data_dir: data_dir.clone(),
            title,
            login_url: login_url.to_string(),
            allowed_hosts,
            user_agent: browser.user_agent.clone(),
            init_script: browser.initialization_script.clone(),
            visible,
            on_closed: OnClosedHook::new(on_closed),
        })?;
        #[cfg(target_os = "macos")]
        unmark_plugin_data_cleared(plugin_id, provider_id);
        Ok(Self {
            plugin_id: plugin_id.to_owned(),
            provider_id: provider_id.to_owned(),
            browser,
            data_dir,
            backend,
        })
    }

    pub fn focus(&self) -> Result<(), String> {
        self.backend.focus()
    }

    pub fn sync_cookies(&self) -> Result<(usize, Value), String> {
        let cookies = self.capture_browser_session_cookie_list()?;
        let cookie_count = cookies.len();
        Ok((
            cookie_count,
            json!({ "cookies": cookies, "capturedAtMs": now_epoch_ms() }),
        ))
    }

    pub fn clear_browsing_data(&self) -> Result<(), String> {
        let clear_res = self.backend.clear_browsing_data();
        #[cfg(target_os = "macos")]
        if clear_res.is_ok() {
            mark_plugin_data_cleared(&self.plugin_id, &self.provider_id);
        }
        self.close();
        let store_res = remove_plugin_data_store(&self.plugin_id, &self.provider_id);
        let profile_res = clear_profile_data_after_close(&self.data_dir);
        resolve_clear_browsing_data_result(
            &self.plugin_id,
            clear_res,
            store_res,
            profile_res,
        )
    }

    pub fn close(&self) {
        self.backend.close();
    }

    fn read_browser_cookies(&self) -> Result<Vec<Value>, String> {
        let urls = validate_allowed_urls(&self.browser)?;
        let raw = self.backend.get_cookies(&urls)?;
        Ok(dedup_cookies(raw))
    }

    fn capture_browser_session_cookie_list(&self) -> Result<Vec<Value>, String> {
        let sync_started_ms = now_epoch_ms();
        let capture_status = |cookies: &[Value]| -> Result<(), String> {
            validate_capture_for_sync(&self.browser, cookies, sync_started_ms, now_epoch_ms())
        };
        if let Some(script) = self.browser.initialization_script.as_deref() {
            self.backend.eval_script(script)?;
            let timeout_ms = if requires_capture(&self.browser) {
                CAPTURE_SYNC_TIMEOUT_MS
            } else {
                BROWSER_SYNC_TIMEOUT_MS
            };
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            loop {
                let cookies = self.read_browser_cookies()?;
                let missing = missing_required_cookies(&cookies, &self.browser);
                if !cookies.is_empty() && missing.is_empty() && capture_status(&cookies).is_ok() {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
            }
        }
        let cookies = self.read_browser_cookies()?;
        if cookies.is_empty() {
            return Err("未读取到允许域名的 Cookie，请确认已完成登录".into());
        }
        let missing = missing_required_cookies(&cookies, &self.browser);
        if !missing.is_empty() {
            return Err(format!(
                "登录会话未完整，缺少必要 Cookie：{}。请在登录窗口中确认账号已登录、等待页面加载完成后再次获取登录会话",
                missing.join("、")
            ));
        }
        if let Err(reason) = capture_status(&cookies) {
            return Err(format!(
                "浏览器临时会话凭据尚未刷新完成：{reason}。请等待页面完全加载后重试"
            ));
        }
        Ok(cookies)
    }
}

impl Drop for BrowserLoginSession {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn silent_refresh(
    plugin_id: &str,
    provider_id: &str,
    data_dir: PathBuf,
    browser: &PluginBrowserSessionManifest,
) -> Result<(usize, Value), String> {
    let sync_started_ms = now_epoch_ms();
    let session = BrowserLoginSession::open_with_visibility(
        plugin_id,
        provider_id,
        data_dir,
        browser.clone(),
        false,
        None,
    )?;
    session.backend.wait_ready(Duration::from_millis(SILENT_READY_TIMEOUT_MS))?;
    let existing = session.read_browser_cookies()?;
    let cookies = if !existing.is_empty()
        && missing_required_cookies(&existing, browser).is_empty()
        && validate_capture_for_sync(browser, &existing, sync_started_ms, now_epoch_ms()).is_ok()
    {
        existing
    } else {
        session.capture_browser_session_cookie_list()?
    };
    session.close();
    let cookie_count = cookies.len();
    Ok((
        cookie_count,
        json!({ "cookies": cookies, "capturedAtMs": now_epoch_ms() }),
    ))
}

fn clear_profile_data_after_close(data_dir: &Path) -> Result<(), String> {
    // WebView2 子进程退出时可能短暂占用目录句柄，仅对普通删除失败做短暂退避，符号链接校验拒绝立即返回。
    #[cfg(windows)]
    {
        reject_symlink_in_path(data_dir)?;
        let deadline = Instant::now() + Duration::from_millis(1_500);
        loop {
            match clear_profile_data(data_dir) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if err.contains("符号链接") || Instant::now() >= deadline {
                        return Err(err);
                    }
                    std::thread::sleep(Duration::from_millis(120));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        clear_profile_data(data_dir)
    }
}

struct OpenParams {
    plugin_id: String,
    provider_id: String,
    data_dir: PathBuf,
    title: String,
    login_url: String,
    allowed_hosts: Vec<String>,
    user_agent: Option<String>,
    init_script: Option<String>,
    visible: bool,
    on_closed: OnClosedHook,
}

#[cfg(windows)]
use windows_impl::PlatformSession;
#[cfg(target_os = "macos")]
use macos_impl::PlatformSession;
#[cfg(not(any(windows, target_os = "macos")))]
use unsupported_impl::PlatformSession;

#[cfg(windows)]
mod windows_impl {
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc, Mutex, OnceLock};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use serde_json::{json, Value};
    use url::Url;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
        ICoreWebView2Cookie, ICoreWebView2CookieList, ICoreWebView2Environment,
        ICoreWebView2EnvironmentOptions, ICoreWebView2Profile2, ICoreWebView2Settings2,
        ICoreWebView2_13, ICoreWebView2_2, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
        COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY,
    };
    use webview2_com::{
        take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
        ClearBrowsingDataCompletedHandler, CoreWebView2EnvironmentOptions,
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler,
        GetCookiesCompletedHandler, NavigationCompletedEventHandler,
        NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    };
    use windows::core::{w, Interface, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        GetLastError, BOOL, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
        S_FALSE, S_OK, WPARAM,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::WinRT::EventRegistrationToken;
    use windows::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GetClientRect, GetMessageW, IsIconic, LoadCursorW, PostMessageW, PostQuitMessage,
        RegisterClassW, SetForegroundWindow, ShowWindow, TranslateMessage, CW_USEDEFAULT,
        GWLP_USERDATA, HMENU, IDC_ARROW, MSG, SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE, WM_APP,
        WM_CLOSE, WM_DESTROY, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };

    use super::{
        dedup_cookies, is_navigation_allowed, reject_symlink_in_path, OnClosedHook, OpenParams,
        CLOSED_WINDOW_ERROR,
    };

    const WINDOW_CLASS_NAME: PCWSTR = w!("SayItPluginLoginWindow");
    const WM_APP_CMD: u32 = WM_APP + 1;
    const INIT_TIMEOUT: Duration = Duration::from_secs(30);
    const CMD_TIMEOUT: Duration = Duration::from_secs(15);
    const WINDOW_CLIENT_WIDTH: i32 = 1200;
    const WINDOW_CLIENT_HEIGHT: i32 = 860;

    pub(super) enum StaCommand {
        Focus {
            reply: mpsc::Sender<Result<(), String>>,
        },
        WaitReady {
            reply: mpsc::Sender<Result<(), String>>,
        },
        EvalScript {
            script: String,
            reply: mpsc::Sender<Result<(), String>>,
        },
        GetCookies {
            urls: Vec<String>,
            reply: mpsc::Sender<Result<Vec<Value>, String>>,
        },
        ClearBrowsingData {
            reply: mpsc::Sender<Result<(), String>>,
        },
        Close,
    }

    fn fail_command(cmd: StaCommand, message: &str) {
        match cmd {
            StaCommand::Focus { reply }
            | StaCommand::WaitReady { reply }
            | StaCommand::EvalScript { reply, .. }
            | StaCommand::ClearBrowsingData { reply } => {
                let _ = reply.send(Err(message.to_owned()));
            }
            StaCommand::GetCookies { reply, .. } => {
                let _ = reply.send(Err(message.to_owned()));
            }
            StaCommand::Close => {}
        }
    }

    struct ComGuard {
        initialized: bool,
    }

    impl ComGuard {
        fn init_sta() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self { initialized: true })
            } else {
                Err(format!(
                    "初始化 Windows COM STA 失败：{}",
                    windows::core::Error::from(hr)
                ))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.initialized {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    struct StaState {
        hwnd: HWND,
        hwnd_raw: Arc<AtomicUsize>,
        visible: bool,
        login_url: String,
        allowed_hosts: Vec<String>,
        user_agent: Option<String>,
        init_script: Option<String>,
        environment: Option<ICoreWebView2Environment>,
        controller: Option<ICoreWebView2Controller>,
        webview: Option<ICoreWebView2>,
        cmd_rx: mpsc::Receiver<StaCommand>,
        closed: Arc<AtomicBool>,
        on_closed: OnClosedHook,
        init_tx: Option<mpsc::Sender<Result<(), String>>>,
        nav_completed: bool,
        ready_waiters: Vec<mpsc::Sender<Result<(), String>>>,
    }

    pub struct PlatformSession {
        hwnd_raw: Arc<AtomicUsize>,
        cmd_tx: Mutex<mpsc::Sender<StaCommand>>,
        closed: Arc<AtomicBool>,
        on_closed: OnClosedHook,
        thread: Mutex<Option<JoinHandle<()>>>,
    }

    impl PlatformSession {
        pub fn open(params: OpenParams) -> Result<Self, String> {
            reject_symlink_in_path(&params.data_dir)?;
            std::fs::create_dir_all(&params.data_dir)
                .map_err(|err| format!("创建插件登录数据目录失败：{err}"))?;

            let (cmd_tx, cmd_rx) = mpsc::channel::<StaCommand>();
            let (hwnd_tx, hwnd_rx) = mpsc::channel::<Result<(), String>>();
            let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
            let closed = Arc::new(AtomicBool::new(false));
            let closed_thread = Arc::clone(&closed);
            let hwnd_raw = Arc::new(AtomicUsize::new(0));
            let hwnd_raw_thread = Arc::clone(&hwnd_raw);
            let on_closed = params.on_closed.clone();

            let suffix = sanitize_thread_suffix(if params.provider_id.trim().is_empty() {
                &params.plugin_id
            } else {
                &params.provider_id
            });
            let thread_name = format!("sayit-login-{suffix}");
            let thread = std::thread::Builder::new()
                .name(thread_name)
                .spawn(move || {
                    run_sta_thread(
                        params,
                        cmd_rx,
                        hwnd_tx,
                        init_tx,
                        closed_thread,
                        hwnd_raw_thread,
                    );
                })
                .map_err(|err| format!("启动插件登录窗口线程失败：{err}"))?;

            match hwnd_rx.recv_timeout(INIT_TIMEOUT) {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    on_closed.disarm();
                    let _ = thread.join();
                    return Err(err);
                }
                Err(_) => {
                    on_closed.disarm();
                    closed.store(true, Ordering::SeqCst);
                    drop(hwnd_rx);
                    let _ = cmd_tx.send(StaCommand::Close);
                    let raw = hwnd_raw.load(Ordering::SeqCst);
                    if raw != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(raw as *mut core::ffi::c_void),
                                WM_APP_CMD,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                    let _ = thread.join();
                    return Err("创建插件登录窗口超时".into());
                }
            }

            let session = Self {
                hwnd_raw,
                cmd_tx: Mutex::new(cmd_tx),
                closed,
                on_closed,
                thread: Mutex::new(Some(thread)),
            };

            match init_rx.recv_timeout(INIT_TIMEOUT) {
                Ok(Ok(())) => Ok(session),
                Ok(Err(err)) => {
                    session.on_closed.disarm();
                    session.close();
                    Err(err)
                }
                Err(_) => {
                    session.on_closed.disarm();
                    session.close();
                    Err("初始化 WebView2 登录环境超时".into())
                }
            }
        }

        pub fn focus(&self) -> Result<(), String> {
            self.send_and_wait(CMD_TIMEOUT, |reply| StaCommand::Focus { reply })
        }

        pub fn wait_ready(&self, timeout: Duration) -> Result<(), String> {
            if self.closed.load(Ordering::Acquire) {
                return Err(CLOSED_WINDOW_ERROR.into());
            }
            let (reply_tx, reply_rx) = mpsc::channel();
            self.post_command(StaCommand::WaitReady { reply: reply_tx })?;
            match reply_rx.recv_timeout(timeout) {
                Ok(result) => result,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.closed.load(Ordering::Acquire) {
                        Err(CLOSED_WINDOW_ERROR.into())
                    } else {
                        // 超时后不中断静默续期，由后续 Cookie 校验决定是否有效。
                        Ok(())
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(CLOSED_WINDOW_ERROR.into()),
            }
        }

        pub fn eval_script(&self, script: &str) -> Result<(), String> {
            let owned = script.to_owned();
            self.send_and_wait(CMD_TIMEOUT, |reply| StaCommand::EvalScript {
                script: owned,
                reply,
            })
        }

        pub fn get_cookies(&self, urls: &[String]) -> Result<Vec<Value>, String> {
            let owned = urls.to_vec();
            self.send_and_wait(CMD_TIMEOUT, |reply| StaCommand::GetCookies {
                urls: owned,
                reply,
            })
        }

        pub fn clear_browsing_data(&self) -> Result<(), String> {
            self.send_and_wait(CMD_TIMEOUT, |reply| StaCommand::ClearBrowsingData { reply })
        }

        pub fn close(&self) {
            self.closed.store(true, Ordering::SeqCst);
            if let Ok(tx) = self.cmd_tx.lock() {
                let _ = tx.send(StaCommand::Close);
            }
            let raw = self.hwnd_raw.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        HWND(raw as *mut core::ffi::c_void),
                        WM_APP_CMD,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            if let Ok(mut guard) = self.thread.lock() {
                if let Some(handle) = guard.take() {
                    if handle.thread().id() != std::thread::current().id() {
                        let _ = handle.join();
                    }
                }
            }
        }

        fn post_command(&self, cmd: StaCommand) -> Result<(), String> {
            if self.closed.load(Ordering::Acquire) || self.hwnd_raw.load(Ordering::Acquire) == 0 {
                return Err(CLOSED_WINDOW_ERROR.into());
            }
            {
                let tx = self
                    .cmd_tx
                    .lock()
                    .map_err(|_| "插件登录窗口命令队列锁失败".to_string())?;
                tx.send(cmd).map_err(|_| CLOSED_WINDOW_ERROR.to_string())?;
            }
            let raw = self.hwnd_raw.load(Ordering::Acquire);
            if raw == 0 {
                return Err(CLOSED_WINDOW_ERROR.into());
            }
            let posted = unsafe {
                PostMessageW(
                    HWND(raw as *mut core::ffi::c_void),
                    WM_APP_CMD,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
            if posted.is_err() {
                return Err(CLOSED_WINDOW_ERROR.into());
            }
            Ok(())
        }

        fn send_and_wait<T>(
            &self,
            timeout: Duration,
            make_cmd: impl FnOnce(mpsc::Sender<Result<T, String>>) -> StaCommand,
        ) -> Result<T, String> {
            let (reply_tx, reply_rx) = mpsc::channel();
            self.post_command(make_cmd(reply_tx))?;
            match reply_rx.recv_timeout(timeout) {
                Ok(result) => result,
                Err(mpsc::RecvTimeoutError::Timeout) => Err("操作插件登录窗口超时".into()),
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(CLOSED_WINDOW_ERROR.into()),
            }
        }
    }

    fn sanitize_thread_suffix(raw: &str) -> String {
        let cleaned: String = raw
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
            .take(24)
            .collect();
        if cleaned.is_empty() {
            "plugin".into()
        } else {
            cleaned
        }
    }

    fn to_wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn os_str_to_wide_null(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn ensure_window_class_registered() -> Result<(), String> {
        static CLASS_REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
        CLASS_REGISTERED
            .get_or_init(|| {
                let cursor = unsafe { LoadCursorW(HINSTANCE::default(), IDC_ARROW) }.unwrap_or_default();
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(login_window_proc),
                    hCursor: cursor,
                    lpszClassName: WINDOW_CLASS_NAME,
                    ..Default::default()
                };
                let atom = unsafe { RegisterClassW(&wc) };
                if atom == 0 && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(format!(
                        "注册插件登录窗口类失败：{}",
                        windows::core::Error::from_win32()
                    ));
                }
                Ok(())
            })
            .clone()
    }

    fn run_sta_thread(
        params: OpenParams,
        cmd_rx: mpsc::Receiver<StaCommand>,
        hwnd_tx: mpsc::Sender<Result<(), String>>,
        init_tx: mpsc::Sender<Result<(), String>>,
        closed: Arc<AtomicBool>,
        hwnd_raw: Arc<AtomicUsize>,
    ) {
        let on_closed = params.on_closed;
        let _com = match ComGuard::init_sta() {
            Ok(guard) => guard,
            Err(err) => {
                closed.store(true, Ordering::Release);
                let _ = hwnd_tx.send(Err(err));
                return;
            }
        };

        if let Err(err) = ensure_window_class_registered() {
            closed.store(true, Ordering::Release);
            let _ = hwnd_tx.send(Err(err));
            return;
        }

        if closed.load(Ordering::Acquire) {
            return;
        }

        let mut window_rect = RECT {
            left: 0,
            top: 0,
            right: WINDOW_CLIENT_WIDTH,
            bottom: WINDOW_CLIENT_HEIGHT,
        };
        unsafe {
            let _ = AdjustWindowRectEx(
                &mut window_rect,
                WS_OVERLAPPEDWINDOW,
                false,
                WINDOW_EX_STYLE(0),
            );
        }
        let outer_width = (window_rect.right - window_rect.left).max(WINDOW_CLIENT_WIDTH);
        let outer_height = (window_rect.bottom - window_rect.top).max(WINDOW_CLIENT_HEIGHT);
        let title_wide = to_wide_null(&params.title);

        let hwnd = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WINDOW_CLASS_NAME,
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                outer_width,
                outer_height,
                HWND::default(),
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
        } {
            Ok(hwnd) => hwnd,
            Err(err) => {
                closed.store(true, Ordering::Release);
                let _ = hwnd_tx.send(Err(format!("创建插件登录窗口失败：{err}")));
                return;
            }
        };

        let sta_state = Rc::new(RefCell::new(StaState {
            hwnd,
            hwnd_raw: Arc::clone(&hwnd_raw),
            visible: params.visible,
            login_url: params.login_url,
            allowed_hosts: params.allowed_hosts,
            user_agent: params.user_agent,
            init_script: params.init_script,
            environment: None,
            controller: None,
            webview: None,
            cmd_rx,
            closed: Arc::clone(&closed),
            on_closed,
            init_tx: Some(init_tx),
            nav_completed: false,
            ready_waiters: Vec::new(),
        }));

        let raw_state_ptr = Rc::into_raw(Rc::clone(&sta_state));
        unsafe {
            set_window_userdata(hwnd, raw_state_ptr as isize);
        }

        if closed.load(Ordering::SeqCst) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            finalize_sta_thread(&sta_state);
            return;
        }

        if params.visible {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
            }
        }

        hwnd_raw.store(hwnd.0 as usize, Ordering::SeqCst);
        if hwnd_tx.send(Ok(())).is_err() || closed.load(Ordering::SeqCst) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            finalize_sta_thread(&sta_state);
            return;
        }

        start_webview2_initialization(&sta_state, &params.data_dir);

        let mut msg = MSG::default();
        loop {
            let status = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0).0 };
            if status <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        finalize_sta_thread(&sta_state);
    }

    fn finalize_sta_thread(sta_state: &Rc<RefCell<StaState>>) {
        // 若未经过 WM_DESTROY 就退出，兜底回收 GWLP_USERDATA 持有的 Rc 与 COM 对象。
        let current_hwnd = sta_state.borrow().hwnd;
        if !current_hwnd.0.is_null() {
            let leftover = unsafe { set_window_userdata(current_hwnd, 0) };
            if leftover != 0 {
                unsafe {
                    let _ = Rc::from_raw(leftover as *const RefCell<StaState>);
                }
            }
        }
        cleanup_sta_state(sta_state);
    }

    fn start_webview2_initialization(
        sta_state: &Rc<RefCell<StaState>>,
        data_dir: &std::path::Path,
    ) {
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
        }
        let options_iface: ICoreWebView2EnvironmentOptions = options.into();
        let data_dir_wide = os_str_to_wide_null(data_dir.as_os_str());
        let state_env = Rc::clone(sta_state);

        let env_handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |res, env_opt| {
                let (is_closed, hwnd) = {
                    let st = state_env.borrow();
                    (st.closed.load(Ordering::Acquire), st.hwnd)
                };
                if is_closed {
                    if !hwnd.0.is_null() {
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                    return Ok(());
                }
                if let Err(err) = res {
                    finish_startup_with_error(
                        &state_env,
                        format!(
                            "初始化 WebView2 登录环境失败：{err}（请确认已安装 Microsoft Edge WebView2 Runtime）"
                        ),
                    );
                    return Ok(());
                }
                let Some(environment) = env_opt else {
                    finish_startup_with_error(&state_env, "WebView2 未返回环境实例".into());
                    return Ok(());
                };
                let hwnd = {
                    let mut st = state_env.borrow_mut();
                    st.environment = Some(environment.clone());
                    st.hwnd
                };

                let state_ctrl = Rc::clone(&state_env);
                let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |ctrl_res, ctrl_opt| {
                        on_controller_created(&state_ctrl, ctrl_res, ctrl_opt);
                        Ok(())
                    },
                ));
                if let Err(err) = unsafe { environment.CreateCoreWebView2Controller(hwnd, &ctrl_handler) } {
                    finish_startup_with_error(
                        &state_env,
                        format!("创建 WebView2 控制器失败：{err}"),
                    );
                }
                Ok(())
            }));

        if let Err(err) = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(data_dir_wide.as_ptr()),
                &options_iface,
                &env_handler,
            )
        } {
            finish_startup_with_error(
                sta_state,
                format!(
                    "启动 WebView2 登录环境失败：{err}（请确认已安装 Microsoft Edge WebView2 Runtime）"
                ),
            );
        }
    }

    fn on_controller_created(
        state: &Rc<RefCell<StaState>>,
        ctrl_res: windows::core::Result<()>,
        ctrl_opt: Option<ICoreWebView2Controller>,
    ) {
        let (is_closed, hwnd) = {
            let st = state.borrow();
            (st.closed.load(Ordering::Acquire), st.hwnd)
        };
        if is_closed {
            if let Some(ctrl) = ctrl_opt {
                unsafe {
                    let _ = ctrl.Close();
                }
            }
            if !hwnd.0.is_null() {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            return;
        }
        if let Err(err) = ctrl_res {
            finish_startup_with_error(state, format!("初始化 WebView2 控制器失败：{err}"));
            return;
        }
        let Some(controller) = ctrl_opt else {
            finish_startup_with_error(state, "WebView2 未返回控制器实例".into());
            return;
        };

        let webview = match unsafe { controller.CoreWebView2() } {
            Ok(wv) => wv,
            Err(err) => {
                unsafe {
                    let _ = controller.Close();
                }
                finish_startup_with_error(state, format!("获取 CoreWebView2 失败：{err}"));
                return;
            }
        };

        let (hwnd, visible, allowed_hosts, user_agent, init_script) = {
            let mut st = state.borrow_mut();
            st.controller = Some(controller.clone());
            st.webview = Some(webview.clone());
            (
                st.hwnd,
                st.visible,
                st.allowed_hosts.clone(),
                st.user_agent.clone(),
                st.init_script.clone(),
            )
        };

        let mut client_rect = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut client_rect);
            let _ = controller.SetBounds(client_rect);
            let _ = controller.SetIsVisible(visible);
        }

        if let Some(ua) = user_agent.as_deref().filter(|s| !s.is_empty()) {
            if let Ok(settings) = unsafe { webview.Settings() } {
                if let Ok(settings2) = settings.cast::<ICoreWebView2Settings2>() {
                    let wide_ua = to_wide_null(ua);
                    let _ = unsafe { settings2.SetUserAgent(PCWSTR(wide_ua.as_ptr())) };
                }
            }
        }

        // 主文档导航白名单拦截：仅放行 about:blank 与允许域名（含同主域 OAuth/SSO 子域）的 HTTPS。
        let allowed_for_nav = allowed_hosts.clone();
        let nav_start_handler = NavigationStartingEventHandler::create(Box::new(
            move |_sender, args_opt| {
                let Some(args) = args_opt else {
                    return Ok(());
                };
                let mut uri_raw = PWSTR::null();
                if unsafe { args.Uri(&mut uri_raw) }.is_err() {
                    let _ = unsafe { args.SetCancel(true) };
                    return Ok(());
                }
                let uri = take_pwstr(uri_raw);
                let allowed = Url::parse(&uri)
                    .ok()
                    .is_some_and(|url| is_navigation_allowed(&url, &allowed_for_nav));
                if !allowed {
                    let _ = unsafe { args.SetCancel(true) };
                }
                Ok(())
            },
        ));
        let mut nav_start_token = EventRegistrationToken::default();
        if let Err(err) = unsafe { webview.add_NavigationStarting(&nav_start_handler, &mut nav_start_token) } {
            finish_startup_with_error(state, format!("注册 WebView2 导航白名单失败：{err}"));
            return;
        }

        // target="_blank" / window.open 弹窗：若目标在白名单内则在当前窗口打开，否则拦截。
        let allowed_for_popup = allowed_hosts;
        let new_window_handler = NewWindowRequestedEventHandler::create(Box::new(
            move |sender_opt, args_opt| {
                let Some(args) = args_opt else {
                    return Ok(());
                };
                let _ = unsafe { args.SetHandled(true) };
                let mut uri_raw = PWSTR::null();
                if unsafe { args.Uri(&mut uri_raw) }.is_err() {
                    return Ok(());
                }
                let uri = take_pwstr(uri_raw);
                if Url::parse(&uri)
                    .ok()
                    .is_some_and(|url| is_navigation_allowed(&url, &allowed_for_popup))
                {
                    if let Some(sender) = sender_opt {
                        let wide = to_wide_null(&uri);
                        let _ = unsafe { sender.Navigate(PCWSTR(wide.as_ptr())) };
                    }
                }
                Ok(())
            },
        ));
        let mut new_window_token = EventRegistrationToken::default();
        let _ = unsafe { webview.add_NewWindowRequested(&new_window_handler, &mut new_window_token) };

        let state_nav_done = Rc::clone(state);
        let nav_done_handler = NavigationCompletedEventHandler::create(Box::new(
            move |_sender, _args| {
                let waiters = {
                    let mut st = state_nav_done.borrow_mut();
                    st.nav_completed = true;
                    std::mem::take(&mut st.ready_waiters)
                };
                for tx in waiters {
                    let _ = tx.send(Ok(()));
                }
                Ok(())
            },
        ));
        let mut nav_done_token = EventRegistrationToken::default();
        let _ = unsafe { webview.add_NavigationCompleted(&nav_done_handler, &mut nav_done_token) };

        if let Some(script) = init_script.filter(|s| !s.is_empty()) {
            let wide_script = to_wide_null(&script);
            let state_script = Rc::clone(state);
            let webview_script = webview.clone();
            let script_handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(
                Box::new(move |res, _script_id| {
                    let (is_closed, hwnd) = {
                        let st = state_script.borrow();
                        (st.closed.load(Ordering::Acquire), st.hwnd)
                    };
                    if is_closed {
                        if !hwnd.0.is_null() {
                            unsafe {
                                let _ = DestroyWindow(hwnd);
                            }
                        }
                        return Ok(());
                    }
                    if let Err(err) = res {
                        finish_startup_with_error(
                            &state_script,
                            format!("注册插件登录初始化脚本失败：{err}"),
                        );
                        return Ok(());
                    }
                    navigate_and_mark_ready(&state_script, &webview_script);
                    Ok(())
                }),
            );
            if let Err(err) = unsafe {
                webview.AddScriptToExecuteOnDocumentCreated(
                    PCWSTR(wide_script.as_ptr()),
                    &script_handler,
                )
            } {
                finish_startup_with_error(
                    state,
                    format!("调用插件登录初始化脚本注册失败：{err}"),
                );
            }
        } else {
            navigate_and_mark_ready(state, &webview);
        }
    }

    fn navigate_and_mark_ready(state: &Rc<RefCell<StaState>>, webview: &ICoreWebView2) {
        let (login_url, hwnd, visible, init_tx) = {
            let mut st = state.borrow_mut();
            (st.login_url.clone(), st.hwnd, st.visible, st.init_tx.take())
        };
        let wide_url = to_wide_null(&login_url);
        if let Err(err) = unsafe { webview.Navigate(PCWSTR(wide_url.as_ptr())) } {
            if let Some(tx) = init_tx {
                let _ = tx.send(Err(format!("导航到插件登录页失败：{err}")));
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        }
        if let Some(tx) = init_tx {
            let _ = tx.send(Ok(()));
        }
        if visible {
            let controller = state.borrow().controller.clone();
            if let Some(ctrl) = controller {
                unsafe {
                    let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            }
        }
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP_CMD, WPARAM(0), LPARAM(0));
        }
    }

    fn finish_startup_with_error(state: &Rc<RefCell<StaState>>, message: String) {
        let (hwnd, init_tx) = {
            let mut st = state.borrow_mut();
            (st.hwnd, st.init_tx.take())
        };
        if let Some(tx) = init_tx {
            let _ = tx.send(Err(message));
        }
        if !hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    fn cleanup_sta_state(state: &Rc<RefCell<StaState>>) {
        let (controller, init_tx, waiters, on_closed) = {
            let mut st = state.borrow_mut();
            st.closed.store(true, Ordering::Release);
            st.hwnd_raw.store(0, Ordering::Release);
            st.hwnd = HWND::default();
            let controller = st.controller.take();
            st.webview = None;
            st.environment = None;
            let init_tx = st.init_tx.take();
            let waiters = std::mem::take(&mut st.ready_waiters);
            while let Ok(cmd) = st.cmd_rx.try_recv() {
                fail_command(cmd, CLOSED_WINDOW_ERROR);
            }
            let on_closed = st.on_closed.clone();
            (controller, init_tx, waiters, on_closed)
        };
        if let Some(ctrl) = controller {
            unsafe {
                let _ = ctrl.Close();
            }
        }
        if let Some(tx) = init_tx {
            let _ = tx.send(Err("登录窗口在初始化完成前被关闭".into()));
        }
        for tx in waiters {
            let _ = tx.send(Err(CLOSED_WINDOW_ERROR.into()));
        }
        on_closed.fire();
    }

    pub(super) fn process_drained_commands(
        commands: Vec<StaCommand>,
        closed: &AtomicBool,
        mut on_close: impl FnMut(),
        mut on_active: impl FnMut(StaCommand),
    ) {
        let mut iter = commands.into_iter();
        while let Some(cmd) = iter.next() {
            // StaCommand::Close 必须在 closed 判定之前处理：PlatformSession::close 会先将
            // closed 置为 true 再投递 Close，否则窗口无法销毁、STA 消息循环永久阻塞。
            if matches!(cmd, StaCommand::Close) {
                on_close();
                for remaining in iter {
                    fail_command(remaining, CLOSED_WINDOW_ERROR);
                }
                break;
            }
            if closed.load(Ordering::Acquire) {
                fail_command(cmd, CLOSED_WINDOW_ERROR);
                continue;
            }
            on_active(cmd);
        }
    }

    fn drain_and_handle_commands(state: &Rc<RefCell<StaState>>) {
        let (commands, closed) = {
            let st = state.borrow();
            let mut out = Vec::new();
            while let Ok(cmd) = st.cmd_rx.try_recv() {
                out.push(cmd);
            }
            (out, Arc::clone(&st.closed))
        };

        process_drained_commands(
            commands,
            &closed,
            || {
                let hwnd = state.borrow().hwnd;
                if !hwnd.0.is_null() {
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            },
            |cmd| {
                let (hwnd, controller, webview) = {
                    let st = state.borrow();
                    (st.hwnd, st.controller.clone(), st.webview.clone())
                };
                handle_active_command(state, hwnd, controller, webview, cmd);
            },
        );
    }

    fn handle_active_command(
        state: &Rc<RefCell<StaState>>,
        hwnd: HWND,
        controller: Option<ICoreWebView2Controller>,
        webview: Option<ICoreWebView2>,
        cmd: StaCommand,
    ) {
        match cmd {
            StaCommand::Close => unreachable!("Close 已在 process_drained_commands 前置处理"),
            StaCommand::Focus { reply } => {
                unsafe {
                    let show_cmd = if IsIconic(hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    };
                    let _ = ShowWindow(hwnd, show_cmd);
                    let _ = SetForegroundWindow(hwnd);
                }
                if let Some(ctrl) = controller {
                    unsafe {
                        let _ = ctrl.SetIsVisible(true);
                        let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    }
                }
                let _ = reply.send(Ok(()));
            }
            StaCommand::WaitReady { reply } => {
                let mut reply_opt = Some(reply);
                let ready = {
                    let mut st = state.borrow_mut();
                    if st.nav_completed {
                        true
                    } else {
                        if let Some(tx) = reply_opt.take() {
                            st.ready_waiters.push(tx);
                        }
                        false
                    }
                };
                if ready {
                    if let Some(tx) = reply_opt {
                        let _ = tx.send(Ok(()));
                    }
                }
            }
            StaCommand::EvalScript { script, reply } => {
                let Some(wv) = webview else {
                    let _ = reply.send(Err("登录窗口尚未初始化完成".into()));
                    return;
                };
                let wide = to_wide_null(&script);
                let reply_cb = reply.clone();
                let handler = ExecuteScriptCompletedHandler::create(Box::new(
                    move |res, _result| {
                        let _ = reply_cb
                            .send(res.map_err(|err| format!("执行登录页脚本失败：{err}")));
                        Ok(())
                    },
                ));
                if let Err(err) = unsafe { wv.ExecuteScript(PCWSTR(wide.as_ptr()), &handler) } {
                    let _ = reply.send(Err(format!("调用登录页脚本失败：{err}")));
                }
            }
            StaCommand::GetCookies { urls, reply } => {
                let Some(wv) = webview else {
                    let _ = reply.send(Err("登录窗口尚未初始化完成".into()));
                    return;
                };
                handle_get_cookies(&wv, urls, reply);
            }
            StaCommand::ClearBrowsingData { reply } => {
                let Some(wv) = webview else {
                    let _ = reply.send(Ok(()));
                    return;
                };
                handle_clear_browsing_data(&wv, reply);
            }
        }
    }

    fn handle_get_cookies(
        webview: &ICoreWebView2,
        urls: Vec<String>,
        reply: mpsc::Sender<Result<Vec<Value>, String>>,
    ) {
        let wv2 = match webview.cast::<ICoreWebView2_2>() {
            Ok(v) => v,
            Err(err) => {
                let _ = reply.send(Err(format!("获取 WebView2 Cookie 接口失败：{err}")));
                return;
            }
        };
        let cookie_manager = match unsafe { wv2.CookieManager() } {
            Ok(cm) => cm,
            Err(err) => {
                let _ = reply.send(Err(format!("获取 WebView2 CookieManager 失败：{err}")));
                return;
            }
        };
        if urls.is_empty() {
            let _ = reply.send(Ok(Vec::new()));
            return;
        }

        struct CookieBatch {
            remaining: usize,
            cookies: Vec<Value>,
            error: Option<String>,
            reply: Option<mpsc::Sender<Result<Vec<Value>, String>>>,
        }

        let batch = Rc::new(RefCell::new(CookieBatch {
            remaining: urls.len(),
            cookies: Vec::new(),
            error: None,
            reply: Some(reply),
        }));

        for raw_url in urls {
            let wide = to_wide_null(&raw_url);
            let batch_cb = Rc::clone(&batch);
            let handler = GetCookiesCompletedHandler::create(Box::new(move |res, list_opt| {
                let mut st = batch_cb.borrow_mut();
                match res {
                    Ok(()) => {
                        if let Some(list) = list_opt {
                            match unsafe { read_cookie_list(&list) } {
                                Ok(mut items) => st.cookies.append(&mut items),
                                Err(err) => {
                                    if st.error.is_none() {
                                        st.error = Some(err);
                                    }
                                }
                            }
                        }
                    }
                    Err(err) => {
                        if st.error.is_none() {
                            st.error = Some(format!("读取 WebView2 Cookie 失败：{err}"));
                        }
                    }
                }
                st.remaining = st.remaining.saturating_sub(1);
                if st.remaining == 0 {
                    if let Some(tx) = st.reply.take() {
                        if let Some(err) = st.error.take() {
                            let _ = tx.send(Err(err));
                        } else {
                            let deduped = dedup_cookies(std::mem::take(&mut st.cookies));
                            let _ = tx.send(Ok(deduped));
                        }
                    }
                }
                Ok(())
            }));

            if let Err(err) = unsafe { cookie_manager.GetCookies(PCWSTR(wide.as_ptr()), &handler) } {
                let mut st = batch.borrow_mut();
                if st.error.is_none() {
                    st.error = Some(format!("请求 WebView2 Cookie 失败：{err}"));
                }
                st.remaining = st.remaining.saturating_sub(1);
                if st.remaining == 0 {
                    if let Some(tx) = st.reply.take() {
                        let msg = st
                            .error
                            .take()
                            .unwrap_or_else(|| "请求 WebView2 Cookie 失败".into());
                        let _ = tx.send(Err(msg));
                    }
                }
            }
        }
    }

    unsafe fn read_cookie_list(list: &ICoreWebView2CookieList) -> Result<Vec<Value>, String> {
        let mut count = 0u32;
        list.Count(&mut count)
            .map_err(|err| format!("读取 Cookie 数量失败：{err}"))?;
        let mut items = Vec::with_capacity(count as usize);
        for index in 0..count {
            let cookie = list
                .GetValueAtIndex(index)
                .map_err(|err| format!("读取 Cookie 项失败：{err}"))?;
            items.push(read_cookie_item(&cookie)?);
        }
        Ok(items)
    }

    unsafe fn read_cookie_item(cookie: &ICoreWebView2Cookie) -> Result<Value, String> {
        let mut name_raw = PWSTR::null();
        cookie
            .Name(&mut name_raw)
            .map_err(|err| format!("读取 Cookie 名称失败：{err}"))?;
        let name = take_pwstr(name_raw);

        let mut value_raw = PWSTR::null();
        cookie
            .Value(&mut value_raw)
            .map_err(|err| format!("读取 Cookie 值失败：{err}"))?;
        let value = take_pwstr(value_raw);

        let mut domain_raw = PWSTR::null();
        cookie
            .Domain(&mut domain_raw)
            .map_err(|err| format!("读取 Cookie 域名失败：{err}"))?;
        let domain = take_pwstr(domain_raw);

        let mut path_raw = PWSTR::null();
        cookie
            .Path(&mut path_raw)
            .map_err(|err| format!("读取 Cookie 路径失败：{err}"))?;
        let path = take_pwstr(path_raw);
        let path = if path.is_empty() {
            "/".to_string()
        } else {
            path
        };

        let mut http_only = BOOL(0);
        cookie
            .IsHttpOnly(&mut http_only)
            .map_err(|err| format!("读取 Cookie httpOnly 失败：{err}"))?;

        let mut secure = BOOL(0);
        cookie
            .IsSecure(&mut secure)
            .map_err(|err| format!("读取 Cookie secure 失败：{err}"))?;

        Ok(json!({
            "name": name,
            "value": value,
            "domain": domain,
            "path": path,
            "httpOnly": http_only.as_bool(),
            "secure": secure.as_bool(),
        }))
    }

    fn handle_clear_browsing_data(
        webview: &ICoreWebView2,
        reply: mpsc::Sender<Result<(), String>>,
    ) {
        if let Ok(wv13) = webview.cast::<ICoreWebView2_13>() {
            if let Ok(profile) = unsafe { wv13.Profile() } {
                if let Ok(profile2) = profile.cast::<ICoreWebView2Profile2>() {
                    let reply_cb = reply.clone();
                    let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |res| {
                        let _ = reply_cb.send(
                            res.map_err(|err| format!("清除 WebView2 浏览数据失败：{err}")),
                        );
                        Ok(())
                    }));
                    if let Err(err) = unsafe { profile2.ClearBrowsingDataAll(&handler) } {
                        let _ = reply.send(Err(format!("触发 WebView2 清除浏览数据失败：{err}")));
                    }
                    return;
                }
            }
        }
        // 旧版 WebView2 Runtime 不支持 Profile2 时降级清 Cookie，随后由外层关闭窗口并删除 data_dir。
        if let Ok(wv2) = webview.cast::<ICoreWebView2_2>() {
            if let Ok(cm) = unsafe { wv2.CookieManager() } {
                let _ = unsafe { cm.DeleteAllCookies() };
            }
        }
        let _ = reply.send(Ok(()));
    }

    unsafe fn clone_window_state(hwnd: HWND) -> Option<Rc<RefCell<StaState>>> {
        let raw = get_window_userdata(hwnd);
        if raw == 0 {
            return None;
        }
        let ptr = raw as *const RefCell<StaState>;
        Rc::increment_strong_count(ptr);
        Some(Rc::from_raw(ptr))
    }

    unsafe extern "system" fn login_window_proc(
        hwnd: HWND,
        msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_SIZE => {
                if let Some(state_rc) = clone_window_state(hwnd) {
                    let controller = state_rc.borrow().controller.clone();
                    if let Some(ctrl) = controller {
                        let mut rect = RECT::default();
                        if GetClientRect(hwnd, &mut rect).is_ok() {
                            let _ = ctrl.SetBounds(rect);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_APP_CMD => {
                if let Some(state_rc) = clone_window_state(hwnd) {
                    drain_and_handle_commands(&state_rc);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                let prev = set_window_userdata(hwnd, 0);
                if prev != 0 {
                    let state_rc = Rc::from_raw(prev as *const RefCell<StaState>);
                    cleanup_sta_state(&state_rc);
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w_param, l_param),
        }
    }

    #[cfg(target_pointer_width = "64")]
    unsafe fn set_window_userdata(hwnd: HWND, value: isize) -> isize {
        windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(hwnd, GWLP_USERDATA, value)
    }

    #[cfg(target_pointer_width = "32")]
    unsafe fn set_window_userdata(hwnd: HWND, value: isize) -> isize {
        windows::Win32::UI::WindowsAndMessaging::SetWindowLongW(hwnd, GWLP_USERDATA, value as i32)
            as isize
    }

    #[cfg(target_pointer_width = "64")]
    unsafe fn get_window_userdata(hwnd: HWND) -> isize {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
    }

    #[cfg(target_pointer_width = "32")]
    unsafe fn get_window_userdata(hwnd: HWND) -> isize {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(hwnd, GWLP_USERDATA) as isize
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::ptr;
    use std::sync::RwLock;
    use std::time::Duration;

    use serde_json::Value;

    use super::{
        dedup_cookies, plugin_data_store_identifier, OnClosedHook, OpenParams, CLOSED_WINDOW_ERROR,
    };

    extern "C" {
        fn sayit_sdk_mac_free_string(value: *mut c_char);
        fn sayit_sdk_mac_browser_login_open(
            title: *const c_char,
            login_url: *const c_char,
            allowed_hosts_json: *const c_char,
            user_agent: *const c_char,
            init_script: *const c_char,
            data_store_uuid: *const c_char,
            visible: bool,
            on_closed: Option<unsafe extern "C" fn(*mut c_void)>,
            free_ctx: Option<unsafe extern "C" fn(*mut c_void)>,
            on_closed_ctx: *mut c_void,
            out_err: *mut *mut c_char,
        ) -> *mut c_void;
        fn sayit_sdk_mac_browser_login_focus(handle: *mut c_void);
        fn sayit_sdk_mac_browser_login_wait_ready(
            handle: *mut c_void,
            timeout_ms: u64,
            out_err: *mut *mut c_char,
        ) -> bool;
        fn sayit_sdk_mac_browser_login_eval(
            handle: *mut c_void,
            script: *const c_char,
            out_err: *mut *mut c_char,
        ) -> bool;
        fn sayit_sdk_mac_browser_login_get_cookies_json(
            handle: *mut c_void,
            allowed_urls_json: *const c_char,
            out_err: *mut *mut c_char,
        ) -> *mut c_char;
        fn sayit_sdk_mac_browser_login_clear_data(
            handle: *mut c_void,
            out_err: *mut *mut c_char,
        ) -> bool;
        fn sayit_sdk_mac_browser_login_close(handle: *mut c_void);
        fn sayit_sdk_mac_browser_login_remove_data_store(
            data_store_uuid: *const c_char,
            out_err: *mut *mut c_char,
        ) -> bool;
    }

    pub(super) fn remove_data_store(identifier: &str) -> Result<(), String> {
        let uuid_c = to_cstring(identifier, "独立数据存储标识")?;
        let mut out_err: *mut c_char = ptr::null_mut();
        let ok = unsafe {
            sayit_sdk_mac_browser_login_remove_data_store(uuid_c.as_ptr(), &mut out_err)
        };
        let err_msg = take_mac_string(out_err);
        if ok {
            Ok(())
        } else {
            Err(err_msg.unwrap_or_else(|| "删除 macOS 插件独立浏览数据存储失败".into()))
        }
    }

    unsafe extern "C" fn mac_on_closed_trampoline(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let hook = &*(ctx as *const OnClosedHook);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            hook.fire();
        }));
    }

    unsafe extern "C" fn mac_free_ctx_trampoline(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drop(Box::from_raw(ctx as *mut OnClosedHook));
        }));
    }

    pub struct PlatformSession {
        // 读锁供并发调用 focus/eval/get_cookies，写锁仅在 close 时独占取出句柄，避免跨线程 UAF。
        handle: RwLock<Option<usize>>,
        on_closed: OnClosedHook,
    }

    impl PlatformSession {
        pub fn open(params: OpenParams) -> Result<Self, String> {
            let _ = &params.data_dir;
            let title_c = to_cstring(&params.title, "窗口标题")?;
            let login_url_c = to_cstring(&params.login_url, "登录地址")?;
            let allowed_hosts_json = serde_json::to_string(&params.allowed_hosts)
                .map_err(|err| format!("序列化允许域名列表失败：{err}"))?;
            let allowed_hosts_c = to_cstring(&allowed_hosts_json, "允许域名列表")?;
            let user_agent_c = params
                .user_agent
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| to_cstring(s, "User-Agent"))
                .transpose()?;
            let init_script_c = params
                .init_script
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| to_cstring(s, "初始化脚本"))
                .transpose()?;
            let store_uuid = plugin_data_store_identifier(&params.plugin_id, &params.provider_id);
            let store_uuid_c = to_cstring(&store_uuid, "独立数据存储标识")?;

            let (on_closed_cb, free_ctx_cb, on_closed_ctx) = if params.on_closed.has_callback() {
                (
                    Some(mac_on_closed_trampoline as unsafe extern "C" fn(*mut c_void)),
                    Some(mac_free_ctx_trampoline as unsafe extern "C" fn(*mut c_void)),
                    Box::into_raw(Box::new(params.on_closed.clone())) as *mut c_void,
                )
            } else {
                (None, None, ptr::null_mut())
            };

            let mut out_err: *mut c_char = ptr::null_mut();
            let raw = unsafe {
                sayit_sdk_mac_browser_login_open(
                    title_c.as_ptr(),
                    login_url_c.as_ptr(),
                    allowed_hosts_c.as_ptr(),
                    user_agent_c.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                    init_script_c.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                    store_uuid_c.as_ptr(),
                    params.visible,
                    on_closed_cb,
                    free_ctx_cb,
                    on_closed_ctx,
                    &mut out_err,
                )
            };
            let err_msg = take_mac_string(out_err);
            if raw.is_null() {
                return Err(err_msg.unwrap_or_else(|| "初始化 macOS 插件登录窗口失败".into()));
            }
            Ok(Self {
                handle: RwLock::new(Some(raw as usize)),
                on_closed: params.on_closed,
            })
        }

        pub fn focus(&self) -> Result<(), String> {
            let guard = self
                .handle
                .read()
                .map_err(|_| "插件登录窗口句柄锁失败".to_string())?;
            let Some(raw) = *guard else {
                return Err(CLOSED_WINDOW_ERROR.into());
            };
            unsafe {
                sayit_sdk_mac_browser_login_focus(raw as *mut c_void);
            }
            Ok(())
        }

        pub fn wait_ready(&self, timeout: Duration) -> Result<(), String> {
            let guard = self
                .handle
                .read()
                .map_err(|_| "插件登录窗口句柄锁失败".to_string())?;
            let Some(raw) = *guard else {
                return Err(CLOSED_WINDOW_ERROR.into());
            };
            let timeout_ms = timeout.as_millis().min(u64::MAX as u128) as u64;
            let mut out_err: *mut c_char = ptr::null_mut();
            let ok = unsafe {
                sayit_sdk_mac_browser_login_wait_ready(raw as *mut c_void, timeout_ms, &mut out_err)
            };
            let err_msg = take_mac_string(out_err);
            if ok {
                Ok(())
            } else {
                Err(err_msg.unwrap_or_else(|| CLOSED_WINDOW_ERROR.into()))
            }
        }

        pub fn eval_script(&self, script: &str) -> Result<(), String> {
            let script_c = to_cstring(script, "初始化脚本")?;
            let guard = self
                .handle
                .read()
                .map_err(|_| "插件登录窗口句柄锁失败".to_string())?;
            let Some(raw) = *guard else {
                return Err(CLOSED_WINDOW_ERROR.into());
            };
            let mut out_err: *mut c_char = ptr::null_mut();
            let ok = unsafe {
                sayit_sdk_mac_browser_login_eval(raw as *mut c_void, script_c.as_ptr(), &mut out_err)
            };
            let err_msg = take_mac_string(out_err);
            if ok {
                Ok(())
            } else {
                Err(err_msg.unwrap_or_else(|| "执行 macOS 登录页脚本失败".into()))
            }
        }

        pub fn get_cookies(&self, urls: &[String]) -> Result<Vec<Value>, String> {
            let urls_json = serde_json::to_string(urls)
                .map_err(|err| format!("序列化允许 Cookie URL 列表失败：{err}"))?;
            let urls_c = to_cstring(&urls_json, "允许 Cookie URL 列表")?;
            let guard = self
                .handle
                .read()
                .map_err(|_| "插件登录窗口句柄锁失败".to_string())?;
            let Some(raw) = *guard else {
                return Err(CLOSED_WINDOW_ERROR.into());
            };
            let mut out_err: *mut c_char = ptr::null_mut();
            let raw_json = unsafe {
                sayit_sdk_mac_browser_login_get_cookies_json(
                    raw as *mut c_void,
                    urls_c.as_ptr(),
                    &mut out_err,
                )
            };
            let err_msg = take_mac_string(out_err);
            let Some(json_text) = take_mac_string(raw_json) else {
                return Err(err_msg.unwrap_or_else(|| "读取 macOS 登录 Cookie 失败".into()));
            };
            let parsed: Vec<Value> = serde_json::from_str(&json_text)
                .map_err(|err| format!("解析 macOS 登录 Cookie JSON 失败：{err}"))?;
            Ok(dedup_cookies(parsed))
        }

        pub fn clear_browsing_data(&self) -> Result<(), String> {
            let guard = self
                .handle
                .read()
                .map_err(|_| "插件登录窗口句柄锁失败".to_string())?;
            let Some(raw) = *guard else {
                return Ok(());
            };
            let mut out_err: *mut c_char = ptr::null_mut();
            let ok = unsafe {
                sayit_sdk_mac_browser_login_clear_data(raw as *mut c_void, &mut out_err)
            };
            let err_msg = take_mac_string(out_err);
            if ok {
                Ok(())
            } else {
                Err(err_msg.unwrap_or_else(|| "清除 macOS 登录浏览数据失败".into()))
            }
        }

        pub fn close(&self) {
            let raw = match self.handle.write() {
                Ok(mut guard) => guard.take(),
                Err(_) => None,
            };
            if let Some(ptr_val) = raw {
                unsafe {
                    sayit_sdk_mac_browser_login_close(ptr_val as *mut c_void);
                }
            }
            self.on_closed.fire();
        }
    }

    fn to_cstring(value: &str, label: &str) -> Result<CString, String> {
        CString::new(value).map_err(|_| format!("{label}包含非法空字符"))
    }

    fn take_mac_string(ptr: *mut c_char) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe {
            sayit_sdk_mac_free_string(ptr);
        }
        Some(text)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod unsupported_impl {
    use std::time::Duration;
    use serde_json::Value;
    use super::OpenParams;

    pub struct PlatformSession;

    impl PlatformSession {
        pub fn open(params: OpenParams) -> Result<Self, String> {
            let _ = (
                params.plugin_id,
                params.provider_id,
                params.data_dir,
                params.title,
                params.login_url,
                params.allowed_hosts,
                params.user_agent,
                params.init_script,
                params.visible,
                params.on_closed,
            );
            Err("当前平台暂不支持原生插件浏览器登录".into())
        }

        pub fn focus(&self) -> Result<(), String> {
            Err("当前平台暂不支持原生插件浏览器登录".into())
        }

        pub fn wait_ready(&self, _timeout: Duration) -> Result<(), String> {
            Err("当前平台暂不支持原生插件浏览器登录".into())
        }

        pub fn eval_script(&self, _script: &str) -> Result<(), String> {
            Err("当前平台暂不支持原生插件浏览器登录".into())
        }

        pub fn get_cookies(&self, _urls: &[String]) -> Result<Vec<Value>, String> {
            Err("当前平台暂不支持原生插件浏览器登录".into())
        }

        pub fn clear_browsing_data(&self) -> Result<(), String> {
            Err("当前平台暂不支持原生插件浏览器登录".into())
        }

        pub fn close(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::providers::plugin::{PluginCapturedUrlCookieManifest, PluginCapturedUrlManifest};

    fn sample_manifest() -> PluginBrowserSessionManifest {
        PluginBrowserSessionManifest {
            login_url: "https://login.vendor.example/signin".into(),
            allowed_urls: vec![
                "https://api.vendor.example/v1".into(),
                "https://portal.partner.com.cn/app".into(),
                "https://api.vendor.example/v2".into(),
            ],
            required_cookie_names: vec!["sid".into(), "csrf".into()],
            user_agent: None,
            initialization_script: None,
            window_title: None,
            captured_url_cookie: Some(PluginCapturedUrlCookieManifest {
                cookie_name: "captured".into(),
                max_age_ms: 60_000,
                freshness_slack_ms: 5_000,
                url: PluginCapturedUrlManifest {
                    scheme: "wss".into(),
                    host: "STREAM.Vendor.Example ".into(),
                    path: "/ws".into(),
                    required_query_names: vec!["sig".into()],
                },
            }),
        }
    }

    fn temp_test_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "sayit-browser-login-{tag}-{}-{seq}",
            std::process::id()
        ))
    }

    #[test]
    fn plugin_data_store_identifier_is_deterministic_isolated_valid_rfc4122_uuid() {
        let a1 = plugin_data_store_identifier("com.vendor.plugin-a", "provider-a");
        let a2 = plugin_data_store_identifier(" com.vendor.plugin-a ", " provider-a ");
        let b = plugin_data_store_identifier("com.vendor.plugin-b", "provider-a");
        let c = plugin_data_store_identifier("com.vendor.plugin-a", "provider-b");
        let sep1 = plugin_data_store_identifier("a:b", "c");
        let sep2 = plugin_data_store_identifier("a", "b:c");

        assert_eq!(a1, a2);
        assert_ne!(a1, b);
        assert_ne!(a1, c);
        assert_ne!(sep1, sep2);

        let parsed = uuid::Uuid::parse_str(&a1).expect("有效 RFC 4122 UUID 字符串");
        assert!(!parsed.is_nil());
        assert_eq!(parsed.get_version_num(), 5);
        assert_eq!(parsed.get_variant(), uuid::Variant::RFC4122);
    }

    #[test]
    fn remove_data_store_retries_transient_in_use_and_fails_fast_on_permanent_error() {
        let mut sleeps = Vec::new();
        let mut calls = 0usize;
        let ok = retry_remove_data_store(
            || {
                calls += 1;
                if calls <= 2 {
                    Err("删除 macOS 插件独立浏览数据存储失败（WKErrorDomain:1）：Data store is currently in use".into())
                } else {
                    Ok(())
                }
            },
            |d| sleeps.push(d.as_millis() as u64),
        );
        assert!(ok.is_ok());
        assert_eq!(calls, 3);
        assert_eq!(sleeps, vec![120, 250]);

        let mut exhausted_sleeps = Vec::new();
        let err = retry_remove_data_store(
            || Err("删除 macOS 插件独立浏览数据存储失败：存储正在使用中".into()),
            |d| exhausted_sleeps.push(d.as_millis() as u64),
        );
        assert!(err.is_err());
        assert_eq!(exhausted_sleeps, vec![120, 250, 400]);

        let mut perm_sleeps = Vec::new();
        let perm_err = retry_remove_data_store(
            || Err("删除 macOS 插件独立浏览数据存储失败：permission denied".into()),
            |d| perm_sleeps.push(d.as_millis() as u64),
        );
        assert!(perm_err.is_err());
        assert!(perm_sleeps.is_empty());
    }

    #[test]
    fn clear_browsing_data_tolerates_transient_store_busy_only_when_clear_data_succeeded() {
        let busy = "删除 macOS 插件独立浏览数据存储失败（WKErrorDomain:1）：Data store is currently in use";
        assert!(resolve_clear_browsing_data_result("demo", Ok(()), Err(busy.into()), Ok(())).is_ok());
        assert!(resolve_clear_browsing_data_result("demo", Err("clear failed".into()), Err(busy.into()), Ok(())).is_err());
        assert!(resolve_clear_browsing_data_result("demo", Ok(()), Err("permission denied".into()), Ok(())).is_err());

        let pid = "com.example.transient-store-test";
        let prov = "prov-a";
        unmark_plugin_data_cleared(pid, prov);
        assert!(!was_plugin_data_cleared(pid, prov));
        mark_plugin_data_cleared(pid, prov);
        assert!(was_plugin_data_cleared(pid, prov));
        unmark_plugin_data_cleared(pid, prov);
        assert!(!was_plugin_data_cleared(pid, prov));
    }

    #[test]
    fn allowed_hosts_collects_and_deduplicates_login_allowed_and_capture_hosts() {
        let hosts = allowed_hosts_for_manifest(&sample_manifest());
        assert_eq!(
            hosts,
            vec![
                "login.vendor.example",
                "api.vendor.example",
                "portal.partner.com.cn",
                "stream.vendor.example",
            ]
        );
    }

    #[test]
    fn navigation_allows_exact_sso_subdomains_multipart_suffixes_and_about_blank() {
        let allowed = vec![
            "login.example.com".to_string(),
            "auth.service.com.cn".to_string(),
            "app.company.co.uk".to_string(),
        ];

        assert!(is_navigation_allowed(
            &Url::parse("about:blank").unwrap(),
            &allowed
        ));
        assert!(is_navigation_allowed(
            &Url::parse("https://login.example.com/oauth").unwrap(),
            &allowed
        ));
        assert!(is_navigation_allowed(
            &Url::parse("https://example.com/").unwrap(),
            &allowed
        ));
        assert!(is_navigation_allowed(
            &Url::parse("https://sso.example.com/callback").unwrap(),
            &allowed
        ));
        assert!(is_navigation_allowed(
            &Url::parse("https://id.service.com.cn/login").unwrap(),
            &allowed
        ));
        assert!(is_navigation_allowed(
            &Url::parse("https://service.com.cn/").unwrap(),
            &allowed
        ));
        assert!(is_navigation_allowed(
            &Url::parse("https://sso.company.co.uk/auth").unwrap(),
            &allowed
        ));
    }

    #[test]
    fn navigation_rejects_insecure_schemes_about_variants_and_sibling_domains() {
        let allowed = vec![
            "login.example.com".to_string(),
            "auth.service.com.cn".to_string(),
            "app.company.co.uk".to_string(),
        ];

        assert!(!is_navigation_allowed(
            &Url::parse("http://login.example.com/").unwrap(),
            &allowed
        ));
        assert!(!is_navigation_allowed(
            &Url::parse("javascript:alert(1)").unwrap(),
            &allowed
        ));
        assert!(!is_navigation_allowed(
            &Url::parse("about:srcdoc").unwrap(),
            &allowed
        ));
        assert!(!is_navigation_allowed(
            &Url::parse("about:blank#frag").unwrap(),
            &allowed
        ));
        assert!(!is_navigation_allowed(
            &Url::parse("https://evil-example.com/").unwrap(),
            &allowed
        ));
        assert!(!is_navigation_allowed(
            &Url::parse("https://example.com.evil.org/").unwrap(),
            &allowed
        ));
        // 多段公共后缀不得把整个 com.cn / co.uk 当作同一主域放行。
        assert!(!is_navigation_allowed(
            &Url::parse("https://evil.com.cn/").unwrap(),
            &allowed
        ));
        assert!(!is_navigation_allowed(
            &Url::parse("https://attacker.co.uk/").unwrap(),
            &allowed
        ));
    }

    #[test]
    fn dedup_cookies_merges_by_name_domain_path() {
        let input = vec![
            json!({
                "name": "sid",
                "value": "old",
                "domain": ".example.com",
                "path": "/",
                "httpOnly": true,
                "secure": true,
            }),
            json!({
                "name": "csrf",
                "value": "token-1",
                "domain": "example.com",
                "path": "/api",
                "httpOnly": false,
                "secure": true,
            }),
            json!({
                "name": "sid",
                "value": "new",
                "domain": ".example.com",
                "path": "/",
                "httpOnly": true,
                "secure": true,
            }),
            json!({
                "name": "sid",
                "value": "subpath",
                "domain": ".example.com",
                "path": "/admin",
                "httpOnly": true,
                "secure": true,
            }),
        ];

        let deduped = dedup_cookies(input);
        assert_eq!(deduped.len(), 3);
        assert_eq!(deduped[0]["name"], "sid");
        assert_eq!(deduped[0]["value"], "new");
        assert_eq!(deduped[1]["name"], "csrf");
        assert_eq!(deduped[2]["path"], "/admin");
    }

    #[test]
    fn missing_required_cookies_reports_only_absent_names() {
        let manifest = sample_manifest();
        let cookies = vec![json!({ "name": "sid", "value": "abc" })];
        assert_eq!(missing_required_cookies(&cookies, &manifest), vec!["csrf"]);

        let complete = vec![
            json!({ "name": "sid", "value": "abc" }),
            json!({ "name": "csrf", "value": "xyz" }),
        ];
        assert!(missing_required_cookies(&complete, &manifest).is_empty());
    }

    #[test]
    fn clear_profile_data_removes_normal_directory_and_ignores_missing_path() {
        let dir = temp_test_dir("normal");
        let nested = dir.join("EBWebView").join("Default");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("Cookies"), b"fake").unwrap();

        clear_profile_data(&dir).unwrap();
        assert!(!dir.exists());

        // 不存在的目录重复清理应幂等成功。
        clear_profile_data(&dir).unwrap();
    }

    #[test]
    fn clear_profile_data_rejects_file_and_symlink_targets() {
        let base = temp_test_dir("symlink");
        let real_outside = base.join("outside");
        std::fs::create_dir_all(&real_outside).unwrap();
        let sentinel = real_outside.join("keep.txt");
        std::fs::write(&sentinel, b"do-not-delete").unwrap();

        let regular_file = base.join("not-a-dir.txt");
        std::fs::write(&regular_file, b"file").unwrap();
        assert!(clear_profile_data(&regular_file).is_err());

        let link_path = base.join("profile-link");
        #[cfg(unix)]
        let link_created = std::os::unix::fs::symlink(&real_outside, &link_path).is_ok();
        #[cfg(windows)]
        let link_created = match std::os::windows::fs::symlink_dir(&real_outside, &link_path) {
            Ok(()) => true,
            // 无管理员/开发者模式权限时跳过符号链接创建，避免误报环境限制。
            Err(err) if err.raw_os_error() == Some(1314) => false,
            Err(err) => panic!("创建测试符号链接失败：{err}"),
        };
        if link_created {
            let err = clear_profile_data(&link_path).unwrap_err();
            assert!(err.contains("符号链接") || err.contains("重解析点"));
            assert!(sentinel.exists(), "符号链接指向的外部文件不得被删除");
            let _ = std::fs::remove_dir(&link_path);
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn on_closed_hook_fires_at_most_once() {
        use std::sync::atomic::AtomicUsize;

        let count = Arc::new(AtomicUsize::new(0));
        let count_cb = Arc::clone(&count);
        let hook = OnClosedHook::new(Some(Box::new(move || {
            count_cb.fetch_add(1, Ordering::SeqCst);
        })));

        let hook_thread = hook.clone();
        let t = std::thread::spawn(move || {
            hook_thread.fire();
            hook_thread.fire();
        });
        hook.fire();
        hook.fire();
        t.join().unwrap();

        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn reject_symlink_in_path_blocks_symlink_ancestor_before_create() {
        let base = temp_test_dir("ancestor-symlink");
        let real_outside = base.join("outside");
        std::fs::create_dir_all(&real_outside).unwrap();

        let webviews_link = base.join("plugin-webviews");
        #[cfg(unix)]
        let link_created = std::os::unix::fs::symlink(&real_outside, &webviews_link).is_ok();
        #[cfg(windows)]
        let link_created = match std::os::windows::fs::symlink_dir(&real_outside, &webviews_link) {
            Ok(()) => true,
            Err(err) if err.raw_os_error() == Some(1314) => false,
            Err(err) => panic!("创建测试符号链接失败：{err}"),
        };
        if link_created {
            let nested_target = webviews_link.join("com.example.plugin");
            let err = reject_symlink_in_path(&nested_target).unwrap_err();
            assert!(err.contains("符号链接") || err.contains("重解析点"));
            assert!(!real_outside.join("com.example.plugin").exists());
            let _ = std::fs::remove_dir(&webviews_link);
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn windows_drain_handles_close_even_when_closed_flag_is_already_set() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use std::sync::mpsc;
        use windows_impl::{process_drained_commands, StaCommand};

        let closed = AtomicBool::new(true);
        let (focus_tx, focus_rx) = mpsc::channel();
        let (eval_tx, eval_rx) = mpsc::channel();
        let commands = vec![
            StaCommand::Focus { reply: focus_tx },
            StaCommand::Close,
            StaCommand::EvalScript {
                script: "1+1".into(),
                reply: eval_tx,
            },
        ];

        let close_calls = AtomicUsize::new(0);
        let active_calls = AtomicUsize::new(0);
        process_drained_commands(
            commands,
            &closed,
            || {
                close_calls.fetch_add(1, Ordering::SeqCst);
            },
            |_| {
                active_calls.fetch_add(1, Ordering::SeqCst);
            },
        );

        assert_eq!(
            close_calls.load(Ordering::SeqCst),
            1,
            "closed == true 时仍必须执行 Close 以销毁窗口并退出 STA 循环"
        );
        assert_eq!(active_calls.load(Ordering::SeqCst), 0);
        assert_eq!(focus_rx.recv().unwrap().unwrap_err(), CLOSED_WINDOW_ERROR);
        assert_eq!(eval_rx.recv().unwrap().unwrap_err(), CLOSED_WINDOW_ERROR);
    }
}
